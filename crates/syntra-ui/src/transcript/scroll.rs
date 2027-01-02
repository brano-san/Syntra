use super::*;
use crate::scroll::{Feel, Glide, Wheel};
use input::Drag;
use scene::Bar;
use syntra_gfx::diagnostics;

#[derive(Default)]
pub(super) struct Controller {
    pub top: f64,
    pub max: f64,
    pub glide: Glide,
    pub middle_tick: bool,
    pub(super) pan: Option<(Bar, Glide)>,
    pub last_tick: Option<Instant>,
    pub pinned: bool,
    pub end_visible_from: f64,
    pub returned_to_end: bool,
    pub end_visible: bool,
    dirty: HashSet<u32>,
    pub(super) painted_top: f64,
    area: Rect,
    scale: f32,
    pub sequence: u64,
    revision: u64,
    pub direction: f64,
    pub settling: Option<(Rect, Instant)>,
    pub local: Option<(BlockId, f64)>,
}

impl Controller {
    pub fn invalidate(&mut self, block: BlockId) {
        self.dirty.insert(block.0);
    }

    pub fn refresh(&mut self, heights: &mut heights::Heights, doc: &Document, rebuild: bool) {
        if rebuild {
            self.dirty = HashSet::new();
            self.revision = self.revision.wrapping_add(1);
        } else {
            for id in self.dirty.drain() {
                heights.invalidate(id as usize, doc.metas())
            }
            if self.dirty.capacity() > 4096 {
                self.dirty = HashSet::new();
            }
        }
    }

    pub fn halt(&mut self) {
        self.glide.stop();
        self.pan = None;
    }

    pub fn clear_layout(&mut self) {
        self.halt();
        self.direction = 0.;
        self.last_tick = None;
        self.end_visible_from = self.max;
        self.end_visible = false;
        self.returned_to_end = false;
        self.dirty = HashSet::new();
        self.settling = None;
        self.scale = 0.;
    }

    pub fn bytes(&self) -> usize {
        self.dirty.capacity() * 8
    }
}

#[derive(Clone, Copy)]
pub(super) struct Input {
    source: &'static str,
    reason: &'static str,
    delta: f64,
    units: &'static str,
}

impl Input {
    pub fn new(source: &'static str, reason: &'static str, delta: f64) -> Self {
        Self { source, reason, delta, units: "logical_px" }
    }
}

#[derive(Clone, Copy)]
pub(super) struct BarDrag {
    bar: Bar,
    grab: f32,
    pointer: f32,
    pivot: Option<(f64, f64)>,
}

impl BarDrag {
    fn travel(self) -> f32 {
        if self.bar.horizontal {
            self.bar.area.w - self.bar.thumb.w
        } else {
            self.bar.area.h - self.bar.thumb.h
        }
    }

    fn fraction(self) -> f64 {
        let start = if self.bar.horizontal { self.bar.area.x } else { self.bar.area.y };
        let travel = self.travel();
        if travel > 0. {
            ((self.pointer as f64 - start as f64 - self.grab as f64) / travel as f64).clamp(0., 1.)
        } else {
            0.
        }
    }

    fn target(self, fraction: f64, max: f64) -> f64 {
        match self.pivot {
            Some((at, y)) if fraction < at => y * fraction / at,
            Some((at, y)) if fraction > at => y + (max - y) * (fraction - at) / (1. - at),
            Some((_, y)) => y,
            None => fraction * max,
        }
    }

    fn thumb(self, area: Rect, mut thumb: Rect) -> Rect {
        let f = self.fraction() as f32;
        if self.bar.horizontal {
            thumb.w = self.bar.thumb.w.min(area.w);
            thumb.x = area.x + (area.w - thumb.w) * f;
        } else {
            thumb.h = self.bar.thumb.h.min(area.h);
            thumb.y = area.y + (area.h - thumb.h) * f;
        }
        thumb
    }
}

impl TranscriptView {
    pub(crate) fn autoscroll_area(&self) -> Option<Rect> {
        (self.heights.len() != 0 && self.scroll.max > 0.).then_some(self.scroll.area)
    }

    pub(crate) fn can_autoscroll(&self, velocity: f64) -> bool {
        if velocity < 0. {
            self.scroll.top > 0.
        } else {
            velocity > 0. && (self.scroll.top < self.scroll.max || !matches!(self.state.scroll, Scroll::Follow))
        }
    }

