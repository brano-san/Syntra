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

pub(super) struct Idle {
    area: Rect,
    instances: Vec<syntra_gfx::render::Instance>,
    visible: Range<u32>,
    keep: Range<u32>,
    dark: bool,
    pointer: Option<(f32, f32)>,
    y: f32,
}
impl Idle {
    pub fn bytes(&self) -> usize {
        self.instances.capacity() * size_of::<syntra_gfx::render::Instance>()
    }
}

struct Positioned {
    scene: Scene,
    index: usize,
    offset: f64,
}

impl Interactions {
    pub(super) fn node_name(&mut self, id: u64) -> String {
        let Some(node) = self.nodes.get_mut(self.written_nodes).filter(|n| n.id == id) else { return String::new() };
        let mut name = std::mem::take(&mut node.name);
        name.clear();
        name
    }

    pub(super) fn write_node(&mut self, mut node: Node) {
        if node.name.capacity() > 2 * node.name.len().max(512) {
            node.name.shrink_to_fit();
        }
        if let Some(slot) = self.nodes.get_mut(self.written_nodes) {
            *slot = node;
        } else {
            self.nodes.push(node);
        }
        self.written_nodes += 1;
    }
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
                let Some(start) = l.rich.origin() else { continue };
                let end = l.rich.source(l.rich.text.len(), true);
                if start <= byte && (byte < end || (byte == end && at.after)) && l.layout.is_complete() {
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
    search: Search,
    column: Rect,
    out: &'a mut Vec<Effect>,
}

impl<B: TextBackend> Frame<'_, '_, '_, B> {
    fn compose(&mut self, view: &TranscriptView, i: usize, relative: f64) -> Scene {
        let id = BlockId(i as u32);
        let Some(block) = self.doc.block(id) else {
            let height = (view.heights.height(i) * self.ui.scale as f64) as f32;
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
            before_work: self.doc.metas().get(i + 1).is_some_and(|m| m.kind == syntra_core::transcript::BlockKind::Work),
            window: y - h..y + 2. * h,
            follow_end: matches!(view.state.scroll, Scroll::Follow) && i + 1 == self.doc.len(),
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

    fn measure(&self, view: &mut TranscriptView, index: usize, scene: &Scene) -> f64 {
        let height = scene.height as f64 / self.ui.scale as f64;
        if self.doc.block(BlockId(index as u32)).is_some() {
            if self.stats.pending {
                view.heights.update(index, height as f32, false)
            } else {
                view.heights.set(index, height as f32)
            }
        }
        height
    }

    fn arrange(&mut self, view: &mut TranscriptView) -> Vec<Positioned> {
        let scale = self.ui.scale as f64;
        let screen = (self.area.h - self.ui.px(26.)).max(1.) as f64 / scale;
        let (index, anchor, offset) = match view.state.scroll {
            Scroll::Reading { at, offset } => (at.block.0 as usize, Some(at), offset),
            Scroll::Follow => (self.doc.len() - 1, None, 0.),
        };
        let (index, anchor, offset) = if index < self.doc.len() {
            (index, anchor, offset)
        } else {
            let neighbor = self.doc.len() - 1;
            let at = first(BlockId(neighbor as u32));
            view.reveal(at.block);
            (neighbor, Some(at), 0.)
        };
        let estimate = view.heights.height(index);
        let guess = match anchor {
            None => estimate - screen,
            Some(at) if at == first(at.block) => offset,
            Some(at) => {
                let bytes = self.doc.metas()[index].bytes.max(1);
                if let Some((_, local)) = view.scroll.local.filter(|(block, _)| *block == at.block) {
                    local
                } else {
                    estimate * (at.byte as f64 / bytes as f64).min(1.) + offset
                }
            }
        };
        let mut scene = self.compose(view, index, guess);
        let local = |scene: &Scene| {
            let height = scene.height as f64 / scale;
            match anchor {
                None => height - screen,
                Some(at) => scene.locate(at).map_or(guess, |y| y as f64 / scale + offset).clamp(-screen, height),
            }
        };
        let mut relative = local(&scene);
        if (relative - guess).abs() > screen && !self.stats.pending && (anchor.is_some() || self.doc.metas()[index].bytes <= 65536) {
            scene = self.compose(view, index, relative);
            relative = local(&scene);
        }
        let height = self.measure(view, index, &scene);
        let mut list = vec![Positioned { index, scene, offset: -relative }];
        let mut bottom = height - relative;
        let mut top = -relative;
        let mut next = index + 1;
        let mut prev = index;
        while next < self.doc.len() && bottom < 2. * screen {
            let scene = self.compose(view, next, -bottom);
            let height = self.measure(view, next, &scene);
            list.push(Positioned { index: next, scene, offset: bottom });
            bottom += height;
            next += 1;
        }
        let correction = if next == self.doc.len() { (screen - bottom).max(0.) } else { 0. };
        while prev > 0 && top + correction > -screen {
            prev -= 1;
            let guess = view.heights.height(prev) - top - correction;
            let mut scene = self.compose(view, prev, guess);
            let height = scene.height as f64 / scale;
            if (height - top - correction - guess).abs() > screen && !self.stats.pending {
                scene = self.compose(view, prev, height - top - correction);
            }
            top -= self.measure(view, prev, &scene);
            list.push(Positioned { index: prev, scene, offset: top });
        }
        let wanted = view.heights.top(index) + relative;
        view.layout_position(self.area, screen, BlockId(index as u32), relative);
        let last_gap = self.doc.block(BlockId((self.doc.len() - 1) as u32)).map_or(0., |b| scene::gap(&b.body, false));
        let tail = if view.working(self.doc, self.ctx.status).is_some() { self.ui.px(22.) } else { -self.ui.px(last_gap) };
        let end = (view.heights.top(self.doc.len()) - view.scroll.top) * scale + tail as f64;
        view.scroll.end_visible = next == self.doc.len() && end <= self.area.h as f64 + 0.5;
        for b in &mut list {
            b.offset += wanted - view.scroll.top
        }
        list.sort_unstable_by_key(|b| b.index);
        self.stats.keep = prev as u32..next as u32;
        self.stats.visible = view.heights.at(view.scroll.top) as u32..(view.heights.at(view.scroll.top + (self.area.h as f64 / scale - 0.01).max(0.)) + 1) as u32;
        list
    }

    fn paint(&mut self, view: &mut TranscriptView, b: Positioned) {
        let id = BlockId(b.index as u32);
        let x = self.column.x;
        let y = self.area.y + (b.offset * self.ui.scale as f64) as f32;
        let bounds = Rect::new(x, y, self.column.w, b.scene.height);
        let parent = cache::hash((view.id, id));
        let p = self.ui.palette;
        let mut label = view.interact.node_name(parent);
        let _ = write!(label, "{} / {}", id.0 + 1, self.doc.len());
        let mut node = Node::new(parent, None, Role::ListItem, label, bounds);
        node.focusable = true;
        view.interact.write_node(node);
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
            let mut help = None;
            let mut selected_choice = None;
            let on = visible.w > 0. && visible.h > 0.;
            let shape = matches!(item.draw, Draw::Fill(..) | Draw::Border(..));
            let summary_area = matches!(item.draw, Draw::Area) && matches!(action, Some(Action::Expand(Expanded { operation: None, .. })));
            match item.draw {
                Draw::Description(s) => name = s,
                Draw::Area => {
                    if let Some(Action::Expand(e)) = &action {
                        if let (Some(index), Some(Body::Work(group))) = (e.operation, self.doc.block(id).map(|b| &b.body)) {
                            if let Some(record) = group.operations.get(index as usize) {
                                let op = &record.operation;
                                let path = op.paths.first().or_else(|| record.result.changes.first().map(|c| &c.path));
                                help = path.map(|path| work::full(path, op.cwd.as_deref().unwrap_or(&self.ctx.root.path)));
                                name = pick(&op.title, ui.russian).chars().take(512).collect();
                            }
                        } else {
                            name = ui.say("Show operations", "Показать операции").to_string()
                        }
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
                        ui.gfx.dl.outline(rect, color, radius, 1.)
                    }
                }
                Draw::Task(done) => {
                    name = if done { ui.say("Completed", "Выполнено") } else { ui.say("Not completed", "Не выполнено") }.into();
                    if on {
                        let color = if done { p.green } else { p.secondary };
                        ui.gfx.dl.outline(rect, color, ui.px(3.), (rect.w / 10.).max(1.));
                        if done {
                            ui.gfx.dl.check(rect.inset(rect.w * 0.09, rect.h * 0.09), color);
                        }
                    }
                }
                Draw::Toggle(open, c) => {
                    expanded = Some(open);
                    role = Role::ToggleButton;
                    if on {
                        ui.gfx.dl.chevron((rect.x + rect.w * 0.5, rect.y + rect.h * 0.5), ui.px(8.), if open { 90. } else { 0. }, ui.px(1.), c)
                    }
                }
                Draw::Time(ms) => {
                    name = view.interact.node_name(key);
                    let mut date = view.interact.nodes.get_mut(view.interact.written_nodes).filter(|n| n.id == key).and_then(|n| n.help.take()).unwrap_or_default();
                    messages::write_stamp(ms, view.utc_offset_ms, ui.russian, &mut name, &mut date);
                    if on {
                        ui.label(rect, &name, TextRole::Caption, p.secondary);
                    }
                    help = Some(date);
                }
                Draw::Label(s, font, color) => {
                    if on {
                        ui.label(rect, &s, font, color);
                    }
                    name = s;
                }
                Draw::Glyph(icon, mut color) => {
                    if matches!(icon, icons::Glyph::CopyMessage | icons::Glyph::SendAgain) && !ui.hovered(bounds) && view.interact.keyboard.as_ref() != action.as_ref() {
                        color = p.decoration;
                    }
                    if on {
                        icon.draw(ui, rect, color, action.is_some());
                    }
                    if action.is_some() {
                        role = Role::Button;
                        name = view.interact.node_name(key);
                        name.push_str(icon.label(ui.russian));
                        help = Some(name.clone());
                    }
                }
                Draw::Button(s, c) => {
                    if on {
                        ui.gfx.dl.round_rect(rect, if ui.hovered(visible) { p.pressed } else { p.hover }, ui.px(5.));
                        ui.label(rect.inset(ui.px(7.), 0.), &s, TextRole::Caption, c);
                    }
                    role = Role::Button;
                    name = s;
                }
                Draw::Diagram(graph) => {
                    role = Role::Image;
                    name = ui.say("Mermaid flowchart", "Блок-схема Mermaid").into();
                    help = Some(graph.source.clone());
                    if on {
                        graph.draw(ui, rect);
                    }
                }
                Draw::Picture(pic, width, height) => {
                    role = Role::Image;
                    name = pic.alt.clone();
                    if on {
                        let rect = rect.inset((rect.w - width.max(1.)) * 0.5, (rect.h - height.max(1.)) * 0.5);
                        if ui.gfx.image(pic.key, rect) {
                            view.interact.images.remove(&pic.key);
                            let radius = ui.px(7.).min(rect.w.min(rect.h) / 2.);
                            let bg = if self.doc.block(id).is_some_and(|b| matches!(b.body, Body::User { .. })) { p.input } else { p.background };
                            ui.gfx.dl.outline(rect.inset(-radius, -radius), bg, 2. * radius, radius);
                        } else {
                            if view.interact.images.insert(pic.key) {
                                self.out.push(pic.image.decode(pic.key, 640));
                            }
                            ui.gfx.dl.round_rect(rect, p.code, ui.px(6.));
                            let size = ui.px(4.);
                            for i in [-2., 0., 2.] {
                                ui.gfx.dl.circle(Rect::new(rect.x + rect.w * 0.5 + (i - 0.5) * size, rect.y + (rect.h - size) * 0.5, size, size), p.track);
                            }
                        }
                    }
                }
                Draw::Target(label, detail, selected) => {
                    name = label;
                    help = detail;
                    selected_choice = selected;
                    role = match action {
                        Some(Action::Edit(..)) => Role::Edit,
                        Some(Action::Choice(..)) => Role::ToggleButton,
                        _ => Role::Button,
                    };
                    if on && action.is_some() && ui.hovered(visible) {
                        ui.gfx.dl.round_rect(rect, p.text.alpha(15), ui.px(6.))
                    }
                }
                Draw::Control(l) => {
                    if on {
                        l.layout.draw(ui.gfx, &l.rich.text, &l.spans, rect.x, rect.y, 0..l.layout.lines().len())
                    }
                }
                Draw::Text(leaf, l) => {
                    let rich = &l.rich;
                    name = view.interact.node_name(key);
                    if l.formulas.is_empty() {
                        let end = if rich.text.len() <= 2048 { rich.text.len() } else { rich.text.char_indices().nth(2048).map_or(rich.text.len(), |(i, _)| i) };
                        name.push_str(&rich.text[..end]);
                    } else {
                        let mut cursor = 0;
                        for formula in &l.formulas {
                            let shown = &rich.runs[formula.span].shown;
                            name.push_str(&rich.text[cursor..shown.start]);
                            name.push_str(&formula.source);
                            cursor = shown.end;
                        }
                        name.push_str(&rich.text[cursor..]);
                        name.truncate(name.floor_char_boundary(2048.min(name.len())));
                    }
                    if l.spans.first().is_some_and(|s| s.style.bold && s.style.px() > ui.style(TextRole::Prose).px()) {
                        role = Role::Heading
                    }
                    if on {
                        let lines = l.layout.lines();
                        let height = l.layout.height() / lines.len().max(1) as f32;
                        let start = ((visible.y - rect.y) / height).floor() as usize;
                        let end = (((visible.bottom() - rect.y) / height).ceil() as usize).min(lines.len());
                        let bytes = lines.get(start).map_or(0, |l| l.range.start)..lines.get(end.saturating_sub(1)).map_or(0, |l| l.range.end);
                        let selection = view
                            .state
                            .selection
                            .map(|(a, b)| selected(id, leaf, (a.min(b), a.max(b))))
                            .filter(|r| !r.is_empty())
                            .map(|r| rich.visible(r.start as usize)..rich.visible(r.end as usize))
                            .filter(|r| r.start < bytes.end && r.end > bytes.start && !r.is_empty());
                        for run in rich.runs.iter().filter(|r| r.style.code && r.shown.start < bytes.end && r.shown.end > bytes.start) {
                            for cell in l.layout.selection(run.shown.start.max(bytes.start)..run.shown.end.min(bytes.end)) {
                                let pad = ((cell.h - ui.line_height(TextRole::Code)) / 2.).max(0.);
                                let area = shift(cell, rect.x, rect.y).inset(-ui.px(1.), pad);
                                ui.gfx.dl.round_rect(area, p.input, ui.px(4.));
                            }
                        }
                        let mut spans = std::borrow::Cow::Borrowed(l.spans.as_slice());
                        let mut highlight = |r: Range<usize>, c| {
                            let r = r.start.max(bytes.start)..r.end.min(bytes.end);
                            if r.is_empty() {
                                return;
                            }
                            let start = spans.partition_point(|s| s.range.end <= r.start);
                            let end = spans.partition_point(|s| s.range.start < r.end);
                            if spans[start..end].iter().any(|s| s.color != p.text || s.background.is_some()) {
                                for span in &mut spans.to_mut()[start..end] {
                                    span.color = p.text;
                                    span.background = None;
                                }
                            }
                            for cell in l.layout.selection(r) {
                                ui.gfx.dl.rect(shift(cell, rect.x, rect.y), c)
                            }
                        };
                        if !self.ctx.find.is_empty() {
                            for range in self.search.ranges(&rich.text[bytes.clone()]) {
                                highlight(bytes.start + range.start..bytes.start + range.end, p.amber.alpha(90))
                            }
                        }
                        if let Some(s) = selection {
                            highlight(s, if p.dark { Color::rgb(0x324a65) } else { Color::rgb(0xc4d8ef) });
                        }
                        l.layout.draw(ui.gfx, &rich.text, &spans, rect.x, rect.y, start..end);
                        for formula in &l.formulas {
                            let span = &spans[formula.span];
                            if span.range.end <= bytes.start || span.range.start >= bytes.end {
                                continue;
                            }
                            if let Some(cell) = l.layout.selection(span.range.clone()).first() {
                                let metrics = ui.gfx.metrics(span.style);
                                let baseline = rect.y + cell.y + (height + metrics.ascent - metrics.descent) * 0.5;
                                formula.draw(ui, rect.x + cell.x, baseline, span.color);
                            }
                        }
                        for run in rich.runs.iter().filter(|r| r.shown.start < bytes.end && r.shown.end > bytes.start) {
                            if let Some(url) = &run.style.link {
                                let mut first_visible = true;
                                for (k, cell) in l.layout.selection(run.shown.start.max(bytes.start)..run.shown.end.min(bytes.end)).into_iter().enumerate() {
                                    let cell = intersect(shift(cell, rect.x, rect.y), clip);
                                    if cell.w <= 0. || cell.h <= 0. {
                                        continue;
                                    }
                                    let link_id = cache::hash((key, run.shown.start, k));
                                    if ui.hovered(cell) {
                                        ui.gfx.dl.rect(Rect::new(cell.x, cell.bottom() - ui.px(2.), cell.w, ui.px(1.)), p.blue);
                                    }
                                    view.interact.hits.push(Hit { rect: cell, action: Action::Link(url.to_string(), cwd(leaf)), id: link_id });
                                    let mut node = Node::new(link_id, Some(parent), Role::Link, &rich.text[run.shown.clone()], cell);
                                    node.focusable = first_visible;
                                    first_visible = false;
                                    view.interact.write_node(node);
                                }
                            }
                        }
                        view.interact.texts.push(TextHit { local_y: item.rect.y, rect, clip, block: id, leaf, laid: l });
                    }
                }
            }
            ui.gfx.dl.confine(first, if shape { clip } else { intersect(rect, clip) });
            if let Some(Action::Expand(e)) = &action {
                expanded = Some(view.state.expanded.contains(e));
                role = Role::ToggleButton;
            }
            if let Some(Action::FoldFile(block, leaf)) = &action {
                expanded = Some(!view.interact.folded_files.contains(&(*block, *leaf)));
                role = Role::ToggleButton;
            }
            if let Some(Action::CodeOption(region, option)) = &action {
                selected_choice = Some(view.interact.code_options.contains(&(*region, *option)));
                role = Role::ToggleButton;
            }
            if action.is_some() && role == Role::Text && !matches!(action, Some(Action::Timestamp(_))) {
                role = if matches!(action, Some(Action::Edit(..))) { Role::Edit } else { Role::Button }
            }
            if let Some(Action::Link(path, _)) = &action {
                help.get_or_insert_with(|| path.clone());
            }
            if !name.is_empty() || action.is_some() {
                let mut node = Node::new(key, Some(parent), role, name, if on && action.is_some() { visible } else { rect });
                if on && !self.ctx.find.is_empty() && !matches!(role, Role::Text | Role::Heading) && (self.search.contains(&node.name) || help.as_ref().is_some_and(|s| self.search.contains(s))) {
                    ui.gfx.dl.outline(visible, p.amber, ui.px(4.), 1.);
                }
                node.help = help;
                node.selected = selected_choice;
                node.enabled = action.is_some() || !matches!(role, Role::Button);
                node.expanded = expanded;
                node.focusable = on && action.is_some() && !summary_area && !matches!(action, Some(Action::Timestamp(_)));
                view.interact.write_node(node);
            }
            if let Some(action) = action.take() {
                if on && view.interact.keyboard.as_ref() == Some(&action) && !matches!(action, Action::Edit(..)) {
                    ui.gfx.dl.outline(rect.inset(0.5, 0.5), p.focus, ui.px(5.), 1.);
                    ui.gfx.dl.confine(first, clip);
                }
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

struct Search {
    query: String,
    lower: String,
    offsets: Vec<usize>,
}

impl Search {
    fn new(query: &str) -> Self {
        Self { query: query.to_lowercase(), lower: String::new(), offsets: Vec::new() }
    }

    fn contains(&mut self, text: &str) -> bool {
        self.ranges(text).next().is_some()
    }

    fn ranges<'a>(&'a mut self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.lower.clear();
        self.lower.reserve(text.len());
        self.offsets.clear();
        for (i, c) in text.char_indices() {
            self.lower.extend(c.to_lowercase());
            if self.lower.len() != i + c.len_utf8() || !self.offsets.is_empty() {
                if self.offsets.is_empty() {
                    self.offsets.extend(0..i);
                }
                self.offsets.resize(self.lower.len(), i);
            }
        }
        let offsets = &self.offsets;
        self.lower.match_indices(&self.query).map(move |(start, s)| {
            let end = start + s.len();
            if offsets.is_empty() {
                start..end
            } else {
                offsets[start]..text.ceil_char_boundary(offsets[end - 1] + 1)
            }
        })
    }
}

impl TranscriptView {
    fn working(&self, doc: &Document, status: &SessionStatus) -> Option<i64> {
        let turn = status.turn.as_ref()?;
        if self.state.stream.is_some() || turn.interrupting || status.approvals.iter().any(|a| !a.answered) {
            return None;
        }
        if let Some(i) = doc.len().checked_sub(1) {
            let last = doc.block(BlockId(i as u32))?;
            if matches!(last.body, Body::Assistant { complete: false, .. }) || matches!(&last.body, Body::Work(work) if work.operations.iter().rev().any(|op| op.result.status == OperationStatus::Running && !op.operation.background)) {
                return None;
            }
        }
        Some(turn.started_ms)
    }

    fn progress<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, column: Rect, y: f32, start: i64) {
        if let Some(last) = self.last_output {
            let quiet = Duration::from_millis(650);
            let elapsed = ui.now.saturating_duration_since(last);
            if elapsed < quiet {
                ui.wake_in(quiet - elapsed);
                return;
            }
        }
        let elapsed = ui.now_ms.saturating_sub(start).max(0) as u64;
        let seconds = elapsed / 1000;
        let title = ui.say("Working", "Работаю");
        let valid_time = seconds < 365 * 24 * 3600 && ui.now_ms >= start;
        let text = if valid_time { format!("{title} · {seconds}{}", ui.say("s", " с")) } else { title.to_owned() };
        let size = ui.px(6.);
        let rect = Rect::new(column.x, y, column.w, ui.px(22.));
        let dot = Rect::new(column.x, y + (rect.h - size) / 2., size, size);
        let color = ui.palette.secondary;
        let first = ui.gfx.dl.instances.len();
        let opacity = if ui.animate && seconds % 2 == 1 { 155 } else { 255 };
        ui.gfx.dl.circle(dot, color.alpha(opacity));
        ui.label(Rect::new(column.x + ui.px(12.), y, column.w - ui.px(12.), rect.h), &text, TextRole::Control, color);
        ui.gfx.dl.confine(first, column);
        self.interact.nodes.push(Node::new(cache::hash((self.id, "working")), None, Role::Status, text, rect));
        if valid_time {
            ui.wake_in(Duration::from_millis(1000 - elapsed % 1000));
        }
    }

    pub fn frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &mut Document, context: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        if let Some(observer) = FRAME_OBSERVER.get() {
            observer(self.session)
        }
        if let Some(e) = self.queued.take() {
            out.push(e)
        }
        let idle = self.idle.take();
        self.root = context.root.path.clone();
        self.count = doc.len();
        if area.h <= 0. || area.w <= 0. {
            self.release_layout();
            return FrameStats::default();
        }
        context.budget.begin(ui.now);
        let column = ui.reading_column(area);
        let w = column.w;
        let metrics = [w, ui.scale, ui.text_scale, ui.palette.reading_font as f32, ui.palette.line_height as f32];
        let working = self.working(doc, context.status);
        if doc.is_empty() {
            self.release_layout();
            if let Some(start) = working {
                self.progress(ui, column, area.y + ui.px(8.), start);
            }
            return FrameStats::default();
        }
        if let (Some(saved), Some(start)) = (idle, working) {
            if saved.area == area && saved.dark == ui.palette.dark && self.russian == ui.russian && self.metrics == metrics && saved.pointer == ui.pointer && !ui.gfx.atlas_reset && context.find.is_empty() && context.status.approvals.is_empty() {
                ui.gfx.dl.instances.extend_from_slice(&saved.instances);
                if self.interact.nodes.last().is_some_and(|n| n.role == Role::Status) {
                    self.interact.nodes.pop();
                }
                self.progress(ui, column, saved.y, start);
                let stats = FrameStats { visible: saved.visible.clone(), keep: saved.keep.clone(), cursor: ui.pointer.map_or(CursorIcon::Default, |(x, y)| self.interact.cursor(x, y)), ..FrameStats::default() };
                self.idle = Some(saved);
                return stats;
            }
        }
        self.tick(ui, area);
        let rebuild = self.metrics != metrics || self.russian != ui.russian || self.heights.len() > doc.len();
        self.scroll.refresh(&mut self.heights, doc, rebuild);
        if rebuild {
            if self.heights.len() == 0 || self.metrics[1..] != metrics[1..] || self.russian != ui.russian || self.heights.len() > doc.len() {
                self.heights = heights::Heights::build(doc.metas(), w / ui.scale, ui.text_scale);
                cache::release(self.id);
            } else {
                self.heights.rebuild(doc.metas(), w / ui.scale, ui.text_scale);
                cache::rewrap(self.id);
            }
            self.metrics = metrics;
            self.russian = ui.russian;
            self.scroll.pinned &= self.navigator.anchored(&self.state.scroll);
        } else {
            self.heights.extend(doc.metas())
        }
        self.interact.questions.update(context.status);
        let it = &mut self.interact;
        it.hits.clear();
        it.missing.clear();
        it.texts.clear();
        it.written_nodes = 0;
        it.bars.clear();
        let first = ui.gfx.dl.instances.len();
        let mut frame = Frame { ui, area, column, doc, ctx: context, out, stats: FrameStats::default(), search: Search::new(context.find) };
        let list = frame.arrange(self);
        for b in list {
            frame.paint(self, b)
        }
        let mut stats = frame.stats;

        self.interact.pan.retain(|(b, ..), _| stats.keep.contains(&b.0));
        self.interact.images.retain(|key| self.interact.hits.iter().any(|h| matches!(&h.action,Action::Picture(pic) if pic.key==*key)));
        self.interact.loading.retain(|(b, l, from, rev)| stats.keep.contains(&b.0) && context.page(*b, *l, *rev, *from).is_none());
        self.interact.pages.retain(|(b, _), _| stats.keep.contains(&b.0));
        self.interact.diffs.retain(|(b, ..)| stats.keep.contains(&b.0));
        self.interact.folded_files.retain(|(b, _)| stats.keep.contains(&b.0));
        self.interact.code_options.retain(|((b, ..), _)| stats.keep.contains(&b.0));
        self.interact.more.retain(|(b, _)| stats.keep.contains(&b.0));
        for (&(block, leaf), &from) in &self.interact.pages {
            if let Some(b) = doc.block(block) {
                if context.page(block, leaf, b.revision, from).is_none() && self.interact.loading.insert((block, leaf, from, b.revision)) {
                    out.push(Effect::LoadLeaf { session: self.session, stream: self.scope(), block, leaf, from, limit: 65536 })
                }
            }
        }
        if !stats.pending {
            self.refine_anchor()
        }
        doc.touch(stats.keep.clone());
        if self.following() {
            self.state.read_until = Some(BlockId(doc.len() as u32 - 1))
        } else if stats.visible.end > 0 {
            self.state.read_until = self.state.read_until.max(Some(BlockId(stats.visible.end - 1)))
        }
        self.render_bar(ui);
        self.draw_navigator(ui, area, column, doc, context.status, out);
        self.interact.nodes.truncate(self.interact.written_nodes);
        let last_hint = self.interact.hint.take();
        let mut pending_hint = false;
        if self.interact.drag.is_none() && self.interact.pressed.is_none() {
            if let Some((x, y)) = ui.pointer {
                let hovered = self.interact.hits.iter().rev().find(|h| h.rect.contains(x, y));
                let tip = hovered.and_then(|h| match &h.action {
                    Action::Timestamp(_) | Action::CopyMessage(_) | Action::Retry(_) | Action::Agent(_) => self.interact.nodes.iter().find(|n| n.id == h.id)?.help.as_deref(),
                    Action::Link(path, _) => Some(self.interact.nodes.iter().find(|n| n.id == h.id).and_then(|n| n.help.as_deref()).unwrap_or(path.as_str())),
                    Action::Expand(Expanded { operation: Some(_), .. }) | Action::FoldFile(..) | Action::CodeOption(..) | Action::Copy(..) | Action::CopyPath(_) | Action::RawInput(..) => self.interact.nodes.iter().find(|n| n.id == h.id)?.help.as_deref(),
                    _ => None,
                });
                if let (Some(hit), Some(_)) = (hovered, tip) {
                    let start = last_hint.filter(|(id, _)| *id == hit.id).map_or(ui.now, |(_, start)| start);
                    self.interact.hint = Some((hit.id, start));
                    let delay = Duration::from_millis(450).saturating_sub(ui.now.saturating_duration_since(start));
                    if !delay.is_zero() {
                        pending_hint = true;
                        ui.wake_in(delay);
                    }
                }
                if let Some(path) = tip.filter(|_| !pending_hint) {
                    let pad = ui.px(7.);
                    let role = TextRole::Caption;
                    let path = &path[..path.floor_char_boundary(path.len().min(4096))];
                    let width = (ui.measure(path, role).ceil() + pad * 2. + 1.).min(column.w);
                    let spans = [syntra_gfx::paragraph::Span::new(0..path.len(), ui.style(role), ui.palette.text)];
                    let mut text = crate::doc::Paragraph::new(path, &spans, (width - 2. * pad).max(1.), ui.line_height(role), 4. * pad, true);
                    text.layout(ui.gfx);
                    let height = (text.height() + pad).min(area.h);
                    let y = if y - height - 2. * pad >= area.y { y - height - 2. * pad } else { (y + 2. * pad).min(area.bottom() - height) };
                    let tooltip = Rect::new(x.min(column.right() - width).max(column.x), y, width, height);
                    ui.gfx.dl.round_rect(tooltip, ui.palette.pressed, ui.px(5.));
                    text.draw(ui.gfx, tooltip.x + pad, tooltip.y + pad / 2., 0..text.lines().len(), tooltip);
                }
            }
        }
        if stats.pending {
            ui.wake_in(Duration::ZERO)
        }
        if let Some((x, y)) = ui.pointer {
            stats.cursor = self.interact.cursor(x, y)
        }
        ui.gfx.dl.confine(first, area);
        if let Some(start) = working {
            let y = area.y + ((self.heights.top(doc.len()) - self.scroll.top) * ui.scale as f64) as f32;
            if y >= area.y && y < area.bottom() {
                let instances = &ui.gfx.dl.instances[first..];
                if !stats.pending
                    && !pending_hint
                    && !self.navigator.changing()
                    && self.scroll.motion == 0.
                    && self.scroll.settling.is_none()
                    && self.interact.drag.is_none()
                    && self.interact.missing.is_empty()
                    && self.interact.loading.is_empty()
                    && self.interact.images.is_empty()
                    && context.status.approvals.is_empty()
                    && context.find.is_empty()
                    && instances.len() <= 8192
                    && !instances.iter().any(|i| i.texture_id().is_some())
                {
                    self.idle = Some(Idle { area, instances: instances.to_vec(), visible: stats.visible.clone(), keep: stats.keep.clone(), dark: ui.palette.dark, pointer: ui.pointer, y });
                }
                self.progress(ui, column, y, start);
            }
        }
        stats
    }
}
