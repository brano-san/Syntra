use super::*;
use scene::Bar;

fn shift(r: Rect, x: f32, y: f32) -> Rect {
    Rect::new(x + r.x, y + r.y, r.w, r.h)
}
fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    Rect::new(x, y, (a.right().min(b.right()) - x).max(0.), (a.bottom().min(b.bottom()) - y).max(0.))
}

struct Positioned {
    scene: Scene,
    index: usize,
    offset: f64,
}

impl Scene {
    fn locate(&self, at: TextPosition) -> Option<f32> {
        if at == first(at.block) {
            return Some(0.);
        }
        for item in &self.items {
            if let Draw::Text(leaf, l) = &item.draw {
                if *leaf != at.leaf {
                    continue;
                }
                let byte = at.byte as usize;
                if l.rich.source(0, false) <= byte && l.rich.source(l.rich.text.len(), true) >= byte {
                    return Some(item.rect.y + l.layout.caret(l.rich.visible(byte), at.after).y);
                }
            }
        }
        None
    }
}

struct Frame<'a, 'b, 'c, B: TextBackend> {
    ui: &'a mut Ui<'b, B>,
    ctx: &'a DocContext<'c>,
    doc: &'c Document,
    area: Rect,
    stats: FrameStats,
    column: Rect,
    out: &'a mut Vec<Effect>,
}

