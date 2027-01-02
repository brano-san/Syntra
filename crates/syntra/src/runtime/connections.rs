use super::*;
use syntra_core::phrase;
use syntra_host::proto::{Cleanup, HostErrorKind, MAX_CHUNK};

const PREPARE: Duration = Duration::from_secs(30);
const PROBE: Duration = Duration::from_secs(20);
const PROBE_LIMIT: Duration = Duration::from_secs(50);
const CONNECT: Duration = Duration::from_secs(25);
const IDLE: Duration = Duration::from_secs(600);
const KEEP: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartMode {
    Normal,
    Prepare,
    Check,
    Recheck,
}

pub(super) struct Host {
    pub generation: ConnectionId,
    pub ready: bool,
    connecting_until: Instant,
}

pub(super) struct Process {
    pub opencode_path: Option<String>,
    pub control: Option<(u64, Option<syntra_core::opencode::Control>)>,
    pub opencode_import: Option<(u64, Box<Effect>, bool)>,
    pub scope: QuotaScope,
    pub adapter: Box<dyn Adapter>,
    pub members: HashSet<SessionId>,
    pub launched: bool,
    refresh_path: bool,
    pub executable: Option<String>,
    pub setup: ProviderSetup,
    pub signed_out: bool,
    pub agy_account: Option<u64>,
    pub agy_changed: bool,
    pub agy_job: Option<u64>,
    pub agy_override: Option<String>,
    pub urgent: VecDeque<Line>,
    pub normal: VecDeque<Line>,
    pub bytes: usize,
    pub writing: Option<(Option<SessionId>, Option<NativeId>, Option<ids::ApprovalId>)>,
    pub deferred: VecDeque<SessionId>,
    pub samples: VecDeque<(Option<ConnectionId>, Vec<u8>)>,
    idle_since: Option<Instant>,
    pub account_until: Option<Instant>,
    prepared_until: Option<Instant>,
    pub probe_since: Instant,
    pub probe_until: Option<Instant>,
    pub initialized: bool,
    pub catalog_owner: bool,
    pub probe_authenticated: bool,
    pub(super) retired: bool,
}

#[derive(Default)]
struct PendingWrites {
    queued: HashSet<(SessionId, NativeId)>,
    in_flight: Option<SessionId>,
}

impl Process {
    pub(super) fn account_tag(&self) -> Option<u64> {
        self.agy_account.or_else(|| self.adapter.account_tag())
    }

    pub(super) fn account_error(&self, expected: Option<u64>) -> Option<DisconnectReason> {
        if self.signed_out {
            return Some(DisconnectReason::SignedOut);
        }
        if self.agy_changed {
            return Some(DisconnectReason::AccountMismatch);
        }
        let expected = expected?;
        match self.account_tag() {
            Some(current) if expected == current || self.adapter.legacy_account_tag() == Some(expected) => None,
            Some(_) => Some(DisconnectReason::AccountMismatch),
            None => Some(DisconnectReason::HistoryUnverified),
        }
    }

    pub(super) fn agy_refusal(&self) -> Option<DisconnectReason> {
        self.account_error(None).filter(|_| self.scope.provider == ProviderKind::Antigravity)
    }

    pub(super) fn setup_status(&self) -> ProviderSetup {
        if self.signed_out {
            let command = match self.scope.provider {
                ProviderKind::ZCode => String::new(),
                ProviderKind::Antigravity => "agy login".into(),
                ProviderKind::Kimi => "kimi login".into(),
                ProviderKind::Acp(a) => a.login_command(),
                ProviderKind::Claude => "claude auth login".into(),
                ProviderKind::Codex => "codex login".into(),
            };
            let executable = self.executable.clone().unwrap_or_default();
            let version = match &self.setup {
                ProviderSetup::Ready { executable: source, version, .. } if source == &executable => version.clone(),
                _ => None,
            };
            ProviderSetup::SignedOut { executable, command, version }
        } else if self.probe_until.is_some() || !self.initialized {
            ProviderSetup::Checking
        } else {
            self.setup.clone()
        }
    }

    fn reusable(&self) -> bool {
        !self.signed_out || self.scope.provider == ProviderKind::Codex
    }

    pub(super) fn allow_probe(&mut self, until: Instant) {
        if self.probe_until.is_some() {
            self.probe_until = Some(until.clamp(self.probe_since + PROBE, self.probe_since + PROBE_LIMIT));
        }
    }

    pub(super) fn reports_usage(&self) -> bool {
        matches!(&self.setup, ProviderSetup::Ready { capabilities, .. } if capabilities.quota_read)
    }

    pub(super) fn can_refresh(&self) -> bool {
        self.reusable() && self.executable.is_some() && (self.initialized || self.scope.provider == ProviderKind::Codex)
    }

    fn pending_writes(&self) -> PendingWrites {
        let queued = self.normal.iter().chain(&self.urgent).filter_map(|line| Some((line.session?, line.message.clone()?))).collect();
        let in_flight = match &self.writing {
            Some((session, Some(_), None)) => *session,
            _ => None,
        };
        PendingWrites { queued, in_flight }
    }

    pub(super) fn next_write(&mut self) -> Option<Line> {
        let shared = |line: &Line| matches!(line, Line { session: None, message: None, approval: None, slash: None, stop: None, only_during: None, urgent: false, .. }) && line.bytes.ends_with(b"\n");
        let mut line = self.urgent.pop_front().or_else(|| self.normal.pop_front())?;
        if self.scope.provider == ProviderKind::Codex && shared(&line) {
            while let Some(next) = self.normal.pop_front_if(|next| shared(next) && line.bytes.len() + next.bytes.len() <= MAX_CHUNK) {
                line.bytes.extend(next.bytes);
            }
        }
        self.bytes -= line.bytes.len();
        Some(line)
    }
}

pub(super) fn reopen(meta: &SessionMeta, external: &NativeId) -> Open {
    if matches!(meta.provider, ProviderKind::Claude | ProviderKind::ZCode) && meta.history.deferred_creation {
        Open::New { wanted: external.clone() }
    } else {
        Open::Resume(external.clone())
    }
}

impl Engine {
    pub(super) fn duplicate(&self, scope: &QuotaScope, session: SessionId, external: &NativeId) -> bool {
        self.parked.iter().any(|id| *id != session && self.saved.get(id).is_some_and(|(m, _)| m.quota_scope() == *scope && m.external_id.as_ref() == Some(external)))
            || self.sessions.iter().any(|(id, s)| {
                *id != session
                    && s.scope() == *scope
                    && (s.meta.external_id.as_ref() == Some(external)
                        || s.binding.as_ref() == Some(external)
                        || matches!(&s.open,Open::Resume(key) if key==external)
                        || (matches!(scope.provider, ProviderKind::Claude | ProviderKind::ZCode) && matches!(&s.open,Open::New{wanted} if wanted==external)))
            })
    }

