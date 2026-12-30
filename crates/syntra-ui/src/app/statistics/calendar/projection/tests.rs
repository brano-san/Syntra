use super::*;
use syntra_core::statistics::Totals;

fn year(leap: bool) -> Report {
    let y = if leap { 2012 } else { 2026 };
    let mut r = Report { first: format!("{y}-01-01"), today: format!("{y}-12-31"), weekday: if leap { 6 } else { 3 }, ..Default::default() };
    for (m, len) in [31, 28 + usize::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].into_iter().enumerate() {
        for d in 1..=len {
            r.days.insert(format!("{y}-{:02}-{d:02}", m + 1), Totals::default());
        }
    }
    r
}

fn scene(r: &Report, k: f32, t: f32, width: f32) -> (Cache, Layout) {
    let weeks = (r.weekday + r.days.len()).div_ceil(7) as f32;
    let w = width * k;
    let flat_pitch = ((w - 32. * k) / weeks).max(10. * k);
    let l = Layout { origin: (38. * k, 40.5 * k), scale: k, width: w, flat_pitch, pan: (flat_pitch * weeks - w + 32. * k).max(0.), t };
    let mut cache = Cache { clip: Rect::new(l.origin.0, l.origin.1, w, 800. * k), ..Default::default() };
    cache.project(r, l);
    (cache, l)
}

fn center(face: &Face) -> Point {
    face.iter().fold((0., 0.), |(x, y), p| (x + p.0 / 4., y + p.1 / 4.))
}

#[test]
fn monday_first_partial_weeks_leap_day_december_gaps_after_pan_and_resize() {
    for leap in [false, true] {
        let r = year(leap);
        assert_eq!(r.days.contains_key("2012-02-29"), leap);
        for k in [1., 1.25, 1.5, 2.] {
            for width in [460., 1168.] {
                let (cache, l) = scene(&r, k, 0., width);
                let first = &cache.columns[0];
                assert_eq!(first.bounds.y, l.origin.1 + 23. * k + r.weekday as f32 * l.flat_pitch);
                let last = cache.columns.last().unwrap();
                let (x, y) = center(&last.top);
                assert_eq!(cache.pick(x, y), Some(r.days.len() - 1));
                assert!(last.bounds.right() <= cache.clip.right());
                assert_eq!(cache.pick(last.bounds.x - k, y), None);
                assert_eq!(cache.pick(x, last.bounds.y - k), None);
                assert_eq!(cache.pick(x, last.bounds.bottom() + k), None);
                assert_eq!(cache.pick(x, y + l.flat_pitch), None);
            }
        }
    }
}

#[test]
fn empty_sparse_four_active_and_dense_years_fit_scene() {
    for n in [0, 1, 4, 365] {
        let mut r = year(false);
        r.first = if n == 365 { "2026-01-01" } else { "2026-12-27" }.into();
        for (i, d) in r.days.values_mut().rev().take(n).enumerate() {
            d.turns = (i + 1) as u64;
        }
        for k in [1., 1.25, 1.5, 2.] {
            let (cache, l) = scene(&r, k, 1., 1168.);
            assert_eq!(cache.columns.len(), 365);
            assert_eq!(cache.columns.iter().filter(|c| c.level.is_some_and(|v| v > 0)).count(), n);
            if n == 4 {
                assert_eq!(cache.columns.iter().filter(|c| c.level == Some(0)).count(), 1);
                assert_eq!(cache.columns.iter().filter(|c| c.level.is_none()).count(), 360);
            }
            for c in &cache.columns {
                assert!(c.rise > 0. && c.bounds.x >= l.origin.0 && c.bounds.right() <= l.origin.0 + l.width);
                assert!(c.bounds.y >= l.origin.1 - 0.01 && c.bounds.bottom() <= l.origin.1 + l.width / 1.65);
            }
        }
    }
}

#[test]
fn projection_picks_top_front_and_side_in_paint_order() {
    let mut r = year(false);
    for d in r.days.values_mut().skip(176).take(2) {
        d.turns = 100;
    }
    let (cache, _) = scene(&r, 1., 1., 1168.);
    let front = cache.columns.iter().find(|c| c.index == 177).unwrap();
    for face in front.faces() {
        let (x, y) = center(&face);
        assert_eq!(cache.pick(x, y), Some(177), "({x},{y})");
    }
    let back = cache.columns.iter().find(|c| c.index == 176).unwrap();
    let (x, y) = center(&back.faces()[1]);
    assert_eq!(cache.pick(x, y), Some(177));
    assert_ne!(cache.pick(front.bounds.x, front.bounds.y), Some(177));
    let text = tooltip("2026-12-30", &Totals { turns: 5, tokens: Some(2345678), timed: 5, milliseconds: 23_374_001, ..Default::default() }, true, false);
    assert!(text.contains("12/30/2026") && text.contains("2 345 678") && text.contains("6h 29m 34s"));
}

#[test]
fn rapid_mode_changes_preserve_focus_and_stop_requesting_frames() {
    use syntra_gfx::{testing::TestText, text::Gfx};
    let mut r = year(false);
    let day = r.days.get_mut("2026-12-31").unwrap();
    *day = Totals { turns: 2, timed: 1, milliseconds: 23_374_001, tokens: Some(2_345_678), ..Default::default() };
    let tip = tooltip("2026-12-31", day, true, false);
    let mut app = App::new(false);
    let mut cx = crate::app::tests::Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let area = Rect::new(0., 0., 1084., 900.);
    let start = Instant::now();
    app.focused = Some(Action::Stats(Op::Day(364)));
    let mut draw = |app: &mut App, ms, animate| {
        let mut ui = Ui { reading_width: 0., activity_detail: Default::default(), gfx: &mut gfx, palette: crate::theme::DARK, scale: 1., text_scale: 1., now: start + Duration::from_millis(ms), now_ms: 0, pointer: None, russian: false, animate, next_frame: None };
        app.surface = Surface::default();
        app.stats.day_tip = None;
        app.stats_calendar(&mut ui, &r, area, 0.);
        let (bounds, label) = app.stats.day_tip.as_ref().unwrap();
        assert_eq!(label, &tip);
        (*bounds, ui.next_frame.is_some())
    };
    let flat = draw(&mut app, 0, true);
    assert!(!flat.1);
    app.stats_action(Op::Skyline(true), area, &mut cx);
    let start = draw(&mut app, 10, true);
    assert_eq!(start.0, flat.0);
    assert!(start.1);
    let mid = draw(&mut app, 145, true);
    app.stats_action(Op::Skyline(false), area, &mut cx);
    assert_eq!(draw(&mut app, 145, true), mid);
    let back = draw(&mut app, 238, true);
    assert!(back.0.y < mid.0.y && back.0.y > flat.0.y);
    app.stats_action(Op::Skyline(true), area, &mut cx);
    assert_eq!(draw(&mut app, 238, true), back);
    assert!(draw(&mut app, 757, true).1);
    let sky = draw(&mut app, 758, true);
    assert!(!sky.1);
    assert_eq!(draw(&mut app, 920, true), sky);
    app.stats_action(Op::Skyline(false), area, &mut cx);
    assert_eq!(draw(&mut app, 921, false), flat);
}
