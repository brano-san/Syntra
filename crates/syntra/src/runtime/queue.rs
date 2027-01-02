use super::*;
use syntra_core::command::ProviderSettings;
use syntra_core::phrase;
use syntra_ui::effect::QueueOrigin;
use syntra_core::records::{Draft, QueueDraft, QueueEdit, QueueItem, MAX_QUEUE_ITEMS, MAX_QUEUE_TEXT};

const ARCHIVED: &str = phrase!("Restore the chat from the archive before sending messages.", "Верните чат из архива, чтобы отправлять сообщения.");
const APPROVAL: &str = phrase!("Answer the pending approval request in the chat before continuing.", "Ответьте на запрос разрешения в чате, чтобы продолжить.");
const QUEUE_BUSY: &str = phrase!("Syntra is updating the queue. Wait for the change to finish and retry.", "Syntra обновляет очередь. Дождитесь сохранения изменений и повторите попытку.");
const QUEUE_CHANGED: &str = phrase!("The message is no longer in the queue. Check whether it was sent or removed.", "Сообщения больше нет в очереди. Проверьте, не отправлено ли оно или не удалено.");
const RESTORING: &str = phrase!("The chat is being restored. Wait for it to reopen before sending.", "Чат восстанавливается. Дождитесь его открытия перед отправкой.");

const STOPPED: &str = phrase!("The queue was stopped before this message was sent.", "Очередь остановлена до отправки этого сообщения.");

fn settings_applied(session: &Session) -> bool {
    let desired = &session.meta.settings;
    session.state.status().applied.as_ref().is_some_and(|applied| desired.permissions == applied.permissions && desired.fast == applied.fast && (desired.model.is_none() || desired.model == applied.model) && (desired.effort.is_none() || desired.effort == applied.effort))
}

enum Gate {
    Paused(QueuePause),
    Unconfirmed(ConnectionId, NativeId),
    Turn(ConnectionId, NativeId),
    Validating(ConnectionId),
    Ready(ConnectionId),
    Starting(ConnectionId, NativeId),
    Followup(ConnectionId, NativeId),
    Confirming { connection: ConnectionId, message: NativeId, turn: NativeId, completed: bool },
}

const REPLY_WAIT: Duration = Duration::from_secs(10);

pub(super) struct Unconfirmed {
    pub message: NativeId,
    pub ended: Option<Ended>,
}

pub(super) struct Ended {
    turn: NativeId,
    pause: Option<QueuePause>,
    until: Instant,
    inferred: bool,
}

impl Ended {
    pub fn new(turn: NativeId, interrupting: bool, outcome: &TurnOutcome, now: Instant) -> Self {
        let pause = if interrupting || *outcome == TurnOutcome::Interrupted { Some(QueuePause::Stop) } else { (*outcome != TurnOutcome::Completed).then_some(QueuePause::Error) };
        Self { turn, pause, until: now + REPLY_WAIT, inferred: false }
    }
}

impl Unconfirmed {
    pub fn new(message: NativeId) -> Self {
        Self { message, ended: None }
    }
}

fn missing_reply(session: &Session) -> Option<(&NativeId, &Ended)> {
    let unconfirmed = session.unconfirmed.as_ref().filter(|_| session.state.status().turn.is_none())?;
    unconfirmed.ended.as_ref().map(|ended| (&unconfirmed.message, ended))
}

fn after_submission(session: &Session, connection: ConnectionId) -> Option<Gate> {
    let confirming = |message: &NativeId, turn: &NativeId, completed| Gate::Confirming { connection, message: message.clone(), turn: turn.clone(), completed };
    if let Some(waiting) = session.pending.as_ref().filter(|p| matches!(p.git, GitPreparation::Reading { .. } | GitPreparation::WaitingForTurn)) {
        return Some(Gate::Starting(connection, waiting.submission.message.clone()));
    }
    let unconfirmed = session.unconfirmed.as_ref();
    let Some(turn) = &session.state.status().turn else {
        if let Some(unsent) = session.pending.as_ref().map(|p| &p.submission).or(session.resuming.as_ref()) {
            return Some(Gate::Starting(connection, unsent.message.clone()));
        }
        return unconfirmed.map(|u| match &u.ended {
            Some(ended) => confirming(&u.message, &ended.turn, true),
            None => Gate::Starting(connection, u.message.clone()),
        });
    };
    if turn.interrupting {
        return Some(Gate::Paused(QueuePause::Stop));
    }
    match &turn.origin {
        TurnOrigin::User { message } if session.messages.back() == Some(message) => Some(Gate::Turn(connection, turn.id.clone())),
        TurnOrigin::Unknown if matches!(session.meta.provider, ProviderKind::Codex | ProviderKind::Claude) => unconfirmed.map(|u| confirming(&u.message, &turn.id, false)),
        _ => None,
    }
}

fn finished_cleanly(session: &Session) -> bool {
    let status = session.state.status();
    super::fork::idle(session) && session.unconfirmed.is_none() && status.link == Link::Ready && status.failure.is_none() && status.last_outcome == Some(TurnOutcome::Completed)
}

pub(super) struct Queue {
    items: Vec<Arc<QueueItem>>,
    settings: ProviderSettings,
    gate: Gate,
    editing: bool,
    waiting: bool,
    sending: Option<NativeId>,
    resume: Option<NativeId>,
    pub(super) hold: Option<NativeId>,
}

impl Queue {
    pub fn restored(items: Vec<Arc<QueueItem>>) -> Self {
        Self { items, settings: ProviderSettings::default(), gate: Gate::Paused(QueuePause::Restart), editing: false, waiting: false, sending: None, resume: None, hold: None }
    }

    pub fn validating(&self) -> bool {
        matches!(self.gate, Gate::Validating(_))
    }
    pub(super) fn blocks_restart(&self) -> bool {
        self.busy() || self.hold.is_some() || !matches!(self.gate, Gate::Paused(_)) && (!self.items.is_empty() || self.validating())
    }

