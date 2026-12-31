use super::*;

const SPACE: Area = Area { x: 220., y: 36., w: 1520., h: 940. };

fn tick(m: &mut SplitMotion, layout: &Layout, now: Instant, enabled: bool, scheduled: bool) -> Solved {
    let mut solved = layout.solve(SPACE, MIN, 1.);
    assert_eq!(m.advance(&mut solved, SPACE, now, enabled), scheduled);
    solved
}

fn start() -> (Layout, SplitMotion, Instant) {
    let mut layout = Layout::new();
    layout.open_tab(layout.focused(), 0).unwrap();
    let mut m = SplitMotion::default();
    let now = Instant::now();
    tick(&mut m, &layout, now, true, false);
    (layout, m, now)
}

#[test]
fn directional_splits_reverse_from_presented_frame_then_sleep() {
    for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
        let (mut layout, mut m, now) = start();
        let original = layout.focused();
        let second = layout.split_with_new(original, side).unwrap();
        let first = tick(&mut m, &layout, now, true, true);
        assert_eq!(first.area(original), Some(SPACE));
        let z = first.area(second).unwrap();
        match side {
            Side::Left => assert_eq!((z.x, z.w), (SPACE.x, 0.)),
            Side::Right => assert_eq!((z.x, z.w), (SPACE.x + SPACE.w, 0.)),
            Side::Top => assert_eq!((z.y, z.h), (SPACE.y, 0.)),
            Side::Bottom => assert_eq!((z.y, z.h), (SPACE.y + SPACE.h, 0.)),
        }
        let mid = now + Duration::from_millis(70);
        let at = tick(&mut m, &layout, mid, true, true);
        assert_ne!(at.panes, first.panes);
        let alpha = m.panes.iter().find(|p| p.id == second).unwrap().shown.alpha;
        assert!(alpha > 0. && alpha < 1.);
        layout.close_tab(layout.pane(second).unwrap().active.unwrap()).unwrap();
        let reversal = tick(&mut m, &layout, mid, true, true);
        assert_eq!(reversal.area(original), at.area(original));
        let half = tick(&mut m, &layout, mid + Duration::from_millis(93), true, true);
        assert_ne!(half.panes, reversal.panes);
        let end = tick(&mut m, &layout, mid + Duration::from_millis(185), true, false);
        assert_eq!(end.area(original), Some(SPACE));
        tick(&mut m, &layout, mid + Duration::from_secs(2), true, false);
    }
}

#[test]
fn nested_spanning_and_four_columns_interpolate_at_physical_pixel_boundaries() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        for hz in [60, 120, 144, 165] {
            let (mut layout, mut m, mut now) = start();
            let a = layout.focused();
            let min = MinSize { w: MIN.w * scale, h: MIN.h * scale };
            let space = Area { x: 0., y: 0., w: 1600. * scale, h: 980. * scale };
            let solve = |l: &Layout| l.solve(space, min, scale);
            m.advance(&mut solve(&layout), space, now, true);
            for (p, s) in [(0, Side::Bottom), (0, Side::Right), (2, Side::Right), (1, Side::Left), (0, Side::Right), (0, Side::Right)] {
                let id = solve(&layout).panes[p].0;
                layout.split_with_new(id, s).unwrap();
                for step in 0..=hz / 4 {
                    let dt = Duration::from_secs_f32(step as f32 / hz as f32);
                    let mut frame = solve(&layout);
                    assert_eq!(m.advance(&mut frame, space, now + dt, true), dt.as_secs_f32() < OPEN);
                    for (i, &(_, r)) in frame.panes.iter().enumerate() {
                        assert!(r.w >= 0. && r.h >= 0. && r.x >= 0. && r.y >= 0. && r.x + r.w <= space.w && r.y + r.h <= space.h);
                        for (_, other) in &frame.panes[..i] {
                            let common = overlap(rect(r), rect(*other));
                            assert!(common.w <= 0. || common.h <= 0.);
                        }
                    }
                }
                now += Duration::from_millis(300);
                assert!(solve(&layout).area(a).is_some());
            }
        }
    }
}

