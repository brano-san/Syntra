#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use stage::*;

#[test]
fn agents_take_precedence_and_stopping_one_task_is_local() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.event(syntra_gfx::input::Event::ReducedMotion(true));
    s.open_workers();
    s.key(Key::Escape, Mods::NONE);
    s.move_to((0., 0.));
    let pill = s.node(Role::Button, "2 agents · 3 tasks");
    let frame = s.pixels();
    let label = s.crop(&frame, pill.bounds);
    s.hit(pill.bounds);
    let tree = s.tree();
    let stop = tree.nodes.iter().find(|n| n.enabled && n.name.starts_with("Stop · Run background tests") && n.role == Role::MenuItem).expect("one task must be stoppable without stopping the group");
    s.hit(stop.bounds);

    s.wait("one stopped", |t| has(t, Role::Button, "2 agents · 2 tasks"));
    if has(&s.tree(), Role::Menu, "") {
        s.key(Key::Escape, Mods::NONE);
    }
    s.move_to((0., 0.));
    let both = s.node(Role::Button, "2 agents · 2 tasks");
    let frame = s.pixels();
    assert!(label == s.crop(&frame, both.bounds), "visible status must stay at 2 agents");
    let progress = s.in_pane(1, Role::Text, "streaming").name;
    s.wait("second stream continues", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with(&progress) && n.name.len() > progress.len()));
    s.close();
}
