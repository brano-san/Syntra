use super::*;
use std::collections::BTreeSet;

mod pair_drop;

const MIN: MinSize = MinSize { w: 100.0, h: 60.0 };

fn area(w: f32, h: f32) -> Area {
    Area { x: 0.0, y: 0.0, w, h }
}

fn one() -> (Layout, PaneId, TabId) {
    let mut l = Layout::new();
    let p = l.focused();
    let t = l.open_tab(p, 0).unwrap();
    (l, p, t)
}

fn row(count: usize) -> Layout {
    let (mut l, _, _) = one();
    for _ in 1..count {
        l.split_with_new(l.focused(), Side::Right).unwrap();
    }
    l.equalise(&[]).unwrap();
    l
}

fn widths(l: &Layout, bounds: Area) -> Vec<f32> {
    l.solve(bounds, MIN, 2.0).panes.into_iter().map(|(_, rect)| rect.w).collect()
}

#[test]
fn an_even_row_stays_even_and_a_resized_one_keeps_its_neighbours() {
    let (mut l, _, _) = one();
    for _ in 1..4 {
        l.split_with_new(l.focused(), Side::Right).unwrap();
    }
    let Node::Split(split) = l.root() else { panic!() };
    assert_eq!(split.weights, [0.25; 4]);
    l.set_weights(&[], &[0.4, 0.2, 0.2, 0.2]).unwrap();
    l.split_with_new(l.focused(), Side::Right).unwrap();
    let Node::Split(split) = l.root() else { panic!() };
    assert_eq!(split.weights, [0.4, 0.2, 0.2, 0.1, 0.1]);
}

#[test]
fn split_preview_uses_the_entire_row_and_survives_restore() {
    let mut l = row(4);
    let min = MinSize { w: 225., h: 220. };
    let space = area(2033., 600.);
    for (count, (slot, side)) in [(0, Side::Left), (1, Side::Right), (5, Side::Right), (3, Side::Left), (7, Side::Right)].into_iter().enumerate() {
        let before = l.solve(space, min, 1.);
        let pane = before.panes[slot].0;
        let dest = Destination::Edge { pane, side };
        let preview = l.preview_split(Source::New, dest, space, min, 1.).unwrap();
        let tab = l.open_at(dest).unwrap();
        let solved = l.solve(space, min, 1.);
        assert_eq!(solved.panes.len(), count + 5);
        assert_eq!(solved.panes[slot + usize::from(side == Side::Right)], (l.home(tab).unwrap(), preview));
        assert!(!solved.overflow);
        assert!(solved.panes.iter().all(|(_, r)| r.w >= min.w && (r.w - preview.w).abs() <= 1.));
    }
    let restored: Layout = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    assert_eq!(l, restored);
    let dest = Destination::Root { side: Side::Right };
    assert_eq!(l.preview_split(Source::New, dest, space, min, 1.), Err(LayoutError::InvalidGeometry));
    let tab = l.pane(l.solve(space, min, 1.).panes[0].0).unwrap().active.unwrap();
    let preview = l.preview_split(Source::Existing(tab), dest, space, min, 1.).unwrap();
    l.move_tab(tab, dest).unwrap();
    assert_eq!(l.solve(space, min, 1.).area(l.focused()), Some(preview));
    l.close_tab(tab).unwrap();
    assert_eq!(l.solve(space, min, 1.).panes.len(), 8);
}

#[test]
fn split_preview_borrows_through_nested_groups_and_preserves_relative_weights() {
    let mut l = row(3);
    l.set_weights(&[], &[0.5, 0.3, 0.2]).unwrap();
    let top = l.focused();
    let bottom = l.split_with_new(top, Side::Bottom).unwrap();
    let dest = Destination::Edge { pane: top, side: Side::Left };
    let space = area(606., 400.);
    let before = l.clone();
    let preview = l.preview_split(Source::New, dest, space, MIN, 2.).unwrap();
    assert_eq!(l, before);
    l.open_at(dest).unwrap();
    let s = l.solve(space, MIN, 2.);
    assert_eq!(s.area(l.focused()), Some(preview));
    assert_eq!(s.area(top).unwrap().w, 100.);
    assert_eq!(s.area(bottom).unwrap().w, 202.);
    assert_eq!(widths(&l, space), [250., 150., 100., 100., 202.]);
    assert!(l.preview_split(Source::New, dest, area(500., 400.), MIN, 2.).is_err());
}

