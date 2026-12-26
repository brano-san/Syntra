#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn agents_take_precedence_while_both_groups_run() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.open_workers();
    s.shot("workers");
    s.click(Role::MenuItem, "Stop all agents");
    assert_eq!(count(&s.tree(), Role::Button, "2 agents · 3 tasks"), 1);
    s.click(Role::MenuItem, "Confirm stop");
    s.wait("only tasks remain", |t| count(t, Role::Button, "0 agents · 3 tasks") == 1);
    s.shot("tasks");
    let progress = s.in_pane(1, Role::Text, "streaming").name;
    s.wait("unrelated stream advances", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with(&progress) && n.name.len() > progress.len()));
    s.close();
}
