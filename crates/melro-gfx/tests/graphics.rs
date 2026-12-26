use melro_gfx::{render::*, texture::*, testing::*, text::*};
#[test]
fn runs_survive_reordering_and_composite() {
    let mut gfx = Gfx::new(TestText, 64);
    let r = Rect::new(0., 0., 12., 12.);
    let red = gfx.textures.insert(1, 1, 1, vec![255, 0, 0, 255]).unwrap();
    let blue = gfx.textures.insert(2, 1, 1, vec![0, 0, 255, 255]).unwrap();
    gfx.image(1, r);
    gfx.image(1, r);
    gfx.image(2, r);
    gfx.dl.beneath(2, |dl| dl.rect(r, Color::rgb(0)));
    gfx.dl.set_clip(Some(Rect::new(0., 0., 1., 1.)));
    gfx.image(1, r);
    let runs = gfx.dl.batches().collect::<Vec<_>>();
    assert_eq!(runs[0].range, 0..2);
    assert_eq!(runs.iter().map(|b| b.texture).collect::<Vec<_>>(), [Some(red), None, Some(blue), Some(red)]);
    let mut c = Canvas::new(12, 12);
    c.render(&mut gfx);
    assert_eq!(&c.rgba[..8], &[255, 0, 0, 255, 0, 0, 255, 255]);
    c.render(&mut gfx);
    assert_eq!(c.rgba[0], 255);
}

#[test]
fn residency_and_eviction() {
    let mut p = TexturePool::new(8);
    let a = p.insert(1, 1, 1, vec![0; 4]).unwrap();
    let b = p.insert(2, 1, 1, vec![0; 4]).unwrap();
    assert!(p.upload(|_| Err(1)).is_err());
    let mut n = 0;
    p.upload::<()>(|_| {
        n += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(n, 2);
    p.upload::<()>(|_| panic!()).unwrap();
    p.touch(1);
    p.insert(3, 1, 1, vec![1; 4]).unwrap();
    assert_eq!(p.evictions().collect::<Vec<_>>(), [b]);
    p.touch(3);
    assert_eq!(p.insert(4, 1, 1, vec![1; 4]), Err(TextureError::Budget));
    assert_eq!(p.get(1), Some(a));
    p.begin_frame();
    p.insert(4, 1, 1, vec![1; 4]).unwrap();
    assert_eq!(p.get(1), None);
    assert_eq!(p.device_lost().len(), 2);
    assert_eq!(p.bytes(), 0);
    assert_eq!(p.get(4), None);
}
#[test]
fn cache_budget_and_clusters() {
    let mut g = Gfx::new(TestText, 128);
    let style = FontStyle::new(FontFamily::Ui, 10., false);
    g.set_cache_budget(1024);
    for i in 0..100 {
        g.measure(&format!("abc{i}"), style);
        assert!(g.cache_bytes() <= 1024);
    }
    assert!(g.cache_bytes() > 0);
    let s = "é👩‍🚀";
    assert_eq!(g.hit(s, style, 6.), 3);
    assert_eq!(g.caret_x(s, style, 5), 6.);
    assert_eq!(g.caret_x("אב", style, 0), 12.);
    assert_eq!(g.hit("אב", style, 0.), 4);
    g.set_cache_budget(0);
    g.text(0., 10., s, style, Color::rgb(0xffffff), 9.);
    assert_eq!(g.cache_bytes(), 0);
    let mut c = Canvas::new(20, 20);
    c.render(&mut g);
    assert!(c.rgba.contains(&255));
}

struct Ligature;
impl TextBackend for Ligature {
    fn shape(&mut self, _: &str, _: FontStyle, t: &mut ShapedText) {
        t.width = 18.;
        t.glyphs.push(ShapedGlyph { advance: 18., ..Default::default() });
    }
    fn rasterize(&mut self, _: GlyphKey, _: &mut GlyphBitmap) -> bool {
        false
    }
    fn metrics(&mut self, _: FontStyle) -> FontMetrics {
        FontMetrics::default()
    }
}
#[test]
fn ligature_has_internal_stops() {
    let mut g = Gfx::new(Ligature, 64);
    let s = FontStyle::new(FontFamily::Serif, 14., false);
    assert_eq!(g.caret_x("ffi", s, 1), 6.);
    assert_eq!(g.hit("ffi", s, 13.), 2);
}