#[test]
fn four_panes_push_subsequent_neighbours_in_both_directions() {
    let mut l = row(4);
    let bounds = area(806.0, 400.0);
    assert_eq!(widths(&l, bounds), [200.0; 4]);
    let Node::Split(split) = l.root() else { panic!() };
    assert_eq!(split.children.len(), 4);
    assert_eq!(split.weights, [0.25; 4]);
    assert_eq!(l.resize_divider(&[], 0, 250.0, bounds, MIN, 2.0), Ok(250.0));
    assert_eq!(widths(&l, bounds), [450.0, 100.0, 100.0, 150.0]);
    assert_eq!(l.resize_divider(&[], 2, -500.0, bounds, MIN, 2.0), Ok(-350.0));
    assert_eq!(widths(&l, bounds), [100.0, 100.0, 100.0, 500.0]);
    l.set_weights(&[], &[1.0, 1.0, 1.0, 97.0]).unwrap();
    assert_eq!(widths(&l, bounds), [100.0, 100.0, 100.0, 500.0]);
    assert_eq!(l.resize_divider(&[], 0, 40.0, area(80.0, 100.0), MIN, 2.0), Ok(0.0));
}

#[test]
fn nested_minimum_and_directional_focus() {
    let (mut l, left, _) = one();
    let top = l.split_with_new(left, Side::Right).unwrap();
    let bottom = l.split_with_new(top, Side::Bottom).unwrap();
    let corner = l.split_with_new(bottom, Side::Right).unwrap();
    let bounds = area(802.0, 602.0);
    let solved = l.solve(bounds, MIN, 2.0);
    assert_eq!(l.move_focus(Side::Left, &solved), Ok(bottom));
    assert_eq!(l.move_focus(Side::Top, &solved), Ok(top));
    assert_eq!(l.move_focus(Side::Left, &solved), Ok(left));
    assert_eq!(l.move_focus(Side::Left, &solved), Err(LayoutError::NoNeighbour));
    assert_eq!(l.focus_previous(), Ok(top));
    assert_eq!(l.move_focus(Side::Bottom, &solved), Ok(bottom));
    assert_eq!(l.move_focus(Side::Right, &solved), Ok(corner));
    let divider = solved.dividers.iter().find(|d| d.path == [1, 1]).unwrap();
    assert_eq!(divider.axis, Axis::Horizontal);
    assert_eq!(l.resize_divider(&divider.path, divider.index, 500.0, bounds, MIN, 2.0), Ok(99.0));
    assert_eq!(widths(&l, bounds), [400.0, 400.0, 298.0, 100.0]);
    assert_eq!(l.resize_divider(&[], 0, 500.0, bounds, MIN, 2.0), Ok(198.0));
    assert_eq!(widths(&l, bounds), [598.0, 202.0, 100.0, 100.0]);
    l.close_tab(l.pane(corner).unwrap().active.unwrap()).unwrap();
    assert_eq!(l.focused(), bottom);
}

