use super::*;

fn quiet(index: usize) -> App {
    let mut a = scene(index);
    a.settings.working = false;
    a.settings.appearance.shimmer = false;
    a.quota = QuotaCache::default();
    a
}

fn hits(a: &App, action: &Action) -> bool {
    a.surface.actions.iter().any(|(_, a, _)| a == action)
}

fn selection(g: &Gfx<TestText>) -> f32 {
    g.dl.instances.iter().find(|i| i.color == DARK.selected.0 && i.rect[1] == 39. && i.rect[3] == 28.).unwrap().rect[0]
}

#[test]
fn opening_and_closing_use_visible_tab_geometry_and_leave_no_old_actions() {
    let mut app = quiet(0);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let draw = |app: &mut App, g: &mut Gfx<TestText>, ms| app.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    let pane = app.layout.focused();
    let one = app.active().unwrap();
    assert!(draw(&mut app, &mut g, 0).next.is_none());
    let plus = button(&app, &Action::New(pane));
    key(&mut app, &mut cx, Key::Char('t'), Mods::CTRL);
    let two = app.active().unwrap();
    assert_ne!(one, two);
    assert!(draw(&mut app, &mut g, 10).next.is_some());
    assert!(button(&app, &Action::Close(two)).x >= plus.right());
    let small = button(&app, &Action::Tab(two));
    draw(&mut app, &mut g, 50);
    let growing = button(&app, &Action::Tab(two));
    assert!(small.w < growing.w && growing.w < button(&app, &Action::Tab(one)).w);
    assert_eq!(rect(app.rails[&pane].tabs[1]), growing);
    assert_eq!(button(&app, &Action::New(pane)).x, growing.right());
    let close = button(&app, &Action::Close(two));
    assert_eq!(app.surface.at(close.x + 5., close.y + 5.).unwrap().0, Action::Close(two));
    app.event(Event::MouseDown { x: close.x + 5., y: close.y + 5., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    assert!(draw(&mut app, &mut g, 51).next.is_some());
    assert_eq!(app.active(), Some(one));
    assert!(!hits(&app, &Action::Tab(two)) && !hits(&app, &Action::Close(two)));
    assert_eq!(app.rails[&pane].tabs.len(), 1);
    app.event(Event::MouseDown { x: close.x + 5., y: close.y + 5., button: MouseButton::Left, clicks: 2, mods: Mods::NONE }, &mut cx);
    assert_eq!(app.active(), Some(one));
    draw(&mut app, &mut g, 93);
    let shrinking = button(&app, &Action::New(pane)).x;
    assert!(shrinking > growing.x && shrinking < growing.right());
    assert!(draw(&mut app, &mut g, 500).next.is_none());
    assert_eq!(button(&app, &Action::New(pane)).x, growing.x);
}

#[test]
fn switching_moves_the_selection_only_and_sleeps_when_finished() {
    let mut app = quiet(0);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let draw = |app: &mut App, g: &mut Gfx<TestText>, ms| app.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    let one = app.active().unwrap();
    key(&mut app, &mut cx, Key::Char('t'), Mods::CTRL);
    draw(&mut app, &mut g, 0);
    let from = selection(&g);
    let first = button(&app, &Action::Tab(one));
    app.run(Action::Tab(one), first, &mut cx);
    assert!(draw(&mut app, &mut g, 1).next.is_some());
    draw(&mut app, &mut g, 58);
    let middle = selection(&g);
    assert_eq!(button(&app, &Action::Tab(one)), first);
    assert_eq!(app.active(), Some(one));
    assert!(draw(&mut app, &mut g, 220).next.is_none());
    assert!(from > middle && middle > selection(&g));
    assert_eq!(selection(&g), first.x + 2.);
}

#[test]
fn sidebar_reverses_without_reflowing_the_running_chat_and_retires_hits() {
    let mut app = quiet(1);
    let id = app.current().unwrap();
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let draw = |app: &mut App, g: &mut Gfx<TestText>, ms| app.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    draw(&mut app, &mut g, 0);
    let doc = app.chats[&id].current().unwrap().bounds;
    assert!(hits(&app, &Action::Reveal(id, None)));
    let side = app.space.x;
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    assert!(draw(&mut app, &mut g, 1).next.is_some());
    assert!(!hits(&app, &Action::Reveal(id, None)));
    draw(&mut app, &mut g, 45);
    let middle = app.space.x;
    assert!(middle > 0. && middle < side);
    assert_eq!(button(&app, &Action::Doc(id)).x, middle);
    assert!(app.on_side(middle - 2., 90.) && !app.on_side(middle + 2., 90.));
    let stream = app.chats[&id].current().unwrap();
    assert_eq!(stream.bounds, doc);
    assert!(stream.shift < 0.);
    let mouse = |x| Event::MouseMove { x, y: 170., mods: Mods::NONE };
    assert_eq!(super::super::motion::document_event(&mouse(390. + stream.shift), stream.shift), Some(mouse(390.)));
    assert!(!stream.draw.is_empty());
    assert!(g.dl.instances.windows(stream.draw.len()).any(|items| items.iter().zip(&stream.draw).all(|(a, b)| a.rect[0] == b.rect[0] + stream.shift && a.rect[1..] == b.rect[1..] && a.color == b.color && a.uv == b.uv)));
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    draw(&mut app, &mut g, 46);
    assert_eq!(app.space.x, middle);
    draw(&mut app, &mut g, 82);
    let reveal = button(&app, &Action::Reveal(id, None));
    assert!(reveal.x >= 0. && reveal.right() <= app.space.x);
    assert_eq!(app.surface.at(reveal.x + 3., reveal.y + 6.).unwrap().0, Action::Reveal(id, None));
    assert!(app.space.x > middle && app.space.x < side);
    assert!(draw(&mut app, &mut g, 320).next.is_none());
    assert_eq!(app.space.x, side);
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    draw(&mut app, &mut g, 350);
    assert!(draw(&mut app, &mut g, 620).next.is_none());
    assert_eq!(app.space.x, 0.);
    assert_eq!(app.chats[&id].current().unwrap().bounds.w, 1280.);
    assert_eq!(app.chats[&id].current().unwrap().shift, 0.);
}

#[test]
fn reduced_motion_hidden_windows_and_resizing_settle_immediately() {
    let mut app = quiet(0);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let mut frame = info(1280., 720.);
    app.frame(&mut g, frame);
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    key(&mut app, &mut cx, Key::Char('t'), Mods::CTRL);
    assert!(app.frame(&mut g, frame).next.is_some());
    app.event(Event::ReducedMotion(true), &mut cx);
    assert!(app.frame(&mut g, frame).next.is_none());
    assert_eq!(app.space.x, 0.);
    assert_eq!(button(&app, &Action::Tab(app.active().unwrap())).w, 220.);
    app.event(Event::ReducedMotion(false), &mut cx);
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    assert!(app.frame(&mut g, frame).next.is_some());
    frame.width = 1200.;
    assert!(app.frame(&mut g, frame).next.is_none());
    assert_eq!(app.space.x, app.settings.sidebar_width);
    app.event(Event::Visible(false), &mut cx);
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    assert!(app.frame(&mut g, frame).next.is_none());
    assert_eq!(app.space.x, 0.);
    app.event(Event::Visible(true), &mut cx);
    app.settings.reduce_motion = true;
    app.run(Action::Sidebar, Rect::default(), &mut cx);
    assert!(app.frame(&mut g, frame).next.is_none());
    assert_eq!(app.space.x, app.settings.sidebar_width);
}

#[test]
fn restored_tab_samples_the_intermediate_pane_even_below_minimum_width() {
    let mut app = quiet(2);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let draw = |app: &mut App, g: &mut Gfx<TestText>, ms| app.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    let focus = app.layout.focused();
    let other = *app.layout.focus_history().iter().find(|&&p| p != focus).unwrap();
    let tab = app.layout.pane(other).unwrap().active.unwrap();
    let id = app.session(tab).unwrap();
    app.chats.get_mut(&id).unwrap().meta.title = "Разработка · Geometry 漢字 🦀 ".repeat(5);
    app.layout.open_at(Destination::Root { side: Side::Right }).unwrap();
    draw(&mut app, &mut g, 0);
    let original = button(&app, &Action::Tab(tab));
    app.run(Action::ZoomPane(focus), Rect::default(), &mut cx);
    draw(&mut app, &mut g, 1);
    draw(&mut app, &mut g, 250);
    app.run(Action::ZoomPane(focus), Rect::default(), &mut cx);
    draw(&mut app, &mut g, 251);
    let mut widths = Vec::new();
    for ms in [274, 302, 345, 460] {
        draw(&mut app, &mut g, ms);
        let visible = app.solved.area(other).unwrap();
        assert_eq!(app.rails[&other].strip.w, visible.w);
        let current = button(&app, &Action::Tab(tab));
        assert!(current.right() <= visible.x + visible.w + 0.01);
        widths.push(current.w);
    }
    assert!(widths.windows(2).all(|pair| pair[0] <= pair[1]), "{widths:?}");
    assert!(widths[0] < widths[1] && widths[1] < original.w, "{widths:?}");
    assert_eq!(button(&app, &Action::Tab(tab)), original);
}
