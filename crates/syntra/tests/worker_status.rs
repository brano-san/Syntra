#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

fn completed_chats_can_send_again_while_two_background_tasks_keep_running() {
    for provider in ["Claude", "Codex"] {
        let shop = Workshop::new();
        let mut s = shop.start(false, 1280, 800, 1.);
        s.event(syntra_gfx::input::Event::ReducedMotion(true));
        s.select(0, provider);
        s.say(0, "tasks 2");
        s.answer("started");
        let idle = |t: &syntra_gfx::a11y::Tree| has(t, Role::Button, "0 agents · 2 tasks") && !has(t, Role::Button, "Working section options") && !has(t, Role::Status, "Working") && !has(t, Role::Tab, "Running");
        s.wait("only the background tasks remain", idle);
        s.shot(&format!("tasks-only-{provider}"));
        s.say(0, "text next-reply");
        s.answer("next-reply");
        s.wait("next turn completes while tasks remain available", idle);
        s.click(Role::Button, "0 agents · 2 tasks");
        s.wait("two live tasks remain accessible", |t| has(t, Role::MenuItem, "Background tasks · 2"));
        s.close();
    }
}

#[test]
fn agents_take_precedence_while_both_groups_run() {
    completed_chats_can_send_again_while_two_background_tasks_keep_running();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.event(syntra_gfx::input::Event::ReducedMotion(true));
    s.open_workers();
    s.shot("workers");
    s.click(Role::MenuItem, "Running agents · 2");
    assert_eq!(count(&s.tree(), Role::MenuItem, "Review changes"), 0);
    assert_eq!(count(&s.tree(), Role::MenuItem, "Run background tests"), 3);
    s.shot("agents-folded");
    s.click(Role::MenuItem, "Background tasks · 3");
    assert_eq!(count(&s.tree(), Role::MenuItem, "Run background tests"), 0);
    s.shot("both-folded");
    s.click(Role::MenuItem, "Background tasks · 3");
    assert_eq!(count(&s.tree(), Role::MenuItem, "Run background tests"), 3);
    s.click(Role::MenuItem, "Stop all agents");
    assert_eq!(count(&s.tree(), Role::Button, "2 agents · 3 tasks"), 1);
    s.click(Role::MenuItem, "Confirm stop");
    s.wait("only tasks remain", |t| count(t, Role::Button, "0 agents · 3 tasks") == 1);
    s.shot("tasks");
    let progress = s.in_pane(1, Role::Text, "streaming").name;
    s.wait("unrelated stream advances", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with(&progress) && n.name.len() > progress.len()));
    s.close();
}
