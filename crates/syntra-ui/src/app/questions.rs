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
    ToggleOther(usize),
    Navigate(bool),
    Next(usize),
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
    other: bool,
    editor: Editor,
    choice: Option<usize>,
    choices: Vec<usize>,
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
    closure_shown: bool,
}

impl Card {
    fn new(mut data: QuestionGroup, request: Option<ApprovalId>) -> Self {
        data.page = data.page.min(data.items.len().saturating_sub(1));
        let mut saved = std::mem::take(&mut data.replies).into_iter();
        let fields = data
            .items
            .iter()
            .map(|q| {
                let value = saved.next().unwrap_or_default();
                let text = if !value.text.is_empty() && value.text.len() <= 16384 && !side::sensitive(&value.text) { value.text } else { String::new() };
                let choice = value.choice.filter(|i| *i < q.choices.len() && !q.multiple);
                let mut choices: Vec<_> = value.choices.into_iter().filter(|i| q.multiple && *i < q.choices.len()).collect();
                choices.sort_unstable();
                choices.dedup();
                Input { other: choice.is_none() && value.other.unwrap_or(!text.is_empty()), editor: Editor::from_draft(Draft { text, cursor: value.cursor, ..Default::default() }), choice, choices }
            })
            .collect();
        Self { data, request, fields, sending: None, uncertain_message: None, scroll: 0., focus: None, failed: false, closure_shown: false }
    }

    fn snapshot(&self) -> QuestionGroup {
        let mut data = self.data.clone();
        data.uncertain |= self.sending.is_some();
        data.replies = self
            .fields
            .iter()
            .map(|field| {
                let d = &field.editor.draft;
                QuestionInput { other: Some(field.other), choice: field.choice, choices: field.choices.clone(), text: if side::sensitive(&d.text) { String::new() } else { d.text.clone() }, cursor: d.cursor }
            })
            .collect();
        data
    }

    fn occupied(&self, request: Option<ApprovalId>) -> bool {
        self.data.form && self.request.zip(request).is_some_and(|(old, new)| old != new && old.connection == new.connection)
    }

    fn live(&self, status: &SessionStatus) -> Option<ApprovalId> {
        let id = self.request?;
        (status.connection == Some(id.connection)
            && status.approvals.iter().any(|a| a.request.id == id && !a.answered && a.request.pinned_question() && a.worker.is_none() && matches!(&a.request.subject,ApprovalSubject::Questions(items) if items.as_slice()==self.data.items.as_ref())))
        .then_some(id)
    }

    fn plain(&self, i: usize) -> bool {
        self.data.items.get(i).is_some_and(|q| q.choices.is_empty() && !q.multiple)
    }

    fn empty_answer(&self) -> bool {
        let i = self.data.page;
        let skippable = self.plain(i) && self.data.items.get(i).is_some_and(|q| q.optional);
        !skippable && self.fields.get(i).is_some_and(|f| f.other && f.editor.draft.text.trim().is_empty())
    }

    fn values(&self, i: usize, live: bool) -> Option<Vec<String>> {
        let q = self.data.items.get(i)?;
        let field = self.fields.get(i)?;
        let mut values = Vec::new();
        for j in field.choice.iter().chain(&field.choices) {
            values.push(q.choices.get(*j)?.label.clone());
        }
        let text = &field.editor.draft.text;
        if field.other && field.choice.is_none() && (!live || q.free_text) {
            if text.trim().is_empty() {
                return None;
            }
            values.push(text.clone());
        }
        (!values.is_empty()).then_some(values)
    }

    fn answers(&self, live: bool) -> Option<Answers> {
        let mut answers = Answers::default();
        for (i, q) in self.data.items.iter().enumerate() {
            match self.values(i, live) {
                Some(values) => answers.0.insert(q.id.clone(), values),
                None if q.optional => continue,
                None => return None,
            };
        }
        Some(answers)
    }

    fn follow_up(&self, pairs: &mut Vec<QuestionPair>) -> Option<()> {
        for (order, q) in self.data.items.iter().enumerate() {
            let answer = match self.values(order, false) {
                Some(values) => values.join(", "),
                None if q.optional => continue,
                None => return None,
            };
            pairs.push(QuestionPair { request: self.data.key.clone(), source: self.data.block, question: q.id.clone(), order, text: q.text.clone(), answer });
        }
        Some(())
    }

