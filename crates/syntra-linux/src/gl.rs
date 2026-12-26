use crate::{LinuxError, LinuxText, Rgba};
use syntra_gfx::{text::Gfx, texture::TextureId, render::Instance};
use std::collections::HashMap;
use winit::window::Window;
use raw_window_handle::{HasWindowHandle, HasDisplayHandle, RawWindowHandle};
use std::num::NonZeroU32;
use glow::HasContext;

use glutin::api::egl::config::Config;
use glutin::api::egl::context::PossiblyCurrentContext;
use glutin::api::egl::device::Device;
use glutin::api::egl::display::Display;
use glutin::api::egl::surface::Surface;
use glutin::config::{Api, ColorBufferType, ConfigSurfaceTypes, ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, Robustness, Version};
use glutin::display::GetGlDisplay;
use glutin::error::ErrorKind;
use glutin::prelude::*;
use glutin::surface::{SurfaceAttributesBuilder, SwapInterval, WindowSurface};

pub const ATLAS: u32 = 2048;
fn err(e: impl std::fmt::Display) -> LinuxError {
    LinuxError::Graphics(e.to_string())
}
fn classify(e: glutin::error::Error) -> LinuxError {
    match e.error_kind() {
        ErrorKind::ContextLost | ErrorKind::BadSurface => LinuxError::DeviceLost,
        _ => err(e),
    }
}
fn size(v: u32) -> NonZeroU32 {
    NonZeroU32::new(v).unwrap_or(NonZeroU32::MIN)
}

fn template() -> ConfigTemplateBuilder {
    ConfigTemplateBuilder::new().with_alpha_size(0).with_depth_size(0).with_stencil_size(0).with_api(Api::GLES3)
}

fn choose(display: &Display, builder: ConfigTemplateBuilder, visual: Option<u32>) -> Result<Config, LinuxError> {
    // SAFETY: Any native handle in the template belongs to this display and outlives selection.
    unsafe { display.find_configs(builder.build()) }
        .map_err(err)?
        .filter(|c| c.color_buffer_type() == Some(ColorBufferType::Rgb { r_size: 8, g_size: 8, b_size: 8 }) && c.num_samples() <= 1)
        .min_by_key(|c| (visual.is_some_and(|id| id != c.native_visual()), c.depth_size(), c.stencil_size(), c.alpha_size()))
        .ok_or_else(|| err("no matching OpenGL ES 3 config"))
}

struct ResetStatus(unsafe extern "system" fn() -> u32);

impl ResetStatus {
    fn load(display: &Display) -> Option<Self> {
        [c"glGetGraphicsResetStatusKHR", c"glGetGraphicsResetStatusEXT", c"glGetGraphicsResetStatus"]
            .into_iter()
            .map(|name| display.get_proc_address(name))
            .find(|ptr| !ptr.is_null())
            // SAFETY: All three robustness entry points have the same GLES ABI.
            .map(|ptr| Self(unsafe { std::mem::transmute::<*const std::ffi::c_void, unsafe extern "system" fn() -> u32>(ptr) }))
    }

    fn lost(&self, context: &PossiblyCurrentContext) -> bool {
        // SAFETY: The extension was checked on this current context.
        context.is_current() && unsafe { (self.0)() } != glow::NO_ERROR
    }
}
unsafe fn program(gl: &glow::Context, fragment: &str) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, src) in [(glow::VERTEX_SHADER, include_str!("../shaders/ui.vert")), (glow::FRAGMENT_SHADER, fragment)] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, src);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            return Err(gl.get_shader_info_log(s));
        }
        gl.attach_shader(program, s);
        shaders.push(s);
    }
    gl.link_program(program);
    for s in shaders {
        gl.detach_shader(program, s);
        gl.delete_shader(s);
    }
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    gl.use_program(Some(program));

    Ok(program)
}
unsafe fn texture(gl: &glow::Context, w: u32, h: u32) -> Result<glow::Texture, LinuxError> {
    let tex = gl.create_texture().map_err(err)?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, w as i32, h as i32);
    for (param, value) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, param, value as i32);
    }
    Ok(tex)
}
unsafe fn target(gl: &glow::Context, tex: glow::Texture) -> Result<glow::Framebuffer, LinuxError> {
    let fbo = gl.create_framebuffer().map_err(err)?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
        return Err(err("incomplete framebuffer"));
    }
    Ok(fbo)
}
pub struct Renderer {
    gl: glow::Context,
    reset: Option<ResetStatus>,
    atlas: glow::Texture,
    atlas_target: glow::Framebuffer,
    output: Option<glow::Framebuffer>,
    images: HashMap<TextureId, glow::Texture>,
    viewport: glow::UniformLocation,
    max_size: u32,
    dimensions: (u32, u32),
    context: Option<PossiblyCurrentContext>,
    surface: Option<Surface<WindowSurface>>,
}
impl Drop for Renderer {
    fn drop(&mut self) {
        if let Some(c) = self.context.as_ref().filter(|c| c.is_current()) {
            let _ = c.make_not_current_in_place();
        }
    }
}
impl Renderer {
    pub fn window(win: &dyn Window, alpha: bool) -> Result<Self, LinuxError> {
        let handle = win.window_handle().map_err(err)?.as_raw();
        let display = win.display_handle().map_err(err)?.as_raw();
        // SAFETY: The event loop retains the display and drops its renderer before the native window.
        let display = unsafe { Display::new(display) }.map_err(err)?;
        let builder = template().with_surface_type(ConfigSurfaceTypes::WINDOW);
        let config = match (handle, alpha) {
            (RawWindowHandle::Xlib(x), true) => choose(&display, builder.with_alpha_size(8), Some(x.visual_id as u32))?,
            (_, true) => choose(&display, builder.with_alpha_size(8).with_transparency(true), None)?,
            (_, false) => choose(&display, builder.compatible_with_native_window(handle), None)?,
        };
        let dims = win.surface_size();
        Self::create(config, Some(handle), dims.width.max(1), dims.height.max(1))
    }

