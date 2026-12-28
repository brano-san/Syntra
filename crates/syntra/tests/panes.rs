#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use syntra_gfx::input::{Key, Mods, Event, MouseButton};
use syntra_gfx::render::Rect;

fn layout(s: &mut Stage) -> Vec<(u64, Rect, Option<bool>)> {
    nodes(&s.tree(), Role::Tab).iter().map(|n| (n.id, n.bounds, n.selected)).collect()
}

fn new_chat(s: &mut Stage) -> (f32, f32) {
    let t = s.tree();
    center(nodes(&t, Role::Button).into_iter().find(|n| n.name == "New chat" && n.bounds.x < 20.).unwrap().bounds)
}

fn split(s: &mut Stage, i: usize, down: bool) {
    let strip = s.pane(i);
    let at = if down { (center(strip).0, 1070.) } else { (strip.right() - 10., 540.) };
    let from = new_chat(s);
    let count = layout(s).len();
    s.drag(from, at);
    assert_eq!(layout(s).len(), count + 1);
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), count + 1);
}

#[test]
fn split_move_resize_reopen_without_dimming() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    for escape in [true, false] {
        let before = layout(&mut s);
        let from = new_chat(&mut s);
        let at = (1910., 540.);
        s.press(from, MouseButton::Left);
        s.move_to(at);
        assert!(s.desk.captured);
        if escape {
            s.shot("drag-preview");
            s.key(Key::Escape, Mods::NONE);
        } else {
            s.event(Event::CaptureLost);
        }
        assert!(!s.desk.captured);
        s.release(at, MouseButton::Left);
        assert_eq!(layout(&mut s), before);
    }
    s.event(Event::ReducedMotion(true));
    split(&mut s, 0, false);
    split(&mut s, 1, true);
    split(&mut s, 0, true);
    s.shot("four-panes");
    let mut samples = Vec::new();
    for i in 0..4 {
        let field = s.in_pane(i, Role::Edit, "");
        s.hit(field.bounds);
        let frame = s.pixels();
        let tab = s.in_pane(i, Role::Tab, "").bounds;
        assert_eq!(s.sample(&frame, tab.x + 10., tab.y + 1.), [29, 29, 29, 255]);
        assert_eq!(s.sample(&frame, tab.x + 50., tab.y + 6.), [54, 54, 54, 255]);
        let selected_surface = s.sample(&frame, tab.x + 50., tab.y + 3.);
        assert_eq!(selected_surface, [54, 54, 54, 255]);
        let greetings = nodes(&s.tree(), Role::Heading).iter().map(|n| s.crop(&frame, n.bounds)).collect::<Vec<_>>();
        assert_eq!(greetings.len(), 4);
        let pixels = greetings[i].as_chunks::<4>().0;
        assert!(pixels.contains(&[25, 25, 25, 255]));
        assert!(pixels.iter().any(|p| p[0] > 220));
        if i == 0 {
            samples = greetings;
        } else {
            assert!(samples == greetings, "focus in pane {i} changed greeting or background");
        }
    }
    for horizontal in [false, true] {
        let t = s.tree();
        let d = nodes(&t, Role::Splitter).into_iter().find(|n| n.bounds.x > 300. && (n.bounds.w > n.bounds.h) == horizontal).unwrap().bounds;
        let (x, y) = center(d);
        let before = layout(&mut s);
        s.drag((x, y), if horizontal { (x, y + 52.) } else { (x + 64., y) });
        assert_ne!(layout(&mut s), before);
    }
    let before = layout(&mut s);
    s.ctrl('b');
    assert!(!has(&s.tree(), Role::Tree, ""));
    s.wait("sidebar slides out", |t| nodes(t, Role::TabList)[0].bounds.x == 0.);
    assert_eq!(s.pane(0).x, 0.);
    s.click(Role::Button, "Toggle sidebar");
    s.wait("sidebar slides back", |t| nodes(t, Role::TabList)[0].bounds.x == before[0].1.x);
    assert_eq!(layout(&mut s), before);
    s.ctrl('t');
    s.say(3, "text travelling");
    s.answer("travelling");
    let tab = s.node(Role::Tab, "travelling");
    let destination = s.pane(0);
    s.drag(center(tab.bounds), center(destination));
    assert_eq!(layout(&mut s).len(), 5);
    assert_eq!(s.in_pane(0, Role::Tab, "travelling").selected, Some(true));
    s.ctrl('w');
    assert!(!has(&s.tree(), Role::Tab, "travelling"));
    s.key(Key::Char('t'), Mods::CTRL_SHIFT);
    s.answer("travelling");
    assert_eq!(s.in_pane(0, Role::Tab, "travelling").selected, Some(true));
    s.shot("moved-reopened");
    s.close();
}
