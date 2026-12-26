#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;

#[test]
#[ignore = "renders subagent navigation using SYNTRA_SHOTS and fake providers"]
fn agent_details() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.);
    s.open_workers();
    s.shot("active-workers");
    s.click(Role::MenuItem, "Review changes");
    s.wait("subagent", |t| has(t, Role::Button, "Main conversation") && has(t, Role::Heading, "Review changes"));
    s.shot("subagent");
    s.click(Role::Button, "Main conversation");
    s.wait("main", |t| !has(t, Role::Button, "Main conversation") && has(t, Role::Button, "2 agents · 3 tasks"));
    s.close();
}