    pub fn headless(w: u32, h: u32) -> Result<Self, LinuxError> {
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64 << 20 {
            return Err(LinuxError::InvalidSize);
        }
        let mut devices: Vec<_> = Device::query_devices().map_err(err)?.collect();
        devices.sort_by_key(|d| !d.extensions().contains("EGL_MESA_device_software"));
        let mut failure = err("no EGL device");
        for device in devices {
            // SAFETY: The device came from this EGL implementation and requires no native display.
            let display = unsafe { Display::with_device(&device, None) }.map_err(err);
            match display.and_then(|d| choose(&d, template().with_surface_type(ConfigSurfaceTypes::empty()), None)).and_then(|c| Self::create(c, None, w, h)) {
                Ok(r) => return Ok(r),
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    fn create(config: Config, window: Option<RawWindowHandle>, w: u32, h: u32) -> Result<Self, LinuxError> {
        let display = config.display();
        // SAFETY: The optional native window belongs to this display and outlives its surface.
        unsafe {
            let attrs = |mode| ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(Some(Version::new(3, 0)))).with_robustness(mode).build(window);
            let ctx = display.create_context(&config, &attrs(Robustness::RobustLoseContextOnReset)).or_else(|_| display.create_context(&config, &attrs(Robustness::NotRobust))).map_err(err)?;
            let (context, surface) = if let Some(raw) = window {
                let attrs = SurfaceAttributesBuilder::<WindowSurface>::new().with_srgb(Some(false)).build(raw, size(w), size(h));
                let surface = display.create_window_surface(&config, &attrs).map_err(err)?;
                let context = ctx.make_current(&surface).map_err(err)?;
                let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));
                (context, Some(surface))
            } else {
                (ctx.make_current_surfaceless().map_err(err)?, None)
            };
            let result = Self::initialize(&display, w, h, window.is_none());
            match result {
                Ok(mut r) => {
                    r.context = Some(context);
                    r.surface = surface;
                    Ok(r)
                }
                Err(e) => {
                    let _ = context.make_not_current_in_place();
                    Err(e)
                }
            }
        }
    }

