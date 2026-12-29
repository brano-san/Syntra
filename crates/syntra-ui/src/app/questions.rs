use super::*;
use crate::transcript::ReplyMode;
use syntra_core::session::QuestionChange;

mod draw;
#[cfg(test)]
mod tests;
pub(super) use draw::draw;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Op {
    Choose(usize, usize),
    Navigate(bool),
    Dismiss,
    Reopen(ApprovalId),
    Insert,
    Send(Option<ApprovalId>),
    Skip(ApprovalId),
    Queue,
    Scroll(bool),
}

#[derive(PartialEq)]
enum Sending {
    Protocol(ApprovalId),
    Message(NativeId, bool),
}

struct Input {
    editor: Editor,
    choice: Option<usize>,
}

struct Card {
    data: QuestionGroup,
    request: Option<ApprovalId>,
    fields: Vec<Input>,
    sending: Option<Sending>,
    uncertain_message: Option<NativeId>,
    scroll: f32,
    focus: Option<usize>,
    failed: bool,
}

impl Card {
    fn new(mut data: QuestionGroup, request: Option<ApprovalId>) -> Self {
        let mut saved = std::mem::take(&mut data.replies).into_iter();
        let fields = data
            .items
            .iter()
            .map(|q| {
                let value = saved.next().unwrap_or_default();
                let text = if !value.text.is_empty() && value.text.len() <= 16384 && !side::sensitive(&value.text) { value.text } else { String::new() };
                let choice = value.choice.filter(|i| *i < q.choices.len());
                Input { editor: Editor::from_draft(Draft { text, cursor: value.cursor, ..Default::default() }), choice }
            })
            .collect();
        Self { data, request, fields, sending: None, uncertain_message: None, scroll: 0., focus: None, failed: false }
    }

    fn snapshot(&self) -> QuestionGroup {
        let mut data = self.data.clone();
        data.uncertain |= self.sending.is_some();
        data.replies = self
            .fields
            .iter()
            .map(|field| {
                let d = &field.editor.draft;
                QuestionInput { choice: field.choice, text: if side::sensitive(&d.text) { String::new() } else { d.text.clone() }, cursor: d.cursor }
            })
            .collect();
        data
    }

    fn live(&self, status: &SessionStatus) -> Option<ApprovalId> {
        let id = self.request?;
        (status.connection == Some(id.connection)
            && status.approvals.iter().any(|a| a.request.id == id && !a.answered && a.request.pinned_question() && a.worker.is_none() && matches!(&a.request.subject,ApprovalSubject::Questions(items) if items.as_slice()==self.data.items.as_ref())))
        .then_some(id)
    }

    fn value(&self, i: usize, live: bool) -> Option<&str> {
        let q = self.data.items.get(i)?;
        let field = self.fields.get(i)?;
        if let Some(selected) = field.choice {
            return Some(q.choices.get(selected)?.label.as_str());
        }
        let text = field.editor.draft.text.trim();
        (!text.is_empty() && (!live || q.free_text)).then_some(text)
    }

    fn answers(&self, live: bool) -> Option<Answers> {
        let mut answers = Answers::default();
        for (i, q) in self.data.items.iter().enumerate() {
            answers.0.insert(q.id.clone(), vec![self.value(i, live)?.to_owned()]);
        }
        Some(answers)
    }

    fn follow_up(&self) -> Option<String> {
        let mut lines = Vec::new();
        for (i, q) in self.data.items.iter().enumerate() {
            lines.push(format!("• {} — {}", q.text, self.value(i, false)?));
        }
        Some(lines.join("\n"))
    }

    fn fail(&mut self, uncertain: bool) {
        self.data.uncertain = uncertain;
        self.failed = !uncertain;
        self.uncertain_message = match self.sending.take() {
            Some(Sending::Message(message, false)) if uncertain => Some(message),
            None if uncertain => self.uncertain_message.take(),
            _ => None,
        };
    }
}

#[derive(Default)]
pub(super) struct Panel {
    cards: Vec<Card>,
    closed: Vec<NativeId>,
    current: usize,
    area: Rect,
    max_scroll: f32,
    active_field: Option<(BlockId, usize, usize, f32, f32, f32)>,
    step: f32,
    overflow: bool,
    pub(super) dirty: bool,
}

