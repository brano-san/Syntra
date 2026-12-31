use super::*;

#[test]
fn pair_drop_keeps_both_tab_strip_edges_for_reordering() {
    for right in [true, false] {
        let mut a = scene(2);
        let mut cx = Window::default();
        frame(&mut a, 1920.);
        let (pane, r) = a.solved.panes[usize::from(right)];
        a.run(Action::New(pane), Rect::default(), &mut cx);
        let tab = a.active().unwrap();
        a.run(Action::New(pane), Rect::default(), &mut cx);
        frame(&mut a, 1920.);
        let x = if right { r.x + 8. } else { r.x + r.w - 8. };
        drag(&mut a, &mut cx, Action::Tab(tab), x, r.y + 15., None);
        assert_eq!(a.layout.focus_history().len(), 2);
        assert_eq!(a.layout.pane(pane).unwrap().tabs[if right { 0 } else { 2 }].id, tab);
    }
}

#[test]
fn pair_drop_falls_back_to_column_for_uneven_neighbours() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1920.);
    a.run(Action::Focus(a.solved.panes[1].0), Rect::default(), &mut cx);
    a.run(Action::Split(Side::Bottom), Rect::default(), &mut cx);
    frame(&mut a, 1920.);
    assert_eq!(a.solved.panes.len(), 3);
    let r = a.solved.dividers.iter().find(|d| d.axis == Axis::Horizontal).unwrap().area;
    let (x, y) = (r.x, r.y + r.h - 30.);
    let pane = a.layout.focused();
    sidebar_press(&mut a, &mut cx, Action::New(pane));
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
    assert!(matches!(&a.capture, Some(Capture::Drag(d)) if d.pair.is_none() && matches!(d.dest, Some(Destination::Edge { .. })) && d.preview.is_some()));
    release(&mut a, &mut cx, x, y);
    assert_eq!(a.layout.focus_history().len(), 4);
}

#[test]
fn pair_drop_preview_is_the_committed_rectangle_and_zoom_restores_it() {
    for above in [true, false] {
        let mut a = scene(3);
        a.settings.sidebar_open = true;
        a.settings.reduce_motion = true;
        let mut cx = Window::default();
        frame(&mut a, 1700.);
        let original = a.layout.clone();
        let panes = a.solved.panes.clone();
        let divider = a.solved.dividers[1].area;
        let x = divider.x + divider.w * 0.5;
        let y = if above { divider.y + 8. } else { divider.y + divider.h - 4. };
        sidebar_press(&mut a, &mut cx, Action::New(original.focused()));
        a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
        frame(&mut a, 1700.);
        let Some(Capture::Drag(d)) = &a.capture else { panic!() };
        assert_eq!(d.pair.unwrap().above, above);
        let bounds = d.preview.unwrap();
        assert_eq!(a.layout, original);
        a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
        frame(&mut a, 1700.);
        let pane = a.layout.focused();
        assert_eq!(a.solved.area(pane), Some(bounds));
        assert_eq!(a.solved.panes.len(), 5);
        for (id, r) in [panes[0], panes[3]] {
            assert_eq!(a.solved.area(id), Some(r))
        }
        a.run(Action::ZoomPane(pane), Rect::default(), &mut cx);
        frame(&mut a, 1700.);
        assert_eq!(a.solved.panes.len(), 1);
        a.run(Action::ZoomPane(pane), Rect::default(), &mut cx);
        frame(&mut a, 1700.);
        assert_eq!(a.solved.area(pane), Some(bounds));
        assert!(a.take_effects().iter().any(|e| matches!(e,Effect::SaveLayout(l) if l.home(a.active().unwrap())==Some(pane))));
    }
}

#[test]
fn pair_drop_opens_existing_sidebar_chat_only_after_release() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let id = a.chats.values().find(|c| c.meta.title == "Навигация по вкладкам").unwrap().meta.id;
    let old = a.layout.clone();
    let count = a.chats.len();
    let divider = a.solved.dividers[0].area;
    let (x, y) = (divider.x + 7., divider.y + divider.h - 18.);
    sidebar_press(&mut a, &mut cx, Action::Reveal(id, None));
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.layout, old);
    assert_eq!(a.layout.session_tab(id), None);
    release(&mut a, &mut cx, x, y);
    frame(&mut a, 1280.);
    assert_eq!(a.solved.panes.len(), 3);
    assert_eq!(a.chats.len(), count);
    assert_eq!(a.layout.session_tab(id), a.active());
    assert_eq!(a.current(), Some(id));
    assert!(a.solved.area(a.layout.focused()).unwrap().y > 200.);
}

#[test]
fn pair_drop_ignores_stale_releases_and_cancelled_drags() {
    for event in [Event::CaptureLost, Event::Focus(false), Event::Key { key: Key::Escape, pressed: true, repeat: false, mods: Mods::NONE }, Event::Resized { width: 1280, height: 480 }] {
        let mut a = scene(2);
        let mut cx = Window::default();
        frame(&mut a, 1280.);
        let original = a.layout.clone();
        let divider = a.solved.dividers[0].area;
        let (x, y) = (divider.x, divider.y + 7.);
        sidebar_press(&mut a, &mut cx, Action::New(original.focused()));
        a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
        assert!(matches!(&a.capture,Some(Capture::Drag(d)) if d.pair.is_some() && d.preview.is_some()));
        a.event(event, &mut cx);
        a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
        assert!(a.capture.is_none());
        assert_eq!(a.layout, original);
    }
}

#[test]
fn pair_drop_moves_one_running_tab_with_its_draft_and_disallows_own_last_tab() {
    let mut a = scene(3);
    let mut cx = Window::default();
    frame(&mut a, 1600.);
    let tab = a.active().unwrap();
    let id = a.current().unwrap();
    let live = a.chats[&id].live();
    a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    let initial = a.layout.clone();
    let first = a.solved.dividers[0].area;
    drag(&mut a, &mut cx, Action::Tab(tab), first.x, first.y + 15., None);
    assert_eq!(a.layout, initial);
    frame(&mut a, 1600.);
    let middle = a.solved.dividers[1].area;
    drag(&mut a, &mut cx, Action::Tab(tab), middle.x, middle.y + middle.h - 15., None);
    frame(&mut a, 1600.);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.active(), Some(tab));
    assert_eq!(a.solved.panes.len(), 4);
    assert!(a.solved.area(a.layout.focused()).unwrap().y > 200.);
    assert_eq!(a.chats[&id].live(), live);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
}

#[test]
fn pair_drop_keeps_middle_divider_and_single_pane_edges_distinct() {
    for middle in [true, false] {
        let mut a = scene(2);
        let mut cx = Window::default();
        frame(&mut a, 1420.);
        let left = a.solved.panes[0].1;
        let divider = a.solved.dividers[0].area;
        let (x, y) = if middle { (divider.x, divider.y + divider.h * 0.5) } else { (left.x + left.w * 0.5, left.y + left.h - 18.) };
        let pane = a.layout.focused();
        sidebar_press(&mut a, &mut cx, Action::New(pane));
        release(&mut a, &mut cx, x, y);
        frame(&mut a, 1420.);
        assert_eq!(a.solved.panes.len(), 3);
        let r = a.solved.area(a.layout.focused()).unwrap();
        if middle {
            assert_eq!(r.h, left.h)
        } else {
            assert_eq!(r.w, left.w);
            assert!(r.h < left.h)
        }
    }
}
