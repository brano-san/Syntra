use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

struct Test {
    app: App,
    cx: Window,
    gfx: Gfx<TestText>,
    screen: FrameInfo,
    id: SessionId,
    x: f32,
    y: f32,
}

fn append(app: &mut App, id: SessionId, lines: usize) {
    let stream = app.chats.get_mut(&id).unwrap().current_mut().unwrap();
    let block = Arc::new(Block { id: BlockId(stream.document.len() as u32), at_ms: 0, revision: 1, body: Body::Assistant { key: NativeId::unique(), text: "Line of text\n\n".repeat(lines), complete: true, summary: None, duration_ms: None } });
    let applied = stream.document.apply(Patch::Put { meta: BlockMeta::of(&block), block });
    stream.view.sync(applied, &stream.document);
    stream.draw.clear();
}

impl Test {
    fn new(split: Option<Side>) -> Self {
        let mut app = scene(if split.is_some() { 2 } else { 1 });
        app.settings.reduce_motion = true;
        app.settings.working = false;
        app.settings.appearance.shimmer = false;
        app.settings.sidebar_open = false;
        app.quota = QuotaCache::default();
        let id = app.current().unwrap();
        if let Some(side) = split {
            let other = app.layout.focus_history().iter().find_map(|p| app.session(app.layout.pane(*p).ok()?.active?).filter(|other| *other != id)).unwrap();
            let mut layout = Layout::new();
            let first = layout.open_tab(layout.focused(), 0).unwrap();
            layout.set_session(first, Some(id)).unwrap();
            let second = layout.open_at(Destination::Root { side }).unwrap();
            layout.set_session(second, Some(other)).unwrap();
            layout.set_weights(&[], &[1., 1.]).unwrap();
            app.layout = layout;
            append(&mut app, other, 80);
        }
        for chat in app.chats.values_mut() {
            chat.status = SessionStatus::default();
        }
        append(&mut app, id, 80);
        let mut gfx = Gfx::new(TestText, 1024);
        let screen = info(1200., 930.);
        app.frame(&mut gfx, screen);
        let area = button(&app, &Action::Doc(id));
        Self { app, cx: Window::default(), gfx, screen, id, x: area.x + area.w * 0.5, y: area.y + area.h * 0.5 }
    }

    fn frame(&mut self, time: f64) -> Option<Duration> {
        self.app.frame(&mut self.gfx, FrameInfo { now: self.screen.now + Duration::from_secs_f64(time), ..self.screen }).next
    }

    fn down(&mut self) {
        self.cx.capture_pointer(true);
        self.app.event(Event::MouseDown { x: self.x, y: self.y, button: MouseButton::Middle, clicks: 1, mods: Mods::NONE }, &mut self.cx);
        assert!(self.app.autoscroll.is_some() && self.cx.captured);
        assert_eq!(self.cx.cursor, CursorIcon::ResizeVertical);
        assert_eq!(self.cx.primary, 0);
    }

    fn up(&mut self) {
        self.app.event(Event::MouseUp { x: self.x, y: self.y, button: MouseButton::Middle, mods: Mods::NONE }, &mut self.cx);
        assert!(!self.cx.captured);
    }

    fn moved(&mut self, dx: f32, dy: f32) {
        self.app.event(Event::MouseMove { x: self.x + dx, y: self.y + dy, mods: Mods::NONE }, &mut self.cx);
    }

    fn remaining(&self) -> f64 {
        self.app.chats[&self.id].current().unwrap().view.remaining()
    }
}

#[test]
fn subpixel_motion_is_independent_of_refresh_rate() {
    for hz in [60, 120, 144, 165] {
        let mut t = Test::new(None);
        t.down();
        t.up();
        t.moved(0., -10.);
        for i in 0..=hz {
            assert_eq!(t.frame(f64::from(i) / f64::from(hz)), Some(Duration::ZERO));
        }
        assert!((t.remaining() - crate::app::autoscroll::speed(10., f64::from(button(&t.app, &Action::Doc(t.id)).h))).abs() < 0.01, "{hz} Hz: {}", t.remaining());
    }
}