impl<B: TextBackend> Frame<'_, '_, '_, B> {
    fn compose(&mut self, view: &TranscriptView, i: usize, relative: f64) -> Scene {
        let id = BlockId(i as u32);
        let Some(block) = self.doc.block(id) else {
            let height = ((view.heights.top(i + 1) - view.heights.top(i)) * self.ui.scale as f64) as f32;
            return Scene { height, ..Scene::default() };
        };
        let mut cache = cache::take(view.id, block);
        let h = self.area.h;
        let y = relative as f32 * self.ui.scale;
        let mut b = Builder {
            ui: self.ui,
            block,
            meta: self.doc.metas()[i],
            state: &view.state,
            cache: &mut cache,
            stats: &mut self.stats,
            interact: &view.interact,
            context: self.ctx,
            scene: Scene::default(),
            w: self.column.w,
            y: 0.,
            window: y - h..y + 2. * h,
            follow_end: view.following() && i + 1 == self.doc.len(),
            session: view.session,
        };
        b.build();
        let mut scene = b.scene;
        if i == 0 {
            let pad = self.ui.px(12.);
            for item in &mut scene.items {
                item.rect.y += pad;
                if let Some(clip) = &mut item.clip {
                    clip.y += pad
                }
            }
            for bar in &mut scene.bars {
                bar.area.y += pad;
                bar.thumb.y += pad;
            }
            scene.height += pad;
        }
        cache::put(view.id, id, cache);
        self.stats.measured += 1;
        scene
    }

    fn arrange(&mut self, view: &mut TranscriptView) -> Vec<Positioned> {
        let scale = self.ui.scale as f64;
        let screen = self.area.h as f64 / scale;
        let (index, anchor, offset) = match view.state.scroll {
            Scroll::Reading { at, offset } => (at.block.0 as usize, Some(at), offset),
            Scroll::Follow => (self.doc.len() - 1, None, 0.),
        };
        let index = index.min(self.doc.len() - 1);
        let h = &view.heights;
        let estimate = h.top(index + 1) - h.top(index);
        let guess = match anchor {
            None => estimate - screen,
            Some(at) if at.byte == 0 && at.leaf == Leaf::Text => offset,
            Some(at) => {
                let bytes = self.doc.metas()[index].bytes.max(1);
                if view.top >= h.top(index) && view.top < h.top(index + 1) && view.top > 0. {
                    view.top - h.top(index)
                } else {
                    estimate * (at.byte as f64 / bytes as f64).min(1.) + offset
                }
            }
        };
        let mut scene = self.compose(view, index, guess);
        let height = scene.height as f64 / scale;
        view.heights.set(index, height as f32);
        let local = |scene: &Scene| match anchor {
            None => height - screen,
            Some(at) => scene.locate(at).map_or(guess, |y| y as f64 / scale + offset).clamp(-screen, height),
        };
        let mut relative = local(&scene);
        if (relative - guess).abs() > screen && !self.stats.pending && (anchor.is_some() || self.doc.metas()[index].bytes <= 65536) {
            scene = self.compose(view, index, relative);
            relative = local(&scene);
        }
        let mut list = vec![Positioned { index, scene, offset: -relative }];
        let mut bottom = height - relative;
        let mut top = -relative;
        let mut next = index + 1;
        let mut prev = index;
        while next < self.doc.len() && bottom < 2. * screen {
            let scene = self.compose(view, next, -bottom);
            let height = scene.height as f64 / scale;
            view.heights.set(next, height as f32);
            list.push(Positioned { index: next, scene, offset: bottom });
            bottom += height;
            next += 1;
        }
        let correction = if next == self.doc.len() { (screen - bottom).max(0.) } else { 0. };
        while prev > 0 && top + correction > -screen {
            prev -= 1;
            let guess = view.heights.top(prev + 1) - view.heights.top(prev) - top - correction;
            let mut scene = self.compose(view, prev, guess);
            let height = scene.height as f64 / scale;
            if (height - top - correction - guess).abs() > screen && !self.stats.pending {
                scene = self.compose(view, prev, height - top - correction);
            }
            top -= height;
            view.heights.set(prev, height as f32);
            list.push(Positioned { index: prev, scene, offset: top });
        }
        view.max = (view.heights.top(self.doc.len()) - screen).max(0.);
        let wanted = view.heights.top(index) + relative;
        view.top = wanted.clamp(0., view.max);
        for b in &mut list {
            b.offset += wanted - view.top
        }
        list.sort_unstable_by_key(|b| b.index);
        self.stats.keep = prev as u32..next as u32;
        self.stats.visible = view.heights.at(view.top) as u32..(view.heights.at(view.top + (screen - 0.01).max(0.)) + 1) as u32;
        list
    }

    fn paint(&mut self, view: &mut TranscriptView, b: Positioned) {
        let id = BlockId(b.index as u32);
        let x = self.column.x;
        let y = self.area.y + (b.offset * self.ui.scale as f64) as f32;
        let bounds = Rect::new(x, y, self.column.w, b.scene.height);
        let parent = cache::hash((view.id, id));
        let p = self.ui.palette;
        let mut node = Node::new(parent, None, Role::ListItem, format!("{} / {}", id.0 + 1, self.doc.len()), bounds);
        node.focusable = true;
        view.interact.nodes.push(node);
        if self.doc.block(id).is_none() {
            view.interact.missing.push((bounds, id));
            if view.requests.len() < 4096 && view.requests.insert(id.0) {
                let stream = view.scope();
                match self.out.last_mut() {
                    Some(Effect::LoadBlocks { session, stream: s, blocks }) if *session == view.session && *s == stream && blocks.end == id.0 => blocks.end += 1,
                    _ => self.out.push(Effect::LoadBlocks { session: view.session, stream, blocks: id.0..id.0 + 1 }),
                }
            }
            self.ui.gfx.dl.round_rect(Rect::new(x, y + self.ui.px(6.), bounds.w * 0.46, self.ui.px(7.)), p.border, self.ui.px(3.));
            return;
        }
        view.requests.remove(&id.0);
        let cwd = |leaf| match (leaf, self.doc.block(id).map(|b| &b.body)) {
            (Leaf::Operation { index, .. }, Some(Body::Work(g))) => g.operations.get(index as usize).and_then(|op| op.operation.cwd.clone()),
            _ => None,
        };
        for (i, item) in b.scene.items.into_iter().enumerate() {
            let rect = shift(item.rect, x, y);
            let clip = intersect(self.area, item.clip.map_or(self.column, |c| shift(c, x, y)));
            let visible = intersect(rect, clip);
            let key = cache::hash((parent, i));
            let first = self.ui.gfx.dl.instances.len();
            let ui = &mut self.ui;
            let mut action = item.action;
            let mut role = Role::Text;
            let mut name = String::new();
            let mut expanded = None;
            let on = visible.w > 0. && visible.h > 0.;
            match item.draw {
                Draw::Area => {
                    if let Some(Action::Expand(e)) = &action {
                        name = if let Some(index) = e.operation {
                            self.doc.block(id).and_then(|b| if let Body::Work(g) = &b.body { g.operations.get(index as usize) } else { None }).map_or_else(String::new, |r| r.operation.title.chars().take(512).collect())
                        } else {
                            ui.say("Show operations", "Показать операции").to_string()
                        };
                    }
                    if on && ui.hovered(visible) {
                        ui.gfx.dl.round_rect(rect, p.text.alpha(10), ui.px(4.))
                    }
                }
                Draw::Fill(color, radius) => {
                    if on {
                        ui.gfx.dl.round_rect(rect, color, radius)
                    }
                }
                Draw::Border(color, radius) => {
                    if on {
                        ui.gfx.dl.outline(rect, color, radius, ui.px(1.))
                    }
                }
                Draw::Toggle(open, c) => {
                    expanded = Some(open);
                    role = Role::ToggleButton;
                    if on {
                        ui.gfx.dl.chevron((rect.x + rect.w * 0.5, rect.y + rect.h * 0.5), ui.px(8.), if open { 90. } else { 0. }, ui.px(1.), c)
                    }
                }
                Draw::Label(s, font, color) => {
                    if on {
                        ui.label(rect, &s, font, color);
                    }
                    name = s;
                }
                Draw::Button(s, c) => {
                    if on {
                        ui.gfx.dl.round_rect(rect, if ui.hovered(visible) { p.pressed } else { p.hover }, ui.px(5.));
                        ui.label(rect.inset(ui.px(7.), 0.), &s, TextRole::Caption, c);
                    }
                    role = Role::Button;
                    name = s;
                }
                Draw::Picture(pic, src) => {
                    role = Role::Image;
                    name = pic.alt.clone();
                    if on {
                        let info = self.ctx.images.iter().rev().find(|j| j.key == pic.key);
                        let error = info.and_then(|j| j.error.as_deref());
                        if ui.gfx.image(pic.key, rect) {
                            view.interact.images.remove(&pic.key);
                        } else {
                            if error.is_none() && view.interact.images.insert(pic.key) {
                                self.out.push(Effect::DecodeImage { key: pic.key, target: self.ctx.root.target.clone(), base: self.ctx.root.path.to_string(), source: src, max_side: 2048 });
                            }
                            ui.gfx.dl.round_rect(rect, p.code, ui.px(6.));
                            ui.label(rect.inset(ui.px(8.), 0.), error.unwrap_or(&name), TextRole::Caption, p.secondary);
                        }
                    }
                }
                Draw::Control(l) => {
                    name = l.rich.text.clone();
                    if on {
                        l.layout.draw(ui.gfx, &l.rich.text, &l.spans, rect.x, rect.y, 0..l.layout.lines().len())
                    }
                }
                Draw::Text(leaf, l) => {
                    let rich = &l.rich;
                    name = rich.text.chars().take(2048).collect();
                    if l.spans.first().is_some_and(|s| s.style.bold && s.style.px() > ui.style(TextRole::Prose).px()) {
                        role = Role::Heading
                    }
                    if on {
                        let lines = l.layout.lines();
                        let height = l.layout.height() / lines.len().max(1) as f32;
                        let start = ((visible.y - rect.y) / height).floor() as usize;
                        let end = (((visible.bottom() - rect.y) / height).ceil() as usize).min(lines.len());
                        let bytes = lines.get(start).map_or(0, |l| l.range.start)..lines.get(end.saturating_sub(1)).map_or(0, |l| l.range.end);
                        let selection = view.state.selection.map(|(a, b)| selected(id, leaf, (a.min(b), a.max(b))));
                        let mut highlight = |r: Range<usize>, c| {
                            for cell in l.layout.selection(r.start.max(bytes.start)..r.end.min(bytes.end)) {
                                ui.gfx.dl.rect(shift(cell, rect.x, rect.y), c)
                            }
                        };
                        if !self.ctx.find.is_empty() {
                            for range in find(&rich.text[bytes.clone()], self.ctx.find) {
                                highlight(bytes.start + range.start..bytes.start + range.end, p.amber.alpha(90))
                            }
                        }
                        if let Some(s) = selection {
                            highlight(rich.visible(s.start as usize)..rich.visible(s.end as usize), p.selection);
                        }
                        l.layout.draw(ui.gfx, &rich.text, &l.spans, rect.x, rect.y, start..end);
                        for run in rich.runs.iter().filter(|r| r.shown.start < bytes.end && r.shown.end > bytes.start) {
                            if let Some(url) = &run.style.link {
                                for (k, cell) in l.layout.selection(run.shown.start.max(bytes.start)..run.shown.end.min(bytes.end)).into_iter().enumerate() {
                                    let cell = intersect(shift(cell, rect.x, rect.y), clip);
                                    let link_id = cache::hash((key, run.shown.start, k));
                                    view.interact.hits.push(Hit { rect: cell, action: Action::Link(url.to_string(), cwd(leaf)), id: link_id });
                                    let mut node = Node::new(link_id, Some(parent), Role::Link, &rich.text[run.shown.clone()], cell);
                                    node.focusable = true;
                                    view.interact.nodes.push(node);
                                }
                            }
                        }
                        view.interact.texts.push(TextHit { rect, clip, block: id, leaf, laid: l });
                    }
                }
            }
            ui.gfx.dl.confine(first, intersect(rect, clip));
            if let Some(Action::Expand(e)) = &action {
                expanded = Some(view.state.expanded.contains(e));
                role = Role::ToggleButton;
            }
            if action.is_some() && role == Role::Text {
                role = if matches!(action, Some(Action::Edit(..))) { Role::Edit } else { Role::Button }
            }
            if !name.is_empty() || action.is_some() {
                let mut node = Node::new(key, Some(parent), role, name, rect);
                node.expanded = expanded;
                node.focusable = action.is_some();
                view.interact.nodes.push(node);
            }
            if let Some(action) = action.take() {
                view.interact.hits.push(Hit { rect: visible, action, id: key })
            }
        }
        for bar in b.scene.bars {
            let thumb = shift(bar.thumb, x, y);
            self.ui.gfx.dl.round_rect(thumb, p.track, self.ui.px(2.));
            view.interact.bars.push(Bar { thumb, area: shift(bar.area, x, y), ..bar });
        }
    }
}

