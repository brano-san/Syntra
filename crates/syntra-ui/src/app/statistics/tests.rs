use super::*;

#[test]
fn direct_page_entry_and_report_clamping() {
    let mut app = App::new(false);
    app.stats.query.page_size = 8;
    app.stats.report = Some(Arc::new(Report { history_count: 800, ..Default::default() }));
    for (input, expected) in [("50", 49), ("200", 99), ("0", 0)] {
        let rows = app.stats_entries(Menu::Page, input);
        assert_eq!(rows[0].action, Action::Stats(Op::Page(expected)));
    }
    assert_eq!(app.stats_entries(Menu::Page, "a")[0].action, Action::Disabled);
    app.stats.query.page = 49;
    app.receive_stats(0, Some(Arc::new(Report { history_count: 20, ..Default::default() })));
    assert_eq!(app.stats.query.page, 2);
    assert!(matches!(app.effects.last(),Some(Effect::Statistics{query,..}) if query.page==2));
}

#[test]
fn scrollbars_reach_both_ends_even_with_short_thumbs() {
    let mut state = Dashboard { track: Rect::new(920., 140., 14., 530.), max: 18000., ..Default::default() };
    let first = state.thumb(0, 1.25);
    assert_eq!(first.y, 140.);
    assert_eq!(first.h, 40.);
    state.scroll = state.max;
    assert_eq!(state.thumb(0, 1.25).bottom(), 670.);
    state.tracks[0] = Rect::new(400., 55., 800., 14.);
    state.pan_max[0] = 240.;
    state.pan[0] = 240.;
    assert_eq!(state.thumb(1, 1.).right(), 1200.);
}

#[test]
fn pages_stay_bounded_near_edges_and_in_the_middle() {
    assert_eq!(history::page_numbers(0, 0), vec![Some(0)]);
    assert_eq!(history::page_numbers(49, 99), vec![Some(0), None, Some(48), Some(49), Some(50), None, Some(99)]);
    for last in 1..160 {
        for page in 0..=last {
            let numbers = history::page_numbers(page, last);
            assert!(numbers.len() <= 7);
            assert!(numbers.contains(&Some(page)));
            assert_eq!(numbers.first(), Some(&Some(0)));
            assert_eq!(numbers.last(), Some(&Some(last)));
            let shown = numbers.into_iter().flatten().collect::<Vec<_>>();
            assert!(shown.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}

#[test]
fn interpolation_preserves_samples_and_range() {
    for k in [1., 1.25, 1.5, 2.] {
        for n in [1, 2, 5, 365] {
            let points = (0..n).map(|i| (k * (0.2 + i as f32 * 750. / n as f32), k * [10., 64., 100., 12., 32.][i % 5], 120. * k)).collect::<Vec<_>>();
            assert_eq!(chart::curve(&points, true), points);
            let path = chart::curve(&points, false);
            assert!(points.iter().all(|p| path.contains(p)));
            for pair in points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                for p in path.iter().filter(|p| (a.0..=b.0).contains(&p.0)) {
                    assert!((a.1.min(b.1)..=a.1.max(b.1)).contains(&p.1));
                }
            }
        }
        let points = [(0., 0., 0.), (100. * k, 100. * k, 0.), (200. * k, 0., 0.)];
        let path = chart::curve(&points, false);
        for pair in path.windows(2) {
            for j in 0..=10 {
                let t = j as f32 / 10.;
                let x = pair[0].0 + (pair[1].0 - pair[0].0) * t;
                let y = pair[0].1 + (pair[1].1 - pair[0].1) * t;
                let u = 1. - (x / (100. * k) - 1.).abs();
                let exact = 100. * k * u * (1. + u - u * u);
                assert!((y - exact).abs() <= 0.25);
            }
        }
    }
}

#[test]
fn explicit_chart_preferences_round_trip_and_hit_is_bounded() {
    let mut app = App::new(false);
    let mut cx = crate::app::tests::Window::default();
    app.stats_action(Op::Toggle, Rect::default(), &mut cx);
    assert_eq!(app.stats.chart_type, 1);
    assert!(!app.settings.statistics_straight);
    for op in [Op::Chart(0), Op::Straight(true), Op::Close, Op::Toggle] {
        app.stats_action(op, Rect::default(), &mut cx);
    }
    assert_eq!(app.stats.chart_type, 0);
    assert!(app.settings.statistics_straight);
    for i in 0..5 {
        assert_eq!(chart::preference(Some(i), Metric::Tokens), i as usize);
    }
    assert_eq!(chart::preference(Some(2), Metric::Hit), 1);
    assert_eq!(chart::preference(Some(255), Metric::Tokens), 1);
    let t = syntra_core::statistics::Totals { turns: 1, cached: Some(100), cache_base: Some(50), ..Default::default() };
    assert_eq!(t.value(Metric::Hit), Some(100.));
}

#[test]
fn tracked_december_toggles_preserve_gaps_filters_export_and_totals() {
    use syntra_core::statistics::Bucket;
    let mut r = Report { from: "2026-12-02".into(), to: "2026-12-31".into(), first: "2026-12-27".into(), ..Default::default() };
    r.chart = (2..=31).map(|i| Bucket { tracked: i >= 27 && i != 29, label: format!("2026-12-{i:02}"), ..Default::default() }).collect();
    r.days.insert(r.first.clone(), Default::default());
    r.total.turns = 42;
    let original = Arc::new(r);
    let mut app = App::new(false);
    let mut cx = crate::app::tests::Window::default();
    app.stats.report = Some(original.clone());
    app.stats.query.filters.entry(Dim::Model).or_default().insert("test".into());
    let full = app.stats.query.clone();
    for tracked in [true, false, true, false, true] {
        app.stats_action(Op::Tracked(tracked), Rect::default(), &mut cx);
        assert!(Arc::ptr_eq(app.stats.report.as_ref().unwrap(), &original));
        let buckets = chart::viewport(&original, app.stats.tracked);
        assert_eq!(buckets.len(), if tracked { 5 } else { 30 });
        assert_eq!(buckets[0].label, if tracked { &original.first } else { &original.from }.as_str());
        assert_eq!(buckets.last().unwrap().label, original.to);
        assert!(!buckets[buckets.len() - 3].tracked);
        assert_eq!(app.stats.query, full);
        assert!(app.effects.is_empty());
    }
    app.stats_action(Op::Date(Period::Seven), Rect::default(), &mut cx);
    assert!(!app.stats.tracked);
    for tracked in [false, true] {
        let r = Report { chart: vec![Bucket { tracked, ..Default::default() }; 5], ..Default::default() };
        assert_eq!(chart::viewport(&r, true).len(), 5);
    }
}

#[test]
fn altgr_does_not_select_search_text() {
    let mut a = crate::app::tests::scene(0);
    let mut cx = crate::app::tests::Window::default();
    a.stats.open = true;
    a.show(Panel::Stats(Menu::Search), Rect::default());
    let field = Field::Dialog(a.popup.as_ref().unwrap().field);
    a.insert(field, "zdanie s", true);
    a.event(Event::Key { key: Key::Char('A'), mods: Mods { alt: true, ..Mods::CTRL }, pressed: true, repeat: false }, &mut cx);
    a.event(Event::Text("ą".into()), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "zdanie są");
    a.popup = None;
    a.event(Event::Key { key: Key::Char('F'), mods: Mods { alt: true, ..Mods::CTRL }, pressed: true, repeat: false }, &mut cx);
    assert!(a.popup.is_none());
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