    fn command(&self, status: &SessionStatus, r: ApprovalId, skip: bool) -> Option<AgentCommand> {
        let approval = status.approvals.iter().find(|a| a.request.id == r && !a.answered && self.live(status) == Some(r))?;
        let kind = if skip { ApprovalChoice::Deny } else { ApprovalChoice::Answer };
        let option = approval.request.options.iter().find(|o| o.kind == kind)?;
        let answers = if skip { Answers::default() } else { self.answers(true)? };
        Some(AgentCommand::ResolveApproval { id: r, option: option.id.clone(), answers, note: None })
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
    dismissed: Vec<BlockId>,
    current: usize,
    area: Rect,
    max_scroll: f32,
    active_field: Option<(BlockId, usize, usize, f32, f32, f32)>,
    step: f32,
    overflow: bool,
    incomplete: Option<(BlockId, usize)>,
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

fn simultaneous(key: &NativeId, id: ApprovalId) -> NativeId {
    format!("{}-{}-{}", key.as_str(), id.connection.0, id.serial).into()
}

impl Panel {
    pub(super) fn restore(saved: Option<&QuestionStack>) -> Self {
        let Some(saved) = saved else { return Self::default() };
        let mut panel = Self { dismissed: saved.dismissed.iter().rev().take(128).rev().copied().collect(), closed: saved.closed.iter().rev().take(128).rev().cloned().collect(), ..Default::default() };
        for group in saved.groups.iter().take(32) {
            if group.form || group.items.is_empty() || group.items.len() > 16 || group.items.iter().any(|q| q.secret) || panel.closed.contains(&group.key) {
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
        Some(Arc::new(QuestionStack { dismissed: self.dismissed.clone(), groups: self.cards.iter().map(Card::snapshot).collect(), closed: self.closed.clone(), current: self.current }))
    }

    pub(super) fn clearance(&self, k: f32) -> f32 {
        if self.cards.is_empty() {
            0.
        } else {
            194. * k
        }
    }

    fn pages(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.cards.iter().enumerate().flat_map(|(i, card)| (0..card.fields.len()).map(move |j| (i, j)))
    }

    fn page(&self) -> usize {
        self.cards.iter().take(self.current).map(|c| c.fields.len()).sum::<usize>() + self.cards.get(self.current).map_or(0, |c| c.data.page)
    }

    fn navigate(&mut self, index: usize) -> bool {
        let target = self.pages().nth(index);
        let Some((i, j)) = target else { return false };
        if let Some(old) = self.cards.get_mut(self.current) {
            if old.fields.get(old.data.page).is_some_and(|f| !f.editor.preedit.text.is_empty()) {
                return false;
            }
            old.scroll = 0.;
        }
        self.current = i;
        self.cards[i].data.page = j;
        self.dirty = true;
        true
    }

    fn incomplete(&self, status: &SessionStatus) -> Option<usize> {
        self.pages().position(|(i, j)| {
            let c = &self.cards[i];
            c.sending.is_none() && (!c.data.items[j].optional && c.values(j, c.live(status).is_some()).is_none() || !c.fields[j].editor.preedit.text.is_empty())
        })
    }

    fn unnoticed_closure(&self, status: &SessionStatus) -> Option<usize> {
        let unnoticed = |card: &Card| card.data.structured && !card.closure_shown && card.live(status).is_none();
        if self.cards.get(self.current).is_some_and(unnoticed) {
            return Some(self.page());
        }
        self.pages().position(|(i, _)| unnoticed(&self.cards[i]))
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
            QuestionChange::Asked { block, key, request, items, form } => {
                let mut key = identity(key, request.is_some(), items);
                let shared = self.cards.iter().any(|c| c.data.key == key && c.occupied(*request));
                if let Some(id) = request.filter(|id| shared || self.cards.iter().any(|c| c.request == Some(*id) && c.data.key == simultaneous(&key, *id))) {
                    key = simultaneous(&key, id);
                }
                if self.closed.contains(&key) || items.is_empty() || items.iter().any(|q| q.secret) {
                    return;
                }
                if let Some(card) = self.cards.iter_mut().find(|c| c.data.key == key) {
                    let same = card.data.items.len() == items.len() && card.data.items.iter().zip(items.iter()).all(|(old, new)| old == &Question { optional: old.optional, ..new.clone() });
                    if same && card.data.structured == request.is_some() && card.sending.is_none() {
                        card.request = *request;
                        card.closure_shown = false;
                        card.data.block = *block;
                        card.data.items = items.clone();
                        self.dirty = true;
                    }
                    return;
                }
                if self.cards.len() >= 32 {
                    self.overflow = true;
                    return;
                }
                let data = QuestionGroup { page: 0, form: *form, key, block: *block, items: items.clone(), structured: request.is_some(), uncertain: false, replies: vec![] };
                self.cards.push(Card::new(data, *request));
                self.dirty = true;
            }
            QuestionChange::Confirmed(id) | QuestionChange::Failed(id) => {
                let Some(i) = self.cards.iter().position(|c| c.request == Some(*id)) else { return };
                if self.cards[i].sending != Some(Sending::Protocol(*id)) {
                    if self.cards[i].data.form && matches!(event, QuestionChange::Failed(_)) {
                        self.remove(i);
                    }
                    return;
                }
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

    pub(super) fn retire_qwen_forms(&mut self, previous: &SessionStatus, current: &SessionStatus) {
        if current.link != Link::Ready || current.connection != previous.connection || current.turn.is_none() || current.turn_id() != previous.turn_id() {
            return;
        }
        for i in (0..self.cards.len()).rev() {
            let card = &self.cards[i];
            let Some(id) = card.request.filter(|id| Some(id.connection) == current.connection && card.data.form && card.data.uncertain) else { continue };
            if previous.approvals.iter().any(|a| a.request.id == id && a.request.blocking) && !current.approvals.iter().any(|a| a.request.id == id) {
                self.remove(i);
            }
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

    fn matching(&self, key: &NativeId) -> Vec<usize> {
        self.cards.iter().enumerate().rev().filter_map(|(i, c)| (c.uncertain_message.as_ref() == Some(key) || matches!(&c.sending,Some(Sending::Message(m,_)) if m==key)).then_some(i)).collect()
    }

    pub(super) fn stored(&mut self, key: &NativeId, stored: bool) -> bool {
        let matches = self.matching(key);
        for &i in &matches {
            if !stored {
                self.cards[i].fail(false);
                self.dirty = true;
            } else if matches!(self.cards[i].sending, Some(Sending::Message(_, true))) {
                self.remove(i);
            }
        }
        !matches.is_empty()
    }

    pub(super) fn delivery(&mut self, key: &NativeId, delivery: Delivery) {
        for i in self.matching(key) {
            match delivery {
                Delivery::Accepted => self.remove(i),
                Delivery::Rejected | Delivery::Unconfirmed => {
                    self.cards[i].fail(delivery == Delivery::Unconfirmed);
                    self.dirty = true;
                }
                _ => {}
            }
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

    fn owner(&mut self, block: BlockId, i: usize) -> Option<&mut Card> {
        let fits = |c: &Card| c.data.block == block && c.sending.is_none() && c.fields.len() > i;
        let index = Some(self.current).filter(|at| self.cards.get(*at).is_some_and(fits)).or_else(|| self.cards.iter().position(fits))?;
        self.cards.get_mut(index)
    }

    pub(super) fn recipient(&mut self, block: BlockId, i: usize) -> Option<&mut Editor> {
        self.owner(block, i).map(|card| &mut card.fields[i].editor)
    }

    pub(super) fn focus_editor(&mut self, block: BlockId, i: usize) {
        if let Some(card) = self.cards.get_mut(self.current).filter(|c| c.data.block == block && c.sending.is_none()) {
            if let Some(field) = card.fields.get_mut(i) {
                card.focus = Some(i);
                field.choice = None;
                field.other = true;
                self.incomplete = None;
                self.dirty = true;
            }
        }
    }

    pub(super) fn edited(&mut self, block: BlockId, i: usize) {
        if let Some(field) = self.owner(block, i).and_then(|c| c.fields.get_mut(i)) {
            field.choice = None;
            field.other = true;
            self.incomplete = None;
            self.dirty = true;
        }
    }

    pub(super) fn wheel(&mut self, x: f32, y: f32, by: f32) -> bool {
        let Some(card) = self.cards.get_mut(self.current).filter(|_| self.area.contains(x, y)) else { return false };
        if let Some(field) = card.fields.get_mut(card.data.page) {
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
        if chat.questions.cards.get(chat.questions.current).is_some_and(|c| c.data.block == block && c.fields.get(i).is_some_and(|f| f.choice == Some(j) || f.choices.contains(&j))) {
            self.submit_question(id, block);
        } else {
            self.question_action(id, block, Op::Choose(i, j));
        }
    }

    pub(super) fn submit_question(&mut self, id: SessionId, block: BlockId) {
        let Some(chat) = self.chats.get(&id) else { return };
        let Some(card) = chat.questions.cards.get(chat.questions.current) else { return };
        let page = chat.questions.page();
        if page + 1 < chat.questions.pages().count() {
            self.question_action(id, block, Op::Next(page));
        } else if !chat.questions.cards.iter().any(|c| c.data.uncertain) {
            self.question_action(id, block, Op::Send(card.live(&chat.status)));
        }
    }

    fn send_questions(&mut self, id: SessionId, op: Op) {
        let Some(chat) = self.chats.get_mut(&id) else { return };
        let panel = &mut chat.questions;
        let page = panel.page();
        if page + 1 != panel.pages().count() || panel.cards.iter().any(|c| c.sending.is_some()) {
            return;
        }
        if let Some(missing) = panel.incomplete(&chat.status) {
            if panel.navigate(missing) {
                let card = &panel.cards[panel.current];
                panel.incomplete = Some((card.data.block, card.data.page));
                self.focused = Some(Action::Question(id, card.data.block, Op::Next(missing)));
                self.focus = Region::Composer;
            }
            return;
        }
        if let Some(closed) = panel.unnoticed_closure(&chat.status) {
            if closed != page && panel.navigate(closed) {
                let card = &panel.cards[panel.current];
                self.focused = Some(Action::Question(id, card.data.block, Op::Next(closed)));
                self.focus = Region::Composer;
            }
            return;
        }
        let mut pairs = Vec::new();
        let mut commands = Vec::new();
        let mut follow = Vec::new();
        for (index, card) in panel.cards.iter().enumerate() {
            if let Some(r) = card.live(&chat.status) {
                let Some(command) = card.command(&chat.status, r, false) else { return };
                if !self.settings.allows_command(chat.meta.provider, &command) || chat.answered.contains(&r) || !matches!(op, Op::Send(_)) {
                    return;
                }
                commands.push((index, r, command));
            } else {
                if card.data.form || card.follow_up(&mut pairs).is_none() {
                    return;
                }
                follow.push(index);
            }
        }
        if !pairs.is_empty() {
            let reply = Arc::new(QuestionReply { session: id, pairs, delivery: Delivery::Queued });
            let text = reply.follow_up();
            if side::sensitive(&text) {
                self.error(self.lang().t(L::SideSensitive));
                return;
            }
            if op == Op::Insert {
                self.append_answer(id, text);
                return;
            }
            let queue = op == Op::Queue || !commands.is_empty() || chat.live().is_some() && !chat.can_steer();
            let mode = if queue { ReplyMode::Queue } else { ReplyMode::Send };
            if !self.model_available(id) || self.send_answer(id, mode, text, Some(reply)).is_err() {
                return;
            }
            let Some(chat) = self.chats.get_mut(&id) else { return };
            let Some(message) = chat.pending_reply.clone() else { return };
            for i in follow {
                let card = &mut chat.questions.cards[i];
                card.uncertain_message = None;
                card.sending = Some(Sending::Message(message.clone(), queue));
            }
        }
        for (index, r, command) in commands {
            let Some(chat) = self.chats.get_mut(&id) else { return };
            let card = &mut chat.questions.cards[index];
            card.uncertain_message = None;
            card.sending = Some(Sending::Protocol(r));
            self.route(Effect::Agent(CommandEnvelope { session: id, connection: r.connection, command }));
        }
        self.focus_field(Field::Composer(id));
    }

    pub(super) fn question_action(&mut self, id: SessionId, block: BlockId, op: Op) {
        if matches!(op, Op::Send(_) | Op::Insert | Op::Queue) && self.refuse_paste_commit(PasteTarget::Question(id)) {
            return;
        }
        let Some(chat) = self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground && c.clearing.is_none()) else { return };
        let panel = &mut chat.questions;
        let index = panel.current;
        if let Op::Reopen(r) = op {
            let Some(p) = chat.status.approvals.iter().find(|a| a.worker.is_none() && a.request.id == r && a.block == block && a.request.pinned_question() && !a.answered) else { return };
            let ApprovalSubject::Questions(items) = &p.request.subject else { return };
            let key = p.request.question_key();
            if panel.cards.len() >= 32 {
                return;
            }
            let token = identity(&key, true, items);
            let own = simultaneous(&token, r);
            panel.closed.retain(|k| *k != token && *k != own);
            panel.dismissed.retain(|b| *b != block);
            panel.receive(&QuestionChange::Asked { key, form: !p.request.conversational(), block, request: Some(r), items: items.clone().into() });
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
        if matches!(op, Op::Next(_)) && card.empty_answer() {
            return;
        }
        match op {
            Op::Navigate(_) | Op::Next(_) => {
                let page = panel.page();
                if matches!(op, Op::Next(old) if old != page) {
                    return;
                }
                let destination = if op == Op::Navigate(false) { page.saturating_sub(1) } else { page + 1 };
                if !panel.navigate(destination) {
                    return;
                }
                let new = &panel.cards[panel.current];
                self.focused = Some(new.focus.filter(|i| *i == new.data.page).map_or(Action::Question(id, new.data.block, Op::Navigate(op != Op::Navigate(false))), |i| Action::Field(Field::Question(id, new.data.block, i))));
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
                if panel.dismissed.len() >= 128 {
                    panel.dismissed.remove(0);
                }
                panel.dismissed.push(block);
                panel.remove(index);
                self.focus_field(Field::Composer(id));
            }
            Op::ToggleOther(i) => {
                if card.data.page != i || !card.data.items.get(i).is_some_and(|q| q.multiple && (live.is_none() || q.free_text)) {
                    return;
                }
                let field = &mut card.fields[i];
                field.other = !field.other;
                field.editor.preedit = Default::default();
                panel.incomplete = None;
                card.focus = None;
                self.focus = Region::Composer;
                self.focused = Some(Action::Question(id, block, op));
            }
            Op::Choose(i, j) => {
                if card.data.page != i || !card.data.items.get(i).is_some_and(|q| j < q.choices.len()) {
                    return;
                }
                let field = &mut card.fields[i];
                panel.incomplete = None;
                if card.data.items[i].multiple {
                    if field.editor.draft.text.trim().is_empty() {
                        field.other = false;
                    }
                    if let Ok(index) = field.choices.binary_search(&j) {
                        field.choices.remove(index);
                    } else {
                        field.choices.push(j);
                        field.choices.sort_unstable();
                    }
                } else {
                    field.choice = if card.data.items[i].optional && field.choice == Some(j) { None } else { Some(j) };
                    field.other = false;
                }
                field.editor.preedit = Default::default();
                card.focus = None;
                self.focus = Region::Composer;
                self.focused = Some(Action::Question(id, block, op));
            }
            Op::Skip(r) if live == Some(r) => {
                let Some(command) = card.command(&chat.status, r, true) else { return };
                if !self.settings.allows_command(chat.meta.provider, &command) || chat.answered.contains(&r) {
                    return;
                }
                card.uncertain_message = None;
                card.sending = Some(Sending::Protocol(r));
                self.route(Effect::Agent(CommandEnvelope { session: id, connection: r.connection, command }));
                self.focus_field(Field::Composer(id));
            }
            Op::Send(expected) if expected == live => self.send_questions(id, op),
            Op::Insert | Op::Queue if live.is_none() => self.send_questions(id, op),
            _ => {}
        }
    }
}
