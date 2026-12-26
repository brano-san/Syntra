use super::*;
use crate::DWriteText;

impl D3dRenderer {
    pub(crate) fn replay_presented_frame(&self, gfx: &mut Gfx<DWriteText>) -> Result<Rgba, WindowsError> {
        assert!(self.present.as_ref().is_some_and(|present| present.shown));
        let swap = &self.present.as_ref().unwrap().swap;
        // SAFETY: The presentation owns this live chain throughout the descriptor query.
        let desc = unsafe { swap.GetDesc1()? };
        assert_eq!(desc.AlphaMode, if self.supports_transparency() { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE });
        assert!(self.rtv.is_some());
        assert!(gfx.uploads.rects.is_empty());
        assert!(gfx.textures.upload(|_| Err(())).is_ok());
        let device = D3dDevice { gpu: self.dev.clone() };
        let mut replay = Self::offscreen(&device, self.size, self.atlas_size)?;
        self.transfer(&mut replay)?;
        replay.draw(gfx)?;
        replay.capture()
    }
}

#[test]
fn opaque_target_presents_and_resizes_without_a_composition_tree() -> Result<(), WindowsError> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW};
    let device = D3dDevice::new(true)?;
    let mut gfx = Gfx::new(DWriteText::new()?, 128);
    // SAFETY: The hidden window and its swap chain are created and destroyed on this test thread.
    unsafe {
        let hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, windows::core::w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 320, 200, None, None, None, None)?;
        let mut renderer = D3dRenderer::windowed(&device, (320, 200), 128, WindowTarget::Opaque(hwnd))?;
        assert!(!renderer.supports_transparency());
        gfx.begin(syntra_gfx::render::Color::rgb(0x123456));
        renderer.draw(&mut gfx)?;
        renderer.resize(160, 96)?;
        renderer.draw(&mut gfx)?;
        assert_eq!(&renderer.replay_presented_frame(&mut gfx)?.rgba[..4], &[18, 52, 86, 255]);
        drop(renderer);
        DestroyWindow(hwnd)?;
    }
    Ok(())
}

#[test]
fn mismatched_atlas_sizes_reject_transfer_before_copying_resources() -> Result<(), WindowsError> {
    let device = D3dDevice::new(true)?;
    let mut source = D3dRenderer::offscreen(&device, (32, 32), 128)?;
    let mut next = D3dRenderer::offscreen(&device, (32, 32), 256)?;
    let mut gfx = Gfx::new(DWriteText::new()?, 128);
    let id = gfx.textures.insert(4, 1, 1, vec![255; 4]).unwrap();
    source.draw(&mut gfx)?;
    assert_eq!(source.transfer(&mut next).unwrap_err().code(), E_INVALIDARG);
    assert!(next.textures.is_empty());
    assert!(source.textures.contains_key(&id));
    Ok(())
}
