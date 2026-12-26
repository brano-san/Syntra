use super::*;
use melro_core::command::{Answers, AgentCommand, CommandEnvelope};
use melro_core::transcript::Delivery;
use melro_gfx::input::Key;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Questions {
    chosen: HashMap<(BlockId, usize), Vec<usize>>,
    input: HashMap<(BlockId, usize), String>,
    sent: HashMap<BlockId, (ApprovalId, bool)>,
    focus: Option<(BlockId, usize)>,
}

impl Questions {
    pub fn clear(&mut self, block: BlockId) {
        self.chosen.retain(|(b, _), _| *b != block);
        self.input.retain(|(b, _), _| *b != block);
        self.sent.remove(&block);
        if self.focus.is_some_and(|(b, _)| b == block) {
            self.focus = None
        }
    }

    pub fn update(&mut self, status: &SessionStatus) {
        self.sent.retain(|_, (id, seen)| {
            let Some(p) = status.approvals.iter().find(|p| p.request.id == *id) else { return false };
            if p.answered {
                *seen = true;
                true
            } else {
                !*seen
            }
        });
    }

    pub fn replace(&mut self, block: BlockId, index: usize, value: &str) {
        if self.focus == Some((block, index)) && value.len() <= 16384 {
            self.input.insert((block, index), value.to_owned());
        }
    }
    pub fn blur(&mut self) {
        self.focus = None
    }
    pub fn handle(&mut self, e: &Event) -> bool {
        let Some(key) = self.focus else { return false };
        match e {
            Event::Text(s) => {
                let text = self.input.entry(key).or_default();
                if text.len() + s.len() <= 16384 {
                    text.push_str(s)
                }
            }
            Event::Key { key: Key::Backspace, pressed: true, .. } => {
                if let Some(text) = self.input.get_mut(&key) {
                    text.truncate(text.grapheme_indices(true).next_back().map_or(0, |(i, _)| i))
                }
            }
            Event::Key { key: Key::Escape | Key::Enter, pressed: true, .. } => self.blur(),
            _ => return false,
        }
        true
    }

    pub fn choose(&mut self, block: &Block, q: usize, index: Option<usize>) {
        let Body::Approval { request: ApprovalRequest { subject: ApprovalSubject::Questions(items), .. }, resolution: None, .. } = &block.body else { return };
        let Some(item) = items.get(q) else { return };
        let key = (block.id, q);
        let chosen = self.chosen.entry(key).or_default();
        if let Some(index) = index {
            if index >= item.choices.len() {
                return;
            }
            if !item.multiple {
                chosen.clear();
                self.input.remove(&key);
            }
            if chosen.contains(&index) {
                chosen.retain(|i| *i != index)
            } else {
                chosen.push(index)
            }
        } else if item.free_text {
            if !item.multiple {
                chosen.clear()
            }
            self.focus = Some(key);
        }
    }

    fn answers(&self, block: BlockId, questions: &[Question]) -> Option<Answers> {
        let mut result = Answers::default();
        for (i, q) in questions.iter().enumerate() {
            let key = (block, i);
            let mut selected = Vec::new();
            for c in self.chosen.get(&key).into_iter().flatten() {
                selected.push(q.choices.get(*c)?.label.clone())
            }
            if let Some(s) = self.input.get(&key).filter(|s| !s.trim().is_empty()) {
                selected.push(s.clone())
            }
            if selected.is_empty() {
                return None;
            }
            result.0.insert(q.id.clone(), selected);
        }
        Some(result)
    }

    pub fn reply(&mut self, block: &Block, id: ApprovalId, i: usize, status: &SessionStatus, session: SessionId) -> Option<Effect> {
        let Body::Approval { request, resolution: None, .. } = &block.body else { return None };
        if self.sent.contains_key(&block.id) || id != request.id || !ready(status, request, block.id) {
            return None;
        }
        let option = request.options.get(i)?;
        let answers = match (&request.subject, &option.kind) {
            (ApprovalSubject::Questions(questions), ApprovalChoice::Answer) => self.answers(block.id, questions)?,
            _ => Answers::default(),
        };
        self.clear(block.id);
        self.sent.insert(block.id, (id, false));
        Some(Effect::Agent(CommandEnvelope { session, connection: id.connection, command: AgentCommand::ResolveApproval { id, option: option.id.clone(), answers, note: None } }))
    }
}

fn ready(status: &SessionStatus, request: &ApprovalRequest, block: BlockId) -> bool {
    status.connection == Some(request.id.connection) && status.approvals.iter().any(|p| p.block == block && !p.answered && p.request == *request)
}

