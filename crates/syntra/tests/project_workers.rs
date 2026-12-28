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
    s.click(Role::Button, "Working section options");
    assert_eq!(s.node(Role::MenuItem, "Visible chats").value.as_deref(), Some("6"));
    s.click(Role::MenuItem, "Visible chats");
    s.click(Role::MenuItem, "All");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Tabs and workspace");
    assert_eq!(s.node(Role::MenuItem, "Visible chats in the Active section").value.as_deref(), Some("All"));
    s.click(Role::MenuItem, "Visible chats in the Active section");
    s.shot("settings-active-menu");
    let choice = nodes(&s.tree(), Role::MenuItem).into_iter().find(|node| node.name == "8").unwrap().bounds;
    s.hit(choice);
    s.shot("settings-active");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Working section options");
    assert_eq!(s.node(Role::MenuItem, "Visible chats").value.as_deref(), Some("8"));
    s.click(Role::MenuItem, "Agents and tasks");
    assert!(has(&s.tree(), Role::MenuItem, "All chats in Working"));
    assert!(has(&s.tree(), Role::MenuItem, "agents 2"));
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
    let mut s = s.restart(true, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("workspace restored", |t| has(t, Role::Button, "Настройки"));
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Вкладки и панели");
    assert_eq!(s.node(Role::MenuItem, "Количество чатов в разделе").value.as_deref(), Some("8"));
    s.shot("settings-active-restored");
    s.close();
}
