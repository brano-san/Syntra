use super::*;
use syntra_core::command::ProviderSettings;
use syntra_core::phrase;
use syntra_core::records::{Draft, QueueEdit};
use syntra_ui::effect::DraftOperation;

const BATCH_LIMIT: usize = 4 << 20;
const CREDIT_LIMIT: usize = 32 << 20;

#[derive(Default)]
pub(super) struct Storage {
    pub due: Option<Instant>,
    pub awaiting_decisions: HashSet<(SessionId, ids::ApprovalId)>,
    batches: Vec<Batch>,
    views: HashMap<SessionId, (u64, syntra_ui::model::ViewState)>,
    buffered: usize,
    published: HashMap<SessionId, u64>,
    submitting: HashMap<SessionId, u64>,
    draft_changes: HashMap<SessionId, DraftChange>,
    clearing: HashSet<SessionId>,
    deleting: HashMap<SessionId, Option<Draft>>,
    flush_pending: bool,
    outstanding: usize,
    paused: bool,
    next: u64,
    tickets: HashMap<u64, Receipt>,
    settings: HashMap<SessionId, SettingsWrite>,
    reads: VecDeque<(SessionId, u64, Effect)>,
    pub flushing: bool,
    pub done: bool,
    broken: bool,
    failed_sessions: HashSet<SessionId>,
    reloading: HashSet<SessionId>,
    reconnecting: HashSet<SessionId>,
    failed_drafts: HashSet<SessionId>,
    failed_queue_drafts: HashSet<SessionId>,
    failed_settings: bool,
    failed_layout: bool,
}

impl Storage {
    fn saved(&self) -> bool {
        !self.broken && self.failed_sessions.is_empty() && !self.failed_layout && !self.failed_settings && self.failed_drafts.is_empty() && self.failed_queue_drafts.is_empty()
    }

    pub(super) fn cancel_gallery(&mut self, close: bool) {
        self.reads.retain(|(_, _, e)| !matches!(e, Effect::GalleryPage { .. }) && (!close || !matches!(e, Effect::GalleryIndex { .. })));
    }

    pub(super) fn clearing(&self, session: SessionId) -> bool {
        self.clearing.contains(&session)
    }

    pub(super) fn deleting(&self, session: SessionId) -> bool {
        self.clearing.contains(&session) || self.deleting.contains_key(&session)
    }

    pub(super) fn pending_imports(&self) -> impl Iterator<Item = &SessionMeta> {
        self.tickets.values().filter_map(|receipt| match receipt {
            Receipt::Import(_, session, _) => Some(&session.meta),
            _ => None,
        })
    }

    pub(super) fn depths(&self) -> [usize; 6] {
        [self.buffered, self.batches.len(), self.outstanding, self.tickets.len(), self.views.len(), self.reads.len()]
    }
}

struct DraftChange {
    operation: DraftOperation,
    ticket: Option<u64>,
    waiting: Option<Box<(Draft, Draft)>>,
}

struct SubmitReceipt {
    message: NativeId,
    updates: Vec<Batch>,
}

struct SettingsWrite {
    pending: usize,
    committed: ProviderSettings,
    committed_at: u64,
    latest: u64,
}