    pub(crate) fn autoscroll_by(&mut self, delta: f64) {
        self.scroll.middle_tick = true;
        self.seek(self.scroll.top + delta, delta > 0., Input::new("middle", "tick.middle", delta))
    }

    fn captured_bar(&self) -> Option<BarDrag> {
        match self.interact.drag {
            Some(Drag::Bar(drag)) => Some(drag),
            _ => None,
        }
    }

    fn main_bar(&self) -> Bar {
        let Controller { top, max, area, scale, .. } = self.scroll;
        let thumb = scene::thumb(area, false, top * scale as f64, max * scale as f64, scale);
        let thumb = self.captured_bar().filter(|drag| drag.bar.region.is_none()).map_or(thumb, |drag| drag.thumb(area, thumb));
        Bar { area, thumb, region: None, horizontal: false, max, position: top }
    }

    fn record(&self, input: Input, old: f64, requested: f64, applied: f64, nested: Option<Bar>) {
        diagnostics::scroll(self.id, self.session.0, || {
            let bar = nested.unwrap_or_else(|| self.main_bar());
            let bounds = |r: Rect| [r.x, r.y, r.w, r.h];
            let (anchor_block, anchor_byte, anchor_offset) = match self.state.scroll {
                Scroll::Reading { at, offset } => (Some(at.block.0), at.byte, offset),
                Scroll::Follow => (None, 0, 0.),
            };
            let document = self.heights.top(self.heights.len());
            let measured = self.heights.measured_height();
            let viewport = self.scroll.area.h as f64 / self.scroll.scale.max(0.01) as f64;
            let correction = match input.reason {
                "wheel.queue" => 0.,
                _ if input.source == "layout" => applied - old,
                _ => applied - requested,
            };
            let direction = if input.source == "layout" { self.scroll.direction } else { requested - old };
            diagnostics::Scroll {
                sequence: self.scroll.sequence,
                source: input.source,
                reason: input.reason,
                delta: input.delta,
                units: input.units,
                captured: self.interact.drag.is_some(),
                grab: self.captured_bar().map_or(0., |drag| drag.grab),
                track: bounds(bar.area),
                thumb: bounds(bar.thumb),
                horizontal: bar.horizontal,
                nested: bar.region.is_some(),
                old,
                requested,
                applied,
                viewport,
                document,
                estimated: (document - measured).max(0.),
                measured,
                anchor_block,
                anchor_byte,
                anchor_offset,
                follow: matches!(self.state.scroll, Scroll::Follow),
                revision: (self.scroll.revision << 32) | (self.heights.revision & u32::MAX as u64),
                reversal: (applied - old).abs() > 0.01 && direction * (applied - old) < 0.,
                reset: applied < 1. && old > viewport && (requested > 1. || input.source == "layout"),
                large_correction: correction.abs() > viewport.max(1.) * 0.5,
            }
        });
    }

    pub(super) fn commit(&mut self, anchor: Scroll, requested: f64, input: Input) {
        let old = self.scroll.top;
        let applied = requested.clamp(0., self.scroll.max);
        self.state.scroll = anchor;
        self.scroll.top = applied;
        if input.source != "layout" {
            self.scroll.direction = requested - old;
            self.scroll.end_visible = false;
            self.scroll.returned_to_end = false;
            self.scroll.settling = None;
            self.scroll.local = match anchor {
                Scroll::Reading { at, .. } if (at.block.0 as usize) < self.heights.len() => Some((at.block, applied - self.heights.top(at.block.0 as usize))),
                _ => None,
            };
            self.idle = None;
        }
        self.record(input, old, requested, applied, None);
    }

