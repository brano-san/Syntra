#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;
use std::time::Instant;

#[test]
fn fifty_agents_do_not_steal_the_other_panes_focus_or_move_its_reading_position() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.say(1, "text Anchor");
    s.answer("Anchor");
    s.say(0, "agents 50 quick");
    s.wait("all workers are active", |t| has(t, Role::Button, "50 agents · 0 tasks"));
    let input = s.in_pane(1, Role::Edit, "");
    s.hit(input.bounds);
    s.text("keep this");
    let anchor = s.in_pane(1, Role::Text, "Anchor").bounds;
    let mut frames = 0;
    let start = Instant::now();
    s.wait("one group completes", |t| {
        frames += 1;
        assert!(nodes(t, Role::Text).iter().any(|n| n.name.contains("Anchor") && n.bounds == anchor));
        assert_eq!(nodes(t, Role::Edit).iter().filter(|n| n.value.as_deref() == Some("keep this")).count(), 1);
        assert!(count(t, Role::Button, "Turn metrics") <= 2);
        has(t, Role::Button, "Completed · 50") && !has(t, Role::Button, "Stop")
    });
    eprintln!("50 agents, {frames} frames in {:?}", start.elapsed());
    s.text(" draft");
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("keep this draft"));
    assert_eq!(count(&s.tree(), Role::Button, "Turn metrics"), 2);
    s.shot("fifty-agents");
    s.close();
}
