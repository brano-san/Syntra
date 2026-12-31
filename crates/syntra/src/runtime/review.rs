use super::*;
use syntra_core::command::{CodexOperation, PermissionMode};
use syntra_core::quota::QuotaProfile;
use syntra_core::records::{ReviewOrigin, SessionHistory};

const MAX_PENDING: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(60);
const UNCONFIRMED: &str = syntra_core::phrase!("Codex did not confirm the separate review. Check the thread before retrying.", "Codex не подтвердил отдельную проверку. Перед повтором проверьте чат.");

enum Phase {
    Opening,
    Saving(Box<SessionReady>),
    Sent,
}

pub(super) struct Review {
    parent: SessionId,
    connection: ConnectionId,
    request: u64,
    args: String,
    profile: QuotaProfile,
    meta: SessionMeta,
    phase: Phase,
    cancelled: bool,
    pub deadline: Option<Instant>,
}

impl Review {
    pub(super) fn uses_profile(&self, scope: &QuotaScope) -> bool {
        self.meta.quota_scope() == *scope
    }

    fn expired(&self, engine: &Engine) -> bool {
        self.deadline.is_some_and(|d| d <= engine.now || !self.valid(engine))
    }

    fn valid(&self, engine: &Engine) -> bool {
        let Some(p) = engine.processes.get(&self.connection) else { return false };
        engine.closing.is_none()
            && engine.settings.enabled(ProviderKind::Codex)
            && !engine.signing_in(&p.scope)
            && p.scope.provider == ProviderKind::Codex
            && p.scope.target == self.meta.root.target
            && !p.signed_out
            && engine.quota.profile(&p.scope) == self.profile
            && p.adapter.account_tag() == self.meta.history.account
            && engine.facts.get(&self.meta.root.target).is_some_and(|facts| self.meta.root.target.accepts(self.meta.facts.as_deref(), facts).is_ok())
    }
}

impl Engine {
    pub(super) fn separate_review(&mut self, (parent, connection, request): (SessionId, ConnectionId, u64), source: NativeId, profile: QuotaProfile, args: String) {
        if self.reviews.values().any(|r| r.parent == parent && r.connection == connection && r.request == request) {
            return;
        }
        let Some(s) = self.sessions.get(&parent).filter(|s| {
            let status = s.state.status();
            s.connection() == Some(connection)
                && !self.signing_in(&s.scope())
                && s.meta.provider == ProviderKind::Codex
                && args.len() <= 4096
                && syntra_core::command::review_target(&args)
                && status.link == Link::Ready
                && status.ready.as_ref().is_some_and(|r| r.capabilities.separate_review && r.external_id == source)
                && s.meta.external_id.as_ref() == Some(&source)
                && s.bound
                && !s.meta.archived
                && !s.meta.settings.awaiting_catalog
                && s.meta.history.issue.is_none()
                && super::fork::idle(s)
                && !self.queues.contains_key(&parent)
                && !self.storage.deleting(parent)
                && request > s.last_review
                && self.reviews.len() < MAX_PENDING
                && !self.reviews.values().any(|r| r.parent == parent)
        }) else {
            self.emit(Update::CommandResult { session: parent, connection, request, rows: None });
            return;
        };
        let id = SessionId::fresh();
        let label = self.local(syntra_core::phrase!("Review", "Проверка"));
        let mut meta = SessionMeta {
            id,
            external_id: None,
            history: Arc::new(SessionHistory { login: s.meta.history.login, review: Some(ReviewOrigin { parent, thread: source }), account: s.meta.history.account, ..Default::default() }),
            pinned: false,
            title: format!("{label} · {}", s.meta.title.chars().take(80).collect::<String>()),
            titled_by_user: true,
            created_ms: self.ms,
            active_ms: self.ms,
            ..s.meta.clone()
        };
        meta.settings.permissions = PermissionMode::ReadOnly;
        meta.settings.fast = false;
        meta.settings.effort = None;
        let spec = SessionSpec { cwd: meta.root.clone(), settings: meta.settings.clone(), open: Open::New { wanted: NativeId::unique() } };
        let review = Review { parent, connection, request, args, profile, meta, phase: Phase::Opening, cancelled: false, deadline: Some(self.now + TIMEOUT) };
        if !review.valid(self) {
            self.emit(Update::CommandResult { session: parent, connection, request, rows: None });
            return;
        }
        if let Some(slot) = self.sessions.get_mut(&parent) {
            slot.last_review = request;
        }
        self.reviews.insert(id, review);
        if let Some(p) = self.processes.get_mut(&connection) {
            p.members.insert(id);
        }
        self.call(connection, |a, out| a.attach(id, spec, out));
    }

