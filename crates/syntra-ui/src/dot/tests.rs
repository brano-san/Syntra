#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use crate::theme::{DARK, LIGHT};
use std::time::Instant;
use syntra_gfx::testing::{Canvas, TestText};
use syntra_gfx::text::Gfx;

fn frame(term: &Terminal) -> Frame {
    let State::Frame(f) = term.snapshot() else { panic!() };
    f
}

#[test]
fn detects_only_the_ready_empty_codex_composer() {
    let rule = "─".repeat(64);
    let initial = format!("\x1b[2;1H  >_ OpenAI Codex (v0.177.4)\x1b[8;1H{rule}\x1b[9;1H› \x1b[2mAsk Codex to do anything\x1b[m  \x1b[10;1H{rule}\x1b[11;1H  local · ~/project\x1b[12;1H  ← for agents · ? for shortcuts  1 warning\x1b[9;3H");
    let mut term = Terminal::new(12, 64);
    term.process(initial.as_bytes());
    assert!(frame(&term).empty_codex_prompt());
    term.process(b"\x1b[8;1H\x1b[K\x1b[10;1H\x1b[K    \x1b[9;3H");
    assert!(frame(&term).empty_codex_prompt());
    term.process(b"\x1b[8;1Htext\x1b[9;3H");
    assert!(!frame(&term).empty_codex_prompt());
    for edit in ["\x1b[?25l", "\x1b[9;4H", "\x1b[9;1H› typed input\x1b[K\x1b[9;3H", "\x1b[8;35H \x1b[9;3H", "\x1b[10;1H\x1b[K\x1b[9;3H", "\x1b[2;1Hother TUI\x1b[K\x1b[9;3H", "\x1b[12;1H  ? for shortcuts\x1b[K\x1b[9;3H", "\x1b[12;1H  ← for agents\x1b[K\x1b[9;3H"] {
        let mut term = Terminal::new(12, 64);
        term.process(initial.as_bytes());
        term.process(edit.as_bytes());
        assert!(!frame(&term).empty_codex_prompt());
    }
}

#[test]
fn dot_launch_accepts_the_signed_in_banner_above_the_version_header() {
    let mut term = Terminal::new(24, 80);
    term.process("\x1b[2;1H  Startup banner\x1b[10;1H  >_ OpenAI Codex (v0.177.4)\x1b[21;1H› Ask Codex to do anything\x1b[24;1H  ← for agents · ? for shortcuts\x1b[21;3H".as_bytes());
    assert!(frame(&term).empty_codex_prompt());
    term.process("\x1b[21;1H› /dot\x1b[K\x1b[19;1H› /dot  open your Dot conversation\x1b[21;7H".as_bytes());
    assert!(frame(&term).selected_dot_command());
    for edit in ["\x1b[10;1H\x1b[K", "\x1b[10;1H  >_ OpenAI Codex (version)\x1b[K", "\x1b[10;1H  >_ OpenAI Codex (v0.177.4) extra", "\x1b[10;1H\x1b[K\x1b[18;1H  >_ OpenAI Codex (v0.177.4)"] {
        term.process(format!("{edit}\x1b[21;7H").as_bytes());
        assert!(!frame(&term).selected_dot_command());
    }
}

#[test]
fn terminal_reassembles_partial_sequences_and_bounds_responses() {
    let mut term = Terminal::new(5, 25);
    for b in "Привет界\x1b[3;4H\x1b[6".bytes() {
        assert!(term.process(&[b]).is_empty());
    }
    assert_eq!(frame(&term).plain_text(), "Привет界");
    assert_eq!(term.process(b"n\x1b[5n\x1b[c"), b"\x1b[3;4R\x1b[0n\x1b[?1;2c");
    assert!(term.process(b"\x1b]52;c;?\x07\x1b]52;c;dGVzdA==\x1b\\\x1b]2;ignored title\x07\x1b[8;100;100t\x1b[?6n").is_empty());
    assert_eq!(frame(&term).plain_text(), "Привет界");
    assert_eq!(frame(&term).cursor(Rect::new(5., 8., 250., 100.)), Some(Rect::new(35., 48., 10., 20.)));
    let replies = term.process(&b"\x1b[6n".repeat(8192));
    assert!(replies.len() <= INPUT_BYTES && replies.ends_with(b"\x1b[3;4R"));
}

#[test]
fn resize_and_alternate_screen_do_not_mutate_old_snapshots_or_log_text() {
    let mut term = Terminal::new(0, 0);
    assert_eq!(frame(&term).0.size(), dimensions(2, 2));
    term.resize(10, 40);
    term.process(b"private-text");
    let old = frame(&term);
    assert!(!format!("{:?}", term.snapshot()).contains("private-text"));
    term.process(b"\x1b[?1049h\x1b[?25lDot");
    assert_eq!(frame(&term).plain_text(), "Dot");
    assert!(frame(&term).cursor(Rect::new(0., 0., 200., 100.)).is_none());
    term.process(b"\x1b[?1049l");
    assert_eq!(frame(&term).plain_text(), "private-text");
    term.resize(u16::MAX, u16::MAX);
    assert_eq!(old.plain_text(), "private-text");
    assert_eq!(old.0.size(), dimensions(10, 40));
    assert_eq!(frame(&term).0.size(), dimensions(MAX_ROWS, MAX_COLS));
    assert!(frame(&term).bytes() < 2 * 1024 * 1024);
}

