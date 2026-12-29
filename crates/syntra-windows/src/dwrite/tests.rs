#![allow(clippy::unwrap_used)]

use super::*;
use std::time::Instant;

const LABEL: &str = "Новый чат 123 Syntra";

#[test]
fn ascii_clusters_do_not_reuse_unicode_byte_offsets() {
    let style = FontStyle::new(FontFamily::Ui, 16., false);
    let mut backend = DWriteText::new().unwrap();
    let mut shaped = ShapedText::default();
    for text in ["Ab 123", "Я🙂9", "Ab 123", "В 42"] {
        backend.shape(text, style, &mut shaped);
        let cluster = shaped.glyphs.last().unwrap().cluster as usize;
        assert_eq!(cluster, text.len() - 1);
        let shaping = backend.collector.0.get().unwrap().borrow();
        assert_eq!(shaping.byte_of.is_empty(), text.is_ascii());
        if text.is_ascii() {
            assert!(shaped.glyphs.iter().enumerate().all(|(byte, glyph)| glyph.cluster as usize == byte));
        }
    }
}

fn probe_every_glyph(backend: &mut DWriteText) {
    for face in &mut backend.collector.0.get().unwrap().borrow_mut().faces {
        face.color = true;
    }
}

#[test]
fn cached_face_color_preserves_glyph_masks_and_color_layers() {
    let mut backend = DWriteText::new().unwrap();
    let mut shaped = ShapedText::default();
    let mut keys = Vec::new();
    for (family, sample) in [(FontFamily::Ui, LABEL), (FontFamily::Icons, "\u{E700}\u{E710}"), (FontFamily::Mono, "let x = 1;"), (FontFamily::Ui, "A😀🚀文م")] {
        let style = FontStyle::new(family, 16., false);
        backend.shape(sample, style, &mut shaped);
        assert!(shaped.width > 0. && !shaped.glyphs.is_empty());
        for glyph in &shaped.glyphs {
            for subpx in 0..4 {
                keys.push(GlyphKey { font: glyph.font, id: glyph.id, size_q: style.size_q, subpx, ..Default::default() });
            }
        }
    }
    let rasterize = |backend: &mut DWriteText| {
        let mut bitmap = GlyphBitmap::default();
        keys.iter()
            .map(|&key| {
                assert!(backend.rasterize(key, &mut bitmap));
                bitmap.clone()
            })
            .collect::<Vec<_>>()
    };
    let cached = rasterize(&mut backend);
    probe_every_glyph(&mut backend);
    let reference = rasterize(&mut backend);
    for (&key, (actual, expected)) in keys.iter().zip(cached.iter().zip(&reference)) {
        let bounds = |b: &GlyphBitmap| (b.left, b.top, b.width, b.height, b.color, b.lcd);
        assert_eq!(bounds(actual), bounds(expected), "{key:?}");
        assert_eq!(actual.data, expected.data, "{key:?}");
    }
}

fn first_label(always_probe: bool) {
    let start = Instant::now();
    let fonts = DWriteText::fonts().unwrap();
    let collected = Instant::now();
    let mut backend = DWriteText::with_fonts(fonts);
    let selected = Instant::now();
    let mut shaped = ShapedText::default();
    let mut bitmap = GlyphBitmap::default();
    let style = FontStyle::new(FontFamily::Ui, 14., false);
    backend.metrics(style);
    backend.shape(LABEL, style, &mut shaped);
    let layout = Instant::now();
    if always_probe {
        probe_every_glyph(&mut backend);
    }
    let before = Instant::now();
    for glyph in &shaped.glyphs {
        assert!(backend.rasterize(GlyphKey { font: glyph.font, id: glyph.id, size_q: style.size_q, ..Default::default() }, &mut bitmap));
    }
    let end = Instant::now();
    assert!(!shaped.glyphs.is_empty());
    println!("fonts={:?} families={:?} layout={:?} raster={:?} total={:?}", collected - start, selected - collected, layout - selected, end - before, end - start);
}

#[test]
#[ignore = "run alone in a fresh process for DirectWrite startup timings"]
fn startup() {
    first_label(false);
}

#[test]
#[ignore = "run alone in a fresh process for the unconditional color lookup baseline"]
fn startup_probe_every_glyph() {
    first_label(true);
}

#[test]
fn installed_families_are_separate_from_symbols_and_survive_missing_fonts() {
    let mut backend = DWriteText::new().unwrap();
    let names = backend.families();
    eprintln!("{} installed font families", names.len());
    assert!(names.len() > 3);
    let alternative = names.iter().find(|f| f.as_str() == "Arial").unwrap_or(&names[1]);
    let mut shape = ShapedText::default();
    let icons = FontStyle::new(FontFamily::Icons, 16., false);
    backend.shape("\u{e710}", icons, &mut shape);
    let symbol = (shape.glyphs[0].font, shape.glyphs[0].id);
    assert!(backend.set_reading_family(alternative));
    assert!(backend.set_ui_family(alternative));
    assert!(backend.set_mono_family(alternative));
    for family in [FontFamily::Reading, FontFamily::Ui, FontFamily::Mono] {
        backend.shape("Аа 0O 1Il 🙂", FontStyle::new(family, 16., false), &mut shape);
        assert!(shape.glyphs.len() >= 10 && shape.width > 0.);
    }
    backend.shape("\u{e710}", icons, &mut shape);
    assert_eq!(symbol, (shape.glyphs[0].font, shape.glyphs[0].id));
    assert!(!backend.set_reading_family("Missing Syntra font 🚫"));
    assert!(!backend.set_ui_family("Missing Syntra font 🚫"));
    assert!(!backend.set_mono_family("Missing Syntra font 🚫"));
    backend.shape(LABEL, FontStyle::new(FontFamily::Reading, 16., false), &mut shape);
    assert!(shape.width > 0.);
}