fn identity(key: &NativeId, structured: bool, items: &[Question]) -> NativeId {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let raw = key.as_str();
    let stable = raw.split_once('/').filter(|(prefix, _)| prefix.strip_prefix('x').is_some_and(|id| id.parse::<u64>().is_ok())).map_or(raw, |(_, tail)| tail);
    let mut hash = DefaultHasher::new();
    stable.hash(&mut hash);
    structured.hash(&mut hash);
    for q in items {
        (&q.id, &q.header, &q.text, q.free_text, q.multiple, q.secret).hash(&mut hash);
        for option in &q.choices {
            (&option.label, &option.description).hash(&mut hash);
        }
    }
    format!("q-{:016x}", hash.finish()).into()
}

impl Panel {
    pub(super) fn restore(saved: Option<&QuestionStack>) -> Self {
        let Some(saved) = saved else { return Self::default() };
        let mut panel = Self { closed: saved.closed.iter().rev().take(128).rev().cloned().collect(), ..Default::default() };
        for group in saved.groups.iter().take(32) {
            if group.items.is_empty() || group.items.len() > 16 || group.items.iter().any(|q| q.secret) || panel.closed.contains(&group.key) {
                continue;
            }
            panel.cards.push(Card::new(group.clone(), None));
        }
        panel.current = saved.current.min(panel.cards.len().saturating_sub(1));
        panel
    }

    pub(super) fn snapshot(&self, old: &Option<Arc<QuestionStack>>) -> Option<Arc<QuestionStack>> {
        if !self.dirty {
            return old.clone();
        }
        if self.cards.is_empty() && self.closed.is_empty() {
            return None;
        }
        Some(Arc::new(QuestionStack { groups: self.cards.iter().map(Card::snapshot).collect(), closed: self.closed.clone(), current: self.current }))
    }

    pub(super) fn clearance(&self, k: f32) -> f32 {
        if self.cards.is_empty() {
            0.
        } else {
            194. * k
        }
    }

    fn remove(&mut self, index: usize) {
        let key = self.cards.remove(index).data.key;
        if self.closed.len() >= 128 {
            self.closed.remove(0);
        }
        self.closed.push(key);
        if index < self.current || self.current >= self.cards.len() {
            self.current = self.current.saturating_sub(1);
        }
        self.dirty = true;
    }

    pub(super) fn receive(&mut self, event: &QuestionChange) {
        match event {
            QuestionChange::Asked { block, key, request, items } => {
                let key = identity(key, request.is_some(), items);
                if self.closed.contains(&key) || items.is_empty() || items.iter().any(|q| q.secret) {
                    return;
                }
                if let Some(card) = self.cards.iter_mut().find(|c| c.data.key == key) {
                    if card.data.items == *items && card.data.structured == request.is_some() && card.sending.is_none() {
                        card.request = *request;
                        card.data.block = *block;
                        self.dirty = true;
                    }
                    return;
                }
                if self.cards.len() >= 32 {
                    self.overflow = true;
                    return;
                }
                let data = QuestionGroup { key, block: *block, items: items.clone(), structured: request.is_some(), uncertain: false, replies: vec![] };
                self.cards.push(Card::new(data, *request));
                self.dirty = true;
            }
            QuestionChange::Confirmed(id) | QuestionChange::Failed(id) => {
                let Some(i) = self.cards.iter().position(|c| c.sending == Some(Sending::Protocol(*id))) else { return };
                if matches!(event, QuestionChange::Confirmed(_)) {
                    self.remove(i)
                } else {
                    self.cards[i].fail(true);
                    self.dirty = true;
                }
            }
        }
    }

    pub(super) fn not_sent(&mut self, id: ApprovalId) {
        if let Some(c) = self.cards.iter_mut().find(|c| c.sending == Some(Sending::Protocol(id))) {
            c.fail(false);
            self.dirty = true;
        }
    }

