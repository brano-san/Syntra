#![cfg(target_os = "linux")]
use syntra_gfx::a11y::Tree;
use syntra_gfx::input::{Event, HitArea};
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use syntra_gfx::text::{Gfx, TextBackend, FontFamily, FontStyle, GlyphBitmap, GlyphKey, ShapedText};
use syntra_linux::{LinuxError, LinuxText, render_offscreen};
use std::sync::Arc;
use std::time::Duration;

#[path = "../examples/playground/scene.rs"]
mod scene;

struct Layers(u32);
impl Application for Layers {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn event(&mut self, _: Event, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        self.0 += 1;
        assert_eq!((info.width, info.height, info.scale), (16., 12., 1.5));
        assert!(g.dl.instances.is_empty());
        assert!(g.supports_transparency);
        g.dl.clear = Color::rgba(0x10203080);
        g.dl.rect(Rect::new(8., 6., 8., 6.), Color::rgba(0xff000080));
        if self.0 == 1 {
            assert!(g.textures.insert(1, 1, 1, vec![255, 0, 0, 255]).is_ok());
            assert!(g.textures.insert(2, 1, 1, vec![0, 255, 0, 128]).is_ok());
        }
        assert!(g.image(1, Rect::new(0., 0., 16., 6.)));
        g.dl.rect(Rect::new(2., 0., 12., 6.), Color::rgb(0x0000ff));
        assert!(g.image(2, Rect::new(4., 0., 8., 6.)));
        g.dl.set_clip(Some(Rect::new(8., 0., 1., 6.)));
        assert!(g.image(1, Rect::new(4., 0., 8., 6.)));
        FrameOutcome { next: (self.0 == 1).then_some(Duration::ZERO), ime: None }
    }
}
#[test]
fn rejects_bad_sizes_before_initialization() {
    for (w, h, k) in [(0, 1, 1.), (1, 0, 1.), (1, 1, 0.), (1, 1, f32::NAN), (1, 1, f32::INFINITY)] {
        assert!(matches!(render_offscreen(&mut Layers(0), w, h, k), Err(LinuxError::InvalidSize)));
    }
}

#[test]
fn surfaceless_order_clipping_alpha_and_top_down_readback() -> Result<(), LinuxError> {
    let mut scene = Layers(0);
    let frame = render_offscreen(&mut scene, 16, 12, 1.5)?;
    assert_eq!(scene.0, 2);
    assert_eq!((frame.width, frame.height, frame.pixels.len()), (16, 12, 16 * 12 * 4));
    let px = |x: usize, y: usize| &frame.pixels[(16 * y + x) * 4..][..4];
    assert_eq!(px(1, 3), [255, 0, 0, 255]);
    assert_eq!(px(3, 3), [0, 0, 255, 255]);
    assert_eq!(px(5, 3), [0, 128, 127, 255]);
    assert_eq!(px(8, 3), [255, 0, 0, 255]);
    assert_eq!(px(1, 8), [16, 32, 48, 128]);
    assert_eq!(px(9, 8), [175, 11, 16, 192]);
    Ok(())
}
#[test]
fn playground_readback() -> Result<(), LinuxError> {
    let mut scene = scene::Playground::default();
    for scale in [1., 1.25, 2.] {
        let frame = render_offscreen(&mut scene, (1200. * scale) as u32, (550. * scale) as u32, scale)?;
        assert!(frame.pixels.as_chunks::<4>().0.iter().filter(|p| p[0] < 100).count() > 15000);
    }
    Ok(())
}
#[test]
fn shaping_preserves_style_faces_and_byte_offsets() -> Result<(), LinuxError> {
    let mut backend = LinuxText::new()?;
    let mut shaped = ShapedText::default();
    let mut key = GlyphKey::default();
    let mut out = GlyphBitmap::default();
    let mut faces = Vec::new();
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut style = FontStyle::new(FontFamily::Ui, 24., bold);
        style.italic = italic;
        let s = "A Ж 中文 العربية 🌄";
        backend.shape(s, style, &mut shaped);
        assert!(shaped.width > 0.);
        assert!(shaped.glyphs.iter().all(|g| s.is_char_boundary(g.cluster as usize)));
        assert!(shaped.glyphs.iter().any(|g| g.rtl));
        let g = shaped.glyphs[0];
        assert!(!faces.contains(&g.font));
        faces.push(g.font);
        key = GlyphKey { font: g.font, id: g.id, size_q: style.size_q, ..key };
        assert!(backend.rasterize(key, &mut out));
        assert!(out.data.iter().any(|&v| v > 0));
    }
    let old = out.data.clone();
    let icons = FontStyle::new(FontFamily::Icons, 24., false);
    backend.shape("\u{e76b}\u{e76c}\u{e70d}\u{e70e}\u{e8bb}\u{e710}\u{e721}\u{e713}\u{e718}\u{e8b7}\u{e71a}\u{e724}\u{e723}\u{e8c8}\u{e73e}\u{e7ba}\u{e81c}\u{e89f}\u{e8c4}", icons, &mut shaped);
    assert_eq!(shaped.glyphs.len(), 19);
    for glyph in &shaped.glyphs {
        assert_ne!(glyph.id, 0);
        assert_eq!(glyph.font, shaped.glyphs[0].font);
        assert!(backend.rasterize(GlyphKey { id: glyph.id, font: glyph.font, ..key }, &mut out));
        assert!(out.data.iter().any(|&v| v > 0));
    }
    assert!(backend.rasterize(key, &mut out));
    assert_eq!(old, out.data);
    assert!(!backend.rasterize(GlyphKey { font: u16::MAX, ..key }, &mut out));
    Ok(())
}
