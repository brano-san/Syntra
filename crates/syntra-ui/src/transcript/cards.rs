use super::*;
use crate::strings::Lang;
use syntra_core::command::{Answers, AgentCommand, CommandEnvelope};
use syntra_core::transcript::Delivery;
use syntra_gfx::input::Key;
use unicode_segmentation::UnicodeSegmentation;

const MEASURED_MESSAGE: usize = 1024;

pub(super) fn direction_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(super) fn review_text(text: &str, base: usize) -> Rich {
    let mut rich = Rich::default();
    let mut start = 0;
    for (at, control) in text.match_indices(direction_control) {
        rich.push(&text[start..at], base + start..base + at, &Default::default());
        start = at + control.len();
        if let Some(c) = control.chars().next() {
            rich.push(&format!("⟨U+{:04X}⟩", c as u32), base + at..base + start, &Default::default());
        }
    }
    rich.push(&text[start..], base + start..base + text.len(), &Default::default());
    rich
}

pub(crate) fn visible_controls(text: String) -> String {
    if text.contains(direction_control) {
        review_text(&text, 0).text
    } else {
        text
    }
}

struct Sent {
    id: ApprovalId,
    failures: u32,
    seen: bool,
}

#[derive(Default)]
pub(super) struct Questions {
    chosen: HashMap<(BlockId, usize), Vec<usize>>,
    input: HashMap<(BlockId, usize), String>,
    sent: HashMap<BlockId, Sent>,
    focus: Option<(BlockId, usize)>,
    asynchronous: Option<BlockId>,
    drafted: bool,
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
        let next = status.async_questions.as_ref().map(|(block, _)| *block);
        if self.asynchronous != next {
            if let Some(old) = self.asynchronous {
                self.clear(old);
            }
            self.asynchronous = next;
            self.drafted = false;
        }
        if let Some((id, _)) = self.focus {
            if next != Some(id) && !status.approvals.iter().any(|a| a.block == id && Some(a.request.id.connection) == status.connection && !a.answered) {
                self.clear(id);
            }
        }
        let gone: Vec<_> = self.sent.iter().filter(|(_, sent)| !status.approvals.iter().any(|p| p.request.id == sent.id)).map(|(block, _)| *block).collect();
        for block in gone {
            self.clear(block);
        }
        self.sent.retain(|_, sent| {
            let Some(p) = status.approvals.iter().find(|p| p.request.id == sent.id) else { return false };
            sent.seen |= p.answered;
            p.failures == sent.failures && (p.answered || !sent.seen)
        });
    }

    pub fn replace(&mut self, block: BlockId, index: usize, value: &str) {
        if self.focus == Some((block, index)) && value.len() <= 16384 {
            self.input.insert((block, index), value.to_owned());
        }
    }
    pub fn is_editing(&self, block: BlockId, index: usize) -> bool {
        self.focus == Some((block, index))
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
    fn items<'a>(&self, block: &'a Block, status: &'a SessionStatus) -> Option<&'a [Question]> {
        match &block.body {
            Body::Approval { request, resolution: None, .. } if !self.sent.contains_key(&block.id) => match &waiting(status, request, block.id)?.subject {
                ApprovalSubject::Questions(items) => Some(items),
                _ => None,
            },
            Body::Assistant { complete: true, .. } if !self.drafted && self.asynchronous == Some(block.id) => {
                let (id, items) = status.async_questions.as_ref()?;
                (*id == block.id && status.connection.is_some()).then_some(items)
            }
            _ => None,
        }
    }

    pub fn draft(&mut self, block: &Block, status: &SessionStatus) -> Option<String> {
        if !matches!(block.body, Body::Assistant { .. }) {
            return None;
        }
        let items = self.items(block, status)?;
        let answers = self.answers(block.id, items)?;
        let mut lines = Vec::new();
        for question in items {
            let value = answers.0.get(&question.id)?.first()?;
            if items.len() == 1 && !value.trim_start().starts_with('/') {
                lines.push(value.clone());
            } else {
                lines.push(format!("• {} — {value}", question.text));
            }
        }
        self.clear(block.id);
        self.drafted = true;
        Some(lines.join("\n"))
    }

    pub fn handle(&mut self, e: &Event, doc: &Document, status: &SessionStatus) -> bool {
        let Some(key) = self.focus else { return false };
        let Some(item) = doc.block(key.0).and_then(|b| self.items(b, status)).and_then(|items| items.get(key.1)).filter(|q| q.free_text) else {
            self.clear(key.0);
            return false;
        };
        match e {
            Event::Text(s) => {
                if !item.multiple {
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

    pub fn choose(&mut self, block: &Block, q: usize, index: Option<usize>, status: &SessionStatus) {
        let Some(item) = self.items(block, status).and_then(|items| items.get(q)) else { return };
        let key = (block.id, q);
        let chosen = self.chosen.entry(key).or_default();
        if let Some(index) = index {
            if index >= item.choices.len() {
                return;
            }
            let selected = chosen.contains(&index);
            if !item.multiple {
                chosen.clear();
                self.input.remove(&key);
            }
            if selected && (item.multiple || item.optional) {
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
            if selected.is_empty() && q.optional {
                continue;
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
        if self.sent.contains_key(&block.id) || id != request.id {
            return None;
        }
        let failures = status.approvals.iter().find(|p| p.request.id == id)?.failures;
        let request = waiting(status, request, block.id)?;
        let option = request.options.get(i)?;
        let answers = match (&request.subject, &option.kind) {
            (ApprovalSubject::Questions(questions), ApprovalChoice::Answer) => self.answers(block.id, questions)?,
            _ => Answers::default(),
        };
        if self.focus.is_some_and(|(focused, _)| focused == block.id) {
            self.focus = None;
        }
        if let ApprovalSubject::Questions(questions) = &request.subject {
            let secret = |(asked, index): &(BlockId, usize)| *asked == block.id && questions.get(*index).is_none_or(|question| question.secret);
            self.chosen.retain(|key, _| !secret(key));
            self.input.retain(|key, _| !secret(key));
        }
        self.sent.insert(block.id, Sent { id, failures, seen: false });
        Some(Effect::Agent(CommandEnvelope { session, connection: id.connection, command: AgentCommand::ResolveApproval { id, option: option.id.clone(), answers, note: None } }))
    }
}

fn waiting<'a>(status: &'a SessionStatus, request: &ApprovalRequest, block: BlockId) -> Option<&'a ApprovalRequest> {
    let pending = status.approvals.iter().find(|p| p.block == block && !p.answered && p.request.id == request.id).filter(|_| status.connection == Some(request.id.connection))?;
    if pending.request == *request {
        return Some(&pending.request);
    }
    let ApprovalSubject::Questions(asked) = &pending.request.subject else { return None };
    let mut shown = request.clone();
    if let ApprovalSubject::Questions(shown) = &mut shown.subject {
        for (shown, asked) in shown.iter_mut().zip(asked) {
            shown.optional = asked.optional;
        }
    }
    (shown == pending.request).then_some(&pending.request)
}

pub(super) fn restates(proposal: &str, steps: &[PlanStep]) -> bool {
    let lines = proposal.lines().map(|line| line.trim().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')', '-', '*', ' ']).trim_end()).filter(|line| !line.is_empty());
    !steps.is_empty() && lines.eq(steps.iter().map(|step| step.text.trim()))
}

pub(super) fn encoded_ratio(image: &ImageSource) -> Option<f32> {
    let ImageSource::Encoded { bytes, .. } = image else { return None };
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (w > 0 && h > 0).then_some(w as f32 / h as f32)
}
pub(super) fn unavailable<B: TextBackend>(ui: &Ui<'_, B>, error: &str) -> &'static str {
    match error {
        "TooLarge" => ui.say("Image is too large", "Изображение слишком большое"),
        "InvalidData" | "Unsupported" => ui.say("Unsupported image", "Формат не поддерживается"),
        _ => ui.say("Image unavailable", "Изображение недоступно"),
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn picture(&mut self, image: ImageSource, alt: &str, x: f32, w: f32, index: usize) {
        let key = self.texture_key(&image, index);
        let info = self.context.images.iter().rev().find(|j| j.key == key);
        let alt = pick(alt.trim(), self.ui.russian);
        if let Some(error) = info.and_then(|j| j.error.as_deref()) {
            let title = unavailable(self.ui, error);
            let alt = if matches!(&image, ImageSource::Path(path) if path == alt.as_ref()) { alt.rsplit(['/', '\\']).next().unwrap_or_default() } else { alt.as_ref() };
            let label = if alt.is_empty() { title.to_owned() } else { format!("{title} · {}", alt.chars().take(128).collect::<String>()) };
            let reason = Lang(self.ui.russian).image_reason(error);
            let bg = self.scene.items.len();
            let top = self.y;
            let gap = self.px(8.);
            let width = (w - 2. * gap).max(1.);
            self.item(Rect::new(x, top, w, 0.), Draw::Fill(self.ui.palette.code, self.px(6.)), None);
            self.y += gap;
            self.descriptive_text(&label, TextRole::Control, self.ui.palette.text, x + gap, width);
            self.descriptive_text(&reason, TextRole::Caption, self.ui.palette.secondary, x + gap, width);
            if matches!(image, ImageSource::Stored { .. } | ImageSource::Path(_)) {
                let retry = self.say("Retry", "Повторить");
                let link = Rect::new(x + gap, self.y, width, self.px(26.));
                let source = pictures::image(self.block, self.context.root, index, image.clone());
                let pic = Rc::new(scene::Picture { key, image: source, alt: label });
                self.item(link, Draw::Label(retry.into(), TextRole::Caption, self.ui.palette.blue), Some(Action::RetryImage(pic)));
                self.y += link.h;
                if let ImageSource::Stored { key: stored, path: Some(_), .. } = &image {
                    let locate = self.say("Locate original", "Указать исходный файл");
                    self.item(Rect { y: self.y, ..link }, Draw::Label(locate.into(), TextRole::Caption, self.ui.palette.blue), Some(Action::LocateImage(stored.clone())));
                    self.y += link.h;
                }
            }
            self.y += gap;
            self.scene.items[bg].rect.h = self.y - top;
            self.y += self.px(4.);
            return;
        }
        let ratio = info.map_or_else(|| encoded_ratio(&image).unwrap_or(1.6), |j| j.width.max(1) as f32 / j.height.max(1) as f32);
        let native = info.filter(|_| matches!(self.block.body, Body::User { .. })).map_or(f32::MAX, |j| self.px(j.width as f32));
        let width = w.min(self.px(280.)).min(self.px(156.) * ratio).min(native);
        let height = width / ratio;
        let path = match &image {
            ImageSource::Path(s) => Some(s.clone()),
            _ => None,
        };
        let thin = width.min(height) < self.px(24.);
        let caption = !alt.is_empty() && (thin || path.as_deref() != Some(&alt)) && !matches!(alt.as_ref(), "Image" | "image" | "Изображение");
        let image = pictures::image(self.block, self.context.root, index, image);
        let pic = Rc::new(scene::Picture { key, image, alt: if alt.is_empty() { self.say("Image", "Изображение").into() } else { alt.to_string() } });
        let area = Rect::new(x, self.y, width.max(self.px(24.)).min(w), height.max(self.px(24.)));
        self.item(area, Draw::Picture(pic.clone(), width, height), Some(Action::Picture(pic)));
        self.y += area.h + self.px(4.);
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
            Body::User { text, attachments, delivery, steering, .. } => {
                let max = self.w * if self.w < self.px(340.) { 0.94 } else { 0.85 };
                let pad = self.px(12.).min(max * 0.18);
                let width = if text.len() <= MEASURED_MESSAGE {
                    let mut widest = 0f32;
                    for line in text.lines() {
                        widest = widest.max(self.ui.measure(line, TextRole::Prose));
                        if widest >= max {
                            break;
                        }
                    }
                    if self.ui.palette.collapse_prompts && text.lines().nth(prompts::LIMIT).is_some() {
                        widest = widest.max(self.ui.measure(prompts::label(self.ui, false), TextRole::Caption) + self.px(20.));
                    }
                    for (i, a) in attachments.iter().enumerate() {
                        let path = a.source.path.as_ref();
                        let w = if a.image {
                            let key = self.texture_key(&ImageSource::Path(path.to_string()), i);
                            let info = self.context.images.iter().rev().find(|j| j.key == key);
                            let ratio = info.map_or(1.6, |j| j.width.max(1) as f32 / j.height.max(1) as f32);
                            if info.is_some_and(|j| j.error.is_some()) {
                                self.px(240.)
                            } else {
                                self.px(280.).min(self.px(156.) * ratio).min(info.map_or(f32::MAX, |j| self.px(j.width as f32))).max(self.px(24.))
                            }
                        } else {
                            self.ui.measure(path.rsplit(['/', '\\']).next().unwrap_or(path), role)
                        };
                        widest = widest.max(w);
                    }
                    (widest.ceil() + 2. * pad + 1.).max(self.px(38.)).min(max)
                } else {
                    max
                };
                let x = self.w - width;
                self.item(Rect::new(x, 0., width, 0.), Draw::Fill(p.input, self.px(12.)), None);
                self.y = gap;
                if !text.is_empty() {
                    self.prompt(text, x + pad, width - 2. * pad)
                }
                for (i, a) in attachments.iter().enumerate() {
                    if i != 0 || !text.is_empty() {
                        self.y += self.px(8.);
                    }
                    let path = a.source.path.to_string();
                    if a.image {
                        self.picture(ImageSource::Path(path.clone()), "", x + pad, width - 2. * pad, i);
                        if matches!(self.scene.items.last().map(|v| &v.draw), Some(Draw::Picture(..))) {
                            self.y -= self.px(4.);
                        }
                    } else {
                        let h = self.px(22.);
                        let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned();
                        self.item(Rect::new(x + pad, self.y, width - 2. * pad, h), Draw::Label(name, role, p.blue), Some(Action::Link(path, None)));
                        self.y += h;
                    }
                }
                self.y += gap;
                self.scene.items[0].rect.h = self.y;
                let state = match delivery {
                    Delivery::Queued => Some((self.say("Waiting to send", "Ожидает отправки"), p.secondary)),
                    Delivery::Sent if *steering && !self.interact.codex => Some((self.say("Waiting to be read", "Ждёт прочтения"), p.secondary)),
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
                    let label = if *delivery == Delivery::Rejected { self.say("Retry", "Повторить") } else { self.say("Send again", "Отправить снова") };
                    let bw = self.ui.measure(label, TextRole::Caption) + self.px(16.);
                    let left = if bw + w + gap > self.w {
                        self.y += h;
                        self.w - bw
                    } else {
                        self.w - w - bw - gap
                    };
                    self.button(Rect::new(left.max(0.), self.y, bw, h), label, Action::Retry(block));
                }
                self.y += h;
            }
            Body::Notice { severity, text, detail } => {
                let quota = *severity == Severity::Error && syntra_core::failure::FailureKind::classify(text) == syntra_core::failure::FailureKind::Quota;
                let c = match severity {
                    Severity::Info => p.secondary,
                    Severity::Recovered => p.green,
                    Severity::Warning => p.amber,
                    Severity::Error => p.red,
                };
                let text = pick(text, self.ui.russian);
                self.plain(&text, role, c, 0., self.w, 0);
                if let Some(detail) = detail {
                    self.plain(&pick(detail, self.ui.russian), TextRole::Caption, p.secondary, 0., self.w, text.len() + 1)
                }
                if quota {
                    let label = self.say("View usage limits", "Показать лимиты");
                    let row = self.rect(24.);
                    let area = Rect::new(0., row.y, self.ui.measure(label, TextRole::Caption).min(self.w), row.h);
                    self.label(area, label, TextRole::Caption, p.blue);
                    self.item(area, Draw::Target(label.into(), Some(label.into()), None), Some(Action::Quota));
                    self.y += row.h;
                }
            }
            Body::Boundary { compacted: true, automatic } => {
                let text = if *automatic { self.say("Context automatically compacted", "Контекст автоматически сжат") } else { self.say("Context compacted", "Контекст сжат") };
                let row = self.rect(26.);
                let x = self.px(22.);
                self.item(Rect::new(0., row.y, self.px(16.), row.h), Draw::Glyph(icons::Glyph::Context, p.secondary), None);
                self.label(Rect::new(x, row.y, self.w - x, row.h), text, role, p.secondary);
                self.y += row.h;
            }
            Body::Boundary { compacted: false, .. } => {
                let s = self.say("History boundary", "Граница истории");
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
                let live = waiting(self.context.status, request, block).filter(|_| resolution.is_none() && !self.interact.questions.sent.contains_key(&block));
                let enabled = live.is_some();
                let request = live.unwrap_or(request);
                let title = match resolution {
                    Some(ApprovalResolution::Allowed) => self.say("Allowed on this PC", "Разрешено на ПК"),
                    Some(ApprovalResolution::Denied) if matches!(request.subject, ApprovalSubject::Questions(_)) => self.say("Question skipped", "Вопрос пропущен"),
                    Some(ApprovalResolution::Denied) => self.say("Denied on this PC", "Отклонено на ПК"),
                    Some(ApprovalResolution::Answered) => self.say("Reply accepted on this PC", "Ответ принят на ПК"),
                    Some(ApprovalResolution::Withdrawn) => self.say("Withdrawn", "Запрос отозван"),
                    None if !enabled && !self.context.status.approvals.iter().any(|a| a.request.id == request.id && Some(a.request.id.connection) == self.context.status.connection) => self.say("Request no longer active", "Запрос больше не активен"),
                    None if !enabled => self.say("Waiting for confirmation", "Ожидается подтверждение"),
                    None => match &request.subject {
                        ApprovalSubject::Command { kind: CommandRequest::HumanOnly, .. } => self.say("Human approval required", "Нужно разрешение человека"),
                        ApprovalSubject::Command { kind: CommandRequest::WriteStdin, .. } => self.say("Allow input to the command?", "Разрешить ввод в команду?"),
                        ApprovalSubject::Command { .. } => self.say("Allow this command?", "Разрешить запуск команды?"),
                        ApprovalSubject::Edit { .. } => self.say("Allow file changes?", "Разрешить изменение файлов?"),
                        ApprovalSubject::Tool { .. } => self.say("Allow tool use?", "Разрешить вызов инструмента?"),
                        ApprovalSubject::Questions(_) => self.say("Your input is needed", "Нужен ваш ответ"),
                    },
                };
                let width = (self.w - 2. * gap).max(1.);
                let toggle = Expanded::new(block, None);
                if resolution.is_some() {
                    let expanded = self.state.expanded.contains(&toggle);
                    let subject = match &request.subject {
                        ApprovalSubject::Command { command, .. } => Some(command.as_str()),
                        ApprovalSubject::Questions(items) => items.first().map(|q| q.text.as_str()),
                        ApprovalSubject::Edit { changes } => changes.first().map(|c| work::relative(&c.path, &self.context.root.path)),
                        ApprovalSubject::Tool { name, .. } => Some(name.as_str()),
                    };
                    let label = subject.map_or_else(|| title.to_owned(), |s| visible_controls(format!("{title} · {}", pick(s.lines().next().unwrap_or_default(), self.ui.russian))));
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
                    let sensitive = matches!(request.subject, ApprovalSubject::Command { kind: CommandRequest::HumanOnly, .. }) || matches!(&request.subject,ApprovalSubject::Edit { changes } if changes.iter().any(|change|change.kind==ChangeKind::Delete));
                    let color = if !enabled || matches!(request.subject, ApprovalSubject::Questions(_)) {
                        p.secondary
                    } else if sensitive {
                        p.red
                    } else {
                        p.amber
                    };
                    self.item(self.rect(0.), Draw::Border(if sensitive && enabled { p.red } else { p.outline }, gap), None);
                    self.y += gap;
                    let title = worker.as_ref().map_or_else(|| title.to_owned(), |w| format!("{title} · {}", w.as_str()));
                    let icon = self.px(18.);
                    let h = self.ui.line_height(TextRole::Strong);
                    let glyph = if matches!(request.subject, ApprovalSubject::Questions(_)) { icons::Glyph::Pencil } else { icons::Glyph::Shield };
                    self.item(Rect::new(gap, self.y, icon, h), Draw::Glyph(glyph, color), None);
                    let inset = icon + self.px(6.);
                    if enabled && !matches!(request.subject, ApprovalSubject::Questions(_)) {
                        let l = Lang(self.ui.russian);
                        let status = self.context.status;
                        let mode = status.applied.as_ref().or_else(|| status.ready.as_ref().map(|ready| &ready.settings)).map(|settings| settings.permissions).unwrap_or_default();
                        let label = format!("{} · {} ⌄", l.t(Label::Permissions), l.provider_permission(self.interact.acp, mode));
                        let button = (self.ui.measure(&label, TextRole::Caption) + self.px(18.)).min(width);
                        let stacked = self.ui.measure(&title, TextRole::Strong) + inset + button + gap > width;
                        let top = self.y;
                        let room = if stacked { width - inset } else { width - inset - button - gap };
                        self.descriptive_text(&title, TextRole::Strong, p.text, gap + inset, room.max(1.));
                        let y = if stacked { self.y + self.px(6.) } else { top };
                        let rect = Rect::new(if stacked { gap } else { gap + width - button }, y, button, h.max(self.px(24.)));
                        self.button(rect, label, Action::ApprovalMode(request.id));
                        self.y = self.y.max(rect.bottom());
                    } else {
                        self.descriptive_text(&title, TextRole::Strong, p.text, gap + inset, (width - inset).max(1.));
                    }
                    self.y += self.px(6.);
                }
                if let ApprovalSubject::Questions(items) = &request.subject {
                    let mut offset = 0;
                    for (q, item) in items.iter().enumerate() {
                        if !item.header.is_empty() || item.optional {
                            let header = pick(&item.header, self.ui.russian);
                            let optional = self.say("optional", "необязательно");
                            let header = match (item.optional, header.is_empty()) {
                                (false, _) => header,
                                (true, true) => optional.into(),
                                (true, false) => format!("{header} · {optional}").into(),
                            };
                            self.label(self.rect(22.).inset(gap, 0.), header, role, p.secondary);
                            self.y += self.px(22.)
                        }
                        let question = pick(&item.text, self.ui.russian);
                        self.plain(&question, TextRole::Prose, p.text, gap, width, offset);
                        offset += question.len() + 1;
                        if !enabled {
                            continue;
                        }
                        self.question_fields(q, item);
                    }
                } else if let ApprovalSubject::Command { command, cwd, extra, .. } = &request.subject {
                    let inset = self.px(8.);
                    let start = self.y;
                    let slot = self.scene.items.len();
                    self.item(Rect::new(gap, start, width, 0.), Draw::Fill(p.code, self.px(6.)), None);
                    self.y += inset;
                    self.plain(command, TextRole::Code, p.text, gap + inset, (width - 2. * inset).max(1.), 0);
                    self.y += inset;
                    self.scene.items[slot].rect.h = self.y - start;
                    self.y += self.px(5.);
                    let mut offset = command.len() + 1;
                    if cwd.is_none() {
                        let project = format!("{} · {}", self.say("Project", "Проект"), self.context.root.path);
                        self.descriptive_text(&project, TextRole::Caption, p.secondary, gap, width);
                    }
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
                if !matches!(request.subject, ApprovalSubject::Questions(_)) {
                    let environment = Lang(self.ui.russian).target(&self.context.root.target);
                    self.descriptive_text(&environment, TextRole::Caption, p.secondary, gap, width);
                }
                let repeated = |reason: &str| match &request.subject {
                    ApprovalSubject::Questions(items) => items.iter().any(|q| q.text == reason),
                    ApprovalSubject::Command { command, .. } => command == reason,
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

    pub(super) fn async_questions(&mut self) {
        let Some(items) = self.interact.questions.items(self.block, self.context.status) else { return };
        let block = self.block.id;
        let p = self.ui.palette;
        let gap = self.px(10.);
        let width = (self.w - 2. * gap).max(1.);
        self.y += gap;
        let start = self.y;
        let border = self.scene.items.len();
        self.item(self.rect(0.), Draw::Border(p.outline, gap), None);
        self.y += gap;
        self.descriptive_text(self.say("Review your reply in the composer before sending.", "Проверьте ответ в поле сообщения перед отправкой."), TextRole::Caption, p.secondary, gap, width);
        for (i, question) in items.iter().enumerate() {
            self.y += self.px(6.);
            if items.len() > 1 || !matches!(&self.block.body, Body::Assistant { text, .. } if text.trim() == question.text) {
                self.descriptive_text(&question.text, TextRole::Strong, p.text, gap, width);
            }
            self.question_fields(i, question);
        }
        let valid = self.interact.questions.answers(block, items).is_some();
        let label = self.say("Add to draft", "В черновик");
        let w = (self.ui.measure(label, TextRole::Control) + gap * 2.).min(width);
        let rect = Rect::new(gap, self.y + self.px(4.), w, self.px(32.));
        self.item(rect, Draw::Fill(if valid { p.accent } else { p.input }, self.px(7.)), None);
        self.label(rect.inset(gap, 0.), label, TextRole::Control, if valid { p.on_accent } else { p.secondary });
        self.item(rect, Draw::Target(label.into(), None, None), valid.then_some(Action::DraftReply(block)));
        self.y = rect.bottom() + gap;
        self.scene.items[border].rect.h = self.y - start;
    }

    fn question_fields(&mut self, q: usize, item: &Question) {
        let block = self.block.id;
        let p = self.ui.palette;
        let role = TextRole::Control;
        let gap = self.px(10.);
        let width = (self.w - 2. * gap).max(1.);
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
                self.control_text(&detail, TextRole::Caption, if on { p.text } else { p.secondary }, gap * 4., width - gap * 4.);
            }
            self.y += self.px(5.);
            let rect = Rect::new(gap, start, width, self.y - start);
            self.scene.items[bg].rect = rect;
            if on {
                self.item(rect, Draw::Border(p.blue, self.px(6.)), None);
            }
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
            self.item(Rect::new(left, row.y, full - 2. * left, row.h), Draw::Label(visible_controls(shown), TextRole::Control, p.text), Some(Action::Link(change.path.clone(), None)));
            self.y += row.h;
            offset += named.len() + 1;
            let Some(diff) = &change.diff else { continue };
            let lines = copy::changed_lines(diff);
            let first = self.scene.items.len();
            let bar_start = self.scene.bars.len();
            self.w = full - 2. * left;
            self.listing(code::Listing { text: lines, leaf: Leaf::Text, base: offset, language: "diff", file: Some(change.moved_to.as_ref().unwrap_or(&change.path)), lines: None, max_height: Some(self.px(240.)), fold: false });
            self.w = full;
            for bar in &mut self.scene.bars[bar_start..] {
                bar.area.x += left;
                bar.thumb.x += left;
            }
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
        let l = self.cache.layout(self.ui, LayoutText::Plain(text, 0), cache::Format { role, width, color, wrap: true }, None, self.stats);
        let h = l.layout.height();
        self.item(Rect::new(x, self.y, width, h), Draw::Control(l), None);
        self.y += h;
    }

    pub(super) fn descriptive_text(&mut self, text: &str, role: TextRole, color: Color, x: f32, width: f32) {
        let y = self.y;
        self.control_text(text, role, color, x, width);
        self.item(Rect::new(x, y, width, self.y - y), Draw::Description(text.into()), None);
    }

    fn options(&mut self, request: &ApprovalRequest) {
        let p = self.ui.palette;
        let block = self.block.id;
        let pad = self.px(10.);
        let gap = self.px(6.);
        let shortcuts = matches!(request.subject, ApprovalSubject::Questions(_)) && (self.interact.questions.editing() == Some(block) || matches!(self.interact.keyboard,Some(Action::Choice(b,..)|Action::Edit(b,..)|Action::Reply(b,..)) if b==block));
        let role = TextRole::Control;
        let available = (self.w - 2. * pad).max(1.);
        let labels = request
            .options
            .iter()
            .map(|opt| {
                let name = if matches!(request.subject, ApprovalSubject::Questions(_)) && opt.kind == ApprovalChoice::Deny && opt.detail.is_none() { self.say("Skip", "Пропустить").to_owned() } else { Lang(self.ui.russian).option(opt) };
                let hint = match opt.kind {
                    ApprovalChoice::Answer if shortcuts => "   Alt+A",
                    ApprovalChoice::Deny if shortcuts && opt.detail.is_none() => "   Alt+D",
                    _ => "",
                };
                let display = format!("{name}{hint}");
                let width = self.ui.measure(&display, role).ceil() + 1. + 2. * pad;
                (name, display, width)
            })
            .collect::<Vec<_>>();
        let count = labels.len();
        if count == 0 {
            return;
        }
        let natural = labels.iter().map(|(_, _, w)| *w).sum::<f32>() + gap * (count - 1) as f32;
        let columns = if natural <= available {
            count
        } else if count > 2 && count.is_multiple_of(2) && available >= self.px(238.) {
            2
        } else {
            1
        };
        let cell = ((available - gap * (columns - 1) as f32) / columns as f32).floor();
        let primary = request.options.iter().position(|o| matches!(o.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Answer | ApprovalChoice::Grant { whole_session: false, .. }));
        self.y += pad;
        for (row, entries) in labels.chunks(columns).enumerate() {
            if row > 0 {
                self.y += gap;
            }
            let mut cells = Vec::with_capacity(entries.len());
            let mut height = self.px(32.);
            for (column, (name, display, preferred)) in entries.iter().enumerate() {
                let i = row * columns + column;
                let opt = &request.options[i];
                let valid = !matches!((&opt.kind,&request.subject),(ApprovalChoice::Answer,ApprovalSubject::Questions(items)) if self.interact.questions.answers(block,items).is_none());
                let important = valid && primary == Some(i);
                let width = if columns == count && natural <= available { *preferred } else { cell };
                let color = if important {
                    p.on_accent
                } else if valid {
                    p.text
                } else {
                    p.secondary
                };
                let layout = self.cache.layout(self.ui, LayoutText::Plain(display, 0), cache::Format { role, width: (width - 2. * pad).max(1.), color, wrap: true }, None, self.stats);
                height = height.max(layout.layout.height() + pad);
                let bg = if important {
                    p.accent
                } else if matches!(opt.kind, ApprovalChoice::Deny | ApprovalChoice::DenyAlways | ApprovalChoice::DenyAndStop) {
                    p.code
                } else {
                    p.input
                };
                cells.push((name, width, layout, bg, valid.then_some(Action::Reply(block, request.id, i))));
            }
            let mut x = pad;
            for (name, width, layout, bg, action) in cells {
                let rect = Rect::new(x, self.y, width, height);
                self.item(rect, Draw::Fill(bg, self.px(7.)), None);
                if bg != p.accent {
                    self.item(rect, Draw::Border(p.outline, self.px(7.)), None);
                }
                let widest = layout.layout.lines().iter().map(|line| line.width).fold(0., f32::max);
                let dx = ((width - widest) * 0.5).floor().max(0.);
                let dy = ((height - layout.layout.height()) * 0.5).floor();
                self.item(rect.inset(dx, dy), Draw::Control(layout), None);
                self.item(rect, Draw::Target(name.clone(), None, None), action);
                x = rect.right() + gap;
            }
            self.y += height;
        }
    }
}
