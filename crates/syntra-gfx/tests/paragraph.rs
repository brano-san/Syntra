use syntra_gfx::{paragraph::*, testing::*, text::*, render::*};
use unicode_segmentation::UnicodeSegmentation;

fn span(s: &str) -> Span {
    Span::new(0..s.len(), FontStyle::new(FontFamily::Ui, 10., false), Color::rgb(0xeeeeee))
}

#[test]
fn budget_is_local_even_without_wrapping() {
    let s = "x".repeat(10 << 20);
    let spans = [span(&s)];
    let mut gfx = Gfx::new(TestText, 64);
    let mut p = TextLayout::new(100., 20., 30., false);
    assert!(!p.step(&mut gfx, &s, &spans, 0));
    for n in 1..=4 {
        assert!(!p.step(&mut gfx, &s, &spans, 2048));
        assert_eq!(p.processed_bytes(), 2048 * n);
    }
    assert!(p.lines().is_empty());
    assert_eq!(p.runs().len(), 2);
}

#[test]
fn wraps_at_words_and_never_splits_emoji() {
    let s = "one two 👩‍👩‍👦abcdef\r\n\n";
    let spans = [span(s)];
    let mut gfx = Gfx::new(TestText, 128);
    for step in [1, 5, 500] {
        let mut p = TextLayout::new(24., 16., 24., true);
        while !p.step(&mut gfx, s, &spans, step) {}
        assert_eq!(p.lines().iter().map(|l| &s[l.range.clone()]).collect::<Vec<_>>(), ["one ", "two ", "👩‍👩‍👦", "abcd", "ef", "", ""]);
        assert_eq!(p.height(), 112.);
        for line in p.lines() {
            for offset in [line.range.start, line.range.end] {
                assert!(offset == s.len() || s.grapheme_indices(true).any(|(i, _)| i == offset));
            }
        }
    }
}

#[test]
fn tabs_rtl_selection_and_clipped_decorations() {
    let s = "a\tb\nאבג";
    let mut link = span(s);
    link.link = Some(7);
    link.underline = true;
    link.strike = true;
    link.background = Some(Color::rgb(0xff0000));
    let spans = [link];
    let mut gfx = Gfx::new(TestText, 128);
    let mut p = TextLayout::new(12., 16., 24., false);
    assert!(p.step(&mut gfx, s, &spans, 8192));
    assert_eq!(p.caret(2, false).x, 24.);
    assert_eq!(p.link_at(&spans, 29., 5.), Some(7));
    assert_eq!(p.link_at(&spans, 31., 5.), None);
    assert_eq!(p.caret(4, false).x, 18.);
    assert_eq!(p.hit(s, 0., 20.).0, s.len());
    assert_eq!(p.selection(4..8), [Rect::new(6., 16., 12., 16.)]);
    gfx.dl.set_clip(Some(Rect::new(0., 0., 10., 32.)));
    p.draw(&mut gfx, s, &spans, 0., 0., 1..2);
    assert_eq!(gfx.dl.instances.len(), 6);
    let mut c = Canvas::new(32, 32);
    c.render(&mut gfx);
    assert!(c.rgba[..32 * 16 * 4].iter().all(|&b| b == 0));
    assert!(c.rgba[32 * 16 * 4..].contains(&255));
}

#[test]
fn mixed_directions_and_styles() {
    let s = "ab אב cd";
    let mut a = span(s);
    a.range.end = 5;
    let mut b = span(s);
    b.range.start = 5;
    b.style.bold = true;
    let spans = [a, b];
    let mut gfx = Gfx::new(TestText, 128);
    let mut p = TextLayout::new(80., 16., 24., true);
    assert!(p.step(&mut gfx, s, &spans, 8192));
    assert_eq!(p.caret(5, false).x, 24.);
    assert_eq!(p.hit(s, 24., 0.).0, 5);
    assert_eq!(p.selection(0..5), [Rect::new(0., 0., 18., 16.), Rect::new(24., 0., 6., 16.)]);
}

#[test]
fn cached_wrap_keeps_both_caret_positions() {
    let mut gfx = Gfx::new(TestText, 128);
    let mut layout = TextLayout::new(12., 16., 24., true);
    assert_eq!(layout.heap_bytes(), 0);
    {
        let s = String::from("abcd");
        assert!(layout.step(&mut gfx, &s, &[span(&s)], 32));
    }
    assert!(layout.heap_bytes() > 0);
    assert_eq!(layout.row_of(2), 1);
    for (x, y, after) in [(12., 0., true), (0., 16., false)] {
        assert_eq!(layout.hit("abcd", x, y), (2, after));
        assert_eq!(layout.caret(2, after), Rect::new(x, y, 1., 16.));
    }
}
