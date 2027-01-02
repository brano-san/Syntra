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
    other: HashSet<(BlockId, usize)>,
    chosen: HashMap<(BlockId, usize), Vec<usize>>,
    input: HashMap<(BlockId, usize), crate::editor::Editor>,
    pub(super) dragging: bool,
    pub(super) caret: Option<Rect>,
    sent: HashMap<BlockId, Sent>,
    focus: Option<(BlockId, usize)>,
    review: Option<(BlockId, ApprovalId, usize, ApprovalOption)>,
    last: Option<(BlockId, usize)>,
}

impl Questions {
    pub fn clear(&mut self, block: BlockId) {
        self.other.retain(|(b, _)| *b != block);
        self.chosen.retain(|(b, _), _| *b != block);
        self.input.retain(|(b, _), _| *b != block);
        self.sent.remove(&block);
        if self.review.as_ref().is_some_and(|(b, ..)| *b == block) {
            self.review = None;
        }
        self.focus = self.focus.filter(|(b, _)| *b != block);
        self.last = self.last.filter(|(b, _)| *b != block);
    }

    pub(super) fn not_sent(&mut self, id: ApprovalId) -> Option<BlockId> {
        let block = self.sent.iter().find(|(_, sent)| sent.id == id).map(|(block, _)| *block)?;
        self.sent.remove(&block);
        Some(block)
    }

