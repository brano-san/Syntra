#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use std::time::{Duration, Instant};
use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use syntra_gfx::text::{Gfx, TextBackend};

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

#[test]
fn shared_picker_footer_and_expansion() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    for n in 0..10 {
        let line = format!("line {n} · Check the status of the release and the outstanding reviews.");
        s.say(0, &format!("text {line}"));
        s.answer(&line);
    }
    s.say(0, "slow 60");
    s.wait_text("streaming");
    let list = s.node(Role::List, "");
    s.wheel(list.bounds, 6.);
    s.wait_text("Jump to latest");
    s.shot("streaming");
    let input = s.node(Role::Edit, "");
    s.hit(input.bounds);
    s.text(&(1..41).map(|i| format!("Step {i} · Review the changes in the staging branch.\n")).collect::<String>());
    s.shot("multiline");
    let frames = std::env::var_os("SYNTRA_COMPOSER_FRAMES").map(std::path::PathBuf::from);
    let capture = |s: &mut Stage, start: u64| {
        if let Some(folder) = &frames {
            let now = Instant::now();
            for i in start..start + 36 {
                let at = now + Duration::from_millis(8 * (i - start));
                let shot = s.screen.shot(&mut At(&mut s.shell, at)).unwrap();
                #[cfg(windows)]
                let pixels = shot.rgba;
                #[cfg(target_os = "linux")]
                let pixels = shot.pixels;
                std::fs::write(folder.join(format!("frame-{i:03}.rgba")), pixels).unwrap();
            }
        }
    };
    if frames.is_some() {
        s.event(Event::ReducedMotion(false));
    }
    let small = s.node(Role::Edit, "").bounds;
    s.click(Role::Button, "Expand composer");
    capture(&mut s, 0);
    s.wait("expanded editor", |t| nodes(t, Role::Edit)[0].bounds.h > small.h * 2.);
    s.shot("expanded");
    s.key(Key::Escape, Mods::NONE);
    capture(&mut s, 36);
    s.wait("compact editor", |t| nodes(t, Role::Edit)[0].bounds == small);
    s.wait_text("Jump to latest");
    s.event(Event::ReducedMotion(true));
    s.ctrl('t');
    s.text("Check the deployment notes.");
    s.wait_text("Another chat");
    assert!(s.find(Role::Button, "Choose folder").is_none());
    assert_eq!(count(&s.tree(), Role::Button, "Project · Orchard"), 1);
    s.shot("conflict");
    s.click(Role::Button, "Project · Orchard");
    s.shot("project");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Appearance");
    let theme = s.node(Role::MenuItem, "Theme");
    s.wheel(theme.bounds, -1400.);
    s.shot("footer-settings");
    for name in ["Project", "Execution environment", "Agents and tasks", "Model", "Effort", "Remaining context", "Permissions", "Codex status line", "Codex pet"] {
        s.click(Role::MenuItem, name);
    }
    s.key(Key::Escape, Mods::NONE);
    s.shot("hidden");
    let mut s = s.restart(false, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Check the deployment notes.");
    assert!(s.find(Role::Button, "Project · Orchard").is_none());
    assert!(s.find(Role::Button, "Permissions ·").is_none());
    let field = s.node(Role::Edit, "");
    let mouse = syntra_gfx::input::MouseButton::Right;
    s.press(center(field.bounds), mouse);
    s.release(center(field.bounds), mouse);
    s.click(Role::MenuItem, "Chat settings");
    s.click(Role::MenuItem, "Project · Orchard");
    s.wait_text("Chat without a project");
    s.shot("alternative");
    s.close();
}
