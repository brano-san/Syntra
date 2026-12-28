#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{DropPhase, Event, Key, Mods, MouseButton};
use std::time::{Duration, Instant};

fn finish_transition(s: &mut Stage) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(250) {
        s.step(Duration::from_millis(12));
    }
}

#[test]
fn files_target_only_the_hovered_pane_and_zoom_preserves_both_editors() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.pair();
    s.say(0, "text First reply");
    s.answer("First reply");
    s.say(1, "text Second reply");
    s.answer("Second reply");
    for (i, draft) in ["First draft", "Second draft"].into_iter().enumerate() {
        let edit = s.in_pane(i, Role::Edit, "Write").bounds;
        s.hit(edit);
        s.text(draft);
    }
    let path = shop.0.join("chart.png");
    let mut data = vec![];
    let colors = (0..180 * 90).flat_map(|i| if (i / 180) % 45 > 22 && (i % 180) / 12 % 2 == 0 { [76, 140, 226, 255] } else { [42, 47, 55, 255] }).collect::<Vec<_>>();
    png(&mut data, 180, 90, &colors);
    std::fs::write(&path, data).unwrap();
    let note = shop.0.join("results.txt");
    std::fs::write(&note, b"Daily report").unwrap();
    let panes = [s.pane(0), s.pane(1)];
    let x = panes[0].x + panes[0].w / 2.;
    let y = 300.;
    s.event(Event::Files { x, y, phase: DropPhase::Over, paths: vec![] });
    finish_transition(&mut s);
    s.shot("drop-target");
    s.event(Event::Files { x, y, phase: DropPhase::Drop, paths: vec![path, note] });
    s.wait("drop images", |t| has(t, Role::Image, "chart.png"));
    s.in_pane(0, Role::Image, "chart.png");
    assert_eq!(nodes(&s.tree(), Role::Image).len(), 1);
    let drafts = |s: &mut Stage| {
        for (i, text) in ["First draft", "Second draft"].into_iter().enumerate() {
            assert_eq!(s.in_pane(i, Role::Edit, "Write").value.as_deref(), Some(text));
        }
    };
    drafts(&mut s);
    s.shot("drop-attached");
    let first = s.in_pane(0, Role::Edit, "Write").bounds;
    s.hit(first);
    let button = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "Maximize active pane" && n.bounds.y < 36.).unwrap().bounds;
    s.hit(button);
    s.wait("one pane", |t| nodes(t, Role::TabList).len() == 1);
    s.in_pane(0, Role::Image, "chart.png");
    s.shot("pane-maximized");
    s.key(Key::Char('m'), Mods::CTRL_SHIFT);
    s.wait("both panes", |t| nodes(t, Role::TabList).len() == 2);
    assert_eq!([s.pane(0), s.pane(1)], panes);
    drafts(&mut s);
    let tab = s.in_pane(1, Role::Tab, "").bounds;
    let (x, y) = center(tab);
    s.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 2, mods: Mods::NONE });
    s.release((x, y), MouseButton::Left);
    s.wait("other pane maximized", |t| nodes(t, Role::TabList).len() == 1);
    assert_eq!(s.in_pane(0, Role::Edit, "Write").value.as_deref(), Some("Second draft"));
    s.key(Key::Char('m'), Mods::CTRL_SHIFT);
    s.settle();
    drafts(&mut s);
    assert_eq!([s.pane(0), s.pane(1)], panes);
    s.hit(first);
    s.key(Key::Enter, Mods::NONE);
    s.wait("accepted user message", |t| has(t, Role::Text, "First draft") && nodes(t, Role::Image).len() == 1);
    s.settle();
    finish_transition(&mut s);
    s.shot("bubble-mixed");
    s.resize(2560, 1440, 1.25);
    s.shot("workspace-wide");
    for w in [950, 800, 640] {
        s.resize(w, 720, 1.);
        let bar = s.tree();
        let overflow = nodes(&bar, Role::Button).into_iter().find(|n| n.name == "Chat actions" && n.bounds.y < 36.).unwrap();
        assert!(overflow.bounds.right() <= w as f32 - 138.);
        s.hit(overflow.bounds);
        s.node(Role::MenuItem, "Split");
        finish_transition(&mut s);
        s.shot(&format!("overflow-{w}"));
        s.key(Key::Escape, Mods::NONE);
    }
    s.close();
}
