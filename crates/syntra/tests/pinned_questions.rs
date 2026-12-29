#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, ClipboardContent};

fn streamed_questions_remain_editable_after_tools_replay_and_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1240, 882, 1.25);
    s.select(0, "Codex");
    s.say(0, "question-stack");
    s.wait("two groups and stopped", |t| has(t, Role::Heading, "1 / 2") && !has(t, Role::Button, "Stop") && has(t, Role::Text, "update check is complete"));
    assert_eq!(count(&s.tree(), Role::Edit, "Your answer · Other"), 1);
    assert_eq!(count(&s.tree(), Role::ToggleButton, "Other"), 0);
    s.click(Role::Edit, "Write");
    s.text("Keep my unrelated draft");
    s.click(Role::Edit, "Your answer");
    s.text("Stable");
    s.key(Key::Enter, Mods { shift: true, ..Mods::NONE });
    s.paste(ClipboardContent { text: Some("Only on Friday".into()), ..Default::default() });
    s.shot("question-stack");
    s.resize(1120, 620, 1.25);
    s.paste(ClipboardContent { text: Some("\nThird line".into()), ..Default::default() });
    let field = s.node(Role::Edit, "Your answer");
    assert!(field.bounds.h > 65. && field.bounds.bottom() <= s.node(Role::Button, "Insert into composer").bounds.y);
    s.ctrl('z');
    s.resize(1240, 882, 1.25);
    s.click(Role::Button, "Next question");
    s.click(Role::ToggleButton, "Italian");
    s.click(Role::Button, "Previous question");
    assert_eq!(s.node(Role::Edit, "Your answer").value.as_deref(), Some("Stable\nOnly on Friday"));
    s.ctrl('a');
    s.text("Only stable releases");
    s.click(Role::Button, "Next question");
    assert_eq!(s.node(Role::ToggleButton, "Italian").selected, Some(true));
    s.click(Role::Button, "Dismiss question");
    assert_eq!(s.node(Role::Edit, "Your answer").value.as_deref(), Some("Only stable releases"));
    let mut s = s.restart(false, 1.25);
    s.wait("card and composer restored", |t| has(t, Role::Edit, "Your answer") && nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some("Keep my unrelated draft")));
    assert_eq!(s.node(Role::Edit, "Your answer").value.as_deref(), Some("Only stable releases"));
    assert!(!has(&s.tree(), Role::Button, "Next question"));
    s.click(Role::Button, "Dismiss question");
    s.wait("history remains", |t| has(t, Role::Text, "release policy") && !has(t, Role::Edit, "Your answer"));
    s.close();
}

fn expired_request_sends_one_contextual_follow_up() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1130, 850, 1.);
    s.select(0, "Codex");
    s.say(0, "question expired");
    s.wait("explicit expiry", |t| has(t, Role::Heading, "Request closed") && !has(t, Role::Button, "Stop"));
    s.click(Role::Edit, "Your answer");
    s.text("German");
    s.shot("expired-question");
    s.key(Key::Enter, Mods::NONE);
    s.wait("follow-up and provider echo", |t| !has(t, Role::Edit, "Your answer") && count(t, Role::Text, "• Which language? — German") == 2);
    assert!(!has(&s.tree(), Role::Text, "Answered:"));
    s.close();
}

fn dismissal_does_not_answer_a_blocking_request() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1120, 900, 1.25);
    s.select(0, "Codex");
    s.say(0, "question");
    s.wait("live question", |t| has(t, Role::Edit, "Your answer"));
    s.click(Role::Button, "Dismiss question");
    let t = s.tree();
    assert!(!has(&t, Role::Edit, "Your answer"));
    assert!(has(&t, Role::Button, "Stop"));
    assert!(!has(&t, Role::Text, "Answered:"));
    s.click(Role::Button, "Reopen live question");
    s.click(Role::Button, "Skip");
    s.wait_text("Answered: {}");
    s.close();
}

#[test]
fn pinned_questions_are_bound_to_their_own_chat_and_request() {
    streamed_questions_remain_editable_after_tools_replay_and_restart();
    expired_request_sends_one_contextual_follow_up();
    dismissal_does_not_answer_a_blocking_request();
}
