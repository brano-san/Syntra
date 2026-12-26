use super::*;
use crate::DWriteText;

impl D3dRenderer {
    pub(crate) fn replay_presented_frame(&self, gfx: &mut Gfx<DWriteText>) -> Result<Rgba, WindowsError> {
        assert!(self.present.as_ref().is_some_and(|present| present.shown));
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