    pub(super) fn connection(&mut self, status: &SessionStatus) {
        for c in &mut self.cards {
            if matches!(c.sending,Some(Sending::Protocol(id)) if status.connection!=Some(id.connection)) || matches!(c.sending, Some(Sending::Message(_, false))) && matches!(status.link, Link::Lost { .. }) {
                c.fail(true);
                self.dirty = true;
            }
        }
    }

    fn message(&self, key: &NativeId) -> Option<usize> {
        self.cards.iter().position(|c| c.uncertain_message.as_ref() == Some(key) || matches!(&c.sending,Some(Sending::Message(m,_)) if m==key))
    }

    pub(super) fn stored(&mut self, key: &NativeId, stored: bool) -> bool {
        let Some(i) = self.message(key) else { return false };
        if !stored {
            self.cards[i].fail(false);
            self.dirty = true;
        } else if matches!(self.cards[i].sending, Some(Sending::Message(_, true))) {
            self.remove(i);
        }
        true
    }

    pub(super) fn delivery(&mut self, key: &NativeId, delivery: Delivery) {
        let Some(i) = self.message(key) else { return };
        match delivery {
            Delivery::Accepted => self.remove(i),
            Delivery::Rejected | Delivery::Unconfirmed => {
                self.cards[i].fail(delivery == Delivery::Unconfirmed);
                self.dirty = true;
            }
            _ => {}
        }
    }

    pub(super) fn input(&self, block: BlockId, i: usize) -> Option<&Editor> {
        let card = self.cards.get(self.current).filter(|c| c.data.block == block && c.sending.is_none())?;
        Some(&card.fields.get(i)?.editor)
    }

    pub(super) fn editor(&mut self, block: BlockId, i: usize) -> Option<&mut Editor> {
        let card = self.cards.get_mut(self.current).filter(|c| c.data.block == block && c.sending.is_none())?;
        card.focus = Some(i);
        Some(&mut card.fields.get_mut(i)?.editor)
    }

    pub(super) fn focus_editor(&mut self, block: BlockId, i: usize) {
        if let Some(card) = self.cards.get_mut(self.current).filter(|c| c.data.block == block && c.sending.is_none()) {
            if let Some(field) = card.fields.get_mut(i) {
                card.focus = Some(i);
                if !field.editor.draft.text.trim().is_empty() {
                    field.choice = None;
                    self.dirty = true;
                }
            }
        }
    }

    pub(super) fn edited(&mut self, block: BlockId, i: usize) {
        if let Some(field) = self.cards.get_mut(self.current).filter(|c| c.data.block == block && c.sending.is_none()).and_then(|c| c.fields.get_mut(i)) {
            field.choice = None;
            self.dirty = true;
        }
    }

    pub(super) fn wheel(&mut self, x: f32, y: f32, by: f32) -> bool {
        let Some(card) = self.cards.get_mut(self.current).filter(|_| self.area.contains(x, y)) else { return false };
        for field in &mut card.fields {
            if field.editor.viewport.contains(x, y) && field.editor.can_scroll(by) {
                field.editor.scroll(by);
                return true;
            }
        }
        card.scroll = (card.scroll + by).clamp(0., self.max_scroll);
        true
    }
}

impl App {
    pub(super) fn activate_choice(&mut self, id: SessionId, block: BlockId, i: usize, j: usize) {
        let Some(chat) = self.chats.get(&id) else { return };
        if chat.questions.cards.get(chat.questions.current).is_some_and(|c| c.data.block == block && c.fields.get(i).is_some_and(|f| f.choice == Some(j))) {
            self.submit_question(id, block);
        } else {
            self.question_action(id, block, Op::Choose(i, j));
        }
    }

    pub(super) fn submit_question(&mut self, id: SessionId, block: BlockId) {
        let Some(chat) = self.chats.get(&id) else { return };
        let Some(card) = chat.questions.cards.get(chat.questions.current) else { return };
        let live = card.live(&chat.status);
        if !card.data.uncertain {
            self.question_action(id, block, Op::Send(live));
        }
    }

