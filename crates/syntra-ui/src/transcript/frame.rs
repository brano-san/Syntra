use super::*;
use scene::Bar;

fn shift(r: Rect, x: f32, y: f32) -> Rect {
    Rect::new(x + r.x, y + r.y, r.w, r.h)
}
pub(super) fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    Rect::new(x, y, (a.right().min(b.right()) - x).max(0.), (a.bottom().min(b.bottom()) - y).max(0.))
}

pub(super) struct Idle {
    until: Option<Instant>,
    area: Rect,
    instances: Vec<syntra_gfx::render::Instance>,
    visible: Range<u32>,
    keep: Range<u32>,
    dark: bool,
    pointer: Option<(f32, f32)>,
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
        self.operation_anchor
    }
}

impl Interactions {
    fn arrow<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, key: u64, open: bool) -> f32 {
        let target = if open { 90. } else { 0. };
        let (seen, motion) = self.arrows.entry(key).or_insert_with(|| (ui.now, crate::app::Tween::at(target)));
        *seen = ui.now;
        motion.follow(ui, target, 150)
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
    first: usize,
    out: &'a mut Vec<Effect>,
}

impl<B: TextBackend> Frame<'_, '_, '_, B> {
    fn compose(&mut self, view: &TranscriptView, i: usize, relative: f64, from_end: Option<f64>) -> Scene {
        let id = BlockId(i as u32);
        let Some(block) = self.doc.block(id) else {
            let height = (view.heights.height(i) * self.ui.scale as f64) as f32;
            return Scene { height, ..Scene::default() };
        };
        let mut cache = cache::take(view.id, block);
        let h = self.area.h;
        let y = relative as f32 * self.ui.scale;
        let scale = self.ui.scale;
        let mut b = Builder {
            ui: self.ui,
            block,
            meta: self.doc.metas()[i],
            answered: self.doc.answered_question(id),
            state: &view.state,
            cache: &mut cache,
            stats: &mut self.stats,
            interact: &view.interact,
            zone: &view.zone,
            context: self.ctx,
            scene: Scene::default(),
            w: self.column.w,
            y: 0.,
            before_work: self.doc.metas().get(i + 1).is_some_and(|m| m.kind == syntra_core::transcript::BlockKind::Work),
            window: y - h..y + 2. * h,
            viewport_height: h,
            distance_to_end: from_end.map(|v| v as f32 * scale),
            movement: view.scroll.direction as f32 * scale,
            follow_end: matches!(view.state.scroll, Scroll::Follow) && i + 1 == self.doc.len(),
            session: view.session,
        };
        b.build();
        let mut scene = b.scene;
        if let Some(last) = scene.paged.last() {
            cache.pages.tail = scene.height - last.span.end;
        }
        if i == 0 {
            let pad = self.ui.px(12.);
            if let Some(y) = &mut scene.operation_anchor {
                *y += pad;
            }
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
            for page in &mut scene.paged {
                page.offset(pad);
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
        let gap = if view.interact.expanded_content.as_ref().is_some_and(|layout| layout.kind == ContentType::Table) { 0. } else { self.ui.px(26.) };
        let screen = (self.area.h - gap).max(1.) as f64 / scale;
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
        let mut scene = self.compose(view, index, guess, anchor.is_none().then_some(screen));
        let viewport = self.area.h as f64 / scale;
        let local = |scene: &Scene| {
            let height = scene.height as f64 / scale;
            match anchor {
                None => height - screen,
                Some(at) => scene.locate(at).map_or(guess, |y| (y + scene.shift) as f64 / scale + offset).clamp(-viewport, height),
            }
        };
        let mut relative = local(&scene);
        if scene.paged.is_empty() && (relative - guess).abs() > screen && !self.stats.pending && (anchor.is_some() || self.doc.metas()[index].bytes <= 65536) {
            scene = self.compose(view, index, relative, anchor.is_none().then_some(screen));
            relative = local(&scene);
        }
        let height = self.measure(view, index, &scene);
        let mut list = vec![Positioned { index, scene, offset: -relative }];
        let mut bottom = height - relative;
        let mut top = -relative;
        let mut next = index + 1;
        let mut prev = index;
        while next < self.doc.len() && bottom < 2. * screen {
            let scene = self.compose(view, next, -bottom, None);
            let height = self.measure(view, next, &scene);
            list.push(Positioned { index: next, scene, offset: bottom });
            bottom += height;
            next += 1;
        }
        let correction = if next == self.doc.len() { (screen - bottom).max(0.) } else { 0. };
        while prev > 0 && top + correction > -screen {
            prev -= 1;
            let guess = view.heights.height(prev) - top - correction;
            let mut scene = self.compose(view, prev, guess, Some(top + correction));
            let height = scene.height as f64 / scale;
            if scene.paged.is_empty() && (height - top - correction - guess).abs() > screen && !self.stats.pending {
                scene = self.compose(view, prev, height - top - correction, Some(top + correction));
            }
            top -= self.measure(view, prev, &scene);
            list.push(Positioned { index: prev, scene, offset: top });
        }
        let wanted = view.heights.top(index) + relative;
        view.layout_position(self.area, screen, BlockId(index as u32), relative);
        let last_gap = self.doc.block(BlockId((self.doc.len() - 1) as u32)).map_or(0., |b| scene::gap(&b.body, false));
        let visible_height = (self.area.h as f64 + self.ui.px(last_gap) as f64 + 0.5) / scale;
        view.scroll.end_visible_from = view.heights.top(self.doc.len()) - visible_height;
        view.scroll.end_visible = next == self.doc.len() && view.scroll.top >= view.scroll.end_visible_from;
        view.scroll.returned_to_end &= view.scroll.end_visible;
        for b in &mut list {
            b.offset += wanted - view.scroll.painted_top
        }
        list.sort_unstable_by_key(|b| b.index);
        self.stats.keep = prev as u32..next as u32;
        self.stats.visible = view.heights.at(view.scroll.top) as u32..(view.heights.at(view.scroll.top + (self.area.h as f64 / scale - 0.01).max(0.)) + 1) as u32;
        list
    }

    fn author(&self, provider: Option<ProviderKind>, id: BlockId) -> &'static str {
        let ui = &self.ui;
        match self.doc.metas().get(id.0 as usize).map(|meta| meta.kind) {
            Some(BlockKind::User) => ui.say("You", "Вы"),
            Some(BlockKind::Assistant) => provider.map_or(ui.say("Agent", "Агент"), ProviderKind::label),
            Some(BlockKind::Work) => ui.say("Agent actions", "Действия агента"),
            Some(BlockKind::Plan) => ui.say("Plan", "План"),
            Some(BlockKind::Approval) => ui.say("Permission request", "Запрос разрешения"),
            Some(BlockKind::Image) => ui.say("Image", "Изображение"),
            Some(BlockKind::Notice) => ui.say("Notice", "Уведомление"),
            Some(BlockKind::Boundary) => ui.say("History boundary", "Граница истории"),
            None => ui.say("Loading", "Загрузка"),
        }
    }

    fn paint(&mut self, view: &mut TranscriptView, mut b: Positioned) {
        let id = BlockId(b.index as u32);
        if b.scene.expand_prompt {
            view.state.expanded.push(Expanded::new(id, None));
        }
        let x = self.column.x;
        let y = self.area.y + (b.offset * self.ui.scale as f64) as f32;
        let bounds = Rect::new(x, y, self.column.w, b.scene.height);
        let parent = cache::hash((view.id, id));
        let p = self.ui.palette;
        let mut label = view.interact.node_name(parent);
        label.push_str(if view.file { self.ui.say("Document", "Документ") } else { self.author(view.provider, id) });
        let mut node = Node::new(parent, None, Role::ListItem, label, bounds);
        node.focusable = true;
        node.position = Some(SetPosition { index: id.0, size: self.doc.len() as u32 });
        view.interact.write_node(node);
        let missing = self.doc.block(id).is_none();
        let failed = view.failed_blocks.contains(&id.0);
        let refresh = self.doc.output_refresh(id);
        if missing {
            view.interact.missing.push((bounds, id));
        }
        if let Some(at) = refresh.filter(|at| *at > self.ui.now) {
            self.ui.wake_in(at - self.ui.now);
        } else if missing || refresh.is_some() {
            if !failed && view.requests.len() < 4096 && view.requests.insert(id.0) {
                let stream = view.scope();
                match self.out.last_mut() {
                    Some(Effect::LoadBlocks { session, stream: s, blocks }) if *session == view.session && *s == stream && blocks.end == id.0 => blocks.end += 1,
                    _ => self.out.push(Effect::LoadBlocks { session: view.session, stream, blocks: id.0..id.0 + 1 }),
                }
            }
        } else {
            view.requests.remove(&id.0);
        }
        if !missing && failed && refresh.is_some() {
            let h = self.ui.px(26.).min(bounds.h);
            let w = bounds.w.min(self.ui.px(220.));
            let bottom = (self.area.bottom() - y).min(bounds.h);
            let label = self.ui.say("Retry loading", "Повторить загрузку");
            b.scene.items.push(Item { rect: Rect::new(bounds.w - w, (bottom - h).max(0.), w, h), draw: Draw::Button(label.into(), p.text), action: Some(Action::RetryLoad(id)), clip: None });
        } else if missing && failed {
            if !self.stats.visible.contains(&id.0) || id.0 > self.stats.visible.start && view.failed_blocks.contains(&(id.0 - 1)) {
                return;
            }
            let h = self.ui.px(26.).min(bounds.h);
            let top = (self.area.y - y).max(0.);
            let top = if view.failed_blocks.contains(&(id.0 + 1)) { top } else { top.min(bounds.h - h) };
            let rect = Rect::new(0., top, bounds.w.min(self.ui.px(220.)), h);
            let label = self.ui.say("Retry loading", "Повторить загрузку");
            b.scene.items.push(Item { rect, draw: Draw::Button(label.into(), p.text), action: Some(Action::RetryLoad(id)), clip: None });
        } else if missing {
            self.ui.gfx.dl.round_rect(Rect::new(x, y + self.ui.px(6.), bounds.w * 0.46, self.ui.px(7.)), p.border, self.ui.px(3.));
            return;
        }
        let viewport = self.area.y - y..self.area.bottom() - y;
        self.stats.missing_text += b.scene.paged.iter().filter(|page| page.misses(&viewport)).count();
        let cwd = |leaf| match (leaf, self.doc.block(id).map(|b| &b.body)) {
            (Leaf::Operation { index, .. }, Some(Body::Work(g))) => g.operations.get(index as usize).and_then(|op| op.operation.cwd.clone()),
            _ => None,
        };
        let flight = if view.following() && !view.flights.is_empty() {
            self.doc.block(id).and_then(|block| {
                let Body::User { key, delivery, answers: None, .. } = &block.body else { return None };
                if matches!(delivery, syntra_core::transcript::Delivery::Rejected | syntra_core::transcript::Delivery::Unconfirmed) {
                    return None;
                }
                let index = view.flights.iter().position(|f| !f.queued && f.message == *key)?;
                let target = b.scene.items.get(1)?.rect;
                Some((index, self.ui.gfx.dl.instances.len() - self.first, shift(target, x, y)))
            })
        } else {
            None
        };
        let body = b.scene.bars.iter().find(|b| b.region.is_some_and(|r| r.2 == usize::MAX)).copied();
        let activity_selection = b.scene.work_selection;
        for (i, item) in b.scene.items.into_iter().enumerate() {
            if (body.is_none() || item.action.is_none()) && item.clip.is_some_and(|clip| clip.h <= 0. || item.rect.y >= clip.bottom() || item.rect.bottom() <= clip.y) {
                continue;
            }
            let rect = shift(item.rect, x, y);
            let clip = item.clip.map_or(self.column, |c| intersect(self.column, shift(c, x, y)));
            let visible = intersect(rect, clip);
            let reach = |r: Rect| item.clip.map_or(r, |c| intersect(r, shift(c, x, y)));
            let key = item.action.as_ref().map_or_else(|| cache::hash((parent, i)), |action| action.key(parent, i));
            if let Some(bar) = body.filter(|_| item.clip.is_some() && item.action.is_some()) {
                if let Some(region) = bar.region {
                    let delta = (item.rect.bottom() - bar.area.bottom()).max(0.) + (item.rect.y - bar.area.y).min(0.);
                    let position = (bar.position as f32 + delta).clamp(0., bar.max as f32);
                    view.interact.approval_reveal.push((key, region, position));
                }
            }
            let first = self.ui.gfx.dl.instances.len();
            let ui = &mut self.ui;
            let mut action = item.action;
            let mut role = Role::Text;
            let mut name = String::new();
            let mut expanded = None;
            let mut help = None;
            let mut selected_choice = None;
            let mut answer = None;
            let on = visible.w > 0. && visible.h > 0.;
            let shape = matches!(item.draw, Draw::Fill(..) | Draw::Border(..));
            let summary_area = matches!(item.draw, Draw::Area) && matches!(action, Some(Action::Expand(Expanded { operation: None, .. })));
            match item.draw {
                Draw::Prompt(open, fraction) => {
                    name = prompts::label(ui, open).to_owned();
                    if on {
                        prompts::draw_control(ui, rect, &name, fraction);
                    }
                }
                Draw::Fade(amount) => {
                    if on {
                        prompts::fade(ui, rect, amount);
                    }
                }
                Draw::Description(s) => name = s,
                Draw::Area => {
                    if let Some(Action::Expand(e)) = &action {
                        if let (Some(index), Some(Body::Work(group))) = (e.operation, self.doc.block(id).map(|b| &b.body)) {
                            if let Some(record) = group.operations.get(index as usize) {
                                let op = &record.operation;
                                let path = op.paths.first().or_else(|| record.result.changes.first().map(|c| &c.path));
                                help = path.map(|path| work::full(path, op.cwd.as_deref().unwrap_or(&self.ctx.root.path)));
                                name = if work::is_sleep(op) { work::row_title(record, &self.ctx.root.path, ui.russian) } else { work::title(op, &self.ctx.root.path, ui.russian).chars().take(512).collect() };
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
                Draw::Toggle(open, c) | Draw::Disclosure(open, _, c) => {
                    expanded = Some(open);
                    role = Role::ToggleButton;
                    if on {
                        let angle = match item.draw {
                            Draw::Disclosure(_, t, _) => 90. * t,
                            _ => view.interact.arrow(ui, key, open),
                        };
                        ui.gfx.dl.chevron((rect.x + rect.w * 0.5, rect.y + rect.h * 0.5), ui.px(8.), angle, ui.px(1.), c)
                    }
                }
                Draw::TurnSummary(text, open) => {
                    name = text;
                    if on {
                        let c = if ui.hovered(visible) { p.text } else { p.secondary };
                        let arrow = ui.px(18.);
                        let label = Rect::new(rect.x, rect.y, (rect.w - arrow).max(0.), rect.h);
                        ui.change_label(label, &name, TextRole::Caption, c);
                        let angle = view.interact.arrow(ui, key, open);
                        ui.gfx.dl.chevron((rect.right() - arrow / 2., rect.y + rect.h / 2.), ui.px(8.), angle, ui.px(1.), c);
                    }
                }
                Draw::ChangeSummary(text) => {
                    if on {
                        ui.change_label(rect, &text, TextRole::Caption, p.secondary);
                    }
                    name = text;
                }
                Draw::Time(ms) => {
                    name = view.interact.node_name(key);
                    let mut date = view.interact.nodes.get_mut(view.interact.written_nodes).filter(|n| n.id == key).and_then(|n| n.help.take()).unwrap_or_default();
                    messages::write_stamp(ms, view.zone.offset(ms), ui.russian, &mut name, &mut date);
                    if on {
                        ui.label(rect, &name, TextRole::Caption, p.secondary);
                    }
                    help = Some(date);
                }
                Draw::Signed(s, color) => {
                    if on {
                        ui.signed_count(rect, &s, color);
                    }
                    name = s;
                }
                Draw::Label(s, font, color) => {
                    if on {
                        ui.label(rect, &s, font, color);
                    }
                    name = s;
                }
                Draw::Glyph(icon, color) => {
                    if on {
                        icon.draw(ui, rect, color, action.is_some());
                    }
                    if action.is_some() {
                        role = Role::Button;
                        name = view.interact.node_name(key);
                        if let Some(Action::CopyPreview((_, _, base), _)) = action {
                            name.push_str(if base == 0 { ui.say("Copy command", "Копировать команду") } else { ui.say("Copy scope", "Копировать область действия") });
                            help = Some(ui.say("Scroll with arrows or Page Up and Page Down. Enter copies the full text.", "Стрелки и Page Up/Down прокручивают текст. Enter копирует его целиком.").into());
                        } else {
                            name.push_str(icon.label(ui.russian));
                            help = Some(name.clone());
                        }
                    }
                }
                Draw::Button(s, c) => {
                    let permissions = matches!(action, Some(Action::ApprovalMode(_)));
                    if on {
                        ui.gfx.dl.round_rect(rect, if ui.hovered(visible) { p.pressed } else { p.hover }, ui.px(5.));
                        let mut label = rect.inset(ui.px(7.), 0.);
                        if permissions {
                            label.w = (label.w - ui.px(16.)).max(0.);
                        }
                        ui.label(label, &s, TextRole::Caption, c);
                    }
                    role = Role::Button;
                    name = if permissions { format!("{} · {s}", ui.say("Request", "Запрос")) } else { s };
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
                                let side = if matches!(pic.image.source, ImageSource::Stored { .. }) { 480 } else { 640 };
                                self.out.push(pic.image.decode(pic.key, side));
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
                        Some(Action::Edit(id, q)) => {
                            let plain = self.doc.block(id).is_some_and(|block| matches!(&block.body, Body::Approval { request, .. } if matches!(&request.subject, ApprovalSubject::Questions(items) if items.get(q).is_some_and(|item| !item.secret))));
                            if on && plain {
                                view.interact.questions.draw(ui, id, q, rect, &name);
                                answer = Some((id, q));
                            }
                            Role::Edit
                        }
                        Some(Action::Choice(..)) => Role::ToggleButton,
                        _ => Role::Button,
                    };
                    if on && action.is_some() && ui.hovered(visible) {
                        let pressed = view.interact.pressed.as_ref().is_some_and(|(a, ..)| Some(a) == action.as_ref());
                        ui.gfx.dl.round_rect(rect, p.text.alpha(if pressed { 42 } else { 18 }), ui.px(6.))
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
                        self.stats.visible_text += 1;
                        let lines = l.layout.lines();
                        let height = l.layout.height() / lines.len().max(1) as f32;
                        let start = ((visible.y - rect.y) / height).floor() as usize;
                        let end = (((visible.bottom() - rect.y) / height).ceil() as usize).min(lines.len());
                        let bytes = lines.get(start).map_or(0, |l| l.range.start)..lines.get(end.saturating_sub(1)).map_or(0, |l| l.range.end);
                        let selection = view
                            .state
                            .selection
                            .map(|(a, b)| match &activity_selection {
                                Some(spans) => spans.iter().find(|span| span.includes(leaf, rich.source(0, false) as u64)).map_or(0..0, |span| span.range.clone()),
                                None => selected(id, leaf, (a.min(b), a.max(b))),
                            })
                            .filter(|r| !r.is_empty())
                            .map(|r| rich.visible(r.start as usize)..rich.visible(r.end as usize))
                            .filter(|r| r.start < bytes.end && r.end > bytes.start && !r.is_empty());
                        for run in rich.runs.iter().filter(|r| r.style.code && r.shown.start < bytes.end && r.shown.end > bytes.start) {
                            for cell in l.layout.selection(run.shown.start.max(bytes.start)..run.shown.end.min(bytes.end)) {
                                let metrics = ui.gfx.metrics(cache::code_font(ui));
                                let baseline = l.layout.baseline(metrics);
                                let top = (baseline - metrics.ascent - ui.px(1.)).max(0.);
                                let bottom = (baseline + metrics.descent + ui.px(1.)).min(cell.h);
                                let area = Rect::new(rect.x + cell.x - ui.px(1.), rect.y + cell.y + top, cell.w + ui.px(2.), bottom - top);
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
                        } else if let Some(range) = view.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)) {
                            highlight(rich.visible(range.start)..rich.visible(range.end), p.amber.alpha(90));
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
                                let segments = l.layout.selection(run.shown.start.max(bytes.start)..run.shown.end.min(bytes.end));
                                let hovered = segments.iter().any(|cell| ui.hovered(intersect(shift(*cell, rect.x, rect.y), clip)));
                                for (k, cell) in segments.into_iter().enumerate() {
                                    let whole = shift(cell, rect.x, rect.y);
                                    let cell = intersect(whole, clip);
                                    if cell.w <= 0. || cell.h <= 0. {
                                        continue;
                                    }
                                    let link_id = cache::hash((key, run.shown.start, k, url));
                                    if hovered {
                                        ui.gfx.dl.rect(Rect::new(cell.x, cell.bottom() - ui.px(2.), cell.w, ui.px(1.)), p.blue);
                                    }
                                    view.interact.hits.push(Hit { rect: cell, reach: reach(whole), action: Action::Link(url.to_string(), cwd(leaf)), id: link_id });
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
            if let Some(Action::TurnDetails(block)) = &action {
                expanded = Some(view.interact.turn_details == Some(*block));
                role = Role::ToggleButton;
            }
            if let Some(Action::ImageDetails(block)) = &action {
                expanded = Some(view.interact.image_details == Some(*block));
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
                help.get_or_insert_with(|| visible_controls(path.clone()));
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
                if let Some(editor) = answer.and_then(|answer| view.interact.questions.editor(answer)) {
                    editor.describe(&mut node, 16384);
                }
                node.focusable = on && action.is_some() && !summary_area && !matches!(action, Some(Action::Timestamp(_)));
                view.interact.write_node(node);
            }
            if let Some(action) = action.take() {
                if on && view.interact.keyboard.as_ref() == Some(&action) && !matches!(action, Action::Edit(..)) {
                    ui.gfx.dl.outline(rect.inset(0.5, 0.5), p.focus, ui.px(5.), 1.);
                    ui.gfx.dl.confine(first, clip);
                }
                view.interact.hits.push(Hit { rect: visible, reach: reach(rect), action, id: key })
            }
        }
        for (leaf, position, sy) in b.scene.outputs {
            view.interact.outputs.insert((id, leaf), position);
            if let Some(pan) = view.interact.pan.get_mut(&(id, leaf, 0)) {
                pan.1 = sy;
            }
        }
        if let Some((index, start, target)) = flight {
            view.flights[index].target = Some((start..self.ui.gfx.dl.instances.len() - self.first, target));
        }
        for bar in b.scene.bars {
            let mut thumb = shift(bar.thumb, x, y);
            if view.interact.expanded_content.is_some() && bar.horizontal && thumb.bottom() > self.area.bottom() {
                thumb.y = self.area.bottom() - thumb.h;
            }
            self.ui.gfx.dl.round_rect(thumb, p.track, self.ui.px(2.));
            let bar = Bar { thumb, area: shift(bar.area, x, y), ..bar };
            view.refresh_nested_drag(bar);
            view.interact.bars.push(bar);
        }
    }
}

pub(crate) struct Search {
    query: String,
    lower: String,
    offsets: Vec<usize>,
}

impl Search {
    pub(crate) fn new(query: &str) -> Self {
        Self { query: query.to_lowercase(), lower: String::new(), offsets: Vec::new() }
    }

    fn contains(&mut self, text: &str) -> bool {
        self.ranges(text).next().is_some()
    }

    pub(crate) fn ranges<'a>(&'a mut self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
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
    pub fn frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &mut Document, context: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        let stats = self.content_frame(ui, area, doc, context, out);
        self.paint_progress(ui, area, doc, context.status);
        stats
    }

    pub(crate) fn content_frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &mut Document, context: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        if let Some(observer) = FRAME_OBSERVER.get() {
            observer(self.session)
        }
        self.column_frame(ui, area, ui.reading_column(area), doc, context, out)
    }

    pub(crate) fn column_frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, column: Rect, doc: &mut Document, context: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        if let Some(e) = self.queued.take() {
            out.push(e)
        }
        let idle = self.idle.take();
        let middle_tick = std::mem::take(&mut self.scroll.middle_tick);
        self.root = context.root.path.clone();
        self.count = doc.len();
        if area.h <= 0. || area.w <= 0. {
            self.release_layout();
            return FrameStats::default();
        }
        context.budget.begin(ui.now);
        if self.interact.disclosure.is_some_and(|(_, since)| !ui.animate || ui.now.saturating_duration_since(since) >= Duration::from_millis(160)) {
            self.interact.disclosure = None;
        }
        let working = self.working(context.status);
        if working.is_none() {
            self.progress = None;
        }
        let column = Rect { h: area.h, ..column };
        let w = column.w;
        let metrics = [w, ui.scale, ui.text_scale, ui.palette.reading_font as f32, ui.palette.line_height as f32, f32::from(ui.palette.collapse_prompts), ui.gfx.font_revision() as f32];
        if doc.is_empty() || area.h <= 0. {
            self.release_layout();
            return FrameStats::default();
        }
        if let (Some(saved), Some(_)) = (idle, working) {
            if saved.until.is_none_or(|end| ui.now < end)
                && saved.area == area
                && saved.dark == ui.palette.dark
                && self.russian == ui.russian
                && self.detail == ui.activity_detail
                && self.metrics == metrics
                && saved.pointer == ui.pointer
                && !ui.gfx.atlas_reset
                && context.find.is_empty()
                && context.status.approvals.is_empty()
            {
                ui.gfx.dl.instances.extend_from_slice(&saved.instances);
                let stats = FrameStats { visible: saved.visible.clone(), keep: saved.keep.clone(), cursor: ui.pointer.map_or(CursorIcon::Default, |(x, y)| self.interact.cursor(x, y)), ..FrameStats::default() };
                if let Some(end) = saved.until {
                    ui.wake_in(end.saturating_duration_since(ui.now));
                }
                self.idle = Some(saved);
                return stats;
            }
        }
        let selecting = self.tick(ui, area);
        let detail_changed = self.detail != ui.activity_detail;
        if detail_changed {
            self.detail = ui.activity_detail;
            self.interact.disclosure = None;
        }
        let rebuild = detail_changed || self.metrics != metrics || self.russian != ui.russian || self.heights.len() > doc.len();
        self.scroll.refresh(&mut self.heights, doc, rebuild);
        if rebuild {
            if detail_changed || self.heights.len() == 0 || self.metrics[1..] != metrics[1..] || self.russian != ui.russian || self.heights.len() > doc.len() {
                self.heights = heights::Heights::build(doc.metas(), w / ui.scale, ui.text_scale, ui.palette.collapse_prompts);
                cache::release(self.id);
            } else {
                self.heights.rebuild(doc.metas(), w / ui.scale, ui.text_scale);
                cache::rewrap(self.id);
            }
            self.heights.restore_expanded(doc.metas(), &self.state.expanded);
            self.metrics = metrics;
            self.russian = ui.russian;
            self.scroll.pinned &= self.navigator.anchored(&self.state.scroll);
        } else {
            self.heights.extend(doc.metas())
        }
        self.update_prompt_search(ui, doc);
        self.interact.questions.update(context.status);
        let it = &mut self.interact;
        it.hits.clear();
        it.approval_reveal.clear();
        it.missing.clear();
        it.texts.clear();
        it.written_nodes = 0;
        it.bars.clear();
        let first = ui.gfx.dl.instances.len();
        for f in &mut self.flights {
            f.target = None;
        }
        let mut frame = Frame { first, ui, area, column, doc, ctx: context, out, stats: FrameStats::default(), search: Search::new(context.find) };
        let diagnostics = syntra_gfx::diagnostics::active().then(|| (Instant::now(), frame.ui.gfx.glyph_entries(), self.scroll.direction));
        let list = frame.arrange(self);
        for b in list {
            frame.paint(self, b)
        }
        let mut stats = frame.stats;
        if let Some(drag) = selecting {
            let before = self.state.selection;
            self.extend_drag(drag, doc, context);
            if before != self.state.selection {
                ui.animate();
            }
        }
        if let Some((start, glyphs, movement_px)) = diagnostics {
            syntra_gfx::diagnostics::transcript(
                self.id,
                self.session.0,
                syntra_gfx::diagnostics::Transcript {
                    visible_messages: stats.visible.len(),
                    visible_text: stats.visible_text,
                    missing_text: stats.missing_text,
                    layout_hits: stats.layout_hits,
                    layout_misses: stats.layout_misses,
                    layout_bytes: stats.layout_bytes,
                    glyph_misses: ui.gfx.glyph_entries().saturating_sub(glyphs),
                    pending_jobs: self.requests.len() + self.interact.loading.len() + self.interact.images.len() + usize::from(stats.pending),
                    movement_px,
                    prep_us: start.elapsed().as_micros() as u64,
                    invalidation: if rebuild {
                        "metrics"
                    } else if movement_px != 0. {
                        "scroll"
                    } else if stats.pending {
                        "pending"
                    } else {
                        "redraw"
                    },
                },
            )
        }

        self.interact.arrows.retain(|_, (seen, _)| *seen == ui.now);
        self.interact.pan.retain(|(b, ..), _| stats.keep.contains(&b.0));
        self.interact.outputs.retain(|(b, _), _| stats.keep.contains(&b.0));
        self.interact.images.retain(|key| self.interact.hits.iter().any(|h| matches!(&h.action,Action::Picture(pic) if pic.key==*key)));
        self.interact.loading.retain(|(b, l, from, rev)| stats.keep.contains(&b.0) && context.page(*b, *l, *rev, *from).is_none());
        self.interact.pages.retain(|(b, _), _| stats.keep.contains(&b.0));
        self.interact.diffs.retain(|(b, ..)| stats.keep.contains(&b.0));
        self.interact.folded_files.retain(|(b, _)| stats.keep.contains(&b.0));
        self.interact.code_options.retain(|((b, ..), _)| stats.keep.contains(&b.0));
        self.interact.more.retain(|(b, _)| stats.keep.contains(&b.0));
        let stream = self.scope();
        for (&(block, leaf), page) in &mut self.interact.pages {
            if let Some(b) = doc.block(block) {
                let from = page.from;
                if context.page(block, leaf, b.revision, from).is_some() {
                    page.revision = b.revision;
                    page.failed = false;
                } else if !page.failed && self.interact.loading.insert((block, leaf, from, b.revision)) {
                    out.push(Effect::LoadLeaf { session: self.session, stream: stream.clone(), block, leaf, from, limit: 65536 })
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
        self.count_replies(doc);
        self.render_bar(ui);
        self.draw_navigator(ui, area, doc, context.status, out);
        self.interact.nodes.truncate(self.interact.written_nodes);
        let last_hint = self.interact.hint.take();
        let mut pending_hint = false;
        if self.interact.drag.is_none() && self.interact.pressed.is_none() {
            if let Some((x, y)) = ui.pointer {
                let hovered = self.interact.hits.iter().rev().find(|h| h.rect.contains(x, y));
                let tip = hovered.and_then(|h| match &h.action {
                    Action::Timestamp(_) | Action::CopyMessage(_) | Action::Retry(_) | Action::Agent(_) => self.interact.nodes.iter().find(|n| n.id == h.id)?.help.as_deref(),
                    Action::Link(path, _) => Some(self.interact.nodes.iter().find(|n| n.id == h.id).and_then(|n| n.help.as_deref()).unwrap_or(path.as_str())),
                    Action::FoldFile(..) | Action::CopyTable(..) | Action::Enlarge(..) | Action::CodeOption(..) | Action::Copy(..) | Action::CopyPreview(..) | Action::CopyPath(_) | Action::RawInput(..) => {
                        self.interact.nodes.iter().find(|n| n.id == h.id)?.help.as_deref()
                    }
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
        self.interact.draw_metrics(ui, doc, area);
        if self.approach_answer(area) {
            ui.animate()
        }
        if stats.pending {
            ui.wake_in(Duration::ZERO)
        }
        if let Some((x, y)) = ui.pointer {
            stats.cursor = self.interact.cursor(x, y)
        }
        ui.gfx.dl.confine(first, area);
        if working.is_some() && !middle_tick {
            let instances = &ui.gfx.dl.instances[first..];
            if !stats.pending
                && !pending_hint
                && self.interact.metrics.is_none()
                && !self.navigator.changing()
                && self.scroll.pan.is_none()
                && !self.scroll.glide.moving()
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
                self.idle = Some(Idle { area, until: ui.next_frame.and_then(|delay| ui.now.checked_add(delay)), instances: instances.to_vec(), visible: stats.visible.clone(), keep: stats.keep.clone(), dark: ui.palette.dark, pointer: ui.pointer });
            }
        }
        stats
    }
}