enum Receipt {
    Decision(SessionId, ids::ApprovalId),
    Fork { parent: SessionId, connection: Option<ConnectionId>, revision: u64, background: bool, session: Box<syntra_ui::effect::StoredSession> },
    Settings(SessionId, ProviderSettings),
    Data { items: Vec<(SessionId, u64, usize)>, submit: Option<SubmitReceipt> },
    Bind(SessionId, NativeId, TargetFacts),
    Import(u64, Box<syntra_ui::effect::StoredSession>, u32),
    History(Box<SessionMeta>, Vec<Batch>),
    Create(SessionId),
    Reload(SessionId),
    Clear(SessionId, u64),
    Delete(SessionId),
    Draft(SessionId),
    Queue(SessionId, syntra_core::records::QueueEdit),
    Checkpoint,
    Preferences,
    Layout,
    Flush,
    Icon { project: ProjectId, removing: bool },
    Archive(ProjectId, bool),
    Place(syntra_core::records::ChatPlacement),
    Order(Vec<ProjectId>),
    Reserve(SessionId, NativeId),
    Other(&'static str),
}

impl Receipt {
    fn failure(&self, error: &Error) -> String {
        let action = match self {
            Self::Icon { removing: true, .. } => phrase!("Cannot remove the project icon.", "Не удалось удалить значок проекта."),
            Self::Icon { removing: false, .. } => phrase!("Cannot save the project icon.", "Не удалось сохранить значок проекта."),
            Self::Decision(..) => phrase!("Cannot save the permission decision.", "Не удалось сохранить решение по запросу разрешения."),
            Self::Fork { .. } => phrase!("Cannot save the new chat branch.", "Не удалось сохранить новую ветку чата."),
            Self::Settings(..) => phrase!("Cannot save the chat settings.", "Не удалось сохранить настройки чата."),
            Self::Data { submit: Some(_), .. } => phrase!("The message could not be saved for sending.", "Не удалось сохранить сообщение для отправки."),
            Self::Data { .. } | Self::History(..) => phrase!("Cannot save chat history.", "Не удалось сохранить историю чата."),
            Self::Bind(..) => phrase!("Cannot save the link to the provider conversation.", "Не удалось сохранить связь с беседой провайдера."),
            Self::Import(..) => phrase!("Cannot save the imported chat.", "Не удалось сохранить импортированный чат."),
            Self::Reload(_) => phrase!("Cannot reopen saved chat history.", "Не удалось заново открыть сохранённую историю чата."),
            Self::Create(_) => phrase!("Cannot create the chat.", "Не удалось создать чат."),
            Self::Clear(..) => phrase!("Could not clear this conversation. The original history was kept.", "Не удалось очистить чат. Исходная история сохранена."),
            Self::Delete(_) => phrase!("Could not delete the chat.", "Не удалось удалить чат."),
            Self::Draft(_) => phrase!("Cannot save the draft.", "Не удалось сохранить черновик."),
            Self::Queue(..) => phrase!("Cannot update the message queue.", "Не удалось изменить очередь сообщений."),
            Self::Checkpoint | Self::Flush => phrase!("Cannot finish saving history.", "Не удалось завершить запись истории."),
            Self::Preferences => phrase!("Cannot save Syntra settings.", "Не удалось сохранить настройки Syntra."),
            Self::Layout => phrase!("Cannot save the pane layout.", "Не удалось сохранить расположение панелей."),
            Self::Archive(..) => phrase!("Cannot save the project.", "Не удалось сохранить проект."),
            Self::Place(_) => phrase!("Cannot move the chat. Check that the destination still exists and try again.", "Не удалось переместить чат. Проверьте, что группа назначения ещё существует, и повторите попытку."),
            Self::Order(_) => phrase!("Cannot save the project order.", "Не удалось сохранить порядок проектов."),
            Self::Reserve(..) => phrase!("Cannot save the continuation. Review the chat before continuing.", "Не удалось сохранить продолжение. Проверьте чат перед отправкой."),
            Self::Other(action) => action,
        };
        match (self, error) {
            (Self::Queue(..), Error::TooLarge) => phrase!("Reduce the queue to 32 messages and 1 MiB of text, with at most 64 attachments per message.", "Сократите очередь до 32 сообщений и 1 МиБ текста. В одном сообщении допускается до 64 вложений.").into(),
            (_, Error::Busy) => format!("{action} {}", syntra_store::Error::Busy),
            (_, Error::Closed) => format!("{action} {}", syntra_store::Error::Closed),
            _ => format!("{action} {error}"),
        }
    }
}

impl Engine {
    pub(super) fn clear_session(&mut self, id: SessionId, connection: Option<ConnectionId>, turn: Option<NativeId>, revision: u64) {
        if self.storage.clearing(id) {
            return;
        }
        let eligible = if let Some(s) = self.sessions.get(&id) {
            let matching = match turn.as_ref() {
                Some(t) => connection.is_some() && s.during(t) && s.published >= revision && super::fork::can_clear_active(s),
                None => super::fork::idle(s) && s.published == revision && !s.state.has_changes(),
            };
            matching && s.connection() == connection && !matches!(s.state.status().link, Link::Connecting) && s.state.workers().active() == Default::default()
        } else {
            turn.is_none() && connection.is_none() && self.saved.get(&id).is_some_and(|(_, resume)| resume.through == revision && resume.workers.active() == Default::default())
        };
        if !eligible
            || self.storage.deleting(id)
            || self.storage.broken
            || self.storage.failed_sessions.contains(&id)
            || self.storage.submitting.contains_key(&id)
            || self.storage.awaiting_decisions.iter().any(|(s, _)| *s == id)
            || self.storage.settings.get(&id).is_some_and(|s| s.pending != 0)
            || self.queues.get(&id).is_some_and(queue::Queue::prevents_clear)
            || self.reviews.contains_key(&id)
            || !self.stop_prompt_sample_for_clear(id)
        {
            self.emit(Update::ClearResult { session: id, revision: None, released: false });
            self.failure(Some(id), self.local(phrase!("The chat changed or still has pending work. Finish it and try again.", "Чат изменился или в нём осталась работа. Завершите её и повторите попытку.")));
            return;
        }
        if let (Some(connection), Some(turn)) = (connection, turn.as_ref()) {
            if self.sessions.get(&id).and_then(|s| s.state.status().turn.as_ref()).is_some_and(|t| !t.interrupting) {
                self.command(CommandEnvelope { session: id, connection, command: AgentCommand::Interrupt { turn: turn.clone() } });
            }
        }
        self.release(id);
        if let Some((_, resume)) = self.saved.get(&id) {
            self.write(Write::Save(Effect::ClearSession { session: id, connection, turn, revision: resume.through }));
        }
    }

    pub(super) fn park_hidden(&mut self) {
        let hidden = self
            .sessions
            .iter()
            .filter_map(|(&id, s)| {
                (s.connection().is_none()
                    && s.published != 0
                    && !self.visible.contains(&id)
                    && !self.queues.contains_key(&id)
                    && !s.enforce_sandbox
                    && super::fork::idle(s)
                    && s.continuation_key.is_none()
                    && !self.quota.continuations.iter().any(|w| w.session == id)
                    && !self.reviews.contains_key(&id)
                    && !s.state.has_changes()
                    && s.state.workers().active() == Default::default()
                    && !self.storage.deleting(id)
                    && !self.storage.published.contains_key(&id)
                    && !self.storage.submitting.contains_key(&id)
                    && !self.storage.settings.contains_key(&id)
                    && !self.storage.awaiting_decisions.iter().any(|(session, _)| *session == id)
                    && !self.storage.tickets.values().any(|receipt| match receipt {
                        Receipt::Create(session) | Receipt::Bind(session, ..) | Receipt::Decision(session, ..) => *session == id,
                        Receipt::History(meta, _) => meta.id == id,
                        _ => false,
                    }))
                .then_some(id)
            })
            .collect::<Vec<_>>();
        for id in hidden {
            self.save_resume(id);
            self.parked.insert(id);
        }
    }

