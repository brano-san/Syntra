#![cfg(windows)]
mod d3d;
mod dwrite;
mod threading;
pub use dwrite::DWriteText;

pub fn installed_families() -> Result<Vec<String>, WindowsError> {
    use syntra_gfx::text::TextBackend;
    Ok(DWriteText::new()?.families())
}
pub use windows_core::Error as WindowsError;
use syntra_gfx::{
    shell::{Application, FrameInfo, FrameOutcome},
    text::Gfx,
};
use d3d::{D3dDevice, D3dRenderer};
use std::time::Instant;

use syntra_gfx::text::MAX_ATLAS_SIZE as ATLAS;
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct Offscreen {
    gfx: Gfx<DWriteText>,
    renderer: D3dRenderer,
    width: u32,
    height: u32,
    pub scale: f32,
}

impl Offscreen {
    pub fn new(width: u32, height: u32, scale: f32, warp: bool) -> Result<Self, WindowsError> {
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let create = |warp| D3dRenderer::offscreen(&D3dDevice::new(warp)?, (width, height), ATLAS);
        let renderer = if warp { create(true)? } else { create(false).or_else(|_| create(true))? };
        Ok(Self { gfx: Gfx::with_mask_atlas(DWriteText::new()?, ATLAS), renderer, width, height, scale })
    }

    pub fn prepare<A: Application>(&mut self, app: &mut A) -> FrameOutcome {
        app.render_frame(&mut self.gfx, FrameInfo { width: self.width as f32, height: self.height as f32, scale: self.scale, now: Instant::now(), maximized: false, focused: true })
    }

    pub fn draw(&mut self) -> Result<(), WindowsError> {
        self.renderer.draw(&mut self.gfx)
    }

    pub fn draw_and_wait(&mut self) -> Result<(), WindowsError> {
        self.draw()?;
        self.renderer.wait_for_gpu()
    }

    pub fn capture(&mut self) -> Result<Rgba, WindowsError> {
        self.renderer.capture()
    }

    pub fn shot<A: Application>(&mut self, app: &mut A) -> Result<Rgba, WindowsError> {
        for pass in 0..4 {
            let outcome = self.prepare(app);
            if self.gfx.atlas_full() && pass == 0 {
                continue;
            }
            self.draw()?;
            if outcome.next.is_none_or(|d| !d.is_zero()) {
                break;
            }
        }
        self.renderer.capture()
    }
}

pub fn render_offscreen<A: Application>(app: &mut A, width: u32, height: u32, scale: f32, warp: bool) -> Result<Rgba, WindowsError> {
    Offscreen::new(width, height, scale, warp)?.shot(app)
}
mod window;
mod context;
mod clipboard;
pub use context::{open_path, open_url, reveal_path};
pub use window::{run, run_when_ready};
mod dragdrop;
mod uia;
