use super::*;
use melro_gfx::input::{Key, MouseButton};
use unicode_segmentation::UnicodeSegmentation;
use scene::Bar;

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Text { anchor: TextPosition, x: f32, y: f32 },
    Bar(Bar, f32),
}

impl Interactions {
    pub fn bytes(&self) -> usize {
        self.hits.capacity() * size_of::<Hit>()
            + self.texts.capacity() * size_of::<TextHit>()
            + self.missing.capacity() * size_of::<(Rect, BlockId)>()
            + self.bars.capacity() * size_of::<Bar>()
            + self.nodes.capacity() * size_of::<Node>()
            + self.nodes.iter().map(|n| n.name.capacity()).sum::<usize>()
            + self.pan.capacity() * size_of::<(Region, (f32, f32))>()
    }
    fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.contains(x, y))
    }
    pub fn cursor(&self, x: f32, y: f32) -> CursorIcon {
        if self.hit(x, y).is_some() {
            CursorIcon::Hand
        } else if self.texts.iter().any(|t| t.rect.contains(x, y) && t.clip.contains(x, y)) {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        }
    }
    fn pan_position(&self, key: Region) -> (f32, f32) {
        let mut pan = (0., 0.);
        for b in self.bars.iter().filter(|b| b.region == Some(key)) {
            if b.horizontal {
                pan.0 = b.position as f32
            } else {
                pan.1 = b.position as f32
            }
        }
        pan
    }
    fn bar(&self, x: f32, y: f32) -> Option<Bar> {
        self.bars.iter().rev().copied().find(|b| if b.horizontal { b.area.contains(x, y) && y >= b.thumb.y - 3. } else { b.area.contains(x, y) && x >= b.thumb.x - 4. })
    }

    fn spot(&self, x: f32, y: f32, clicks: u8) -> Option<(TextPosition, TextPosition)> {
        if let Some((r, id)) = self.missing.iter().find(|(r, _)| r.y <= y && r.bottom() > y) {
            if clicks >= 2 {
                return Some((first(*id), last(*id)));
            }
            let point = if y < r.y + r.h / 2. { first(*id) } else { last(*id) };
            return Some((point, point));
        }
        let dist = |t: &TextHit| {
            let r = t.rect;
            let dy = (y - r.bottom().min(t.clip.bottom())).max(r.y.max(t.clip.y) - y).max(0.);
            let dx = (x - r.right().min(t.clip.right())).max(r.x.max(t.clip.x) - x).max(0.);
            dy * 10000. + dx
        };
        let t = self.texts.iter().min_by(|a, b| dist(a).total_cmp(&dist(b)))?;
        let rich = &t.laid.rich;
        let (byte, after) = t.laid.layout.hit(&rich.text, x - t.rect.x, y - t.rect.y);
        let point = |i, end| TextPosition { block: t.block, leaf: t.leaf, byte: rich.source(i, end) as u64, after: end };
        if clicks >= 3 {
            return Some((point(0, false), point(rich.text.len(), true)));
        }
        if clicks == 2 {
            let at = byte.saturating_sub(usize::from(after));
            if let Some((i, word)) = rich.text.split_word_bound_indices().find(|(i, w)| (*i..*i + w.len()).contains(&at)) {
                return Some((point(i, false), point(i + word.len(), true)));
            }
        }
        let p = point(byte, after);
        Some((p, p))
    }
}

impl TranscriptView {
    pub(super) fn scroll_to(&mut self, top: f64, area: Rect, follow: bool) {
        if self.heights.len() == 0 {
            return;
        }
        if follow && top >= self.max {
            self.jump_to_latest();
            return;
        }
        let top = top.clamp(0., self.max);
        let i = self.heights.at(top);
        let block = BlockId(i as u32);
        let scale = self.metrics[1].max(0.01) as f64;
        let y = area.y + ((top - self.top) * scale) as f32;
        let mut at = first(block);
        let mut offset = top - self.heights.top(i);
        if let Some(t) = self.interact.texts.iter().find(|t| t.block == block && t.rect.y <= y && t.rect.bottom() > y && t.clip.y <= y && t.clip.bottom() > y) {
            let rich = &t.laid.rich;
            let layout = &t.laid.layout;
            let (byte, _) = layout.hit(&rich.text, 0., y - t.rect.y);
            let line = layout.row_of(byte);
            if let Some(row) = layout.lines().get(line) {
                at = pos(block, t.leaf, rich.source(row.range.start, false) as u64);
                offset = (y - t.rect.y - layout.caret(row.range.start, false).y) as f64 / scale;
            }
        }
        self.top = top;
        self.state.scroll = Scroll::Reading { at, offset };
    }

