#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};
use std::time::{Instant, Duration};

#[test]
fn isolated_side_and_copy_frames() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "text orchard-431");
    s.answer("orchard-431");
    s.event(Event::ReducedMotion(false));
    s.click(Role::Button, "Copy message");
    let begin = Instant::now();
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        for time in [20, 150, 1180, 1270, 1390, 1480] {
            while begin.elapsed() < Duration::from_millis(time) {
                s.step(Duration::from_millis(8));
            }
            s.shot(&format!("v4-copy-{}ms", begin.elapsed().as_millis()));
        }
    }
    s.say(0, "/btw What is the project?");
    s.wait("side answer", |t| has(t, Role::Button, "Insert last answer"));
    s.shot("v4-side-answer");
    s.text("And what else?");
    s.key(Key::Enter, Mods::NONE);
    s.wait("side follow-up", |t| has(t, Role::Button, "Insert last answer") && !has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Insert last answer");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Follow-up verified"));
    s.click(Role::Button, "Back to main draft");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Follow-up verified"));
    s.close();
}
