#![cfg(windows)]
mod d3d;
mod dwrite;
mod threading;
pub use dwrite::DWriteText;
pub use windows_core::Error as WindowsError;
use melro_gfx::{
    shell::{Application, FrameInfo},
    text::Gfx,
    render::Color,
};
use d3d::{D3dDevice, D3dRenderer};
use std::time::Instant;

const ATLAS: u32 = 2048;
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn render_offscreen<A: Application>(app: &mut A, width: u32, height: u32, scale: f32, warp: bool) -> Result<Rgba, WindowsError> {
    if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    let create = |warp| D3dRenderer::offscreen(&D3dDevice::new(warp)?, (width, height), ATLAS);
    let mut renderer = if warp { create(true)? } else { create(false).or_else(|_| create(true))? };
    let mut gfx = Gfx::new(DWriteText::new()?, ATLAS);
    for pass in 0..4 {
        gfx.begin(Color::default());
        let outcome = app.frame(&mut gfx, FrameInfo { width: width as f32, height: height as f32, scale, now: Instant::now(), maximized: false, focused: true });
        if gfx.atlas_full() && pass == 0 {
            continue;
        }
        renderer.draw(&mut gfx)?;
        if outcome.next.is_none_or(|d| !d.is_zero()) {
            break;
        }
    }
    renderer.capture()
}
mod window;
mod context;
mod clipboard;
pub use window::run;
mod dragdrop;
mod uia;
