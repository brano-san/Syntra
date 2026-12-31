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

mod activation;
mod atspi;
mod clipboard;
mod dbus;
mod fonts;
mod gl;
mod input;
mod signals;
mod text;
mod uri;
mod window;

use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome};
use syntra_gfx::text::Gfx;
pub use text::LinuxText;

pub fn installed_families() -> Vec<String> {
    fonts::Fontconfig::load().map_or_else(Vec::new, |fc| fc.families())
}
pub use window::run;

const OPENER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

pub fn open_path(path: &std::path::Path, late: impl FnOnce() + Send + 'static) -> bool {
    atspi::portal::open_path("", path, OPENER_PATIENCE, late)
}

pub fn reveal_path(path: &std::path::Path, late: impl FnOnce() + Send + 'static) -> bool {
    atspi::portal::reveal(path, OPENER_PATIENCE, late)
}

pub fn open_url(url: &str, late: impl FnOnce() + Send + 'static) -> bool {
    atspi::portal::open_url("", url, OPENER_PATIENCE, late)
}

pub fn notify(title: &str, body: &str) -> bool {
    atspi::portal::notify(title, body)
}

#[derive(Debug)]
pub enum LinuxError {
    Window(String),
    Graphics(String),
    DeviceLost,
    NoFonts,
    InvalidSize,
}

impl LinuxError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Window(_) => "window.failed",
            Self::Graphics(_) => "window.graphics_failed",
            Self::DeviceLost => "window.device_lost",
            Self::NoFonts => "window.fonts_missing",
            Self::InvalidSize => "window.invalid_size",
        }
    }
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
    let outcome = app.render_frame(gfx, info);
    if gfx.atlas_full() {
        return app.render_frame(gfx, info);
    }
    outcome
}

pub struct Offscreen {
    gfx: Gfx<LinuxText>,
    renderer: gl::Renderer,
    width: u32,
    height: u32,
    pub scale: f32,
}

impl Offscreen {
    pub fn new(width: u32, height: u32, scale: f32) -> Result<Self, LinuxError> {
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
            return Err(LinuxError::InvalidSize);
        }
        Ok(Self { gfx: Gfx::new(LinuxText::new()?, gl::ATLAS), renderer: gl::Renderer::headless(width, height)?, width, height, scale })
    }

    pub fn prepare<A: Application>(&mut self, app: &mut A) -> FrameOutcome {
        let info = FrameInfo { width: self.width as f32, height: self.height as f32, scale: self.scale, now: std::time::Instant::now(), maximized: false, focused: true };
        prepare_frame(app, &mut self.gfx, info)
    }

    pub fn draw(&mut self) -> Result<(), LinuxError> {
        self.renderer.draw(&mut self.gfx, self.width, self.height)
    }

    pub fn shot<A: Application>(&mut self, app: &mut A) -> Result<Rgba, LinuxError> {
        let mut recovered = false;
        for _ in 0..4 {
            let outcome = self.prepare(app);
            let mut result = self.draw();
            if matches!(result, Err(LinuxError::DeviceLost)) && !recovered {
                recovered = true;
                self.gfx.device_lost();
                self.renderer = gl::Renderer::headless(self.width, self.height)?;
                self.prepare(app);
                result = self.draw();
            }
            result?;
            if outcome.next.is_none_or(|d| !d.is_zero()) {
                break;
            }
        }
        self.renderer.pixels()
    }
}

pub fn render_offscreen<A: Application>(app: &mut A, width: u32, height: u32, scale: f32) -> Result<Rgba, LinuxError> {
    Offscreen::new(width, height, scale)?.shot(app)
}