    pub(super) fn publish(&mut self, force: bool) {
        let mut dirty: Vec<_> = self.sessions.iter().filter(|(id, s)| s.state.has_changes() && (force || self.now >= self.frame_deadline(**id, s) || s.state.spooled_bytes() >= 256 << 10)).map(|(&id, _)| id).collect();
        dirty.sort_unstable_by_key(|s| !self.visible.contains(s));
        for id in dirty {
            self.publish_one(id);
        }
    }

    pub(super) fn publish_one(&mut self, id: SessionId) {
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        let Some(batch) = slot.state.take_batch() else { return };
        for change in batch.changes.iter() {
            if let syntra_core::session::Change::Block { stream: Scope::Worker(key), patch: syntra_core::transcript::Patch::Put { block, .. } } = change {
                let next = slot.streams.entry(key.clone()).or_default();
                *next = (*next).max(block.id.0.saturating_add(1));
            }
        }
        slot.published = batch.through;
        slot.text_only = false;
        slot.next_frame = self.now + FRAME;
        let draft = slot.pending.as_mut().filter(|p| !p.submitted).map(|p| {
            p.submitted = true;
            p.through = batch.through;
            p.submission.draft_revision
        });
        let failed = slot.failed;
        let replacing = slot.binding.is_some() && slot.meta.history.issue.is_some();
        if draft.is_none() {
            if let Some(Receipt::Data { submit: Some(held), .. }) = self.storage.submitting.get(&id).and_then(|ticket| self.storage.tickets.get_mut(ticket)) {
                held.updates.push(batch.clone());
            } else if let Some(held) = replacing
                .then(|| {
                    self.storage.tickets.values_mut().find_map(|r| match r {
                        Receipt::History(meta, batches) if meta.id == id && !batches.is_empty() => Some(batches),
                        _ => None,
                    })
                })
                .flatten()
            {
                held.push(batch.clone());
            } else {
                self.emit(Update::Session(batch.clone()));
            }
        }
        if failed {
            return;
        }
        if batch.changes.iter().any(|change| matches!(change, syntra_core::session::Change::Status(_))) {
            self.save_context(id);
        }
        self.storage.published.insert(id, batch.through);
        if let Some(draft_revision) = draft {
            self.commit_session(id);
            self.write(Write::Submit { batch, draft_revision });
        } else {
            self.storage.buffered += batch.weight();
            self.storage.batches.push(batch);
            self.storage.due.get_or_insert(self.now + FLUSH);
            if self.storage.buffered >= BATCH_LIMIT || self.storage.batches.len() >= 256 {
                self.commit();
            }
        }
    }

    pub(super) fn save_view(&mut self, session: SessionId, at_revision: u64, view: syntra_ui::model::ViewState) {
        if self.storage.clearing(session) || self.storage.failed_sessions.contains(&session) {
            return;
        }
        if self.storage.views.get(&session).is_some_and(|(revision, _)| *revision > at_revision) {
            return;
        }
        self.storage.views.insert(session, (at_revision, view));
        self.storage.due.get_or_insert(self.now + FLUSH);
        if self.storage.views.len() >= 64 {
            self.commit()
        }
    }

    pub(super) fn commit_session(&mut self, id: SessionId) {
        let batches: Vec<_> = self.storage.batches.extract_if(.., |b| b.session == id).collect();
        if batches.is_empty() {
            return;
        }
        self.storage.buffered -= batches.iter().map(Batch::weight).sum::<usize>();
        if self.storage.batches.is_empty() && self.storage.views.is_empty() {
            self.storage.due = None;
        }
        self.write(Write::Commit(batches));
    }

    pub(super) fn commit(&mut self) {
        self.storage.due = None;
        if !self.storage.batches.is_empty() {
            self.storage.buffered = 0;
            let batches = std::mem::take(&mut self.storage.batches);
            self.write(Write::Commit(batches));
        }
        for (session, (at_revision, view)) in std::mem::take(&mut self.storage.views) {
            self.write(Write::Save(Effect::SaveView { session, at_revision, view }));
        }
    }

    fn credit(&mut self) {
        let pause = self.storage.outstanding > CREDIT_LIMIT;
        if self.storage.paused != pause {
            self.storage.paused = pause;
            if let Err(e) = self.ports.host.send(HostCommand::StdoutCredit(!pause)) {
                self.failure(None, e);
                self.lost_all();
            }
        }
    }

