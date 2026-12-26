use super::*;
use melro_core::command::{Answers, AgentCommand, CommandEnvelope};
use melro_core::transcript::Delivery;
use melro_gfx::input::Key;
use unicode_segmentation::UnicodeSegmentation;

const MEASURED_MESSAGE: usize = 1024;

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
    pub fn editing(&self) -> Option<BlockId> {
        self.focus.map(|(b, _)| b)
    }
    pub fn focus_edit(&mut self, block: BlockId, q: usize) {
        self.focus = Some((block, q))
    }
    pub fn blur(&mut self) {
        self.focus = None
    }
    pub fn handle(&mut self, e: &Event, doc: &Document) -> bool {
        let Some(key) = self.focus else { return false };
        match e {
            Event::Text(s) => {
                if doc.block(key.0).is_some_and(|b| matches!(&b.body,Body::Approval{request:ApprovalRequest{subject:ApprovalSubject::Questions(items),..},..} if items.get(key.1).is_some_and(|q|!q.multiple))) {
                    self.chosen.remove(&key);
                }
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
            Event::Key { key: Key::Escape, pressed: true, .. } => self.blur(),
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

pub(super) fn restates(proposal: &str, steps: &[PlanStep]) -> bool {
    let lines = proposal.lines().map(|line| line.trim().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')', '-', '*', ' ']).trim_end()).filter(|line| !line.is_empty());
    !steps.is_empty() && lines.eq(steps.iter().map(|step| step.text.trim()))
}

fn lifetime(destination: &str) -> Option<&'static str> {
    Some(match destination {
        "session" => phrase!("in this chat", "в этом чате"),
        "localSettings" => phrase!("always in this project", "всегда в этом проекте"),
        "projectSettings" => phrase!("always in this project, for everyone", "всегда в этом проекте, для всех"),
        "userSettings" => phrase!("always, in every project", "всегда, во всех проектах"),
        _ => return None,
    })
}

pub(super) fn option_name(option: &ApprovalOption, ru: bool) -> String {
    let say = |text: &str| pick(text, ru).into_owned();
    let detail = option.detail.as_deref();
    let scoped = detail.and_then(|d| d.strip_suffix(')')).and_then(|d| d.rsplit_once(" (")).and_then(|(what, place)| Some((what, lifetime(place)?)));
    let name = match (&option.kind, scoped) {
        (ApprovalChoice::AllowMode { mode, destination }, _) => {
            let place = lifetime(destination).unwrap_or(destination);
            return match mode.as_str() {
                "acceptEdits" => format!("{} {}", say(phrase!("Allow edits without asking", "Разрешать правки без вопросов")), say(place)),
                other => format!("{} {other} {}", say(phrase!("Allow mode", "Разрешить режим")), say(place)),
            };
        }
        (ApprovalChoice::AllowSession | ApprovalChoice::AllowRule { .. }, Some((what, place))) => return format!("{} {} {}", say(phrase!("Allow", "Разрешить")), say(what), say(place)),
        (ApprovalChoice::AllowOnce, _) => say(phrase!("Allow once", "Разрешить")),
        (ApprovalChoice::AllowSession, _) => say(phrase!("Allow in this chat", "Разрешить в этом чате")),
        (ApprovalChoice::AllowRule { rule }, _) => format!("{} {}", say(phrase!("Allow rule", "Разрешить правило")), say(rule)),
        (ApprovalChoice::Grant { access, whole_session }, _) => format!("{} · {}", say(access), say(if *whole_session { phrase!("For this chat", "Для этого чата") } else { phrase!("Once", "Один раз") })),
        (ApprovalChoice::Deny, _) => say(phrase!("Deny", "Отклонить")),
        (ApprovalChoice::DenyAndStop, _) => say(phrase!("Deny and stop", "Отклонить и остановить")),
        (ApprovalChoice::Answer, _) => say(phrase!("Answer", "Ответить")),
    };
    match detail {
        Some(detail) => format!("{name} · {}", say(detail)),
        None => name,
    }
}