#[test]
fn pin_move_reveal_cycle_and_reopen() {
    let (mut l, p, a) = one();
    let b = l.open_tab(p, 1).unwrap();
    let c = l.open_tab(p, 2).unwrap();
    let d = l.open_tab(p, 3).unwrap();
    let ids = |l: &Layout| l.pane(p).unwrap().tabs.iter().map(|t| t.id).collect::<Vec<_>>();
    l.pin(c, true).unwrap();
    l.pin(b, true).unwrap();
    l.move_tab(d, Destination::Strip { pane: p, index: 0 }).unwrap();
    assert_eq!(ids(&l), [c, b, d, a]);
    l.move_tab(c, Destination::Strip { pane: p, index: 4 }).unwrap();
    assert_eq!(ids(&l), [b, c, d, a]);
    l.pin(c, false).unwrap();
    l.move_tab(c, Destination::Strip { pane: p, index: 4 }).unwrap();
    assert_eq!(ids(&l), [b, d, a, c]);
    assert_eq!(l.jump_to_tab(0), Ok(b));
    assert_eq!(l.cycle_tabs(-1), Ok(c));
    assert_eq!(l.cycle_tabs(2), Ok(d));
    let session = SessionId(42);
    l.set_session(a, Some(session)).unwrap();
    assert_eq!(l.set_session(b, Some(session)), Err(LayoutError::SessionVisible(a)));
    assert_eq!(l.reveal(session), Ok(a));
    assert_eq!(l.pane(p).unwrap().active, Some(a));
    l.close_tab(a).unwrap();
    assert_eq!(l.reopen_closed(), Ok(a));
    assert_eq!(ids(&l), [b, d, a, c]);
    assert_eq!(l.close_others(a), Ok(3));
    assert_eq!(ids(&l), [a]);
    for _ in 0..3 {
        l.reopen_closed().unwrap();
    }
    assert_eq!(ids(&l), [b, d, a, c]);
    l.close_tab(a).unwrap();
    l.set_session(d, Some(session)).unwrap();
    assert_eq!(l.reopen_closed(), Ok(d));
    assert_eq!(ids(&l), [b, d, c]);
    assert_eq!(l.reopen_closed(), Err(LayoutError::NothingClosed));
}

#[test]
fn bounded_history_survives_collapse() {
    let (mut l, p, t) = one();
    for _ in 0..CLOSED_LIMIT + 10 {
        let q = l.split_with_new(p, Side::Top).unwrap();
        let other = l.pane(q).unwrap().active.unwrap();
        l.close_tab(other).unwrap();
        assert_eq!(l.focused(), p);
    }
    assert_eq!(l.closed().len(), CLOSED_LIMIT);
    let id = l.reopen_closed().unwrap();
    assert_eq!(l.pane(p).unwrap().active, Some(id));
    l.close_tab(id).unwrap();
    l.close_tab(t).unwrap();
    assert_eq!(l.pane(p).unwrap().active, None);
    assert_eq!(l.cycle_tabs(isize::MIN), Err(LayoutError::NoNeighbour));
    assert_eq!(l.split_with_new(p, Side::Left), Ok(p));
}

fn strip(pane: PaneId, tabs: &[Area]) -> Strip<'_> {
    Strip { pane, area: area(400.0, 30.0), tabs, body: Area { y: 30.0, ..area(400.0, 400.0) } }
}

fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

#[test]
fn strip_midpoints_scroll_and_normalized_edges() {
    let pane = PaneId(1);
    let tabs = [area(120.0, 30.0), Area { x: 120.0, ..area(80.0, 30.0) }];
    let strips = [strip(pane, &tabs)];
    let g = StripGeometry { strips: &strips, ..Default::default() };
    for (x, index) in [(0.0, 0), (59.0, 0), (60.0, 1), (159.0, 1), (160.0, 2), (399.0, 2)] {
        assert_eq!(g.hit_test(point(x, 15.0)), Some(Destination::Strip { pane, index }));
    }
    assert!(g.auto_scroll_velocity(point(1.0, 10.0)) < 0.0);
    assert_eq!(g.auto_scroll_velocity(point(200.0, 10.0)), 0.0);
    assert!(g.auto_scroll_velocity(point(397.0, 10.0)) > 0.0);
    for (width, threshold) in [(120.0, 120.0 * 0.32), (400.0, 128.0), (2000.0, 640.0)] {
        let mut s = strips[0];
        s.body.w = width;
        let g = StripGeometry { strips: &[s], ..Default::default() };
        assert_eq!(g.hit_test(point(threshold, 200.0)), Some(Destination::Edge { pane, side: Side::Left }));
        assert_eq!(g.hit_test(point(threshold + 1.0, 200.0)), Some(Destination::Strip { pane, index: 2 }));
        let own = StripGeometry { home: Some(pane), ..g };
        assert_eq!(own.hit_test(point(threshold + 1.0, 200.0)), None);
    }
}