    pub(super) fn write(&mut self, write: Write) {
        let mut write = match write {
            Write::Save(Effect::SavePendingDraft { session, operation, stored, fallback }) => {
                if !self.sessions.contains_key(&session) && !self.saved.contains_key(&session) {
                    return;
                }
                let draft = match self.storage.draft_changes.get_mut(&session).filter(|c| c.operation == operation) {
                    Some(change) if change.ticket.is_some() => {
                        change.waiting = Some(Box::new((stored, fallback)));
                        return;
                    }
                    Some(_) => stored,
                    None => fallback,
                };
                Write::Save(Effect::SaveDraft { session, draft })
            }
            Write::Flush if !self.storage.deleting.is_empty() || !self.storage.clearing.is_empty() || self.storage.draft_changes.values().any(|c| c.waiting.is_some()) => {
                self.storage.flush_pending = true;
                return;
            }
            other => other,
        };
        match &mut write {
            Write::Save(Effect::SaveDraft { draft, .. }) => draft.queued.clear(),
            Write::Save(Effect::SaveProject(project)) if project.archived => self.pause_matching(QueuePause::Archive, |s| s.meta.project == project.id),
            Write::Save(Effect::DeleteProject { project }) => self.pause_matching(QueuePause::Archive, |s| s.meta.project == *project),
            Write::Save(Effect::SaveSettings(settings)) => self.pause_matching(QueuePause::Settings, |s| !settings.enabled(s.meta.provider)),
            _ => {}
        }
        let record = |b: &Batch| (b.session, b.through, b.weight());
        let receipt = match &write {
            Write::Fork { parent, connection, revision, background, session } => Receipt::Fork { parent: *parent, connection: *connection, revision: *revision, background: *background, session: session.clone() },
            Write::Import { request, session, warnings, .. } => Receipt::Import(*request, session.clone(), *warnings),
            Write::History { meta, boundary, .. } => Receipt::History(meta.clone(), boundary.iter().cloned().collect()),
            Write::Commit(batches) => Receipt::Data { items: batches.iter().map(record).collect(), submit: None },
            Write::Submit { batch, .. } => Receipt::Data { items: vec![record(batch)], submit: self.sessions.get(&batch.session).and_then(|s| s.pending.as_ref()).map(|p| SubmitReceipt { message: p.submission.message.clone(), updates: vec![batch.clone()] }) },
            Write::BindExternal { session, external, facts } => Receipt::Bind(*session, external.clone(), facts.clone()),
            Write::Create(meta) => Receipt::Create(meta.id),
            Write::Reload(id) => Receipt::Reload(*id),
            Write::Save(Effect::ClearSession { session, revision, .. }) => {
                self.storage.clearing.insert(*session);
                Receipt::Clear(*session, *revision)
            }
            Write::Save(Effect::DeleteSession { session }) => {
                self.storage.deleting.insert(*session, None);
                Receipt::Delete(*session)
            }
            Write::Save(Effect::SaveDraft { session, .. }) => Receipt::Draft(*session),
            Write::Save(Effect::EditSession { session, edit: SessionEdit::Queue(edit) }) => Receipt::Queue(*session, edit.clone()),
            Write::Save(Effect::EditSession { session, edit: SessionEdit::Settings(settings) }) => {
                let meta = self.sessions.get_mut(session).map(|s| &mut s.meta).or_else(|| self.saved.get_mut(session).map(|(m, _)| m));
                let prior = meta.map(|m| std::mem::replace(&mut m.settings, settings.clone())).unwrap_or_default();
                let state = self.storage.settings.entry(*session).or_insert(SettingsWrite { pending: 0, committed: prior, committed_at: 0, latest: 0 });
                state.pending += 1;
                state.latest = self.storage.next + 1;
                Receipt::Settings(*session, settings.clone())
            }
            Write::Decision(d) if matches!(d.step, syntra_store::DecisionStep::Accepted { .. }) => {
                self.storage.awaiting_decisions.insert((d.session, d.id));
                Receipt::Decision(d.session, d.id)
            }
            Write::Checkpoint => Receipt::Checkpoint,
            Write::Save(Effect::SaveSettings(_)) => Receipt::Preferences,
            Write::Save(Effect::SaveLayout(_)) => Receipt::Layout,
            Write::Flush => Receipt::Flush,
            Write::Icon { project, original, .. } => Receipt::Icon { project: *project, removing: original.is_none() },
            Write::Save(Effect::AddWorkspace { .. }) => Receipt::Other(phrase!("Cannot save the project folder.", "Не удалось сохранить папку проекта.")),
            Write::Save(Effect::SaveProject(p)) => Receipt::Archive(p.id, p.archived),
            Write::Save(Effect::OrderProjects(ids)) => Receipt::Order(ids.clone()),
            Write::Save(Effect::PlaceChat(placement)) => Receipt::Place(*placement),
            Write::Save(Effect::DeleteProject { .. }) => Receipt::Other(phrase!("Cannot remove the project.", "Не удалось удалить проект.")),
            Write::Save(Effect::SaveView { .. }) => Receipt::Other(phrase!("Cannot save the reading position.", "Не удалось сохранить позицию чтения.")),
            Write::Reserve(id, key, _) => Receipt::Reserve(*id, key.clone()),
            Write::Quota(_) | Write::Limits(_) => Receipt::Other(phrase!("Cannot save the provider limits.", "Не удалось сохранить лимиты провайдера.")),
            Write::Facts { .. } => Receipt::Other(phrase!("Cannot save the environment details.", "Не удалось сохранить сведения о среде.")),
            _ => Receipt::Other(phrase!("Cannot save changes to history.", "Не удалось сохранить изменения в истории.")),
        };
        if let Receipt::Data { items, .. } = &receipt {
            for (_, _, bytes) in items {
                self.storage.outstanding += bytes;
            }
        }
        self.storage.next += 1;
        let ticket = self.storage.next;
        let change = match &write {
            Write::Save(Effect::EditSession { session, edit: SessionEdit::Queue(QueueEdit::Add(item)) }) => Some((*session, DraftOperation::Submit(item.message.clone()))),
            Write::Save(Effect::EditSession { session, edit: SessionEdit::Queue(QueueEdit::Take { message, .. }) }) => Some((*session, DraftOperation::Take(message.clone()))),
            Write::Submit { batch, draft_revision } if *draft_revision != 0 => self.sessions.get(&batch.session).and_then(|s| s.pending.as_ref()).map(|p| (batch.session, DraftOperation::Submit(p.submission.message.clone()))),
            _ => None,
        };
        if let Some((id, operation)) = change {
            self.storage.draft_changes.insert(id, DraftChange { operation, ticket: Some(ticket), waiting: None });
        }
        if let Write::Submit { batch, .. } = &write {
            self.storage.submitting.insert(batch.session, ticket);
        }
        let result = if self.storage.tickets.len() >= 1024 { Err(Error::Busy) } else { self.ports.store.send(ticket, write) };
        self.storage.tickets.insert(ticket, receipt);
        if let Err(e) = result {
            self.ack(Ack { ticket, result: Err(e) });
        }
        self.credit();
    }