    pub(super) fn review_event(&mut self, conn: ConnectionId, routed: &syntra_providers::Routed) -> bool {
        let id = routed.session;
        let Some(review) = self.reviews.get(&id) else { return false };
        if review.connection != conn {
            return true;
        }
        if matches!(review.phase, Phase::Sent) {
            if let AgentEvent::CommandResult { request, rows } = &routed.event {
                if *request == review.request && routed.scope == Scope::Foreground {
                    self.finish_review(id, rows.is_some() && review.valid(self));
                    return true;
                }
            }
            return false;
        }
        match &routed.event {
            AgentEvent::Ready(ready) if routed.scope == Scope::Foreground && matches!(review.phase, Phase::Opening) => {
                let key = &ready.external_id;
                let scope = QuotaScope { login: review.meta.history.login, provider: ProviderKind::Codex, target: review.meta.root.target.clone() };
                if !review.valid(self)
                    || !ready.capabilities.separate_review
                    || ready.settings.permissions != PermissionMode::ReadOnly
                    || ready.settings.fast
                    || ready.cwd != review.meta.root.path.as_ref()
                    || key.as_str().is_empty()
                    || review.meta.history.review.as_ref().is_none_or(|link| link.thread == *key)
                    || self.duplicate(&scope, id, key)
                    || self.reviews.values().any(|r| r.connection == conn && r.meta.external_id.as_ref() == Some(key))
                {
                    self.abort_review(id);
                    return true;
                }
                if let Some(r) = self.reviews.get_mut(&id) {
                    r.meta.external_id = Some(key.clone());
                    r.phase = Phase::Saving(Box::new(ready.clone()));
                    r.deadline = None;
                    let meta = r.meta.clone();
                    self.write(Write::Create(meta));
                }
            }
            AgentEvent::EffectiveModel(_) | AgentEvent::CommandsListed { .. } => {}
            _ => self.abort_review(id),
        }
        true
    }

    pub(super) fn review_saved(&mut self, id: SessionId, success: bool) {
        if !success {
            self.finish_review(id, false);
            return;
        }
        let Some(r) = self.reviews.get(&id) else { return };
        let valid = !r.cancelled && r.valid(self);
        let Some(r) = self.reviews.get_mut(&id) else { return };
        let Phase::Saving(ready) = std::mem::replace(&mut r.phase, Phase::Sent) else { return };
        let (connection, parent, request, args) = (r.connection, r.parent, r.request, std::mem::take(&mut r.args));
        r.deadline = Some(self.now + TIMEOUT);
        let meta = r.meta.clone();
        let mut slot = Session::new(meta.clone(), Open::Resume(ready.external_id.clone()), Resume::default(), self.now);
        if valid {
            slot.state.connecting(connection);
            slot.state.apply(SessionEvent { session: id, connection, at_ms: self.ms, scope: Scope::Foreground, event: AgentEvent::Ready(*ready) });
        }
        self.sessions.insert(id, slot);
        self.emit(Update::ReviewCreated { parent, connection, request, meta: Box::new(meta) });
        if !valid {
            self.finish_review(id, false);
            return;
        }
        self.command(CommandEnvelope { session: id, connection, command: AgentCommand::Codex { request, op: CodexOperation::Review, args } });
    }

    fn finish_review(&mut self, id: SessionId, success: bool) {
        let Some(r) = self.reviews.remove(&id) else { return };
        if !success {
            if let Some(slot) = self.sessions.get_mut(&id) {
                slot.state.note(self.ms, UNCONFIRMED);
            } else if let Some(slot) = self.sessions.get_mut(&r.parent) {
                slot.state.note(self.ms, UNCONFIRMED);
            }
            if self.sessions.get(&id).and_then(Session::connection).is_none() {
                self.detach_member(id, r.connection, DisconnectReason::Requested);
            }
        }
        let rows = success.then(|| vec![syntra_core::phrase!("Review started in a separate chat", "Проверка началась в отдельном чате").into()]);
        self.emit(Update::CommandResult { session: r.parent, connection: r.connection, request: r.request, rows });
    }

    pub(super) fn abort_review(&mut self, id: SessionId) {
        let Some(r) = self.reviews.get_mut(&id) else { return };
        if matches!(r.phase, Phase::Saving(_)) {
            r.cancelled = true;
        } else {
            self.finish_review(id, false);
        }
    }

    pub(super) fn discard_stale_review(&mut self, conn: ConnectionId) -> bool {
        let Some(p) = self.processes.get(&conn).filter(|p| p.writing.is_none()) else { return false };
        let Some(id) = p.urgent.front().or_else(|| p.normal.front()).and_then(|line| line.session) else { return false };
        if !self.reviews.get(&id).is_some_and(|r| r.expired(self)) {
            return false;
        }
        self.expire_review(id);
        true
    }

    fn expire_review(&mut self, id: SessionId) {
        if self.sessions.contains_key(&id) {
            self.disconnect(id, DisconnectReason::ProtocolError, self.local(UNCONFIRMED));
        } else {
            self.abort_review(id);
        }
    }

    pub(super) fn expire_reviews(&mut self) {
        let expired: Vec<_> = self.reviews.iter().filter(|(_, r)| r.expired(self)).map(|(id, _)| *id).collect();
        for id in expired {
            self.expire_review(id);
        }
    }
}
