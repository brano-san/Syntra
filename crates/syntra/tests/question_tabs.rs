#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn pending_question_survives_tab_switch_and_only_clears_after_an_answer() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.select(0, "Codex");
    s.say(0, "question");
    let label = "question · Needs an answer";
    s.wait("pending question", |t| has(t, Role::TreeItem, label) && has(t, Role::Tab, label));
    s.ctrl('t');
    let tab = s.node(Role::Tab, label);
    assert_eq!(tab.selected, Some(false));
    assert_eq!(tab.help.as_deref(), Some("question\nReply required"));
    s.wait("new tab expanded", |t| nodes(t, Role::Tab).iter().any(|n| n.selected == Some(true) && n.bounds.w >= 220.));
    s.shot("question-background");
    s.click(Role::Tab, label);
    s.wait_text("Which language");
    assert_eq!(s.node(Role::Tab, label).selected, Some(true));
    s.click(Role::Edit, "Your answer");
    s.text("French");
    s.node(Role::Tab, label);
    s.click(Role::Button, "Answer");
    s.wait("provider accepted the answer", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "French")));
    assert!(!has(&s.tree(), Role::Tab, label));
    assert!(!has(&s.tree(), Role::TreeItem, label));
    s.close();
}
