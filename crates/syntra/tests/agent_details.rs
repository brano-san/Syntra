#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
#[ignore = "renders subagent navigation using SYNTRA_SHOTS and fake providers"]
fn agent_details() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.);
    s.event(syntra_gfx::input::Event::ReducedMotion(true));
    s.open_workers();
    let settled = std::time::Instant::now();
    s.wait("workers menu", |_| settled.elapsed() >= std::time::Duration::from_millis(180));
    s.shot("active-workers");
    s.click(Role::MenuItem, "Review changes");
    s.wait("subagent", |t| has(t, Role::Button, "Main conversation") && has(t, Role::Heading, "Review changes"));
    s.wait("read-only child assignment", |t| has(t, Role::Text, "Read only") && has(t, Role::Text, "Review changes") && has(t, Role::Status, "No output yet") && has(t, Role::Button, "Stop · Review changes"));
    assert_eq!(nodes(&s.tree(), Role::Edit).len(), 1);
    s.shot("subagent");
    s.resize(1920, 1080, 1.25);
    s.shot("subagent-125");
    s.wait("child result", |t| has(t, Role::Status, "Finished") && count(t, Role::Text, "Checks passed") == 1 && !has(t, Role::Button, "Stop · Review changes"));
    s.shot("subagent-complete");
    let mut s = s.restart(false, 1.);
    s.wait("restored child", |t| has(t, Role::Button, "Main conversation") && has(t, Role::Text, "Review changes") && has(t, Role::Text, "Checks passed"));
    s.shot("subagent-restored");
    s.click(Role::Button, "Main conversation");
    s.wait("main", |t| !has(t, Role::Button, "Main conversation") && has(t, Role::Text, "agents 2") && has(t, Role::Text, "tasks 3"));
    s.close();
}