    pub(super) fn open(&mut self, mut meta: SessionMeta, mut open: Open) {
        let id = meta.id;
        if self.reload_failed(id, false) || self.sessions.contains_key(&id) {
            return;
        }
        let stored = self.saved.get(&id);
        if let Some((saved, _)) = stored {
            meta = saved.clone();
        }
        if let Some(external) = &meta.external_id {
            open = reopen(&meta, external);
        } else if let Some(source) = &meta.history.forked_from {
            open = super::fork::opening(&meta, source.clone());
        } else if stored.is_some() && matches!(open, Open::Resume(_) | Open::Fork { .. }) {
            self.failure(Some(id), self.local(syntra_core::phrase!("The conversation context changed. Reopen this chat.", "Контекст изменился. Откройте чат заново.")));
            return;
        }
        let scope = QuotaScope { login: meta.history.login, provider: meta.provider, target: meta.root.target.clone() };
        let key = match &open {
            Open::Resume(key) => Some(key),
            Open::New { wanted } if meta.provider == ProviderKind::Claude => Some(wanted),
            _ => None,
        };
        if key.is_some_and(|key| self.duplicate(&scope, id, key)) {
            self.failure(Some(id), self.local(syntra_core::phrase!("Session is already open", "Сессия уже открыта")));
            return;
        }
        self.parked.remove(&id);
        let create = stored.is_none();
        let resume = self.saved.remove(&id).map(|(_, r)| r).unwrap_or_default();
        let slot = Session::new(meta.clone(), open, resume, self.now);
        self.sessions.insert(id, slot);
        if create {
            self.write(Write::Create(meta));
        }
    }

    pub(super) fn release(&mut self, id: SessionId) {
        self.disconnect(id, DisconnectReason::Requested, String::new());
        self.publish_one(id);
        self.commit();
        self.parked.remove(&id);
        self.save_resume(id);
    }

    pub(super) fn unpark(&mut self, id: SessionId) {
        if self.parked.contains(&id) {
            if let Some((meta, _)) = self.saved.get(&id) {
                self.open(meta.clone(), Open::New { wanted: NativeId::unique() });
            }
        }
    }

    pub(super) fn save_resume(&mut self, id: SessionId) {
        if let Some(s) = self.sessions.remove(&id) {
            self.pool.cancel_spend(id);
            let resume = Resume { failure: s.state.status().failure, last_outcome: s.state.status().last_outcome.clone(), through: s.published, next_block: s.state.transcript().len() as u32, workers: s.state.workers().clone(), streams: s.streams.into_iter().collect() };
            self.saved.insert(id, (s.meta, resume));
        }
    }

    pub(super) fn reconnect(&mut self, id: SessionId) {
        if self.reload_failed(id, true) {
            return;
        }
        if self.sessions.get(&id).is_some_and(|s| s.meta.history.issue.is_some()) {
            return;
        }
        if let Some(slot) = self.sessions.get(&id) {
            if !self.settings.enabled(slot.meta.provider) || slot.meta.settings.awaiting_catalog {
                let detail = if !self.settings.enabled(slot.meta.provider) { routing::DISABLED } else { routing::CATALOG };
                self.reject_with(id, None, RejectReason::Refused, detail);
                return;
            }
            if self.reply_missing(id) {
                self.disconnect(id, DisconnectReason::Requested, String::new());
                self.reconnect(id);
                return;
            }
            if slot.connection().is_some() || slot.failed || slot.binding.is_some() || slot.restarting.is_some() {
                let detail = if slot.failed {
                    routing::SAVE_FAILED
                } else {
                    phrase!("This chat is already connected or connecting. Wait for the current connection to finish.", "Чат уже подключён или подключается. Дождитесь завершения подключения.")
                };
                self.reject_with(id, None, RejectReason::Busy, detail);
                return;
            }
            self.start(slot.scope(), Some(id));
        } else {
            self.failure(Some(id), routing::MISSING_SESSION);
        }
    }

    pub(super) fn stop_disabled(&mut self) {
        let probes: Vec<_> = self.processes.iter().filter(|(_, p)| !self.settings.enabled(p.scope.provider) && (p.probe_until.is_some() || p.prepared_until.is_some() || !p.launched)).map(|(conn, _)| *conn).collect();
        for conn in probes {
            self.stop(conn, DisconnectReason::Requested, String::new());
        }
        let unsent: Vec<_> = self.sessions.iter().filter(|(_, s)| !self.settings.enabled(s.meta.provider) && (s.pending.is_some() || s.waiting.is_some() && s.state.status().turn.is_none())).map(|(id, _)| *id).collect();
        for id in unsent {
            self.cancel_unwritten(id);
        }
    }

    pub(super) fn check_profile(&mut self, scope: QuotaScope) {
        if !self.settings.accepts_login(&scope) || !self.settings.enabled(scope.provider) || self.closing.is_some() {
            return;
        }
        if matches!(scope.provider, ProviderKind::Claude | ProviderKind::Codex) && self.processes.values().any(|p| p.scope == scope && p.can_refresh()) {
            self.refresh_cli_path(&scope);
            self.read_usage(scope, true);
        } else if !self.processes.values().any(|p| p.scope == scope && (!p.initialized || p.probe_until.is_some())) {
            self.start_process(scope, None, StartMode::Check);
        } else {
            self.refresh_cli_path(&scope);
        }
    }

    fn refresh_cli_path(&mut self, scope: &QuotaScope) {
        let Some(p) = self.processes.values_mut().find(|p| p.scope == *scope && p.catalog_owner) else { return };
        if !p.launched {
            p.refresh_path = true;
            return;
        }
        let Some(host) = self.hosts.get(&scope.target).filter(|h| h.ready) else { return };
        if let Err(e) = self.ports.host.send(HostCommand::RefreshPath { generation: host.generation, launch: p.adapter.launch() }) {
            self.failure(None, e);
        }
    }

    pub(super) fn setup(&mut self, target: Target) {
        self.setup_providers(target, true);
    }

    pub(super) fn setup_providers(&mut self, target: Target, refresh_path: bool) {
        syntra_gfx::diagnostics::event(if target.is_local() { "provider.check" } else { "wsl.provider_check" }, 0);
        for provider in ProviderKind::ALL {
            if !self.settings.enabled(provider) || !refresh_path && provider.starts_on_demand() {
                continue;
            }
            let scope = QuotaScope { login: None, provider, target: target.clone() };
            let process = self.processes.values().find(|p| p.scope == scope && p.reusable() && p.catalog_owner && (provider == ProviderKind::Codex || p.probe_until.is_some() || !p.initialized));
            if let Some(p) = process {
                let signed_out = p.signed_out;
                let setup = p.setup_status();
                if refresh_path {
                    self.refresh_cli_path(&scope);
                }
                self.emit(Update::Setup { login: scope.login, provider, target: target.clone(), setup });
                if provider == ProviderKind::Codex {
                    if let Some(conn) = self.processes.iter().find_map(|(id, p)| (p.scope == scope).then_some(*id)) {
                        self.call(conn, |a, out| a.refresh_models(out));
                    }
                }
                self.read_usage(scope, signed_out);
            } else {
                self.start_process(scope, None, if refresh_path { StartMode::Check } else { StartMode::Normal });
            }
        }
    }

    pub(super) fn connect(&mut self, target: Target) {
        if self.hosts.contains_key(&target) {
            return;
        }
        let generation = ConnectionId::fresh();
        syntra_gfx::diagnostics::event(if target.is_local() { "host.connect" } else { "wsl.connect" }, generation.0);
        self.hosts.insert(target.clone(), Host { generation, ready: false, connecting_until: self.now + CONNECT });
        self.emit(Update::Host { target: target.clone(), status: HostStatus::Connecting });
        if let Err(e) = self.ports.host.send(HostCommand::Connect { target, generation }) {
            self.lost(generation, DisconnectReason::TargetLost, e.context(phrase!("Could not connect to the project environment.", "Не удалось подключиться к среде проекта.")).to_string());
        }
    }

