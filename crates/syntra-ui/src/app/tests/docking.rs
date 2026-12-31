use super::*;
use sidebar::Section;

mod pair_drop;

fn sidebar_press(a: &mut App, cx: &mut Window, origin: Action) -> Point {
    let r = a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == origin && a.surface.actions[h.action].2 == Region::Sidebar).unwrap().area;
    let at = Point { x: r.x + r.w * 0.5, y: r.y + r.h * 0.5 };
    a.event(Event::MouseDown { x: at.x, y: at.y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
    assert!(matches!(a.capture, Some(Capture::Drag(_))));
    at
}

fn release(a: &mut App, cx: &mut Window, x: f32, y: f32) {
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
}

#[test]
fn sidebar_new_inherits_the_drop_target_workspace_only_after_release() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let from = a.layout.focused();
    let target = a.solved.panes[1].0;
    let original = a.session(a.layout.pane(target).unwrap().active.unwrap()).unwrap();
    let before = a.layout.clone();
    let count = a.chats.len();
    let (x, y) = (1170., 375.);
    sidebar_press(&mut a, &mut cx, Action::New(from));
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.layout, before);
    assert_eq!(a.chats.len(), count);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    release(&mut a, &mut cx, x, y);
    sidebar_press(&mut a, &mut cx, Action::New(from));
    release(&mut a, &mut cx, -50., y);
    assert_eq!(a.layout, before);
    assert_eq!(a.chats.len(), count);
    sidebar_press(&mut a, &mut cx, Action::New(from));
    release(&mut a, &mut cx, x, y);
    assert_eq!(a.layout.focus_history().len(), 3);
    assert_eq!(a.chats.len(), count + 1);
    let created = &a.chats[&a.current().unwrap()];
    assert!(!created.persisted);
    assert_eq!(created.meta.root, a.chats[&original].meta.root);
    assert_ne!(created.meta.root.target, Target::Local);
}

#[test]
fn dragging_a_project_plus_keeps_its_explicit_folder() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.projects[0].collapsed = true;
    let project = a.projects[1].id;
    let folder = a.projects[1].workspaces[0].clone();
    frame(&mut a, 1280.);
    let row = button(&a, &Action::Expand(project));
    a.event(Event::MouseMove { x: row.x + 40., y: row.y + 8., mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    sidebar_press(&mut a, &mut cx, Action::NewIn(project, folder.id));
    release(&mut a, &mut cx, 1210., 350.);
    let meta = &a.chats[&a.current().unwrap()].meta;
    assert_eq!(meta.project, project);
    assert_eq!(meta.root, folder.root);
    assert_eq!(a.layout.focus_history().len(), 2);
}

#[test]
fn pinned_and_working_drag_move_one_live_tab_and_keep_the_draft() {
    for pinned in [true, false] {
        let mut a = scene(2);
        let mut cx = Window::default();
        let tab = a.active().unwrap();
        let id = a.current().unwrap();
        let live = a.chats[&id].live().unwrap();
        a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
        a.settings.working_open = true;
        frame(&mut a, 1280.);
        let target = a.solved.panes[1].0;
        let origin = if pinned { Action::Shortcut(Section::Pinned, id) } else { Action::Working(id) };
        sidebar_press(&mut a, &mut cx, origin);
        release(&mut a, &mut cx, 1030., 390.);
        assert_eq!(a.layout.home(tab), Some(target));
        assert_eq!(a.layout.focus_history().len(), 1);
        assert_eq!(a.layout.pane(target).unwrap().tabs.len(), 2);
        assert_eq!(a.current(), Some(id));
        assert_eq!(a.chats[&id].live(), Some(live));
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
    }
}

#[test]
fn recent_insertion_and_project_chat_click_respect_the_drag_threshold() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.chats.values().find(|c| c.meta.title == "История сообщений").unwrap().meta.id;
    frame(&mut a, 1280.);
    let at = sidebar_press(&mut a, &mut cx, Action::Reveal(id, None));
    assert_ne!(a.current(), Some(id));
    release(&mut a, &mut cx, at.x + 2., at.y);
    assert_eq!(a.current(), Some(id));
    let pane = a.layout.focused();
    let tab = a.active().unwrap();
    a.run(Action::New(pane), Rect::default(), &mut cx);
    a.settings.sidebar.projects_open = false;
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    sidebar_press(&mut a, &mut cx, Action::Shortcut(Section::Recent, id));
    release(&mut a, &mut cx, 290., 50.);
    assert_eq!(a.layout.pane(pane).unwrap().tabs[0].id, tab);
    assert_eq!(a.layout.session_tab(id), Some(tab));
}

