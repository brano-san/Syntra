#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};
use std::fs;

fn shots(s: &mut Stage, name: &str) {
    for dark in [true, false] {
        s.event(Event::ThemeChanged { dark });
        s.settle();
        s.shot(&format!("{name}-{}", if dark { "dark" } else { "light" }));
    }
}

#[test]
fn mention_files_and_recover_missing_folder() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    let root = shop.0.join("Orchard");
    for file in ["src/Мой проект.rs", "src/models.rs", "src/message.rs", "src/menu.rs", "src/maps.tmp"] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    s.text("dev@example.org ");
    assert!(!has(&s.tree(), Role::List, "Project files"));
    s.text("@");
    s.text("sr");
    s.wait("filtered files", |t| has(t, Role::ListItem, "main.rs"));
    assert!(!has(&s.tree(), Role::ListItem, "maps.tmp"));
    shots(&mut s, "mention");
    s.key(Key::Down, Mods::NONE);
    assert_eq!(s.node(Role::ListItem, "menu.rs").selected, Some(true));
    s.key(Key::Up, Mods::NONE);
    s.key(Key::Tab, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("dev@example.org @src/main.rs "));
    s.ctrl('z');
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("dev@example.org @sr"));
    s.ctrl('a');
    s.text("@МПР");
    s.wait("unicode", |t| has(t, Role::ListItem, "Мой проект"));
    s.key(Key::Enter, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("@\"src/Мой проект.rs\" "));
    s.ctrl('a');
    s.text("@zzzz");
    s.wait("empty", |t| has(t, Role::Status, "No results"));
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("@zzzz"));
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.select(0, "Codex");
    fs::write(root.join("src/New file.md"), "").unwrap();
    s.text("@New");
    s.wait("refreshed", |t| has(t, Role::ListItem, "New file"));
    s.click(Role::ListItem, "New file");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("\"src/New file.md\" "));
    s.ctrl('b');
    for _ in 0..3 {
        s.ctrl('\\');
    }
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 4);
    s.text("@src");
    s.wait("four panes", |t| has(t, Role::ListItem, "main.rs"));
    shots(&mut s, "mention-four");
    s.key(Key::Escape, Mods::NONE);
    fs::rename(&root, shop.0.join("Moved")).unwrap();
    s.text(" @");
    s.wait("missing folder", |t| has(t, Role::Status, "Cannot read"));
    s.key(Key::Escape, Mods::NONE);
    assert!(nodes(&s.tree(), Role::Edit).iter().any(|n| n.value.as_deref() == Some("@src @")));
    let mut s = s.restart(true, 1.);
    s.wait("restored draft", |t| nodes(t, Role::Edit).iter().any(|n| n.value.as_deref() == Some("@src @")));
    s.ctrl('a');
    s.text("@");
    s.wait("localized missing folder", |t| has(t, Role::Status, "Не удалось прочитать папку проекта"));
    s.shot("mention-ru-missing");
    s.close();
}
