#![cfg(target_os = "linux")]
macro_rules! library_api {
    ($name:ident, $soname:literal, { $($field:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)* }) => {
        pub(crate) struct $name {
            _library: libloading::Library,
            $(pub(crate) $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }
        impl $name {
            fn load() -> Option<Self> {
                // SAFETY: These fixed system sonames export the C signatures declared below and the API owns the library.
                unsafe {
                    let library = libloading::Library::new($soname).ok()?;
                    Some(Self {
                        $($field: *library.get($symbol.to_bytes_with_nul()).ok()?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

mod atspi;
mod clipboard;
mod dbus;
mod fonts;
mod gl;
mod input;
mod text;
mod uri;
mod window;

use melro_gfx::shell::{Application, FrameInfo, FrameOutcome};
use melro_gfx::render::Color;
use melro_gfx::text::Gfx;
pub use text::LinuxText;
pub use window::run;

#[derive(Debug)]
pub enum LinuxError {
    Window(String),
    Graphics(String),
    DeviceLost,
    NoFonts,
    InvalidSize,
}

impl std::fmt::Display for LinuxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Window(msg) => write!(f, "Window error: {msg}"),
            Self::Graphics(msg) => write!(f, "OpenGL ES error: {msg}"),
            Self::DeviceLost => f.write_str("The graphics context was lost"),
            Self::NoFonts => f.write_str("Fontconfig or a required font is unavailable"),
            Self::InvalidSize => f.write_str("Invalid surface size or scale"),
        }
    }
}
impl std::error::Error for LinuxError {}

pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

fn prepare_frame(app: &mut impl Application, gfx: &mut Gfx<LinuxText>, info: FrameInfo) -> FrameOutcome {
    gfx.begin(Color::default());
    let outcome = app.frame(gfx, info);
    #[cfg(melro_atlas_full)]
    let full = gfx.atlas_full();
    #[cfg(not(melro_atlas_full))]
    let full = gfx.atlas_reset;
    if full {
        gfx.begin(Color::default());
        #[cfg(not(melro_atlas_full))]
        gfx.reset_atlas();
        return app.frame(gfx, info);
    }
    outcome
}

pub fn render_offscreen<A: Application>(app: &mut A, width: u32, height: u32, scale: f32) -> Result<Rgba, LinuxError> {
    if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
        return Err(LinuxError::InvalidSize);
    }
    let mut gfx = Gfx::new(LinuxText::new()?, gl::ATLAS);
    let mut renderer = gl::Renderer::headless(width, height)?;
    let info = FrameInfo { width: width as f32, height: height as f32, scale, now: std::time::Instant::now(), maximized: false, focused: true };
    let mut recovered = false;
    for _ in 0..4 {
        let outcome = prepare_frame(app, &mut gfx, FrameInfo { now: std::time::Instant::now(), ..info });
        let mut result = renderer.draw(&mut gfx, width, height);
        if matches!(result, Err(LinuxError::DeviceLost)) && !recovered {
            recovered = true;
            drop(renderer);
            gfx.device_lost();
            renderer = gl::Renderer::headless(width, height)?;
            prepare_frame(app, &mut gfx, info);
            result = renderer.draw(&mut gfx, width, height);
        }
        result?;
        if outcome.next.is_none_or(|d| !d.is_zero()) {
            break;
        }
    }
    renderer.pixels()
}