#[test]
fn drag_corner_ties_hysteresis_and_final_destination_match_the_preview() {
    let pane = PaneId(123);
    let s = strip(pane, &[]);
    let g = StripGeometry { strips: &[s], ..Default::default() };
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let mut d = TabDrag::new(Source::New);
        d.press(point(33., 8.));
        let edge = Destination::Edge { pane, side: Side::Left };
        let left = Some(edge);
        let dock = Some(Destination::Strip { pane, index: 0 });
        for (x, y, expected) in [(60., 90., left), (128. + 7. * scale, 230., left), (128. + 9. * scale, 230., dock), (128. - 7. * scale, 230., dock), (128. - 9. * scale, 230., left)] {
            let p = point(x, y);
            assert!(d.moved(p, 4. * scale));
            assert_eq!(d.target_scaled(p, &g, scale), expected);
        }
        assert_eq!(d.drop(), Some(Drop::Place { source: Source::New, destination: edge }));
        assert!(d.drop().is_none());
    }
}

#[test]
fn new_drag_places_once_on_all_pane_and_root_sides() {
    for (side, point) in [(Side::Left, point(10.0, 210.0)), (Side::Right, point(390.0, 210.0)), (Side::Top, point(200.0, 35.0)), (Side::Bottom, point(200.0, 410.0))] {
        for root in [false, true] {
            let (mut l, pane, _) = one();
            let targets = [(side, area(400.0, 430.0))];
            let g = StripGeometry { strips: &[strip(pane, &[])], root_targets: if root { &targets } else { &[] }, home: None };
            let mut drag = TabDrag::new(Source::New);
            drag.press(Point::default());
            assert!(drag.moved(point, 5.0));
            let expected = if root { Destination::Root { side } } else { Destination::Edge { pane, side } };
            assert_eq!(drag.target(point, &g), Some(expected));
            let new = l.apply_drop(drag.drop().unwrap()).unwrap();
            assert!(drag.drop().is_none());
            assert!(l.tab(new).unwrap().session.is_none());
            let solved = l.solve(area(800.0, 800.0), MIN, 2.0);
            assert_eq!(solved.panes.len(), 2);
            assert_eq!(solved.dividers[0].axis, side.axis());
            assert_eq!(solved.panes[usize::from(!side.before())].0, l.focused());
            assert_eq!(l.pane(l.focused()).unwrap().active, Some(new));
        }
    }
}

#[test]
fn cancel_invalid_drop_and_own_edge_are_byte_identical() {
    let (mut l, pane, t) = one();
    l.split_with_new(pane, Side::Right).unwrap();
    let before = serde_json::to_vec(&l).unwrap();
    let g = StripGeometry { strips: &[strip(pane, &[])], ..Default::default() };
    for source in [Source::New, Source::Existing(t)] {
        let mut drag = TabDrag::new(source);
        for cancel in [true, false] {
            drag.press(point(0.0, 0.0));
            assert!(drag.moved(point(30.0, 200.0), 4.0));
            assert!(drag.target(point(30.0, 200.0), &g).is_some());
            if cancel {
                drag.cancel();
            } else {
                assert!(drag.target(point(450.0, 200.0), &g).is_none());
            }
            assert!(drag.drop().is_none());
        }
        let invalid = Drop::Place { source, destination: Destination::Strip { pane, index: usize::MAX } };
        assert!(l.apply_drop(invalid).is_err());
    }
    let mut drag = TabDrag::new(Source::Existing(t));
    drag.press(Point::default());
    drag.moved(point(30.0, 200.0), 4.0);
    drag.target(point(30.0, 200.0), &g);
    assert_eq!(l.apply_drop(drag.drop().unwrap()), Ok(t));
    assert_eq!(serde_json::to_vec(&l).unwrap(), before);
    let mut drag = TabDrag::new(Source::New);
    drag.press(Point::default());
    assert!(!drag.moved(point(3.0, 4.0), 5.0));
    assert_eq!(drag.drop(), Some(Drop::Click));
    assert_eq!(serde_json::to_vec(&l).unwrap(), before);
    l.apply_drop(Drop::Click).unwrap();
    assert_eq!(l.pane(l.focused()).unwrap().tabs.len(), 2);
}

