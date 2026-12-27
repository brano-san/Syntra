#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn inspect_a_hidden_owner_and_stop_just_one_task() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 760, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Claude");
    s.say(0, "agents 2");
    s.wait("agents", |t| has(t, Role::Button, "2 agents · 0 tasks") && has(t, Role::Text, "started"));
    s.say(0, "tasks 3");
    s.wait("tasks", |t| has(t, Role::Button, "2 agents · 3 tasks"));
    s.ctrl('t');
    s.text("Draft in a different chat");
    s.click(Role::Button, "All active chats and unread results");
    s.click(Role::MenuItem, "Agents and tasks by project");
    let t = s.tree();
    assert!(has(&t, Role::Heading, "Orchard"));
    assert_eq!(nodes(&t, Role::MenuItem).iter().filter(|n| n.name.starts_with("Agent · Review changes")).count(), 2);
    let stops: Vec<_> = nodes(&t, Role::MenuItem).into_iter().filter(|n| n.name.starts_with("Stop · Task · Run background tests")).collect();
    assert_eq!(stops.len(), 3);
    s.shot("project-workers");
    s.hit(stops[1].bounds);
    s.ctrl('k');
    s.text("agents and tasks");
    s.click(Role::MenuItem, "Agents and tasks by project");
    s.wait("only the chosen task stops", |t| {
        let count_stops = |prefix| nodes(t, Role::MenuItem).into_iter().filter(|n| n.name.starts_with(prefix)).count();
        count_stops("Stop · Task · Run background tests") == 2 && count_stops("Stop · Agent · Review changes") == 2
    });
    s.resize(520, 670, 1.25);
    s.shot("project-workers-narrow");
    s.click(Role::MenuItem, "Show finished");
    assert!(has(&s.tree(), Role::MenuItem, "Task · Run background tests"));
    assert!(!has(&s.tree(), Role::MenuItem, "Stop ·"));
    s.click(Role::MenuItem, "Show running");
    s.click(Role::MenuItem, "Agent · Review changes");
    s.wait_text("Read only");
    s.resize(1280, 760, 1.);
    s.click(Role::Button, "Main conversation");
    s.wait("local workers still available", |t| has(t, Role::Button, "2 agents · 2 tasks"));
    s.key(Key::Tab, Mods::CTRL);
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("Draft in a different chat"));
    s.close();
}
