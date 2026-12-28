use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairTarget {
    pub left: PaneId,
    pub right: PaneId,
    pub above: bool,
}

impl Solved {
    pub fn pair_target(&self, p: Point, scale: f32, previous: Option<PairTarget>) -> Option<PairTarget> {
        if self.overflow || !p.is_finite() || !scale.is_finite() || scale <= 0. {
            return None;
        }
        let mut best = None;
        for divider in self.dividers.iter().filter(|d| d.axis == Axis::Horizontal) {
            let r = divider.area;
            let distance = (p.x - r.x - r.w * 0.5).abs();
            if distance > 20. * scale || p.y < r.y || p.y >= r.y + r.h {
                continue;
            }
            let Some(&(left, a)) = self.panes.iter().find(|(_, a)| a.contains(Point { x: r.x - 0.5, ..p })) else { continue };
            let Some(&(right, b)) = self.panes.iter().find(|(_, b)| b.contains(Point { x: r.x + r.w + 0.5, ..p })) else { continue };
            let y = a.y.max(b.y);
            let bottom = (a.y + a.h).min(b.y + b.h);
            let height = bottom - y;
            let offset = (p.y - y).min(bottom - p.y);
            let target = PairTarget { left, right, above: p.y < y + height * 0.5 };
            let extra = if previous == Some(target) { 4. * scale } else { 0. };
            let band = (height * 0.15).clamp(40. * scale, 88. * scale).min(height * 0.32);
            if distance <= 16. * scale + extra && offset <= band + extra {
                let score = (distance, offset, height, a.w + b.w, left, right);
                if best.is_none_or(|(old, _)| score < old) {
                    best = Some((score, target))
                }
            }
        }
        best.map(|(_, target)| target)
    }
}

fn split(axis: Axis, children: Vec<Node>) -> Node {
    Node::Split(Split { axis, weights: vec![1.; children.len()], children })
}

fn span(a: Area, axis: Axis) -> (f32, f32) {
    match axis {
        Axis::Horizontal => (a.x, a.x + a.w),
        Axis::Vertical => (a.y, a.y + a.h),
    }
}

fn reconstruct(mut tiles: Vec<(Area, Node)>, depth: usize) -> Result<Node, LayoutError> {
    if depth > tree::MAX_DEPTH {
        return Err(LayoutError::TooDeep);
    }
    if tiles.len() == 1 {
        return tiles.pop().map(|(_, node)| node).ok_or(LayoutError::InvalidGeometry);
    }
    for axis in [Axis::Horizontal, Axis::Vertical] {
        tiles.sort_by(|(a, _), (b, _)| span(*a, axis).0.total_cmp(&span(*b, axis).0));
        let mut end = f32::NEG_INFINITY;
        let mut cuts = Vec::new();
        for (i, (area, _)) in tiles.iter().enumerate() {
            let (start, finish) = span(*area, axis);
            if i != 0 && start >= end {
                cuts.push(i)
            }
            end = end.max(finish);
        }
        if cuts.is_empty() {
            continue;
        }
        let mut children = Vec::with_capacity(cuts.len() + 1);
        for at in cuts.into_iter().rev() {
            children.push(reconstruct(tiles.split_off(at), depth + 1)?);
        }
        children.push(reconstruct(tiles, depth + 1)?);
        children.reverse();
        return Ok(split(axis, children));
    }
    Err(LayoutError::InvalidGeometry)
}

impl Node {
    fn collect_around(self, pair: PairTarget, areas: &Solved, tiles: &mut Vec<(Area, Node)>) -> Result<(), LayoutError> {
        match self {
            Self::Pane(p) if p.id != pair.left && p.id != pair.right => tiles.push((areas.area(p.id).ok_or(LayoutError::UnknownPane(p.id))?, Self::Pane(p))),
            Self::Pane(_) => {}
            Self::Split(s) => {
                for n in s.children {
                    n.collect_around(pair, areas, tiles)?
                }
            }
        }
        Ok(())
    }

