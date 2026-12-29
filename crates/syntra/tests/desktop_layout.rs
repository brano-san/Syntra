#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn desktop_layout() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.say(0, "agents 2");
    s.wait("child agents", |t| has(t, Role::Button, "2 agents · 0 tasks"));
    s.click(Role::Button, "2 agents · 0 tasks");
    s.wait("open child", |t| has(t, Role::MenuItem, "Review changes"));
    s.click(Role::MenuItem, "Review changes");
    s.wait("child header", |t| has(t, Role::Button, "Main conversation"));
    s.shot("child-active");
    s.wait("completed child", |t| has(t, Role::Text, "Checks passed"));
    for (width, height, dpi) in [(1600, 900, 100), (1920, 1080, 125), (1536, 960, 150), (1280, 960, 200)] {
        s.resize(width, height, dpi as f32 / 100.);
        s.node(Role::Button, "Main conversation");
        s.shot(&format!("workspace-{dpi}"));
        s.click(Role::Button, "Settings");
        s.shot(&format!("settings-{dpi}"));
        s.key(Key::Escape, Mods::NONE);
        s.click(Role::Button, "Usage limits");
        s.shot(&format!("usage-{dpi}"));
        s.key(Key::Escape, Mods::NONE);
    }
    s.close();
}