fn inspect(node: &Node, parent: Option<Axis>, panes: &mut Vec<PaneId>, tabs: &mut BTreeSet<TabId>, sessions: &mut BTreeSet<SessionId>) {
    match node {
        Node::Pane(p) => {
            assert!(!panes.contains(&p.id));
            panes.push(p.id);
            assert!(parent.is_none() || !p.tabs.is_empty());
            assert!(p.tabs.windows(2).all(|pair| pair[0].pinned || !pair[1].pinned));
            assert_eq!(p.tabs.is_empty(), p.active.is_none());
            assert!(p.active.is_none_or(|id| p.tabs.iter().any(|t| t.id == id)));
            for t in &p.tabs {
                assert!(tabs.insert(t.id));
                if let Some(session) = t.session {
                    assert!(sessions.insert(session));
                }
            }
        }
        Node::Split(s) => {
            assert_ne!(parent, Some(s.axis));
            assert!(s.children.len() >= 2);
            assert_eq!(s.weights.len(), s.children.len());
            assert!(s.weights.iter().all(|w| w.is_finite() && *w > 0.0));
            assert!((s.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            for child in &s.children {
                inspect(child, Some(s.axis), panes, tabs, sessions);
            }
        }
    }
}

fn invariants(l: &Layout) -> (Vec<PaneId>, BTreeSet<TabId>) {
    let mut panes = Vec::new();
    let mut tabs = BTreeSet::new();
    inspect(l.root(), None, &mut panes, &mut tabs, &mut BTreeSet::new());
    assert!(panes.contains(&l.focused()));
    assert_eq!(l.focus_history().last(), Some(&l.focused()));
    assert_eq!(l.focus_history().len(), panes.len());
    assert!(panes.iter().all(|id| l.focus_history().contains(id)));
    assert!(l.closed().len() <= CLOSED_LIMIT);
    let mut closed = BTreeSet::new();
    for entry in l.closed() {
        assert!(!tabs.contains(&entry.tab.id));
        assert!(closed.insert(entry.tab.id));
    }
    (panes, tabs)
}

fn check_coverage(s: &Solved, bounds: Area, scale: f32) {
    let snap = |value: f32| {
        let v = value * scale;
        assert!((v - v.round()).abs() < 0.001);
        v.round() as i64
    };
    let mut sum = 0;
    let mut rectangles = Vec::new();
    let x = (bounds.x * scale).round() as i64;
    let y = (bounds.y * scale).round() as i64;
    let right = ((bounds.x + bounds.w) * scale).round() as i64;
    let bottom = ((bounds.y + bounds.h) * scale).round() as i64;
    assert_eq!(s.dividers.len() + 1, s.panes.len());
    for r in s.panes.iter().map(|(_, r)| r).chain(s.dividers.iter().map(|d| &d.area)) {
        assert!(r.w >= 0.0 && r.h >= 0.0);
        let (a, b, w, h) = (snap(r.x), snap(r.y), snap(r.w), snap(r.h));
        assert!(a >= x && b >= y && a + w <= right && b + h <= bottom);
        if w > 0 && h > 0 {
            for &(left, top, end, lower) in &rectangles {
                assert!(a >= end || b >= lower || a + w <= left || b + h <= top);
            }
            rectangles.push((a, b, a + w, b + h));
        }
        sum += w * h;
    }
    assert_eq!(sum, (right - x) * (bottom - y));
}

#[test]
fn scaled_overflow_and_repeated_solves() {
    let mut l = row(4);
    l.split_with_new(l.focused(), Side::Top).unwrap();
    let mut buffer = Solved::default();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for size in [0.0, 2.0, 101.5, 1200.0] {
            let bounds = Area { x: -0.75, y: 1.25, w: size, h: size };
            l.solve_into_scaled(bounds, MIN, 3.0, scale, &mut buffer);
            assert_eq!(buffer.overflow, size < 1200.0);
            check_coverage(&buffer, bounds, scale);
            let fresh = l.solve_scaled(bounds, MIN, 3.0, scale);
            assert_eq!(fresh.panes, buffer.panes);
            assert_eq!(fresh.dividers, buffer.dividers);
        }
    }
}

#[test]
fn damaged_snapshot_preserves_tabs_and_repairs_history_tree_and_sessions() {
    let id = PaneId(1);
    let tab = Tab { id: TabId(4), session: Some(SessionId(9)), pinned: false };
    let leaf = Node::Pane(Pane { id, tabs: vec![tab, Tab { session: Some(SessionId(8)), pinned: true, ..tab }], active: Some(TabId(99)) });
    let empty = Node::Pane(Pane { id, tabs: vec![], active: None });
    let nested = Node::Split(Split { axis: Axis::Horizontal, children: vec![leaf.clone(), leaf.clone()], weights: vec![f32::NAN, -3.0] });
    let root = Node::Split(Split { axis: Axis::Horizontal, children: vec![empty, leaf, nested], weights: vec![0.0] });
    let state = LayoutState { root: Some(root), focused: Some(PaneId(42)), history: vec![id, id, PaneId(404)], ..Default::default() };
    let l = Layout::restore(state, |s| s == SessionId(9)).unwrap();
    let (panes, tabs) = invariants(&l);
    assert_eq!((panes.len(), tabs.len()), (3, 6));
    assert_eq!(tabs.iter().filter(|&&id| l.tab(id).unwrap().session.is_some()).count(), 1);
    assert_eq!(l.session_tab(SessionId(9)), Some(tab.id));
    assert!(l.session_tab(SessionId(8)).is_none());
    let empty = Layout::restore(LayoutState::default(), |_| true).unwrap();
    assert_eq!(invariants(&empty).0.len(), 1);
    let zero = serde_json::from_str::<Layout>(r#"{"version":1,"root":{"Split":{"axis":"Horizontal","children":[]}}}"#).unwrap();
    assert!(invariants(&zero).1.is_empty());
    assert!(serde_json::from_str::<Layout>(r#"{"version":2}"#).is_err());
}

#[test]
fn stale_targets_and_bad_inputs_are_atomic() {
    let mut l = row(3);
    let before = l.clone();
    let tab = l.pane(l.focused()).unwrap().active.unwrap();
    assert!(l.move_tab(tab, Destination::Edge { pane: PaneId(0), side: Side::Top }).is_err());
    assert!(l.close_tab(TabId(0)).is_err());
    assert!(l.open_tab(l.focused(), usize::MAX).is_err());
    assert!(l.set_weights(&[], &[1.0, f32::NAN, 1.0]).is_err());
    assert!(l.set_weights(&[], &[]).is_err());
    assert!(l.equalise(&[0]).is_err());
    assert!(l.resize_divider(&[], usize::MAX, 1.0, area(300.0, 200.0), MIN, 2.0).is_err());
    assert!(l.resize_divider(&[usize::MAX], 0, 1.0, area(300.0, 200.0), MIN, 2.0).is_err());
    assert!(l.resize_divider(&[], 0, f32::NAN, area(300.0, 200.0), MIN, 2.0).is_err());
    assert_eq!(l, before);
}

struct Generator(u64);

impl Generator {
    fn index(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 as usize) % n
    }
}

#[test]
fn twelve_thousand_random_operations_keep_every_tab_and_cover_the_area() {
    let mut rng = Generator(0x4455_acde_2356_0912);
    let mut l = Layout::new();
    let mut panes = vec![l.focused()];
    let mut expected = BTreeSet::new();
    let mut solved = Solved::default();
    for step in 0..12_000 {
        let pane = panes[rng.index(panes.len())];
        let count = l.pane(pane).unwrap().tabs.len();
        let slot = rng.index(count + 1);
        let side = [Side::Left, Side::Top, Side::Right, Side::Bottom][rng.index(4)];
        let operation = if expected.is_empty() {
            0
        } else if expected.len() > 25 {
            3
        } else {
            rng.index(16)
        };
        let id = expected.iter().nth(rng.index(expected.len().max(1))).copied().unwrap_or(TabId(0));
        match operation {
            0 | 1 => assert!(expected.insert(l.open_tab(pane, slot).unwrap())),
            2 => {
                let new = l.split_with_new(pane, side).unwrap();
                assert!(expected.insert(l.pane(new).unwrap().active.unwrap()));
            }
            3 | 4 => {
                assert!(expected.remove(&id));
                l.close_tab(id).unwrap();
            }
            5 => {
                if let Some(entry) = l.closed().back() {
                    let recovered = entry.tab.id;
                    assert_eq!(l.reopen_closed(), Ok(recovered));
                    assert!(expected.insert(recovered));
                }
            }
            6..=8 => {
                let destination = match operation {
                    6 => Destination::Strip { pane, index: slot },
                    7 => Destination::Root { side },
                    _ => Destination::Edge { pane, side },
                };
                l.move_tab(id, destination).unwrap();
            }
            9 => l.pin(id, !l.tab(id).unwrap().pinned).unwrap(),
            10 => {
                let (p, _) = l.locate(id).unwrap();
                for tab in &l.pane(p).unwrap().tabs {
                    if tab.id != id {
                        assert!(expected.remove(&tab.id));
                    }
                }
                l.close_others(id).unwrap();
            }
            11 => l.set_session(id, Some(SessionId(step))).unwrap(),
            12 | 13 if !solved.dividers.is_empty() => {
                let d = &solved.dividers[rng.index(solved.dividers.len())];
                if operation == 12 {
                    l.resize_divider(&d.path, d.index, rng.index(601) as f32 - 300.0, area(1400.0, 900.0), MIN, 2.0).unwrap();
                } else {
                    l.equalise(&d.path).unwrap();
                }
            }
            14 => l.activate(id).unwrap(),
            _ => l.focus(pane).unwrap(),
        }
        let (order, live) = invariants(&l);
        panes = order;
        assert_eq!(live, expected, "step {step}");
        let bounds = area(rng.index(2000) as f32, rng.index(1300) as f32);
        l.solve_into(bounds, MIN, rng.index(9) as f32, &mut solved);
        check_coverage(&solved, bounds, 1.0);
        if step % 100 == 0 {
            let json = serde_json::to_vec(&l).unwrap();
            let restored: Layout = serde_json::from_slice(&json).unwrap();
            assert_eq!(l, restored);
        }
    }
}

#[test]
fn single_tab_on_own_strip_keeps_the_pane() {
    let (mut l, pane, t) = one();
    l.split_with_new(pane, Side::Left).unwrap();
    for index in 0..=1 {
        assert_eq!(l.move_tab(t, Destination::Strip { pane, index }), Ok(pane));
        assert_eq!(l.pane(pane).unwrap().active, Some(t));
        assert_eq!(invariants(&l).0.len(), 2);
    }
}

#[test]
fn maximum_depth_is_serializable_and_further_nesting_is_atomic() {
    let (mut l, mut p, _) = one();
    for depth in 0..tree::MAX_DEPTH {
        p = l.split_with_new(p, if depth % 2 == 0 { Side::Right } else { Side::Bottom }).unwrap();
    }
    let before = serde_json::to_vec(&l).unwrap();
    assert_eq!(serde_json::from_slice::<Layout>(&before).unwrap(), l);
    assert_eq!(l.split_with_new(p, Side::Right), Err(LayoutError::TooDeep));
    assert_eq!(serde_json::to_vec(&l).unwrap(), before);
    check_coverage(&l.solve(area(1920.0, 1080.0), MIN, 1.0), area(1920.0, 1080.0), 1.0);
}

#[cfg(not(debug_assertions))]
fn grid() -> Layout {
    let mut l = row(4);
    let columns = l.solve(area(1600.0, 900.0), MIN, 1.0).panes;
    for (index, (mut id, _)) in columns.into_iter().enumerate() {
        for _ in 1..4 {
            id = l.split_with_new(id, Side::Bottom).unwrap();
        }
        l.equalise(&[index]).unwrap();
    }
    l
}

#[cfg(not(debug_assertions))]
#[test]
fn release_solve_sixteen_panes() {
    use std::hint::black_box;
    use std::time::Instant;

    for (name, l) in [("row", row(16)), ("grid", grid())] {
        let bounds = area(2560.0, 1440.0);
        let mut buffer = l.solve(bounds, MIN, 2.0);
        assert_eq!(buffer.panes.len(), 16);
        let mut measure = |reuse: bool| {
            const RUNS: u32 = 20_000;
            let mut samples = [0; 5];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..RUNS {
                    if reuse {
                        l.solve_into(black_box(bounds), MIN, 2.0, &mut buffer);
                        black_box(&buffer);
                    } else {
                        black_box(l.solve(black_box(bounds), MIN, 2.0));
                    }
                }
                *sample = start.elapsed().as_nanos() / u128::from(RUNS);
            }
            samples.sort();
            samples[2]
        };
        let fresh = measure(false);
        let reused = measure(true);
        eprintln!("{name} median ns per solve {fresh}, solve_into {reused}");
        assert!(fresh < 5000 && reused < 5000);
    }
}

#[test]
fn json_restore_repairs_non_finite_weights_and_missing_active() {
    let json = r#"{
        "version": 1,
        "root": {"Split": {
            "axis": "Horizontal",
            "weights": [null, 2.0],
            "children": [
                {"Pane": {"id": 100, "tabs": [{"id": 1, "session": 21}]}},
                {"Pane": {"id": 101, "tabs": [{"id": 2, "session": 22}]}}
            ]
        }},
        "focused": 101
    }"#;
    let state: LayoutState = serde_json::from_str(json).unwrap();
    let l = Layout::restore(state, |session| session == SessionId(21)).unwrap();
    assert_eq!(l.focused(), PaneId(101));
    assert_eq!(l.pane(PaneId(101)).unwrap().active, Some(TabId(2)));
    assert_eq!(l.tab(TabId(1)).unwrap().session, Some(SessionId(21)));
    assert_eq!(l.tab(TabId(2)).unwrap().session, None);
    assert_eq!(widths(&l, area(802.0, 400.0)), [400.0, 400.0]);
    invariants(&l);
}

#[test]
fn scaled_divider_uses_logical_delta_and_snapped_minimum() {
    let mut l = row(2);
    let bounds = area(201.5, 120.0);
    let min = MinSize { w: 99.25, h: 60.0 };
    assert_eq!(l.resize_divider_scaled((&[], 0), 20.0, bounds, min, 1.5, 2.0), Ok(0.5));
    let s = l.solve_scaled(bounds, min, 1.5, 2.0);
    assert_eq!(s.panes[0].1.w, 100.5);
    assert_eq!(s.panes[1].1.w, 99.5);
    check_coverage(&s, bounds, 2.0);
}

#[test]
fn editor_feedback_reset_accounts_for_spanning_and_nested_panes() {
    let mut l = row(4);
    let bounds = area(1206., 802.);
    l.set_weights(&[], &[0.2, 0.1, 0.5, 0.2]).unwrap();
    let before = l.focus_history().to_vec();
    let Node::Split(split) = &mut l.root else { panic!() };
    let children = split.children.split_off(1);
    split.children.push(Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.3, 0.5, 0.2] }));
    split.weights = vec![0.5, 0.5];
    l.equalise_all(bounds, 2.);
    assert_eq!(widths(&l, bounds), vec![300.; 4]);
    assert_eq!(before, l.focus_history());
    let saved = l.clone();
    l.equalise_all(bounds, 2.);
    assert_eq!(saved, l);

    let mut l = row(2);
    let bounds = area(1002., 802.);
    let sides = l.solve(bounds, MIN, 2.).panes;
    for (i, (pane, _)) in sides.into_iter().enumerate() {
        l.split_with_new(pane, Side::Bottom).unwrap();
        l.set_weights(&[i], &[0.2, 0.8]).unwrap();
        l.equalise_all(bounds, 2.);
        let panes = l.solve(bounds, MIN, 2.).panes;
        assert!(panes.iter().all(|(_, r)| r.w == 500.));
        assert_eq!(panes.iter().filter(|(_, r)| r.h == 400.).count(), 2 * (i + 1));
    }
}