    pub(super) fn store_lost(&mut self) {
        let tickets: Vec<_> = self.storage.tickets.keys().copied().collect();
        for ticket in tickets {
            self.ack(Ack { ticket, result: Err(Error::Closed) });
        }
    }

    pub(super) fn ack(&mut self, ack: Ack) {
        let Some(receipt) = self.storage.tickets.remove(&ack.ticket) else { return };
        if let Receipt::Reload(id) = receipt {
            self.storage.reloading.remove(&id);
            let connect = self.storage.reconnecting.remove(&id);
            match ack.result {
                Ok(updates) => {
                    for update in updates {
                        if let Update::HistoryReloaded { stored, streams, failure } = update {
                            if stored.meta.id == id && !self.storage.deleting(id) {
                                self.restore_history(stored, streams, failure, connect);
                            }
                        }
                    }
                }
                Err(error) => {
                    self.drop_reads(id);
                    self.failure(Some(id), receipt.failure(&error));
                }
            }
            return;
        }
        let success = ack.result.is_ok();
        match &receipt {
            Receipt::Archive(id, archived) if success => self.icons.archive(*id, *archived, self.now),
            Receipt::Icon { project, .. } => self.icons.written(*project, success, self.now),
            Receipt::Preferences => self.storage.failed_settings = !success,
            Receipt::Layout => self.storage.failed_layout = !success,
            Receipt::Queue(id, QueueEdit::Draft(_)) if !success => {
                if self.storage.failed_queue_drafts.len() >= 1024 {
                    self.storage.broken = true;
                } else {
                    self.storage.failed_queue_drafts.insert(*id);
                }
            }
            Receipt::Queue(id, QueueEdit::Draft(_) | QueueEdit::Finish { .. }) if success => {
                self.storage.failed_queue_drafts.remove(id);
            }
            Receipt::Draft(id) if !success => {
                if self.storage.failed_drafts.len() >= 1024 {
                    self.storage.broken = true;
                } else {
                    self.storage.failed_drafts.insert(*id);
                }
            }
            Receipt::Draft(id) | Receipt::Delete(id) if success => {
                self.storage.failed_drafts.remove(id);
                if matches!(receipt, Receipt::Delete(_)) {
                    self.storage.failed_queue_drafts.remove(id);
                }
            }
            _ => {}
        }
        let changed = match &receipt {
            Receipt::Data { items, submit: Some(_) } => items.first().map(|x| x.0),
            Receipt::Queue(id, _) => Some(*id),
            _ => None,
        };
        if let Some(session) = changed {
            if let Some(change) = self.storage.draft_changes.get_mut(&session).filter(|c| c.ticket == Some(ack.ticket)) {
                change.ticket = None;
                let waiting = change.waiting.take();
                if !success {
                    self.storage.draft_changes.remove(&session);
                }
                if let Some(waiting) = waiting {
                    let (stored, fallback) = *waiting;
                    let draft = if success { stored } else { fallback };
                    if let Some(pending) = self.storage.deleting.get_mut(&session) {
                        *pending = Some(draft);
                    } else {
                        self.write(Write::Save(Effect::SaveDraft { session, draft }));
                        self.resume_flush();
                    }
                }
            }
        }
        let mut partial = None;
        let reason = ack.result.as_ref().err().map(|error| receipt.failure(error)).unwrap_or_default();
        match ack.result {
            Ok(updates) => {
                for update in updates.into_iter().filter(|_| !matches!(receipt, Receipt::Queue(..))) {
                    match &update {
                        Update::SessionMeta(_) => continue,
                        Update::Targets(targets) => self.targets.clone_from(targets),
                        Update::Project(project) => self.icons.track(project, self.now),
                        Update::IconSaved { project, has_icon, .. } => self.icons.saved_icon(*project, *has_icon),
                        Update::ProjectDeleted(project) => self.forget_icon(*project),
                        _ => {}
                    }
                    self.emit(update);
                }
            }
            Err(Error::CommitFailures(failures)) => partial = Some(failures),
            Err(_) if matches!(receipt, Receipt::Import(..)) => {}
            Err(_) => {
                self.storage.broken |= matches!(receipt, Receipt::Delete(_));
                let session = match &receipt {
                    Receipt::Decision(id, _) => Some(*id),
                    Receipt::History(meta, _) => Some(meta.id),
                    Receipt::Fork { parent, .. } => Some(*parent),
                    Receipt::Data { items, .. } if items.len() == 1 => Some(items[0].0),
                    Receipt::Queue(id, _) | Receipt::Create(id) | Receipt::Bind(id, ..) | Receipt::Draft(id) | Receipt::Clear(id, _) | Receipt::Delete(id) => Some(*id),
                    _ => None,
                };
                self.failure(session, &reason);
            }
        }
        match receipt {
            Receipt::Reserve(id, key) => self.reserved(id, key, success),
            Receipt::Order(order) => self.emit(Update::ProjectOrderSaved { order, success }),
            Receipt::Place(placement) if !success => self.emit(Update::PlacementFailed(placement.project)),
            Receipt::Place(placement) => {
                let id = placement.session;
                if let Some(meta) = self.sessions.get_mut(&id).map(|s| &mut s.meta).or_else(|| self.saved.get_mut(&id).map(|(m, _)| m)) {
                    meta.project = placement.project;
                }
                self.emit(Update::ChatPlaced(placement));
            }
            Receipt::Decision(id, approval) => {
                self.storage.awaiting_decisions.remove(&(id, approval));
                if !success && self.sessions.get(&id).and_then(Session::connection) == Some(approval.connection) {
                    self.store_failed(id, &reason);
                }
                self.pump(approval.connection);
            }
            Receipt::Data { items, submit } => {
                for (id, through, bytes) in items {
                    self.storage.outstanding -= bytes;
                    if self.storage.submitting.get(&id) == Some(&ack.ticket) {
                        self.storage.submitting.remove(&id);
                    }
                    if !success && partial.as_ref().is_none_or(|failed| failed.contains_key(&id)) {
                        let reason = partial.as_ref().and_then(|failed| failed.get(&id)).unwrap_or(&reason);
                        if let Some(held) = &submit {
                            self.submitted(id, held.message.clone(), false);
                        }
                        self.store_failed(id, reason);
                        if let Some(held) = &submit {
                            self.publish_failed_submission(id, held);
                        }
                        continue;
                    }
                    if self.storage.published.get(&id).is_some_and(|at| *at <= through) {
                        self.storage.published.remove(&id);
                    }
                    if let Some(slot) = self.sessions.get_mut(&id) {
                        slot.state.release_saved(through);
                    }
                    if let Some(held) = &submit {
                        if let Some(pending) = self.sessions.get_mut(&id).and_then(|s| s.pending.as_mut()).filter(|p| p.submitted && p.through == through) {
                            pending.acknowledged = true;
                            self.dispatch(id);
                        }
                        self.submitted(id, held.message.clone(), true);
                        for batch in &held.updates {
                            self.emit(Update::Session(batch.clone()));
                        }
                    }
                    let mut i = 0;
                    while let Some((session, at, _)) = self.storage.reads.get(i) {
                        if *session == id && *at <= through {
                            if let Some((_, _, effect)) = self.storage.reads.remove(i) {
                                self.job(effect);
                            }
                        } else {
                            i += 1;
                        }
                    }
                }
                self.credit();
            }
            Receipt::Fork { parent, connection, revision, background, session } => self.finish_fork(parent, connection, revision, background, success.then_some(session)),
            Receipt::Import(request, session, warnings) => {
                if success {
                    self.saved.insert(session.meta.id, (session.meta.clone(), Resume { through: session.revision, next_block: session.blocks, ..Default::default() }));
                    self.emit(Update::Imported { request, session: Some(session), warnings });
                } else {
                    self.emit(Update::ImportFailed { request, message: reason });
                }
            }
            Receipt::History(meta, batches) => {
                if !success {
                    self.store_failed(meta.id, &reason);
                } else {
                    let mut updates = batches.into_iter();
                    if let Some(batch) = updates.next() {
                        self.history_bound(*meta, batch);
                        for update in updates {
                            self.emit(Update::Session(update));
                        }
                    }
                }
            }
            Receipt::Settings(session, settings) => {
                let Some(state) = self.storage.settings.get_mut(&session) else { return };
                state.pending -= 1;
                if success && ack.ticket > state.committed_at {
                    state.committed_at = ack.ticket;
                    state.committed = settings;
                }
                let success = state.committed_at == state.latest;
                let settled = (state.pending == 0).then(|| state.committed.clone());
                if let Some(settings) = &settled {
                    self.storage.settings.remove(&session);
                    if !success {
                        if let Some(meta) = self.sessions.get_mut(&session).map(|s| &mut s.meta).or_else(|| self.saved.get_mut(&session).map(|(m, _)| m)) {
                            meta.settings.clone_from(settings);
                        }
                    }
                }
                self.emit(Update::SettingsSaved { session, settled, success });
            }
            Receipt::Queue(id, edit) => self.queue_saved(id, edit, success),
            Receipt::Bind(id, external, facts) => {
                if !success {
                    self.store_failed(id, &reason);
                    return;
                }
                if let Some((meta, _)) = self.saved.get_mut(&id) {
                    meta.bind_external(external);
                    meta.facts = Some(Arc::new(facts));
                    return;
                }
                if let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.binding.as_ref() == Some(&external) || (!s.bound && s.binding.is_none())) {
                    slot.meta.bind_external(external.clone());
                    slot.meta.facts = Some(Arc::new(facts));
                    slot.binding = None;
                    slot.bound = true;
                    let conn = slot.connection();
                    if conn.is_none() || slot.meta.provider == ProviderKind::Codex {
                        slot.open = super::connections::reopen(&slot.meta, &external);
                    }
                    let meta = slot.meta.clone();
                    if meta.history.account.is_some() {
                        self.save_history(id);
                    } else {
                        self.emit(Update::SessionMeta(meta));
                    }
                    if let Some(conn) = conn {
                        self.launch(conn);
                    }
                    self.dispatch(id);
                    self.drive_queue(id);
                }
            }
            Receipt::Create(id) if self.reviews.contains_key(&id) => self.review_saved(id, success),
            Receipt::Create(id) if !success => self.store_failed(id, &reason),
            Receipt::Clear(session, previous) => {
                self.storage.clearing.remove(&session);
                let revision = success.then(|| previous.saturating_add(1));
                if let Some(through) = revision {
                    self.forget_history(session);
                    self.queues.remove(&session);
                    self.storage.reads.retain(|(id, _, _)| *id != session);
                    self.storage.views.remove(&session);
                    self.storage.published.remove(&session);
                    if let Some((meta, resume)) = self.saved.get_mut(&session) {
                        meta.clear_context();
                        *resume = Resume { through, ..Default::default() };
                    }
                }
                self.emit(Update::ClearResult { session, revision, released: true });
                self.resume_flush();
            }
            Receipt::Delete(session) => {
                let pending = self.storage.deleting.remove(&session).flatten();
                if success {
                    self.storage.failed_sessions.remove(&session);
                    self.forget_jobs(session);
                    self.parked.remove(&session);
                    self.saved.remove(&session);
                    self.queues.remove(&session);
                    self.storage.draft_changes.remove(&session);
                } else if let Some(draft) = pending {
                    self.write(Write::Save(Effect::SaveDraft { session, draft }));
                }
                self.emit(Update::DeleteResult { session, deleted: success });
                self.resume_flush();
            }
            Receipt::Checkpoint => {
                use syntra_core::update::Failure;
                let busy = !self.storage.awaiting_decisions.is_empty()
                    || !self.auth.is_empty()
                    || !self.sides.is_empty()
                    || !self.reviews.is_empty()
                    || self.pool.blocks_restart()
                    || !self.storage.deleting.is_empty()
                    || !self.storage.clearing.is_empty()
                    || !self.storage.submitting.is_empty()
                    || self.sessions.values().any(|session| {
                        let status = session.state.status();
                        session.meta.provider == ProviderKind::Qwen
                            && (session.binding.is_some() || session.unconfirmed.is_some() || status.link == Link::Connecting || status.async_questions.is_some() || status.compacting || self.queues.get(&session.meta.id).is_some_and(|q| q.blocks_restart()))
                            || session.pending.is_some()
                            || session.waiting.is_some()
                            || session.resuming.is_some()
                            || session.replacing
                            || status.turn.is_some()
                            || session.state.workers().active() != Default::default()
                            || !status.approvals.is_empty()
                    });
                let result = if !success || !self.storage.saved() {
                    Err(Failure::Save)
                } else if busy {
                    Err(Failure::Busy)
                } else {
                    Ok(())
                };
                self.emit(Update::RestartChecked(result));
            }
            Receipt::Flush => {
                self.storage.done = true;
                self.report.store_flushed = success && !self.storage.broken && self.storage.failed_sessions.is_empty() && self.storage.failed_drafts.is_empty() && self.storage.failed_queue_drafts.is_empty();
                self.report.workspace_saved = success && self.storage.saved();
            }
            _ => {}
        }
    }

