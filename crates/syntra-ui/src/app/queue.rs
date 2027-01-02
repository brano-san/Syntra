use super::*;
mod draw;
mod preview;
#[cfg(test)]
mod tests;
pub(super) use draw::{Context, draw};
use syntra_core::records::QueueDraft;

const UNDO: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) struct PanelState {
    pub claude: Option<Box<claude_panel::Card>>,
    pub saving_window: Option<(u64, Option<Arc<ResumeWindow>>)>,
    pub awaiting_slash: bool,
    pub restore_expanded: bool,
    pub state: QueueView,
    pub adding: Option<Arc<QueueItem>>,
    pub taking: Option<(Arc<QueueItem>, u64)>,
    pub(super) scroll: Scroller,
    reveal: Option<NativeId>,
    visible: usize,
    area: Rect,
    collapsed: bool,
    editing: Option<Editing>,
    removed: Option<(Arc<QueueItem>, usize, Instant, QueueOrigin)>,
    preview: Option<preview::Preview>,
    motion: draw::Motion,
    drag_scroll: Option<Instant>,
}

struct Editing {
    message: NativeId,
    generation: u64,
    editor: Editor,
    saving: bool,
    handed_over: Option<u64>,
}

impl PanelState {
    pub(super) fn composer_clearance(&self, k: f32) -> f32 {
        let extra = self.claude.as_ref().map_or(0., |card| card.height(k));
        if self.editing.is_some() {
            return 132. * k + extra;
        }
        if self.state.items.is_empty() && self.removed.is_none() {
            return extra;
        }
        let count = if self.collapsed { 0 } else { self.state.items.len().min(3) };
        (52. + 34. * count as f32) * k + extra
    }

    pub(super) fn restored(draft: Option<QueueDraft>) -> Self {
        let editing = draft.map(|d| Editing { message: d.message, generation: token(), saving: false, handed_over: None, editor: Editor::from_draft(Draft { text: d.text.to_string(), cursor: d.cursor, ..Default::default() }) });
        Self { editing, ..Default::default() }
    }

    pub(super) fn start(&mut self, item: &QueueItem) -> u64 {
        let generation = token();
        let draft = Draft { text: item.draft.text.clone(), cursor: item.draft.cursor, ..Default::default() };
        self.editing = Some(Editing { message: item.message.clone(), generation, saving: false, handed_over: None, editor: Editor::from_draft(draft) });
        self.collapsed = false;
        generation
    }

    pub(super) fn finish(&mut self, message: &NativeId, success: bool) -> bool {
        let Some(edit) = self.editing.as_mut().filter(|e| e.message == *message) else { return false };
        if success {
            self.editing = None;
        } else {
            edit.saving = false;
        }
        success
    }

    pub(super) fn active(&self, generation: u64) -> bool {
        self.editing.as_ref().is_some_and(|e| e.generation == generation && !e.saving)
    }

    pub(super) fn can_edit(&self, generation: u64, key: char) -> bool {
        self.editing.as_ref().is_some_and(|e| e.generation == generation && !e.saving && e.editor.can_edit(key))
    }

    #[cfg(test)]
    pub(super) fn generation(&self) -> u64 {
        self.editing.as_ref().map_or(0, |edit| edit.generation)
    }
    #[cfg(test)]
    pub(super) fn edited(&self) -> Option<&Editor> {
        self.editing.as_ref().map(|e| &e.editor)
    }

    pub(super) fn editor(&mut self, generation: u64) -> Option<&mut Editor> {
        self.editing.as_mut().filter(|e| e.generation == generation && !e.saving).map(|e| &mut e.editor)
    }

    pub(super) fn save_due(&mut self, session: SessionId, settings: &ProviderSettings, now: Instant, force: bool, effects: &mut Vec<Effect>) -> Option<Duration> {
        if !self.state.busy && self.removed.as_ref().is_some_and(|(_, _, until, _)| *until <= now) {
            self.removed = None;
        }
        let edit = self.editing.as_mut().filter(|e| !e.saving)?;
        let due = edit.editor.due?;
        if !force && due > now {
            return Some(due - now);
        }
        edit.editor.due = None;
        let d = &edit.editor.draft;
        effects.push(Effect::Queue { session, message: edit.message.clone(), action: QueueAction::SaveDraft(d.text.as_str().into(), d.cursor), settings: settings.clone() });
        None
    }

    pub(super) fn toggle(&mut self) {
        if self.editing.is_none() {
            self.collapsed = !self.collapsed;
        }
    }