    pub(super) fn prepare_codex(&mut self, target: Target) {
        if self.closing.is_some() || !self.settings.enabled(ProviderKind::Codex) || !target.is_local() && !self.hosts.get(&target).is_some_and(|h| h.ready) {
            return;
        }
        let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target };
        if let Some(p) = self.processes.values_mut().find(|p| p.scope.provider == ProviderKind::Codex && p.prepared_until.is_some()) {
            if p.scope == scope && !p.signed_out {
                p.prepared_until = Some(self.now + PREPARE);
            }
            return;
        }
        if let Some(p) = self.processes.values_mut().find(|p| p.scope == scope && !p.retired) {
            if p.members.is_empty() && !p.signed_out && p.probe_until.is_some() {
                p.prepared_until = Some(self.now + PREPARE);
            }
            return;
        }
        self.start_process(scope, None, StartMode::Prepare);
    }

    pub(super) fn release_prepared_codex(&mut self, target: &Target) {
        let Some((&conn, p)) = self.processes.iter_mut().find(|(_, p)| p.scope.provider == ProviderKind::Codex && p.prepared_until.is_some() && p.members.is_empty() && &p.scope.target == target) else { return };
        p.prepared_until = None;
        if p.probe_until.is_none() {
            self.stop(conn, DisconnectReason::Requested, String::new());
        }
    }

    pub(super) fn keep_probe(&mut self, conn: ConnectionId) {
        let now = self.now;
        if let Some(p) = self.processes.get_mut(&conn).filter(|p| p.scope.provider.starts_on_demand() && p.catalog_owner) {
            p.prepared_until = Some(now + KEEP);
        }
        self.finish_probe(conn);
    }

    pub(super) fn stop_unused(&mut self, scope: &QuotaScope) {
        let unused: Vec<_> = self.processes.iter().filter(|(_, p)| p.scope == *scope && p.scope.provider.starts_on_demand() && p.members.is_empty()).map(|(id, _)| *id).collect();
        for conn in unused {
            self.stop(conn, DisconnectReason::Requested, String::new());
        }
    }

    pub(super) fn finish_probe(&mut self, conn: ConnectionId) {
        if let Some(p) = self.processes.get_mut(&conn).filter(|p| !p.signed_out && p.prepared_until.is_some_and(|end| end > self.now)) {
            if p.probe_until.is_some() {
                syntra_gfx::diagnostics::slow("provider.probe", conn.0, self.now.saturating_duration_since(p.probe_since), 1000, 1);
            }
            p.probe_until = None;
        } else {
            self.stop(conn, DisconnectReason::Requested, String::new());
        }
    }

    pub(super) fn start(&mut self, scope: QuotaScope, session: Option<SessionId>) {
        self.start_process(scope, session, StartMode::Normal);
    }

    pub(super) fn recheck_provider(&mut self, scope: QuotaScope) {
        if self.updating(scope.provider, &scope.target) {
            self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target, setup: ProviderSetup::Failed { reason: maintenance_message().into() } });
            return;
        }
        self.start_process(scope, None, StartMode::Recheck);
    }

    fn start_process(&mut self, scope: QuotaScope, session: Option<SessionId>, mode: StartMode) {
        if let Some(id) = session.filter(|id| self.sessions.get(id).is_some_and(|s| s.meta.provider == ProviderKind::Qwen && matches!(s.open, Open::Resume(_)) && !s.meta.history.qwen_native && s.meta.history.qwen_legacy.is_none())) {
            if let Some(s) = self.sessions.get_mut(&id) {
                Arc::make_mut(&mut s.meta.history).issue = Some(DisconnectReason::HistoryUnverified);
            }
            self.save_history(id);
            self.abort_resume(id);
            self.reject_with(
                id,
                None,
                RejectReason::Refused,
                phrase!("This older Qwen Code session cannot be verified. Keep the local history and start a new thread.", "Не удалось подтвердить старую сессию Qwen Code. Сохраните локальную историю и начните новую ветку."),
            );
            return;
        }
        let prepare = mode == StartMode::Prepare;
        let fresh = mode == StartMode::Recheck;
        if self.closing.is_some() || !self.settings.enabled(scope.provider) {
            return;
        }
        if self.updating(scope.provider, &scope.target) {
            if let Some(id) = session {
                self.reject_with(id, None, RejectReason::Busy, maintenance_message());
            }
            return;
        }
        if let Some(id) = session.filter(|_| self.signing_in(&scope)) {
            self.reject_with(id, None, RejectReason::Busy, authentication::LOGIN_PENDING);
            return;
        }
        if !self.settings.accepts_login(&scope) {
            if let Some(id) = session {
                self.reject_with(id, None, RejectReason::Refused, phrase!("This login profile is unavailable. Select a saved profile in a new chat.", "Этот профиль недоступен. Выберите сохранённый профиль в новом чате."));
            }
            return;
        }
        if scope.provider.is_opencode() {
            if let Some((&conn, p)) = self.processes.iter().find(|(_, p)| p.scope == scope && p.opencode_path.as_deref() != self.settings.provider_path(scope.provider, &scope.target)) {
                let active = p.opencode_import.is_some()
                    || !p.adapter.is_idle()
                    || p.members.iter().any(|id| self.sessions.get(id).is_some_and(|s| s.pending.is_some() || s.waiting.is_some() || !s.state.status().approvals.is_empty() || s.state.workers().active() != Default::default()));
                if active {
                    let detail = phrase!("OpenCode is still using the previous CLI path. Finish active work, then check again.", "OpenCode ещё использует прежний путь к CLI. Завершите активные задачи и повторите проверку.");
                    if let Some(id) = session {
                        self.reject_with(id, None, RejectReason::Busy, detail)
                    } else {
                        self.emit(Update::Setup { provider: scope.provider, target: scope.target, login: scope.login, setup: ProviderSetup::Failed { reason: detail.into() } })
                    }
                    return;
                }
                self.stop(conn, DisconnectReason::Requested, String::new());
            }
        }
        let isolated = session.and_then(|id| self.sessions.get(&id)).is_some_and(|s| s.meta.history.issue == Some(DisconnectReason::StopUnconfirmed));
        let path = self.settings.provider_path(scope.provider, &scope.target);
        let joins = |p: &Process| scope.provider.is_opencode() || !isolated && !fresh && p.reusable() && (scope.provider == ProviderKind::Codex || p.opencode_path.as_deref() == path);
        let shared = self.processes.iter().find(|(_, p)| scope.provider.shares_process() && joins(p) && !p.retired && p.scope == scope && p.catalog_owner).map(|(c, _)| *c);
        if scope.provider.shares_process() && scope.provider != ProviderKind::Codex && session.is_none() {
            if let Some(conn) = shared {
                self.call(conn, |adapter, out| adapter.refresh_models(out));
                return;
            }
        }
        let conn = shared.unwrap_or_else(ConnectionId::fresh);
        let spec = session.and_then(|id| {
            self.sessions.get_mut(&id).map(|slot| {
                slot.state.connecting(conn);
                (id, slot.spec())
            })
        });
        if shared.is_none() {
            let adapter = match self.ports.adapters.create(conn, &scope, spec) {
                Ok(adapter) if adapter.connection() == conn && adapter.provider() == scope.provider => adapter,
                result => {
                    let e = result.err().unwrap_or(Error::InvalidData).context(phrase!("Could not prepare the provider connection.", "Не удалось подготовить подключение к провайдеру."));
                    self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target, setup: ProviderSetup::Failed { reason: e.to_string() } });
                    if let Some(id) = session {
                        self.disconnect(id, DisconnectReason::ProtocolError, e.to_string());
                    }
                    return;
                }
            };
            for existing in self.processes.values_mut().filter(|p| p.scope == scope) {
                existing.catalog_owner = false;
            }
            self.processes.insert(
                conn,
                Process {
                    scope: scope.clone(),
                    opencode_path: self.settings.provider_path(scope.provider, &scope.target).map(String::from),
                    control: None,
                    opencode_import: None,
                    adapter,
                    members: HashSet::new(),
                    launched: false,
                    refresh_path: matches!(mode, StartMode::Check | StartMode::Recheck),
                    executable: None,
                    setup: ProviderSetup::Checking,
                    signed_out: false,
                    agy_account: None,
                    agy_changed: false,
                    agy_job: None,
                    agy_override: None,
                    urgent: VecDeque::new(),
                    normal: VecDeque::new(),
                    bytes: 0,
                    writing: None,
                    deferred: VecDeque::new(),
                    samples: VecDeque::new(),
                    idle_since: None,
                    account_until: None,
                    prepared_until: prepare.then_some(self.now + PREPARE),
                    probe_since: self.now,
                    probe_until: session.is_none().then_some(self.now + PROBE),
                    initialized: false,
                    catalog_owner: true,
                    probe_authenticated: false,
                    retired: false,
                },
            );
            if !prepare {
                self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target.clone(), setup: ProviderSetup::Checking });
            }
        }
        if let Some(id) = session {
            if let Some(p) = self.processes.get_mut(&conn) {
                if p.probe_until.is_some() {
                    syntra_gfx::diagnostics::slow("provider.probe", conn.0, self.now.saturating_duration_since(p.probe_since), 1000, 1);
                }
                p.probe_until = None;
                p.prepared_until = None;
                p.members.insert(id);
            }
        }
        self.connect(scope.target.clone());
        if self.hosts.get(&scope.target).is_some_and(|h| h.ready) {
            if let Some(id) = session {
                if !self.check_target(id) {
                    return;
                }
                if self.processes.get(&conn).is_some_and(|p| p.executable.is_some()) {
                    self.attach(conn, id);
                    return;
                }
            }
            self.launch(conn);
        }
    }

    fn check_target(&mut self, id: SessionId) -> bool {
        let Some(s) = self.sessions.get(&id) else { return false };
        let target = &s.meta.root.target;
        let Some(facts) = self.facts.get(target) else { return false };
        if target.accepts(s.meta.facts.as_deref(), facts).is_err() {
            self.disconnect(id, DisconnectReason::TargetMismatch, Error::TargetMismatch.to_string());
            return false;
        }
        true
    }

    pub(super) fn apply_provider_override(&self, scope: &QuotaScope, launch: &mut syntra_providers::LaunchPlan) {
        if let Some(path) = self.settings.provider_path(scope.provider, &scope.target) {
            launch.env.push((format!("SYNTRA_{}_PATH", launch.program.to_ascii_uppercase().replace('-', "_")), Some(path.to_owned())));
        }
    }

    pub(super) fn profile_launch(&self, p: &Process) -> Option<syntra_providers::LaunchPlan> {
        let mut launch = p.adapter.launch();
        if p.scope.provider == ProviderKind::Qwen {
            launch.args.push(self.settings.qwen_daemon.as_arg().to_owned());
        }
        self.apply_provider_override(&p.scope, &mut launch);
        if p.scope.login.is_some() {
            if !self.settings.accepts_login(&p.scope) {
                return None;
            }
            launch.env.extend(p.scope.isolated_env(&self.facts.get(&p.scope.target)?.home)?);
        }
        Some(launch)
    }

    pub(super) fn launch(&mut self, conn: ConnectionId) {
        if self.closing.is_some() {
            return;
        }
        let Some(p) = self.processes.get(&conn).filter(|p| !p.launched) else { return };
        let Some(host) = self.hosts.get(&p.scope.target).filter(|h| h.ready) else { return };
        let generation = host.generation;
        let sessions: Vec<_> = p.members.iter().copied().collect();
        for id in sessions {
            if !self.check_target(id) {
                continue;
            }
            self.drive_queue(id);
            if let Some(slot) = self.sessions.get(&id).filter(|s| s.meta.provider == ProviderKind::Claude && !s.bound) {
                match slot.open.clone() {
                    Open::New { wanted } | Open::Resume(wanted) => {
                        self.bind(id, wanted);
                        return;
                    }
                    Open::Fork { .. } => {}
                }
            }
        }
        let Some(p) = self.processes.get_mut(&conn) else { return };
        p.launched = true;
        if p.probe_until.is_some() || p.scope.provider.shares_process() {
            if let Some(facts) = self.facts.get(&p.scope.target) {
                p.adapter.set_probe_cwd(&facts.home);
            }
        }
        if p.scope.provider == ProviderKind::Antigravity {
            p.agy_override = self.settings.provider_path(p.scope.provider, &p.scope.target).map(str::to_owned);
        }
        if p.scope.provider == ProviderKind::Claude && p.probe_until.is_none() {
            p.adapter.set_prompt_suggestions(self.settings.prompt_suggestions);
        }
        let Some(mut launch) = self.processes.get(&conn).and_then(|p| self.profile_launch(p)) else {
            self.stop(conn, DisconnectReason::TargetMismatch, Error::TargetMismatch.to_string());
            return;
        };
        let Some(p) = self.processes.get(&conn) else { return };
        if p.scope.provider == ProviderKind::Claude && p.probe_until.is_none() && p.members.iter().any(|id| self.sessions.get(id).is_some_and(|s| s.enforce_sandbox)) {
            launch.args.extend(["--settings".into(), r#"{"sandbox":{"enabled":true,"autoAllowBashIfSandboxed":false,"allowUnsandboxedCommands":false,"failIfUnavailable":true}}"#.into()]);
        }
        if p.probe_until.is_some() {
            launch.cwd.clear();
            if p.scope.provider == ProviderKind::Claude {
                if let Some(i) = launch.args.iter().position(|arg| arg == "--session-id") {
                    launch.args.drain(i..(i + 2).min(launch.args.len()));
                }
                launch.args.push("--no-session-persistence".into());
            }
        }
        if let Err(e) = self.ports.host.send(HostCommand::Spawn { generation, connection: conn, provider: p.scope.provider, launch, refresh_path: p.refresh_path }) {
            self.stop(conn, DisconnectReason::ProcessExited, e.context(phrase!("Could not start the provider CLI.", "Не удалось запустить CLI провайдера.")).to_string());
        }
    }

    fn attach(&mut self, conn: ConnectionId, id: SessionId) {
        let Some(slot) = self.sessions.get(&id).filter(|s| s.connection() == Some(conn)) else { return };
        let Some(p) = self.processes.get(&conn).filter(|p| p.account_until.is_none()) else { return };
        if p.scope.provider == ProviderKind::Codex {
            if let Some(reason) = p.account_error(slot.meta.history.account) {
                self.disconnect(id, reason, String::new());
                return;
            }
        }
        let spec = slot.spec();
        let prior = slot.state.workers().all().iter().map(|worker| worker.run).max().unwrap_or_default();
        let recovery = slot.meta.history.opencode_recovery.clone().filter(|r| slot.meta.provider.is_opencode() && matches!(&spec.open,Open::Resume(external) if *external==r.external));
        if let Some(saved) = &recovery {
            if let Some(slot) = self.sessions.get_mut(&id) {
                slot.state.index_interrupted_replies(saved);
            }
        }
        self.call(conn, |a, out| {
            a.attach(id, spec, out);
            if let Some(saved) = recovery {
                a.opencode_recovery(id, saved.message.clone());
            }
            a.set_worker_run_floor(id, prior);
        });
    }

    pub(super) fn account_check(&mut self, conn: ConnectionId, check: syntra_providers::AccountCheck) {
        use syntra_providers::AccountCheck;
        let Some(p) = self.processes.get_mut(&conn) else { return };
        match check {
            AccountCheck::Pending => p.account_until = Some(self.now + PROBE),
            AccountCheck::Verified => {
                if p.account_until.take().is_some() {
                    let sessions: Vec<_> = p.members.iter().copied().collect();
                    for id in sessions {
                        self.attach(conn, id);
                    }
                }
            }
            AccountCheck::Invalidated(reason) => {
                if !p.members.is_empty() || p.prepared_until.is_some() {
                    self.stop(conn, reason, String::new());
                }
            }
        }
    }

    pub(super) fn disconnect(&mut self, id: SessionId, reason: DisconnectReason, detail: String) {
        let resumable = self.sessions.get(&id).is_some_and(|s| s.meta.external_id.is_some());
        self.provider_disconnected(id, reason, detail, resumable);
    }

    pub(super) fn leave_stale(&mut self, id: SessionId) {
        if let Some(p) = self.sessions.get(&id).and_then(Session::connection).and_then(|conn| self.processes.get_mut(&conn)) {
            p.retired = true;
        }
        self.disconnect(id, DisconnectReason::Requested, String::new());
    }

    pub(super) fn provider_disconnected(&mut self, id: SessionId, reason: DisconnectReason, detail: String, resumable: bool) {
        let Some(conn) = self.sessions.get(&id).and_then(Session::connection) else { return };
        let writes = self.processes.get(&conn).map(Process::pending_writes).unwrap_or_default();
        self.mark_lost(id, conn, reason, detail, resumable, &writes);
        self.detach_member(id, conn, reason);
    }

    pub(super) fn detach_member(&mut self, id: SessionId, conn: ConnectionId, reason: DisconnectReason) {
        if let Some(p) = self.processes.get_mut(&conn) {
            p.members.remove(&id);
            p.deferred.retain(|session| *session != id);
            for queue in [&mut p.normal, &mut p.urgent] {
                queue.retain(|line| {
                    if line.session == Some(id) {
                        p.adapter.discard(line);
                        p.bytes -= line.bytes.len();
                        false
                    } else {
                        true
                    }
                });
            }
            if p.members.is_empty() && reason != DisconnectReason::StopUnconfirmed {
                if reason == DisconnectReason::Requested && p.scope.provider == ProviderKind::Antigravity && p.executable.is_some() && p.adapter.is_idle() {
                    self.call(conn, |adapter, out| adapter.detach(id, out));
                }
                self.stop(conn, reason, String::new());
            } else if p.executable.is_some() {
                self.call(conn, |a, out| a.detach(id, out));
            }
        }
    }

    fn mark_lost(&mut self, id: SessionId, conn: ConnectionId, reason: DisconnectReason, detail: String, resumable: bool, writes: &PendingWrites) {
        self.continuation_lost(id, conn);
        self.abort_review(id);
        let reason = if self.closing.is_some() && reason == DisconnectReason::ProcessExited { DisconnectReason::Requested } else { self.history_lost(id, conn, reason) };
        let mut detail = self.local(&detail);
        if matches!(reason, DisconnectReason::TargetLost | DisconnectReason::ProcessExited | DisconnectReason::ProtocolError | DisconnectReason::StopUnconfirmed)
            && self
                .sessions
                .get(&id)
                .is_some_and(|s| s.meta.provider == ProviderKind::Antigravity && (s.state.status().turn.is_some() || writes.in_flight == Some(id) || s.state.status().last_finished_turn.is_some() && s.state.status().last_outcome == Some(TurnOutcome::Unknown)))
        {
            if !detail.is_empty() {
                detail.push(' ');
            }
            let notice = self.local(phrase!("Delivery or execution is uncertain. Check Antigravity history before retrying.", "Доставка или выполнение не подтверждены. Перед повтором проверьте историю Antigravity."));
            if let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)) {
                slot.state.note(self.ms, &notice);
            }
            detail.push_str(&notice);
        }
        let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)) else { return };
        if slot.state.status().turn.is_some() {
            self.pool.git_activity(&slot.meta.root);
        }
        let uncertain_first_write = slot.meta.history.deferred_creation && writes.in_flight == Some(id);
        if uncertain_first_write {
            Arc::make_mut(&mut slot.meta.history).deferred_creation = false;
        }
        slot.stop = None;
        slot.stops.clear();
        slot.stopped_turn = None;
        slot.refresh_context = false;
        slot.replacing = false;
        slot.wakeup_due = None;
        let validating = self.queues.get(&id).is_some_and(queue::Queue::validating);
        let unsent = slot.pending.take().map(|p| p.submission.message).or_else(|| slot.waiting.take().filter(|key| writes.queued.contains(&(id, key.clone()))));
        slot.waiting = None;
        slot.unconfirmed = None;
        slot.permitted = None;
        if let Some(message) = unsent {
            slot.state.apply(SessionEvent { session: id, connection: conn, at_ms: self.ms, scope: Scope::Foreground, event: AgentEvent::CommandRejected { message: Some(message), reason: RejectReason::Refused, detail: None } });
        }
        if let Some(external) = &slot.meta.external_id {
            slot.open = reopen(&slot.meta, external);
        }
        slot.state.apply(SessionEvent { session: id, connection: conn, at_ms: self.ms, scope: Scope::Foreground, event: AgentEvent::Disconnected { reason, detail, resumable } });
        if uncertain_first_write {
            self.save_history(id);
        }
        self.pause_queue(id, QueuePause::Connection);
        if validating && reason != DisconnectReason::Requested {
            self.failure(Some(id), phrase!("Message not sent. Syntra could not verify the project environment. Reconnect to the original environment.", "Сообщение не отправлено. Syntra не смогла проверить среду проекта. Подключитесь к исходной среде."));
        }
    }

    pub(super) fn stop(&mut self, conn: ConnectionId, reason: DisconnectReason, detail: String) {
        if !matches!(reason, DisconnectReason::Requested | DisconnectReason::SignedOut) && !detail.is_empty() {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.catalog_owner && (p.probe_until.is_some() || p.account_until.is_some())) {
                let setup = if reason == DisconnectReason::ProtocolError && (p.scope.provider.uses_acp() || matches!(p.scope.provider, ProviderKind::ZCode | ProviderKind::Kimi)) && !p.initialized {
                    ProviderSetup::Incompatible { reason: detail.clone() }
                } else {
                    ProviderSetup::Failed { reason: detail.clone() }
                };
                self.emit(Update::Setup { login: p.scope.login, provider: p.scope.provider, target: p.scope.target.clone(), setup });
            }
        }
        if let Some(process) = self.processes.get(&conn).filter(|p| p.launched && self.closing.is_none()) {
            if let Err(e) = self.ports.host.send(HostCommand::Kill { connection: conn, grace: if process.probe_until.is_some() && process.scope.provider != ProviderKind::ZCode { Duration::ZERO } else { GRACE } }) {
                self.failure(None, e);
            }
        }
        self.remove(conn, reason, detail);
    }

    fn remove(&mut self, conn: ConnectionId, reason: DisconnectReason, detail: String) {
        let Some(process) = self.processes.remove(&conn) else { return };
        if process.scope.provider == ProviderKind::Antigravity {
            self.pool.cancel_antigravity(conn);
        }
        if let Some((request, _)) = process.control {
            self.emit(Update::OpenCodeControl { request, result: None });
        }
        if let Some((request, _, _)) = &process.opencode_import {
            self.emit(Update::ImportFailed { request: *request, message: self.local(phrase!("OpenCode import interrupted. Reconnect and refresh.", "Импорт OpenCode прерван. Переподключитесь и обновите список.")) });
        }
        let unread = process.adapter.unread();
        for (code, amount) in [("provider.unknown", unread.unknown), ("provider.malformed", unread.malformed)] {
            if amount > 0 {
                syntra_gfx::diagnostics::count(code, conn.0, amount as usize);
            }
        }
        if process.catalog_owner
            && (process.scope.provider.uses_acp() || matches!(process.scope.provider, ProviderKind::ZCode | ProviderKind::Kimi))
            && !process.initialized
            && !process.signed_out
            && process.executable.is_some()
            && process.probe_until.is_none()
            && self.closing.is_none()
            && reason != DisconnectReason::SignedOut
        {
            let reason = if detail.is_empty() { self.local(phrase!("The agent did not open the session. Check the CLI and sign-in.", "Агент не открыл сессию. Проверьте CLI и авторизацию.")) } else { detail.clone() };
            self.emit(Update::Setup { login: process.scope.login, provider: process.scope.provider, target: process.scope.target.clone(), setup: ProviderSetup::Failed { reason } });
        }
        let writes = process.pending_writes();
        for id in process.members {
            let resumable = self.sessions.get(&id).is_some_and(|s| s.meta.external_id.is_some());
            self.mark_lost(id, conn, reason, detail.clone(), resumable, &writes);
        }
        self.forget_refresh(conn, &process.scope);
    }

    pub(super) fn lost(&mut self, generation: ConnectionId, reason: DisconnectReason, detail: String) {
        let Some(target) = self.hosts.iter().find(|(_, h)| h.generation == generation).map(|(t, _)| t.clone()) else { return };
        self.hosts.remove(&target);
        let restarting: Vec<_> = self.sessions.iter_mut().filter_map(|(&id, s)| (s.meta.root.target == target && s.restarting.take().is_some()).then_some(id)).collect();
        for id in restarting {
            self.abort_resume(id);
        }
        self.resume_work(&target, false);
        self.git_connection(&target, false);
        let ids: Vec<_> = self.processes.iter().filter(|(_, p)| p.scope.target == target).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some(p) = self.processes.get(&id).filter(|_| reason != DisconnectReason::Requested) {
                self.emit(Update::Setup { login: p.scope.login, target: target.clone(), provider: p.scope.provider, setup: ProviderSetup::Failed { reason: detail.clone() } });
            }
            self.remove(id, reason, detail.clone());
        }
        self.emit(Update::Host { target, status: if reason == DisconnectReason::Requested { HostStatus::Idle } else { HostStatus::Lost { reason: detail } } });
    }

    pub(super) fn lost_all(&mut self) {
        if self.closing.is_some() && !self.hosts.is_empty() {
            self.report.left_running = None;
        }
        let ids: Vec<_> = self.hosts.values().map(|h| h.generation).collect();
        for id in ids {
            self.ports.host.abort(id);
            self.lost(id, DisconnectReason::TargetLost, self.local(syntra_core::phrase!("Host disconnected", "Связь с исполнителем потеряна")));
        }
    }

    fn ready(&mut self, generation: ConnectionId, facts: TargetFacts) {
        if self.closing.is_some() {
            return;
        }
        let Some((target, host)) = self.hosts.iter_mut().find(|(_, h)| h.generation == generation && !h.ready) else { return };
        if target.accepts(self.facts.get(target), &facts).is_err() {
            self.lost(generation, DisconnectReason::TargetMismatch, Error::TargetMismatch.to_string());
            if let Err(e) = self.ports.host.send(HostCommand::Shutdown { generation, deadline: self.now }) {
                self.failure(None, e);
            }
            return;
        }
        let target = target.clone();
        self.ports.host.activate(generation);
        syntra_gfx::diagnostics::slow(if target.is_local() { "host.connect" } else { "wsl.connect" }, generation.0, self.now.saturating_duration_since(host.connecting_until - CONNECT), 1000, 1);
        host.ready = true;
        if self.facts.insert(target.clone(), facts.clone()).is_none() {
            self.write(Write::Facts { target: target.clone(), facts: facts.clone() });
        }
        self.emit(Update::Host { target: target.clone(), status: HostStatus::Ready(facts) });
        self.resume_work(&target, true);
        self.git_connection(&target, true);
        let ids: Vec<_> = self.processes.iter().filter(|(_, p)| p.scope.target == target).map(|(id, _)| *id).collect();
        for id in ids {
            self.launch(id);
        }
    }

    fn spawned(&mut self, conn: ConnectionId, executable: String) {
        syntra_gfx::diagnostics::event("provider.spawned", conn.0);
        if self.closing.is_some() {
            return;
        }
        let Some(p) = self.processes.get_mut(&conn).filter(|p| p.launched && p.executable.is_none()) else { return };
        p.executable = Some(executable.clone());
        p.setup = ProviderSetup::Ready { executable, version: None, models: Vec::new(), capabilities: Capabilities::default() };
        if p.scope.provider == ProviderKind::Antigravity && p.probe_until.is_none() {
            let scope = p.scope.clone();
            p.account_until = Some(self.now + PROBE);
            if self.check_antigravity(conn, &scope, true).is_err() {
                self.stop(conn, DisconnectReason::HistoryUnverified, Error::Busy.to_string());
            }
            return;
        }
        self.begin_protocol(conn);
    }

    pub(super) fn begin_protocol(&mut self, conn: ConnectionId) {
        let Some(p) = self.processes.get(&conn) else { return };
        let scope = p.scope.clone();
        let sessions: Vec<_> = p.members.iter().copied().collect();
        let now = self.ms;
        let recovery = sessions.first().and_then(|id| self.sessions.get(id)).filter(|s| scope.provider == ProviderKind::Qwen && matches!(s.open, Open::Resume(_))).map(|s| s.meta.history.clone());
        self.call(conn, |a, out| {
            if let Some(history) = recovery {
                a.qwen_recovery(&history);
            }
            a.started(now, out)
        });
        for id in sessions {
            self.attach(conn, id);
        }
        if scope.provider == ProviderKind::Codex {
            self.refresh_process(conn, scope);
        }
    }

    fn cleanup(&mut self, cleanup: Cleanup, total: fn(u32, u32) -> u32) {
        match cleanup {
            Cleanup::Unknown => self.report.left_running = None,
            Cleanup::Left(count) => self.report.left_running = self.report.left_running.map(|n| total(n, count)),
            Cleanup::Complete => {}
        }
    }

    pub(super) fn host_event(&mut self, event: HostEvent) {
        if let (Some(_), HostEvent::Exited { cleanup, .. }) = (self.closing, &event) {
            self.cleanup(*cleanup, u32::saturating_add);
        }
        if !self.auth.is_empty() && self.authentication_event(&event) {
            return;
        }
        if !self.sides.is_empty() && self.side_event(&event) {
            return;
        }
        match event {
            HostEvent::Ready { generation, facts } => self.ready(generation, facts),
            HostEvent::Lost { generation, reason } => {
                syntra_gfx::diagnostics::warn_about("host.lost", generation.0);
                if self.closing.is_some() && self.hosts.values().any(|h| h.generation == generation) {
                    self.report.left_running = None;
                }
                self.lost(generation, DisconnectReason::TargetLost, reason);
            }
            HostEvent::Refused { generation, error } => {
                let reason = if error.kind == HostErrorKind::TargetMismatch { DisconnectReason::TargetMismatch } else { DisconnectReason::TargetLost };
                self.lost(generation, reason, error.to_string());
            }
            HostEvent::Spawned { connection, executable } => self.spawned(connection, executable),
            HostEvent::SpawnFailed { connection, error } => {
                let code = match error.kind {
                    HostErrorKind::NotFound | HostErrorKind::CliMissing(_) => "provider.spawn.missing",
                    HostErrorKind::ForeignExecutable | HostErrorKind::CliForeign(_) => "provider.spawn.foreign",
                    HostErrorKind::TargetMismatch => "provider.spawn.target",
                    HostErrorKind::PermissionDenied => "provider.spawn.permission",
                    _ => "provider.spawn.failed",
                };
                syntra_gfx::diagnostics::warn_about(code, connection.0);
                let Some(p) = self.processes.get(&connection) else { return };
                let tools = match error.kind {
                    HostErrorKind::CliMissing(tools) | HostErrorKind::CliForeign(tools) => Some(tools),
                    _ => None,
                };
                let (reason, setup) = match error.kind {
                    HostErrorKind::NotFound if matches!(error.message.as_str(), "claude desktop only" | "codex desktop only" | "zcode desktop only" | "agy desktop only") => (DisconnectReason::ExecutableMissing, ProviderSetup::Desktop { reason: error.to_string() }),
                    HostErrorKind::Unsupported
                        if matches!(
                            error.message.as_str(),
                            "opencode protocol" | "opencode probe" | "incompatible provider executable" | "zcode incompatible" | "kimi incompatible" | "kimi legacy" | "invalid provider override" | "missing native program" | "expected ELF or interpreter directive"
                        ) =>
                    {
                        (DisconnectReason::ExecutableMissing, ProviderSetup::Incompatible { reason: error.to_string() })
                    }
                    HostErrorKind::NotFound | HostErrorKind::CliMissing(_) => (DisconnectReason::ExecutableMissing, ProviderSetup::Missing { searched: error.to_string(), tools }),
                    HostErrorKind::ForeignExecutable | HostErrorKind::CliForeign(_) => (DisconnectReason::ExecutableMissing, ProviderSetup::Foreign { found: error.to_string(), tools }),
                    HostErrorKind::TargetMismatch => (DisconnectReason::TargetMismatch, ProviderSetup::Failed { reason: error.to_string() }),
                    _ => (DisconnectReason::ProcessExited, ProviderSetup::Failed { reason: error.to_string() }),
                };
                if p.catalog_owner {
                    self.emit(Update::Setup { login: p.scope.login, target: p.scope.target.clone(), provider: p.scope.provider, setup });
                }
                self.remove(connection, reason, error.to_string());
            }
            HostEvent::Line { connection, bytes } => {
                let now = self.ms;
                if let Some(p) = self.processes.get_mut(&connection).filter(|p| p.executable.is_some()) {
                    let mut out = Outbox::default();
                    p.adapter.line(now, &bytes, &mut out);
                    for routed in &out.events {
                        if let AgentEvent::MessageAccepted { key } = &routed.event {
                            if routed.scope == Scope::Foreground {
                                self.confirm_turn(routed.session, connection, key, &bytes);
                            }
                        }
                    }
                    self.route(connection, out);
                    self.unanswered_ends(connection);
                }
            }
            HostEvent::LineTooLong { connection, shared } => {
                let reason = if shared {
                    phrase!(
                        "Concurrent provider responses filled the shared 64 MiB buffer. Wait for other chats to finish, then reconnect.",
                        "Одновременные ответы провайдеров заполнили общий буфер в 64 МиБ. Дождитесь завершения работы в других чатах и подключитесь заново."
                    )
                } else {
                    phrase!("One line of the provider response exceeded 32 MiB. Reconnect and request a shorter result.", "Одна строка в ответе провайдера превысила 32 МиБ. Подключитесь заново и запросите более короткий результат.")
                };
                self.stop(connection, DisconnectReason::ProtocolError, self.local(reason));
            }
            HostEvent::Written { connection, tag } => self.written(connection, tag),
            HostEvent::Exited { connection, code, signal, stderr_tail, truncated, cleanup } => {
                syntra_gfx::diagnostics::event("provider.exited", connection.0);
                if let Some((&id, slot)) = self.sessions.iter_mut().find(|(_, s)| s.restarting.is_some_and(|(old, _)| old == connection)) {
                    slot.restarting = None;
                    if self.closing.is_none() && cleanup == Cleanup::Complete && !self.storage.deleting(id) {
                        self.reconnect(id);
                    } else if self.closing.is_none() {
                        self.failure(Some(id), phrase!("Claude cleanup was not confirmed. Check the process before reconnecting.", "Завершение Claude не подтверждено. Проверьте процесс перед переподключением."));
                    }
                    if self.sessions.get(&id).is_some_and(|s| s.connection().is_none()) {
                        self.abort_resume(id);
                    }
                    return;
                }
                let Some(p) = self.processes.get_mut(&connection) else { return };
                let probing = p.catalog_owner && p.probe_until.is_some();
                let scope = p.scope.clone();
                let mut out = Outbox::default();
                p.adapter.exited(code, &stderr_tail, &mut out);
                p.launched = false;
                self.report.truncated |= truncated;
                out.lines.clear();
                self.route(connection, out);
                let detail = match (code, signal) {
                    (Some(code), _) => format!("{} {code}.", phrase!("The provider exited with code", "Провайдер завершил работу с кодом")),
                    (_, Some(signal)) => format!("{} {signal}.", phrase!("The provider was stopped by signal", "Провайдер остановлен сигналом")),
                    _ => phrase!("The provider process stopped.", "Процесс провайдера завершил работу.").into(),
                };
                if probing && self.closing.is_none() && self.processes.contains_key(&connection) {
                    let reason = format!("{detail} {}", phrase!("Setup could not finish. Check the CLI installation and sign-in.", "Проверка прервалась. Проверьте установку CLI и вход в аккаунт."));
                    self.emit(Update::Setup { login: scope.login, target: scope.target, provider: scope.provider, setup: ProviderSetup::Failed { reason } });
                }
                let reason = if self.closing.is_some() { DisconnectReason::Requested } else { DisconnectReason::ProcessExited };
                self.remove(connection, reason, detail);
            }
            HostEvent::Drained { generation, cleanup } => {
                if self.hosts.values().any(|h| h.generation == generation) {
                    if self.closing.is_some() {
                        self.cleanup(cleanup, u32::max);
                    }
                    self.lost(generation, DisconnectReason::Requested, String::new());
                }
            }
        }
    }

    pub(super) fn idle_deadline(&self) -> Option<Instant> {
        self.processes
            .values()
            .flat_map(|p| {
                let idle = p.probe_until.or(p.account_until).or(p.prepared_until).or_else(|| p.idle_since.map(|s| s + IDLE));
                idle.into_iter().chain(p.adapter.response_deadline())
            })
            .chain(self.sessions.values().filter_map(|s| s.wakeup_due))
            .chain(self.sessions.values().filter_map(|s| s.restarting.map(|(_, end)| end)))
            .chain(self.hosts.values().filter(|h| !h.ready).map(|h| h.connecting_until))
            .min()
    }

    pub(super) fn idle(&mut self) {
        let expired: Vec<_> = self.hosts.values().filter(|h| !h.ready && h.connecting_until <= self.now).map(|h| h.generation).collect();
        for generation in expired {
            self.ports.host.abort(generation);
            self.lost(
                generation,
                DisconnectReason::TargetLost,
                format!(
                    "{} {} {}",
                    phrase!("The host did not respond within", "Исполнитель не ответил за"),
                    CONNECT.as_secs(),
                    phrase!("s. Check that the selected environment is running and reconnect.", "с. Проверьте, запущена ли выбранная среда, и подключитесь заново.")
                ),
            );
        }
        let now = self.now;
        let mut expired_restarts = Vec::new();
        for (&id, slot) in &mut self.sessions {
            if slot.wakeup_due.is_some_and(|end| end <= now) {
                slot.wakeup_due = None;
                slot.state.wakeup(None);
            }
            if slot.restarting.is_some_and(|(_, end)| end <= now) {
                slot.restarting = None;
                expired_restarts.push(id);
            }
        }
        for id in expired_restarts {
            self.abort_resume(id);
            self.failure(Some(id), phrase!("Claude did not exit in time. Check the process before reconnecting.", "Claude не завершился вовремя. Проверьте процесс перед переподключением."));
        }
        let mut candidates = Vec::new();
        let mut idle_count = 0usize;
        let mut timed_out = Vec::new();
        let mut stop = Vec::new();
        for (conn, p) in &mut self.processes {
            if p.adapter.response_deadline().is_some_and(|end| now >= end) {
                timed_out.push(*conn);
                continue;
            }
            if let Some(end) = p.probe_until.or(p.account_until).or(p.prepared_until) {
                if self.now >= end {
                    stop.push(*conn);
                }
                continue;
            }
            if p.scope.provider == ProviderKind::Codex || p.executable.is_none() {
                continue;
            }
            let quiet = p.writing.is_none()
                && p.normal.is_empty()
                && p.urgent.is_empty()
                && p.adapter.is_idle()
                && p.members.iter().all(|id| {
                    self.sessions.get(id).is_some_and(|s| {
                        let status = s.state.status();
                        (p.scope.provider == ProviderKind::Claude || s.bound && status.ready.as_ref().is_some_and(|r| r.capabilities.resume))
                            && s.wakeup_due.is_none()
                            && !self.queues.contains_key(id)
                            && super::fork::idle(s)
                            && s.state.workers().active() == Default::default()
                    })
                });
            if !quiet {
                p.idle_since = None;
            } else if *p.idle_since.get_or_insert(self.now) + IDLE <= self.now
                || p.scope.provider == ProviderKind::Claude
                    && p.initialized
                    && p.adapter.prompt_suggestions_enabled() != self.settings.prompt_suggestions
                    && p.members.iter().all(|id| !self.queues.contains_key(id) && self.sessions.get(id).is_some_and(|s| s.bound && s.resuming.is_none() && s.binding.is_none() && !s.replacing && s.state.status().finished_turns > 0))
            {
                stop.push(*conn);
            } else if self.claude_idle_limit.is_some() && p.scope.provider == ProviderKind::Claude {
                idle_count += 1;
                if p.members.iter().all(|id| !self.visible.contains(id) && !self.drafts.contains(id)) {
                    candidates.push((p.idle_since, *conn));
                }
            }
        }
        if let Some(limit) = self.claude_idle_limit.filter(|limit| idle_count > *limit) {
            candidates.sort_unstable_by_key(|(since, conn)| (*since, conn.0));
            stop.extend(candidates.into_iter().take(idle_count - limit).map(|(_, conn)| conn));
        }
        for conn in timed_out {
            self.call(conn, |adapter, out| adapter.expire_response(now, out));
        }
        for conn in stop {
            if self.processes.get(&conn).is_some_and(|p| p.account_until.is_some() && !p.members.is_empty()) {
                let detail = self.local(phrase!("The provider did not confirm the account in time. Check sign-in before reconnecting.", "Провайдер не подтвердил аккаунт вовремя. Проверьте вход перед повторным подключением."));
                self.stop(conn, DisconnectReason::HistoryUnverified, detail);
                continue;
            }
            if let Some(p) = self.processes.get(&conn).filter(|p| p.catalog_owner && p.probe_until.is_some()) {
                syntra_gfx::diagnostics::warn_about("provider.probe.timeout", conn.0);
                let advice = if p.scope.provider == ProviderKind::ZCode {
                    phrase!("s. Check network access and the provider settings in ZCode, then retry.", "с. Проверьте сеть и настройки провайдера в ZCode, затем повторите попытку.")
                } else {
                    phrase!("s. Check network access and CLI sign-in, then retry.", "с. Проверьте сеть и вход в CLI, затем повторите попытку.")
                };
                let reason = format!("{} {} {advice}", phrase!("The provider did not respond within", "Провайдер не ответил за"), self.now.saturating_duration_since(p.probe_since).as_secs());
                self.emit(Update::Setup { login: p.scope.login, target: p.scope.target.clone(), provider: p.scope.provider, setup: ProviderSetup::Failed { reason } });
            }
            self.stop(conn, DisconnectReason::Requested, String::new());
        }
    }
}