    fn resume_flush(&mut self) {
        if std::mem::take(&mut self.storage.flush_pending) {
            self.write(Write::Flush);
        }
    }

    fn publish_failed_submission(&mut self, id: SessionId, held: &SubmitReceipt) {
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        let Some(first) = held.updates.first() else { return };
        let batch = slot.state.take_batch();
        let Some(last) = batch.as_ref().or_else(|| held.updates.last()) else { return };
        let mut changes = Vec::new();
        for change in held.updates.iter().chain(batch.as_ref()).flat_map(|b| b.changes.iter()) {
            if !matches!(change, syntra_core::session::Change::Block { .. }) {
                changes.push(change.clone());
            }
        }
        slot.published = last.through;
        self.emit(Update::Session(Batch { session: id, from: first.from, through: last.through, changes: Arc::new(changes) }));
    }

    pub(super) fn reload_failed(&mut self, id: SessionId, reconnect: bool) -> bool {
        if !self.storage.failed_sessions.contains(&id) {
            return false;
        }
        if reconnect {
            self.storage.reconnecting.insert(id);
        }
        if self.storage.reloading.insert(id) {
            self.forget_history(id);
            self.write(Write::Reload(id));
        }
        true
    }

    fn restore_history(&mut self, mut stored: Box<syntra_ui::effect::StoredSession>, streams: Vec<(NativeId, u32)>, failure: Option<syntra_core::failure::FailureKind>, connect: bool) {
        let id = stored.meta.id;
        let previous = self.sessions.remove(&id);
        let enforce_sandbox = previous.as_ref().is_some_and(|s| s.enforce_sandbox);
        let resume_materialized = stored.meta.history.deferred_creation && previous.is_some_and(|s| s.bound && s.meta.provider == stored.meta.provider && s.meta.external_id == stored.meta.external_id && !s.meta.history.deferred_creation);
        if resume_materialized {
            Arc::make_mut(&mut stored.meta.history).deferred_creation = false;
        }
        self.storage.failed_sessions.remove(&id);
        let resume = Resume { failure, last_outcome: None, through: stored.revision, next_block: stored.blocks, workers: stored.workers.clone(), streams };
        self.saved.insert(id, (stored.meta.clone(), resume));
        self.open(stored.meta.clone(), Open::New { wanted: NativeId::unique() });
        if let Some(slot) = self.sessions.get_mut(&id) {
            slot.enforce_sandbox = enforce_sandbox;
        }
        let mut queue = queue::Queue::restored(std::mem::take(&mut stored.draft.queued));
        queue.hold = stored.draft.queued_edit.as_ref().map(|d| d.message.clone());
        self.queues.insert(id, queue);
        self.emit(Update::HistoryReloaded { stored, streams: Vec::new(), failure });
        if resume_materialized {
            self.save_history(id);
        }
        self.show_queue(id);
        let mut i = 0;
        while i < self.storage.reads.len() {
            if self.storage.reads[i].0 == id {
                if let Some((_, _, effect)) = self.storage.reads.remove(i) {
                    self.job(effect);
                }
            } else {
                i += 1;
            }
        }
        self.failure(
            None,
            phrase!("Reopened the saved chat. Unsaved history changes were discarded. Check the last turn before resending.", "Загружена сохранённая версия чата. Несохранённые изменения истории потеряны. Проверьте последний ход перед повторной отправкой."),
        );
        if connect {
            self.reconnect(id);
        }
    }

