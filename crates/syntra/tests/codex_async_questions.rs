#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn async_choices_insert_an_editable_draft_and_lists_stay_plain() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1050, 876, 1.25);
    s.select(0, "Codex");
    s.say(0, "async-question");
    s.wait("choices for draft only", |t| has(t, Role::ToggleButton, "Italian") && !has(t, Role::Button, "Stop"));
    let composer = s.in_pane(0, Role::Edit, "Write");
    s.hit(composer.bounds);
    s.text("Keep this introduction");
    s.click(Role::ToggleButton, "Italian");
    s.shot("codex-add-to-draft");
    s.click(Role::Button, "Add to draft");
    let t = s.wait("appended draft", |t| nodes(t, Role::Edit).iter().any(|n| shows(n, "Keep this introduction") && shows(n, "Italian")));
    assert!(!has(&t, Role::Button, "Stop"));
    assert!(!has(&t, Role::ToggleButton, "Italian"));
    s.key(Key::Char('a'), Mods::CTRL);
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "text Notes\n\n- Item one\n- Item two");
    s.wait("ordinary list", |t| has(t, Role::Text, "Item two") && !has(t, Role::Button, "Stop"));
    assert!(!has(&s.tree(), Role::ToggleButton, "Item one"));
    assert!(!has(&s.tree(), Role::Button, "Add to draft"));
    s.close();
}
