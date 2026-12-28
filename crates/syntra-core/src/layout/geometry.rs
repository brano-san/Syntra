use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.x < self.x + self.w && point.y >= self.y && point.y < self.y + self.h
    }

    fn is_valid(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.w.is_finite() && self.h.is_finite() && self.w >= 0.0 && self.h >= 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MinSize {
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    pub path: Vec<usize>,
    pub index: usize,
    pub axis: Axis,
    pub area: Area,
}

#[derive(Clone, Debug, Default)]
pub struct Solved {
    pub panes: Vec<(PaneId, Area)>,
    pub dividers: Vec<Divider>,
    pub overflow: bool,
    metrics: Vec<Metrics>,
}

impl Solved {
    pub fn area(&self, id: PaneId) -> Option<Area> {
        self.panes.iter().find(|(pane, _)| *pane == id).map(|(_, area)| *area)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Metrics {
    minimum: [f64; 2],
    next: usize,
    span: f64,
}

#[derive(Clone, Copy)]
struct Bounds {
    start: [f64; 2],
    size: [f64; 2],
}

impl Bounds {
    fn logical(self, scale: f64) -> Area {
        let logical = |value: f64| (value / scale).clamp(f32::MIN as f64, f32::MAX as f64) as f32;
        Area { x: logical(self.start[0]), y: logical(self.start[1]), w: logical(self.size[0]), h: logical(self.size[1]) }
    }
}

impl Axis {
    fn dimension(self) -> usize {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
        }
    }
}

struct Solver<'a> {
    out: &'a mut Solved,
    path: [usize; tree::MAX_DEPTH],
    written: usize,
    minimum: [f64; 2],
    divider: f64,
    scale: f64,
}

impl Solver<'_> {
    fn measure(&mut self, node: &Node) -> [f64; 2] {
        let index = self.out.metrics.len();
        self.out.metrics.push(Metrics::default());
        let minimum = match node {
            Node::Pane(_) => self.minimum,
            Node::Split(s) => {
                let d = s.axis.dimension();
                let mut min = [0.0_f64; 2];
                min[d] = self.divider * (s.children.len() - 1) as f64;
                for child in &s.children {
                    let size = self.measure(child);
                    min[d] += size[d];
                    min[1 - d] = min[1 - d].max(size[1 - d]);
                }
                min
            }
        };
        self.out.metrics[index] = Metrics { minimum, next: self.out.metrics.len(), span: 0.0 };
        minimum
    }

    fn distribute(&mut self, split: &Split, parent: usize, length: f64) -> f64 {
        let d = split.axis.dimension();
        let metrics = &mut self.out.metrics;
        let needed = metrics[parent].minimum[d];
        if length < needed {
            let ratio = length / needed;
            let mut child = parent + 1;
            for _ in &split.children {
                metrics[child].span = metrics[child].minimum[d] * ratio;
                child = metrics[child].next;
            }
            return self.divider * ratio;
        }
        let mut available = length - self.divider * (split.children.len() - 1) as f64;
        loop {
            let mut total = 0.0;
            let mut child = parent + 1;
            for &weight in &split.weights {
                if metrics[child].span == 0.0 {
                    total += f64::from(weight);
                }
                child = metrics[child].next;
            }
            if total == 0.0 {
                break;
            }
            let factor = available.max(0.0) / total;
            let mut constrained = false;
            child = parent + 1;
            for &weight in &split.weights {
                let m = &mut metrics[child];
                if m.span == 0.0 && f64::from(weight) * factor < m.minimum[d] {
                    m.span = m.minimum[d];
                    available -= m.span;
                    constrained = true;
                }
                child = m.next;
            }
            if !constrained {
                child = parent + 1;
                for &weight in &split.weights {
                    let m = &mut metrics[child];
                    if m.span == 0.0 {
                        m.span = f64::from(weight) * factor;
                    }
                    child = m.next;
                }
                break;
            }
        }
        self.divider
    }

    fn divider(&mut self, depth: usize, index: usize, axis: Axis, bounds: Bounds) {
        let area = bounds.logical(self.scale);
        let path = &self.path[..depth];
        if let Some(existing) = self.out.dividers.get_mut(self.written) {
            existing.path.clear();
            existing.path.extend_from_slice(path);
            existing.index = index;
            existing.axis = axis;
            existing.area = area;
        } else {
            self.out.dividers.push(Divider { path: path.to_vec(), index, axis, area });
        }
        self.written += 1;
    }

    fn arrange(&mut self, node: &Node, parent: usize, bounds: Bounds, depth: usize) {
        let s = match node {
            Node::Pane(p) => {
                self.out.panes.push((p.id, bounds.logical(self.scale)));
                return;
            }
            Node::Split(s) => s,
        };
        let d = s.axis.dimension();
        let length = bounds.size[d];
        let gap = self.distribute(s, parent, length);
        let mut child = parent + 1;
        let mut cursor = 0.0;
        let mut start = 0.0;
        let mut rect = bounds;
        for (index, node) in s.children.iter().enumerate() {
            let last = index + 1 == s.children.len();
            cursor += self.out.metrics[child].span;
            let end = if last { length } else { cursor.round().min(length) };
            rect.start[d] = bounds.start[d] + start;
            rect.size[d] = end - start;
            self.out.metrics[child].span = rect.size[d];
            self.path[depth] = index;
            self.arrange(node, child, rect, depth + 1);
            child = self.out.metrics[child].next;
            if !last {
                cursor += gap;
                start = cursor.round().min(length);
                rect.start[d] = bounds.start[d] + end;
                rect.size[d] = start - end;
                self.divider(depth, index, s.axis, rect);
            }
        }
    }
}

