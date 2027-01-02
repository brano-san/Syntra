use super::*;

#[test]
fn shortcuts_follow_latin_layout_or_fall_back_to_physical_key() {
    let key_v = PhysicalKey::Code(KeyCode::KeyV);
    assert_eq!(key(key_v, &WinitKey::Character("м".into())), Key::Char('V'));
    assert_eq!(key(key_v, &WinitKey::Character("b".into())), Key::Char('B'));
    assert_eq!(key(key_v, &WinitKey::Named(NamedKey::Enter)), Key::Enter);
    for text in ["\\", "|", "ё"] {
        assert_eq!(key(PhysicalKey::Code(KeyCode::Backslash), &WinitKey::Character(text.into())), Key::Char('\\'));
    }
}

#[test]
fn edge_resizing_has_larger_corner_hit_targets() {
    let hit = |x, y| resize_edge(x, y, (240., 140.), 5.);
    assert_eq!(hit(1., 12.), Some(ResizeDirection::NorthWest));
    assert_eq!(hit(239., 138.), Some(ResizeDirection::SouthEast));
    assert_eq!(hit(200., 138.), Some(ResizeDirection::South));
    assert_eq!(hit(80., 38.), None);
}

#[test]
fn touchpad_pixels_survive_the_trip_through_wheel_notches() {
    let step = WheelStep::default();
    for scale in [1., 1.5, 2.] {
        let pixels = |x, y| MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(x, y));
        let (dx, dy, precise) = wheel(pixels(-30., 45.), scale).unwrap();
        assert!(precise);
        assert!((dx * step.across() * scale - 30.).abs() < 0.001, "{dx}");
        assert!((dy * step.down() * scale - 45.).abs() < 0.001, "{dy}");
    }
    assert_eq!(wheel(MouseScrollDelta::LineDelta(1., -2.), 2.), Some((-1., -2., false)));
}

#[test]
fn double_click_is_time_distance_and_button_sensitive() {
    let mut clicks = Clicks::default();
    let now = Instant::now();
    let later = now + Duration::from_millis(100);
    assert_eq!(clicks.press(MouseButton::Left, now, 5., 5., 1.), 1);
    assert_eq!(clicks.press(MouseButton::Left, later, 6., 5., 1.), 2);
    assert_eq!(clicks.press(MouseButton::Left, later, 6., 5., 1.), 3);
    assert_eq!(clicks.press(MouseButton::Left, later, 6., 5., 1.), 1);
    assert_eq!(clicks.press(MouseButton::Right, later, 6., 5., 1.), 1);
    assert_eq!(clicks.press(MouseButton::Right, later, 18., 5., 1.), 1);
    assert_eq!(clicks.press(MouseButton::Right, later + Duration::from_secs(2), 18., 5., 1.), 1);
}

fn focused(ordered: bool, now: Instant) -> Composition {
    let mut composition = Composition::new(ordered);
    composition.disabled();
    composition.enabled(now);
    composition
}
fn moved(ordered: bool, start: Instant) -> Composition {
    let mut composition = focused(ordered, start);
    assert!(composition.preedit(false, start));
    assert!(!composition.preedit(false, start));
    composition.disabled();
    composition
}

#[test]
fn a_commit_before_the_new_field_is_enabled_belongs_to_the_old_one() {
    let start = Instant::now();
    for ordered in [false, true] {
        let mut composition = moved(ordered, start);
        assert!(!composition.preedit(true, start));
        assert!(!composition.preedit(false, start));
        assert_eq!(composition.commit(start + Duration::from_secs(9)), Origin::Known);
        assert_eq!(composition.commit(start), Origin::Unknown);
        composition.enabled(start);
        assert_eq!(composition.commit(start), Origin::New);
    }
}

#[test]
fn a_commit_that_fits_both_fields_is_dropped_only_where_events_can_be_late() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let mut x11 = moved(true, start);
    x11.enabled(start);
    assert_eq!(x11.commit(after(20)), Origin::New);
    let mut wayland = moved(false, start);
    wayland.enabled(start);
    assert!(!wayland.preedit(false, after(10)));
    assert_eq!(wayland.commit(after(20)), Origin::Unknown);
    assert_eq!(wayland.commit(after(30)), Origin::New);
    let mut wayland = moved(false, start);
    wayland.enabled(start);
    assert_eq!(wayland.commit(after(2500)), Origin::New);
}

#[test]
fn a_new_composition_after_the_field_changed_owns_its_commit() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    for ordered in [false, true] {
        let mut composition = moved(ordered, start);
        composition.enabled(start);
        assert!(composition.preedit(false, after(200)));
        assert_eq!(composition.commit(after(300)), Origin::Known);
        assert_eq!(composition.commit(after(310)), Origin::New);
    }
}

#[test]
fn an_empty_preedit_ends_the_composition_and_the_next_one_starts_anew() {
    let start = Instant::now();
    let mut composition = focused(false, start);
    composition.preedit(false, start);
    assert!(!composition.preedit(true, start));
    assert!(composition.preedit(false, start));
    assert!(!composition.preedit(true, start));
    assert_eq!(composition.commit(start), Origin::Known);
    assert_eq!(composition.commit(start), Origin::New);
    composition.preedit(false, start);
    composition.preedit(true, start);
    composition.disabled();
    composition.enabled(start);
    assert_eq!(composition.commit(start), Origin::Unknown);
}