    pub(super) fn layout_position(&mut self, area: Rect, screen: f64, block: BlockId, local: f64) {
        let mut max = (self.heights.top(self.heights.len()) - screen).max(0.);
        let wanted = match self.state.scroll {
            Scroll::Follow => max,
            Scroll::Reading { .. } => self.heights.top(block.0 as usize) + local,
        };
        if self.scroll.pinned {
            max = max.max(wanted)
        }
        let changed = self.scroll.max != max || self.scroll.area != area || self.scroll.scale != self.metrics[1];
        self.scroll.area = area;
        self.scroll.scale = self.metrics[1];
        self.scroll.max = max;
        self.scroll.local = Some((block, local));
        if changed || wanted.clamp(0., max) != self.scroll.top {
            if let Some(Drag::Bar(drag)) = &mut self.interact.drag {
                if drag.bar.region.is_none() {
                    drag.bar.area = area;
                }
            }
            let reason = match self.state.scroll {
                Scroll::Follow => "arrange.follow",
                _ if self.scroll.pinned => "arrange.pin",
                _ if self.captured_bar().is_some() => "arrange.drag",
                _ => "arrange.anchor",
            };
            self.commit(self.state.scroll, wanted, Input::new("layout", reason, wanted - self.scroll.top));
            if let Some(Drag::Bar(drag)) = &mut self.interact.drag {
                if drag.bar.region.is_none() {
                    drag.pivot = Some((drag.fraction(), self.scroll.top));
                }
            }
        }
        let scale = f64::from(self.scroll.scale.max(0.01));
        self.scroll.painted_top = (self.scroll.top * scale).round() / scale;
        self.scroll.direction = 0.;
    }

    pub(super) fn reading(&self, top: f64) -> Scroll {
        let i = self.heights.at(top);
        let block = BlockId(i as u32);
        let scale = self.scroll.scale.max(0.01) as f64;
        let y = self.scroll.area.y as f64 + (top - self.scroll.painted_top) * scale;
        let fallback = Scroll::Reading { at: first(block), offset: top - self.heights.top(i) };
        if self.interact.expanded_content.as_ref().is_some_and(|layout| layout.kind == ContentType::Table) || top == 0. || y < self.scroll.area.y as f64 - 1. || y >= self.scroll.area.bottom() as f64 {
            return fallback;
        }
        for hit in &self.interact.hits {
            if let Action::Expand(Expanded { block: id, operation: Some(index), .. }) = hit.action {
                if id == block && hit.rect.y as f64 <= y && y < hit.rect.bottom() as f64 {
                    let at = pos(block, operation(index, OperationField::Title, 0), 0);
                    if !self.interact.texts.iter().any(|text| text.block == block && text.leaf == at.leaf) {
                        return Scroll::Reading { at, offset: (y - hit.rect.y as f64) / scale };
                    }
                }
            }
        }
        let distance = |t: &TextHit| (y - t.rect.bottom() as f64).max(t.rect.y as f64 - y).max(0.);
        let nested =
            |t: &TextHit| self.interact.bars.iter().any(|b| !b.horizontal && b.region.is_some_and(|(id, leaf, _)| id == t.block && leaf == t.leaf) && b.area.x < t.clip.right() && b.area.y < t.clip.bottom() && t.clip.x < b.area.right() && t.clip.y < b.area.bottom());
        let missing = self.interact.missing.iter().any(|(_, id)| *id == block);
        let candidate = |t: &&TextHit| {
            let visible = if missing { t.block > block && t.rect.y < self.scroll.area.bottom() && t.rect.y.max(t.clip.y) < t.rect.bottom().min(t.clip.bottom()) } else { t.block == block };
            visible && t.laid.rich.origin().is_some() && t.laid.layout.is_complete() && !nested(t)
        };
        let Some(t) = self.interact.texts.iter().filter(candidate).min_by(|a, b| distance(a).total_cmp(&distance(b))) else {
            return fallback;
        };
        let rich = &t.laid.rich;
        let layout = &t.laid.layout;
        let local = (y - t.rect.y as f64).clamp(0., t.rect.h as f64) as f32;
        let (byte, _) = layout.hit(&rich.text, 0., local);
        let Some(row) = layout.lines().get(layout.row_of(byte)) else { return fallback };
        let source = rich.source(row.range.start, false);
        if rich.visible(source) != row.range.start {
            return fallback;
        }
        let mut at = pos(t.block, t.leaf, source as u64);
        at.after = at == first(t.block);
        let offset = (top - self.heights.top(t.block.0 as usize)) - (t.local_y + layout.caret(row.range.start, false).y) as f64 / scale;
        Scroll::Reading { at, offset }
    }

    pub(super) fn refine_anchor(&mut self) {
        if self.scroll.pinned || !matches!(self.state.scroll, Scroll::Reading { at, offset } if at == first(at.block) && offset > 0.) {
            return;
        }
        let anchor = self.reading(self.scroll.top);
        if let Scroll::Reading { at, .. } = anchor {
            if at != first(at.block) {
                self.commit(anchor, self.scroll.top, Input::new("layout", "arrange.refine", 0.))
            }
        }
    }