fn encoded_ratio(image: &ImageSource) -> Option<f32> {
    let ImageSource::Encoded { bytes, .. } = image else { return None };
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (w > 0 && h > 0).then_some(w as f32 / h as f32)
}
fn unavailable<B: TextBackend>(ui: &Ui<'_, B>, error: &str) -> &'static str {
    match error {
        "TooLarge" => ui.say("Image is too large", "Изображение слишком большое"),
        "InvalidData" | "Unsupported" => ui.say("Unsupported image", "Формат не поддерживается"),
        _ => ui.say("Image unavailable", "Изображение недоступно"),
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn picture(&mut self, image: ImageSource, alt: &str, x: f32, w: f32, index: usize) {
        let key = cache::hash((self.session, &self.state.stream, self.block.id, self.block.revision, index));
        let info = self.context.images.iter().rev().find(|j| j.key == key);
        let alt = pick(alt.trim(), self.ui.russian);
        if let Some(error) = info.and_then(|j| j.error.as_deref()) {
            let text = unavailable(self.ui, error);
            let area = Rect::new(x, self.y, w, self.px(36.));
            self.item(area, Draw::Fill(self.ui.palette.code, self.px(6.)), None);
            self.label(area.inset(self.px(8.), 0.), text, TextRole::Control, self.ui.palette.secondary);
            self.y += area.h + self.px(4.);
            return;
        }
        let ratio = info.map_or_else(|| encoded_ratio(&image).unwrap_or(1.6), |j| j.width.max(1) as f32 / j.height.max(1) as f32);
        let width = w.min(self.px(280.)).min(self.px(156.) * ratio);
        let height = width / ratio;
        let path = match &image {
            ImageSource::Path(s) => Some(s.clone()),
            _ => None,
        };
        let caption = !alt.is_empty() && path.as_deref() != Some(&alt) && !matches!(alt.as_ref(), "Image" | "image" | "Изображение");
        let pic = scene::Picture { key, path, alt: if alt.is_empty() { self.say("Image", "Изображение").into() } else { alt.to_string() } };
        self.item(Rect::new(x, self.y, width, height), Draw::Picture(pic.clone(), image), Some(Action::Picture(pic)));
        self.y += height + self.px(4.);
        if caption {
            let rect = Rect::new(x, self.y, w, self.ui.line_height(TextRole::Caption));
            self.label(rect, alt, TextRole::Caption, self.ui.palette.secondary);
            self.y += rect.h;
        }
    }

    pub fn card(&mut self, body: &Body) {
        let p = self.ui.palette;
        let block = self.block.id;
        let role = TextRole::Control;
        let gap = self.px(10.);
        match body {
            Body::User { text, attachments, delivery, .. } => {
                let max = self.w * 0.85;
                let width = if text.len() <= MEASURED_MESSAGE && attachments.is_empty() {
                    let mut widest = 0f32;
                    for line in text.lines() {
                        widest = widest.max(self.ui.measure(line, TextRole::Prose));
                        if widest >= max {
                            break;
                        }
                    }
                    (widest + 2. * gap + 1.).max(self.px(40.)).min(max)
                } else {
                    max
                };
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
                let text = pick(text, self.ui.russian);
                self.plain(&text, role, c, 0., self.w, 0);
                if let Some(detail) = detail {
                    self.plain(&pick(detail, self.ui.russian), TextRole::Caption, p.secondary, 0., self.w, text.len() + 1)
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
                    let step_text = pick(&step.text, self.ui.russian);
                    self.plain(&step_text, role, if step.status == PlanStatus::Done { p.secondary } else { p.text }, 2. * gap, self.w - 2. * gap, offset);
                    self.y += (row.h - self.ui.line_height(role)) / 2.;
                    offset += step_text.len() + 1;
                }
                if let Some(text) = proposal.as_deref().filter(|text| !restates(text, steps)) {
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
                let toggle = Expanded { block, operation: None };
                if resolution.is_some() {
                    let expanded = self.state.expanded.contains(&toggle);
                    let subject = match &request.subject {
                        ApprovalSubject::Command { command, .. } => Some(command.as_str()),
                        ApprovalSubject::Questions(items) => items.first().map(|q| q.text.as_str()),
                        ApprovalSubject::Edit { changes } => changes.first().map(|c| work::relative(&c.path, &self.context.root.path)),
                        ApprovalSubject::Tool { name, .. } => Some(name.as_str()),
                    };
                    let label = subject.map_or_else(|| title.to_owned(), |s| format!("{title} · {}", pick(s.lines().next().unwrap_or_default(), self.ui.russian)));
                    let row = self.rect(26.);
                    let w = (self.ui.measure(&label, role) + self.px(6.)).min(self.w - self.px(14.));
                    self.label(Rect::new(0., row.y, w, row.h), &label, role, p.secondary);
                    self.item(Rect::new(w, row.y, self.px(12.), row.h), Draw::Toggle(expanded, p.secondary), None);
                    self.item(row, Draw::Target(label, None, None), Some(Action::Expand(toggle)));
                    self.y = row.bottom();
                    if !expanded {
                        return;
                    }
                } else {
                    self.item(self.rect(0.), Draw::Border(color, gap), None);
                    self.y += gap;
                    let title = worker.as_ref().map_or_else(|| title.to_owned(), |w| format!("{title} · {}", w.as_str()));
                    self.label(self.rect(22.).inset(gap, 0.), title, role, color);
                    self.y += self.px(24.);
                }
                let width = self.w - 2. * gap;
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
                            self.label(self.rect(22.).inset(gap, 0.), pick(&item.header, self.ui.russian), role, p.secondary);
                            self.y += self.px(22.)
                        }
                        let question = pick(&item.text, self.ui.russian);
                        self.plain(&question, TextRole::Prose, p.text, gap, width, offset);
                        offset += question.len() + 1;
                        if !enabled {
                            continue;
                        }
                        let key = (block, q);
                        let form = &self.interact.questions;
                        for (i, choice) in item.choices.iter().enumerate() {
                            let on = form.chosen.get(&key).is_some_and(|v| v.contains(&i));
                            let mark = if on { "✓" } else { "○" };
                            let label = pick(&choice.label, self.ui.russian);
                            let detail = pick(&choice.description, self.ui.russian);
                            let start = self.y + self.px(4.);
                            self.y = start + self.px(5.);
                            let bg = self.scene.items.len();
                            self.item(self.rect(0.), Draw::Fill(if on { p.selection } else { p.input }, self.px(6.)), None);
                            self.label(Rect::new(gap * 2., self.y, gap * 2., self.ui.line_height(role)), mark, role, if on { p.blue } else { p.secondary });
                            self.control_text(&label, role, p.text, gap * 4., width - gap * 4.);
                            if !detail.is_empty() {
                                self.control_text(&detail, TextRole::Caption, p.secondary, gap * 4., width - gap * 4.);
                            }
                            self.y += self.px(5.);
                            let rect = Rect::new(gap, start, width, self.y - start);
                            self.scene.items[bg].rect = rect;
                            self.item(rect, Draw::Target(format!("{mark} {label}"), Some(detail.into_owned()), Some(on)), Some(Action::Choice(block, q, i)));
                        }
                        if item.free_text {
                            let text = form.input.get(&key).map_or("", String::as_str);
                            let placeholder = self.say("Your answer", "Ваш ответ");
                            let focused = form.focus == Some(key);
                            let mut value = if text.is_empty() {
                                placeholder.to_owned()
                            } else if item.secret {
                                "•".repeat(text.graphemes(true).count().min(64))
                            } else {
                                text.to_string()
                            };
                            if focused && !text.is_empty() {
                                value.push('│')
                            }
                            let start = self.y + self.px(5.);
                            let bg = self.scene.items.len();
                            self.item(self.rect(0.), Draw::Fill(p.input, self.px(6.)), None);
                            self.y = start + self.px(6.);
                            self.control_text(&value, role, if text.is_empty() { p.secondary } else { p.text }, 2. * gap, width - 2. * gap);
                            self.y += self.px(6.);
                            let rect = Rect::new(gap, start, width, self.y - start);
                            self.scene.items[bg].rect = rect;
                            self.item(rect, Draw::Border(if focused { p.focus } else { p.border }, self.px(6.)), None);
                            self.item(rect, Draw::Target(placeholder.into(), None, None), Some(Action::Edit(block, q)));
                        }
                        self.y += self.px(4.);
                    }
                } else if let ApprovalSubject::Command { command, cwd, extra, .. } = &request.subject {
                    self.plain(command, TextRole::Code, p.text, gap, width, 0);
                    let mut offset = command.len() + 1;
                    for line in cwd.iter().chain(extra) {
                        let text = pick(line, self.ui.russian);
                        self.plain(&text, TextRole::Caption, p.secondary, gap, width, offset);
                        offset += text.len() + 1;
                    }
                } else if let ApprovalSubject::Edit { changes } = &request.subject {
                    self.changes(changes, gap);
                } else {
                    self.plain(&pick(&copy::approval_text(&request.subject), self.ui.russian), TextRole::Code, p.text, gap, width, 0)
                }
                let repeated = |reason: &str| match &request.subject {
                    ApprovalSubject::Questions(items) => items.iter().any(|q| q.text == reason),
                    ApprovalSubject::Edit { changes } => changes.iter().any(|c| c.path == reason || work::relative(&c.path, &self.context.root.path) == reason),
                    _ => false,
                };
                if let Some(reason) = request.reason.as_ref().filter(|reason| !repeated(reason)) {
                    self.y += self.px(4.);
                    let start = pick(&copy::approval_text(&request.subject), self.ui.russian).len() + 1;
                    self.plain(&pick(reason, self.ui.russian), role, p.secondary, gap, width, start);
                }
                if enabled {
                    self.options(request);
                }
                self.y += gap;
                if resolution.is_none() {
                    self.scene.items[0].rect.h = self.y;
                }
            }
            Body::Work(_) | Body::Assistant { .. } => {}
        }
    }

    fn changes(&mut self, changes: &[FileChange], left: f32) {
        let p = self.ui.palette;
        let full = self.w;
        let mut offset = 0;
        for change in changes {
            let named = pick(&copy::changed_file(change), self.ui.russian).into_owned();
            let shown =
                pick(&copy::changed_file(&FileChange { path: work::relative(&change.path, &self.context.root.path).into(), moved_to: change.moved_to.as_ref().map(|to| work::relative(to, &self.context.root.path).into()), diff: None, ..change.clone() }), self.ui.russian)
                    .into_owned();
            let row = self.rect(24.);
            self.item(Rect::new(left, row.y, full - 2. * left, row.h), Draw::Label(shown, TextRole::Control, p.text), Some(Action::Link(change.path.clone(), None)));
            self.y += row.h;
            offset += named.len() + 1;
            let Some(diff) = &change.diff else { continue };
            let lines = copy::changed_lines(diff);
            let first = self.scene.items.len();
            self.w = full - 2. * left;
            self.listing(code::Listing { text: lines, leaf: Leaf::Text, base: offset, language: "diff", lines: None, max_height: Some(self.px(240.)), fold: false });
            self.w = full;
            for item in &mut self.scene.items[first..] {
                item.rect.x += left;
                if let Some(clip) = &mut item.clip {
                    clip.x += left
                }
            }
            offset += lines.len() + 1;
            self.y += self.px(6.);
        }
    }

    fn control_text(&mut self, text: &str, role: TextRole, color: Color, x: f32, width: f32) {
        let l = self.cache.layout(self.ui, &Rich::plain(text, 0), cache::Format { role, width, color, wrap: true }, None, self.stats);
        let h = l.layout.height();
        self.item(Rect::new(x, self.y, width, h), Draw::Control(l), None);
        self.y += h;
    }

    fn options(&mut self, request: &ApprovalRequest) {
        let p = self.ui.palette;
        let block = self.block.id;
        let pad = self.px(10.);
        let gap = self.px(6.);
        let mut left = pad;
        let mut bottom = self.y + gap;
        self.y = bottom;
        let mut first = true;
        let shortcuts = matches!(request.subject, ApprovalSubject::Questions(_)) && (self.interact.questions.editing() == Some(block) || matches!(self.interact.keyboard,Some(Action::Choice(b,..)|Action::Edit(b,..)|Action::Reply(b,..)) if b==block));
        for (i, opt) in request.options.iter().enumerate() {
            let valid = !matches!((&opt.kind,&request.subject),(ApprovalChoice::Answer,ApprovalSubject::Questions(items)) if self.interact.questions.answers(block,items).is_none());
            let quiet = matches!(opt.kind, ApprovalChoice::Deny | ApprovalChoice::DenyAndStop);
            let primary = first && !quiet && valid;
            first &= quiet;
            let name = option_name(opt, self.ui.russian);
            let role = TextRole::Control;
            let hint = match opt.kind {
                ApprovalChoice::Answer if shortcuts => "   Alt+A",
                ApprovalChoice::Deny if shortcuts => "   Alt+D",
                _ => "",
            };
            let display = format!("{name}{hint}");
            let width = (self.ui.measure(&display, role).ceil() + 1. + 2. * pad).min(self.w - 2. * pad);
            if left > pad && left + width > self.w - pad {
                left = pad;
                self.y = bottom + gap;
            }
            let color = if primary {
                p.on_accent
            } else if valid {
                p.text
            } else {
                p.secondary
            };
            let l = self.cache.layout(self.ui, &Rich::plain(&display, 0), cache::Format { role, width: width - 2. * pad, color, wrap: true }, None, self.stats);
            let rect = Rect::new(left, self.y, width, l.layout.height() + pad);
            let bg = if primary {
                p.accent
            } else if quiet {
                p.input
            } else {
                p.hover
            };
            self.item(rect, Draw::Fill(bg, self.px(6.)), None);
            self.item(rect.inset(pad, pad / 2.), Draw::Control(l), None);
            self.item(rect, Draw::Target(name, None, None), valid.then_some(Action::Reply(block, request.id, i)));
            left = rect.right() + gap;
            bottom = bottom.max(rect.bottom());
        }
        self.y = bottom;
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
            let message = context.images.iter().rev().find(|j| j.key == pic.key).and_then(|j| j.error.as_deref()).map_or_else(|| ui.say("Loading…", "Загрузка…"), |e| unavailable(ui, e));
            ui.label(space, message, TextRole::Control, p.secondary);
        }
        it.hits.push(Hit { rect: space, action: Action::Close, id: pic.key });
        it.nodes.push(Node::new(pic.key, None, Role::Image, pic.alt, rect));
    }
}
