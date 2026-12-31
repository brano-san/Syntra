#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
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
        s.click(Role::Button, choice);
        s.answer(answer);
    }
    s.say(1, "question");
    s.wait_text("Which language");
    s.click(Role::Edit, "Your answer");
    s.text("Italian");
    s.shot("question");
    s.click(Role::Button, "Answer");
    s.wait("free response received", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "Italian")) && !has(t, Role::Button, "Stop"));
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
    for text in ["question", "slow 20", "course correction", "approved", "denied", "fail", "crash", "text resumed", "resumed"] {
        assert_eq!(count(&t, Role::Text, text), 1, "{text}");
    }
    assert_eq!(count(&t, Role::Text, "approve"), 2);
    assert_eq!(nodes(&t, Role::Text).iter().map(|n| n.name.matches("Steered: course correction").count()).sum::<usize>(), 1);
    s.close();
}
