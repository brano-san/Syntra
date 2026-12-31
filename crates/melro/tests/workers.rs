#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use stage::*;

#[test]
#[ignore = "Workers offers only Stop all tasks"]
fn agents_take_precedence_and_stopping_one_task_is_local() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.open_workers();
    let tree = s.tree();
    let stop = tree.nodes.iter().find(|n| n.enabled && n.name.starts_with("Stop task") && n.role == Role::MenuItem).expect("one task must be stoppable without stopping the group");
    s.hit(stop.bounds);

    s.wait("one stopped", |t| has(t, Role::Button, "2 agents · 2 tasks"));
    let progress = s.in_pane(1, Role::Text, "streaming").name;
    s.wait("second stream continues", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with(&progress) && n.name.len() > progress.len()));
    s.close();
}
