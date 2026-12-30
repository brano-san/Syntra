use syntra_gfx::{render::*, texture::*, testing::*, text::*};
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
fn background_previews_cannot_displace_visible_textures_between_frames() {
    let mut pool = TexturePool::new(12);
    let first = pool.insert_preview(1, 1, 1, vec![1; 4]).unwrap();
    let second = pool.insert_preview(2, 1, 1, vec![2; 4]).unwrap();
    for key in 3..103 {
        assert_eq!(pool.touch(1), Some(first));
        assert_eq!(pool.touch(2), Some(second));
        pool.upload::<()>(|_| Ok(())).unwrap();
        pool.begin_frame();
        assert_eq!(pool.insert_preview(key, 1, 2, vec![3; 8]), Err(TextureError::Budget));
        pool.insert_preview(key, 1, 1, vec![4; 4]).unwrap();
        assert_eq!(pool.bytes(), 12);
        assert!(!pool.evictions().any(|id| id == first || id == second));
    }
    pool.touch(2);
    pool.begin_frame();
    pool.insert_preview(200, 1, 2, vec![5; 8]).unwrap();
    assert_eq!(pool.get(1), None);
    assert_eq!(pool.get(2), Some(second));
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

struct Ligature(usize);
impl TextBackend for Ligature {
    fn shape(&mut self, _: &str, _: FontStyle, t: &mut ShapedText) {
        self.0 += 1;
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
    let mut g = Gfx::new(Ligature(0), 64);
    let s = FontStyle::new(FontFamily::Serif, 14., false);
    assert_eq!(g.caret_x("ffi", s, 1), 6.);
    assert_eq!(g.hit("ffi", s, 13.), 2);
    assert_eq!(g.text.0, 1);
}

#[test]
fn pinned_texture_prevents_destructive_replacement() {
    let mut pool = TexturePool::new(8);
    let id = pool.insert(1, 1, 1, vec![0; 4]).unwrap();
    pool.insert(2, 1, 1, vec![1; 4]).unwrap();
    pool.touch(2);
    assert_eq!(pool.insert(1, 1, 2, vec![1; 8]), Err(TextureError::Budget));
    assert_eq!(pool.get(1), Some(id));
}

#[test]
fn packed_masks_upload_once_and_match_interleaved_pixels() {
    let style = FontStyle::new(FontFamily::Ui, 10., false);
    let render = |mut gfx: Gfx<TestText>, packed| {
        let mut canvas = Canvas::new(40, 22);
        gfx.begin(Color::rgb(0x102030));
        gfx.text(1., 14., "Ax", style, Color::rgb(0xffffff), 39.);
        assert_eq!(gfx.uploads.data.len(), if packed { 50 } else { 200 });
        canvas.render(&mut gfx);
        assert!(gfx.uploads.masks.is_empty() && gfx.uploads.rects.is_empty() && gfx.uploads.data.is_empty());
        gfx.begin(Color::rgb(0x102030));
        gfx.text(1., 14., "Ax", style, Color::rgb(0xffffff), 39.);
        assert!(gfx.uploads.data.is_empty());
        canvas.render(&mut gfx);
        assert!(canvas.rgba.as_chunks::<4>().0.contains(&[255; 4]));
        canvas.rgba
    };
    assert_eq!(render(Gfx::new(TestText, 64), false), render(Gfx::with_mask_atlas(TestText, 64), true));
}

#[test]
fn atlas_never_reuses_live_slots() {
    let mut gfx = Gfx::new(TestText, 12);
    let s = FontStyle::new(FontFamily::Ui, 10., false);
    let color = Color::rgb(0xFFFFFF);
    for x in [0., 1.25, 2.5] {
        gfx.text(x, 10., "a", s, color, 12.);
    }
    assert!(gfx.atlas_full());
    assert_eq!(gfx.uploads.rects.len(), 2);
    gfx.begin(Color::default());
    assert!(gfx.atlas_reset);
    gfx.text(2.5, 10., "a", s, color, 12.);
    assert_eq!(gfx.uploads.rects.len(), 1);
}

#[test]
#[cfg(feature = "testing")]
fn software_png_roundtrip() {
    let path = std::env::temp_dir().join(format!("syntra-canvas-{}.png", std::process::id()));
    let mut canvas = Canvas::new(8, 8);
    let mut dl = DrawList::default();
    dl.round_rect(Rect::new(0., 0., 8., 8.), Color::rgba(0xabcdef80), 3.);
    canvas.draw(&dl);
    canvas.save_png(&path).unwrap();
    let encoded = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(encoded)).read_info().unwrap();
    let mut data = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.next_frame(&mut data).unwrap();
    assert_eq!(canvas.rgba, data);
}

#[test]
fn primitives_and_clip() {
    let mut dl = DrawList::default();
    let mut canvas = Canvas::new(32, 32);
    dl.shadow(Rect::new(4., 4., 24., 24.), Color::rgb(0x606060), 6., 4.);
    dl.round_rect(Rect::new(4., 4., 24., 24.), Color::rgb(0x2040ff), 6.);
    dl.outline(Rect::new(4., 4., 24., 24.), Color::rgb(0xffffff), 6., 2.);
    dl.confine(0, Rect::new(0., 0., 20., 32.));
    dl.polyline(&[], 0., Color::default());
    canvas.draw(&dl);
    let pixel = |x: usize, y: usize| canvas.rgba.as_chunks::<4>().0[y * 32 + x];
    assert!(pixel(16, 3)[3] > 0);
    assert_eq!(pixel(16, 4), [255; 4]);
    assert_eq!(pixel(16, 16), [32, 64, 255, 255]);
    assert_eq!(pixel(21, 16), [0; 4]);
    assert_ne!(pixel(4, 4), [255; 4]);
}

#[test]
fn oversized_shape_displaces_cache_and_counts_until_released() {
    let mut g = Gfx::new(TestText, 128);
    let style = FontStyle::new(FontFamily::Ui, 10., false);
    g.set_cache_budget(1024);
    g.measure("short", style);
    let bytes = g.shape(&"x".repeat(256), style).glyphs.capacity() * size_of::<ShapedGlyph>();
    assert!(bytes > 1024);
    assert_eq!(g.cache_bytes(), bytes);
    g.set_cache_budget(1024);
    assert_eq!(g.cache_bytes(), 0);
    g.measure(&"x".repeat(256), style);
    assert_eq!(g.cache_bytes(), 0);
}

#[test]
fn fractional_paths_keep_round_caps_and_vertical_fill_opacity() {
    let mut dl = DrawList::default();
    let mut canvas = Canvas::new(24, 24);
    let ink = Color::rgb(0x7090ff);
    dl.band((1.25, 8., 24.), (22.75, 8., 24.), ink, [0.18, 0.02]);
    dl.stroke_path(&[(3.5, 2.25), (18.5, 2.25), (18.5, 6.5)], 2., ink);
    assert_eq!(dl.instances.len(), 3);
    canvas.draw(&dl);
    let alpha = |x: usize, y: usize| canvas.rgba[(y * 24 + x) * 4 + 3];
    assert_eq!(alpha(3, 2), 255);
    assert_eq!(alpha(3, 3), 64);
    assert!((1..255).contains(&alpha(2, 2)));
    assert_eq!(alpha(18, 2), 255);
    assert_eq!(alpha(3, 8), 45);
    assert_eq!(alpha(3, 23), 6);
    assert_eq!(alpha(23, 16), 0);
}
