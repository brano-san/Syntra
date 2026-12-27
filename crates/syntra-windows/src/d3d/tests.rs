use super::*;
use crate::DWriteText;

impl D3dRenderer {
    pub(crate) fn replay_presented_frame(&self, gfx: &mut Gfx<DWriteText>) -> Result<Rgba, WindowsError> {
        let present = self.present.as_ref().unwrap();
        assert!(present.shown);
        let swap = &present.chain.as_ref().unwrap().swap;
        // SAFETY: The presentation owns this live chain throughout the descriptor query.
        let desc = unsafe { swap.GetDesc1()? };
        assert_eq!(desc.AlphaMode, if self.supports_transparency() { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE });
        assert!(self.rtv.is_some());
        assert!(gfx.uploads.rects.is_empty());
        assert!(gfx.uploads.masks.is_empty());
        assert!(gfx.textures.upload(|_| Err(())).is_ok());
        let device = D3dDevice { gpu: self.dev.clone() };
        let mut replay = Self::offscreen(&device, self.size, self.atlas_size)?;
        self.transfer(&mut replay)?;
        replay.draw(gfx)?;
        replay.capture()
    }
}

#[test]
fn mask_atlas_grows_without_losing_cached_glyphs_and_matches_rgba() -> Result<(), WindowsError> {
    use syntra_gfx::text::{FontFamily, FontStyle};
    let device = D3dDevice::new(true)?;
    let size = (620, 160);
    let mut compact = Gfx::with_mask_atlas(DWriteText::new()?, 512);
    let mut rgba = Gfx::new(DWriteText::new()?, 512);
    let mut compact_gpu = D3dRenderer::offscreen(&device, size, 512)?;
    let mut rgba_gpu = D3dRenderer::offscreen(&device, size, 512)?;
    let draw = |gfx: &mut Gfx<DWriteText>, more: bool| {
        gfx.begin(Color::rgb(0x102030));
        gfx.text(3., 25., "Привет, Syntra!", FontStyle::new(FontFamily::Ui, 18., false), Color::rgb(0xffffff), 600.);
        if more {
            gfx.text(4., 128., "W 🙂", FontStyle::new(FontFamily::Ui, 94., true), Color::rgb(0xffcc00), 600.);
        }
    };
    for more in [false, true, true] {
        draw(&mut compact, more);
        draw(&mut rgba, more);
        if !more {
            assert!(compact.uploads.rects.is_empty());
            assert!(!compact.uploads.masks.is_empty());
            assert_eq!(compact.uploads.data.len() * 4, rgba.uploads.data.len());
        }
        compact_gpu.draw(&mut compact)?;
        rgba_gpu.draw(&mut rgba)?;
        let rows = compact_gpu.masks.as_ref().unwrap().rows;
        assert_eq!(rows > 64, more);
        assert_eq!(compact_gpu.colors.is_some(), more);
        let actual = compact_gpu.capture()?;
        let expected = rgba_gpu.capture()?;
        assert!(actual.rgba == expected.rgba);
    }
    Ok(())
}

#[test]
fn interleaved_lcd_samples_alpha_independently_of_red() -> Result<(), WindowsError> {
    let device = D3dDevice::new(true)?;
    let mut gfx = Gfx::new(DWriteText::new()?, 128);
    let mut gpu = D3dRenderer::offscreen(&device, (1, 1), 128)?;
    gfx.begin(Color::rgb(0x000000));
    gfx.uploads.rects.push((Slot { x: 0, y: 0, w: 1, h: 1 }, 0));
    gfx.uploads.data.extend([0, 170, 64, 255]);
    gfx.dl.lcd_glyph(syntra_gfx::render::Rect::new(0., 0., 1., 1.), [0., 0., 1. / 128., 1. / 128.], Color::rgb(0xffffff));
    gpu.draw(&mut gfx)?;
    assert_eq!(gpu.capture()?.rgba, [255; 4]);
    Ok(())
}

#[test]
fn atlas_upload_rejects_bad_bounds_and_short_pixel_buffers() {
    let slot = Slot { x: 8, y: 1, w: 4, h: 2 };
    assert_eq!(upload_pitch(slot, (12, 3), 8, 1), Some(4));
    assert_eq!(upload_pitch(slot, (12, 3), 32, 4), Some(16));
    assert_eq!(upload_pitch(slot, (12, 3), 7, 1), None);
    assert_eq!(upload_pitch(slot, (12, 3), 31, 4), None);
    assert_eq!(upload_pitch(slot, (11, 3), 32, 4), None);
    assert_eq!(upload_pitch(slot, (12, 2), 8, 1), None);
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
        renderer.release_idle_buffers();
        assert!(renderer.waitable().is_some());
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
