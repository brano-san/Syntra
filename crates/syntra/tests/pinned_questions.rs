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
    s.wait("two groups and stopped", |t| has(t, Role::Heading, "1 of 2") && !has(t, Role::Button, "Stop") && has(t, Role::Text, "update check is complete"));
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
    assert!(field.bounds.h > 65. && field.bounds.bottom() <= nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "Next").unwrap().bounds.y);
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
    s.wait("follow-up and provider echo", |t| !has(t, Role::Edit, "Your answer") && nodes(t, Role::Text).iter().any(|n| n.name == "German") && count(t, Role::Text, "• Which language? — German") <= 1);
    assert!(!has(&s.tree(), Role::Text, "Answered:"));
    s.close();
}

fn dismissal_does_not_answer_a_blocking_request() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1120, 900, 1.25);
    s.select(0, "Codex");
    s.say(0, "question");
    s.wait("live question", |t| has(t, Role::Edit, "Your answer") && has(t, Role::Button, "Send"));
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

fn paged_claude_request_is_submitted_as_a_single_batch() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 960, 1.25);
    s.select(0, "Claude");
    s.say(0, "question-pages");
    s.wait("first of three", |t| has(t, Role::Heading, "1 of 3"));
    let next = |s: &mut Stage| {
        let r = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "Next").unwrap().bounds;
        s.hit(r);
    };
    next(&mut s);
    s.click(Role::ToggleButton, "Windows");
    s.click(Role::ToggleButton, "Linux");
    s.shot("question-checks");
    s.click(Role::Edit, "Your answer");
    s.text("Not included");
    s.click(Role::ToggleButton, "Include custom answer");
    assert_eq!(s.node(Role::ToggleButton, "Include custom answer").selected, Some(false));
    next(&mut s);
    s.click(Role::Edit, "Your answer");
    s.text("Keep my input");
    s.key(Key::Enter, Mods::NONE);
    s.wait("jump to missing page", |t| has(t, Role::Heading, "1 of 3") && has(t, Role::Heading, "Answer required"));
    assert!(!has(&s.tree(), Role::Text, "Answered:"));
    s.click(Role::Edit, "Your answer");
    s.text("French");
    next(&mut s);
    assert_eq!(s.node(Role::Edit, "Your answer").value.as_deref(), Some("Not included"));
    assert_eq!(s.node(Role::ToggleButton, "Windows").selected, Some(true));
    assert_eq!(s.node(Role::ToggleButton, "Linux").selected, Some(true));
    next(&mut s);
    assert_eq!(s.node(Role::Edit, "Your answer").value.as_deref(), Some("Keep my input"));
    s.click(Role::Button, "Send");
    s.wait("one batch", |t| {
        !has(t, Role::Edit, "Your answer") && nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "French") && shows(n, "Windows, Linux") && !shows(n, "Not included") && shows(n, "Keep my input")) && !has(t, Role::Button, "Stop")
    });
    s.shot("question-cards");
    let mut s = s.restart(false, 1.25);
    s.wait("cards after restore", |t| ["French", "Windows, Linux", "Keep my input"].iter().all(|v| nodes(t, Role::Text).iter().filter(|n| n.name == *v).count() == 1));
    s.close();
}

#[test]
fn pinned_questions_are_bound_to_their_own_chat_and_request() {
    paged_claude_request_is_submitted_as_a_single_batch();
    streamed_questions_remain_editable_after_tools_replay_and_restart();
    expired_request_sends_one_contextual_follow_up();
    dismissal_does_not_answer_a_blocking_request();
}