    fn regroup(&mut self, pair: PairTarget, areas: &Solved, tile: (Area, Node)) -> Result<(), LayoutError> {
        let Self::Split(s) = self else { return Err(LayoutError::InvalidPath) };
        let child = |id| s.children.iter().position(|n| n.find(&|p| p.id == id).is_some()).ok_or(LayoutError::UnknownPane(id));
        let (i, j) = (child(pair.left)?, child(pair.right)?);
        if i == j {
            return s.children[i].regroup(pair, areas, tile);
        }
        if j != i + 1 || s.axis != Axis::Horizontal {
            return Err(LayoutError::InvalidGeometry);
        }
        let mut tiles = vec![tile];
        for n in s.children.drain(i..=j) {
            n.collect_around(pair, areas, &mut tiles)?
        }
        s.children.insert(i, reconstruct(tiles, 0)?);
        s.weights.remove(j);
        Ok(())
    }

    fn fit_areas(&mut self, areas: &Solved) -> Result<Area, LayoutError> {
        match self {
            Self::Pane(p) => areas.area(p.id).ok_or(LayoutError::UnknownPane(p.id)),
            Self::Split(s) => {
                let mut bounds = Area::default();
                for (i, (node, weight)) in s.children.iter_mut().zip(&mut s.weights).enumerate() {
                    let child = node.fit_areas(areas)?;
                    if i == 0 {
                        bounds = child
                    }
                    bounds.w = child.x + child.w - bounds.x;
                    bounds.h = child.y + child.h - bounds.y;
                    *weight = match s.axis {
                        Axis::Horizontal => child.w,
                        Axis::Vertical => child.h,
                    };
                }
                s.normalise();
                Ok(bounds)
            }
        }
    }
}

impl Layout {
    pub fn propose_pair(&self, source: Source, target: PairTarget, space: Area, min: MinSize, divider: f32) -> Result<(Layout, TabId, Area), LayoutError> {
        let mut next = self.clone();
        let tab = match source {
            Source::New => {
                let mut id = TabId::fresh();
                while next.tab(id).is_ok() || next.closed.iter().any(|entry| entry.tab.id == id) {
                    id = TabId::fresh()
                }
                Tab { id, session: None, pinned: false }
            }
            Source::Existing(id) => {
                let (pane, index) = next.locate(id)?;
                let tab = next.pane_mut(pane)?.remove(index);
                next.collapse_empty(pane);
                tab
            }
        };
        let mut areas = next.solve(space, min, divider);
        let mut a = areas.area(target.left).ok_or(LayoutError::UnknownPane(target.left))?;
        let mut b = areas.area(target.right).ok_or(LayoutError::UnknownPane(target.right))?;
        let gap = divider.round();
        if areas.overflow || target.left == target.right || a.y != b.y || a.h != b.h || a.x + a.w + gap != b.x || a.h < 2. * min.h.ceil() + gap {
            return Err(LayoutError::InvalidGeometry);
        }
        let combined = Area { w: b.x + b.w - a.x, ..a };
        let first = ((a.h - gap) * 0.5).round();
        let second = a.h - gap - first;
        let mut bounds = combined;
        if target.above {
            bounds.h = first;
            a.y += first + gap;
            b.y = a.y;
            a.h = second;
        } else {
            bounds.y += first + gap;
            bounds.h = second;
            a.h = first;
        }
        b.h = a.h;
        let mut id = PaneId::fresh();
        while self.pane(id).is_ok() || next.closed.iter().any(|entry| entry.pane == id) {
            id = PaneId::fresh()
        }
        let row = split(Axis::Horizontal, vec![Node::Pane(next.pane(target.left)?.clone()), Node::Pane(next.pane(target.right)?.clone())]);
        let pane = Node::Pane(Pane { id, active: Some(tab.id), tabs: vec![tab] });
        let group = split(Axis::Vertical, if target.above { vec![pane, row] } else { vec![row, pane] });
        next.root.regroup(target, &areas, (combined, group))?;
        next.root.compact();
        if next.root.depth() > tree::MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        for (key, value) in &mut areas.panes {
            if *key == target.left {
                *value = a
            }
            if *key == target.right {
                *value = b
            }
        }
        areas.panes.push((id, bounds));
        next.root.fit_areas(&areas)?;
        let check = next.solve(space, min, divider);
        if check.overflow || areas.panes.iter().any(|&(key, area)| check.area(key) != Some(area)) {
            return Err(LayoutError::InvalidGeometry);
        }
        next.focus(id)?;
        Ok((next, tab.id, bounds))
    }
}