fn option_name(option: &ApprovalOption, ru: bool) -> String {
    let say = |en, rus| if ru { rus } else { en };
    let mut name = match &option.kind {
        ApprovalChoice::AllowOnce => say("Allow once", "Разрешить").to_string(),
        ApprovalChoice::AllowSession => say("Allow in session", "Разрешить в сессии").to_string(),
        ApprovalChoice::AllowRule { rule } => format!("{} {rule}", say("Allow rule", "Разрешить правило")),
        ApprovalChoice::AllowMode { mode, destination } => format!("{} {mode} · {destination}", say("Allow mode", "Разрешить режим")),
        ApprovalChoice::Grant { access, whole_session } => format!("{access} · {}", if *whole_session { say("Full session", "На всю сессию") } else { say("Once", "Один раз") }),
        ApprovalChoice::Deny => say("Deny", "Отклонить").to_string(),
        ApprovalChoice::DenyAndStop => say("Deny and stop", "Отклонить и остановить").to_string(),
        ApprovalChoice::Answer => say("Answer", "Ответить").to_string(),
    };
    if let Some(detail) = &option.detail {
        name.push_str(" · ");
        name.push_str(detail)
    }
    name
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn picture(&mut self, image: ImageSource, alt: &str, x: f32, w: f32, index: usize) {
        let key = cache::hash((self.session, &self.state.stream, self.block.id, self.block.revision, index));
        let info = self.context.images.iter().rev().find(|j| j.key == key);
        let ratio = info.map_or(1.6, |j| j.width.max(1) as f32 / j.height.max(1) as f32);
        let width = w.min(self.px(280.)).min(self.px(156.) * ratio);
        let height = width / ratio;
        let path = match &image {
            ImageSource::Path(s) => Some(s.clone()),
            _ => None,
        };
        let pic = scene::Picture { key, path, alt: if alt.is_empty() { self.say("Image", "Изображение").into() } else { alt.into() } };
        self.item(Rect::new(x, self.y, width, height), Draw::Picture(pic.clone(), image), Some(Action::Picture(pic)));
        self.y += height + self.px(4.);
    }

    pub fn card(&mut self, body: &Body) {
        let p = self.ui.palette;
        let block = self.block.id;
        let role = TextRole::Control;
        let gap = self.px(10.);
        match body {
            Body::User { text, attachments, delivery, .. } => {
                let max = self.w * 0.85;
                let width = if text.len() < 120 && attachments.is_empty() { (self.ui.measure(text, TextRole::Prose) + 2. * gap + 1.).max(self.px(40.)).min(max) } else { max };
                let x = self.w - width;
                self.item(Rect::new(x, 0., width, 0.), Draw::Fill(p.input, self.px(12.)), None);
                self.y = gap;
                if !text.is_empty() {
                    self.plain(text, TextRole::Prose, p.text, x + gap, width - 2. * gap, 0)
                }
                for (i, a) in attachments.iter().enumerate() {
                    let path = a.source.path.to_string();
                    if a.image {
                        self.picture(ImageSource::Path(path.clone()), &path, x + gap, width - 2. * gap, i)
                    } else {
                        let h = self.px(22.);
                        self.item(Rect::new(x + gap, self.y, width - 2. * gap, h), Draw::Label(path.clone(), role, p.blue), Some(Action::Link(path, None)));
                        self.y += h;
                    }
                }
                self.y += gap;
                self.scene.items[0].rect.h = self.y;
                let state = match delivery {
                    Delivery::Queued => Some((self.say("Waiting to send", "Ожидает отправки"), p.secondary)),
                    Delivery::Sent => Some((self.say("Sent", "Отправлено"), p.secondary)),
                    Delivery::Accepted => None,
                    Delivery::Rejected => Some((self.say("Not sent", "Не отправлено"), p.red)),
                    Delivery::Unconfirmed => Some((self.say("Delivery unconfirmed", "Доставка не подтверждена"), p.amber)),
                };
                let Some((s, c)) = state else { return };
                let w = self.ui.measure(s, TextRole::Caption) + 1.;
                let h = self.px(22.);
                self.label(Rect::new(self.w - w, self.y, w, h), s, TextRole::Caption, c);
                if matches!(delivery, Delivery::Unconfirmed | Delivery::Rejected) {
                    let label = self.say("Send again", "Отправить снова");
                    let bw = self.ui.measure(label, TextRole::Caption) + self.px(16.);
                    if bw + w > self.w {
                        self.y += h
                    }
                    self.button(Rect::new((self.w - w - bw - gap).max(0.), self.y, bw, h), label, Action::Retry(block));
                }
                self.y += h;
            }
            Body::Notice { severity, text, detail } => {
                let c = match severity {
                    Severity::Info => p.secondary,
                    Severity::Warning => p.amber,
                    Severity::Error => p.red,
                };
                self.plain(text, role, c, 0., self.w, 0);
                if let Some(detail) = detail {
                    self.plain(detail, TextRole::Caption, p.secondary, 0., self.w, text.len() + 1)
                }
            }
            Body::Boundary { compacted } => {
                let s = if *compacted { self.say("Context compacted", "Контекст сокращён") } else { self.say("History boundary", "Граница истории") };
                let w = self.ui.measure(s, TextRole::Caption);
                let x = (self.w - w) / 2.;
                for start in [0., x + w + gap] {
                    self.item(Rect::new(start, self.px(12.), x - gap, 1.), Draw::Fill(p.border, 0.), None)
                }
                self.label(Rect::new(x, 0., w + 1., self.px(24.)), s, TextRole::Caption, p.secondary);
                self.y += self.px(24.);
            }
            Body::Image { image, alt, .. } => self.picture(image.clone(), alt, 0., self.w, 0),
            Body::Plan { steps, proposal, .. } => {
                let mut offset = 0;
                for step in steps {
                    let (mark, color) = match step.status {
                        PlanStatus::Done => ("✓", p.secondary),
                        PlanStatus::Active => ("●", p.blue),
                        PlanStatus::Pending => ("○", p.secondary),
                    };
                    let row = self.rect(24.);
                    self.label(row, mark, role, color);
                    self.y += (row.h - self.ui.line_height(role)) / 2.;
                    self.plain(&step.text, role, if step.status == PlanStatus::Done { p.secondary } else { p.text }, 2. * gap, self.w - 2. * gap, offset);
                    self.y += (row.h - self.ui.line_height(role)) / 2.;
                    offset += step.text.len() + 1;
                }
                if let Some(text) = proposal {
                    self.plain(text, TextRole::Prose, p.text, 0., self.w, offset)
                }
            }
            Body::Approval { request, worker, resolution } => {
                let enabled = resolution.is_none() && ready(self.context.status, request, block) && !self.interact.questions.sent.contains_key(&block);
                let title = match resolution {
                    Some(ApprovalResolution::Allowed) => self.say("Allowed", "Разрешено"),
                    Some(ApprovalResolution::Denied) => self.say("Denied", "Отклонено"),
                    Some(ApprovalResolution::Answered) => self.say("Answered", "Ответ отправлен"),
                    Some(ApprovalResolution::Withdrawn) => self.say("Withdrawn", "Запрос отозван"),
                    None if !enabled => self.say("Waiting for confirmation", "Ожидается подтверждение"),
                    None => self.say("Decision needed", "Нужно решение"),
                };
                let color = if enabled { p.amber } else { p.secondary };
                self.item(self.rect(0.), Draw::Border(color, gap), None);
                self.y += gap;
                let width = self.w - 2. * gap;
                let title = worker.as_ref().map_or_else(|| title.to_owned(), |w| format!("{title} · {}", w.as_str()));
                self.label(self.rect(22.).inset(gap, 0.), title, role, color);
                self.y += self.px(24.);
                if let ApprovalSubject::Command { kind, .. } = &request.subject {
                    let label = match kind {
                        CommandRequest::Run => self.say("Run command", "Запуск команды"),
                        CommandRequest::WriteStdin => self.say("Write to stdin", "Запись в stdin"),
                        CommandRequest::HumanOnly => self.say("Human approval only", "Только с разрешения человека"),
                    };
                    self.label(self.rect(20.).inset(gap, 0.), label, TextRole::Caption, p.secondary);
                    self.y += self.px(20.);
                }
                if let ApprovalSubject::Questions(items) = &request.subject {
                    let mut offset = 0;
                    for (q, item) in items.iter().enumerate() {
                        if !item.header.is_empty() {
                            self.label(self.rect(22.).inset(gap, 0.), item.header.clone(), role, p.secondary);
                            self.y += self.px(22.)
                        }
                        self.plain(&item.text, TextRole::Prose, p.text, gap, width, offset);
                        offset += item.text.len() + 1;
                        if !enabled {
                            continue;
                        }
                        let key = (block, q);
                        let form = &self.interact.questions;
                        for (i, choice) in item.choices.iter().enumerate() {
                            let on = form.chosen.get(&key).is_some_and(|v| v.contains(&i));
                            let mark = if on { "✓" } else { "○" };
                            self.control(format!("{mark} {}", choice.label), Some(Action::Choice(block, q, i)), if on { p.green } else { p.text });
                            if !choice.description.is_empty() {
                                self.caption(&choice.description)
                            }
                        }
                        if item.free_text {
                            let text = form.input.get(&key).map_or("", String::as_str);
                            let mut value = if text.is_empty() {
                                self.say("Your answer", "Ваш ответ").to_owned()
                            } else if item.secret {
                                "•".repeat(text.graphemes(true).count().min(64))
                            } else {
                                text.to_string()
                            };
                            if form.focus == Some(key) {
                                value.push('│')
                            }
                            self.control(value, Some(Action::Edit(block, q)), p.text);
                        }
                    }
                } else {
                    self.plain(&copy::approval_text(&request.subject), TextRole::Code, p.text, gap, width, 0)
                }
                if let Some(reason) = &request.reason {
                    self.caption(reason)
                }
                if enabled {
                    for (i, opt) in request.options.iter().enumerate() {
                        let valid = !matches!((&opt.kind,&request.subject),(ApprovalChoice::Answer,ApprovalSubject::Questions(items)) if self.interact.questions.answers(block,items).is_none());
                        self.control(option_name(opt, self.ui.russian), valid.then_some(Action::Reply(block, request.id, i)), if valid { p.text } else { p.secondary });
                    }
                }
                self.y += gap;
                self.scene.items[0].rect.h = self.y;
            }
            Body::Work(_) | Body::Assistant { .. } => {}
        }
    }

    fn caption(&mut self, text: &str) {
        self.control(text.to_owned(), None, self.ui.palette.secondary);
    }

    fn control(&mut self, text: String, action: Option<Action>, c: Color) {
        let gap = self.px(10.);
        let width = self.w - 2. * gap;
        let role = TextRole::Caption;
        let w = width - 2. * gap;
        self.y += self.px(4.);
        let rich = Rich::plain(&text, 0);
        let l = self.cache.layout(self.ui, &rich, cache::Format { role, width: w, color: c, wrap: true }, None, self.stats);
        let h = l.layout.height() + gap;
        let rect = Rect::new(gap, self.y, width, h);
        if action.is_some() {
            self.item(rect, Draw::Fill(self.ui.palette.hover, self.px(4.)), None)
        }
        self.item(rect.inset(gap, gap / 2.), Draw::Control(l), action);
        self.y += h;
    }
}

