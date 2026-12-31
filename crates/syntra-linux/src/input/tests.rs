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

#[test]
fn late_commits_stay_with_the_cancelled_composition() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let mut composition = Composition::default();
    assert!(composition.preedit(false, start));
    assert!(!composition.preedit(false, start));
    assert!(!composition.commit(start));
    assert!(composition.commit(start));
    assert!(composition.preedit(false, start));
    composition.cancel(start);
    assert!(!composition.preedit(true, after(10)));
    assert!(!composition.commit(after(30)));
    assert!(composition.preedit(false, after(40)));
    assert!(!composition.commit(after(60)));
    assert!(composition.preedit(false, after(80)));
    composition.cancel(after(100));
    assert!(composition.commit(after(700)));
}

#[test]
fn an_empty_preedit_ends_the_composition_and_the_next_one_starts_anew() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let mut composition = Composition::default();
    composition.preedit(false, start);
    assert!(!composition.preedit(true, after(10)));
    assert!(composition.preedit(false, after(20)));
    assert!(!composition.preedit(true, after(30)));
    assert!(!composition.commit(after(30)));
    composition.preedit(false, after(40));
    composition.preedit(true, after(50));
    assert!(!composition.commit(after(60)));
    assert!(composition.commit(after(65)));
    composition.preedit(false, after(70));
    composition.preedit(true, after(80));
    assert!(composition.commit(after(700)));
}
