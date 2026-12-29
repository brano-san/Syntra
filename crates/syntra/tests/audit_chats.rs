#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{ClipboardContent, Key, Mods};

use syntra_gfx::input::MouseButton;
fn menu(s: &mut Stage, name: &str, action: &str) {
    let pt = center(s.node(Role::TreeItem, name).bounds);
    s.press(pt, MouseButton::Right);
    s.release(pt, MouseButton::Right);
    s.click(Role::MenuItem, action)
}
#[test]
fn manage_history_and_remove_project() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.ctrl('l');
    let mut image = Vec::new();
    png(&mut image, 16, 16, &icons::BLUE.repeat(256));
    s.paste(ClipboardContent { png: Some(image), ..Default::default() });
    s.wait("paste", |t| has(t, Role::Image, "paste.png"));
    let folder = shop.0.join("data/attachments");
    let pasted = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
    let personal = folder.join("personal.png");
    std::fs::write(&personal, "keep").unwrap();
    s.say(0, "text citrus");
    let answered = |tree: &syntra_gfx::a11y::Tree| nodes(tree, Role::Text).iter().any(|n| n.name.lines().next() == Some("citrus")) && !has(tree, Role::Button, "Stop");
    s.wait("answer with pasted file", answered);
    s.key(Key::Char('k'), Mods::CTRL_SHIFT);
    s.click(Role::MenuItem, "Rename");
    let field = s.node(Role::Edit, "Rename");
    let tab = s.node(Role::Tab, "text citrus");
    assert!(tab.bounds.contains(center(field.bounds).0, center(field.bounds).1));
    s.text("Cancel this");
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Tab, "text citrus");
    s.key(Key::Char('k'), Mods::CTRL_SHIFT);
    s.click(Role::MenuItem, "Rename");
    s.text("Oranges");
    assert_eq!(s.node(Role::Edit, "Rename").value.as_deref(), Some("Oranges"));
    s.shot("inline-rename");
    s.key(Key::Enter, Mods::NONE);
    s.wait("title", |t| has(t, Role::TreeItem, "Oranges"));
    menu(&mut s, "Oranges", "Pin");
    menu(&mut s, "Oranges", "Archive chat");
    s.wait("hidden", |t| !has(t, Role::TreeItem, "Oranges"));
    s.click(Role::Button, "Archive");
    s.wait("in archive", |t| has(t, Role::TreeItem, "Oranges"));
    s.shot("audit-archive");
    menu(&mut s, "Oranges", "Restore from archive");
    s.click(Role::Button, "Archive");
    s.ctrl('k');
    s.text("oranges");
    s.click(Role::MenuItem, "Oranges");
    let mut s = s.restart(false, 1.);
    s.wait("restored answer with pasted file", answered);
    assert!(pasted.is_file());
    menu(&mut s, "Oranges", "Unpin");
    menu(&mut s, "Oranges", "Delete");
    s.shot("audit-delete");
    s.key(Key::Enter, Mods::NONE);
    assert!(has(&s.tree(), Role::TreeItem, "Oranges"));
    menu(&mut s, "Oranges", "Delete");
    s.click(Role::Button, "Delete chat");
    assert!(!has(&s.tree(), Role::TreeItem, "Oranges"));
    menu(&mut s, "Orchard", "Delete");
    s.click(Role::Button, "Confirm deletion");
    s.wait("removed", |t| !has(t, Role::TreeItem, "Orchard"));
    shop.add(&mut s, "Empty");
    menu(&mut s, "Empty", "Delete");
    s.click(Role::Button, "Confirm deletion");
    s.wait("empty removed", |t| !has(t, Role::TreeItem, "Empty"));
    assert!(shop.0.join("Empty/src/main.rs").exists());
    let mut s = s.restart(false, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    assert!(!has(&s.tree(), Role::TreeItem, "Orchard") && !has(&s.tree(), Role::TreeItem, "Empty"));
    s.wait("deleted chat's private image removed", |_| !pasted.exists());
    assert_eq!(std::fs::read_to_string(personal).unwrap(), "keep");
    s.click(Role::Button, "Archive");
    assert!(!has(&s.tree(), Role::TreeItem, "Orchard"));
    s.click(Role::Button, "Archive");
    shop.add(&mut s, "Orchard");
    shop.add(&mut s, "Meadow");
    menu(&mut s, "Orchard", "New chat");
    assert!(has(&s.tree(), Role::Button, "Project · Orchard"));
    s.ctrl('t');
    assert!(has(&s.tree(), Role::Button, "Project · Orchard"));
    s.ctrl('k');
    s.text("Meadow");
    s.click(Role::MenuItem, "New chat · Meadow");
    assert!(has(&s.tree(), Role::Button, "Project · Meadow"));
    s.close()
}