    pub fn update(&mut self, status: &SessionStatus) {
        if let Some((id, _)) = self.focus {
            if !status.approvals.iter().any(|a| a.block == id && Some(a.request.id.connection) == status.connection && !a.answered) {
                self.clear(id);
            }
        }
        if let Some((block, id, i, ref option)) = self.review {
            if !status.approvals.iter().any(|p| p.block == block && !p.answered && p.request.id == id && status.connection == Some(id.connection) && p.request.options.get(i) == Some(option)) {
                self.review = None;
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
            let e = self.input.entry((block, index)).or_default();
            e.select_all();
            e.insert(value, false);
        }
    }
    pub fn pending<'a>(&self, (block, q): (BlockId, usize), status: &'a SessionStatus) -> Option<&'a Question> {
        let waits = |a: &&syntra_core::session::PendingApproval| a.block == block && !a.answered && status.connection == Some(a.request.id.connection) && (a.worker.is_some() || !a.request.pinned_question());
        let approval = status.approvals.iter().find(waits).filter(|_| !self.sent.contains_key(&block))?;
        let ApprovalSubject::Questions(items) = &approval.request.subject else { return None };
        items.get(q).filter(|q| q.free_text)
    }
    pub fn write(&mut self, answer: (BlockId, usize), text: &str, status: &SessionStatus) -> Option<bool> {
        let multiple = self.pending(answer, status)?.multiple;
        Some(self.append(answer, multiple, text, false))
    }
    fn append(&mut self, answer: (BlockId, usize), multiple: bool, text: &str, typing: bool) -> bool {
        let editor = self.input.entry(answer).or_default();
        editor.preedit = Default::default();
        if editor.draft.text.len() - editor.selection().len() + text.len() > 16384 {
            return false;
        }
        if !text.chars().all(char::is_control) {
            editor.insert(text, typing);
            self.other.insert(answer);
            if !multiple {
                self.chosen.remove(&answer);
            }
        }
        true
    }
    #[cfg(test)]
    pub fn typed(&self) -> impl Iterator<Item = ((BlockId, usize), &str)> {
        self.input.iter().map(|(key, editor)| (*key, editor.draft.text.as_str())).filter(|(_, text)| !text.is_empty())
    }
    pub(super) fn hides(&self, answer: (BlockId, usize), status: &SessionStatus) -> bool {
        self.pending(answer, status).is_none_or(|question| question.secret)
    }
    pub(super) fn editor(&mut self, answer: (BlockId, usize)) -> Option<&mut crate::editor::Editor> {
        self.input.get_mut(&answer)
    }
    pub(super) fn length(&self, answer: (BlockId, usize)) -> Option<usize> {
        self.input.get(&answer).map(|editor| editor.draft.text.len())
    }
    pub fn editing(&self) -> Option<(BlockId, usize)> {
        self.focus
    }
    pub fn last_edited(&self) -> Option<(BlockId, usize)> {
        self.last
    }
    pub fn focus_edit(&mut self, block: BlockId, q: usize) {
        self.focus = Some((block, q));
        self.last = self.focus;
    }
    pub fn blur(&mut self) {
        if let Some(editor) = self.focus.and_then(|key| self.input.get_mut(&key)) {
            editor.preedit = Default::default();
        }
        self.focus = None;
        self.dragging = false;
        self.caret = None;
    }
    pub(super) fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, block: BlockId, q: usize, rect: Rect, hint: &str) {
        let key = (block, q);
        let focused = self.focus == Some(key);
        let editor = self.input.entry(key).or_default();
        let k = ui.scale;
        let caret = editor.draw(ui, Rect::new(rect.x + 30. * k, rect.y + 6. * k, (rect.w - 40. * k).max(k), rect.h - 12. * k), focused, hint);
        if focused {
            self.caret = caret;
        }
    }

    pub(super) fn pointer(&mut self, x: f32, y: f32, extend: bool, clicks: u8, status: &SessionStatus) {
        if let Some(key) = self.focus.filter(|key| !self.hides(*key, status)) {
            self.input.entry(key).or_default().pointer(x, y, extend, clicks);
            self.dragging = true;
        }
    }

    pub(super) fn composing(&self) -> bool {
        self.focus.and_then(|key| self.input.get(&key)).is_some_and(|e| !e.preedit.text.is_empty())
    }
    fn items<'a>(&self, block: &'a Block, status: &'a SessionStatus) -> Option<&'a [Question]> {
        match &block.body {
            Body::Approval { request, resolution: None, .. } if !self.sent.contains_key(&block.id) => match &waiting(status, request, block.id)?.subject {
                ApprovalSubject::Questions(items) => Some(items),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn handle(&mut self, e: &Event, doc: &Document, status: &SessionStatus) -> bool {
        let Some(key) = self.focus else { return false };
        let Some(item) = doc.block(key.0).and_then(|b| self.items(b, status)).and_then(|items| items.get(key.1)).filter(|q| q.free_text) else {
            self.clear(key.0);
            return false;
        };
        let editor = self.input.entry(key).or_default();
        match e {
            Event::Text(s) => {
                let multiple = item.multiple;
                self.append(key, multiple, s, true);
            }
            Event::Preedit(preedit) if !item.secret => editor.preedit = preedit.clone(),
            Event::Key { key: Key::Escape, pressed: true, .. } if !editor.preedit.text.is_empty() => editor.preedit = Default::default(),
            Event::Key { key: Key::Escape, pressed: true, .. } => self.blur(),
            Event::Key { key: k, mods, pressed: true, .. } if !mods.alt => return editor.key(*k, *mods),
            _ => return false,
        }
        true
    }

    pub(super) fn toggle_other(&mut self, block: &Block, q: usize, status: &SessionStatus) {
        if !self.items(block, status).and_then(|items| items.get(q)).is_some_and(|item| item.free_text && item.multiple) {
            return;
        }
        self.blur();
        let key = (block.id, q);
        if !self.other.remove(&key) {
            self.other.insert(key);
        }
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
            self.focus = None;
            if !item.multiple {
                chosen.clear();
            }
            if !item.multiple || self.input.get(&key).is_none_or(|editor| editor.draft.text.trim().is_empty()) {
                self.other.remove(&key);
                if let Some(editor) = self.input.get_mut(&key) {
                    editor.preedit = Default::default();
                }
            }
            if selected && (item.multiple || item.optional) {
                chosen.retain(|i| *i != index)
            } else {
                chosen.push(index)
            }
        } else if item.free_text {
            self.other.insert(key);
            if !item.multiple {
                chosen.clear()
            }
            self.focus_edit(key.0, key.1);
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
            if self.other.contains(&key) {
                let s = self.input.get(&key).map(|e| &e.draft.text).filter(|s| !s.trim().is_empty())?;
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

    pub(super) fn cancel_review(&mut self) -> bool {
        self.review.take().is_some()
    }

    pub fn reply(&mut self, block: &Block, id: ApprovalId, i: usize, status: &SessionStatus, session: SessionId, confirm: bool) -> Option<Effect> {
        let Body::Approval { request, resolution: None, .. } = &block.body else { return None };
        if self.sent.contains_key(&block.id) || id != request.id {
            return None;
        }
        let failures = status.approvals.iter().find(|p| p.request.id == id)?.failures;
        let request = waiting(status, request, block.id)?;
        let option = request.options.get(i)?;
        let review = matches!(option.kind, ApprovalChoice::AllowRule { .. } | ApprovalChoice::AllowMode { .. } | ApprovalChoice::AllowSession | ApprovalChoice::Grant { whole_session: true, .. });
        if review && !confirm {
            self.review = Some((block.id, id, i, option.clone()));
            return None;
        }
        if review != confirm || confirm && !self.review.as_ref().is_some_and(|(b, a, n, o)| (*b, *a, *n) == (block.id, id, i) && o == option) {
            return None;
        }
        let answers = match (&request.subject, &option.kind) {
            (ApprovalSubject::Questions(questions), ApprovalChoice::Answer) => self.answers(block.id, questions)?,
            _ => Answers::default(),
        };
        self.focus = self.focus.filter(|(focused, _)| *focused != block.id);
        self.last = self.last.filter(|(edited, _)| *edited != block.id);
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
    if pending.worker.is_none() && request.pinned_question() {
        return None;
    }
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

    fn cyber_notice(&mut self, severity: Severity, text: &str, detail: Option<&str>, editable: bool) {
        let p = self.ui.palette;
        let color = match severity {
            Severity::Error => p.red,
            Severity::Warning => p.amber,
            _ => p.secondary,
        };
        let text = pick(text, self.ui.russian);
        let (title, reason) = text.split_once('\n').unwrap_or((&text, ""));
        self.plain(title, TextRole::Control, color, 0., self.w, 0);
        if !reason.is_empty() {
            self.plain(reason, TextRole::Control, p.text, 0., self.w, title.len() + 1);
        }
        let expand = Expanded { section: Some(severity as u32), ..Expanded::new(self.block.id, None) };
        let open = self.state.expanded.contains(&expand);
        let h = self.px(26.);
        let gap = self.px(12.);
        let mut x = 0.;
        if detail.is_some() || editable {
            self.y += self.px(4.);
            if detail.is_some() {
                let label = self.say("Details", "Подробнее");
                let w = (self.ui.measure(label, TextRole::Caption) + self.px(20.)).min(self.w);
                self.item(Rect::new(0., self.y, w, h), Draw::TurnSummary(label.into(), open), Some(Action::Expand(expand)));
                x = w + gap;
            }
            if editable {
                let label = self.say("Edit request", "Изменить запрос");
                let w = (self.ui.measure(label, TextRole::Caption) + self.px(16.)).min(self.w);
                if x > 0. && x + w > self.w {
                    self.y += h;
                    x = 0.;
                }
                self.button(Rect::new(x, self.y, w, h), label, Action::EditPrompt(self.block.id));
            }
            self.y += h;
        }
        if let Some(detail) = detail.filter(|_| open) {
            self.y += self.px(4.);
            self.plain(detail, TextRole::Caption, p.secondary, 0., self.w, text.len() + 1);
            for (url, label) in [("https://help.openai.com", self.say("Open Help Center", "Открыть справочный центр")), ("https://chatgpt.com/cyber", self.say("Cybersecurity access", "Доступ к функциям кибербезопасности"))]
            {
                if detail.split_whitespace().any(|word| word.trim_end_matches(['.', ',', ')', '/']) == url) {
                    let w = (self.ui.measure(label, TextRole::Caption) + self.px(2.)).min(self.w);
                    self.item(Rect::new(0., self.y, w, h), Draw::Label(label.into(), TextRole::Caption, p.blue), Some(Action::Link(url.into(), None)));
                    self.y += h;
                }
            }
        }
    }

    fn answer_cards(&mut self, reply: &syntra_core::records::QuestionReply) {
        let p = self.ui.palette;
        let gap = self.px(10.);
        let inset = self.px(8.);
        let width = (self.w - gap * 2.).max(1.);
        let mut offset = 0;
        for (index, pair) in reply.pairs.iter().enumerate() {
            if index != 0 {
                self.y += inset;
            }
            let top = self.y;
            self.y += gap;
            self.plain(&pair.text, TextRole::Prose, p.text, gap, width, offset);
            offset += pair.text.len() + 1;
            self.y += inset;
            let row = self.y;
            let bg = self.scene.items.len();
            self.item(self.rect(0.), Draw::Fill(p.input, self.px(7.)), None);
            self.y += inset;
            let confirmed = matches!(reply.delivery, Delivery::Accepted | Delivery::Sent);
            let mark = if confirmed { self.px(22.) } else { 0. };
            self.plain(&pair.answer, TextRole::Prose, p.text, gap + inset, (width - inset * 2. - mark).max(1.), offset);
            offset += pair.answer.len() + 1;
            self.y += inset;
            let height = self.y - row;
            self.scene.items[bg].rect = Rect::new(gap, row, width, height);
            if confirmed {
                self.item(Rect::new(gap + width - inset - self.px(16.), row, self.px(16.), height), Draw::Glyph(icons::Glyph::Confirmed, p.green), None);
            }
            self.y += gap;
            self.item(Rect::new(1., top, (self.w - 2.).max(1.), self.y - top), Draw::Border(p.outline, self.px(11.)), None);
        }
        let (state, color) = match reply.delivery {
            Delivery::Accepted => return,
            Delivery::Sent => (self.say("Sent", "Отправлено"), p.secondary),
            Delivery::Queued => (self.say("Waiting to send", "Ожидает отправки"), p.secondary),
            Delivery::Rejected => (self.say("Not sent", "Не отправлено"), p.red),
            Delivery::Unconfirmed => (self.say("Delivery unconfirmed", "Доставка не подтверждена"), p.amber),
        };
        self.label(self.rect(22.), state, TextRole::Caption, color);
        self.y += self.px(22.);
    }

    pub fn card(&mut self, body: &Body) {
        let p = self.ui.palette;
        let block = self.block.id;
        let role = TextRole::Control;
        let gap = self.px(10.);
        match body {
            Body::User { answers: Some(reply), .. } | Body::Approval { answers: Some(reply), .. } => self.answer_cards(reply),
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
            Body::Cybersecurity { severity, text, detail, prompt } => self.cyber_notice(*severity, text, detail.as_deref(), *severity == Severity::Error && prompt.is_some()),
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
                    let mut visible = true;
                    if *severity == Severity::Warning {
                        let expand = Expanded::new(self.block.id, None);
                        visible = self.state.expanded.contains(&expand);
                        let label = self.say("Details", "Подробнее");
                        let w = (self.ui.measure(label, TextRole::Caption) + self.px(20.)).min(self.w);
                        let h = self.px(26.);
                        self.item(Rect::new(0., self.y, w, h), Draw::TurnSummary(label.into(), visible), Some(Action::Expand(expand)));
                        self.y += h;
                    }
                    if visible {
                        self.plain(&pick(detail, self.ui.russian), TextRole::Caption, p.secondary, 0., self.w, text.len() + 1)
                    }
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
            Body::Approval { request, worker, resolution, .. } => {
                let gap = self.px(12.);
                let live = waiting(self.context.status, request, block).filter(|_| resolution.is_none() && !self.interact.questions.sent.contains_key(&block));
                let enabled = live.is_some();
                let request = live.unwrap_or(request);
                let dismissed = worker.is_none() && self.interact.dismissed_questions.contains(&block);
                let title = match resolution {
                    Some(ApprovalResolution::Withdrawn) | None if dismissed => self.say("Question dismissed", "Вопрос скрыт"),
                    Some(ApprovalResolution::Allowed) => self.say("Allowed on this PC", "Разрешено на ПК"),
                    Some(ApprovalResolution::Denied) if matches!(request.subject, ApprovalSubject::Questions(_)) => self.say("Question skipped", "Вопрос пропущен"),
                    Some(ApprovalResolution::Denied) => self.say("Denied on this PC", "Отклонено на ПК"),
                    Some(ApprovalResolution::Answered) => self.say("Reply accepted on this PC", "Ответ принят на ПК"),
                    Some(ApprovalResolution::Withdrawn) => self.say("Withdrawn", "Запрос отозван"),
                    None if request.pinned_question() => self.say("Question", "Вопрос"),
                    None if !enabled && !self.context.status.approvals.iter().any(|a| a.request.id == request.id && Some(a.request.id.connection) == self.context.status.connection) => self.say("Request no longer active", "Запрос больше не активен"),
                    None if !enabled => self.say("Waiting for confirmation", "Ожидается подтверждение"),
                    None => match &request.subject {
                        ApprovalSubject::Command { kind: CommandRequest::HumanOnly, .. } => self.say("Human approval required", "Нужно разрешение человека"),
                        ApprovalSubject::Command { kind: CommandRequest::WriteStdin, .. } => self.say("Allow input to the command?", "Разрешить ввод в команду?"),
                        ApprovalSubject::Command { .. } => self.say("Allow this command?", "Разрешить запуск команды?"),
                        ApprovalSubject::Edit { .. } => self.say("Allow file changes?", "Разрешить изменение файлов?"),
                        subject if crate::strings::plan(subject).is_some() => self.say("Approve this plan?", "Одобрить этот план?"),
                        ApprovalSubject::Tool { .. } => self.say("Allow tool use?", "Разрешить вызов инструмента?"),
                        ApprovalSubject::Questions(_) => self.say("Your input is needed", "Нужен ваш ответ"),
                    },
                };
                let width = (self.w - 2. * gap).max(1.);
                let toggle = Expanded::new(block, None);
                let compact = resolution.is_some() || worker.is_none() && request.pinned_question();
                if compact {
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
                    self.item(self.rect(0.), Draw::Fill(p.raised.alpha(255), gap), None);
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
                        let label = format!("{} · {}", l.t(Label::Permissions), self.interact.provider.map_or_else(|| l.permission(mode), |provider| l.provider_permission(provider, mode)));
                        let button = (self.ui.measure(&label, TextRole::Caption) + self.px(32.)).min(width);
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
                let body_start = self.scene.items.len();
                let body_top = self.y;
                let cap = (self.interact.pane_height.max(self.viewport_height) * 0.75).min((self.viewport_height - self.px(16.)).max(0.));
                if let ApprovalSubject::Questions(items) = &request.subject {
                    if enabled && resolution.is_none() {
                        let hint = self.say("The agent is waiting for this answer. Reply here to continue. Drafts and queued messages cannot answer this request.", "Агент ждёт ответа здесь. Черновик и сообщение в очереди не закроют этот запрос.");
                        self.descriptive_text(hint, TextRole::Caption, p.secondary, gap, width);
                        self.y += self.px(6.);
                    }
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
                        if request.pinned_question() && worker.is_none() {
                            for choice in &item.choices {
                                let label = if choice.description.is_empty() { format!("• {}", choice.label) } else { format!("• {} — {}", choice.label, choice.description) };
                                self.descriptive_text(&label, TextRole::Control, p.secondary, gap, width);
                            }
                        } else if enabled {
                            self.question_fields(q, item);
                        }
                    }
                } else if let ApprovalSubject::Command { command, cwd, extra, .. } = &request.subject {
                    if !command.is_empty() {
                        let rows = request.options.len() + usize::from(self.interact.can_grant);
                        let preview = (cap - body_top - self.px(132. + rows as f32 * 40.)).clamp(self.px(60.), self.px(148.));
                        self.preview(command, 0, self.say("Command", "Команда"), preview);
                        self.y += self.px(5.);
                    }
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
                } else if let Some(plan) = crate::strings::plan(&request.subject) {
                    self.inset(gap, |card| {
                        let content = card.cache.markdown(plan);
                        card.markdown(&content, plan);
                    });
                    self.y += self.px(6.);
                    if enabled && self.interact.provider == Some(ProviderKind::Kimi) {
                        let hint = self.say("After approval Kimi leaves plan mode and asks before edits.", "После одобрения Kimi выйдет из режима плана и будет спрашивать перед правками.");
                        self.descriptive_text(hint, TextRole::Caption, p.secondary, gap, width);
                    }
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
                    if !compact && !matches!(request.subject, ApprovalSubject::Questions(_)) {
                        self.limit_approval(body_top, body_start, cap);
                    }
                }
                self.y += gap;
                if !compact {
                    self.scene.items[0].rect.h = self.y;
                    self.scene.items[1].rect.h = self.y;
                }
            }
            Body::Work(_) | Body::Assistant { .. } => {}
        }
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
            let label = pick(&choice.label, self.ui.russian);
            let detail = pick(&choice.description, self.ui.russian);
            let start = self.y + self.px(4.);
            self.y = start + self.px(5.);
            let bg = self.scene.items.len();
            self.item(self.rect(0.), Draw::Fill(if on { p.accent.alpha(30) } else { p.input }, self.px(6.)), None);
            self.item(Rect::new(gap * 2., self.y, gap * 2., self.ui.line_height(role)), Draw::Glyph(icons::Glyph::Choice { multiple: item.multiple, selected: on }, if on { p.accent } else { p.secondary }), None);
            self.control_text(&label, role, p.text, gap * 4., width - gap * 4.);
            if !detail.is_empty() {
                self.control_text(&detail, TextRole::Caption, if on { p.text } else { p.secondary }, gap * 4., width - gap * 4.);
            }
            self.y += self.px(5.);
            let rect = Rect::new(gap, start, width, self.y - start);
            self.scene.items[bg].rect = rect;
            if on {
                self.item(rect, Draw::Border(p.accent, self.px(6.)), None);
            }
            self.item(rect, Draw::Target(label.into_owned(), Some(detail.into_owned()), Some(on)), Some(Action::Choice(block, q, Some(i))));
        }
        if item.free_text {
            let text = form.input.get(&key).map_or("", |e| e.draft.text.as_str());
            let placeholder = self.say("Your answer", "Ваш ответ");
            let focused = form.focus == Some(key);
            let selected = form.other.contains(&key);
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
            self.item(self.rect(0.), Draw::Fill(if selected { p.accent.alpha(30) } else { p.input }, self.px(6.)), None);
            self.y = start + self.px(6.);
            if item.secret {
                self.control_text(&value, role, if text.is_empty() { p.secondary } else { p.text }, 4. * gap, width - 4. * gap);
            } else {
                let line = self.ui.line_height(TextRole::Prose);
                self.y += form.input.get(&key).map_or(line, |ed| ed.measure(self.ui, (width - 4. * gap).max(1.), 3. * line, &mut None).0);
            }
            self.y += self.px(6.);
            let rect = Rect::new(gap, start, width, self.y - start);
            self.scene.items[bg].rect = rect;
            self.item(Rect::new(gap * 2., rect.y + rect.h * 0.5 - gap, gap * 2., gap * 2.), Draw::Glyph(icons::Glyph::Choice { multiple: item.multiple, selected }, if selected { p.accent } else { p.secondary }), None);
            self.item(rect, Draw::Border(if selected { p.accent } else { p.border }, self.px(6.)), None);
            if focused {
                self.item(rect.inset(self.px(2.), self.px(2.)), Draw::Border(p.focus, self.px(4.)), None);
            }
            self.item(rect, Draw::Target(placeholder.into(), None, Some(selected)), Some(Action::Edit(block, q)));
            if item.multiple {
                self.item(Rect { w: gap * 4., ..rect }, Draw::Target(self.say("Include custom answer", "Включить свой ответ").into(), None, Some(selected)), Some(Action::Choice(block, q, None)));
            }
            if selected && text.trim().is_empty() {
                self.descriptive_text(self.say("Enter an answer", "Введите ответ"), TextRole::Caption, p.secondary, gap, width);
            }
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
            self.inset_listing(left, code::Listing { text: lines, leaf: Leaf::Text, base: offset, language: "diff", file: Some(change.moved_to.as_ref().unwrap_or(&change.path)), lines: None, max_height: Some(self.px(240.)), fold: false });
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

    fn preview(&mut self, text: &str, base: usize, title: &str, max_height: f32) {
        let p = self.ui.palette;
        let pad = self.px(8.);
        let gap = self.px(12.);
        let width = (self.w - 2. * gap).max(1.);
        let h = self.px(26.).max(self.ui.line_height(TextRole::Caption));
        let region = (self.block.id, Leaf::Text, base);
        let head = Rect::new(gap, self.y, width, h);
        self.item(head, Draw::Fill(p.input, self.px(5.)), None);
        self.icon(Rect::new(head.right() - h, self.y, h, h), icons::Glyph::Copy, Action::CopyPreview(region, text.len()));
        self.y += h;
        let bars = self.scene.bars.len();
        if text.len() <= 16384 {
            let room = (width - 2. * pad - self.px(4.)).max(1.);
            let layout = self.cache.layout(self.ui, LayoutText::Approval(text, base), cache::Format { role: TextRole::Code, width: room, color: p.text, wrap: true }, None, self.stats);
            let full = layout.layout.height();
            let line = self.ui.line_height(TextRole::Code).max(1.);
            let height = full.min((max_height / line).floor().max(1.) * line);
            let max = full - height;
            let y = self.interact.pan.get(&region).map_or(0., |p| p.1.min(max).round());
            let area = Rect::new(gap, self.y, width, height + 2. * pad);
            self.item(area, Draw::Fill(p.code, self.px(5.)), None);
            let clip = Rect::new(gap + pad, self.y + pad, room, height);
            self.scene.items.push(Item { rect: Rect { y: clip.y - y, h: full, ..clip }, draw: Draw::Text(Leaf::Text, layout), action: None, clip: Some(clip) });
            self.bar(area, Some(region), false, y as f64, max as f64);
            self.y = area.bottom();
        } else {
            self.inset_listing(gap, code::Listing { text, leaf: Leaf::Text, base, language: "", file: None, lines: None, max_height: Some(max_height), fold: false });
        }
        let label = if self.scene.bars.len() > bars { format!("{title} · {}", self.say("Scroll to inspect", "Прокрутите для просмотра")) } else { title.to_owned() };
        self.label(Rect::new(gap + pad, head.y, (width - h - pad).max(0.), h), label, TextRole::Caption, p.secondary);
    }

    fn inset_listing(&mut self, left: f32, list: code::Listing<'_>) {
        self.inset(left, |card| card.listing(list));
    }

    fn inset(&mut self, left: f32, draw: impl FnOnce(&mut Self)) {
        let first = self.scene.items.len();
        let bar_start = self.scene.bars.len();
        let full = self.w;
        self.w = (full - 2. * left).max(1.);
        draw(self);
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
    }

    fn limit_approval(&mut self, top: f32, start: usize, cap: f32) {
        let bottom = cap - self.px(12.);
        let h = (bottom - top).max(self.px(34.));
        let max = self.y - top - h;
        if max <= 0. {
            return;
        }
        let region = (self.block.id, Leaf::Text, usize::MAX);
        let area = Rect::new(0., top, self.w, h);
        let shift = self.interact.pan.get(&region).map_or(0., |p| p.1.min(max).round());
        for item in &mut self.scene.items[start..] {
            item.rect.y -= shift;
            let mut clip = item.clip.unwrap_or(Rect { y: top + shift, ..area });
            clip.y -= shift;
            item.clip = Some(frame::intersect(clip, area));
        }
        for bar in &mut self.scene.bars {
            bar.area.y -= shift;
            bar.thumb.y -= shift;
            bar.thumb = frame::intersect(bar.thumb, area);
            bar.area = frame::intersect(bar.area, area);
        }
        self.bar(area, Some(region), false, f64::from(shift), f64::from(max));
        self.scene.bars.rotate_right(1);
        self.y = top + h;
    }

    fn options(&mut self, request: &ApprovalRequest) {
        let p = self.ui.palette;
        let block = self.block.id;
        let pad = self.px(12.);
        let gap = self.px(6.);
        let role = TextRole::Control;
        let available = (self.w - 2. * pad).max(1.);
        let l = Lang(self.ui.russian);
        let mut actions = Vec::new();
        if let Some((_, _, i, option)) = self.interact.questions.review.as_ref().filter(|(b, id, i, o)| *b == block && *id == request.id && request.options.get(*i) == Some(o)) {
            self.y += gap;
            self.descriptive_text(&l.offer_button(self.interact.provider, request, option), TextRole::Strong, p.amber, pad, available);
            self.y += self.px(4.);
            let offset = copy::option_offset(request, *i, self.ui.russian);
            let label = self.say("Review scope", "Область действия");
            let scope = if self.interact.provider == Some(ProviderKind::Kimi) {
                self.say("Kimi will not ask again for the same command or path until this chat is closed. Anything else still needs approval.", "Kimi не спросит повторно о той же команде или пути, пока чат открыт. Всё остальное потребует разрешения.").to_owned()
            } else {
                l.option(option)
            };
            self.preview(&scope, offset, label, self.px(110.));
            actions.push((self.say("Back to choices", "К вариантам").to_owned(), Some(Action::BackToOptions(block, request.id)), p.input));
            actions.push((self.say("Confirm", "Подтвердить").to_owned(), Some(Action::ConfirmRule(block, request.id, *i)), p.input));
        } else {
            let primary = request.options.iter().position(|o| matches!(o.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Answer));
            let questions = matches!(request.subject, ApprovalSubject::Questions(_));
            let provider = self.interact.provider;
            let button = |option: &ApprovalOption| l.offer_button(provider, request, option);
            for (i, opt) in request.options.iter().enumerate() {
                let mut name = if questions && opt.kind == ApprovalChoice::Deny && opt.id != "cancel" { self.say("Skip", "Пропустить").to_owned() } else { button(opt) };
                if !questions && request.options.iter().enumerate().any(|(j, other)| i != j && button(other) == name) {
                    let ordinal = request.options[..i].iter().filter(|other| button(other) == name).count() + 1;
                    name = format!("{name} {ordinal}");
                }
                if matches!(opt.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Deny | ApprovalChoice::DenyAlways | ApprovalChoice::DenyAndStop) {
                    if let Some(detail) = opt.detail.as_ref().filter(|_| provider != Some(ProviderKind::Kimi)) {
                        self.y += self.px(3.);
                        let text = visible_controls(format!("{name} · {}", l.pick(detail)));
                        self.descriptive_text(&text, TextRole::Caption, p.secondary, pad, available);
                    }
                }
                let valid = !matches!((&opt.kind,&request.subject),(ApprovalChoice::Answer,ApprovalSubject::Questions(items)) if self.interact.questions.answers(block,items).is_none());
                let bg = if valid && primary == Some(i) {
                    p.accent
                } else if matches!(opt.kind, ApprovalChoice::DenyAndStop) {
                    p.red.alpha(19)
                } else {
                    p.input
                };
                actions.push((name, valid.then_some(Action::Reply(block, request.id, i)), bg));
                let status = self.context.status;
                if self.interact.can_grant
                    && !actions.iter().any(|(_, a, _)| matches!(a, Some(Action::Grant(_))))
                    && opt.kind == ApprovalChoice::AllowOnce
                    && opt.detail.is_none()
                    && matches!(request.subject, ApprovalSubject::Command { .. } | ApprovalSubject::Tool { .. } | ApprovalSubject::Edit { .. })
                    && status.approvals.iter().any(|a| a.request.id == request.id && a.worker.is_none() && !a.answered)
                    && status.turn.as_ref().is_some_and(|t| !t.interrupting)
                    && !status.applied.as_ref().or_else(|| status.ready.as_ref().map(|r| &r.settings)).is_some_and(|s| s.permissions == syntra_core::command::PermissionMode::Full)
                {
                    actions.push((self.say("Grant full access", "Предоставить полный доступ").to_owned(), Some(Action::Grant(request.id)), p.input));
                }
            }
        }
        if actions.is_empty() {
            return;
        }
        let rank = |action: &Option<Action>| match action {
            Some(Action::Reply(_, _, i)) => match request.options[*i].kind {
                ApprovalChoice::AllowOnce | ApprovalChoice::Answer => 0,
                ApprovalChoice::Deny => 3,
                ApprovalChoice::DenyAndStop => 4,
                _ => 1,
            },
            Some(Action::Grant(_)) => 2,
            _ => 0,
        };
        actions.sort_by_key(|(_, a, _)| rank(a));
        let icon = self.px(16.);
        let leading = pad + icon + self.px(8.);
        let mut height = self.px(34.);
        let mut cells = Vec::with_capacity(actions.len());
        for (name, action, bg) in actions {
            let priority = rank(&action);
            let ink = if action.is_none() {
                p.secondary
            } else if bg == p.accent {
                p.on_accent
            } else if priority == 4 {
                p.red
            } else {
                p.text
            };
            let layout = self.cache.layout(self.ui, LayoutText::Plain(&name, 0), cache::Format { role, width: (available - leading - pad).max(1.), color: ink, wrap: true }, None, self.stats);
            height = height.max(layout.layout.height() + self.px(10.));
            cells.push((name, action, bg, ink, priority, layout));
        }
        self.y += pad;
        let mut denied = false;
        for (index, (name, action, bg, ink, priority, layout)) in cells.into_iter().enumerate() {
            if index > 0 {
                self.y += gap;
            }
            if priority >= 3 && !denied {
                denied = true;
                if index > 0 {
                    self.item(Rect::new(pad, self.y, available, self.px(1.)), Draw::Fill(p.border, 0.), None);
                    self.y += gap;
                }
            }
            let rect = Rect::new(pad, self.y, available, height);
            self.item(rect, Draw::Fill(bg, self.px(7.)), None);
            if bg != p.accent {
                self.item(
                    rect,
                    Draw::Border(
                        if matches!(action, Some(Action::ConfirmRule(..))) {
                            p.amber
                        } else if priority == 4 {
                            p.red.alpha(115)
                        } else {
                            p.outline
                        },
                        self.px(7.),
                    ),
                    None,
                );
            }
            let glyph = match priority {
                3 | 4 => icons::Glyph::Reject,
                1 | 2 => icons::Glyph::Shield,
                _ if matches!(action, Some(Action::BackToOptions(..))) => icons::Glyph::Reject,
                _ => icons::Glyph::Confirmed,
            };
            self.item(Rect::new(pad * 2., self.y + (height - icon) * 0.5, icon, icon), Draw::Glyph(glyph, ink), None);
            let dy = ((height - layout.layout.height()) * 0.5).floor();
            self.item(Rect::new(rect.x + leading, rect.y + dy, (rect.w - leading - pad).max(1.), layout.layout.height()), Draw::Control(layout), None);
            let hint = if let (ApprovalSubject::Questions(_), Some(Action::Reply(_, _, i))) = (&request.subject, &action) {
                match request.options[*i].kind {
                    ApprovalChoice::Answer => Some("Alt+A".to_owned()),
                    ApprovalChoice::Deny if request.options.iter().position(|o| o.kind == ApprovalChoice::Deny) == Some(*i) => Some("Alt+D".to_owned()),
                    _ => None,
                }
            } else {
                None
            };
            self.item(rect, Draw::Target(name, hint, None), action);
            self.y += height;
        }
    }
}
