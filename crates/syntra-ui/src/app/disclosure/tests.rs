use super::*;
use super::super::statistics::{Menu, Op};
use syntra_gfx::testing::TestText;
use syntra_gfx::text::Gfx;

#[test]
fn statistics_menu_reverses_for_escape_outside_click_and_choice() {
    let mut app = App::new(false);
    let mut cx = crate::app::tests::Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    app.motion = true;
    app.settings.reduce_motion = false;
    app.stats.open = true;
    let start = Instant::now();
    let mut frame = |app: &mut App, ms| {
        app.frame(&mut gfx, FrameInfo { width: 1400., height: 900., scale: 1., now: start + Duration::from_millis(ms), maximized: false, focused: true });
        app.surface.disclosures.motions.len()
    };
    assert_eq!(frame(&mut app, 0), 0);
    let dates = Action::Stats(Op::Menu(Menu::Dates));
    let anchor = app.surface.hits.iter().find(|h| app.surface.actions[h.action].1 == dates).unwrap().area;
    assert_eq!(anchor.h, 30.);
    let mods = Mods::NONE;
    for (i, event) in [Event::Key { key: Key::Escape, mods, pressed: true, repeat: false }, Event::MouseDown { x: 1300., y: 760., button: MouseButton::Left, clicks: 1, mods }, Event::Key { key: Key::Enter, mods, pressed: true, repeat: false }].into_iter().enumerate() {
        let t = 400 * i as u64 + 1;
        app.run(dates.clone(), anchor, &mut cx);
        assert_eq!(frame(&mut app, t), 1);
        assert_eq!(frame(&mut app, t + 45), 1);
        let angle = app.surface.disclosures.motions[0].1.value();
        assert!(angle > 0. && angle < 90.);
        assert_eq!(frame(&mut app, t + 120), 1);
        app.event(event, &mut cx);
        if i == 1 {
            app.event(Event::MouseUp { x: 1300., y: 760., button: MouseButton::Left, mods }, &mut cx);
        }
        assert!(app.popup.is_none());
        assert_eq!(frame(&mut app, t + 120), 1);
        assert_eq!(frame(&mut app, t + 260), 1);
        assert_eq!(frame(&mut app, t + 270), 0);
    }
    app.settings.reduce_motion = true;
    app.run(dates.clone(), anchor, &mut cx);
    assert_eq!(frame(&mut app, 1400), 1);
    assert_eq!(app.surface.disclosures.motions[0].1.value(), 90.);
    app.event(Event::Key { key: Key::Escape, mods, pressed: true, repeat: false }, &mut cx);
    assert_eq!(frame(&mut app, 1401), 0);
    app.run(dates, Rect { y: 845., ..anchor }, &mut cx);
    assert_eq!(frame(&mut app, 1402), 1);
    assert_eq!(app.surface.disclosures.motions[0].1.value(), -90.);
}