impl Layout {
    pub fn equalise_all(&mut self, area: Area, divider: f32) {
        fn reset(node: &mut Node, metrics: &[Metrics], index: usize, size: [f64; 2], gap: f64) {
            let Node::Split(split) = node else { return };
            let d = split.axis.dimension();
            let columns = metrics[index].minimum[d];
            let unit = (size[d] + gap) / columns;
            let mut child = index + 1;
            for (weight, node) in split.weights.iter_mut().zip(&mut split.children) {
                let span = metrics[child].minimum[d];
                let mut bounds = size;
                bounds[d] = if unit > gap { unit * span - gap } else { span };
                *weight = bounds[d] as f32;
                reset(node, metrics, child, bounds, gap);
                child = metrics[child].next;
            }
            split.normalise();
        }
        if area.is_valid() && divider.is_finite() && divider >= 0. {
            let mut out = Solved::default();
            let mut solver = Solver { out: &mut out, path: [0; tree::MAX_DEPTH], written: 0, minimum: [1., 1.], divider: 0., scale: 1. };
            solver.measure(&self.root);
            reset(&mut self.root, &out.metrics, 0, [f64::from(area.w.round()), f64::from(area.h.round())], f64::from(divider.round()));
        }
    }

    pub fn solve(&self, area: Area, minimum: MinSize, divider: f32) -> Solved {
        self.solve_scaled(area, minimum, divider, 1.0)
    }

    pub fn solve_scaled(&self, area: Area, minimum: MinSize, divider: f32, scale: f32) -> Solved {
        let mut solved = Solved::default();
        self.solve_into_scaled(area, minimum, divider, scale, &mut solved);
        solved
    }

    pub fn solve_into(&self, area: Area, minimum: MinSize, divider: f32, out: &mut Solved) {
        self.solve_into_scaled(area, minimum, divider, 1.0, out);
    }

    pub fn solve_into_scaled(&self, area: Area, minimum: MinSize, divider: f32, scale: f32, out: &mut Solved) {
        out.panes.clear();
        out.metrics.clear();
        let valid = area.is_valid() && scale.is_finite() && scale > 0.0 && [minimum.w, minimum.h, divider].iter().all(|v| v.is_finite() && *v >= 0.0);
        let scale = if scale.is_finite() && scale > 0.0 { f64::from(scale) } else { 1.0 };
        let scaled = |v: f32| if v.is_finite() { f64::from(v) * scale } else { 0.0 };
        let start = [scaled(area.x).round(), scaled(area.y).round()];
        let size = [(scaled(area.x) + scaled(area.w).max(0.0)).round() - start[0], (scaled(area.y) + scaled(area.h).max(0.0)).round() - start[1]];
        let mut solver = Solver { out, path: [0; tree::MAX_DEPTH], written: 0, minimum: [scaled(minimum.w).max(0.0).ceil(), scaled(minimum.h).max(0.0).ceil()], divider: scaled(divider).max(0.0).round(), scale };
        let needed = solver.measure(&self.root);
        solver.out.overflow = !valid || size[0] < needed[0] || size[1] < needed[1];
        solver.arrange(&self.root, 0, Bounds { start, size }, 0);
        solver.out.dividers.truncate(solver.written);
    }
}

