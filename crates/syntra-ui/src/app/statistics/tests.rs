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
    for straight in [false, true] {
        assert_eq!(chart::ease(0., straight), 0.);
        assert_eq!(chart::ease(1., straight), 1.);
        let mut last = 0.;
        for i in 0..=1000 {
            let t = chart::ease(i as f32 / 1000., straight);
            assert!((last..=1.).contains(&t));
            last = t;
        }
    }
}