    pub(super) fn question_action(&mut self, id: SessionId, block: BlockId, op: Op) {
        let Some(chat) = self.chats.get_mut(&id).filter(|c| c.meta.provider == ProviderKind::Codex && c.scope == Scope::Foreground && c.clearing.is_none()) else { return };
        let panel = &mut chat.questions;
        let index = panel.current;
        if let Op::Reopen(r) = op {
            let Some(p) = chat.status.approvals.iter().find(|a| a.request.id == r && a.block == block && a.request.pinned_question() && !a.answered) else { return };
            let (Some(key), ApprovalSubject::Questions(items)) = (&p.request.operation, &p.request.subject) else { return };
            if panel.cards.len() >= 32 {
                return;
            }
            let token = identity(key, true, items);
            panel.closed.retain(|k| *k != token);
            panel.receive(&QuestionChange::Asked { key: key.clone(), block, request: Some(r), items: items.clone().into() });
            if let Some(i) = panel.cards.iter().position(|card| card.request == Some(r)) {
                panel.current = i;
                panel.dirty = true;
                self.focus = Region::Composer;
                self.focused = Some(Action::Question(id, block, op));
            }
            return;
        }
        let Some(card) = panel.cards.get_mut(index).filter(|c| c.data.block == block) else { return };
        panel.dirty = true;
        let live = card.live(&chat.status);
        match op {
            Op::Navigate(next) => {
                panel.current = if next { (index + 1) % panel.cards.len() } else { index.checked_sub(1).unwrap_or(panel.cards.len() - 1) };
                let new = &panel.cards[panel.current];
                self.focused = Some(new.focus.map_or(Action::Question(id, new.data.block, op), |i| Action::Field(Field::Question(id, new.data.block, i))));
                self.focus = Region::Composer;
            }
            Op::Scroll(down) => {
                card.scroll = (card.scroll + if down { panel.step } else { -panel.step }).clamp(0., panel.max_scroll);
                self.focus = Region::Composer;
                self.focused = Some(Action::Question(id, block, op));
            }
            _ if card.sending.is_some() => {}
            Op::Dismiss => {
                if live.is_none() {
                    self.sidebar_dirty |= chat.notice.dismiss_question(block);
                }
                panel.remove(index);
                self.focus_field(Field::Composer(id));
            }
            Op::Choose(i, j) => {
                if !card.data.items.get(i).is_some_and(|q| j < q.choices.len()) {
                    return;
                }
                let field = &mut card.fields[i];
                field.choice = Some(j);
                field.editor.preedit = Default::default();
                card.focus = None;
                self.focus = Region::Composer;
                self.focused = Some(Action::Question(id, block, op));
            }
            Op::Send(Some(r)) | Op::Skip(r) if live == Some(r) => {
                let skip = matches!(op, Op::Skip(_));
                let Some(approval) = chat.status.approvals.iter().find(|a| a.request.id == r) else { return };
                let Some(option) = approval.request.options.iter().find(|o| o.kind == if skip { ApprovalChoice::Deny } else { ApprovalChoice::Answer }) else { return };
                let answers = if skip {
                    Answers::default()
                } else if let Some(a) = card.answers(true) {
                    a
                } else {
                    return;
                };
                let command = AgentCommand::ResolveApproval { id: r, option: option.id.clone(), answers, note: None };
                if !self.settings.allows_command(chat.meta.provider, &command) || chat.answered.contains(&r) {
                    return;
                }
                card.uncertain_message = None;
                card.sending = Some(Sending::Protocol(r));
                self.route(Effect::Agent(CommandEnvelope { session: id, connection: r.connection, command }));
                self.focus_field(Field::Composer(id));
            }
            Op::Insert | Op::Send(None) | Op::Queue if live.is_none() => {
                let Some(text) = card.follow_up() else { return };
                if op == Op::Insert {
                    self.append_answer(id, text);
                    return;
                }
                let mode = if op == Op::Queue { ReplyMode::Queue } else { ReplyMode::Send };
                if !self.model_available(id) || self.send_answer(id, mode, text).is_err() {
                    return;
                }
                if let Some(chat) = self.chats.get_mut(&id) {
                    if let Some(message) = chat.pending_reply.clone() {
                        chat.questions.cards[index].uncertain_message = None;
                        chat.questions.cards[index].sending = Some(Sending::Message(message, op == Op::Queue));
                    }
                }
                self.focus_field(Field::Composer(id));
            }
            _ => {}
        }
    }
}
