#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{MouseButton, Event, Key, Mods, Preedit, ClipboardContent};
use std::time::Duration;
use stage::*;

#[test]
fn approval_and_recovery() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    s.pair();
    for (choice, answer) in [("Allow once", "approved"), ("Deny", "denied")] {
        s.say(1, "approve");
        s.wait("approval", |t| has(t, Role::Button, choice));
        s.shot(choice);
        let point = center(s.node(Role::Button, choice).bounds);
        s.press(point, MouseButton::Left);
        s.step(Duration::from_millis(45));
        s.event(Event::CaptureLost);
        s.release(point, MouseButton::Left);
        assert!(has(&s.tree(), Role::Button, choice));
        s.press(point, MouseButton::Left);
        s.step(Duration::from_millis(45));
        s.move_to((point.0 + 1., point.1));
        s.release(point, MouseButton::Left);
        s.event(Event::CaptureLost);
        s.answer(answer);
        s.wait_text(if choice == "Deny" { "Denied on this PC" } else { "Allowed on this PC" });
    }
    s.say(0, "approve");
    s.wait("the edit with its change", |t| has(t, Role::Button, "Allow once") && t.nodes.iter().any(|n| shows(n, "gamma")));
    s.shot("approve-edit");
    s.click(Role::Button, "Allow once");
    s.wait("the edit is applied", |t| count(t, Role::Text, "approved") == 2 && !has(t, Role::Button, "Stop"));
    s.say(1, "question");
    s.wait_text("Which language");
    s.click(Role::Edit, "Your answer");
    s.text("Italian");
    s.node(Role::Tab, " · Needs an answer");
    s.shot("question");
    let submit = s.in_pane(1, Role::Button, "Send");
    s.hit(submit.bounds);
    s.wait("free response received", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "Italian")) && !has(t, Role::Button, "Stop"));
    assert!(!has(&s.tree(), Role::Tab, " · Needs an answer"));
    assert!(nodes(&s.tree(), Role::Text).iter().any(|n| n.name == "Italian"));
    s.shot("approval-replies");
    s.say(1, "slow 20");
    s.wait_text("streaming");
    let field = s.in_pane(1, Role::Edit, "Write");
    s.hit(field.bounds);
    s.text("course correction");
    s.click(Role::Button, "Steer");
    s.wait_text("Steered:");
    s.click(Role::Button, "Stop");
    s.wait("interrupt", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "fail");
    s.wait("failed turn", |t| has(t, Role::Text, "request failed") && !has(t, Role::Button, "Stop"));
    s.shot("fail");
    s.say(0, "crash");
    s.wait_text("Reconnect");
    s.shot("crash");
    s.click(Role::Button, "Reconnect");
    s.wait("reconnected", |t| !has(t, Role::Button, "Reconnect"));
    s.say(0, "text resumed");
    s.answer("resumed");
    let t = s.tree();
    for text in ["question", "slow 20", "course correction", "denied", "fail", "crash", "text resumed", "resumed"] {
        assert_eq!(count(&t, Role::Text, text), 1, "{text}");
    }
    assert_eq!((count(&t, Role::Text, "approve"), count(&t, Role::Text, "approved")), (3, 2));
    assert_eq!(nodes(&t, Role::Text).iter().map(|n| n.name.matches("Steered: course correction").count()).sum::<usize>(), 1);
    s.close();
    claude_receives_live_input_without_stopping_or_replaying_the_turn();
}

fn claude_receives_live_input_without_stopping_or_replaying_the_turn() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.pair();
    s.say(0, "question");
    s.wait("Claude Other", |t| has(t, Role::Edit, "Your answer"));
    s.click(Role::Edit, "Your answer");
    s.text("initial");
    s.ctrl('a');
    s.paste(ClipboardContent { text: Some("тест".into()), ..Default::default() });
    s.key(Key::Home, Mods::NONE);
    s.event(Event::Preedit(Preedit { text: "私".into(), cursor: None }));
    s.text("私");
    s.shot("claude-other");
    s.click(Role::Button, "Send");
    s.wait("custom response", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "私тест")) && !has(t, Role::Button, "Stop"));
    s.say(0, "slow 20");
    s.wait_text("streaming");
    let field = s.in_pane(0, Role::Edit, "Write");
    s.hit(field.bounds);
    s.text("live input for Claude");
    let steer = s.in_pane(0, Role::Button, "Steer");
    s.hit(steer.bounds);
    s.wait_text("Steered: live input for Claude");
    assert_eq!(count(&s.tree(), Role::Text, "live input for Claude"), 1);
    s.click(Role::Button, "Stop");
    s.wait("Claude interrupt", |t| !has(t, Role::Button, "Stop"));
    s.close();
}