#[test]
fn sidebar_chat_docks_on_every_edge_and_exactly_between_panes() {
    for (x, y, side) in [(310., 385., Side::Left), (1240., 385., Side::Right), (770., 90., Side::Top), (770., 680., Side::Bottom)] {
        let mut a = scene(0);
        a.settings.reduce_motion = true;
        let mut cx = Window::default();
        let id = a.chats.values().find(|c| c.meta.title == "История сообщений").unwrap().meta.id;
        frame(&mut a, 1280.);
        let old = a.layout.focused();
        sidebar_press(&mut a, &mut cx, Action::Reveal(id, None));
        release(&mut a, &mut cx, x, y);
        frame(&mut a, 1280.);
        assert_eq!(a.current(), Some(id));
        let first = a.solved.area(old).unwrap();
        let second = a.solved.area(a.layout.focused()).unwrap();
        assert!(match side {
            Side::Left => second.x < first.x,
            Side::Right => second.x > first.x,
            Side::Top => second.y < first.y,
            Side::Bottom => second.y > first.y,
        });
        let divider = a.solved.dividers[0].area;
        let focused = a.layout.focused();
        sidebar_press(&mut a, &mut cx, Action::New(focused));
        release(&mut a, &mut cx, divider.x + divider.w * 0.5, divider.y + divider.h * 0.5);
        frame(&mut a, 1280.);
        assert_eq!(a.solved.panes.len(), 3);
        assert_eq!(a.solved.panes[1].0, a.layout.focused());
    }
}

#[test]
fn four_columns_keep_the_docked_sidebar_until_a_pane_would_be_narrower_than_the_minimum() {
    let mut a = scene(3);
    a.settings.sidebar_open = true;
    a.settings.reduce_motion = true;
    assert_eq!(a.settings.sidebar_width, 276.);
    for (width, docked) in [(1280., true), (1179., true), (1178., false)] {
        frame(&mut a, width);
        assert_eq!(!a.crowded, docked, "{width}");
        assert_eq!(a.solved.panes.len(), 4);
        assert!(a.solved.panes.iter().all(|(_, pane)| pane.w >= MIN.w));
        assert_eq!(a.space.x, if docked { 276. } else { 0. });
    }
    let guide = include_str!("../../../../../docs/architecture/ui.md");
    assert!(guide.contains(&format!("| Минимум панели | {}×{} |", MIN.w, MIN.h)));
}

#[test]
fn a_fifth_column_uses_the_same_sidebar_drawer_fallback_as_resizing() {
    let mut a = scene(3);
    a.settings.sidebar_open = true;
    a.settings.sidebar_width = 260.;
    a.settings.reduce_motion = true;
    frame(&mut a, 1280.);
    assert_eq!(a.solved.panes.len(), 4);
    assert!(!a.crowded);
    a.run(Action::Split(Side::Right), Rect::default(), &mut Window::default());
    frame(&mut a, 1280.);
    assert!(a.crowded);
    assert_eq!(a.solved.panes.len(), 5);
    assert!(!a.solved.overflow);
}

#[test]
fn zoomed_split_checks_all_hidden_columns_and_rejects_overflow() {
    let mut a = scene(3);
    let mut cx = Window::default();
    let first = a.layout.focused();
    a.run(Action::ZoomPane(first), Rect::default(), &mut cx);
    frame(&mut a, 1130.);
    assert_eq!(a.solved.panes.len(), 1);
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    frame(&mut a, 1130.);
    assert!(a.zoomed.is_none());
    assert_eq!(a.solved.panes.len(), 5);
    let before = a.layout.clone();
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    assert_eq!(a.layout, before);
    drag(&mut a, &mut cx, Action::New(first), 1110., 300., None);
    assert_eq!(a.layout, before);
}

#[test]
fn closing_split_replays_glyphs_without_live_controls_and_never_resurrects_the_tab() {
    let mut a = scene(1);
    a.motion = true;
    a.settings.reduce_motion = false;
    a.settings.sidebar_open = false;
    let mut gfx = Gfx::new(TestText, 2048);
    let mut cx = Window::default();
    let base = info(1280., 820.);
    let render = |app: &mut App, g: &mut Gfx<TestText>, ms| app.frame(g, FrameInfo { now: base.now + Duration::from_millis(ms), ..base });
    render(&mut a, &mut gfx, 0);
    let survivor = a.layout.focused();
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    let new = a.layout.focused();
    let tab = a.layout.pane(new).unwrap().active.unwrap();
    render(&mut a, &mut gfx, 5);
    assert_eq!(a.solved.area(new).unwrap().w, 0.);
    render(&mut a, &mut gfx, 61);
    let mid = a.solved.area(new).unwrap();
    assert!(mid.w > 0. && mid.w < 640.);
    render(&mut a, &mut gfx, 245);
    let target = a.solved.area(new).unwrap();
    assert!(target.w > mid.w);
    a.run(Action::Close(tab), Rect::default(), &mut cx);
    render(&mut a, &mut gfx, 250);
    render(&mut a, &mut gfx, 323);
    assert!(a.layout.tab(tab).is_err());
    assert!(a.solved.area(new).is_none());
    let live = a.solved.area(survivor).unwrap();
    assert!(live.w > 640. && live.w < 1280.);
    assert!(gfx.dl.instances.iter().any(|i| i.rect[0] > live.w && i.clip[0] >= live.w && i.uv[2] > 0. && i.rect[1] > 40. && i.rect[1] < 800.));
    assert!(!a.surface.actions.iter().any(|(_, act, _)| *act == Action::Focus(new)));
    render(&mut a, &mut gfx, 465);
    assert_eq!(a.solved.area(survivor).unwrap().w, 1280.);
    a.settings.reduce_motion = true;
    a.run(Action::Split(Side::Bottom), Rect::default(), &mut cx);
    render(&mut a, &mut gfx, 470);
    assert_eq!(a.solved.panes, a.layout.solve(a.space, MIN, 1.).panes);
}