    pub(super) fn prevents_clear(&self) -> bool {
        self.busy() || !self.items.is_empty() || self.hold.is_some()
    }

    fn busy(&self) -> bool {
        self.editing || self.sending.is_some()
    }

    fn awaits(&self, message: &NativeId) -> bool {
        matches!(&self.gate, Gate::Starting(_, key) | Gate::Confirming { message: key, .. } if key == message)
    }

    pub fn blocks(&self, message: &NativeId, conn: ConnectionId) -> bool {
        !matches!(&self.gate,Gate::Starting(c,key) if *c==conn && key==message)
    }
}

impl Engine {
    pub(super) fn show_queue(&mut self, id: SessionId) {
        let waiting = self.waits(id);
        let Some(q) = self.queues.get_mut(&id) else { return };
        q.waiting = waiting;
        let pause = match q.gate {
            Gate::Paused(reason) => q.resume.is_none().then_some(reason),
            Gate::Unconfirmed(..) => Some(QueuePause::ChangedTurn),
            _ => None,
        };
        let state = QueueView { items: q.items.clone(), pause, waiting, busy: q.busy() };
        if state.items.is_empty() && !state.busy {
            self.queues.remove(&id);
        }
        self.emit(Update::Queue { session: id, state });
    }

    fn waits(&self, id: SessionId) -> bool {
        let missing = self.sessions.get(&id).and_then(missing_reply);
        missing.is_some_and(|(message, _)| self.queues.get(&id).is_some_and(|q| !q.items.is_empty() && q.awaits(message)))
    }

    pub(super) fn show_wait(&mut self, id: SessionId) {
        if self.queues.get(&id).is_some_and(|q| q.waiting != self.waits(id)) {
            self.show_queue(id);
        }
    }

    pub(super) fn reply_missing(&self, id: SessionId) -> bool {
        let Some(s) = self.sessions.get(&id).filter(|s| s.connection().is_some() && !s.failed && s.binding.is_none() && s.pending.is_none() && s.state.status().turn.is_none()) else { return false };
        missing_reply(s).is_some() || s.waiting.is_none() && self.queues.get(&id).is_some_and(|q| matches!(q.gate, Gate::Paused(QueuePause::Unanswered)))
    }

    pub(super) fn reply_deadline(&self) -> Option<Instant> {
        self.sessions.values().filter_map(missing_reply).map(|(_, ended)| ended.until).min()
    }

    pub(super) fn unanswered_ends(&mut self, conn: ConnectionId) {
        let Some(p) = self.processes.get(&conn) else { return };
        let mut changed = Vec::new();
        for &id in &p.members {
            let Some(s) = self.sessions.get_mut(&id).filter(|s| s.state.status().turn.is_none()) else { continue };
            let Some(unconfirmed) = s.unconfirmed.as_mut() else { continue };
            if unconfirmed.ended.as_ref().is_some_and(|ended| !ended.inferred && !p.adapter.answered_elsewhere(id, &unconfirmed.message, &ended.turn)) {
                continue;
            }
            let found = p.adapter.unanswered_end(id, &unconfirmed.message);
            if found.as_ref().map(|(turn, _)| turn) == unconfirmed.ended.as_ref().map(|ended| &ended.turn) {
                continue;
            }
            unconfirmed.ended = found.map(|(turn, outcome)| Ended { inferred: true, ..Ended::new(turn, false, &outcome, self.now) });
            if let Some(q) = self.queues.get_mut(&id).filter(|q| q.awaits(&unconfirmed.message)) {
                q.gate = Gate::Starting(conn, unconfirmed.message.clone());
            }
            changed.push(id);
        }
        for id in changed {
            self.show_wait(id);
        }
    }

    pub(super) fn expire_replies(&mut self) {
        let due: Vec<_> = self.sessions.iter().filter(|(_, s)| missing_reply(s).is_some_and(|(_, ended)| ended.until <= self.now)).map(|(&id, _)| id).collect();
        for id in due {
            let Some(s) = self.sessions.get_mut(&id) else { continue };
            let Some(Unconfirmed { message, .. }) = s.unconfirmed.take() else { continue };
            if s.waiting.as_ref() == Some(&message) {
                s.waiting = None;
                s.permitted = None;
            }
            s.state.unconfirmed(&message);
            self.continuation_unconfirmed(id, &message);
            let Some(s) = self.sessions.get(&id) else { continue };
            if let Some(p) = s.connection().and_then(|conn| self.processes.get_mut(&conn)) {
                p.adapter.forget_reply(id, &message);
            }
            if self.queues.get(&id).is_some_and(|q| q.awaits(&message)) {
                self.pause_queue(id, QueuePause::Unanswered);
            }
        }
    }

    pub(super) fn pause_matching(&mut self, why: QueuePause, matches: impl Fn(&Session) -> bool) {
        let ids: Vec<_> = self.sessions.iter().filter_map(|(&id, s)| matches(s).then_some(id)).collect();
        for id in ids {
            self.pause_queue(id, why);
        }
    }

    pub(super) fn pause_queue(&mut self, id: SessionId, why: QueuePause) {
        self.abort_resume(id);
        if matches!(why, QueuePause::Settings | QueuePause::Archive | QueuePause::Stop) {
            self.cancel_unwritten_because(id, if why == QueuePause::Settings { routing::SETTINGS_CANCELLED } else { routing::rejection(RejectReason::Busy) });
        }
        if let Some(q) = self.queues.get_mut(&id) {
            if matches!(q.gate, Gate::Paused(QueuePause::Storage)) && why == QueuePause::Connection {
                return;
            }
            q.gate = Gate::Paused(why);
            q.resume = None;
            self.show_queue(id);
        }
    }

    pub(super) fn forget_resume(&mut self, id: SessionId) {
        if self.queues.get_mut(&id).is_some_and(|q| q.resume.take().is_some()) {
            self.show_queue(id);
        }
    }

