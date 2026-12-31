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
    s.click(Role::Button, "Insert into composer");
    let t = s.wait("appended draft", |t| nodes(t, Role::Edit).iter().any(|n| shows(n, "Keep this introduction") && shows(n, "Italian")));
    assert!(!has(&t, Role::Button, "Stop"));
    assert!(has(&t, Role::ToggleButton, "Italian"));
    s.click(Role::Button, "Dismiss question");
    s.key(Key::Char('a'), Mods::CTRL);
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "text Notes\n\n- Item one\n- Item two");
    s.wait("ordinary list", |t| nodes(t, Role::Text).iter().any(|n| n.name == "Item two") && has(t, Role::Button, "Send") && !has(t, Role::Button, "Stop"));
    assert!(!has(&s.tree(), Role::ToggleButton, "Item one"));
    assert!(!has(&s.tree(), Role::Button, "Insert into composer"));
    for action in ["Send", "Queue"] {
        s.say(0, "async-question");
        s.wait("second set of choices", |t| has(t, Role::ToggleButton, "Italian") && !has(t, Role::Button, "Stop"));
        let field = s.in_pane(0, Role::Edit, "Write").bounds;
        s.hit(field);
        s.text("Keep this draft");
        s.click(Role::ToggleButton, "Italian");
        let answer = nodes(&s.tree(), Role::Button).into_iter().filter(|n| n.name == action).min_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y)).unwrap().bounds;
        if action == "Send" {
            s.key(Key::Enter, Mods::NONE);
        } else {
            s.hit(answer);
        }
        if action == "Send" {
            s.wait("reply and echo", |t| nodes(t, Role::Text).iter().filter(|n| n.name == "Italian").count() == 2 && count(t, Role::Text, "• Which language? — Italian") == 1 && !has(t, Role::Button, "Stop") && !has(t, Role::ToggleButton, "Italian"));
        } else {
            s.wait("one pending reply", |t| nodes(t, Role::Button).iter().filter(|n| n.name.starts_with("Edit queued") && n.name.contains("Italian")).count() == 1);
        }
        let editor = s.in_pane(0, Role::Edit, "Write");
        assert_eq!(editor.value.as_deref(), Some("Keep this draft"));
        s.hit(editor.bounds);
        s.ctrl('a');
        s.key(Key::Backspace, Mods::NONE);
    }
    s.close();
}
