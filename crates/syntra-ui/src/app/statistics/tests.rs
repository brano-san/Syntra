use super::*;
use crate::app::tests::{Window, scene};

#[test]
fn altgr_does_not_select_search_text() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.stats.open = true;
    a.stats.menu = Some((Menu::Search, Rect::default()));
    a.stats.input = "zdanie s".into();
    a.event(Event::Key { key: Key::Char('A'), mods: Mods { alt: true, ..Mods::CTRL }, pressed: true, repeat: false }, &mut cx);
    a.event(Event::Text("ą".into()), &mut cx);
    assert_eq!(a.stats.input, "zdanie są");
}

#[test]
fn fast_filter_localizes_standard_mode_only() {
    let mut app = App::new(false);
    for (language, standard) in [(Language::Russian, "Стандартный режим"), (Language::English, "Standard")] {
        app.settings.language = language;
        assert_eq!(app.stats_name(Dim::Fast, "false"), standard);
        assert_eq!(app.stats_name(Dim::Fast, "true"), "Fast");
    }
}
