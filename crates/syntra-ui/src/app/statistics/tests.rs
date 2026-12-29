use super::*;

#[test]
fn fast_filter_localizes_standard_mode_only() {
    let mut app = App::new(false);
    for (language, standard) in [(Language::Russian, "Стандартный режим"), (Language::English, "Standard")] {
        app.settings.language = language;
        assert_eq!(app.stats_name(Dim::Fast, "false"), standard);
        assert_eq!(app.stats_name(Dim::Fast, "true"), "Fast");
    }
}