#[test]
fn tab_only_reduced_motion_and_drag_are_immediate_but_reset_animates() {
    let (mut layout, mut m, now) = start();
    let id = layout.focused();
    let extra = layout.open_tab(id, 1).unwrap();
    layout.close_tab(extra).unwrap();
    tick(&mut m, &layout, now, true, false);
    layout.split_with_new(id, Side::Right).unwrap();
    tick(&mut m, &layout, now, true, true);
    let initial = tick(&mut m, &layout, now, false, false);
    let d = &initial.dividers[0];
    layout.resize_divider(&d.path, d.index, 130., SPACE, MIN, 1.).unwrap();
    m.manual = true;
    let dragged = tick(&mut m, &layout, now, true, false);
    assert_eq!(dragged.dividers[0].area.x, d.area.x + 130.);
    layout.equalise_all(SPACE, 1.);
    assert_eq!(tick(&mut m, &layout, now, true, true).panes, dragged.panes);
    assert_eq!(tick(&mut m, &layout, now + Duration::from_millis(250), true, false).panes, initial.panes);
}

#[test]
fn zoom_reuses_closing_draws_without_retaining_a_live_pane() {
    let (mut layout, mut m, now) = start();
    let id = layout.focused();
    let other = layout.split_with_new(id, Side::Right).unwrap();
    let mut gfx = Gfx::new(syntra_gfx::testing::TestText, 1024);
    let full = tick(&mut m, &layout, now, false, false);
    gfx.dl.rect(rect(full.area(other).unwrap()), Color::rgba(0xffffffff));
    m.record(1, 0..1);
    m.capture(&gfx, &layout, Some(id));
    let mut zoomed = Layout::new().solve(SPACE, MIN, 1.);
    zoomed.panes[0].0 = id;
    assert!(m.advance(&mut zoomed.clone(), SPACE, now, true));
    let middle = now + Duration::from_millis(75);
    assert!(m.advance(&mut zoomed, SPACE, middle, true));
    assert_eq!(m.panes.len(), 1);
    let outgoing = m.exits[0].shown;
    assert!(outgoing.area.w > 0. && outgoing.area.w < full.area(other).unwrap().w);
    let restored = tick(&mut m, &layout, middle, true, true);
    assert_eq!(restored.area(other), Some(outgoing.area));
    assert_eq!(m.panes[1].shown.alpha, outgoing.alpha);
    assert!(m.exits.is_empty());
    tick(&mut m, &layout, middle + Duration::from_millis(230), true, false);
}

#[test]
fn invalidating_the_glyph_atlas_keeps_each_restoring_pane_in_motion() {
    let (mut layout, mut m, now) = start();
    let first = layout.focused();
    layout.split_with_new(first, Side::Right).unwrap();
    layout.split_with_new(first, Side::Right).unwrap();
    let full = tick(&mut m, &layout, now, false, false);
    let mut gfx = Gfx::new(syntra_gfx::testing::TestText, 1024);
    for &(id, _) in &full.panes {
        let mut solo = full.clone();
        solo.panes = vec![(id, SPACE)];
        solo.dividers.clear();
        m.advance(&mut solo, SPACE, now, false);
        gfx.atlas_reset = true;
        m.capture(&gfx, &layout, None);
        assert_eq!(tick(&mut m, &layout, now, true, true).area(id), Some(SPACE));
        m.capture(&gfx, &layout, None);
        let mid = tick(&mut m, &layout, now + Duration::from_millis(80), true, true);
        assert!(mid.area(id).unwrap().w > full.area(id).unwrap().w && mid.area(id).unwrap().w < SPACE.w);
        assert_eq!(tick(&mut m, &layout, now + Duration::from_millis(250), true, false).panes, full.panes);
    }
}
