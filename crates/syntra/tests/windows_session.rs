#![cfg(windows)]
#![allow(clippy::unwrap_used)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use std::time::{Duration, Instant};

#[test]
fn session_ending_flushes_latest_draft_and_sleep_preference() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.click(Role::Button, "Settings");
    let label = "Keep computer awake during turns";
    assert!(shows(&s.node(Role::MenuItem, label), "Off"));
    s.shot("keep-awake-off");
    s.click(Role::MenuItem, label);
    assert!(shows(&s.node(Role::MenuItem, label), "On"));
    s.resize(800, 650, 1.);
    s.shot("keep-awake-compact");
    s.key(Key::Escape, Mods::NONE);
    let field = s.in_pane(0, Role::Edit, "").bounds;
    s.hit(field);
    let text = "last draft Я🙂Z";
    s.event(Event::Text(text.into()));
    s.event(Event::SessionEnding);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !s.desk.quit && Instant::now() < deadline {
        s.step(Duration::from_millis(10));
    }
    assert!(s.desk.quit);
    let mut s = s.restart(false, 1.);
    s.wait("saved draft", |tree| nodes(tree, Role::Edit).iter().any(|n| n.value.as_deref() == Some(text)));
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    assert!(db.snapshot().unwrap().wait().unwrap().settings.keep_awake);
}