    pub(super) fn removed(&mut self, item: Arc<QueueItem>, index: usize, origin: QueueOrigin) {
        self.removed = Some((item, index, Instant::now() + UNDO, origin));
    }

    pub(super) fn undo(&self, message: &NativeId) -> Option<QueueAction> {
        let (item, index, _, origin) = self.removed.as_ref()?;
        (item.message == *message && !self.state.busy).then(|| QueueAction::Restore(item.clone(), *index, origin.clone()))
    }

    pub(super) fn update(&mut self, state: QueueView) {
        if state.items.is_empty() && !state.busy {
            self.collapsed = false;
        }
        if !state.busy && self.removed.as_ref().is_some_and(|(item, ..)| state.items.iter().any(|i| i.message == item.message)) {
            self.removed = None;
        }
        if self.state.busy && !state.busy {
            if let Some((_, _, until, _)) = self.removed.as_mut() {
                *until = Instant::now() + UNDO;
            }
        }
        if state.items != self.state.items {
            self.preview = None;
        }
        self.state = state;
    }

    pub(super) fn drop_index(&self, x: f32, y: f32) -> Option<usize> {
        if !self.area.contains(x, y) || self.visible == 0 || self.collapsed || self.state.busy || self.editing.is_some() {
            return None;
        }
        let row = (y - self.area.y + self.scroll.offset()) * self.visible as f32 / self.area.h;
        Some((row as usize).min(self.state.items.len().saturating_sub(1)))
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.state.items.len() > self.visible && x >= self.area.x && y >= self.area.y && x < self.area.right() && y < self.area.bottom()
    }

    pub fn step(&mut self, down: bool) {
        let row = self.area.h / self.visible.max(1) as f32;
        self.scroll.nudge(if down { row } else { -row });
    }

    fn shows(&self, index: usize) -> bool {
        let row = self.area.h / self.visible.max(1) as f32;
        let top = index as f32 * row - self.scroll.offset();
        top > -0.5 && top + row < self.area.h + 0.5
    }
}

impl Chat {
    pub(super) fn must_queue(&self) -> bool {
        self.status.turn.is_some() || self.queued.is_some() || !self.outbox.state.items.is_empty()
    }

    pub(super) fn left_queue(&mut self, message: &NativeId) {
        if self.queued.as_ref().is_some_and(|(queued, _)| queued == message) {
            self.queued = None;
        }
    }

    pub(super) fn edit_to_resume(&mut self, message: &NativeId) -> Option<u64> {
        let edit = self.outbox.editing.as_mut().filter(|e| e.message == *message)?;
        let revision = edit.handed_over.take()?;
        (revision == self.editor.draft.revision && self.editor.preedit.text.is_empty()).then_some(edit.generation)
    }

    pub(super) fn follow_on_submit(&mut self) {
        if let Some(s) = self.streams.get_mut(&Scope::Foreground) {
            s.view.follow_on_submit();
        }
    }

    pub(super) fn model_origin(&self) -> Option<bool> {
        (self.inherited_model || self.chosen_model).then_some(self.inherited_model)
    }

    pub(super) fn stored_draft(&self) -> Draft {
        Draft { automatic_model: self.model_origin(), ..self.editor.draft.clone() }
    }

    pub(super) fn save_draft(&self) -> Effect {
        let session = self.meta.id;
        let current = &self.stored_draft();
        let save = || Effect::SaveDraft { session, draft: current.clone() };
        if self.clearing.is_some() || self.outbox.awaiting_slash {
            return save();
        }
        let (operation, stored) = if let Some((item, revision)) = &self.outbox.taking {
            if current.revision < *revision {
                return save();
            }
            let mut draft = item.draft.clone();
            merge_input(&mut draft, current);
            draft.automatic_model = current.automatic_model;
            (DraftOperation::Take(item.message.clone()), draft)
        } else {
            let (message, revision, text, attachments) = if let Some(item) = &self.outbox.adding {
                (&item.message, item.draft.revision, item.draft.text.as_str(), &item.draft.attachments)
            } else if let Some(p) = &self.pending {
                (&p.message, p.draft_revision, p.text.as_ref(), &p.attachments)
            } else {
                return save();
            };
            if revision == 0 || current.revision <= revision || !current.text.starts_with(text) || !current.attachments.starts_with(attachments) {
                return save();
            }
            let draft = Draft {
                text: current.text[text.len()..].to_owned(),
                attachments: current.attachments[attachments.len()..].to_vec(),
                cursor: current.cursor.saturating_sub(text.len()),
                revision: current.revision,
                automatic_model: current.automatic_model,
                ..Default::default()
            };
            (DraftOperation::Submit(message.clone()), draft)
        };
        Effect::SavePendingDraft { session, operation, stored, fallback: current.clone() }
    }