    pub(super) fn seek(&mut self, requested: f64, follow: bool, input: Input) {
        if self.heights.len() == 0 || !requested.is_finite() {
            return;
        }
        self.scroll.pinned = false;
        let anchor = if follow && requested >= self.scroll.max - 0.01 {
            self.scroll.glide.stop();
            self.state.read_until = self.count.checked_sub(1).map(|i| BlockId(i as u32));
            Scroll::Follow
        } else {
            self.reading(requested.clamp(0., self.scroll.max))
        };
        self.commit(anchor, requested, input);
        self.scroll.returned_to_end = follow && requested >= self.scroll.end_visible_from && requested < self.scroll.max;
    }

    pub(crate) fn follow_on_submit(&mut self) {
        if (self.following() || self.scroll.returned_to_end) && self.scroll.glide.rest() >= 0. && !matches!(self.state.scroll, Scroll::Follow) {
            self.jump_to_latest();
        }
    }

    pub fn jump_to_latest(&mut self) {
        self.scroll.halt();
        self.scroll.pinned = false;
        self.state.read_until = self.count.checked_sub(1).map(|i| BlockId(i as u32));
        self.commit(Scroll::Follow, self.scroll.max, Input::new("action", "jump_to_latest", self.scroll.max - self.scroll.top))
    }

    pub fn reveal(&mut self, block: BlockId) {
        self.scroll.halt();
        self.scroll.pinned = false;
        let target = self.heights.top(block.0 as usize);
        self.commit(Scroll::Reading { at: first(block), offset: 0. }, target, Input::new("action", "reveal", target - self.scroll.top))
    }

    pub(super) fn pin_header(&mut self, block: BlockId) {
        self.scroll.halt();
        self.scroll.pinned = true;
        let anchor = Scroll::Reading { at: first(block), offset: self.scroll.top - self.heights.top(block.0 as usize) };
        self.commit(anchor, self.scroll.top, Input::new("action", "pin_header", 0.))
    }

    pub(super) fn begin_bar(&mut self, bar: Bar, x: f32, y: f32) {
        let (pointer, start, size) = if bar.horizontal { (x, bar.thumb.x, bar.thumb.w) } else { (y, bar.thumb.y, bar.thumb.h) };
        let inside = (start..start + size).contains(&pointer);
        let grab = if inside { pointer - start } else { size / 2. };
        let mut drag = BarDrag { bar, grab, pointer, pivot: None };
        if drag.travel() <= 0. || bar.max <= 0. {
            return;
        }
        if inside && bar.region.is_none() {
            drag.pivot = Some((drag.fraction(), self.scroll.top));
        }
        self.scroll.settling = None;
        self.interact.drag = Some(Drag::Bar(drag));
        if inside {
            self.record(Input::new("thumb", "grab", 0.), bar.position, bar.position, bar.position, bar.region.map(|_| bar));
        } else {
            self.place_bar(drag, Input { source: "track", reason: "center", delta: (pointer - start - grab) as f64, units: "physical_px" })
        }
    }

    pub(super) fn drag_bar(&mut self, mut drag: BarDrag, x: f32, y: f32) {
        let pointer = if drag.bar.horizontal { x } else { y };
        if pointer == drag.pointer || !pointer.is_finite() {
            return;
        }
        let delta = pointer as f64 - drag.pointer as f64;
        drag.pointer = pointer;
        self.interact.drag = Some(Drag::Bar(drag));
        self.place_bar(drag, Input { source: "thumb", reason: "move", delta, units: "physical_px" });
    }

    fn place_bar(&mut self, drag: BarDrag, input: Input) {
        if drag.travel() <= 0. {
            return;
        }
        let fraction = drag.fraction();
        if drag.bar.region.is_some() {
            self.pan(drag.bar, drag.target(fraction, drag.bar.max), input);
        } else {
            self.seek(drag.target(fraction, self.scroll.max), fraction == 1., input)
        }
    }

    pub(super) fn refresh_nested_drag(&mut self, bar: Bar) {
        if let Some(Drag::Bar(drag)) = &mut self.interact.drag {
            if drag.bar.region == bar.region && !drag.bar.horizontal && !bar.horizontal && drag.bar.max != bar.max {
                drag.bar = bar;
                drag.pivot = Some((drag.fraction(), bar.position));
            }
        }
    }