fn find(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut lower = String::new();
    let mut map = Vec::new();
    for (i, c) in text.char_indices() {
        lower.extend(c.to_lowercase());
        map.resize(lower.len(), i);
    }
    map.push(text.len());
    let q = query.to_lowercase();
    lower.match_indices(&q).map(|(i, _)| map[i]..map[i + q.len()]).collect()
}

impl TranscriptView {
    pub fn frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &mut Document, context: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        if let Some(e) = self.queued.take() {
            out.push(e)
        }
        self.count = doc.len();
        if doc.is_empty() || area.h <= 0. || area.w <= 0. {
            self.release_layout();
            return FrameStats::default();
        }
        context.budget.begin(ui.now);
        let pad = ui.px(if area.w < ui.px(420.) { 12. } else { 20. });
        let w = (area.w - 2. * pad).max(1.).min(ui.px(760.));
        let column = Rect::new((area.x + (area.w - w) / 2.).round(), area.y, w, area.h);
        let metrics = [w, ui.scale, ui.text_scale];
        if self.metrics != metrics || self.heights.len() > doc.len() {
            self.metrics = metrics;
            self.heights = heights::Heights::build(doc.metas(), w / ui.scale, ui.text_scale);
            cache::release(self.id);
        } else {
            self.heights.extend(doc.metas())
        }
        self.interact.questions.update(context.status);
        self.tick(ui, area);
        let it = &mut self.interact;
        it.hits.clear();
        it.missing.clear();
        it.texts.clear();
        it.nodes.clear();
        it.bars.clear();
        let first = ui.gfx.dl.instances.len();
        let mut frame = Frame { ui, area, column, doc, ctx: context, out, stats: FrameStats::default() };
        let list = frame.arrange(self);
        for b in list {
            frame.paint(self, b)
        }
        let mut stats = frame.stats;