    fn drop_reads(&mut self, id: SessionId) {
        let failed: Vec<_> = self.storage.reads.iter().filter(|(session, ..)| *session == id).filter_map(|(_, _, effect)| work::read_failure(effect)).collect();
        self.storage.reads.retain(|(session, ..)| *session != id);
        for update in failed {
            self.emit(update);
        }
    }

    fn store_failed(&mut self, id: SessionId, reason: &str) {
        if !self.storage.failed_sessions.insert(id) {
            return;
        }
        self.failure(Some(id), format!("{} {}", reason, phrase!("Reopening will restore the saved version and discard unsaved history changes.", "При повторном открытии восстановится сохранённая версия. Несохранённые изменения истории будут потеряны.")));
        self.emit(Update::HistoryFailed(id));
        self.abort_resume(id);
        self.storage.batches.retain(|b| b.session != id);
        self.storage.buffered = self.storage.batches.iter().map(Batch::weight).sum();
        self.storage.views.remove(&id);
        self.drop_reads(id);
        self.storage.published.remove(&id);
        if let Some(slot) = self.sessions.get_mut(&id) {
            slot.failed = true;
            slot.binding = None;
            slot.restarting = None;
            self.disconnect(id, DisconnectReason::ProtocolError, self.local(reason));
        }
    }

