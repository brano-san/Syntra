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
    let mut state = Dashboard { track: Rect::new(920., 140., 14., 530.), ..Default::default() };
    state.scroll.layout(18530., 530.);
    let first = state.thumb(0, 1.25);
    assert_eq!(first.y, 140.);
    assert_eq!(first.h, 40.);
    state.scroll.jump_to_end();
    assert_eq!(state.thumb(0, 1.25).bottom(), 670.);
    state.tracks[0] = Rect::new(400., 55., 800., 14.);
    state.pan[0].layout(1040., 800.);
    state.pan[0].jump_to_end();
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

#[test]
fn coverage_depends_on_tracking_even_when_there_are_no_turns() {
    use syntra_core::statistics::Bucket;
    let mut r = Report { from: "2026-12-27".into(), to: "2026-12-31".into(), chart: (27..=31).map(|d| Bucket { label: format!("2026-12-{d}"), tracked: true, ..Default::default() }).collect(), ..Default::default() };
    assert_eq!(chart::coverage(&r, false, false), Some("All selected dates are already tracked."));
    assert_eq!(chart::coverage(&r, true, false), Some("Loading coverage…"));
    r.chart[0].tracked = false;
    assert!(chart::narrower(&r));
    assert_eq!(chart::coverage(&r, false, false), None);
    for b in &mut r.chart {
        b.tracked = false;
    }
    assert_eq!(chart::coverage(&r, false, false), Some("No tracking data for this period."));
    r.indexing = true;
    assert_eq!(chart::coverage(&r, false, false), Some("Loading coverage…"));
}

#[test]
fn trends_preferences_apply_in_one_menu_and_reset_only_the_chart() {
    let mut app = App::new(false);
    let mut cx = crate::app::tests::Window::default();
    let anchor = Rect::new(652., 90., 30., 30.);
    app.stats_action(Op::Toggle, anchor, &mut cx);
    let gear = Action::Stats(Op::Menu(Menu::Trends));
    app.run(gear.clone(), anchor, &mut cx);
    for op in [Op::TrendList(Menu::Metric), Op::Metric(Metric::Output), Op::TrendList(Menu::Group), Op::Group(Dim::Model), Op::TrendList(Menu::Interval), Op::Interval(Interval::Week), Op::Straight(true), Op::TrendList(Menu::Chart), Op::Chart(3)] {
        assert!(app.trend_action(&Action::Stats(op), &mut cx));
        let p = app.popup.as_ref().unwrap();
        assert_eq!(p.kind, Panel::Stats(Menu::Trends));
        assert_eq!(p.anchor, anchor);
    }
    assert!(app.trend_entries().iter().any(|e| e.action == Action::Disabled && e.value.is_some()));
    app.run(Action::Dismiss, anchor, &mut cx);
    assert_eq!(app.focused, Some(gear.clone()));
    app.stats_action(Op::Close, anchor, &mut cx);
    app.stats_action(Op::Toggle, anchor, &mut cx);
    assert_eq!(app.stats.metric, Metric::Output);
    assert_eq!(app.stats.query.group, Dim::Model);
    assert_eq!(app.stats.query.interval, Interval::Week);
    assert_eq!(app.stats.chart_type, 3);
    assert!(app.settings.statistics_straight);
    app.stats.query.search = "needle".into();
    app.run(gear, anchor, &mut cx);
    app.run(Action::Stats(Op::ResetTrends), anchor, &mut cx);
    assert_eq!(app.stats.query.search, "needle");
    assert_eq!(app.stats.metric, Metric::Tokens);
    assert_eq!(app.stats.query.group, Dim::Provider);
    assert_eq!(app.stats.query.interval, Interval::Auto);
    assert_eq!(app.stats.chart_type, 1);
    assert!(!app.settings.statistics_straight);
}

#[test]
fn grouped_cache_counts_leave_unknown_input_missing_and_exclude_overlap() {
    use syntra_core::statistics::Totals;
    let mut t = Totals { turns: 2, input: Some(1000), cached: Some(90), cache_base: Some(100), written: Some(8), reasoning: Some(3), output: Some(9), ..Default::default() };
    assert_eq!(chart::volumes(&t), [Some(90), Some(10), Some(9)]);
    assert_eq!(t.value(Metric::Hit), Some(90.));
    t.cache_base = None;
    assert_eq!(chart::volumes(&t), [Some(90), None, Some(9)]);
    assert_eq!(t.value(Metric::Hit), None);
    t.cached = None;
    assert_eq!(chart::volumes(&t), [None, None, Some(9)]);
}

#[test]
fn providers_have_distinct_readable_colors_in_both_themes() {
    use crate::theme::{DARK, LIGHT};
    use syntra_core::statistics::Group;
    let light = |color: Color| {
        let channel = |shift: u32| {
            let v = (color.0 >> shift & 255) as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let [first, second, third] = [0, 8, 16].map(channel);
        0.2126 * first + 0.7152 * second + 0.0722 * third + 0.05
    };
    let distance = |a: Color, b: Color| [0, 8, 16].map(|shift| ((a.0 >> shift & 255) as f32 - (b.0 >> shift & 255) as f32).powi(2)).iter().sum::<f32>().sqrt();
    let providers = [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode, ProviderKind::Antigravity].map(ProviderKind::label);
    for p in [DARK, LIGHT] {
        let empty = Report::default();
        let colors = providers.map(|name| chart::tint(&empty, Dim::Provider, name, p));
        for (i, color) in colors.iter().enumerate() {
            for background in [p.window, p.raised] {
                let (a, b) = (light(*color), light(background));
                assert!(a.max(b) / a.min(b) >= 3., "{} {color:?} on {background:?}", providers[i]);
            }
            for (other, name) in colors[..i].iter().zip(providers) {
                assert!(distance(*color, *other) >= 60., "{} and {name}", providers[i]);
            }
        }
        for provider in providers {
            let mut r = Report::default();
            for model in ["a", "b", "c", "d"] {
                r.distribution.insert(model.into(), Group { provider: provider.into(), ..Default::default() });
            }
            let tints = ["a", "b", "c", "d"].map(|model| chart::tint(&r, Dim::Model, model, p));
            assert!((0..4).all(|i| tints[..i].iter().all(|other| distance(tints[i], *other) >= 20.)), "{provider} {tints:?}");
        }
    }
}