#[test]
fn feedback27_cursor_only_latched_scroll_sleeps_in_dead_zone_and_at_end_and_stays_with_its_pane() {
    for split in [Side::Right, Side::Bottom] {
        let mut t = Test::new(Some(split));
        let other = t.app.visible_session_ids().find(|&id| id != t.id).unwrap();
        t.down();
        t.moved(600., 8.);
        t.up();
        assert_eq!(t.frame(0.), None);
        assert_eq!(t.cx.cursor, CursorIcon::ResizeVertical);
        assert!(t.gfx.dl.instances.iter().any(|i| i.rect == [t.x - 13., t.y - 13., 26., 26.] && i.color == DARK.raised.0));
        let frames = t.cx.frames;
        t.moved(350., -8.);
        assert_eq!(t.cx.frames, frames);
        t.moved(600., -500.);
        assert_eq!(t.frame(0.1), Some(Duration::ZERO));
        t.frame(0.12);
        assert!((t.remaining() - crate::app::autoscroll::speed(500., f64::from(button(&t.app, &Action::Doc(t.id)).h)) * 0.02).abs() < 0.01);
        t.moved(0., 0.);
        assert_eq!(t.frame(0.13), None);
        let distance = t.remaining();
        append(&mut t.app, t.id, 3);
        t.frame(0.2);
        assert!(t.remaining() > distance);
        assert_eq!(t.app.chats[&other].current().unwrap().view.remaining(), 0.);
        t.moved(0., 600.);
        for i in 0..=5 {
            t.frame(1. + f64::from(i) * 0.04);
        }
        assert_eq!(t.remaining(), 0.);
        assert_eq!(t.frame(1.4), None);
        assert!(t.app.autoscroll.is_some());
        append(&mut t.app, t.id, 3);
        t.frame(1.5);
        assert_eq!(t.remaining(), 0.);
    }
}

#[test]
fn held_motion_stops_on_release_even_after_returning_to_origin() {
    let mut t = Test::new(None);
    t.down();
    t.moved(0., -120.);
    t.frame(0.);
    t.frame(0.02);
    t.moved(0., 0.);
    t.up();
    assert!(t.app.autoscroll.is_none());
    let offset = t.remaining();
    assert!(offset > 0.);
    t.moved(0., 120.);
    t.frame(0.4);
    assert_eq!(t.remaining(), offset);
}

#[test]
fn cancellation_never_restarts_or_pastes_and_editor_still_requests_primary() {
    for event in [
        Event::CaptureLost,
        Event::Focus(false),
        Event::Visible(false),
        Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false },
        Event::MouseDown { x: 510., y: 205., button: MouseButton::Middle, clicks: 1, mods: Mods::NONE },
        Event::MouseDown { x: 510., y: 205., button: MouseButton::Left, clicks: 1, mods: Mods::NONE },
        Event::Wheel { x: 510., y: 205., dx: 0., dy: 1., precise: true, mods: Mods::NONE },
    ] {
        let mut t = Test::new(None);
        t.down();
        t.up();
        t.moved(0., -80.);
        t.app.event(event, &mut t.cx);
        assert!(t.app.autoscroll.is_none());
        assert_eq!(t.cx.primary, 0);
        assert!(!t.cx.captured);
    }
    let mut t = Test::new(None);
    let area = button(&t.app, &Action::Field(Field::Composer(t.id)));
    t.app.event(Event::MouseDown { x: area.x + 5., y: area.y + 5., button: MouseButton::Middle, clicks: 1, mods: Mods::NONE }, &mut t.cx);
    assert!(t.app.autoscroll.is_none());
    assert_eq!(t.cx.primary, 1);
}

#[test]
fn switching_tab_hiding_pane_or_opening_modal_drops_anchor() {
    for mode in 0..3 {
        let mut t = Test::new(Some(Side::Right));
        t.down();
        t.up();
        t.moved(0., -100.);
        t.frame(0.);
        let tab = t.app.layout.session_tab(t.id).unwrap();
        let pane = t.app.layout.home(tab).unwrap();
        match mode {
            0 => {
                t.app.layout.open_tab(pane, 1).unwrap();
            }
            1 => t.app.zoomed = t.app.layout.focus_history().iter().copied().find(|&p| p != pane),
            _ => t.app.show(Panel::Settings, Rect::default()),
        }
        t.frame(0.02);
        assert!(t.app.autoscroll.is_none());
        t.app.event(Event::Timer, &mut t.cx);
        assert_eq!(t.cx.cursor, CursorIcon::Default);
        assert!(!t.cx.captured);
    }
}