    pub(super) fn submission_result(&mut self, message: NativeId, stored: bool) {
        let from_panel = self.questions.stored(&message, stored);
        if self.pending_reply.as_ref() == Some(&message) {
            self.pending_reply = None;
            if !stored && !from_panel {
                let text = self.outbox.adding.as_ref().filter(|item| item.message == message).map(|item| item.draft.text.as_str()).or_else(|| self.pending.as_ref().filter(|p| p.message == message).map(|p| p.text.as_ref()));
                if let Some(text) = text {
                    let draft = &self.editor.draft.text;
                    let prefix = if draft.is_empty() || draft.ends_with('\n') { "" } else { "\n" };
                    self.editor.select(draft.len(), false);
                    self.editor.insert(&format!("{prefix}{text}"), false);
                }
            }
        }
        let revision = self.editor.draft.revision;
        let queued = self.outbox.adding.as_ref().is_some_and(|item| item.message == message && item.draft.revision == revision);
        let sent = self.pending.as_ref().is_some_and(|p| p.message == message && p.draft_revision == revision);
        if stored && revision != 0 && (queued || sent) && !self.outbox.awaiting_slash && self.editor.viewport.w > 0. {
            if let Some(stream) = self.streams.get_mut(&Scope::Foreground) {
                if queued && !self.outbox.collapsed {
                    self.outbox.reveal = Some(message.clone());
                }
                stream.view.animate_submission(message.clone(), self.editor.draft.revision, self.editor.viewport, queued);
                stream.draw.clear();
            }
        }
        if !stored && self.outbox.taking.as_ref().is_some_and(|(item, _)| item.message == message) {
            self.outbox.taking = None;
        } else if self.outbox.adding.as_ref().is_some_and(|item| item.message == message) {
            if let Some(item) = self.outbox.adding.take().filter(|item| stored && item.draft.revision != 0) {
                self.editor.recorded(item.draft.revision, &item.draft.text, &item.draft.attachments);
            }
        } else if self.pending.as_ref().is_some_and(|p| p.message == message) {
            if self.outbox.awaiting_slash && stored {
                return;
            }
            self.outbox.awaiting_slash = false;
            if let Some(p) = self.pending.take().filter(|_| stored) {
                self.queued = Some((message, p.draft_revision));
                if p.draft_revision == 0 {
                    return;
                }
                self.outbox.restore_expanded = self.editor.expanded;
                self.editor.recorded(p.draft_revision, &p.text, &p.attachments);
            }
        }
    }

    pub(super) fn take_draft(&mut self, mut draft: Draft) {
        if let Some((item, _)) = self.outbox.taking.take() {
            self.left_queue(&item.message);
        }
        let current = &self.editor.draft;
        let changed = current.revision >= draft.revision;
        if changed {
            merge_input(&mut draft, current);
        }
        self.editor = Editor::from_draft(draft);
        if changed {
            self.editor.due = Some(Instant::now());
        }
    }
}

fn merge_input(draft: &mut Draft, current: &Draft) {
    if !current.text.is_empty() {
        if !draft.text.is_empty() {
            draft.text.push('\n');
        }
        draft.cursor = draft.text.len() + current.cursor;
        draft.text.push_str(&current.text);
    }
    draft.attachments.extend_from_slice(&current.attachments);
    draft.revision = current.revision.saturating_add(1);
}

