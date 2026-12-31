use super::*;
use syntra_gfx::render::Instance;
use syntra_gfx::texture::TextureId;

const OPEN: f32 = 0.225;
const EQUALIZE: f32 = 0.250;
const CLOSE: f32 = 0.185;
const FADE: f32 = 0.135;
const MAX_CAPTURE: usize = 32768;

#[derive(Clone, Copy)]
struct Edge {
    axis: Axis,
    depth: usize,
}

#[derive(Clone, Copy)]
struct Sample {
    area: Area,
    alpha: f32,
}

struct Pane {
    id: PaneId,
    start: Sample,
    shown: Sample,
    end: Area,
    draw: Range<usize>,
}

struct Exit {
    id: PaneId,
    source: Area,
    initial_alpha: f32,
    start: Sample,
    shown: Sample,
    end: Area,
    instances: Vec<Instance>,
    textures: Vec<(u64, TextureId)>,
}

#[derive(Default)]
pub(super) struct SplitMotion {
    panes: Vec<Pane>,
    edges: Vec<Edge>,
    space: Area,
    exits: Vec<Exit>,
    clock: Option<(Instant, bool)>,
    pub(super) manual: bool,
    pub(super) moved: bool,
    pub(super) resizing_column: bool,
    equalizing: bool,
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn bounds(a: Area, b: Area) -> Area {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Area { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

fn map(a: Area, from: Area, to: Area) -> Area {
    let x = |v| to.x + (v - from.x) * to.w / from.w.max(1.);
    let y = |v| to.y + (v - from.y) * to.h / from.h.max(1.);
    Area { x: x(a.x), y: y(a.y), w: x(a.x + a.w) - x(a.x), h: y(a.y + a.h) - y(a.y) }
}

fn sample(start: Sample, end: Area, alpha: f32, t: f32, fade: f32) -> Sample {
    let a = start.area;
    let x = mix(a.x, end.x, t).round();
    let y = mix(a.y, end.y, t).round();
    let w = (mix(a.x + a.w, end.x + end.w, t).round() - x).max(0.);
    let h = (mix(a.y + a.h, end.y + end.h, t).round() - y).max(0.);
    Sample { area: Area { x, y, w, h }, alpha: mix(start.alpha, alpha, fade) }
}

fn projection(panes: &[(PaneId, Area)], edges: &[Edge], index: usize, other: &[(PaneId, Area)]) -> Area {
    let mut lo = index;
    let mut hi = index + 1;
    let area = panes[index].1;
    loop {
        let left = lo.checked_sub(1).and_then(|i| edges.get(i));
        let right = edges.get(hi - 1);
        let Some(edge) = left.into_iter().chain(right).max_by_key(|e| e.depth) else { return area };
        while lo > 0 && edges[lo - 1].depth >= edge.depth {
            lo -= 1;
        }
        while hi < panes.len() && edges[hi - 1].depth >= edge.depth {
            hi += 1;
        }
        let original = panes[lo..hi].iter().map(|p| p.1).reduce(bounds).unwrap_or(area);
        let mut before = None;
        let mut after = None;
        for (i, (id, _)) in panes[lo..hi].iter().enumerate() {
            if let Some((_, a)) = other.iter().find(|p| p.0 == *id) {
                let side = if i + lo < index { &mut before } else { &mut after };
                *side = Some(side.map_or(*a, |b| bounds(b, *a)));
            }
        }
        let Some(space) = before.into_iter().chain(after).reduce(bounds) else { continue };
        let mut collapsed = map(area, original, space);
        match edge.axis {
            Axis::Horizontal => {
                collapsed.x = before.map_or(space.x, |a| a.x + a.w);
                collapsed.w = 0.;
            }
            Axis::Vertical => {
                collapsed.y = before.map_or(space.y, |a| a.y + a.h);
                collapsed.h = 0.;
            }
        }
        return collapsed;
    }
}

impl SplitMotion {
    pub(super) fn capture<B: TextBackend>(&mut self, gfx: &Gfx<B>, layout: &Layout, zoomed: Option<PaneId>) {
        if gfx.atlas_reset || gfx.dl.instances.is_empty() {
            self.exits.clear();
            for pane in &mut self.panes {
                pane.draw = 0..0;
            }
            return;
        }
        if zoomed.is_none() && self.panes.len() == 1 && layout.focused() == self.panes[0].id {
            return;
        }
        let mut remaining = MAX_CAPTURE.saturating_sub(self.exits.iter().map(|e| e.instances.len()).sum());
        for p in &self.panes {
            if zoomed.map_or_else(|| layout.pane(p.id).is_ok(), |id| id == p.id) {
                continue;
            }
            let Some(batch) = gfx.dl.instances.get(p.draw.clone()) else { continue };
            let source = p.shown.area;
            if source.w < 1. || source.h < 1. {
                continue;
            }
            let count = batch.len().min(remaining);
            remaining -= count;
            if count == 0 {
                continue;
            }
            let instances = batch[..count].to_vec();
            let textures = gfx.textures.visible_keys().filter_map(|key| gfx.textures.get(key).map(|id| (key, id))).filter(|(_, id)| instances.iter().any(|i| i.texture_id() == Some(*id))).collect();
            self.exits.push(Exit { id: p.id, initial_alpha: p.shown.alpha, source, start: p.shown, shown: p.shown, end: source, instances, textures });
        }
    }

    fn reset(&mut self, solved: &Solved) {
        self.clock = None;
        self.exits.clear();
        self.panes.clear();
        self.panes.extend(solved.panes.iter().map(|&(id, end)| {
            let shown = Sample { area: end, alpha: 1. };
            Pane { id, start: shown, shown, end, draw: 0..0 }
        }));
        self.edges.clear();
        self.edges.extend(solved.dividers.iter().map(|d| Edge { axis: d.axis, depth: d.path.len() }));
    }

    fn redirect(&mut self, solved: &Solved, now: Instant) {
        self.equalizing = self.panes.len() == solved.panes.len() && self.panes.iter().zip(&solved.panes).all(|(p, s)| p.id == s.0);
        let previous: Vec<_> = self.panes.iter().map(|p| (p.id, p.shown.area)).collect();
        let edges: Vec<_> = solved.dividers.iter().map(|d| Edge { axis: d.axis, depth: d.path.len() }).collect();
        let closing = solved.panes.len() < self.panes.len();
        for e in &mut self.exits {
            e.start = e.shown;
            if let Some(i) = previous.iter().position(|p| p.0 == e.id) {
                e.end = projection(&previous, &self.edges, i, &solved.panes);
            }
        }
        let panes = solved
            .panes
            .iter()
            .enumerate()
            .map(|(i, &(id, end))| {
                let start = self.panes.iter().find(|p| p.id == id).map(|p| p.shown).or_else(|| self.exits.iter().find(|e| e.id == id).map(|e| e.shown)).unwrap_or_else(|| Sample { area: projection(&solved.panes, &edges, i, &previous), alpha: 0. });
                Pane { id, start, shown: start, end, draw: 0..0 }
            })
            .collect();
        self.exits.retain(|e| solved.area(e.id).is_none() && e.shown.alpha > 0. && e.shown.area.w > 0. && e.shown.area.h > 0.);
        self.edges = edges;
        self.panes = panes;
        self.clock = Some((now, closing));
    }

    pub(super) fn advance(&mut self, solved: &mut Solved, space: Area, now: Instant, animate: bool) -> bool {
        self.moved = self.clock.is_some();
        let resized = self.space != space;
        let same = self.panes.len() == solved.panes.len() && self.panes.iter().zip(&solved.panes).all(|(p, s)| p.id == s.0);
        let changed = !same || self.panes.iter().zip(&solved.panes).any(|(p, s)| p.end != s.1);
        let manual = std::mem::take(&mut self.manual);
        if self.panes.is_empty() || manual || !animate || solved.overflow && solved.panes.iter().any(|p| p.1.w < 1. || p.1.h < 1.) {
            if changed || self.clock.is_some() || !self.exits.is_empty() {
                self.reset(solved);
            }
        } else if resized && same && self.clock.is_none() {
            self.reset(solved);
        } else {
            if resized {
                for p in &mut self.panes {
                    p.start.area = map(p.start.area, self.space, space);
                    p.shown.area = map(p.shown.area, self.space, space);
                }
                for e in &mut self.exits {
                    e.start.area = map(e.start.area, self.space, space);
                    e.shown.area = map(e.shown.area, self.space, space);
                    e.end = map(e.end, self.space, space);
                }
            }
            if !same || changed && !resized {
                self.redirect(solved, now);
            }
        }
        self.space = space;
        let Some((since, closing)) = self.clock else { return false };
        self.moved = true;
        let elapsed = now.saturating_duration_since(since).as_secs_f32();
        let x = elapsed
            / if closing {
                CLOSE
            } else if self.equalizing {
                EQUALIZE
            } else {
                OPEN
            };
        if x >= 1. {
            self.reset(solved);
            return false;
        }
        let t = if !closing {
            1. - (1. - x).powi(3)
        } else if x < 0.5 {
            4. * x.powi(3)
        } else {
            1. - 4. * (1. - x).powi(3)
        };
        let fade = (elapsed / FADE).min(1.);
        for (p, s) in self.panes.iter_mut().zip(&mut solved.panes) {
            p.end = s.1;
            p.shown = sample(p.start, p.end, 1., t, 1. - (1. - fade).powi(2));
            s.1 = p.shown.area;
            p.draw = 0..0;
        }
        for e in &mut self.exits {
            e.shown = sample(e.start, e.end, 0., t, fade * fade);
        }
        for (i, d) in solved.dividers.iter_mut().enumerate() {
            let left = solved.panes[i].1;
            let right = solved.panes[i + 1].1;
            let depth = d.path.len();
            let first = self.edges[..i].iter().rposition(|e| e.depth < depth).map_or(0, |j| j + 1);
            let last = self.edges[i + 1..].iter().position(|e| e.depth < depth).map_or(self.panes.len() - 1, |j| i + 1 + j);
            let parent = bounds(solved.panes[first].1, solved.panes[last].1);
            match d.axis {
                Axis::Horizontal => d.area = Area { x: left.x + left.w, y: parent.y, w: (right.x - left.x - left.w).clamp(0., d.area.w), h: parent.h },
                Axis::Vertical => d.area = Area { x: parent.x, y: left.y + left.h, w: parent.w, h: (right.y - left.y - left.h).clamp(0., d.area.h) },
            }
        }
        true
    }

    pub(super) fn entering(&self, index: usize) -> bool {
        self.panes[index].start.alpha < 1.
    }

    pub(super) fn pane(&mut self, index: usize) -> (Area, f32) {
        let p = &self.panes[index];
        self.resizing_column = self.clock.is_some() && p.start.area.w != p.end.w;
        (p.end, p.shown.alpha)
    }

    pub(super) fn record(&mut self, index: usize, draw: Range<usize>) {
        self.panes[index].draw = draw;
        self.resizing_column = false;
    }

    pub(super) fn exits<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, chat: Color) {
        if ui.gfx.atlas_reset {
            self.exits.clear();
            return;
        }
        for e in &mut self.exits {
            let a = rect(e.shown.area);
            if a.w < 1. || a.h < 1. {
                continue;
            }
            let pool = &mut ui.gfx.textures;
            let dl = &mut ui.gfx.dl;
            dl.rect(Rect::new(a.x, a.y + 34. * ui.scale, a.w, (a.h - 34. * ui.scale).max(0.)), chat);
            e.textures.retain(|&(key, id)| pool.get(key) == Some(id) && pool.touch(key) == Some(id));
            let first = dl.instances.len();
            dl.instances.extend(e.instances.iter().filter(|i| i.texture_id().is_none_or(|id| e.textures.iter().any(|p| p.1 == id))));
            dl.shift(first, (a.x - e.source.x).round(), (a.y - e.source.y).round());
            dl.confine(first, a);
            dl.fade(first, if e.initial_alpha > 0. { e.shown.alpha / e.initial_alpha } else { 0. });
            let k = ui.scale.round().max(1.);
            let mut line = a;
            if e.end.w == 0. {
                if e.end.x <= e.start.area.x {
                    line.x = a.right() - k;
                }
                line.w = k;
            } else {
                if e.end.y <= e.start.area.y {
                    line.y = a.bottom() - k;
                }
                line.h = k;
            }
            dl.rect(line, ui.palette.border);
        }
    }
}

#[cfg(test)]
mod tests;