    pub(super) fn submit_result(&mut self, id: SessionId, message: NativeId, stored: bool) {
        self.emit(Update::SubmissionResult { session: id, message, stored });
    }

    pub(super) fn direct_submit(&mut self, mut sub: Submission, confirmed_slash: Option<(ConnectionId, u64)>) {
        let id = sub.session;
        let blocked = match self.sessions.get(&id) {
            None => Some(routing::MISSING_SESSION),
            Some(s) if self.signing_in(&s.scope()) => Some(authentication::LOGIN_PENDING),
            Some(s) if !self.settings.enabled(s.meta.provider) => Some(routing::DISABLED),
            Some(s) if s.meta.settings.awaiting_catalog || sub.settings.awaiting_catalog => Some(routing::CATALOG),
            Some(s) if s.meta.archived => Some(ARCHIVED),
            Some(_) if self.queues.get(&id).is_some_and(|q| q.items.iter().any(|i| i.message == sub.message)) => Some(routing::DUPLICATE),
            Some(s) if sub.steer.is_none() && !s.state.status().approvals.is_empty() => Some(APPROVAL),
            Some(_) if sub.steer.is_none() && self.queues.contains_key(&id) => {
                Some(phrase!("This chat has a message queue. Add the message there or wait for the queue to finish.", "В чате есть очередь сообщений. Добавьте сообщение в неё или дождитесь отправки очереди."))
            }
            Some(s) if s.resuming.is_some() || s.replacing => Some(RESTORING),
            Some(s) if s.meta.history.issue.is_some() => Some(routing::HISTORY),
            Some(s) if routing::settings_changed(&s.meta.settings, &sub.settings) => Some(routing::SETTINGS_CHANGED),
            Some(_) => None,
        };
        if let Some(reason) = blocked {
            self.submit_result(id, sub.message, false);
            self.failure(Some(id), reason);
            return;
        }
        if let Some((conn, revision)) = confirmed_slash {
            let Some(session) = self.sessions.get(&id).filter(|s| s.connection() == Some(conn) && s.state.status().link == Link::Ready && s.meta.provider != ProviderKind::Codex) else {
                self.submit_result(id, sub.message, false);
                self.reject(id, None, RejectReason::StaleConnection);
                return;
            };
            let reason = if sub.steer.is_some() {
                Some(phrase!("Agent commands cannot be sent as follow-ups to an active turn. Wait for the turn to finish.", "Команду агента нельзя отправить как уточнение к активному ходу. Дождитесь его завершения."))
            } else if !sub.attachments.is_empty() {
                Some(phrase!("Agent commands do not accept attachments. Remove the files before running the command.", "Команды агента не принимают вложения. Уберите файлы перед запуском команды."))
            } else if !syntra_core::command::confirmed_slash_invocation(session.meta.provider, &sub.text)
                .is_some_and(|name| self.processes.get(&conn).is_some_and(|p| !p.signed_out && p.adapter.session_slash_revision(id) == revision && p.adapter.session_supports_slash(id, name)))
            {
                Some(phrase!("This command is unavailable in the current agent session. Check sign-in and select a command from the list.", "Команда недоступна в этой сессии агента. Проверьте вход в аккаунт и выберите команду из списка."))
            } else {
                None
            };
            if let Some(reason) = reason {
                self.submit_result(id, sub.message, false);
                self.reject_with(id, None, RejectReason::Unsupported, reason);
                return;
            }
        }
        let resume = self.sessions.get(&id).is_some_and(|s| s.meta.external_id.is_some() && s.state.status().link != Link::Ready && sub.steer.is_none());
        if sub.draft_revision != 0 && (resume || self.sessions.get(&id).is_some_and(|s| s.state.status().link == Link::Ready)) {
            self.write(Write::Save(Effect::SaveDraft { session: id, draft: Draft { revision: sub.draft_revision, text: sub.text.to_string(), cursor: sub.text.len(), attachments: sub.attachments.clone(), ..Default::default() } }));
        }
        if resume {
            let Some(s) = self.sessions.get_mut(&id) else { return };
            s.resuming = Some(sub);
            if s.restarting.is_some() {
                self.replace_wait(id);
                return;
            }
            if s.connection().is_none() {
                self.reconnect(id);
            }
            let Some(waiting) = self.sessions.get(&id).filter(|s| s.resuming.is_some()) else { return };
            if waiting.connection().is_none() {
                self.abort_resume(id);
            } else {
                self.replace_wait(id);
                self.publish_one(id);
                self.commit_session(id);
            }
            return;
        }
        let follows = sub.steer.is_none() && confirmed_slash.is_none() && self.sessions.get(&id).and_then(|s| after_submission(s, s.connection()?)).is_some_and(|gate| !matches!(gate, Gate::Paused(_)));
        if follows {
            let draft = Draft { revision: sub.draft_revision, text: sub.text.to_string(), cursor: sub.text.len(), attachments: sub.attachments, ..Default::default() };
            self.add_to_queue(id, Arc::new(QueueItem { answers: sub.answers, message: sub.message, draft }), &sub.settings, |s| s.connection().and_then(|conn| after_submission(s, conn)));
            return;
        }
        let message = sub.message.clone();
        if confirmed_slash.is_some() {
            sub.draft_revision = 0;
        }
        self.submit_kind(sub, confirmed_slash);
        if self.sessions.get(&id).is_some_and(|s| s.connection().is_none()) {
            self.submit_result(id, message, false);
        }
    }

    pub(super) fn journal_target(&mut self, sub: Submission, conn: ConnectionId) {
        let id = sub.session;
        if self.queues.contains_key(&id) || sub.steer.is_some() {
            self.submitted(id, sub.message, false);
            self.failure(Some(id), Error::Busy);
            return;
        }
        let draft = Draft { revision: sub.draft_revision, text: sub.text.to_string(), cursor: sub.text.len(), attachments: sub.attachments, ..Default::default() };
        let item = Arc::new(QueueItem { answers: sub.answers, message: sub.message, draft });
        let Some(settings) = self.sessions.get(&id).map(|s| s.meta.settings.clone()) else { return };
        self.queues.insert(id, Queue { gate: Gate::Validating(conn), settings, ..Queue::restored(Vec::new()) });
        self.replace_wait(id);
        self.change_queue(id, QueueEdit::Add(item));
    }

