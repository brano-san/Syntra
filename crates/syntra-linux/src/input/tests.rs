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

fn focused() -> Composition {
    let mut composition = Composition::default();
    composition.disabled();
    composition.enabled();
    composition
}

#[test]
fn a_late_commit_stays_with_the_cancelled_composition_however_late_it_is() {
    let mut composition = focused();
    assert!(composition.preedit(false));
    assert!(!composition.preedit(false));
    composition.disabled();
    assert!(!composition.preedit(true));
    assert!(!composition.preedit(false));
    composition.enabled();
    assert_eq!(composition.commit(), Origin::Known);
    assert_eq!(composition.commit(), Origin::New);
}

#[test]
fn a_new_composition_after_the_field_changed_owns_its_commit() {
    let mut composition = focused();
    composition.preedit(false);
    composition.disabled();
    composition.enabled();
    assert!(composition.preedit(false));
    assert_eq!(composition.commit(), Origin::Known);
    assert_eq!(composition.commit(), Origin::New);
}

#[test]
fn a_key_typed_in_the_new_field_ends_the_wait_for_a_late_commit() {
    let mut composition = focused();
    composition.preedit(false);
    composition.disabled();
    composition.key();
    composition.enabled();
    assert_eq!(composition.commit(), Origin::Known);
    composition.preedit(false);
    composition.disabled();
    composition.enabled();
    composition.key();
    assert_eq!(composition.commit(), Origin::New);
}

#[test]
fn a_commit_without_an_enabled_field_has_no_origin() {
    let mut composition = Composition::default();
    assert_eq!(composition.commit(), Origin::Unknown);
    composition.enabled();
    assert_eq!(composition.commit(), Origin::New);
    composition.disabled();
    assert_eq!(composition.commit(), Origin::Unknown);
}

#[test]
fn an_empty_preedit_ends_the_composition_and_the_next_one_starts_anew() {
    let mut composition = focused();
    composition.preedit(false);
    assert!(!composition.preedit(true));
    assert!(composition.preedit(false));
    assert!(!composition.preedit(true));
    assert_eq!(composition.commit(), Origin::Known);
    assert_eq!(composition.commit(), Origin::New);
    composition.preedit(false);
    composition.preedit(true);
    composition.key();
    assert_eq!(composition.commit(), Origin::New);
}
