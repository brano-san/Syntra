#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_gfx::render::Rect;

fn layout(s: &mut Stage) -> Vec<(u64, Rect, Option<bool>)> {
    nodes(&s.tree(), Role::Tab).iter().map(|n| (n.id, n.bounds, n.selected)).collect()
}

#[test]
fn temporary_zoom_keeps_reading_and_drafts_and_surfaces_hidden_requests() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.event(Event::ReducedMotion(true));
    s.ctrl('b');
    s.ctrl('t');
    s.ctrl('d');
    let divider = s.node(Role::Splitter, "").bounds;
    let (x, y) = center(divider);
    s.drag((x, y), (x - 90., y));
    s.text("Background draft");
    for i in 0..11 {
        let line = format!("orchard row {i}");
        s.say(0, &format!("text {line}"));
        s.answer(&line);
    }
    let list = s.in_pane(0, Role::List, "");
    s.wheel(list.bounds, 9.5);
    s.wait_text("Jump to latest");
    let anchor = s.node(Role::Text, "text orchard row 5").bounds;
    let tabs = layout(&mut s);
    let zoom = s.in_pane(0, Role::Button, "Maximize pane");
    s.hit(zoom.bounds);
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 1);
    assert_eq!(s.pane(0).w, 1366.);
    assert_eq!(layout(&mut s).len(), 2);
    s.text("Keep focus");
    s.key(Key::Char('m'), Mods::CTRL_SHIFT);
    assert_eq!(layout(&mut s), tabs);
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("Keep focus"));
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("Background draft"));
    assert!((s.node(Role::Text, "text orchard row 5").bounds.y - anchor.y).abs() <= 2.);
    let other = s.in_pane(1, Role::Edit, "");
    s.hit(other.bounds);
    s.ctrl('a');
    s.text("approve");
    s.key(Key::Enter, Mods::NONE);
    s.hit(zoom.bounds);
    s.wait("background approval", |t| has(t, Role::Button, "Needs approval · approve"));
    s.shot("zoom-approval");
    s.resize(520, 670, 1.25);
    s.shot("zoom-narrow");
    s.click(Role::Button, "Needs approval · approve");
    s.wait_text("Allow once");
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 2);
    s.resize(1366, 768, 1.);
    s.key(Key::Char('m'), Mods::CTRL_SHIFT);
    s.click(Role::Button, "Restore panes");
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 2);
    s.key(Key::Char('m'), Mods::CTRL_SHIFT);
    let mut s = s.restart(true, 1.);
    s.wait("restored panes", |t| count(t, Role::Button, "Развернуть панель") == 2);
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("Keep focus"));
    s.close();
}
