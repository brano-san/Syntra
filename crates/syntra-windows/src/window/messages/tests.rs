use super::*;
#[test]
fn one_navigation_per_mouse_press() {
    let last = Cell::default();
    for command in [true, false] {
        assert!(navigation_press(&last, MouseButton::Back, command, 100));
        assert!(!navigation_press(&last, MouseButton::Back, !command, 103));
        assert!(navigation_press(&last, MouseButton::Back, command, 105));
        assert!(navigation_press(&last, MouseButton::Back, command, 106));
        assert!(navigation_press(&last, MouseButton::Forward, !command, 108));
        assert!(navigation_press(&last, MouseButton::Forward, command, 300));
    }
}
#[test]
fn utf16_positions_and_surrogates() {
    let units: Vec<_> = "a🙂中".encode_utf16().collect();
    assert_eq!(preedit_from_utf16(&units, 2).cursor, Some(1));
    assert_eq!(preedit_from_utf16(&units, 3).cursor, Some(5));
    let pending = Cell::default();
    assert_eq!(input_char(&pending, units[1]), None);
    assert_eq!(input_char(&pending, units[2]), Some('🙂'));
    assert_eq!(map_key(VK_F12.0), Key::F(12));
}