    unsafe fn initialize(display: &Display, w: u32, h: u32, offscreen: bool) -> Result<Self, LinuxError> {
        let gl = glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s));
        let max_size = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) as u32;
        if max_size < ATLAS || offscreen && w.max(h) > max_size {
            return Err(LinuxError::InvalidSize);
        }
        let reset = ["GL_KHR_robustness", "GL_EXT_robustness"].iter().any(|e| gl.supported_extensions().contains(*e)).then(|| ResetStatus::load(display)).flatten();
        let program = program(&gl, include_str!("../shaders/ui.frag")).map_err(err)?;
        let viewport = gl.get_uniform_location(program, "viewport").ok_or_else(|| err("missing viewport"))?;
        let vao = gl.create_vertex_array().map_err(err)?;
        let buffer = gl.create_buffer().map_err(err)?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        for loc in 0..6 {
            gl.enable_vertex_attrib_array(loc);
            gl.vertex_attrib_divisor(loc, 1);
        }
        gl.disable(glow::DITHER);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        let atlas = texture(&gl, ATLAS, ATLAS)?;
        let atlas_target = target(&gl, atlas)?;
        gl.clear_color(0., 0., 0., 0.);
        gl.clear(glow::COLOR_BUFFER_BIT);
        let output = if offscreen { Some(target(&gl, texture(&gl, w, h)?)?) } else { None };
        Ok(Self { gl, reset, atlas, atlas_target, output, images: HashMap::new(), viewport, max_size, dimensions: (w, h), context: None, surface: None })
    }

    pub fn draw(&mut self, gfx: &mut Gfx<LinuxText>, w: u32, h: u32) -> Result<(), LinuxError> {
        let upload = syntra_gfx::diagnostics::span("gpu_upload");
        let context = self.context.as_ref().ok_or(LinuxError::DeviceLost)?;
        if let Some(surface) = &self.surface {
            if !context.is_current() {
                context.make_current(surface).map_err(classify)?;
            }
            if self.dimensions != (w, h) {
                surface.resize(context, size(w), size(h));
                self.dimensions = (w, h);
            }
        } else if !context.is_current() {
            context.make_current_surfaceless().map_err(classify)?;
        }
        if self.reset.as_ref().is_some_and(|s| s.lost(context)) {
            return Err(LinuxError::DeviceLost);
        }
        let gl = &self.gl;
        // SAFETY: This renderer owns the current context, validated RGBA slices, and bound instance buffer.
        unsafe {
            for id in gfx.textures.evictions() {
                if let Some(t) = self.images.remove(&id) {
                    gl.delete_texture(t);
                }
            }
            gfx.textures.upload(|u| {
                if u.w.max(u.h) > self.max_size {
                    return Err(LinuxError::InvalidSize);
                }
                let tex = texture(gl, u.w, u.h)?;
                gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, u.w as i32, u.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&u.rgba)));
                self.images.insert(u.id, tex);
                Ok(())
            })?;
            if gfx.atlas_reset {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.atlas_target));
                gl.clear_color(0., 0., 0., 0.);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            for &(slot, offset) in &gfx.uploads.rects {
                let pixels = gfx.uploads.data.get(offset..).and_then(|p| p.get(..(slot.w as usize).checked_mul(slot.h as usize)?.checked_mul(4)?)).ok_or(LinuxError::InvalidSize)?;
                gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, slot.x as i32, slot.y as i32, slot.w as i32, slot.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(pixels)));
            }
            gfx.uploads.clear();
            drop(upload);
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.output);
            gl.viewport(0, 0, w as i32, h as i32);
            gl.uniform_2_f32(Some(&self.viewport), w as f32, h as f32);
            let [r, g, b, a] = gfx.dl.clear.to_f32();
            gl.clear_color(r * a, g * a, b * a, a);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let bytes = bytemuck::cast_slice(&gfx.dl.instances);
            if bytes.len() > i32::MAX as usize {
                return Err(LinuxError::InvalidSize);
            }
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            for batch in gfx.dl.batches() {
                let tex = match batch.texture {
                    Some(id) => self.images.get(&id).copied().ok_or_else(|| err("missing batch texture"))?,
                    None => self.atlas,
                };
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                let stride = size_of::<Instance>() as i32;
                let base = batch.range.start as i32 * stride;
                for (loc, n, ty, offset) in [(0, 4, glow::FLOAT, 0), (1, 4, glow::FLOAT, 16), (2, 4, glow::FLOAT, 32), (3, 4, glow::UNSIGNED_BYTE, 48), (4, 2, glow::FLOAT, 52)] {
                    gl.vertex_attrib_pointer_f32(loc, n, ty, ty == glow::UNSIGNED_BYTE, stride, base + offset);
                }
                gl.vertex_attrib_pointer_i32(5, 1, glow::UNSIGNED_INT, stride, base + 60);
                gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, batch.range.len() as i32);
            }
            check(gl)
        }
    }
    pub fn present(&self) -> Result<(), LinuxError> {
        if let (Some(s), Some(c)) = (&self.surface, &self.context) {
            s.swap_buffers(c).map_err(classify)?;
        }
        Ok(())
    }
    pub fn pixels(&self) -> Result<Rgba, LinuxError> {
        let (width, height) = self.dimensions;
        let row = width as usize * 4;
        let mut pixels = vec![0; row * height as usize];
        // SAFETY: The offscreen RGBA8 framebuffer is current and the destination has four bytes per pixel.
        unsafe {
            self.gl.read_pixels(0, 0, width as i32, height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut pixels)));
            check(&self.gl)?;
        }
        for y in 0..height as usize / 2 {
            let (top, bottom) = pixels.split_at_mut((height as usize - 1 - y) * row);
            top[y * row..][..row].swap_with_slice(&mut bottom[..row]);
        }
        for [r, g, b, a] in pixels.as_chunks_mut::<4>().0 {
            if *a != 0 && *a != 255 {
                let alpha = u32::from(*a);
                for channel in [r, g, b] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Ok(Rgba { width, height, pixels })
    }
}
unsafe fn check(gl: &glow::Context) -> Result<(), LinuxError> {
    match gl.get_error() {
        glow::NO_ERROR => Ok(()),
        0x0507 => Err(LinuxError::DeviceLost),
        code => Err(err(format!("GL error {code:#x}"))),
    }
}
