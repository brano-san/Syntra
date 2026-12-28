#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

fn sidebar_new(s: &mut Stage) -> (f32, f32) {
    let tree = s.tree();
    center(nodes(&tree, Role::Button).into_iter().find(|node| node.name == "New chat" && node.bounds.x < 20.).unwrap().bounds)
}

#[test]
fn drag_history_and_new_chat_across_a_wide_workspace() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 2160, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Inspect project");
    s.answer("Inspect project");
    s.ctrl('w');
    s.text("Keep this draft");
    s.wait("draft saved in sidebar", |tree| has(tree, Role::TreeItem, "New chat"));
    for count in 2..=4 {
        let from = sidebar_new(&mut s);
        s.drag(from, (2130., 440.));
        assert_eq!(nodes(&s.tree(), Role::TabList).len(), count);
    }
    let from = center(s.node(Role::TreeItem, "Inspect project").bounds);
    let edge = (s.pane(1).right() - 24., 440.);
    s.press(from, MouseButton::Left);
    s.move_to(edge);
    s.shot("sidebar-fifth-preview");
    s.key(Key::Escape, Mods::NONE);
    s.release(edge, MouseButton::Left);
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 4);
    let from = center(s.node(Role::TreeItem, "Inspect project").bounds);
    s.drag(from, edge);
    assert_eq!(s.in_pane(2, Role::Tab, "Inspect project").selected, Some(true));
    s.shot("sidebar-fifth-chat");
    for count in 6..=8 {
        let from = sidebar_new(&mut s);
        s.drag(from, (2156., 440.));
        let tree = s.tree();
        let panes = nodes(&tree, Role::TabList);
        assert_eq!(panes.len(), count);
        assert!(panes.iter().all(|n| n.bounds.w >= 225. && (n.bounds.w - panes[0].bounds.w).abs() <= 1.));
    }
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("Keep this draft"));
    s.shot("sidebar-eight-panes");
    let from = sidebar_new(&mut s);
    s.drag(from, (2156., 440.));
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 9);
    s.ctrl('\\');
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 9);
    let mut s = s.restart(false, 1.);
    s.wait("nine panes and draft restored", |tree| nodes(tree, Role::TabList).len() == 9 && nodes(tree, Role::Edit).iter().any(|node| node.value.as_deref() == Some("Keep this draft")));
    assert_eq!(nodes(&s.tree(), Role::Tab).iter().filter(|n| n.name.contains("Inspect project")).count(), 1);
    s.close();
}