impl Layout {
    pub fn resize_divider(&mut self, path: &[usize], index: usize, delta: f32, area: Area, minimum: MinSize, divider: f32) -> Result<f32, LayoutError> {
        self.resize_divider_scaled((path, index), delta, area, minimum, divider, 1.0)
    }

    pub fn resize_divider_scaled(&mut self, (path, index): (&[usize], usize), delta: f32, area: Area, minimum: MinSize, divider: f32, scale: f32) -> Result<f32, LayoutError> {
        self.adjust_pair((path, index), Some(delta), area, minimum, divider, scale)
    }

    pub fn equalize(&mut self, split: &Divider, area: Area, minimum: MinSize, divider: f32) -> Result<f32, LayoutError> {
        self.adjust_pair((&split.path, split.index), None, area, minimum, divider, 1.)
    }

    fn adjust_pair(&mut self, (path, index): (&[usize], usize), delta: Option<f32>, area: Area, minimum: MinSize, divider: f32, scale: f32) -> Result<f32, LayoutError> {
        if delta.is_some_and(|d| !d.is_finite()) || !scale.is_finite() || scale <= 0.0 || !area.is_valid() || [minimum.w, minimum.h, divider].iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err(LayoutError::InvalidGeometry);
        }
        let solved = self.solve_scaled(area, minimum, divider, scale);
        let s = self.root.split_mut(path)?;
        if index >= s.children.len() - 1 {
            return Err(LayoutError::InvalidIndex(index));
        }
        let mut parent = 0;
        for &slot in path {
            parent += 1;
            for _ in 0..slot {
                parent = solved.metrics[parent].next;
            }
        }
        let d = s.axis.dimension();
        let mut child = parent + 1;
        let mut sizes = smallvec::SmallVec::<[(f64, f64); 16]>::new();
        for _ in &s.children {
            let m = solved.metrics[child];
            if m.span < m.minimum[d] {
                return Ok(0.0);
            }
            sizes.push((m.span, m.minimum[d]));
            child = m.next;
        }
        let delta = delta.unwrap_or_else(|| {
            let (left, min_left) = sizes[index];
            let (right, min_right) = sizes[index + 1];
            ((right - left) * 0.5).round().clamp(min_left - left, right - min_right) as f32
        });
        let mut remaining = f64::from(delta.abs()) * f64::from(scale);
        let mut moved = 0.0;
        let shrink = |(size, min): &mut (f64, f64)| {
            let amount = remaining.min(*size - *min);
            *size -= amount;
            remaining -= amount;
            moved += amount;
        };
        if delta > 0.0 {
            sizes[index + 1..].iter_mut().for_each(shrink);
            sizes[index].0 += moved;
        } else {
            sizes[..=index].iter_mut().rev().for_each(shrink);
            sizes[index + 1].0 += moved;
        }
        if moved > 0.0 {
            let total: f64 = sizes.iter().map(|(size, _)| size).sum();
            for (weight, (size, _)) in s.weights.iter_mut().zip(sizes) {
                *weight = ((size / total) as f32).max(f32::MIN_POSITIVE);
            }
        }
        Ok(((moved / f64::from(scale)) as f32).copysign(delta))
    }

    pub fn move_focus(&mut self, side: Side, solved: &Solved) -> Result<PaneId, LayoutError> {
        let project = |a: Area| match side {
            Side::Left => (-a.x - a.w, -a.x, a.y, a.y + a.h),
            Side::Right => (a.x, a.x + a.w, a.y, a.y + a.h),
            Side::Top => (-a.y - a.h, -a.y, a.x, a.x + a.w),
            Side::Bottom => (a.y, a.y + a.h, a.x, a.x + a.w),
        };
        let (_, edge, lo, hi) = project(solved.area(self.focused).ok_or(LayoutError::InvalidGeometry)?);
        let mut best = None;
        for &(id, area) in &solved.panes {
            let (start, _, a, b) = project(area);
            if id == self.focused || start + 0.001 < edge || area.w <= 0.0 || area.h <= 0.0 || self.pane(id).is_err() {
                continue;
            }
            let overlap = hi.min(b) - lo.max(a);
            let distance = (start - edge).hypot(overlap.min(0.0));
            let rank = (overlap <= 0.0, distance, (a + b - lo - hi).abs());
            if best.is_none_or(|(score, _)| rank < score) {
                best = Some((rank, id));
            }
        }
        let (_, id) = best.ok_or(LayoutError::NoNeighbour)?;
        self.focus(id)?;
        Ok(id)
    }
}
