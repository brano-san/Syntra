#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn approval_survives_move_close_and_reopen() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 2560, 1440, 1.75);
    s.pair();
    s.say(1, "approve");
    s.wait_text("Allow once");
    let from = s.in_pane(1, Role::Tab, "approve").bounds;
    let to = s.pane(0);
    s.drag(center(from), center(to));
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 1);
    s.wait_text("Allow once");
    s.ctrl('w');
    assert!(!has(&s.tree(), Role::Tab, "approve"));
    assert!(has(&s.tree(), Role::TreeItem, "approve"));
    s.key(Key::Char('t'), Mods::CTRL_SHIFT);
    s.wait_text("Allow once");
    s.shot("audit-reopen-175");
    s.click(Role::Button, "Allow once");
    s.answer("approved");
    assert_eq!(count(&s.tree(), Role::Text, "approve"), 1);
    s.close();
}