#[test]
fn opening_a_sheet_replaces_the_viewport_and_stops_before_moving_the_hidden_chat() {
    let mut t = Test::new(None);
    t.screen = info(700., 500.);
    t.frame(0.);
    let area = button(&t.app, &Action::Doc(t.id));
    t.x = area.x + area.w * 0.5;
    t.y = area.y + area.h * 0.5;
    t.down();
    t.moved(0., -160.);
    t.frame(0.01);
    let at = t.remaining();
    assert!(t.app.open_side(t.id, ""));
    t.frame(0.04);
    assert!(t.app.autoscroll.is_none());
    assert_eq!(t.remaining(), at);
    t.app.flush_window(&mut t.cx);
    assert!(!t.cx.captured);
    assert_eq!(t.cx.cursor, CursorIcon::Default);
}

#[test]
fn late_primary_selection_cannot_land_in_another_chat() {
    let mut t = Test::new(Some(Side::Right));
    let other = t.app.visible_session_ids().find(|&id| id != t.id).unwrap();
    let area = button(&t.app, &Action::Field(Field::Composer(t.id)));
    let middle = Event::MouseDown { x: area.x + 5., y: area.y + 5., button: MouseButton::Middle, clicks: 1, mods: Mods::NONE };
    t.app.event(middle.clone(), &mut t.cx);
    let request = t.app.primary_paste.as_ref().unwrap().0;
    let paste = |token| Event::Clipboard { token, content: ClipboardContent { text: Some("selected".into()), ..Default::default() } };
    t.app.event(paste(request), &mut t.cx);
    let original = t.app.chats[&t.id].editor.draft.clone();
    assert!(original.text.contains("selected"));
    t.app.event(middle, &mut t.cx);
    let stale = t.app.primary_paste.as_ref().unwrap().0;
    t.app.focus_field(Field::Composer(other));
    let untouched = t.app.chats[&other].editor.draft.clone();
    t.app.event(paste(stale), &mut t.cx);
    assert_eq!(t.app.chats[&other].editor.draft, untouched);
    assert_eq!(t.app.chats[&t.id].editor.draft.text, original.text);
}

#[test]
fn escape_auto_repeat_does_not_close_the_next_popup() {
    let mut t = Test::new(None);
    t.down();
    t.up();
    key(&mut t.app, &mut t.cx, Key::Escape, Mods::NONE);
    t.app.show(Panel::WorkOptions, Rect::default());
    t.app.event(Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: true }, &mut t.cx);
    assert!(t.app.popup.is_some());
    key(&mut t.app, &mut t.cx, Key::Escape, Mods::NONE);
    assert!(t.app.popup.is_none());
}

#[test]
fn one_second_at_both_refresh_rates_and_delayed_frames() {
    for hz in [60, 120] {
        for fraction in [0.1, 0.5, 0.75, 1.] {
            let mut t = Test::new(None);
            append(&mut t.app, t.id, 1800);
            t.frame(0.);
            let height = button(&t.app, &Action::Doc(t.id)).h;
            t.y += height * 0.47;
            t.down();
            t.up();
            let x = ((fraction * height - 8.) / (0.75 * height - 8.)).clamp(0., 1.);
            let expected = f64::from(height * (0.25 * x + 11.75 * x * x));
            t.moved(0., -fraction * height);
            for tick in 0..=hz {
                t.frame(1. + f64::from(tick) / f64::from(hz));
            }
            let up = t.remaining();
            t.moved(0., fraction * height);
            for tick in 0..=hz {
                t.frame(3. + f64::from(tick) / f64::from(hz));
            }
            let down = up - t.remaining();
            eprintln!("{hz} Hz, H={height}, fraction={fraction}, up={up}, down={down}, target={expected}");
            assert!((up - expected).abs() < 0.1);
            assert!((down - expected).abs() < 0.1);
            t.moved(0., -height);
            t.frame(5.);
            t.frame(6.);
            assert!((t.remaining() - f64::from(height) * 0.6).abs() < 0.1);
        }
    }
}