impl Engine {
    pub(super) fn opencode_active(&self, target: &Target) -> bool {
        self.sessions.values().any(|s| {
            s.meta.provider.is_opencode()
                && &s.meta.root.target == target
                && (s.pending.is_some() || s.waiting.is_some() || s.state.status().turn.is_some() || s.state.status().compacting || s.state.workers().has_running_agents() || !s.state.status().approvals.is_empty() || s.state.status().stop_unconfirmed)
        }) || self.processes.values().any(|p| p.scope.provider.is_opencode() && &p.scope.target == target && (p.opencode_import.is_some() || p.control.is_some() || !p.adapter.is_idle()))
    }

    pub(super) fn opencode_control(&mut self, request: u64, target: Target, expected: Option<ConnectionId>, action: syntra_core::opencode::Control) {
        use syntra_core::opencode::Control;
        let scope = QuotaScope { provider: ProviderKind::Acp(AcpAgent::OpenCode), target: target.clone(), login: None };
        let fail = Update::OpenCodeControl { request, result: None };
        let existing = self.processes.iter().find(|(_, p)| p.scope == scope && !p.retired && p.catalog_owner).map(|(id, _)| *id);
        if self.closing.is_some()
            || !self.settings.enabled(scope.provider)
            || self.signing_in(&scope)
            || self.updating(scope.provider, &target)
            || self.opencode_restart.is_some()
            || action != Control::Inspect && (expected.is_none() || expected != existing || self.opencode_active(&target))
        {
            self.emit(fail);
            return;
        }
        if action == Control::Restart {
            if let Some(conn) = existing {
                self.stop(conn, DisconnectReason::Requested, String::new());
                self.opencode_restart = Some((self.now + GRACE + Duration::from_millis(250), request, target));
            }
            return;
        }
        if existing.is_none() {
            self.start(scope.clone(), None);
        }
        let Some((&conn, p)) = self.processes.iter_mut().find(|(_, p)| p.scope == scope && !p.retired && p.catalog_owner && p.control.is_none() && p.opencode_path.as_deref() == self.settings.provider_path(p.scope.provider, &target)) else {
            self.emit(fail);
            return;
        };
        p.control = Some((request, Some(action)));
        if p.initialized {
            self.dispatch_opencode_control(conn)
        }
    }

    pub(super) fn dispatch_opencode_control(&mut self, conn: ConnectionId) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let Some((id, action)) = p.control.as_mut() else { return };
        let Some(action) = action.take() else { return };
        let request = *id;
        p.probe_until = None;
        p.idle_since = Some(self.now);
        self.call(conn, |a, out| a.opencode_control(request, action, out));
    }
}
