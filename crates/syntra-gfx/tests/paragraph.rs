use syntra_gfx::{paragraph::*, testing::*, text::*, render::*};
use unicode_segmentation::UnicodeSegmentation;

fn span(s: &str) -> Span {
    Span::new(0..s.len(), FontStyle::new(FontFamily::Ui, 10., false), Color::rgb(0xeeeeee))
}

#[test]
fn line_carets_match_individual_grapheme_queries_across_runs_and_wraps() {
    let mut gfx = Gfx::new(TestText, 128);
    for s in ["", "one two\n\n", "fi\t123\r\nПривет 👍🏻 👨‍👨‍👧‍👦", "אבג world إختبار 42 абв", "e\u{301} x"] {
        for width in [24., 240.] {
            let mut p = TextLayout::new(width, 16., 24., true);
            assert!(p.step(&mut gfx, s, &[span(s)], usize::MAX));
            for (row, line) in p.lines().iter().enumerate() {
                let mut actual = Vec::new();
                p.line_carets(row, |byte, rect| actual.push((byte, rect)));
                actual.sort_unstable_by_key(|&(byte, _)| byte);
                let bytes = s[line.range.clone()].grapheme_indices(true).map(|(i, _)| line.range.start + i);
                let expected: Vec<_> = bytes.chain([line.range.end]).map(|b| (b, p.caret(b, false))).collect();
                assert_eq!(actual, expected, "{s:?} row {row}");
            }
        }
    }
}

#[test]
fn layout_restart_keeps_buffers_and_resets_partial_and_finished_lines() {
    let mut gfx = Gfx::new(TestText, 128);
    let mut p = TextLayout::new(240., 16., 24., true);
    for limit in [19, usize::MAX] {
        let original = "one two\nthree four five six seven";
        p.step(&mut gfx, original, &[span(original)], limit);
        let capacity = p.heap_bytes();
        p = p.restart(30., 20., 12., true);
        assert!(p.lines().is_empty() && p.runs().is_empty());
        assert_eq!(p.processed_bytes(), 0);
        assert_eq!(p.heap_bytes(), capacity);
        let text = "a\tb\nאבג";
        let mut fresh = TextLayout::new(30., 20., 12., true);
        for layout in [&mut fresh, &mut p] {
            assert!(layout.step(&mut gfx, text, &[span(text)], usize::MAX));
        }
        assert_eq!(p.height(), fresh.height());
        for (byte, _) in text.char_indices() {
            assert_eq!(p.caret(byte, false), fresh.caret(byte, false));
        }
        p = p.restart(240., 16., 24., true);
    }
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
fn wrapped_direction_survives_steps_and_resume() {
    let mut gfx = Gfx::new(TestText, 128);
    let mut layout = TextLayout::new(54., 16., 24., true);
    let text = "אבגדוזח ABC אבגד ABC אבגד ABC אבגד ABC אבגד";
    for (i, s) in [text.to_owned(), format!("{text} ABC אבגד\nABC אבגד")].into_iter().enumerate() {
        if i == 1 {
            assert!(layout.resume(text.len(), &s));
        }
        while !layout.step(&mut gfx, &s, &[span(&s)], 5) {}
        assert!(layout.lines().len() >= 5);
        for line in &layout.lines()[1..] {
            let run = &layout.runs()[line.runs.start];
            assert!(s[line.range.clone()].starts_with("ABC"));
            assert_eq!(s[run.range.clone()].starts_with("ABC"), s[..line.range.start].ends_with('\n'));
        }
    }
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