impl App {
    pub(super) fn queue_action(&mut self, id: SessionId, message: NativeId, action: QueueAction) {
        if action == QueueAction::Stop {
            if let Some(settings) = self.chats.get(&id).map(|c| c.meta.settings.clone()) {
                self.effects.push(Effect::Queue { session: id, message, action, settings });
            }
            return;
        }
        if matches!(action, QueueAction::Steer(..) | QueueAction::Now(..) | QueueAction::Continue) && self.refuse_paste_commit(PasteTarget::Chat(id)) {
            return;
        }
        let live = match &action {
            QueueAction::Steer(conn, turn) => Some((self.chats.get(&id).and_then(|c| self.queue_steer(c)), (*conn, turn.clone()))),
            QueueAction::Now(conn, turn) => Some((self.chats.get(&id).and_then(|c| self.queue_now(c)), (*conn, turn.clone()))),
            _ => None,
        };
        if let Some((current, expected)) = live {
            if current.as_ref() != Some(&expected) {
                self.error(if self.lang().0 { "Ход изменился. Проверьте очередь." } else { "The turn changed. Check the queue." });
                return;
            }
        }
        let Some(c) = self.chats.get_mut(&id).filter(|c| !c.outbox.state.busy && c.outbox.taking.is_none() && c.outbox.editing.is_none()) else { return };
        let Some(item) = c.outbox.state.items.iter().find(|i| i.message == message) else { return };
        if let QueueAction::Take(revision) = action {
            let draft = &c.editor.draft;
            if c.attaching > 0 {
                self.error(self.lang().t(L::WaitAttachments));
                return;
            }
            if !draft.text.is_empty() || !draft.attachments.is_empty() {
                self.error(self.lang().t(L::QueueEmpty));
                return;
            }
            if revision != draft.revision.saturating_add(1) {
                self.error(if self.lang().0 { "Черновик изменился. Выберите сообщение в очереди заново." } else { "The draft changed. Select the queued message again." });
                return;
            }
            if c.pending.is_some() || c.outbox.adding.is_some() {
                self.error(if self.lang().0 { "Дождитесь отправки или добавления сообщения в очередь перед правкой." } else { "Wait for the message to be sent or queued before editing." });
                return;
            }
            c.outbox.taking = Some((item.clone(), revision));
        }
        if action == QueueAction::Continue && !self.settings.enabled(c.meta.provider) {
            return;
        }
        if action == QueueAction::Continue && !c.opened {
            let open = c.meta.external_id.clone().map_or_else(|| Open::New { wanted: NativeId::unique() }, Open::Resume);
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open });
            c.opened = true;
        }
        if matches!(action, QueueAction::Continue | QueueAction::Steer(..) | QueueAction::Now(..)) {
            c.follow_on_submit();
        }
        let settings = c.meta.settings.clone();
        if matches!(action, QueueAction::Take(_)) {
            self.focus_field(Field::Composer(id));
        }
        self.effects.push(Effect::Queue { session: id, message, action, settings });
    }

    pub(super) fn queue_steer(&self, c: &Chat) -> Option<(ConnectionId, NativeId)> {
        self.queue_turn(c).filter(|_| c.can_steer())
    }

    pub(super) fn queue_now(&self, c: &Chat) -> Option<(ConnectionId, NativeId)> {
        let answering = c.status.turn.as_ref().is_some_and(|t| matches!(t.origin, TurnOrigin::User { .. }));
        self.queue_turn(c).filter(|_| answering && c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt))
    }

    fn queue_turn(&self, c: &Chat) -> Option<(ConnectionId, NativeId)> {
        if c.outbox.state.items.is_empty() || c.status.turn.is_none() {
            return None;
        }
        let target = &c.meta.root.target;
        let ready = matches!(self.hosts.get(target),Some(HostStatus::Ready(facts)) if target.accepts(c.meta.facts.as_deref(),facts).is_ok()) && self.targets.contains(target);
        let wanted = &c.meta.settings;
        let matches = c.status.applied.as_ref().is_some_and(|a| wanted.permissions == a.permissions && wanted.fast == a.fast && (wanted.model.is_none() || wanted.model == a.model) && (wanted.effort.is_none() || wanted.effort == a.effort));
        if !self.settings.enabled(c.meta.provider)
            || c.status.link != Link::Ready
            || !matches
            || c.meta.archived
            || c.meta.history.issue.is_some()
            || c.meta.settings.awaiting_catalog
            || c.save_failed
            || c.saving_settings > 0
            || !ready
            || !c.status.approvals.is_empty()
            || c.status.turn.as_ref().is_none_or(|t| t.interrupting)
            || c.pending.is_some()
            || c.interrupt.is_some()
            || c.outbox.adding.is_some()
            || c.outbox.taking.is_some()
            || c.outbox.state.pause.is_some()
            || c.outbox.state.busy
            || c.outbox.editing.is_some()
        {
            return None;
        }
        c.live()
    }

    pub(super) fn finish_queue_edit(&mut self, session: SessionId, save: bool) {
        if save && self.refuse_paste_commit(PasteTarget::Chat(session)) {
            return;
        }
        let Some(c) = self.chats.get_mut(&session).filter(|c| !c.outbox.state.busy) else { return };
        let (q, settings, revision) = (&mut c.outbox, &c.meta.settings, c.editor.draft.revision);
        let Some(edit) = q.editing.as_ref().filter(|e| !e.saving && e.editor.preedit.text.is_empty()) else { return };
        if save && edit.editor.draft.text.trim().is_empty() && !q.state.items.iter().any(|i| i.message == edit.message && !i.draft.attachments.is_empty()) {
            self.error(if self.lang().0 { "Введите сообщение или удалите его из очереди." } else { "Enter a message or remove it from the queue." });
            return;
        }
        q.save_due(session, settings, Instant::now(), true, &mut self.effects);
        let Some(edit) = q.editing.as_mut() else { return };
        edit.saving = true;
        let field = Action::Field(Field::Queue(session, edit.generation));
        if self.focused.as_ref().is_some_and(|focused| *focused == field || matches!(focused, Action::QueueFinish(id, ..) if *id == session)) {
            self.focus = Region::Composer;
            self.focused = None;
            edit.handed_over = Some(revision);
        }
        let draft = &edit.editor.draft;
        let action = QueueAction::Finish(save.then(|| (draft.text.as_str().into(), draft.cursor)));
        self.effects.push(Effect::Queue { session, message: edit.message.clone(), action, settings: settings.clone() });
    }

    pub(super) fn queue_key(&mut self, k: Key, m: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        use Key::*;
        if self.capture.is_some() {
            return false;
        }
        if let Some(f @ Field::AutoCompact(id, generation)) = self.field() {
            match k {
                Tab | F(6) => return false,
                Enter | Escape => {
                    if !repeat {
                        let op = if k == Enter { claude_panel::Op::Review } else { claude_panel::Op::Cancel };
                        self.claude_action(id, generation, op, cx);
                    }
                }
                _ => self.edit_key(f, k, m, cx),
            }
            return true;
        }
        if let Some(f @ Field::Queue(id, _)) = self.field() {
            match k {
                Tab | F(6) => return false,
                Escape
                    if self.chats.get_mut(&id).and_then(|c| c.outbox.editing.as_mut()).is_some_and(|e| {
                        let active = !e.editor.preedit.text.is_empty();
                        e.editor.preedit = Preedit::default();
                        active
                    }) => {}
                Enter if m.shift => self.insert(f, "\n", false),
                Enter | Escape => {
                    if !repeat {
                        self.finish_queue_edit(id, k == Enter)
                    }
                }
                Char(c) if m.ctrl && !matches!(c, 'v' | 'x' | 'a' | 'c' | 'z' | 'y') => return false,
                _ => self.edit_key(f, k, m, cx),
            }
            return true;
        }
        let Some(Action::Queue(id, key, _) | Action::QueueFiles(id, key) | Action::QueueHandle(id, key)) = self.focused.clone() else { return false };
        match k {
            Up | Down if m.alt => {
                let Some(q) = self.chats.get(&id).map(|c| &c.outbox) else { return false };
                let Some(i) = q.state.items.iter().position(|i| i.message == key) else { return false };
                if (k == Up && i > 0) || (k == Down && i + 1 < q.state.items.len()) {
                    if let Some(c) = self.chats.get_mut(&id) {
                        let q = &mut c.outbox;
                        if !q.shows(if k == Up { i - 1 } else { i + 1 }) {
                            q.step(k == Down)
                        }
                    }
                    self.queue_action(id, key, if k == Up { QueueAction::Up } else { QueueAction::Down });
                }
            }
            Delete if !repeat => self.queue_action(id, key, QueueAction::Remove),
            Enter if m.ctrl => {}
            Escape => self.focus_field(Field::Composer(id)),
            PageUp | PageDown => {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.outbox.page(&key, k == PageDown);
                }
            }
            _ => return false,
        }
        true
    }
}

fn heading(state: &QueueView) -> L {
    match state.pause {
        None if state.waiting => L::QueueWaiting,
        None => L::QueueTitle,
        Some(QueuePause::Restart) => L::QueueRestart,
        Some(QueuePause::Stop) => L::QueueStop,
        Some(QueuePause::Error) => L::QueueError,
        Some(QueuePause::Rejected) => L::QueueReject,
        Some(QueuePause::Connection) => L::QueueLost,
        Some(QueuePause::Settings) => L::QueueSettings,
        Some(QueuePause::Archive) => L::QueueArchive,
        Some(QueuePause::Approval) => L::QueueApproval,
        Some(QueuePause::Storage) => L::QueueStorage,
        Some(QueuePause::ChangedTurn) => L::QueueChanged,
        Some(QueuePause::Unanswered) => L::QueueUnanswered,
    }
}
