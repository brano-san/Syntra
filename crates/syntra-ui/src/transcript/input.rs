use super::*;
use syntra_gfx::input::{Key, MouseButton};
use scene::Bar;
use scroll::{BarDrag, Input};

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Text(selection::Drag<TextPosition>),
    Bar(BarDrag),
}

impl Interactions {
    pub(super) fn release(&mut self) {
        self.keyboard = None;
        self.assisted = None;
        self.questions.blur();
    }
    fn answer_field(&self) -> Option<&Hit> {
        let (block, q) = self.questions.editing()?;
        self.hits.iter().find(|h| h.action == Action::Edit(block, q))
    }
    fn answer_hidden(&self) -> bool {
        self.questions.editing().is_some() && !self.answer_field().is_some_and(|h| h.rect.w > 0. && h.rect.h > 0.)
    }
    pub fn bytes(&self) -> usize {
        self.hits.capacity() * size_of::<Hit>()
            + self.texts.capacity() * size_of::<TextHit>()
            + self.missing.capacity() * size_of::<(Rect, BlockId)>()
            + self.bars.capacity() * size_of::<Bar>()
            + self.nodes.capacity() * size_of::<Node>()
            + self.nodes.iter().map(|n| n.name.capacity()).sum::<usize>()
            + self.arrows.capacity() * size_of::<(u64, Instant, crate::app::Tween)>()
            + self.pan.capacity() * size_of::<(Region, (f32, f32))>()
            + self.outputs.capacity() * size_of::<((BlockId, Leaf), OutputPosition)>()
            + self.pages.capacity() * size_of::<((BlockId, Leaf), OpenPage)>()
            + self
                .pages
                .values()
                .map(|page| match &page.source {
                    PageSource::Error(error) => error.capacity(),
                    _ => 0,
                })
                .sum::<usize>()
            + self.code_options.capacity() * size_of::<(Region, code::OptionKind)>()
            + self.folded_files.capacity() * size_of::<(BlockId, Leaf)>()
    }
    fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.contains(x, y))
    }
    pub fn cursor(&self, x: f32, y: f32) -> CursorIcon {
        if matches!(self.drag, Some(Drag::Bar(_))) || self.bar(x, y).is_some() {
            CursorIcon::Default
        } else if self.hit(x, y).is_some() {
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
        self.bars.iter().rev().copied().find(|b| if b.horizontal { Rect::new(b.area.x, b.thumb.y - b.thumb.h * 0.75, b.area.w, b.thumb.h * 2.5).contains(x, y) } else { b.area.contains(x, y) && x >= b.thumb.x - 4. })
    }

    fn spot(&self, x: f32, y: f32, clicks: u8, doc: &Document, ctx: &DocContext, ru: bool) -> Option<(TextPosition, TextPosition)> {
        if let Some((r, id)) = self.missing.iter().find(|(r, _)| r.y <= y && r.bottom() > y) {
            if clicks >= 2 {
                return Some((copy::selection_start(*id), last(*id)));
            }
            let point = if y < r.y + r.h / 2. { copy::selection_start(*id) } else { last(*id) };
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
        if let selection::Unit::Line(start, _) = t.laid.unit {
            if rich.text.is_empty() {
                let at = pos(t.block, t.leaf, start as u64);
                return Some((at, at));
            }
        }
        let (byte, after) = t.laid.layout.hit(&rich.text, x - t.rect.x, y - t.rect.y);
        let point = |i, end| TextPosition { block: t.block, leaf: t.leaf, byte: rich.source(i, end) as u64, after: end };
        if clicks >= 2 {
            let range = match (clicks, t.laid.unit) {
                (2, selection::Unit::Line(start, end)) if end - start > rich.text.len() => {
                    let at = rich.source(byte, after).checked_sub(start)?;
                    let range = self.line_word(t, start..end, (at, after), doc, ctx, ru)?;
                    let from = pos(t.block, t.leaf, (start + range.start) as u64);
                    return Some((from, TextPosition { byte: (start + range.end) as u64, after: true, ..from }));
                }
                (2, _) => selection::word(&rich.text, byte, after),
                (_, selection::Unit::Line(start, end)) => {
                    let start = pos(t.block, t.leaf, start as u64);
                    return Some((start, TextPosition { byte: end as u64, after: true, ..start }));
                }
                (_, selection::Unit::Lines) => selection::line(&rich.text, byte),
                (_, selection::Unit::Block) => 0..rich.text.len(),
            };
            if !range.is_empty() {
                return Some((point(range.start, false), point(range.end, true)));
            }
        }
        let p = point(byte, after);
        Some((p, p))
    }

    fn line_word(&self, hit: &TextHit, bounds: Range<usize>, (byte, after): (usize, bool), doc: &Document, ctx: &DocContext, ru: bool) -> Option<Range<usize>> {
        let block = doc.block(hit.block)?;
        let word = |text: &str, base: u64| {
            let base = base as usize;
            let line = text.get(bounds.start.checked_sub(base)?..bounds.end.checked_sub(base)?)?;
            Some(selection::word(line, byte, after))
        };
        match &block.body {
            Body::Assistant { text, .. } => word(text, 0),
            Body::Plan { proposal: Some(text), .. } => word(text, 0),
            Body::Approval { request, .. } => word(&pick(&copy::approval_text(&request.subject), ru), 0),
            Body::Work(group) => {
                let Leaf::Operation { index, field, part } = hit.leaf else { return None };
                if let Some(page) = self.pages.get(&(hit.block, hit.leaf)).and_then(|page| page.resolve(ctx, block, hit.leaf)) {
                    return word(&page.text, page.from);
                }
                let record = group.operations.get(index as usize)?;
                match field {
                    OperationField::Input => word(&work::input(&record.operation, &ctx.root.path, ru), 0),
                    OperationField::Output => word(&pick(&record.output.text, ru), record.output.dropped),
                    OperationField::Error => word(&pick(record.result.error.as_deref()?, ru), 0),
                    OperationField::Diff => word(record.result.changes.get(part as usize)?.diff.as_deref()?, 0),
                    OperationField::Title => word(&work::row_title(record, &ctx.root.path, ru), 0),
                }
            }
            _ => None,
        }
    }
}

fn answers(action: &Action, block: BlockId, doc: &Document) -> bool {
    match *action {
        Action::Reply(id, _, i) => id == block && doc.block(id).is_some_and(|b| matches!(&b.body, Body::Approval { request, .. } if request.options.get(i).is_some_and(|o| o.kind == ApprovalChoice::Answer))),
        _ => false,
    }
}

impl TranscriptView {
    pub(crate) fn question_editor(&self) -> Option<(u64, Option<Rect>)> {
        self.interact.hits.iter().find(|h| self.editing_node(h.id)).map(|h| (h.id, self.interact.questions.caret))
    }

    pub(crate) fn accepts_answer(&self, answer: (BlockId, usize), status: &SessionStatus) -> bool {
        self.state.stream.is_none() && self.interact.questions.pending(answer, status).is_some()
    }

    pub(crate) fn answer_editor(&mut self, answer: (BlockId, usize)) -> Option<&mut crate::editor::Editor> {
        self.interact.questions.editor(answer)
    }

    pub(crate) fn answer_secret(&self, answer: (BlockId, usize), status: &SessionStatus) -> bool {
        self.interact.questions.hides(answer, status)
    }

    fn plain_answer(&self, id: u64, status: &SessionStatus) -> Option<(BlockId, usize)> {
        let Action::Edit(block, q) = self.interact.hits.iter().find(|h| h.id == id)?.action else { return None };
        Some((block, q)).filter(|answer| self.state.stream.is_none() && !self.interact.questions.hides(*answer, status))
    }

    pub(crate) fn selectable_answer(&self, id: u64, start: usize, end: usize, status: &SessionStatus) -> bool {
        self.plain_answer(id, status).and_then(|answer| self.interact.questions.length(answer)).is_some_and(|length| start <= end && end <= length)
    }

    fn answer_id(&self, (block, q): (BlockId, usize)) -> u64 {
        Action::Edit(block, q).key(cache::hash((self.id, block)), 0)
    }

    pub(crate) fn editing_node(&self, id: u64) -> bool {
        self.edited_node() == Some(id)
    }

    pub(crate) fn answer_node(&self, id: u64) -> bool {
        self.interact.questions.last_edited().is_some_and(|at| self.answer_id(at) == id) || self.interact.hits.iter().any(|h| h.id == id && matches!(h.action, Action::Edit(..)))
    }

    pub(crate) fn resume_answer(&mut self) {
        if let Some((block, q)) = self.interact.questions.last_edited() {
            self.focus_feed();
            self.interact.questions.focus_edit(block, q);
            self.interact.keyboard = Some(Action::Edit(block, q));
        }
    }

    fn bring_into_view(&mut self, bounds: Rect, area: Rect) -> bool {
        let (above, below) = (bounds.y - area.y, bounds.bottom() - area.bottom());
        let shift = if above < 0. && below > 0. {
            0.
        } else if above < 0. {
            above
        } else {
            below.clamp(0., above)
        };
        if shift != 0. {
            let delta = shift as f64 / self.metrics[1] as f64;
            self.seek(self.scroll.top + delta, false, Input::new("accessibility", "reveal", delta));
        }
        shift != 0.
    }

    fn return_to_answer(&mut self, area: Rect) {
        if self.interact.answer_hidden() {
            self.interact.returning = 4;
            self.approach_answer(area);
        }
    }

    pub(super) fn approach_answer(&mut self, area: Rect) -> bool {
        let Some((block, _)) = self.interact.questions.editing().filter(|_| self.interact.returning > 0) else {
            self.interact.returning = 0;
            return false;
        };
        self.interact.returning -= 1;
        let moved = if let Some(bounds) = self.interact.answer_field().map(|h| h.reach) {
            self.bring_into_view(bounds, area)
        } else {
            self.reveal(block);
            true
        };
        if !moved {
            self.interact.returning = 0;
        }
        moved
    }

    pub(crate) fn edited_node(&self) -> Option<u64> {
        self.interact.questions.editing().map(|at| self.answer_id(at))
    }

    pub(crate) fn show_answer(&mut self, area: Rect) {
        self.idle = None;
        self.return_to_answer(area);
    }

    pub(crate) fn answer(&mut self, answer: (BlockId, usize), text: &str, status: &SessionStatus) -> Option<bool> {
        self.interact.questions.write(answer, text, status)
    }

    pub(crate) fn edit_at(&self, x: f32, y: f32) -> Option<(u64, (BlockId, usize))> {
        self.interact.hit(x, y).and_then(|h| if let Action::Edit(block, q) = h.action { Some((h.id, (block, q))) } else { None })
    }

    pub(crate) fn begin_autoscroll(&mut self, x: f32, y: f32) -> bool {
        if self.autoscroll_area().is_none_or(|area| !area.contains(x, y)) || self.interact.drag.is_some() || self.interact.hit(x, y).is_some() || self.interact.bar(x, y).is_some() {
            return false;
        }
        self.scroll.motion = 0.;
        self.scroll.horizontal = None;
        self.scroll.settling = None;
        self.interact.hover = None;
        self.interact.hint = None;
        self.dismiss_navigation();
        self.scroll.sequence = self.scroll.sequence.wrapping_add(1);
        true
    }

    pub(crate) fn link_at(&self, x: f32, y: f32) -> bool {
        self.interact.hit(x, y).is_some_and(|h| matches!(h.action, Action::Link(..)))
    }

    pub(crate) fn viewer_at(&self, x: f32, y: f32) -> bool {
        self.interact.hit(x, y).is_some_and(|h| matches!(h.action, Action::Picture(_) | Action::Enlarge(..)))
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

    pub(crate) fn approval_mode_button(&self, key: u64) -> bool {
        self.interact.hits.iter().any(|h| h.id == key && matches!(h.action, Action::ApprovalMode(_)))
    }

    pub(crate) fn control_bounds(&self, key: u64) -> Option<Rect> {
        self.interact.hits.iter().find(|h| h.id == key).map(|h| h.rect)
    }
    pub(crate) fn focused_node(&self) -> Option<u64> {
        if self.interact.questions.editing().is_some() {
            return self.edited_node().filter(|_| !self.interact.answer_hidden());
        }
        let assisted = self.interact.assisted;
        let Some(action) = &self.interact.keyboard else { return assisted.filter(|id| self.interact.nodes.iter().any(|n| n.id == *id)) };
        let mut hits = self.interact.hits.iter().filter(|h| &h.action == action && h.rect.w > 0. && h.rect.h > 0.);
        hits.clone().find(|h| Some(h.id) == assisted).or_else(|| hits.next()).map(|h| h.id)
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
            TextCommand::CopyMessage(block) => messages::original(doc, block, self.interact.codex, self.russian),
            TextCommand::SelectAll => {
                if !doc.is_empty() {
                    self.state.selection = Some((copy::selection_start(BlockId(0)), last(BlockId(doc.len() as u32 - 1))));
                }
                return r;
            }
        };
        self.complete(result, &mut r, out);
        r
    }

    pub(super) fn tick<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) -> Option<selection::Drag<TextPosition>> {
        self.advance_pan(ui);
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
        if let Some(Drag::Text(drag)) = self.interact.drag {
            if self.pan_selection(drag, ui.scale, dt) {
                ui.animate();
                return Some(drag);
            }
            let speed = drag.speed(area.y, area.h, ui.scale);
            if speed != 0. {
                let target = self.scroll.top + speed as f64 * dt;
                let old = self.scroll.top;
                self.seek(target, false, Input::new("selection", "tick.autoscroll", target - old));
                if old != self.scroll.top {
                    ui.animate();
                }
                return Some(drag);
            }
            return Some(drag);
        }
        None
    }

    fn selection_order(&self, a: TextPosition, b: TextPosition, doc: &Document) -> std::cmp::Ordering {
        if a.block != b.block || a.leaf == b.leaf || a == copy::selection_start(a.block) || b == copy::selection_start(b.block) {
            return a.cmp(&b);
        }
        let Some(Body::Work(group)) = doc.block(a.block).map(|block| &block.body) else { return a.cmp(&b) };
        let timeline = cache::timeline(self.id, a.block).unwrap_or_else(|| Rc::new(work::Timeline::new(group, self.detail, &self.root, self.russian)));
        let mut positions = [None, None];
        let mut row = 0;
        timeline.visible(a.block, &self.state.expanded, |entry| {
            for (p, index) in [a, b].into_iter().zip(&mut positions) {
                match (entry, p.leaf) {
                    (work::Entry::Operation(i), Leaf::Operation { index: at, .. }) if i == at as usize => *index = Some(row),
                    (work::Entry::Reasoning(_, offset), Leaf::Text) if offset as u64 <= p.byte => *index = Some(row),
                    _ => {}
                }
            }
            row += 1;
        });
        match positions {
            [Some(left), Some(right)] => left.cmp(&right).then_with(|| a.cmp(&b)),
            _ => a.cmp(&b),
        }
    }

    pub(super) fn extend_drag(&mut self, drag: selection::Drag<TextPosition>, doc: &Document, ctx: &DocContext) {
        if let Some(range) = self.interact.spot(drag.x, drag.y, drag.clicks, doc, ctx, self.russian) {
            self.state.selection = Some(drag.extend_by(range, |a, b| self.selection_order(a, b, doc)));
        }
    }

    fn move_drag(&mut self, mut drag: selection::Drag<TextPosition>, x: f32, y: f32, doc: &Document, ctx: &DocContext) {
        if drag.update(x, y) {
            self.extend_drag(drag, doc, ctx);
            self.interact.drag = Some(Drag::Text(drag));
            if self.selection().is_some() {
                self.interact.pressed = None;
            }
        }
    }

    fn activate(&mut self, a: Action, doc: &Document, ctx: &DocContext, out: &mut Vec<Effect>, r: &mut Response, unfinished: &[BlockId]) {
        r.refused = unfinished.iter().copied().find(|&block| answers(&a, block, doc));
        if r.refused.is_some() {
            return;
        }
        match a {
            Action::Navigate(command) => self.navigate(command, doc),
            Action::Expand(e) => {
                let work = doc.block(e.block).and_then(|block| if let Body::Work(group) = &block.body { Some(group) } else { None });
                if work.is_some() {
                    self.interact.disclosure = Some((e, Instant::now()));
                }
                if doc.block(e.block).is_some_and(|b| matches!(b.body, Body::User { .. })) {
                    self.prompt_toggle(e);
                } else {
                    self.pin_header(e.block);
                }
                if self.state.expanded.contains(&e) {
                    self.state.expanded.retain(|v| *v != e)
                } else {
                    self.state.expanded.push(e);
                    let nested = Expanded::new(e.block, Some(0));
                    if e.operation.is_none() && work.and_then(work::solo).is_some() && !self.state.expanded.contains(&nested) {
                        self.state.expanded.push(nested)
                    }
                }
            }
            Action::FoldFile(block, leaf) => {
                if !self.interact.folded_files.insert((block, leaf)) {
                    self.interact.folded_files.remove(&(block, leaf));
                }
                self.pin_header(block);
            }
            Action::CopyTable(block, revision, range, tsv) => {
                if let Some(text) = doc.block(block).filter(|b| b.revision == revision).and_then(|b| self.table_text(b, range, tsv)).filter(|s| !s.is_empty()) {
                    self.complete(CopyResult::Ready(text), r, out);
                }
            }
            Action::Enlarge(block, revision, source) => {
                if let Some(b) = doc.block(block).filter(|b| b.revision == revision) {
                    r.content = source.resolve(b, ctx, self);
                }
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
            Action::RetryLoad(block) => {
                let mut start = block.0;
                let mut end = block.0;
                while start > 0 && self.failed_blocks.contains(&(start - 1)) {
                    start -= 1;
                }
                while end < u32::MAX && self.failed_blocks.contains(&(end + 1)) {
                    end += 1;
                }
                self.failed_blocks.retain(|id| !(start..=end).contains(id));
            }
            Action::Page(block, leaf, from) => {
                cache::discard(self.id, block);
                self.interact.pan.retain(|(b, l, _), _| (*b, *l) != (block, leaf));
                self.interact.outputs.remove(&(block, leaf));
                if from == u64::MAX {
                    self.interact.pages.remove(&(block, leaf));
                    return;
                }
                let Some(b) = doc.block(block) else { return };
                let Some(page) = OpenPage::new(b, leaf, from) else { return };
                self.interact.pages.insert((block, leaf), page);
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
            Action::Quota => r.quota = true,
            Action::Metrics(block) => {
                if let Some(Body::Assistant { summary: Some(summary), .. }) = doc.block(block).map(|b| &b.body) {
                    r.metrics = Some((block, summary.clone()));
                    self.interact.metrics = None;
                }
            }
            Action::CopyMessage(id) => self.complete(messages::original(doc, id, self.interact.codex, self.russian), r, out),
            Action::Copy(from, to) => {
                let copy = messages::source(self, doc, from, to).unwrap_or_else(|| self.copy_range(doc, from, to, None));
                self.complete(copy, r, out)
            }
            Action::Link(link, cwd) => out.push(Effect::ResolveLink { request: next(), target: ctx.root.target.clone(), base: cwd.unwrap_or_else(|| ctx.root.path.to_string()), link }),
            Action::Picture(pic) => r.gallery = Some(Rc::unwrap_or_clone(pic).image),
            Action::RetryImage(pic) => {
                out.push(pic.image.decode(pic.key, 480));
            }
            Action::TurnDetails(block) => {
                if self.following() && block.0 as usize + 1 == doc.len() {
                    self.jump_to_latest();
                } else {
                    self.pin_header(block);
                }
                self.interact.turn_details = (self.interact.turn_details != Some(block)).then_some(block);
            }
            Action::ImageDetails(block) => {
                self.pin_header(block.0);
                self.interact.image_details = (self.interact.image_details != Some(block)).then_some(block);
            }
            Action::LocateImage(key) => r.locate_image = Some(key),
            Action::Agent(id) => r.worker = Some(id),
            Action::Retry(id) => r.retry = Some(id),
            Action::EditPrompt(id) => r.edit_prompt = Some(id),
            Action::Choice(id, q, i) => {
                if let Some(block) = doc.block(id) {
                    if let Some(i) = i {
                        self.interact.questions.choose(block, q, Some(i), ctx.status)
                    } else {
                        self.interact.questions.toggle_other(block, q, ctx.status)
                    }
                }
            }
            Action::Edit(id, q) => {
                if let Some(block) = doc.block(id) {
                    self.interact.questions.choose(block, q, None, ctx.status)
                }
            }
            Action::Grant(id) => {
                if self.interact.can_grant && ctx.status.connection == Some(id.connection) {
                    r.grant = Some(id);
                }
            }
            Action::ApprovalMode(id) => {
                r.approval_mode = ctx.status.connection == Some(id.connection) && ctx.status.approvals.iter().any(|a| a.request.id == id && !a.answered && !matches!(a.request.subject, ApprovalSubject::Questions(_)));
            }
            Action::CopyPreview((id, leaf, start), len) => {
                let from = pos(id, leaf, start as u64);
                let to = pos(id, leaf, (start + len) as u64);
                let result = self.copy_range(doc, from, to, None);
                self.complete(result, r, out);
            }
            Action::BackToOptions(id, _) => {
                self.interact.pan.remove(&(id, Leaf::Text, usize::MAX));
                self.interact.questions.cancel_review();
                self.interact.keyboard = None;
            }
            Action::Reply(id, approval, i) | Action::ConfirmRule(id, approval, i) => {
                self.interact.pan.remove(&(id, Leaf::Text, usize::MAX));
                let confirm = matches!(a, Action::ConfirmRule(..));
                if let Some(e) = doc.block(id).and_then(|b| self.interact.questions.reply(b, approval, i, ctx.status, self.session, confirm)) {
                    out.push(e)
                }
                self.interact.keyboard = None;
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
        self.event_with_paste(event, area, doc, ctx, out, &[])
    }

    pub(crate) fn event_with_paste(&mut self, event: &Event, area: Rect, doc: &mut Document, ctx: &DocContext, out: &mut Vec<Effect>, unfinished: &[BlockId]) -> Response {
        self.idle = None;
        self.scroll.sequence = self.scroll.sequence.wrapping_add(1);
        let mut r = Response::default();
        if self.navigator_event(event, doc) {
            return Response { handled: true, redraw: true, cursor: CursorIcon::Hand, ..r };
        }
        if matches!(self.interact.drag, Some(Drag::Bar(_))) && matches!(event, Event::Wheel { .. } | Event::Key { key: Key::PageDown | Key::PageUp | Key::Home | Key::End, .. }) {
            return Response { handled: true, ..r };
        }
        if self.interact.questions.composing() && matches!(event, Event::Key { key: Key::Enter | Key::Tab, .. }) {
            return Response { handled: true, ..r };
        }
        if self.interact.questions.handle(event, doc, ctx.status) {
            if self.interact.questions.editing().is_none() {
                self.interact.release();
            }
            self.return_to_answer(area);
            return Response { handled: true, redraw: true, ..r };
        }
        if let Event::Key { key, mods, pressed: true, repeat } = *event {
            if !repeat && !mods.ctrl && !mods.shift {
                let active = self.interact.questions.editing().map(|(block, _)| block).or(match self.interact.keyboard {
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
                if key == Key::Char('a') && shortcut.is_some() && self.interact.answer_hidden() {
                    self.return_to_answer(area);
                    return Response { handled: true, redraw: true, ..r };
                }
                if let Some(action) = shortcut.filter(|a| self.interact.hits.iter().any(|h| &h.action == a && h.rect.h > 0.)) {
                    self.activate(action, doc, ctx, out, &mut r, unfinished);
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            if key == Key::Escape && self.interact.questions.cancel_review() {
                self.interact.keyboard = None;
                return Response { handled: true, redraw: true, ..r };
            }
            if let Some(Action::CopyPreview(region, _)) = self.interact.keyboard {
                let horizontal = matches!(key, Key::Left | Key::Right);
                if let Some(bar) = self.interact.bars.iter().find(|b| b.region == Some(region) && b.horizontal == horizontal).copied() {
                    let line = f64::from(self.metrics[1] * 20.);
                    let target = match key {
                        Key::Up | Key::Left => Some(bar.position - line),
                        Key::Down | Key::Right => Some(bar.position + line),
                        Key::PageDown => Some(bar.position + 0.85 * f64::from(bar.area.h)),
                        Key::PageUp => Some(bar.position - 0.85 * f64::from(bar.area.h)),
                        Key::Home => Some(0.),
                        Key::End => Some(bar.max),
                        _ => None,
                    };
                    if let Some(y) = target.filter(|_| !mods.ctrl && !mods.alt) {
                        self.pan(bar, y, Input::new("keyboard", "approval.preview", y - bar.position));
                        return Response { handled: true, redraw: true, ..r };
                    }
                }
            }
            let navigation = matches!(key, Key::Up | Key::Down | Key::Tab | Key::Left | Key::Right);
            if navigation && !mods.ctrl && !mods.alt {
                let reachable = |h: &Hit| h.rect.h > 0. || self.interact.approval_reveal.iter().any(|r| r.0 == h.id);
                let answering = self.interact.hits.iter().any(|h| matches!(h.action, Action::Choice(..) | Action::Edit(..) | Action::Reply(..) | Action::ConfirmRule(..) | Action::BackToOptions(..)) && reachable(h));
                let targets = self.interact.hits.iter().filter(|h| {
                    reachable(h)
                        && if answering {
                            matches!(h.action, Action::Choice(..) | Action::Edit(..) | Action::Reply(..) | Action::ConfirmRule(..) | Action::BackToOptions(..) | Action::Grant(_) | Action::ApprovalMode(_) | Action::CopyPreview(..))
                        } else {
                            matches!(
                                h.action,
                                Action::Link(..)
                                    | Action::CopyTable(..)
                                    | Action::Enlarge(..)
                                    | Action::Agent(_)
                                    | Action::CopyMessage(_)
                                    | Action::Metrics(_)
                                    | Action::Copy(..)
                                    | Action::CopyPreview(..)
                                    | Action::Retry(_)
                                    | Action::RetryLoad(_)
                                    | Action::Page(..)
                                    | Action::EditPrompt(_)
                                    | Action::CopyPath(_)
                            ) || matches!(h.action, Action::Expand(e) if doc.block(e.block).is_some_and(|b| matches!(b.body, Body::User { .. })))
                        }
                });
                let count = targets.clone().count();
                if count > 0 {
                    let current = targets.clone().position(|h| Some(&h.action) == self.interact.keyboard.as_ref());
                    let reverse = matches!(key, Key::Up | Key::Left) || key == Key::Tab && mods.shift;
                    let index = if reverse { (current.unwrap_or(0) + count - 1) % count } else { current.map_or(0, |i| (i + 1) % count) };
                    if let Some(hit) = targets.clone().nth(index) {
                        if let Some((_, region, position)) = self.interact.approval_reveal.iter().find(|r| r.0 == hit.id) {
                            self.interact.pan.insert(*region, (0., *position));
                        }
                        self.interact.keyboard = Some(hit.action.clone());
                    }
                    self.interact.assisted = None;
                    self.interact.questions.blur();
                    if let Some(Action::Edit(id, q)) = self.interact.keyboard {
                        if let Some(block) = doc.block(id) {
                            self.interact.questions.choose(block, q, None, ctx.status);
                        }
                    }
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            if matches!(key, Key::Enter | Key::Space) && !repeat && !mods.ctrl {
                if key == Key::Enter && self.interact.answer_hidden() {
                    self.return_to_answer(area);
                    return Response { handled: true, redraw: true, ..r };
                }
                let action = match self.interact.questions.editing().map(|(block, _)| block) {
                    Some(block) if key == Key::Enter => self.interact.hits.iter().find(|h| answers(&h.action, block, doc)).map(|h| h.action.clone()),
                    Some(_) => None,
                    None => self.interact.keyboard.clone().filter(|a| self.interact.hits.iter().any(|h| &h.action == a && h.rect.h > 0.)),
                };
                if let Some(action) = action {
                    self.activate(action, doc, ctx, out, &mut r, unfinished);
                    return Response { handled: true, redraw: true, ..r };
                }
            }
            if key == Key::Escape {
                self.interact.keyboard = None;
                self.interact.assisted = None
            }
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
                self.activate(action, doc, ctx, out, &mut r, unfinished);
            }
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, mods } if area.contains(x, y) => {
                r.refused = self.interact.hit(x, y).and_then(|h| unfinished.iter().copied().find(|&block| answers(&h.action, block, doc)));
                if r.refused.is_some() {
                    return r;
                }
                self.scroll.horizontal = None;
                self.scroll.motion = 0.;
                self.interact.hint = None;
                self.interact.keyboard = None;
                self.interact.assisted = None;
                self.interact.questions.blur();
                self.interact.drag = None;
                self.interact.pressed = None;
                let action = self.interact.hit(x, y).map(|h| h.action.clone());
                if let Some(Action::Edit(id, q)) = action {
                    self.activate(Action::Edit(id, q), doc, ctx, out, &mut r, unfinished);
                    self.interact.keyboard = Some(Action::Edit(id, q));
                    self.interact.questions.pointer(x, y, mods.shift, clicks, ctx.status);
                    return Response { handled: true, capture: true, redraw: true, ..r };
                }
                if let Some(bar) = self.interact.bar(x, y).filter(|_| !matches!(action, Some(Action::Navigate(_)))) {
                    self.begin_bar(bar, x, y);
                } else {
                    let selectable = action.is_none() || matches!(action, Some(Action::Link(..) | Action::Expand(..)));
                    if clicks == 1 && !(selectable && mods.shift) {
                        self.interact.pressed = action.map(|a| (a, x, y))
                    }
                    if selectable {
                        if let Some(range) = self.interact.spot(x, y, clicks, doc, ctx, self.russian) {
                            let anchor = self.state.selection.filter(|_| mods.shift).map_or(range, |(a, _)| (a, a));
                            let drag = selection::Drag::new(anchor, clicks, x, y);
                            self.state.selection = Some(drag.extend_by(range, |a, b| self.selection_order(a, b, doc)));
                            self.interact.drag = Some(Drag::Text(drag));
                        }
                    }
                }
                r.capture = self.interact.drag.is_some() || self.interact.pressed.is_some();
            }
            Event::MouseMove { x, y, .. } => {
                if self.interact.questions.dragging {
                    self.interact.questions.pointer(x, y, true, 1, ctx.status);
                    return Response { handled: true, redraw: true, ..r };
                }
                r.cursor = self.interact.cursor(x, y);
                if self.interact.pressed.as_ref().is_some_and(|(_, a, b)| (x - a).hypot(y - b) > 4. * self.metrics[1]) {
                    self.interact.pressed = None;
                }
                match self.interact.drag {
                    Some(Drag::Bar(drag)) => self.drag_bar(drag, x, y),
                    Some(Drag::Text(drag)) => self.move_drag(drag, x, y, doc, ctx),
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
                self.interact.questions.dragging = false;
                if let Some(Drag::Bar(drag)) = self.interact.drag {
                    self.drag_bar(drag, x, y);
                    self.finish_bar("release")
                }
                if let Some(Drag::Text(drag)) = self.interact.drag {
                    self.move_drag(drag, x, y, doc, ctx);
                    self.interact.drag = None;
                }
                if let Some((a, sx, sy)) = self.interact.pressed.take() {
                    if (x - sx).hypot(y - sy) <= 4. * self.metrics[1] && self.interact.hit(x, y).is_some_and(|hit| hit.action == a) {
                        self.activate(a, doc, ctx, out, &mut r, unfinished)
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
                self.interact.release()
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
                self.scroll.horizontal = None;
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
                    self.leave_prompts();
                    self.interact.questions.choose(b, q, None, ctx.status);
                    self.interact.questions.replace(block, q, value);
                }
            }
            Event::A11ySelect { id, start, end } => {
                let Some((block, q)) = self.plain_answer(id, ctx.status) else { return r };
                let Some(editor) = self.interact.questions.editor((block, q)).filter(|e| start <= end && end <= e.draft.text.len()) else { return r };
                editor.select(start, false);
                editor.select(end, true);
                self.leave_prompts();
                self.interact.questions.focus_edit(block, q);
                self.interact.keyboard = Some(Action::Edit(block, q));
            }
            Event::A11yScrollText { id, at, top } => {
                let Some(editor) = self.plain_answer(id, ctx.status).and_then(|answer| self.interact.questions.editor(answer)) else { return r };
                editor.scroll_to(at, top);
            }
            Event::A11yInvoke(id) => {
                let Some(a) = self.interact.hits.iter().find(|h| h.id == id).map(|h| h.action.clone()) else { return r };
                self.activate(a, doc, ctx, out, &mut r, unfinished);
            }
            Event::A11yReveal(id) | Event::A11yFocus(id) => {
                let Some(node) = self.interact.nodes.iter().find(|n| n.id == id) else { return r };
                let hit = self.interact.hits.iter().find(|h| h.id == id);
                let bounds = hit.map_or(node.bounds, |h| h.reach);
                if matches!(event, Event::A11yFocus(_)) {
                    let action = hit.map(|h| h.action.clone());
                    self.interact.release();
                    if let Some(Action::Edit(block, q)) = action {
                        self.interact.questions.focus_edit(block, q);
                    }
                    self.interact.keyboard = action;
                    self.interact.assisted = Some(id);
                }
                self.bring_into_view(bounds, area);
            }
            _ => return r,
        }
        r.handled = true;
        r.redraw = true;
        r
    }
}