    pub(super) fn after_commit(&mut self, id: SessionId, effect: Effect) {
        if self.storage.reloading.contains(&id) && self.storage.reads.len() < 256 {
            self.storage.reads.push_back((id, u64::MAX, effect));
            return;
        }
        if self.storage.failed_sessions.contains(&id) {
            if let Some(update) = work::read_failure(&effect) {
                self.emit(update);
            }
            self.failure(Some(id), phrase!("History requests are paused after a save failure. Copy your draft and reopen the chat.", "После сбоя записи чтение истории приостановлено. Скопируйте черновик и заново откройте чат."));
            return;
        }
        self.pool.supersede(&effect);
        match &effect {
            Effect::CopyRange { .. } => self.storage.reads.retain(|(_, _, e)| !matches!(e, Effect::CopyRange { .. })),
            Effect::FindInSession { .. } => self.storage.reads.retain(|(session, _, e)| *session != id || !matches!(e, Effect::FindInSession { .. })),
            _ => {}
        }
        if let Some(&through) = self.storage.published.get(&id) {
            if self.storage.reads.len() >= 256 {
                if let Some(update) = work::read_failure(&effect) {
                    self.emit(update);
                }
                self.failure(Some(id), syntra_store::Error::Busy);
                return;
            }
            self.storage.reads.push_back((id, through, effect));
            self.commit();
            return;
        }
        self.job(effect);
    }

    pub(super) fn bind(&mut self, id: SessionId, external: NativeId) {
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        if slot.bound || slot.binding.is_some() {
            return;
        }
        let Some(facts) = self.facts.get(&slot.meta.root.target).cloned() else { return };
        slot.binding = Some(external.clone());
        self.write(Write::BindExternal { session: id, external, facts });
    }
}
