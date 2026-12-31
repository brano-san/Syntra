#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use std::time::{Duration, Instant};
use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use syntra_gfx::text::{Gfx, TextBackend};

static WORKSHOP: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
#[ignore = "native renderer settings capture"]
fn settings_motion() {
    let _guard = WORKSHOP.lock().unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ReducedMotion(false));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    std::thread::sleep(Duration::from_millis(250));
    s.settle();
    s.shot("settings-chat");
    for (name, control) in [("font-cold", "Reading font"), ("line-height", "Line height"), ("font-warm", "Reading font")] {
        s.click(Role::MenuItem, control);
        record(&mut s, name, 12, 0);
        if control == "Reading font" {
            s.wait("font enumeration", |tree| has(tree, Role::Edit, "Search installed fonts") && !has(tree, Role::Text, "Loading fonts"));
        }
        s.key(Key::Escape, Mods::NONE);
        record(&mut s, &format!("{name}-close"), 3, 0);
    }
    s.event(Event::ReducedMotion(true));
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.shot("settings-navigation");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Process usage");
    s.shot("settings-process");
    if let Some(node) = s.find(Role::Button, "About measurements") {
        s.hit(node.bounds);
        s.shot("settings-process-help");
    }
    s.close();
}

struct At<'a>(&'a mut syntra::shell::Shell, Instant);

impl Application for At<'_> {
    const MANAGES_FRAME: bool = true;

    fn start(&mut self, _: std::sync::Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        self.0.event(event, cx)
    }
    fn hit_area(&self, x: f32, y: f32) -> syntra_gfx::input::HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<syntra_gfx::a11y::Tree> {
        self.0.accessibility()
    }
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        self.0.frame(gfx, FrameInfo { now: self.1, ..info })
    }
}

fn record(s: &mut Stage, name: &str, count: usize, offset: usize) {
    let dir = std::env::var_os("SYNTRA_SHOTS").map(std::path::PathBuf::from);
    let mut samples = Vec::new();
    let now = Instant::now();
    for i in 0..count {
        let start = Instant::now();
        let at = now + Duration::from_millis(16 * i as u64);
        s.screen.prepare(&mut At(&mut s.shell, at));
        samples.push(start.elapsed().as_micros());
        if let Some(dir) = &dir {
            let frame = s.screen.shot(&mut At(&mut s.shell, at)).unwrap();
            #[cfg(windows)]
            let pixels = frame.rgba;
            #[cfg(target_os = "linux")]
            let pixels = frame.pixels;
            png(std::fs::File::create(dir.join(format!("{name}-{:03}.png", i + offset))).unwrap(), s.size.0, s.size.1, &pixels);
        }
    }
    eprintln!("{name} {offset} CPU us {samples:?}");
}

#[test]
#[ignore = "native renderer motion capture"]
fn pane_motion() {
    let _guard = WORKSHOP.lock().unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1440, 810, 1.);
    s.event(Event::ReducedMotion(true));
    s.ctrl('b');
    s.ctrl('d');
    s.ctrl('d');
    for (name, body) in [
        ("plain", "This is a test of a conversation.".repeat(15)),
        ("rich", "## Review\n\n**Notes** and `values`\n\n| Key | Value | Description |\n|---|---|---|\n| A | 12345 | Drafts and replies |\n| B | 45 | More details |\n\n~~~rust\nlet count = 42;\n~~~\n\n".repeat(4)),
    ] {
        for index in 0..3 {
            s.say(index, &format!("text {body}"));
            let expected = if name == "plain" { "This is a test of a conversation." } else { "More details" };
            s.wait("settled", |tree| nodes(tree, Role::Text).iter().any(|n| n.name.starts_with(expected) && n.bounds.x >= index as f32 * 475.) && !has(tree, Role::Button, "Stop") && nodes(tree, Role::Edit).iter().all(|n| n.value.as_deref().is_none_or(str::is_empty)));
        }
        s.event(Event::ReducedMotion(false));
        s.settle();
        let widths: Vec<_> = (0..3).map(|i| s.pane(i).w).collect();
        for index in 0..3 {
            let b = s.in_pane(index, Role::Button, "Maximize pane").bounds;
            s.hit(b);
            record(&mut s, name, 18, 36 * index);
            for pressed in [true, false] {
                s.event(Event::Key { key: Key::Char('m'), mods: Mods::CTRL_SHIFT, pressed, repeat: false });
            }
            record(&mut s, name, 18, 36 * index + 18);
            assert_eq!(widths, (0..3).map(|i| s.pane(i).w).collect::<Vec<_>>());
        }
        s.event(Event::ReducedMotion(true));
    }
    s.close();
}