    pub(super) fn enqueue(&mut self, id: SessionId, item: Arc<QueueItem>, during: Option<(ConnectionId, NativeId)>, settings: &ProviderSettings) {
        let answers = item.answers.is_some();
        self.add_to_queue(id, item, settings, |s| {
            let ended = missing_reply(s).map(|(_, ended)| ended);
            match during {
                Some((conn, _)) if s.connection() != Some(conn) => return Some(Gate::Paused(QueuePause::Connection)),
                Some((conn, t)) if s.during(&t) => return after_submission(s, conn).or(Some(Gate::Turn(conn, t))),
                Some((_, t)) if ended.is_none_or(|ended| ended.turn != t) => return None,
                _ => {}
            }
            let connection = s.connection()?;
            match ended.and_then(|ended| ended.pause) {
                Some(pause) => Some(Gate::Paused(pause)),
                None => after_submission(s, connection).or_else(|| (!answers && finished_cleanly(s)).then_some(Gate::Ready(connection))),
            }
        });
    }

    fn add_to_queue(&mut self, id: SessionId, item: Arc<QueueItem>, settings: &ProviderSettings, gate: impl FnOnce(&Session) -> Option<Gate>) {
        let q = self.queues.get(&id);
        let d = &item.draft;
        let error = match self.sessions.get(&id) {
            None => Some(routing::MISSING_SESSION),
            Some(s) if self.signing_in(&s.scope()) => Some(authentication::LOGIN_PENDING),
            Some(s) if !self.settings.enabled(s.meta.provider) => Some(routing::DISABLED),
            Some(s) if s.meta.settings.awaiting_catalog => Some(routing::CATALOG),
            Some(s) if s.failed => Some(routing::SAVE_FAILED),
            Some(s) if s.meta.archived => Some(ARCHIVED),
            Some(s) if d.attachments.iter().any(|a| a.source.target != s.meta.root.target) => Some(routing::ATTACHMENT),
            Some(s) if s.messages.contains(&item.message) || q.is_some_and(|q| q.items.iter().any(|i| i.message == item.message)) => Some(routing::DUPLICATE),
            Some(_) if q.is_some_and(Queue::busy) => Some(QUEUE_BUSY),
            Some(_) if q.is_some_and(|q| q.items.len() >= MAX_QUEUE_ITEMS) => Some(phrase!("Queue full (32 messages). Remove a message or wait for one to be sent.", "Очередь заполнена (32 сообщения). Удалите одно сообщение или дождитесь его отправки.")),
            Some(_) if d.text.len() + q.into_iter().flat_map(|q| &q.items).map(|i| i.draft.text.len()).sum::<usize>() > MAX_QUEUE_TEXT => {
                Some(phrase!("Queue text exceeds 1 MiB. Shorten this message or remove a queued message.", "В очереди больше 1 МиБ текста. Сократите сообщение или удалите одно из очереди."))
            }
            Some(s) if routing::settings_changed(&s.meta.settings, settings) => Some(routing::SETTINGS_CHANGED),
            Some(_) => None,
        };
        if let Some(reason) = error {
            self.submit_result(id, item.message.clone(), false);
            self.failure(Some(id), reason);
            return;
        }
        let Some(s) = self.sessions.get(&id) else { return };
        self.queues.entry(id).or_insert_with(|| {
            let gate = gate(s).unwrap_or(Gate::Paused(QueuePause::ChangedTurn));
            Queue { gate, settings: s.meta.settings.clone(), ..Queue::restored(Vec::new()) }
        });
        self.change_queue(id, QueueEdit::Add(item));
    }

    fn change_queue(&mut self, id: SessionId, edit: QueueEdit) {
        let Some(q) = self.queues.get_mut(&id) else { return };
        if !matches!(edit, QueueEdit::Add(_) | QueueEdit::Finish { .. }) && matches!(q.gate, Gate::Validating(_) | Gate::Ready(_) | Gate::Unconfirmed(..)) {
            q.gate = Gate::Paused(QueuePause::ChangedTurn);
        }
        q.editing = true;
        self.show_queue(id);
        self.write(Write::Save(Effect::EditSession { session: id, edit: SessionEdit::Queue(edit) }));
    }