impl TranscriptView {
    pub(super) fn overlay<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, context: &DocContext) {
        let Some(pic) = self.interact.zoom.clone() else { return };
        let p = ui.palette;
        let it = &mut self.interact;
        it.hits.clear();
        it.missing.clear();
        it.texts.clear();
        it.bars.clear();
        it.nodes.clear();
        let gap = ui.px(8.);
        let h = ui.px(26.);
        ui.gfx.dl.rect(area, p.background.alpha(245));
        let buttons = [(OpenAction::Open, ui.say("Open", "Открыть")), (OpenAction::Reveal, ui.say("Reveal", "Показать в папке")), (OpenAction::Save, ui.say("Save", "Сохранить")), (OpenAction::CopyImage, ui.say("Copy", "Копировать"))];
        let mut x = area.x + gap;
        let mut y = area.y + gap;
        let mut actions = vec![(Action::Close, ui.say("Close", "Закрыть"))];
        if pic.path.is_some() {
            actions.extend(buttons.into_iter().map(|(op, name)| (Action::Resource(op), name)))
        }
        for (i, (action, label)) in actions.into_iter().enumerate() {
            let w = ui.measure(label, TextRole::Caption) + 2. * gap;
            if x + w > area.right() {
                x = area.x + gap;
                y += h + gap
            }
            let rect = Rect::new(x, y, w, h);
            ui.gfx.dl.round_rect(rect, p.hover, ui.px(5.));
            ui.label(rect.inset(gap, 0.), label, TextRole::Caption, p.text);
            let id = cache::hash((pic.key, i));
            it.hits.push(Hit { rect, action, id });
            let mut node = Node::new(id, None, Role::Button, label, rect);
            node.focusable = true;
            it.nodes.push(node);
            x += w + gap;
        }
        y += h + gap;
        let space = Rect::new(area.x + gap, y, area.w - 2. * gap, (area.bottom() - gap - y).max(1.));
        let (w, h) = context.images.iter().rev().find(|v| v.key == pic.key).map_or((1., 1.), |v| (v.width.max(1) as f32, v.height.max(1) as f32));
        let k = (space.w / w).min(space.h / h);
        let rect = space.inset((space.w - w * k) / 2., (space.h - h * k) / 2.);
        if !ui.gfx.image(pic.key, rect) {
            ui.label(rect, &pic.alt, TextRole::Control, p.secondary);
        }
        it.hits.push(Hit { rect: space, action: Action::Close, id: pic.key });
        it.nodes.push(Node::new(pic.key, None, Role::Image, pic.alt, rect));
    }
}
