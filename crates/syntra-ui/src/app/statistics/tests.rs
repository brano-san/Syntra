use super::*;
use crate::app::tests::{Window, scene};

#[test]
fn altgr_does_not_select_search_text() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.stats.open = true;
    a.stats.menu = Some((Menu::Search, Rect::default()));
    a.stats.input = "zdanie s".into();
    a.stats_event(&Event::Key { key: Key::Char('A'), mods: Mods { alt: true, ..Mods::CTRL }, pressed: true, repeat: false }, &mut cx);
    a.stats_event(&Event::Text("ą".into()), &mut cx);
    assert_eq!(a.stats.input, "zdanie są");
}