#[test]
fn plain_and_bracketed_paste_never_echo_control_sequences_or_submit() {
    let mut term = Terminal::new(12, 45);
    for bracketed in [false, true] {
        if bracketed {
            term.process(b"\x1b[?2004h");
        }
        let frame = frame(&term);
        for value in ["", "close\x1b[201~\r", "\u{9b}201~", "\0", "x\u{7f}", "\x03", &"x".repeat(INPUT_BYTES + 1)] {
            assert!(frame.paste(value).is_none() && frame.text(value).is_none());
        }
        let input = frame.paste("private\r\nстрока\tend\r").unwrap();
        assert!(!format!("{input:?}").contains("private"));
        let expected = if bracketed { "\x1b[200~private\nстрока\tend\n\x1b[201~" } else { "private строка end " };
        assert_eq!(input.into_bytes(), expected.as_bytes());
        assert!(frame.text("send\n").is_none());
        assert_eq!(frame.text("Привет!").unwrap().into_bytes(), "Привет!".as_bytes());
    }
}

#[test]
fn keys_use_terminal_modes_and_do_not_duplicate_text_input() {
    let mut term = Terminal::new(12, 45);
    let base = frame(&term);
    assert!(base.key(Key::Char('x'), Mods::NONE).is_none());
    assert!(base.key(Key::Space, Mods::NONE).is_none());
    assert_eq!(base.key(Key::Enter, Mods::NONE).unwrap().into_bytes(), b"\r");
    assert_eq!(base.key(Key::Enter, Mods::SHIFT).unwrap().into_bytes(), b"\n");
    assert_eq!(base.key(Key::Char('C'), Mods::CTRL).unwrap().into_bytes(), b"\x03");
    assert_eq!(base.key(Key::Char('B'), Mods { alt: true, ..Mods::NONE }).unwrap().into_bytes(), b"\x1bb");
    assert_eq!(base.key(Key::Tab, Mods::SHIFT).unwrap().into_bytes(), b"\x1b[Z");
    assert_eq!(base.key(Key::Left, Mods::NONE).unwrap().into_bytes(), b"\x1b[D");
    assert_eq!(base.key(Key::Right, Mods::CTRL).unwrap().into_bytes(), b"\x1b[1;5C");
    term.process(b"\x1b[?1h");
    assert_eq!(frame(&term).key(Key::Left, Mods::NONE).unwrap().into_bytes(), b"\x1bOD");
}

#[test]
fn pointer_reports_use_one_based_coordinates_only_in_requested_modes() {
    let area = Rect::new(10., 20., 200., 100.);
    let mut term = Terminal::new(5, 20);
    let inactive = frame(&term);
    assert!(inactive.mouse(area, 10., 20., MouseButton::Left, true, Mods::NONE).is_none());
    assert!(inactive.scroll(area, 30., 40., 1., Mods::NONE).is_none());
    term.process(b"\x1b[?1002h\x1b[?1006h");
    let f = frame(&term);
    assert!(f.mouse(area, 210., 20., MouseButton::Left, true, Mods::NONE).is_none());
    assert_eq!(f.mouse(area, 10., 20., MouseButton::Left, true, Mods::NONE).unwrap().into_bytes(), b"\x1b[<0;1;1M");
    assert_eq!(f.mouse(area, 209., 119., MouseButton::Right, false, Mods::CTRL).unwrap().into_bytes(), b"\x1b[<18;20;5m");
    assert_eq!(f.scroll(area, 30., 40., -1., Mods::NONE).unwrap().into_bytes(), b"\x1b[<65;3;2M");
    assert!(f.motion(area, 10., 20., None, Mods::NONE).is_none());
    assert_eq!(f.motion(area, 10., 20., Some(MouseButton::Left), Mods::SHIFT).unwrap().into_bytes(), b"\x1b[<36;1;1M");
}

#[test]
fn draw_preserves_colors_cell_alignment_and_clips_to_panel_at_both_scales() {
    for (palette, scale) in [(DARK, 1.), (LIGHT, 1.5)] {
        let mut gfx = Gfx::new(TestText, 512);
        gfx.begin(palette.background);
        let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut gfx, palette, scale, text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None };
        let area = Rect::new(10., 5., 210., 128.);
        assert_eq!(viewport(&mut ui, area), area);
        let large = viewport(&mut ui, Rect::new(20., 30., 5000., 4000.));
        assert_eq!((large.x, large.y), (20., 30.));
        assert!(large.w < 5000. && large.h < 4000.);
        assert_eq!(size(&mut ui, large), (MAX_ROWS, MAX_COLS));
        let (rows, cols) = size(&mut ui, area);
        assert!(rows >= 4 && cols >= 16);
        let mut term = Terminal::new(rows, cols);
        term.process("\x1b[48;2;1;2;3m界\x1b[0m\x1b[38;5;196;4mD\x1b[0;92mot".as_bytes());
        let f = frame(&term);
        draw(&mut ui, area, &f);
        let w = area.w / f32::from(cols);
        let bg = gfx.dl.instances.iter().find(|i| i.color == Color::rgb(0x010203).0).unwrap();
        assert_eq!(bg.rect[2], (w * 2.).round());
        let red = gfx.dl.instances.iter().find(|i| i.color == Color::rgb(0xff0000).0).unwrap();
        assert!(gfx.dl.instances.iter().any(|i| i.color == palette.green.0));
        assert!((red.rect[0] - (area.x + 2. * w)).abs() <= 1.);
        let mut canvas = Canvas::new(230, 150);
        canvas.render(&mut gfx);
        assert_eq!(canvas.rgba[..4], palette.background.0.to_le_bytes());
        let corner = (6 * 230 + 11) * 4;
        assert_eq!(canvas.rgba[corner..corner + 4], [1, 2, 3, 255]);
    }
}
