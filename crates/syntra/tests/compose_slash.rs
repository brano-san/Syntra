#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

fn shots(s: &mut Stage, name: &str) {
    for dark in [true, false] {
        s.event(Event::ThemeChanged { dark });
        s.settle();
        s.shot(&format!("{name}-{}", if dark { "dark" } else { "light" }));
    }
}

#[test]
fn commands_follow_the_connection_and_literal_slashes_survive() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.text("/");
    assert!(!has(&s.tree(), Role::ListItem, "/compact"));
    assert!(!has(&s.tree(), Role::ListItem, "/stop"));
    s.click(Role::ListItem, "/model");
    s.node(Role::Button, "Choose model");
    s.key(Key::Escape, Mods::NONE);
    s.text("/effort");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Button, "Choose model");
    s.key(Key::Escape, Mods::NONE);
    s.text("/perm");
    s.key(Key::Tab, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/permissions "));
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::MenuItem, "Ask");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/tmp/example");
    s.wait("ordinary slash input", |t| count(t, Role::Text, "/tmp/example") == 2 && !has(t, Role::Button, "Stop"));
    s.text("/comp");
    s.node(Role::ListItem, "/compact");
    s.key(Key::Tab, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/compact "));
    s.key(Key::Enter, Mods::NONE);
    s.answer("compacted");
    s.text("/model");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/model"));
    s.ctrl('a');
    s.text("//model");
    s.key(Key::Enter, Mods::NONE);
    s.wait("literal local command", |t| nodes(t, Role::Text).iter().filter(|n| n.name.ends_with("/model")).count() >= 2 && !has(t, Role::Button, "Stop"));
    s.text("/rename");
    s.key(Key::Enter, Mods::NONE);
    s.text("Orchard review");
    s.key(Key::Enter, Mods::NONE);
    s.wait("renamed chat", |t| has(t, Role::Tab, "Orchard review"));
    s.text("/find");
    s.key(Key::Enter, Mods::NONE);
    assert!(nodes(&s.tree(), Role::Edit).len() >= 2);
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "slow 20");
    s.wait_text("streaming");
    s.text("/");
    assert!(!has(&s.tree(), Role::ListItem, "/stop"));
    shots(&mut s, "commands");
    s.text("stop");
    s.key(Key::Enter, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/stop"));
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.click(Role::Button, "Stop");
    s.wait("stopped", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "crash");
    s.wait("disconnected", |t| has(t, Role::Button, "Reconnect"));
    s.text("/co");
    assert!(!has(&s.tree(), Role::ListItem, "/compact"));
    s.ctrl('a');
    s.text("/archive");
    s.key(Key::Enter, Mods::NONE);
    s.wait("archived", |t| !has(t, Role::TreeItem, "Orchard review"));
    s.text("/new");
    s.key(Key::Enter, Mods::NONE);
    assert_eq!(nodes(&s.tree(), Role::Tab).len(), 2);
    s.ctrl('b');
    for _ in 0..3 {
        s.ctrl('\\');
    }
    s.text("/");
    assert!(!has(&s.tree(), Role::ListItem, "/compact"));
    shots(&mut s, "commands-four");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    let mut s = s.restart(true, 1.);
    s.wait("Russian composer", |t| has(t, Role::Edit, ""));
    s.text("/");
    s.node(Role::List, "Команды чата");
    s.node(Role::ListItem, "Новый чат");
    s.shot("commands-ru");
    s.close();
}
