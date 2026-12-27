use super::*;
use syntra_gfx::input::{Key, MouseButton};
use unicode_segmentation::UnicodeSegmentation;
use scene::Bar;
use scroll::{BarDrag, Input};

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Text { anchor: TextPosition, x: f32, y: f32 },
    Bar(BarDrag),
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
            + self.code_options.capacity() * size_of::<(Region, code::OptionKind)>()
            + self.folded_files.capacity() * size_of::<(BlockId, Leaf)>()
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
    pub(super) fn pan_position(&self, key: Region) -> (f32, f32) {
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
    pub(crate) fn picture_at(&self, x: f32, y: f32) -> bool {
        self.interact.hit(x, y).is_some_and(|h| matches!(h.action, Action::Picture(_)))
    }

    pub(crate) fn allows_text_menu(&self) -> bool {
        self.count != 0
    }

    pub(crate) fn invocation(&self, e: &Event) -> Option<(u64, Rect)> {
        let hit = match *e {
            Event::MouseDown { x, y, .. } | Event::MouseUp { x, y, .. } => self.interact.hit(x, y),
            Event::A11yInvoke(id) => self.interact.hits.iter().find(|h| h.id == id),
            Event::Key { .. } => self.interact.hits.iter().find(|h| Some(&h.action) == self.interact.keyboard.as_ref()),
            _ => None,
        }?;
        Some((hit.id, hit.rect))
    }

    pub(crate) fn control_bounds(&self, key: u64) -> Option<Rect> {
        self.interact.hits.iter().find(|h| h.id == key).map(|h| h.rect)
    }
    pub(crate) fn scroll_thumbs(&self) -> impl Iterator<Item = Rect> + '_ {
        self.interact.bars.iter().map(|b| b.thumb)
    }
    pub(crate) fn still_visible(&self, key: u64) -> bool {
        self.interact.hits.iter().any(|h| h.id == key && h.rect.h > 0. && h.rect.w > 0.)
    }

    pub(crate) fn message_at(&self, x: f32, y: f32, doc: &Document) -> Option<BlockId> {
        let text = self.interact.texts.iter().rev().find(|t| t.rect.contains(x, y) && t.clip.contains(x, y))?;
        let block = doc.block(text.block)?;
        matches!(block.body, Body::User { .. } | Body::Assistant { .. }).then_some(text.block)
    }

    pub(crate) fn text_command(&mut self, command: TextCommand, doc: &mut Document, out: &mut Vec<Effect>) -> Response {
        self.idle = None;
        let mut r = Response { handled: true, redraw: true, ..Response::default() };
        let result = match command {
            TextCommand::Copy => self.copy(doc),
            TextCommand::Quote(quote) => {
                r.quote = Some(self.quote_text(doc, quote));
                return r;
            }
            TextCommand::CopyMessage(block) => messages::original(doc, block),
            TextCommand::SelectAll => {
                if !doc.is_empty() {
                    self.state.selection = Some((first(BlockId(0)), last(BlockId(doc.len() as u32 - 1))));
                }
                return r;
            }
        };
        self.complete(result, &mut r, out);
        r
    }

    pub(super) fn tick<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) {
        let dt = self.scroll.last_tick.replace(ui.now).map_or(0.016, |last| ui.now.saturating_duration_since(last).as_secs_f64().clamp(0.001, 0.04));
        if self.scroll.motion != 0. {
            let dy = if !ui.animate || self.scroll.motion.abs() < 0.5 { self.scroll.motion } else { self.scroll.motion * (1. - (-dt * 22.).exp()) };
            self.scroll.motion -= dy;
            let target = self.scroll.top + dy;
            self.seek(target, dy > 0., Input::new("wheel", "tick.wheel", dy));
            if target <= 0. {
                self.scroll.motion = 0.
            }
            if self.scroll.motion != 0. {
                ui.animate()
            }
        }
        if let Some(Drag::Text { anchor, x, y }) = self.interact.drag {
            let speed = (y - area.bottom()).max(0.) - (area.y - y).max(0.);
            if speed != 0. {
                let target = self.scroll.top + speed.clamp(-90., 90.) as f64 * dt * 14.;
                let old = self.scroll.top;
                self.seek(target, false, Input::new("selection", "tick.autoscroll", target - old));
                if old != self.scroll.top {
                    if let Some((_, end)) = self.interact.spot(x, y, 1) {
                        self.state.selection = Some((anchor, end))
                    }
                    ui.animate();
                }
            }
        }
    }

    fn activate(&mut self, a: Action, doc: &Document, ctx: &DocContext, out: &mut Vec<Effect>, r: &mut Response) {
        match a {
            Action::Navigate(command) => self.navigate(command, doc),
            Action::Expand(e) => {
                self.pin_header(e.block);
                if self.state.expanded.contains(&e) {
                    self.state.expanded.retain(|v| *v != e)
                } else {
                    self.state.expanded.push(e)
                }
            }
            Action::FoldFile(block, leaf) => {
                if !self.interact.folded_files.insert((block, leaf)) {
                    self.interact.folded_files.remove(&(block, leaf));
                }
                self.pin_header(block);
            }
            Action::CodeOption(region, key) => {
                if !self.interact.code_options.insert((region, key)) {
                    self.interact.code_options.remove(&(region, key));
                }
                self.interact.pan.remove(&region);
                self.pin_header(region.0);
            }
            Action::Diff(key) => {
                if !self.interact.diffs.insert(key) {
                    self.interact.diffs.remove(&key);
                }
                self.interact.pan.remove(&key);
                self.pin_header(key.0);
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
            Action::CopyPath(path) => r.clipboard = Some(path),
            Action::RawInput(id, index) => {
                if let Some(Body::Work(group)) = doc.block(id).map(|b| &b.body) {
                    r.clipboard = group.operations.get(index as usize).and_then(|op| op.operation.input.as_deref()).map(str::to_owned);
                }
            }
            Action::Timestamp(_) => {}
            Action::CopyMessage(id) => self.complete(messages::original(doc, id), r, out),
            Action::Copy(from, to) => {
                let copy = messages::source(doc, from, to).unwrap_or_else(|| self.copy_range(doc, from, to));
                self.complete(copy, r, out)
            }
            Action::Link(link, cwd) => out.push(Effect::ResolveLink { request: next(), target: ctx.root.target.clone(), base: cwd.unwrap_or_else(|| ctx.root.path.to_string()), link }),
            Action::Picture(pic) => r.gallery = Some(Rc::unwrap_or_clone(pic).image),
            Action::Agent(id) => r.worker = Some(id),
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
        self.idle = None;
        self.scroll.sequence = self.scroll.sequence.wrapping_add(1);
        let mut r = Response::default();
        if self.navigator_event(event, doc) {
            return Response { handled: true, redraw: true, cursor: CursorIcon::Hand, ..r };
        }
        if matches!(self.interact.drag, Some(Drag::Bar(_))) && matches!(event, Event::Wheel { .. } | Event::Key { key: Key::PageDown | Key::PageUp | Key::Home | Key::End, .. }) {
            return Response { handled: true, ..r };
        }
        if let Event::Key { key, mods, pressed: true, repeat } = *event {
            if !repeat && !mods.ctrl && !mods.shift {
                let active = self.interact.questions.editing().or(match self.interact.keyboard {
                    Some(Action::Choice(block, ..) | Action::Edit(block, ..) | Action::Reply(block, ..)) => Some(block),
                    _ => None,
                });
                let shortcut = match (key, mods.alt) {
                    (Key::Right, false) => self.interact.keyboard.as_ref().filter(|a| matches!(a, Action::Choice(..))).cloned(),
                    (Key::Char(c @ ('a' | 'd')), true) => active.and_then(|block| {
                        let Body::Approval { request, resolution: None, .. } = &doc.block(block)?.body else { return None };
                        if !matches!(request.subject, ApprovalSubject::Questions(_)) {
                            return None;
                        }
                        let kind = if c == 'a' { ApprovalChoice::Answer } else { ApprovalChoice::Deny };
                        let i = request.options.iter().position(|o| o.kind == kind)?;
                        Some(Action::Reply(block, request.id, i))
                    }),
                    _ => None,
                };
                if let Some(action) = shortcut.filter(|a| self.interact.hits.iter().any(|h| &h.action == a && h.rect.h > 0.)) {
                    self.activate(action, doc, ctx, out, &mut r);
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            let navigation = matches!(key, Key::Up | Key::Down | Key::Tab | Key::Left | Key::Right);
            if navigation && !mods.ctrl && !mods.alt {
                let answering = self.interact.hits.iter().any(|h| matches!(h.action, Action::Choice(..) | Action::Edit(..) | Action::Reply(..)) && h.rect.h > 0.);
                let targets = self.interact.hits.iter().filter(|h| {
                    h.rect.h > 0.
                        && if answering {
                            matches!(h.action, Action::Choice(..) | Action::Edit(..) | Action::Reply(..))
                        } else {
                            matches!(h.action, Action::Link(..) | Action::Agent(_) | Action::CopyMessage(_) | Action::Copy(..) | Action::Retry(_) | Action::CopyPath(_))
                        }
                });
                let count = targets.clone().count();
                if count > 0 {
                    let current = targets.clone().position(|h| Some(&h.action) == self.interact.keyboard.as_ref());
                    let reverse = matches!(key, Key::Up | Key::Left) || key == Key::Tab && mods.shift;
                    let index = if reverse { (current.unwrap_or(0) + count - 1) % count } else { current.map_or(0, |i| (i + 1) % count) };
                    self.interact.keyboard = targets.clone().nth(index).map(|h| h.action.clone());
                    self.interact.questions.blur();
                    if let Some(Action::Edit(id, q)) = self.interact.keyboard {
                        self.interact.questions.focus_edit(id, q);
                    }
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            if matches!(key, Key::Enter | Key::Space) && !repeat && !mods.ctrl {
                let action = match self.interact.questions.editing() {
                    Some(block) if key == Key::Enter => self.interact.hits.iter().find_map(|h| match h.action {
                        Action::Reply(id, _, i) if id == block && doc.block(id).is_some_and(|b| matches!(&b.body,Body::Approval{request,..} if request.options.get(i).is_some_and(|o|o.kind==ApprovalChoice::Answer))) => Some(h.action.clone()),
                        _ => None,
                    }),
                    Some(_) => None,
                    None => self.interact.keyboard.clone().filter(|a| self.interact.hits.iter().any(|h| &h.action == a && h.rect.h > 0.)),
                };
                if let Some(action) = action {
                    self.activate(action, doc, ctx, out, &mut r);
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            if key == Key::Escape {
                self.interact.keyboard = None
            }
        }
        if self.interact.questions.handle(event, doc) {
            r.redraw = true;
            r.handled = true;
            return r;
        }
        match *event {
            Event::MouseDown { x, y, button: MouseButton::Right, .. } if area.contains(x, y) => {
                let Some(hit) = self.interact.hit(x, y) else {
                    return r;
                };
                let action = match &hit.action {
                    a @ Action::Link(..) => a.clone(),
                    Action::Expand(Expanded { operation: Some(_), .. }) | Action::FoldFile(..) => {
                        let Some(path) = self.interact.nodes.iter().find(|n| n.id == hit.id).and_then(|n| n.help.clone()) else {
                            return r;
                        };
                        Action::Link(path, None)
                    }
                    Action::Picture(pic) => match &pic.image.source {
                        ImageSource::Path(path) => Action::Link(path.clone(), None),
                        _ => return r,
                    },
                    _ => return r,
                };
                self.activate(action, doc, ctx, out, &mut r);
            }
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, mods } if area.contains(x, y) => {
                self.scroll.motion = 0.;
                self.interact.hint = None;
                self.interact.keyboard = None;
                self.interact.questions.blur();
                self.interact.drag = None;
                self.interact.pressed = None;
                let action = self.interact.hit(x, y).map(|h| h.action.clone());
                if let Some(bar) = self.interact.bar(x, y).filter(|_| !matches!(action, Some(Action::Navigate(_)))) {
                    self.begin_bar(bar, x, y);
                } else {
                    let selectable = action.is_none() || matches!(action, Some(Action::Link(..) | Action::Expand(..)));
                    if clicks == 1 {
                        self.interact.pressed = action.map(|a| (a, x, y))
                    }
                    if selectable {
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
                    Some(Drag::Bar(drag)) => self.drag_bar(drag, x, y),
                    Some(Drag::Text { anchor, .. }) => {
                        self.interact.drag = Some(Drag::Text { anchor, x, y });
                        if let Some((_, end)) = self.interact.spot(x, y, 1) {
                            self.state.selection = Some((anchor, end))
                        }
                    }
                    None => {
                        let hover = self.interact.hit(x, y).map(|h| h.id);
                        if self.interact.hover == hover && !self.navigator.tracking(x, y) {
                            return r;
                        }
                        self.interact.hover = hover;
                    }
                }
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } => {
                if let Some(Drag::Bar(drag)) = self.interact.drag {
                    self.drag_bar(drag, x, y);
                    self.finish_bar("release")
                }
                if let Some(Drag::Text { anchor, .. }) = self.interact.drag.take() {
                    if let Some((_, end)) = self.interact.spot(x, y, 1) {
                        self.state.selection = Some((anchor, end));
                    }
                }
                if let Some((a, sx, sy)) = self.interact.pressed.take() {
                    if (x - sx).hypot(y - sy) <= 4. * self.metrics[1] && self.interact.hit(x, y).is_some_and(|hit| hit.action == a) {
                        self.activate(a, doc, ctx, out, &mut r)
                    }
                }
            }
            Event::Focus(false) | Event::CaptureLost | Event::Visible(false) | Event::Key { key: Key::Escape, pressed: true, .. } if self.interact.drag.is_some() => {
                self.finish_bar("capture_lost");
                self.interact.drag = None;
                self.interact.pressed = None;
                self.interact.keyboard = None;
                self.interact.questions.blur()
            }
            Event::Focus(false) | Event::CaptureLost | Event::Visible(false) => {
                self.interact.drag = None;
                self.interact.pressed = None;
                self.interact.keyboard = None;
                self.interact.questions.blur()
            }
            Event::MouseLeave => {
                self.interact.hint = None;
                if self.interact.hover.take().is_none() {
                    return r;
                }
            }
            Event::Wheel { x, y, dx, dy, mods, precise } if area.contains(x, y) => {
                let (dx, dy) = if mods.shift && dx == 0. { (-dy, 0.) } else { (dx, dy) };
                self.wheel(x, y, dx, dy, precise)
            }
            Event::Key { key, mods, pressed: true, .. } => {
                self.scroll.motion = 0.;
                match key {
                    Key::Home => self.seek(0., false, Input::new("keyboard", "home", -self.scroll.top)),
                    Key::End => self.seek(self.scroll.max, true, Input::new("keyboard", "end", self.scroll.max - self.scroll.top)),
                    Key::PageUp | Key::PageDown => {
                        let dy = area.h as f64 / self.metrics[1].max(0.1) as f64 * 0.9 * if key == Key::PageUp { -1. } else { 1. };
                        self.seek(self.scroll.top + dy, dy > 0., Input::new("keyboard", "page", dy));
                    }
                    Key::Char('A' | 'a') if mods.ctrl => return self.text_command(TextCommand::SelectAll, doc, out),
                    Key::Char('C' | 'c') | Key::Insert if mods.ctrl => return self.text_command(TextCommand::Copy, doc, out),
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
                if matches!(event, Event::A11yFocus(_)) {
                    self.interact.keyboard = self.interact.hits.iter().find(|h| h.id == id).map(|h| h.action.clone());
                }
                let delta = (node.bounds.y - area.y) as f64 / self.metrics[1] as f64;
                self.seek(self.scroll.top + delta, false, Input::new("accessibility", "reveal", delta));
            }
            _ => return r,
        }
        r.handled = true;
        r.redraw = true;
        r
    }
}