#[test]
#[ignore = "native renderer motion capture"]
fn send_motion() {
    let _guard = WORKSHOP.lock().unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 780, 1.);
    s.event(Event::ReducedMotion(false));
    s.say(0, "text Getting ready");
    s.answer("Getting ready");
    for (name, text) in [("send", "slow 120"), ("queued", "text Please review the table before sending.")] {
        let field = s.in_pane(0, Role::Edit, "Write").bounds;
        s.hit(field);
        s.text(text);
        s.settle();
        s.shot(&format!("{name}-draft"));
        s.key(Key::Enter, Mods::NONE);
        s.wait("draft cleared", |tree| nodes(tree, Role::Edit).iter().any(|n| n.value.as_deref() == Some("")));
        record(&mut s, name, 25, 0);
        if name == "send" {
            s.wait_text("streaming");
        }
    }
    s.close();
}

#[test]
#[ignore = "native renderer split and image trace"]
fn streaming_image_motion() {
    let _guard = WORKSHOP.lock().unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1560, 940, 1.);
    for (name, color) in [("before.png", icons::PINK), ("after.png", icons::BLUE)] {
        png(std::fs::File::create(shop.0.join("Orchard").join(name)).unwrap(), 600, 150, &color.repeat(600 * 150));
    }
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.ctrl('b');
    s.ctrl('d');
    s.ctrl('d');
    s.say(0, "stream-images");
    s.wait("images loading", |t| has(t, Role::Image, "First") && has(t, Role::Button, "Stop"));
    s.event(Event::ReducedMotion(false));
    let widths: Vec<_> = (0..3).map(|i| s.pane(i).w).collect();
    for i in 0..3 {
        let b = s.in_pane(0, Role::Button, "Maximize pane").bounds;
        s.hit(b);
        record(&mut s, "images", 18, 36 * i);
        for pressed in [true, false] {
            s.event(Event::Key { key: Key::Char('m'), mods: Mods::CTRL_SHIFT, pressed, repeat: false });
        }
        record(&mut s, "images", 18, 36 * i + 18);
        assert_eq!(widths, (0..3).map(|i| s.pane(i).w).collect::<Vec<_>>());
        s.step(Duration::from_millis(45));
    }
    s.wait("images after restore", |t| has(t, Role::Image, "First") && has(t, Role::Image, "Repeated"));
    s.close();
}

#[test]
#[ignore = "native renderer reflow recording with SYNTRA_SHOTS"]
fn equalize_reflow() {
    use syntra_gfx::input::MouseButton;
    let _guard = WORKSHOP.lock().unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1650, 960, 1.);
    s.event(Event::ReducedMotion(true));
    s.ctrl('b');
    s.ctrl('d');
    s.ctrl('d');
    s.click(Role::Button, "Equalize panes");
    for i in 0..3 {
        let marker = format!("Pane number {}", i + 1);
        let body = format!("## Review\n\n- wrap the list\n- test the table\n\n| Module | Value |\n|---|---|\n| Panel | 134 |\n\n~~~rust\nlet count = 42;\n~~~\n\n{marker} {}", "The visible paragraph follows the divider across frames. ".repeat(7));
        s.say(i, &format!("text {body}"));
        s.wait("rendered markdown", |tree| nodes(tree, Role::Text).iter().any(|n| n.name.starts_with(&marker)) && !has(tree, Role::Button, "Stop"));
    }
    let origin = s.pane(0).right() + 1.;
    let widths = |s: &mut Stage, name: &str, i: usize| {
        let tree = s.tree();
        let mut result = Vec::new();
        for (pane, tab) in nodes(&tree, Role::TabList).iter().enumerate() {
            let marker = format!("Pane number {}", pane + 1);
            let paragraph = nodes(&tree, Role::Text).into_iter().find(|n| n.name.starts_with(&marker)).unwrap();
            let rect = paragraph.bounds;
            eprintln!("reflow,{name},{i},{pane},{},{},{}", tab.bounds.w, rect.w, rect.h);
            assert!(rect.w <= tab.bounds.w && rect.x >= tab.bounds.x - 1. && rect.right() <= tab.bounds.right() + 1.);
            result.push((tab.bounds.w, rect.w, rect.h));
        }
        result
    };
    let initial = widths(&mut s, "initial", 0);
    s.press((origin, 240.), MouseButton::Left);
    for i in 0..=15 {
        s.move_to((origin - 12. * i as f32, 240.));
        widths(&mut s, "drag", i);
        s.shot(&format!("drag-{i:03}"));
    }
    s.release((origin - 180., 240.), MouseButton::Left);
    let narrow = widths(&mut s, "narrow", 0);
    assert!(narrow[0].0 < initial[0].0 - 100.);
    s.event(Event::ReducedMotion(false));
    s.click(Role::Button, "Equalize panes");
    let start = Instant::now();
    for i in 0..=17 {
        let at = start + Duration::from_millis(i as u64 * 16);
        let frame = s.screen.shot(&mut At(&mut s.shell, at)).unwrap();
        let current = widths(&mut s, "equalize", i);
        if i >= 16 {
            assert_eq!(current, initial);
        }
        if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
            #[cfg(windows)]
            let pixels = frame.rgba;
            #[cfg(target_os = "linux")]
            let pixels = frame.pixels;
            png(std::fs::File::create(std::path::Path::new(&dir).join(format!("equalize-{i:03}.png"))).unwrap(), s.size.0, s.size.1, &pixels);
        }
    }
    s.close();
}
