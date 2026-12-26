#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use melro_gfx::a11y::Role;
use melro_gfx::input::{Key, Mods};

use melro_gfx::input::MouseButton;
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
    s.say(0, "text citrus");
    s.answer("citrus");
    s.key(Key::Char('k'), Mods::CTRL_SHIFT);
    s.click(Role::MenuItem, "Rename");
    s.text("Oranges");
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
    s.answer("citrus");
    menu(&mut s, "Oranges", "Unpin");
    menu(&mut s, "Oranges", "Delete");
    s.shot("audit-delete");
    s.key(Key::Enter, Mods::NONE);
    assert!(has(&s.tree(), Role::TreeItem, "Oranges"));
    menu(&mut s, "Oranges", "Delete");
    s.click(Role::MenuItem, "Confirm deletion");
    assert!(!has(&s.tree(), Role::TreeItem, "Oranges"));
    menu(&mut s, "Orchard", "Delete");
    s.click(Role::MenuItem, "Confirm deletion");
    s.wait("removed", |t| !has(t, Role::TreeItem, "Orchard"));
    shop.add(&mut s, "Empty");
    menu(&mut s, "Empty", "Delete");
    s.click(Role::MenuItem, "Confirm deletion");
    s.wait("empty removed", |t| !has(t, Role::TreeItem, "Empty"));
    assert!(shop.0.join("Empty/src/main.rs").exists());
    let mut s = s.restart(false, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    assert!(!has(&s.tree(), Role::TreeItem, "Orchard") && !has(&s.tree(), Role::TreeItem, "Empty"));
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
