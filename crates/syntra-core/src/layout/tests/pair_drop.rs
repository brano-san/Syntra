use super::*;

fn target(s: &Solved, i: usize, above: bool) -> PairTarget {
    PairTarget { left: s.panes[i].0, right: s.panes[i + 1].0, above }
}

#[test]
fn endpoints_win_locally_and_hold_four_pixels_beyond_the_zone() {
    for k in [1., 1.25, 1.5, 1.75, 2.] {
        let s = row(4).solve(area(1600. * k, 800. * k), MIN, k);
        let d = s.dividers[1].area;
        let x = d.x + d.w * 0.5;
        for above in [true, false] {
            let at = |dx: f32, dy: f32| Point { x: x + dx * k, y: if above { dy * k } else { d.h - dy * k } };
            let pair = Some(target(&s, 1, above));
            assert_eq!(s.pair_target(at(16., 87.), k, None), pair);
            assert_eq!(s.pair_target(at(-18., 90.), k, None), None);
            assert_eq!(s.pair_target(at(-18., 90.), k, pair), pair);
            assert_eq!(s.pair_target(at(21., 87.), k, pair), None);
            assert_eq!(s.pair_target(at(0., 93.), k, pair), None);
            assert_eq!(s.pair_target(at(0., 400.), k, None), None);
        }
    }
}

#[test]
fn middle_two_columns_resize_restore_reopen_and_return_to_original_shape() {
    let mut l = row(4);
    l.set_weights(&[], &[0.21, 0.22, 0.35, 0.22]).unwrap();
    let space = area(1660., 800.);
    for gap in [1., 2.] {
        let before = l.solve(space, MIN, gap);
        for above in [true, false] {
            let pair = target(&before, 1, above);
            let (proposal, tab, preview) = l.propose_pair(Source::New, pair, space, MIN, gap).unwrap();
            let saved = serde_json::to_vec(&proposal).unwrap();
            let mut committed = serde_json::from_slice::<Layout>(&saved).unwrap();
            assert_eq!(l.focus_history().len(), 4);
            let solved = committed.solve(space, MIN, gap);
            let pane = committed.home(tab).unwrap();
            assert_eq!(solved.area(pane), Some(preview));
            assert_eq!(preview.w, before.panes[1].1.w + before.panes[2].1.w + gap);
            assert_eq!(preview.y == 0., above);
            assert_eq!(solved.area(pair.left).unwrap().w, before.panes[1].1.w);
            assert_eq!(solved.area(pair.right).unwrap().w, before.panes[2].1.w);
            for (id, r) in [before.panes[0], before.panes[3]] {
                assert_eq!(solved.area(id), Some(r));
            }
            let split = solved.dividers.iter().find(|d| d.axis == Axis::Vertical).unwrap();
            assert_eq!(split.area.w, preview.w);
            let moved = committed.resize_divider(&split.path, split.index, 43., space, MIN, gap).unwrap();
            assert_eq!(moved, 43.);
            let after = committed.solve(space, MIN, gap);
            for (id, r) in [before.panes[0], before.panes[3]] {
                assert_eq!(after.area(id), Some(r));
            }
            assert_eq!(after.area(pane).unwrap().h, preview.h + if above { 43. } else { -43. });
            let neighbour = committed.move_focus(if above { Side::Bottom } else { Side::Top }, &after).unwrap();
            assert!(neighbour == pair.left || neighbour == pair.right);
            committed.close_tab(tab).unwrap();
            let closed = committed.solve(space, MIN, gap);
            for &(id, r) in &before.panes {
                let restored = closed.area(id).unwrap();
                assert!((r.x - restored.x).abs() <= 1. && (r.w - restored.w).abs() <= 1. && r.h == restored.h, "{r:?} {restored:?}");
            }
            assert_eq!(committed.reopen_closed().unwrap(), tab);
            invariants(&committed);
        }
    }
}

#[test]
fn aligned_neighbours_in_different_trees_preserve_every_other_pane() {
    let mut l = row(4);
    let space = area(1400., 901.);
    let before = l.solve(space, MIN, 1.);
    let pair = target(&before, 1, false);
    let below_b = l.split_with_new(pair.left, Side::Bottom).unwrap();
    let below_c = l.split_with_new(pair.right, Side::Bottom).unwrap();
    let before = l.solve(space, MIN, 1.);
    let (layout, _, preview) = l.propose_pair(Source::New, pair, space, MIN, 1.).unwrap();
    let after = layout.solve(space, MIN, 1.);
    assert_eq!(after.area(layout.focused()), Some(preview));
    for id in [below_b, below_c, before.panes[0].0, before.panes.last().unwrap().0] {
        assert_eq!(after.area(id), before.area(id));
    }
    invariants(&layout);
    let saved: Layout = serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
    assert_eq!(saved.solve(space, MIN, 1.).panes, after.panes);
    l.set_weights(&[1], &[0.4, 0.6]).unwrap();
    assert!(l.propose_pair(Source::New, pair, space, MIN, 1.).is_err());
}

#[test]
fn collapse_source_before_projection_reject_invalid_geometry_or_self_drop() {
    let mut l = row(3);
    let space = area(1000., 700.);
    let before = l.solve(space, MIN, 1.);
    let target = target(&before, 0, false);
    let source = before.panes[2].0;
    let id = l.pane(source).unwrap().active.unwrap();
    l.set_session(id, Some(SessionId(82))).unwrap();
    l.pin(id, true).unwrap();
    let (mut layout, tab, preview) = l.propose_pair(Source::Existing(id), target, space, MIN, 1.).unwrap();
    assert_eq!(tab, id);
    assert_eq!(preview.w, space.w);
    assert!(layout.pane(source).is_err());
    assert_eq!(layout.session_tab(SessionId(82)), Some(id));
    assert!(layout.tab(id).unwrap().pinned);
    assert!(layout.closed().is_empty());
    invariants(&layout);
    let own = l.pane(target.left).unwrap().active.unwrap();
    assert!(l.propose_pair(Source::Existing(own), target, space, MIN, 1.).is_err());
    assert!(l.propose_pair(Source::New, target, area(1000., 120.), MIN, 1.).is_err());
    let extra = layout.open_tab(target.left, 1).unwrap();
    let (next, _, _) = layout.propose_pair(Source::Existing(extra), target, space, MIN, 1.).unwrap();
    assert_eq!(next.pane(target.left).unwrap().tabs.len(), 1);
    invariants(&next);
}