        self.interact.pan.retain(|(b, ..), _| stats.keep.contains(&b.0));
        self.interact.images.retain(|key| self.interact.hits.iter().any(|h| matches!(&h.action,Action::Picture(pic) if pic.key==*key)));
        self.interact.loading.retain(|(b, l, from, rev)| stats.keep.contains(&b.0) && context.page(*b, *l, *rev, *from).is_none());
        self.interact.pages.retain(|(b, _), _| stats.keep.contains(&b.0));
        self.interact.more.retain(|(b, _)| stats.keep.contains(&b.0));
        for (&(block, leaf), &from) in &self.interact.pages {
            if let Some(b) = doc.block(block) {
                if context.page(block, leaf, b.revision, from).is_none() && self.interact.loading.insert((block, leaf, from, b.revision)) {
                    out.push(Effect::LoadLeaf { session: self.session, stream: self.scope(), block, leaf, from, limit: 65536 })
                }
            }
        }
        if matches!(self.state.scroll,Scroll::Reading{at,offset} if at.byte==0 && offset>0.) && !stats.pending {
            self.scroll_to(self.top, area, false)
        }
        doc.touch(stats.keep.clone());
        if self.following() {
            self.state.read_until = Some(BlockId(doc.len() as u32 - 1))
        } else if stats.visible.end > 0 {
            self.state.read_until = self.state.read_until.max(Some(BlockId(stats.visible.end - 1)))
        }
        if self.max > 0. {
            let thumb = scene::thumb(area, false, self.top, self.max, ui.scale);
            ui.gfx.dl.round_rect(thumb, if ui.hovered(thumb) { ui.palette.secondary } else { ui.palette.track }, ui.px(3.));
            self.interact.bars.push(Bar { area, thumb, region: None, horizontal: false, max: self.max, position: self.top });
        }
        self.overlay(ui, area, context);
        if stats.pending {
            ui.wake_in(Duration::ZERO)
        }
        if let Some((x, y)) = ui.pointer {
            stats.cursor = self.interact.cursor(x, y)
        }
        ui.gfx.dl.confine(first, area);
        stats
    }
}