    pub(super) fn finish_bar(&mut self, reason: &'static str) {
        if let Some(drag) = self.captured_bar() {
            let bar = if drag.bar.region.is_some() { drag.bar } else { self.main_bar() };
            self.interact.drag = None;
            if bar.region.is_none() {
                self.scroll.settling = Some((bar.thumb, Instant::now()));
            }
            self.record(Input::new("thumb", reason, 0.), bar.position, bar.position, bar.position, Some(bar))
        }
    }

    pub(super) fn render_bar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        if self.scroll.max <= 0. {
            self.scroll.settling = None;
            return;
        }
        let mut bar = self.main_bar();
        if let Some((from, since)) = self.scroll.settling.take() {
            let t = (ui.now.saturating_duration_since(since).as_secs_f32() / 0.12).min(1.);
            if ui.animate && t < 1. && ((from.y - bar.thumb.y).abs() > 0.5 || (from.h - bar.thumb.h).abs() > 0.5) {
                bar.thumb.y = from.y + (bar.thumb.y - from.y) * t;
                bar.thumb.h = from.h + (bar.thumb.h - from.h) * t;
                self.scroll.settling = Some((from, since));
                ui.animate()
            }
        }
        let active = self.captured_bar().is_some_and(|d| d.bar.region.is_none());
        ui.gfx.dl.round_rect(bar.thumb, if active { ui.palette.secondary } else { ui.palette.track }, ui.px(3.));
        self.interact.bars.push(bar);
    }

    pub(super) fn pan(&mut self, bar: Bar, requested: f64, input: Input) -> bool {
        let Some(key) = bar.region else { return false };
        let current = self.interact.pan_position(key);
        let pos = self.interact.pan.entry(key).or_insert(current);
        let v = if bar.horizontal { &mut pos.0 } else { &mut pos.1 };
        let old = *v;
        let applied = requested.clamp(0., bar.max) as f32;
        *v = applied;
        if old != applied && !bar.horizontal && matches!(self.state.scroll, Scroll::Reading { at, .. } if at.block == key.0 && at.leaf == key.1 && at != first(at.block)) {
            let top = self.scroll.top;
            let anchor = Scroll::Reading { at: first(key.0), offset: top - self.heights.top(key.0 .0 as usize) };
            self.commit(anchor, top, Input::new("layout", "nested.detach", 0.));
        }
        self.record(input, old as f64, requested, applied as f64, Some(bar));
        old != applied
    }

    pub(super) fn pan_selection(&mut self, drag: selection::Drag<TextPosition>, scale: f32, dt: f64) -> bool {
        let mut moved = false;
        for horizontal in [false, true] {
            let Some(bar) = self.interact.bars.iter().rev().find(|b| b.region.is_some() && b.horizontal == horizontal && b.area.contains(drag.x, drag.y)).copied() else { continue };
            let speed = if horizontal { drag.edge_speed(drag.x, bar.area.x, bar.area.w, scale) } else { drag.speed(bar.area.y, bar.area.h, scale) };
            if speed != 0. {
                let delta = f64::from(speed * scale) * dt;
                moved |= self.pan(bar, bar.position + delta, Input::new("selection", "nested.autoscroll", delta));
            }
        }
        moved
    }

    fn position_of(&self, bar: Bar) -> f64 {
        bar.region.and_then(|key| self.interact.pan.get(&key)).map_or(bar.position, |&(x, y)| f64::from(if bar.horizontal { x } else { y }))
    }

    pub(super) fn advance_pan<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some((last, mut glide)) = self.scroll.pan.take() else { return };
        let Some(bar) = self.interact.bars.iter().find(|b| b.horizontal == last.horizontal && b.region == last.region).copied() else { return };
        let position = self.position_of(bar);
        let step = glide.step(ui.now, ui.animate, position, bar.max - position);
        self.pan(bar, position + step, Input { units: "physical_px", ..Input::new("wheel", "tick.nested", step) });
        if glide.moving() {
            self.scroll.pan = Some((bar, glide));
            ui.animate();
        }
    }

    pub(crate) fn zoom_at(&mut self, x: f32, y: f32, ratio: f32) {
        self.scroll.halt();
        for horizontal in [false, true] {
            if let Some(bar) = self.interact.bars.iter().rev().find(|b| b.region.is_some() && b.horizontal == horizontal && b.area.contains(x, y)).copied() {
                let local = if horizontal { x - bar.area.x } else { y - bar.area.y };
                let delta = (bar.position + f64::from(local)) * f64::from(ratio - 1.);
                self.pan(bar, bar.position + delta, Input::new("zoom", "nested.zoom", delta));
            } else if !horizontal {
                let delta = (self.scroll.top + f64::from((y - self.scroll.area.y) / self.scroll.scale.max(0.01))) * f64::from(ratio - 1.);
                self.seek(self.scroll.top + delta, false, Input::new("zoom", "table.zoom", delta));
            }
        }
    }

    pub(super) fn wheel(&mut self, x: f32, y: f32, wheel: Wheel) -> bool {
        let direct = wheel.feel == Feel::Direct;
        let source = if direct { "precision_wheel" } else { "wheel" };
        let sideways = wheel.sideways();
        let notches = f64::from(if sideways { wheel.across() } else { wheel.down() });
        let nested = (sideways || !self.scroll.glide.moving()).then(|| self.interact.bars.iter().rev().find(|bar| bar.region.is_some() && bar.horizontal == sideways && bar.area.contains(x, y)).copied()).flatten();
        if let Some(bar) = nested {
            let panned = self.pan_wheel(bar, wheel, Input { source, reason: "nested.wheel", delta: notches, units: "notches" });
            if panned || sideways {
                let gliding = self.scroll.glide.moving();
                self.scroll.glide.stop();
                return panned || gliding;
            }
        }
        if sideways {
            return false;
        }
        let view = f64::from(self.scroll.area.h) / f64::from(self.scroll.scale.max(0.01));
        let delta = wheel.scaled(1.).vertical(view as f32);
        let input = Input { source, reason: if direct { "wheel.direct" } else { "wheel.queue" }, delta: notches, units: "notches" };
        if direct {
            let held = self.scroll.pan.take().is_some();
            let moved = self.can_autoscroll(delta);
            let opposed = self.scroll.glide.oppose(delta);
            self.seek(self.scroll.top + delta, delta > 0., input);
            return moved || opposed || held;
        }
        let moved = self.glide(delta, wheel.feel);
        self.record(input, self.scroll.top, self.scroll.top + self.scroll.glide.rest(), self.scroll.top, None);
        moved
    }

    pub(super) fn glide(&mut self, delta: f64, feel: Feel) -> bool {
        let held = self.scroll.pan.take().is_some();
        let moved = self.can_autoscroll(delta);
        if moved {
            self.scroll.glide.push(delta, feel);
        }
        moved || self.scroll.glide.oppose(delta) || held
    }

    fn pan_wheel(&mut self, bar: Bar, wheel: Wheel, input: Input) -> bool {
        let amount = if bar.horizontal { wheel.horizontal(bar.area.w) } else { wheel.vertical(bar.area.h) };
        self.glide_pan(bar, amount, wheel.feel, input)
    }

    pub(super) fn glide_pan(&mut self, bar: Bar, amount: f64, feel: Feel, input: Input) -> bool {
        let position = self.position_of(bar);
        let mut glide = self.scroll.pan.take().filter(|(last, _)| last.region == bar.region && last.horizontal == bar.horizontal).map(|(_, glide)| glide).unwrap_or_default();
        if amount == 0. || (if amount < 0. { position <= 0. } else { position >= bar.max }) {
            return glide.oppose(amount);
        }
        if feel == Feel::Direct {
            glide.oppose(amount);
            self.scroll.pan = glide.moving().then_some((bar, glide));
            return self.pan(bar, position + amount, input);
        }
        glide.push(amount, feel);
        self.record(input, position, (position + glide.rest()).clamp(0., bar.max), position, Some(bar));
        self.scroll.pan = Some((bar, glide));
        true
    }

    pub(super) fn advance<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        self.advance_pan(ui);
        if !self.scroll.glide.moving() {
            return;
        }
        let Controller { top, max, .. } = self.scroll;
        let down = self.scroll.glide.rest() > 0.;
        let step = self.scroll.glide.step(ui.now, ui.animate, top, max - top);
        self.seek(top + step, down, Input::new("wheel", "tick.wheel", step));
        if self.scroll.glide.moving() {
            ui.animate();
        }
    }
}