    pub(super) fn queue_action(&mut self, id: SessionId, message: NativeId, action: QueueAction) {
        if let QueueAction::Restore(item, index, origin) = action {
            let Some(meta) = self.sessions.get(&id).map(|s| &s.meta).or_else(|| self.saved.get(&id).map(|s| &s.0)) else { return };
            if item.message != message || meta.archived || item.draft.attachments.iter().any(|a| a.source.target != meta.root.target) {
                self.failure(Some(id), QUEUE_CHANGED);
                return;
            }
            let gate = match (origin, self.sessions.get(&id)) {
                (QueueOrigin::Paused(reason), _) => Gate::Paused(reason),
                (QueueOrigin::Turn(conn, turn), Some(session)) if session.connection() == Some(conn) && session.during(&turn) => {
                    let status = session.state.status();
                    if session.was_stopped(conn, &turn) {
                        Gate::Paused(QueuePause::Stop)
                    } else if status.link != Link::Ready || session.replacing || session.failed || !session.bound || session.meta.history.issue.is_some() {
                        Gate::Paused(QueuePause::Connection)
                    } else if !settings_applied(session) || !self.settings.enabled(session.meta.provider) {
                        Gate::Paused(QueuePause::Settings)
                    } else {
                        after_submission(session, conn).unwrap_or(Gate::Turn(conn, turn))
                    }
                }
                _ => Gate::Paused(QueuePause::ChangedTurn),
            };
            let settings = meta.settings.clone();
            let q = self.queues.entry(id).or_insert_with(|| Queue { settings, ..Queue::restored(Vec::new()) });
            if q.busy() || q.hold.is_some() || q.items.len() >= MAX_QUEUE_ITEMS || q.items.iter().any(|i| i.message == message) {
                self.failure(Some(id), QUEUE_BUSY);
                return;
            }
            if q.items.is_empty() || matches!(gate, Gate::Paused(_)) && !matches!(q.gate, Gate::Paused(_)) {
                q.gate = gate;
            }
            self.change_queue(id, QueueEdit::Restore { item, index });
            return;
        }
        if action == QueueAction::Stop {
            self.stop_queue(id, &message);
            return;
        }
        if let QueueAction::SaveDraft(text, cursor) = action {
            if self.queues.get(&id).is_some_and(|q| q.hold.as_ref() == Some(&message)) {
                let edit = QueueEdit::Draft(QueueDraft { message, text, cursor });
                self.write(Write::Save(Effect::EditSession { session: id, edit: SessionEdit::Queue(edit) }));
            }
            return;
        }
        let Some(q) = self.queues.get(&id).filter(|q| !q.busy()) else {
            if matches!(action, QueueAction::Take(_)) {
                self.submit_result(id, message, false);
            } else if matches!(action, QueueAction::Finish(_)) {
                self.emit(Update::QueueEditFinished { session: id, message, success: false });
            }
            self.failure(Some(id), if self.queues.contains_key(&id) { QUEUE_BUSY } else { QUEUE_CHANGED });
            return;
        };
        let Some(index) = q.items.iter().position(|i| i.message == message) else {
            if matches!(action, QueueAction::Take(_)) {
                self.submit_result(id, message, false);
            } else if matches!(action, QueueAction::Finish(_)) {
                self.emit(Update::QueueEditFinished { session: id, message, success: false });
            }
            self.failure(Some(id), QUEUE_CHANGED);
            return;
        };
        if q.hold.is_some() && !matches!(action, QueueAction::Finish(_)) {
            self.failure(Some(id), QUEUE_BUSY);
            return;
        }
        let edit = match action {
            QueueAction::SaveDraft(..) | QueueAction::Restore(..) | QueueAction::Stop => return,
            QueueAction::Edit => {
                let item = q.items[index].clone();
                if let Some(q) = self.queues.get_mut(&id) {
                    q.hold = Some(message.clone());
                }
                let draft = QueueDraft { message, text: item.draft.text.as_str().into(), cursor: item.draft.cursor };
                self.emit(Update::QueueEditStarted { session: id, item });
                self.write(Write::Save(Effect::EditSession { session: id, edit: SessionEdit::Queue(QueueEdit::Draft(draft)) }));
                return;
            }
            QueueAction::Finish(replacement) => {
                if q.hold.as_ref() != Some(&message) {
                    self.emit(Update::QueueEditFinished { session: id, message, success: false });
                    self.failure(Some(id), QUEUE_CHANGED);
                    return;
                }
                QueueEdit::Finish { message, replacement }
            }
            QueueAction::Steer(connection, turn) => {
                let Some(s) = self.sessions.get(&id) else { return };
                let status = s.state.status();
                let target = &s.meta.root.target;
                let ready = self.hosts.get(target).is_some_and(|h| h.ready) && self.facts.get(target).is_some_and(|facts| target.accepts(s.meta.facts.as_deref(), facts).is_ok());
                if !matches!(&q.gate, Gate::Turn(conn, key) if *conn == connection && key == &turn)
                    || s.connection() != Some(connection)
                    || !s.during(&turn)
                    || status.turn.as_ref().is_none_or(|t| t.interrupting)
                    || s.meta.archived
                    || s.meta.settings.awaiting_catalog
                    || !self.settings.enabled(s.meta.provider)
                    || !status.approvals.is_empty()
                    || status.link != Link::Ready
                    || !status.ready.as_ref().is_some_and(|r| r.capabilities.steer)
                    || s.failed
                    || !s.bound
                    || s.replacing
                    || s.resuming.is_some()
                    || !ready
                    || !settings_applied(s)
                    || s.meta.history.issue.is_some()
                    || s.pending.is_some()
                    || s.waiting.is_some()
                    || self.reviews.contains_key(&id)
                {
                    self.failure(Some(id), phrase!("Cannot steer this turn. Check the chat and queue.", "Нельзя отправить уточнение в этот ход. Проверьте чат и очередь."));
                    return;
                }
                let item = &q.items[index];
                let sub = Submission {
                    answers: item.answers.clone(),
                    session: id,
                    message: message.clone(),
                    draft_revision: 0,
                    text: item.draft.text.as_str().into(),
                    attachments: item.draft.attachments.clone(),
                    settings: s.meta.settings.clone(),
                    steer: Some((connection, turn)),
                };
                if let Some(q) = self.queues.get_mut(&id) {
                    q.sending = Some(message);
                }
                self.show_queue(id);
                self.submit(sub);
                return;
            }
            QueueAction::Now(connection, turn) => {
                let ready = self.sessions.get(&id).is_some_and(|s| {
                    let status = s.state.status();
                    s.connection() == Some(connection)
                        && status.link == Link::Ready
                        && status.turn.as_ref().is_some_and(|t| t.id == turn && !t.interrupting)
                        && status.approvals.is_empty()
                        && status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt)
                        && settings_applied(s)
                        && self.settings.enabled(s.meta.provider)
                        && !(s.meta.archived || s.failed || s.replacing)
                        && s.pending.is_none()
                        && s.waiting.is_none()
                });
                if !ready || index != 0 || !matches!(&q.gate, Gate::Turn(conn, key) if *conn == connection && key == &turn) {
                    self.failure(Some(id), phrase!("Cannot stop this turn to send the message. Check the chat and queue.", "Нельзя прервать этот ход и отправить сообщение. Проверьте чат и очередь."));
                    return;
                }
                self.command(CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn: turn.clone() } });
                let stopping = self.sessions.get(&id).is_some_and(|s| s.state.status().turn.as_ref().is_some_and(|t| t.id == turn && t.interrupting));
                if let Some(q) = self.queues.get_mut(&id).filter(|_| stopping) {
                    q.resume = Some(turn);
                    self.show_queue(id);
                }
                return;
            }
            QueueAction::Reorder(target) => {
                if target == message || !q.items.iter().any(|i| i.message == target) {
                    return;
                }
                QueueEdit::Reorder { message, target }
            }
            QueueAction::Up | QueueAction::Down => QueueEdit::Move { message, up: action == QueueAction::Up },
            QueueAction::Remove => QueueEdit::Remove(message),
            QueueAction::Take(revision) => QueueEdit::Take { message, revision },
            QueueAction::Continue => {
                let blocked = match self.sessions.get(&id) {
                    None => Some(routing::MISSING_SESSION),
                    Some(s) if self.signing_in(&s.scope()) => Some(authentication::LOGIN_PENDING),
                    Some(_) if index != 0 || !matches!(q.gate, Gate::Paused(_) | Gate::Unconfirmed(..)) => Some(phrase!("Only the first message in a paused queue can resume sending.", "Продолжить отправку можно только с первого сообщения приостановленной очереди.")),
                    Some(s) if s.failed => Some(routing::SAVE_FAILED),
                    Some(s) if s.meta.archived => Some(ARCHIVED),
                    Some(s) if !self.settings.enabled(s.meta.provider) => Some(routing::DISABLED),
                    Some(s) if !s.state.status().approvals.is_empty() => Some(APPROVAL),
                    Some(s) if s.state.status().turn.is_some() || s.pending.is_some() || s.waiting.is_some() && missing_reply(s).is_none() => {
                        Some(phrase!("Wait for the current turn or send to finish before resuming the queue.", "Дождитесь завершения текущего хода или отправки, затем продолжите очередь."))
                    }
                    Some(s) if s.resuming.is_some() => Some(RESTORING),
                    Some(s) if s.meta.history.issue.is_some() => Some(routing::HISTORY),
                    Some(_) => None,
                };
                if let Some(reason) = blocked {
                    self.failure(Some(id), reason);
                    return;
                }
                if self.sessions[&id].connection().is_none() {
                    self.reconnect(id);
                }
                let Some(conn) = self.sessions[&id].connection() else {
                    self.pause_queue(id, QueuePause::Connection);
                    return;
                };
                let s = &self.sessions[&id];
                let gate = after_submission(s, conn).unwrap_or(Gate::Ready(conn));
                let settings = s.meta.settings.clone();
                if let Some(q) = self.queues.get_mut(&id) {
                    q.gate = gate;
                    q.settings = settings;
                }
                self.replace_wait(id);
                self.show_queue(id);
                self.drive_queue(id);
                return;
            }
        };
        self.change_queue(id, edit);
    }

    fn stop_queue(&mut self, id: SessionId, message: &NativeId) {
        let running = self.queues.get(&id).is_some_and(|q| !matches!(q.gate, Gate::Paused(_)));
        let taken = self.sessions.get(&id).is_some_and(|s| s.pending.as_ref().map(|p| &p.submission.message).or(s.waiting.as_ref()) == Some(message));
        if running || taken {
            self.cancel_unwritten_because(id, STOPPED);
        }
        if running {
            self.pause_queue(id, QueuePause::Stop);
        }
    }

    pub(super) fn queue_saved(&mut self, id: SessionId, edit: QueueEdit, success: bool) {
        let mut removed = None;
        let Some(q) = self.queues.get_mut(&id) else { return };
        if !matches!(edit, QueueEdit::Draft(_)) {
            q.editing = false;
        }
        if !success {
            q.gate = Gate::Paused(QueuePause::Storage);
        }
        match edit {
            QueueEdit::Draft(_) if success => return,
            QueueEdit::Finish { message, replacement } => {
                if success {
                    q.hold = None;
                    if let Some((text, cursor)) = replacement {
                        if let Some(item) = q.items.iter_mut().find(|i| i.message == message) {
                            Arc::make_mut(item).edit_text(&text, cursor);
                        }
                    }
                }
                self.emit(Update::QueueEditFinished { session: id, message, success });
            }
            QueueEdit::Reorder { message, target } if success => {
                if let (Some(i), Some(j)) = (q.items.iter().position(|i| i.message == message), q.items.iter().position(|i| i.message == target)) {
                    let item = q.items.remove(i);
                    q.items.insert(j, item);
                }
            }
            QueueEdit::Restore { item, index } if success => {
                if !matches!(q.gate, Gate::Turn(..) | Gate::Confirming { completed: false, .. } | Gate::Paused(_)) {
                    q.gate = Gate::Paused(QueuePause::ChangedTurn);
                }
                q.items.insert(index.min(q.items.len()), item);
            }
            QueueEdit::Add(item) => {
                if success {
                    q.items.push(item.clone());
                }
                self.submit_result(id, item.message.clone(), success);
            }
            QueueEdit::Move { message, up } if success => {
                if let Some(i) = q.items.iter().position(|x| x.message == message) {
                    let j = if up { i.saturating_sub(1) } else { i + 1 };
                    if j < q.items.len() {
                        q.items.swap(i, j);
                    }
                }
            }
            QueueEdit::Take { message, revision } if success => {
                if let Some(i) = q.items.iter().position(|x| x.message == message) {
                    let mut draft = Arc::unwrap_or_clone(q.items.remove(i)).draft;
                    draft.revision = revision;
                    self.emit(Update::Taken { session: id, draft });
                }
            }
            QueueEdit::Take { message, .. } => self.submit_result(id, message, false),
            QueueEdit::Remove(message) if success => {
                if let Some(index) = q.items.iter().position(|i| i.message == message) {
                    let item = q.items.remove(index);
                    let origin = match &q.gate {
                        Gate::Turn(connection, turn) | Gate::Confirming { connection, turn, completed: false, .. } => QueueOrigin::Turn(*connection, turn.clone()),
                        Gate::Paused(reason) => QueueOrigin::Paused(*reason),
                        _ => QueueOrigin::Paused(QueuePause::ChangedTurn),
                    };
                    removed = Some(Update::QueueRemoved { session: id, item, index, origin });
                }
            }
            _ => {}
        }
        self.show_queue(id);
        if let Some(update) = removed {
            self.emit(update);
        }
        self.drive_queue(id);
    }

    pub(super) fn submitted(&mut self, id: SessionId, key: NativeId, success: bool) {
        if let Some(q) = self.queues.get_mut(&id).filter(|q| q.sending.as_ref() == Some(&key)) {
            q.sending = None;
            if success {
                q.items.retain(|i| i.message != key);
            } else {
                q.gate = Gate::Paused(QueuePause::Storage);
            }
            self.show_queue(id);
        } else {
            if !success && self.queues.get(&id).is_some_and(|q| matches!(&q.gate, Gate::Starting(_, message) if *message == key)) {
                self.pause_queue(id, QueuePause::Rejected);
            }
            self.submit_result(id, key, success);
        }
    }

    pub(super) fn queue_event(&mut self, id: SessionId, scope: &Scope, event: &AgentEvent) {
        if *scope != Scope::Foreground {
            return;
        }
        if matches!(event, AgentEvent::TurnStarted { origin: TurnOrigin::Worker { .. } | TurnOrigin::Unknown, .. } | AgentEvent::TurnEnded { .. } | AgentEvent::Notice { severity: Severity::Error, .. })
            && self.sessions.get(&id).and_then(|s| s.pending.as_ref()).is_some_and(|p| matches!(p.git, GitPreparation::Reading { .. } | GitPreparation::WaitingForTurn))
        {
            return;
        }
        let background = matches!(event, AgentEvent::TurnStarted { origin: TurnOrigin::Worker { .. } | TurnOrigin::Unknown, .. });
        let written = self.sessions.get(&id).is_some_and(|s| s.meta.provider == ProviderKind::ZCode && s.waiting.is_some() && s.permitted.is_none());
        if matches!(event, AgentEvent::TurnStarted { turn, .. } if !(background && written) && self.sessions.get(&id).is_some_and(|s| !s.during(turn))) || matches!(event, AgentEvent::Notice { severity: Severity::Error, .. }) {
            self.cancel_unwritten(id);
        }
        let Some(q) = self.queues.get_mut(&id) else { return };
        let Some(s) = self.sessions.get(&id) else { return };
        let Some(conn) = s.connection() else { return };
        let resumed = match event {
            AgentEvent::InterruptRejected { turn, .. } if q.resume.as_ref() == Some(turn) => return self.forget_resume(id),
            AgentEvent::TurnEnded { turn, .. } if q.resume.as_ref() == Some(turn) => {
                q.resume = None;
                q.gate = Gate::Turn(conn, turn.clone());
                true
            }
            _ => false,
        };
        if let Gate::Paused(pause) = q.gate {
            if pause == QueuePause::Unanswered && matches!(event, AgentEvent::TurnStarted { turn, .. } if !s.during(turn)) {
                self.pause_queue(id, QueuePause::ChangedTurn);
            }
            return;
        }
        if let Some(key) = s.waiting.as_ref().filter(|_| s.meta.provider == ProviderKind::ZCode) {
            let awaited = matches!(&q.gate, Gate::Starting(c, message) | Gate::Followup(c, message) if *c == conn && message == key);
            match event {
                AgentEvent::TurnStarted { .. } if awaited && background => return,
                AgentEvent::TurnEnded { turn, .. } if awaited && s.during(turn) => return,
                AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed } if matches!(&q.gate, Gate::Turn(c, t) if *c == conn && t == turn) => {
                    q.gate = Gate::Followup(conn, key.clone());
                    return;
                }
                _ => {}
            }
        }
        let status = s.state.status();
        let reason = match event {
            AgentEvent::TurnStarted { .. } if matches!(q.gate, Gate::Unconfirmed(..)) => return,
            AgentEvent::TurnStarted { turn, origin } if !s.during(turn) => {
                if let (Gate::Starting(c, key), TurnOrigin::Unknown) = (&q.gate, origin) {
                    if *c == conn && matches!(s.meta.provider, ProviderKind::Codex | ProviderKind::Claude) && q.sending.is_none() {
                        q.gate = Gate::Confirming { connection: conn, message: key.clone(), turn: turn.clone(), completed: false };
                        return;
                    }
                }
                if matches!((&q.gate,origin),(Gate::Starting(c,key)|Gate::Followup(c,key),TurnOrigin::User{message}) if *c==conn && key==message)
                    || matches!((&q.gate,origin),(Gate::Confirming{connection:c,message:key,turn:t,..},TurnOrigin::User{message}) if *c==conn && key==message && t==turn)
                {
                    q.gate = Gate::Turn(conn, turn.clone());
                    return;
                }
                QueuePause::ChangedTurn
            }
            AgentEvent::UserTurnConfirmed { turn, message } if s.meta.provider == ProviderKind::Claude && s.during(turn) => {
                if matches!(&q.gate, Gate::Unconfirmed(c, key) if *c == conn && key == message) {
                    q.gate = Gate::Turn(conn, turn.clone());
                    self.show_queue(id);
                } else if matches!(&q.gate, Gate::Confirming { connection, message: key, turn: current, .. } if *connection == conn && key == message && current == turn) {
                    q.gate = Gate::Turn(conn, turn.clone());
                }
                return;
            }
            AgentEvent::MessageAccepted { key } if s.meta.provider == ProviderKind::Claude && status.turn.is_none() && matches!(&q.gate, Gate::Starting(c, message) if *c == conn && message == key) => {
                q.gate = Gate::Unconfirmed(conn, key.clone());
                self.show_queue(id);
                return;
            }
            AgentEvent::MessageUnconfirmed { key } if s.waiting.as_ref() == Some(key) => {
                if s.meta.provider == ProviderKind::Claude {
                    q.gate = Gate::Unconfirmed(conn, key.clone());
                    self.show_queue(id);
                    return;
                }
                QueuePause::ChangedTurn
            }
            AgentEvent::TurnEnded { turn, outcome } if s.during(turn) => {
                let unconfirmed = matches!(q.gate, Gate::Unconfirmed(c, _) if c == conn);
                if !unconfirmed && !matches!(&q.gate, Gate::Turn(c,t) | Gate::Confirming { connection: c, turn: t, .. } if *c==conn && t==turn) {
                    QueuePause::ChangedTurn
                } else if !resumed && (status.turn.as_ref().is_some_and(|t| t.interrupting) || *outcome == TurnOutcome::Interrupted) {
                    QueuePause::Stop
                } else if *outcome != TurnOutcome::Completed && !(resumed && *outcome == TurnOutcome::Interrupted) {
                    QueuePause::Error
                } else if !settings_applied(s) {
                    QueuePause::Settings
                } else if status.approvals.iter().any(|a| !a.answered || a.worker.is_some()) {
                    QueuePause::Approval
                } else if unconfirmed {
                    return;
                } else if let Some(message) = s.waiting.as_ref().filter(|key| s.meta.provider == ProviderKind::Claude && (matches!(q.gate, Gate::Confirming { .. }) || s.state.transcript().is_sent_prompt(key))) {
                    q.gate = Gate::Starting(conn, message.clone());
                    return;
                } else if let Gate::Confirming { completed, .. } = &mut q.gate {
                    *completed = true;
                    return;
                } else {
                    q.gate = match &s.waiting {
                        Some(message) if s.meta.provider == ProviderKind::Claude => Gate::Followup(conn, message.clone()),
                        _ => Gate::Ready(conn),
                    };
                    return;
                }
            }
            AgentEvent::CommandRejected { message: Some(_), .. } => {
                if !settings_applied(s) {
                    QueuePause::Settings
                } else {
                    QueuePause::Rejected
                }
            }
            AgentEvent::Notice { severity: Severity::Error, .. } => QueuePause::Error,
            _ => return,
        };
        self.pause_queue(id, reason);
    }

    pub(super) fn confirm_turn(&mut self, id: SessionId, conn: ConnectionId, message: &NativeId, bytes: &[u8]) {
        if self.sessions.get(&id).is_some_and(|s| s.meta.provider == ProviderKind::Claude) {
            return;
        }
        #[derive(serde::Deserialize)]
        struct Reply {
            result: Started,
        }
        #[derive(serde::Deserialize)]
        struct Started {
            turn: StartedTurn,
        }
        #[derive(serde::Deserialize)]
        struct StartedTurn {
            id: String,
        }
        let Ok(reply) = serde_json::from_slice::<Reply>(bytes) else { return };
        self.continuation_answered(id, conn, message, &reply.result.turn.id);
        if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn) && s.unconfirmed.as_ref().is_some_and(|u| u.message == *message)) {
            s.unconfirmed = None;
        }
        let Some(q) = self.queues.get_mut(&id) else { return };
        match &q.gate {
            Gate::Confirming { connection, message: key, turn, completed } if *connection == conn && key == message => {
                if reply.result.turn.id == turn.as_str() {
                    q.gate = if *completed { Gate::Ready(conn) } else { Gate::Turn(conn, turn.clone()) };
                } else {
                    self.pause_queue(id, QueuePause::ChangedTurn);
                }
            }
            Gate::Starting(connection, key) if *connection == conn && key == message => self.pause_queue(id, QueuePause::ChangedTurn),
            _ => {}
        }
    }

    pub(super) fn drive_queue(&mut self, id: SessionId) {
        if self.closing.is_some() {
            return;
        }
        let Some(q) = self.queues.get_mut(&id).filter(|q| !q.busy() && q.hold.is_none()) else { return };
        let (conn, validating) = match q.gate {
            Gate::Ready(conn) | Gate::Followup(conn, _) => (conn, false),
            Gate::Validating(conn) => (conn, true),
            _ => return,
        };
        let Some(s) = self.sessions.get(&id) else { return };
        let status = s.state.status();
        if s.connection() != Some(conn) || s.failed {
            self.pause_queue(id, QueuePause::Connection);
            return;
        }
        if s.meta.archived {
            self.pause_queue(id, QueuePause::Archive);
            return;
        }
        if !self.settings.enabled(s.meta.provider) || q.settings != s.meta.settings || self.auth.values().any(|a| a.scope == s.scope()) {
            self.pause_queue(id, QueuePause::Settings);
            return;
        }
        if !status.approvals.is_empty() {
            self.pause_queue(id, QueuePause::Approval);
            return;
        }
        if status.turn.is_some() {
            self.pause_queue(id, QueuePause::ChangedTurn);
            return;
        }
        if validating {
            let target = &s.meta.root.target;
            if !self.hosts.get(target).is_some_and(|h| h.ready) || !self.facts.get(target).is_some_and(|facts| target.accepts(s.meta.facts.as_deref(), facts).is_ok()) {
                return;
            }
        } else if status.link != Link::Ready || !s.bound {
            return;
        }
        if s.waiting.is_some() || s.pending.is_some() {
            return;
        }
        let Some(item) = q.items.first() else { return };
        let sub = Submission { answers: item.answers.clone(), session: id, message: item.message.clone(), draft_revision: 0, text: item.draft.text.as_str().into(), attachments: item.draft.attachments.clone(), settings: s.meta.settings.clone(), steer: None };
        q.sending = Some(sub.message.clone());
        q.gate = Gate::Starting(conn, sub.message.clone());
        self.show_queue(id);
        self.submit(sub);
    }
}
