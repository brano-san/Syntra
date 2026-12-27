use super::*;
use syntra_core::records::{Draft, SessionHistory, MAX_QUEUE_TEXT};
use syntra_ui::effect::{ForkRequest, StoredSession};

pub(super) fn idle(s: &Session) -> bool {
    !s.failed && !s.replacing && s.pending.is_none() && s.waiting.is_none() && s.binding.is_none() && s.resuming.is_none() && s.state.status().turn.is_none() && s.state.status().approvals.is_empty()
}

impl Engine {
    pub(super) fn restart_claude(&mut self, id: SessionId, connection: ConnectionId, enforce: Option<bool>) {
        let Some(slot) = self.sessions.get(&id).filter(|s| s.connection() == Some(connection)) else {
            self.reject(id, None, RejectReason::StaleConnection);
            return;
        };
        if slot.meta.provider != ProviderKind::Claude
            || !self.settings.enabled(ProviderKind::Claude)
            || slot.meta.history.issue.is_some()
            || slot.meta.archived
            || !slot.bound
            || slot.meta.settings.awaiting_catalog
            || slot.state.status().link != Link::Ready
            || !idle(slot)
            || self.queues.contains_key(&id)
            || slot.state.workers().active() != Default::default()
        {
            self.reject(id, None, RejectReason::Busy);
            return;
        }
        if let Some(value) = enforce {
            if let Some(s) = self.sessions.get_mut(&id) {
                s.enforce_sandbox = value;
            }
        }
        self.disconnect(id, DisconnectReason::Requested, String::new());
        self.reconnect(id);
    }

    fn fork_parent(&self, parent: SessionId, connection: Option<ConnectionId>, source: &NativeId) -> Option<(&SessionMeta, u32)> {
        let (meta, blocks) = if let Some(slot) = self.sessions.get(&parent) {
            let status = slot.state.status();
            if slot.connection() != connection || !idle(slot) || connection.is_some() && (status.link != Link::Ready || !status.ready.as_ref().is_some_and(|r| r.capabilities.fork && &r.external_id == source)) {
                return None;
            }
            (&slot.meta, slot.state.transcript().len() as u32)
        } else {
            let (meta, resume) = self.saved.get(&parent).filter(|_| connection.is_none())?;
            (meta, resume.next_block)
        };
        (meta.external_id.as_ref() == Some(source) && !meta.archived && meta.history.issue.is_none() && !meta.settings.awaiting_catalog && self.settings.enabled(meta.provider) && !self.queues.contains_key(&parent) && !self.storage.deleting(parent))
            .then_some((meta, blocks))
    }

    pub(super) fn fork_session(&mut self, request: ForkRequest) {
        let ForkRequest { parent, connection, revision, source, settings, name, prompt, background } = request;
        let Some((original, blocks)) = self.fork_parent(parent, connection, &source).filter(|(m, _)| {
            m.settings == settings
                && (m.provider == ProviderKind::Claude || name.is_empty() && prompt.is_empty() && !background)
                && name.chars().count() <= 160
                && !name.contains(char::is_control)
                && prompt.len() <= MAX_QUEUE_TEXT
                && !prompt.contains(['\0', '\u{1e}', '\u{1f}'])
                && !prompt.trim_start().starts_with('/')
        }) else {
            self.finish_fork(parent, connection, revision, background, None);
            self.failure(Some(parent), syntra_core::phrase!("Source chat changed or is busy", "Исходный чат изменился или занят"));
            return;
        };
        let title = if !name.is_empty() {
            name
        } else {
            let label = if background { syntra_core::phrase!("Background", "В фоне") } else { syntra_core::phrase!("Fork", "Ветка") };
            let detail = if prompt.is_empty() { original.title.as_str() } else { prompt.lines().next().unwrap_or_default() };
            format!("{} · {}", self.local(label), detail.chars().take(80).collect::<String>())
        };
        let meta = SessionMeta {
            id: SessionId::fresh(),
            external_id: None,
            history: Arc::new(SessionHistory { forked_from: Some(source), account: original.history.account, ..Default::default() }),
            pinned: false,
            title,
            titled_by_user: true,
            created_ms: self.ms,
            active_ms: self.ms,
            ..original.clone()
        };
        let draft = Draft { revision: 1, cursor: prompt.len(), text: prompt, ..Default::default() };
        let session = Box::new(StoredSession { meta, revision: 0, blocks, workers: Default::default(), draft, view: Default::default() });
        self.publish_one(parent);
        self.commit();
        self.write(Write::Fork { parent, connection, revision, background, session });
    }

    pub(super) fn finish_fork(&mut self, parent: SessionId, connection: Option<ConnectionId>, revision: u64, background: bool, created: Option<Box<StoredSession>>) {
        let Some(session) = created else {
            self.emit(Update::Forked { parent, revision, created: None, background, prompt: None });
            return;
        };
        let Some(source) = session.meta.history.forked_from.clone() else { return };
        let id = session.meta.id;
        let valid = self.closing.is_none() && self.fork_parent(parent, connection, &source).is_some_and(|(m, blocks)| m.settings == session.meta.settings && blocks == session.blocks);
        let resume = Resume { next_block: session.blocks, ..Default::default() };
        let mut child = Session::new(session.meta.clone(), Open::Fork { source }, resume, self.now);
        child.enforce_sandbox = self.sessions.get(&parent).is_some_and(|s| s.enforce_sandbox);
        self.sessions.insert(id, child);
        let prompt = (valid && !session.draft.text.is_empty())
            .then(|| Box::new(Submission { session: id, message: NativeId::unique(), draft_revision: session.draft.revision, text: session.draft.text.as_str().into(), attachments: vec![], settings: session.meta.settings.clone(), steer: None }));
        self.emit(Update::Forked { parent, revision, created: Some(session), background, prompt: prompt.clone() });
        if !valid {
            self.failure(Some(id), syntra_core::phrase!("Source chat changed. The copy is saved but disconnected.", "Исходный чат изменился. Копия сохранена без подключения."));
        } else if let Some(prompt) = prompt {
            self.direct_submit(*prompt, None);
        } else {
            self.reconnect(id);
        }
    }
}