    pub(super) fn tick<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) {
        let dt = self.last_tick.replace(ui.now).map_or(0.016, |last| ui.now.saturating_duration_since(last).as_secs_f64().clamp(0.001, 0.04));
        if self.motion != 0. {
            let dy = if !ui.animate || self.motion.abs() < 0.5 { self.motion } else { self.motion * (1. - (-dt * 22.).exp()) };
            self.motion -= dy;
            let target = self.top + dy;
            self.scroll_to(target, area, dy > 0.);
            if target <= 0. {
                self.motion = 0.
            }
            if self.motion != 0. {
                ui.wake_in(Duration::from_millis(8))
            }
        }
        if let Some(Drag::Text { anchor, x, y }) = self.interact.drag {
            let speed = (y - area.bottom()).max(0.) - (area.y - y).max(0.);
            if speed != 0. {
                let target = self.top + speed.clamp(-90., 90.) as f64 * dt * 14.;
                let old = self.top;
                self.scroll_to(target, area, false);
                if old != self.top {
                    if let Some((_, end)) = self.interact.spot(x, y, 1) {
                        self.state.selection = Some((anchor, end))
                    }
                    ui.wake_in(Duration::from_millis(12));
                }
            }
        }
    }

    fn drag_bar(&mut self, area: Rect, bar: Bar, x: f32, y: f32, grab: f32) {
        let (position, len) = if bar.horizontal { (x - bar.area.x, bar.area.w - bar.thumb.w) } else { (y - bar.area.y, bar.area.h - bar.thumb.h) };
        let value = ((position - grab) / len.max(1.)).clamp(0., 1.) as f64 * bar.max;
        if let Some(region) = bar.region {
            let pos = self.interact.pan_position(region);
            let pan = self.interact.pan.entry(region).or_insert(pos);
            if bar.horizontal {
                pan.0 = value as f32
            } else {
                pan.1 = value as f32
            }
        } else {
            self.scroll_to(value, area, true)
        }
    }

    fn wheel(&mut self, area: Rect, x: f32, y: f32, dx: f32, dy: f32, precise: bool) {
        if let Some(bar) = self.interact.bars.iter().find(|bar| bar.region.is_some() && bar.area.contains(x, y) && (if bar.horizontal { dx != 0. } else { dy != 0. })).copied() {
            if let Some(key) = bar.region {
                let current = self.interact.pan_position(key);
                let pos = self.interact.pan.entry(key).or_insert(current);
                let (v, delta) = if bar.horizontal { (&mut pos.0, dx) } else { (&mut pos.1, -dy) };
                let new = (*v + delta * 57. * self.metrics[1]).clamp(0., bar.max as f32);
                if *v != new {
                    *v = new;
                    return;
                }
            }
        }
        if precise {
            self.motion = 0.;
            self.scroll_to(self.top - dy as f64 * 66., area, dy < 0.);
        } else {
            let delta = -dy as f64 * 66.;
            if delta * self.motion < 0. {
                self.motion = 0.
            }
            self.motion += delta;
        }
    }

    fn activate(&mut self, a: Action, doc: &Document, ctx: &DocContext, out: &mut Vec<Effect>, r: &mut Response) {
        match a {
            Action::Expand(e) => {
                self.motion = 0.;
                self.state.scroll = Scroll::Reading { at: first(e.block), offset: self.top - self.heights.top(e.block.0 as usize) };
                if self.state.expanded.contains(&e) {
                    self.state.expanded.retain(|v| *v != e)
                } else {
                    self.state.expanded.push(e)
                }
            }
            Action::More(block, index) => {
                self.interact.more.insert((block, index));
            }
            Action::Page(block, leaf, from) => {
                cache::discard(self.id, block);
                self.interact.pan.retain(|(b, l, _), _| (*b, *l) != (block, leaf));
                if from == u64::MAX {
                    self.interact.pages.remove(&(block, leaf));
                    return;
                }
                let Some(b) = doc.block(block) else { return };
                self.interact.pages.insert((block, leaf), from);
                if ctx.page(block, leaf, b.revision, from).is_none() && self.interact.loading.insert((block, leaf, from, b.revision)) {
                    out.push(Effect::LoadLeaf { session: self.session, stream: self.scope(), block, leaf, from, limit: 65536 })
                }
            }
            Action::Copy(from, to) => {
                let copy = self.copy_range(doc, from, to);
                self.complete(copy, r, out)
            }
            Action::Link(link, cwd) => out.push(Effect::ResolveLink { request: next(), target: ctx.root.target.clone(), base: cwd.unwrap_or_else(|| ctx.root.path.to_string()), link }),
            Action::Picture(pic) => self.interact.zoom = Some(pic),
            Action::Close => self.interact.zoom = None,
            Action::Resource(action) => {
                if let Some(path) = self.interact.zoom.as_ref().and_then(|pic| pic.path.clone()) {
                    out.push(Effect::OpenResource { target: ctx.root.target.clone(), path, line: None, action })
                }
            }
            Action::Retry(id) => r.retry = Some(id),
            Action::Choice(id, q, i) => {
                if let Some(block) = doc.block(id) {
                    self.interact.questions.choose(block, q, Some(i))
                }
            }
            Action::Edit(id, q) => {
                if let Some(block) = doc.block(id) {
                    self.interact.questions.choose(block, q, None)
                }
            }
            Action::Reply(id, approval, i) => {
                if let Some(e) = doc.block(id).and_then(|b| self.interact.questions.reply(b, approval, i, ctx.status, self.session)) {
                    out.push(e)
                }
            }
        }
    }

    fn complete(&mut self, result: CopyResult, r: &mut Response, out: &mut Vec<Effect>) {
        match result {
            CopyResult::Ready(text) => r.clipboard = Some(text),
            CopyResult::Pending(request) => {
                r.pending = Some(request);
                if let Some(effect) = self.queued.take() {
                    out.push(effect)
                }
            }
            CopyResult::Empty => {}
        }
    }

    pub fn event(&mut self, event: &Event, area: Rect, doc: &mut Document, ctx: &DocContext, out: &mut Vec<Effect>) -> Response {
        let mut r = Response::default();
        if self.interact.questions.handle(event) {
            r.redraw = true;
            r.handled = true;
            return r;
        }
        let zoom = self.interact.zoom.is_some();
        match *event {
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, mods } if area.contains(x, y) => {
                self.motion = 0.;
                self.interact.questions.blur();
                self.interact.drag = None;
                self.interact.pressed = None;
                if let Some(bar) = self.interact.bar(x, y) {
                    let (from, len) = if bar.horizontal { (x - bar.thumb.x, bar.thumb.w) } else { (y - bar.thumb.y, bar.thumb.h) };
                    let grab = if (0.0..len).contains(&from) { from } else { len / 2. };
                    self.interact.drag = Some(Drag::Bar(bar, grab));
                    self.drag_bar(area, bar, x, y, grab);
                } else {
                    let action = self.interact.hit(x, y).map(|h| h.action.clone());
                    let selectable = action.is_none() || matches!(action, Some(Action::Link(..) | Action::Expand(..)));
                    if clicks == 1 {
                        self.interact.pressed = action.map(|a| (a, x, y))
                    }
                    if selectable && !zoom {
                        if let Some((a, b)) = self.interact.spot(x, y, clicks) {
                            let anchor = if mods.shift { self.state.selection.map_or(a, |s| s.0) } else { a };
                            self.state.selection = Some((anchor, b));
                            if clicks == 1 {
                                self.interact.drag = Some(Drag::Text { anchor, x, y })
                            }
                        }
                    }
                }
                r.capture = self.interact.drag.is_some() || self.interact.pressed.is_some();
            }
            Event::MouseMove { x, y, .. } => {
                r.cursor = self.interact.cursor(x, y);
                if self.interact.pressed.as_ref().is_some_and(|(_, a, b)| (x - a).hypot(y - b) > 4. * self.metrics[1]) {
                    self.interact.pressed = None;
                }
                match self.interact.drag {
                    Some(Drag::Bar(bar, grab)) => self.drag_bar(area, bar, x, y, grab),
                    Some(Drag::Text { anchor, .. }) => {
                        self.interact.drag = Some(Drag::Text { anchor, x, y });
                        if let Some((_, end)) = self.interact.spot(x, y, 1) {
                            self.state.selection = Some((anchor, end))
                        }
                    }
                    None => {
                        let hover = self.interact.hit(x, y).map(|h| h.id);
                        if self.interact.hover == hover {
                            return r;
                        }
                        self.interact.hover = hover;
                    }
                }
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } => {
                self.interact.drag = None;
                if let Some((a, ..)) = self.interact.pressed.take() {
                    if self.interact.hit(x, y).is_some_and(|hit| hit.action == a) {
                        self.activate(a, doc, ctx, out, &mut r)
                    }
                }
            }
            Event::Focus(false) | Event::CaptureLost => {
                self.interact.drag = None;
                self.interact.pressed = None;
                self.interact.questions.blur()
            }
            Event::MouseLeave => {
                if self.interact.hover.take().is_none() {
                    return r;
                }
            }
            Event::Wheel { x, y, dx, dy, mods, precise } if area.contains(x, y) && !zoom => {
                let (dx, dy) = if mods.shift && dx == 0. { (-dy, 0.) } else { (dx, dy) };
                self.wheel(area, x, y, dx, dy, precise)
            }
            Event::Key { key: Key::Escape, pressed: true, .. } if zoom => self.interact.zoom = None,
            Event::Key { key, mods, pressed: true, .. } if !zoom => {
                self.motion = 0.;
                match key {
                    Key::Home => self.scroll_to(0., area, false),
                    Key::End => self.jump_to_latest(),
                    Key::PageUp | Key::PageDown => {
                        let dy = area.h as f64 / self.metrics[1].max(0.1) as f64 * 0.9 * if key == Key::PageUp { -1. } else { 1. };
                        self.motion = dy;
                    }
                    Key::Char('A' | 'a') if mods.ctrl && !doc.is_empty() => self.state.selection = Some((first(BlockId(0)), last(BlockId(doc.len() as u32 - 1)))),
                    Key::Char('C' | 'c') | Key::Insert if mods.ctrl => {
                        let result = self.copy(doc);
                        self.complete(result, &mut r, out)
                    }
                    Key::Escape => self.state.selection = None,
                    _ => return r,
                }
            }
            Event::A11ySetValue { id, ref value } => {
                let Some(Action::Edit(block, q)) = self.interact.hits.iter().find(|h| h.id == id).map(|h| h.action.clone()) else { return r };
                if let Some(b) = doc.block(block) {
                    self.interact.questions.choose(b, q, None);
                    self.interact.questions.replace(block, q, value);
                }
            }
            Event::A11yInvoke(id) => {
                let Some(a) = self.interact.hits.iter().find(|h| h.id == id).map(|h| h.action.clone()) else { return r };
                self.activate(a, doc, ctx, out, &mut r);
            }
            Event::A11yReveal(id) | Event::A11yFocus(id) => {
                let Some(node) = self.interact.nodes.iter().find(|n| n.id == id) else { return r };
                let delta = (node.bounds.y - area.y) as f64 / self.metrics[1] as f64;
                self.scroll_to(self.top + delta, area, false);
            }
            _ => return r,
        }
        r.handled = true;
        r.redraw = true;
        r
    }
}
