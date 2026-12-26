#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use stage::*;

#[test]
fn mixed_scripts_are_shown_selected_and_edited() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.25);
    let line = "Привет 世界 こんにちは 한국어 שלום עולם مرحبا 👩‍👩‍👧‍👦 e\u{301}clair 🇺🇳 end";
    s.say(0, &format!("text {line}"));
    s.answer(line);
    s.shot("scripts");
    let answer = s.node(Role::Text, line).bounds;
    s.drag((answer.x + 1., answer.y + 8.), (answer.right() - 1., answer.bottom() - 4.));
    s.ctrl('c');
    s.settle();
    assert!(s.desk.clipboard.as_deref().is_some_and(|copy| copy.contains("👩‍👩‍👧‍👦 e\u{301}clair")), "{:?}", s.desk.clipboard);
    s.text("a👩‍👩‍👧‍👦שלום");
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("a👩‍👩‍👧‍👦שלום"));
    for _ in 0..5 {
        s.key(Key::Backspace, Mods::NONE);
    }
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("a"));
    s.shot("scripts-edit");
    s.close();
}
