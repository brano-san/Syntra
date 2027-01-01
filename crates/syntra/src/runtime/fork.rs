use super::*;
use syntra_core::records::{Draft, SessionHistory, MAX_QUEUE_TEXT};
use syntra_ui::effect::{ForkRequest, StoredSession};

pub(super) fn opening(meta: &SessionMeta, source: NativeId) -> Open {
    match meta.history.branch.as_ref() {
        Some(point) if !point.native => Open::New { wanted: NativeId::unique() },
        Some(point) => Open::Fork { source, last_turn: Some(point.turn.clone()) },
        None => Open::Fork { source, last_turn: None },
    }
}

pub(super) fn idle(s: &Session) -> bool {
    settled(s) && s.waiting.is_none() && s.state.status().turn.is_none()
}

pub(super) fn can_clear_active(s: &Session) -> bool {
    settled(s) && s.waiting.as_ref().is_none_or(|key| s.meta.provider == ProviderKind::Claude && s.state.transcript().is_sent_prompt(key))
}

fn settled(s: &Session) -> bool {
    !s.failed && s.restarting.is_none() && !s.replacing && s.pending.is_none() && s.binding.is_none() && s.resuming.is_none() && s.state.status().approvals.is_empty()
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
        self.replace_wait(id);
        if let Some(value) = enforce {
            if let Some(s) = self.sessions.get_mut(&id) {
                s.enforce_sandbox = value;
            }
        }
        if let Some(s) = self.sessions.get_mut(&id) {
            s.restarting = Some((connection, self.now + GRACE + Duration::from_secs(2)));
        }
        self.disconnect(id, DisconnectReason::Requested, String::new());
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
        let ForkRequest { parent, connection, revision, source, settings, name, prompt, background, branch } = request;
        if let Some(point) = branch {
            let original = if let Some(s) = self.sessions.get(&parent) {
                (s.connection() == connection && !s.failed && s.restarting.is_none() && !s.replacing && (!point.native || s.state.status().ready.as_ref().is_some_and(|r| r.capabilities.fork_at_turn && r.external_id == source)))
                    .then_some((&s.meta, s.state.transcript().len() as u32))
            } else {
                self.saved.get(&parent).filter(|_| connection.is_none() && !point.native).map(|(m, r)| (m, r.next_block))
            };
            let Some((original, _)) = original.filter(|(m, len)| {
                point.parent == parent
                    && (m.provider != ProviderKind::Qwen
                        || prompt.is_empty()
                        || !point.native && point.through > 0
                        || m.history.qwen_native && !self.queues.contains_key(&parent) && self.sessions.get(&parent).is_some_and(|s| idle(s) && s.state.status().link == Link::Ready && s.unconfirmed.is_none() && s.state.workers().active() == Default::default()))
                    && point.through <= *len
                    && (point.messages > 0 || m.provider == ProviderKind::Qwen && m.history.qwen_native && point.through == 0 && !point.native && connection.is_some() && !prompt.is_empty())
                    && point.messages <= point.through
                    && m.external_id.as_ref() == Some(&source)
                    && m.settings == settings
                    && !m.archived
                    && m.history.issue.is_none()
                    && self.settings.enabled(m.provider)
                    && !self.storage.deleting(parent)
                    && !background
                    && name.is_empty()
                    && (!point.native || (m.provider == ProviderKind::Qwen || (m.provider == ProviderKind::Codex || m.provider.is_opencode()) && prompt.is_empty()) && connection.is_some())
                    && prompt.len() <= 64 << 10
                    && !prompt.contains(['\0', '\u{1e}', '\u{1f}'])
                    && !prompt.trim_start().starts_with('/')
            }) else {
                self.finish_fork(parent, connection, revision, background, None);
                self.failure(Some(parent), syntra_core::phrase!("The source chat changed.", "Исходный чат изменился."));
                return;
            };
            let mut settings = settings;
            if matches!(settings.permissions, syntra_core::command::PermissionMode::Full | syntra_core::command::PermissionMode::Auto | syntra_core::command::PermissionMode::AcceptEdits) {
                settings.permissions = syntra_core::command::PermissionMode::Ask;
            }
            let blocks = point.messages;
            let meta = SessionMeta {
                id: SessionId::fresh(),
                settings,
                external_id: None,
                pinned: false,
                titled_by_user: true,
                title: format!("{} · {}", self.local(syntra_core::phrase!("Fork", "Ветка")), original.title.chars().take(80).collect::<String>()),
                created_ms: self.ms,
                active_ms: self.ms,
                history: Arc::new(SessionHistory { login: original.history.login, forked_from: Some(source), branch: Some(point), account: original.history.account, ..Default::default() }),
                ..original.clone()
            };
            self.store_fork((parent, connection, revision), background, meta, blocks, prompt);
            return;
        }
        if self.pool.capturing_session(parent) {
            self.finish_fork(parent, connection, revision, background, None);
            self.failure(Some(parent), syntra_core::phrase!("Images are still being saved. Try creating the fork again shortly.", "Изображения ещё сохраняются. Повторите создание ветки чуть позже."));
            return;
        }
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
            history: Arc::new(SessionHistory { login: original.history.login, forked_from: Some(source), account: original.history.account, ..Default::default() }),
            pinned: false,
            title,
            titled_by_user: true,
            created_ms: self.ms,
            active_ms: self.ms,
            ..original.clone()
        };
        self.store_fork((parent, connection, revision), background, meta, blocks, prompt);
    }

    fn store_fork(&mut self, source: (SessionId, Option<ConnectionId>, u64), background: bool, meta: SessionMeta, blocks: u32, prompt: String) {
        let (parent, connection, revision) = source;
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
        let mut child = Session::new(session.meta.clone(), opening(&session.meta, source), resume, self.now);
        child.enforce_sandbox = self.sessions.get(&parent).is_some_and(|s| s.enforce_sandbox);
        self.sessions.insert(id, child);
        if session.meta.history.branch.is_some() {
            self.emit(Update::Forked { parent, revision, created: Some(session), background: false, prompt: None });
            return;
        }
        let prompt = (valid && !session.draft.text.is_empty())
            .then(|| Box::new(Submission { answers: None, session: id, message: NativeId::unique(), draft_revision: session.draft.revision, text: session.draft.text.as_str().into(), attachments: vec![], settings: session.meta.settings.clone(), steer: None }));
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
