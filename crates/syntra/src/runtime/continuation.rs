use super::*;
use syntra_core::quota::{CONTINUE_INSTRUCTION, Interruption, LimitChoice, LimitPhase as Phase, LimitPolicy, LimitState, MAX_INTERRUPTED};
use syntra_core::transcript::Body;
use syntra_providers::history::Turn;

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_FLOOR: Duration = Duration::from_secs(60);
const RETRY_CEILING: Duration = Duration::from_secs(30 * 60);
const RETRY_COUNT: u8 = 12;
const BUSY_FLOOR: Duration = Duration::from_secs(30);
const BUSY_CEILING: Duration = Duration::from_secs(10 * 60);
const CHANGED_CHECKS: u8 = 3;
const UNREAD_PAUSE: Duration = Duration::from_secs(10);
const TURN_WAIT: Duration = Duration::from_secs(120);
const QUIET_OPEN: Duration = Duration::from_secs(30 * 60);
const QUIET_UNCLEAR: Duration = Duration::from_secs(2 * 60);

#[derive(Default)]
pub(super) struct Scheduler {
    signals: HashMap<SessionId, (ConnectionId, UsageLimit)>,
    checks: HashMap<SessionId, Check>,
    available: HashSet<SessionId>,
    attempts: HashMap<SessionId, Attempt>,
    stagger: HashMap<(ProviderKind, u64), Instant>,
    retries: HashMap<SessionId, Retry>,
    busy: HashMap<SessionId, Busy>,
}

struct Retry {
    count: u8,
    unchecked: u8,
    after: Instant,
}

struct Busy {
    stamp: u64,
    since: Instant,
    count: u8,
    after: Instant,
}

#[derive(Clone, Copy, Default)]
struct Seen {
    steps: u32,
    checked: bool,
}

struct Check {
    until: Instant,
    asked: Option<(ConnectionId, i64)>,
    look: Option<NativeId>,
    seen: Option<Seen>,
    manual: bool,
}

struct Attempt {
    connection: ConnectionId,
    key: NativeId,
    authorization: Phase,
    look: Option<(NativeId, Instant)>,
    seen: Seen,
    manual: bool,
    sent: bool,
    turn: Option<NativeId>,
    confirmed: bool,
    accepted: Option<Instant>,
}

pub(super) fn replaces_wait(command: &AgentCommand) -> bool {
    match command {
        AgentCommand::Interrupt { .. } | AgentCommand::Compact | AgentCommand::OpenCodeCompact { .. } => true,
        AgentCommand::Codex { op, args, .. } => matches!(op, syntra_core::command::CodexOperation::Review) || !args.is_empty(),
        _ => false,
    }
}

impl Seen {
    fn confirmed_by(self, look: &import::Look) -> bool {
        look.checked || look.read && !self.checked
    }
}

fn safe(s: &Session) -> bool {
    !s.failed
        && !s.replacing
        && !s.enforce_sandbox
        && s.bound
        && s.pending.is_none()
        && (s.waiting.is_none() || s.waiting == s.continuation_key)
        && s.resuming.is_none()
        && s.state.status().approvals.is_empty()
        && s.state.workers().active().indicator().is_none()
        && !s.state.transcript().live().any(|b| matches!(&b.body, Body::Work(group) if !group.is_settled()))
}

impl Engine {
    fn wait(&self, id: SessionId) -> Option<&Interruption> {
        self.quota.continuations.iter().find(|w| w.session == id)
    }

    fn save_limits(&mut self) {
        self.write(Write::Limits(self.quota.clone()));
        self.emit(Update::Quota(self.quota.clone()));
    }

    pub(super) fn restore_limits(&mut self) {
        let mut ids = HashSet::new();
        self.quota.continuations.retain_mut(|w| {
            let Some((meta, resume)) = self.saved.get(&w.session) else { return false };
            if !ids.insert(w.session) || !w.matches(meta) {
                return false;
            }
            if matches!(w.phase, Phase::Dispatching | Phase::Running) || w.blocks != resume.next_block || !w.limit.resumable || w.scope.provider.uses_acp() || w.limit.account.is_none() || w.account.is_none() {
                w.phase = Phase::Review;
            }
            true
        });
        self.reconcile_limits();
    }

    pub(super) fn reconcile_limits(&mut self) {
        let mut changed = false;
        for w in &mut self.quota.continuations {
            let old = w.phase;
            let source = self.continuation.attempts.get(&w.session).filter(|a| !a.sent).map_or(old, |a| a.authorization);
            let phase = source.reconcile(self.settings.limit_policy);
            let disabled = !self.settings.enabled(w.scope.provider) || !self.settings.accepts_login(&w.scope) || self.settings.hidden_logins.contains(&w.scope);
            if source != phase || disabled || self.settings.limit_policy == LimitPolicy::Nothing && self.continuation.checks.contains_key(&w.session) {
                w.phase = if disabled { Phase::Review } else { phase };
                self.continuation.checks.remove(&w.session);
                self.continuation.retries.remove(&w.session);
                self.continuation.busy.remove(&w.session);
                self.continuation.attempts.remove(&w.session);
                changed |= old != w.phase;
            }
        }
        if changed {
            self.save_limits();
        }
    }

    fn forget_wait(&mut self, id: SessionId) {
        self.continuation.signals.remove(&id);
        self.continuation.available.remove(&id);
        self.continuation.checks.remove(&id);
        self.continuation.retries.remove(&id);
        self.continuation.busy.remove(&id);
        self.continuation.attempts.remove(&id);
        let count = self.quota.continuations.len();
        self.quota.continuations.retain(|w| w.session != id);
        if count != self.quota.continuations.len() {
            self.save_limits();
        }
    }

    fn refuse_check(&mut self, id: SessionId, manual: bool) {
        self.review_wait(id);
        if manual {
            let reason = syntra_core::phrase!(
                "Could not continue. The chat changed, or its session, account, folder, model or permissions no longer match. Send a message yourself to continue.",
                "Не удалось продолжить. Чат изменился, или его сессия, аккаунт, папка, модель либо права уже не совпадают. Чтобы продолжить, отправьте сообщение сами."
            );
            self.failure(Some(id), self.local(reason));
        }
    }

    fn postpone_check(&mut self, id: SessionId) {
        if self.continuation.checks.remove(&id).is_some_and(|check| check.manual) {
            self.failure(Some(id), self.local(syntra_core::phrase!("The provider did not respond. Nothing was sent. Try again.", "Провайдер не ответил. Ничего не отправлено. Повторите попытку.")));
            return;
        }
        let (count, unchecked) = self.continuation.retries.get(&id).map_or((0, 0), |retry| (retry.count, retry.unchecked));
        if count >= RETRY_COUNT {
            self.review_wait(id);
            return;
        }
        let delay = (RETRY_FLOOR * (1 << count.min(5))).min(RETRY_CEILING);
        self.continuation.retries.insert(id, Retry { count: count + 1, unchecked, after: self.now + delay });
    }

    fn postpone_unchecked(&mut self, id: SessionId, manual: bool, missing: bool) {
        self.release_attempt(id);
        self.forget_context(id);
        self.leave_stale(id);
        if manual {
            let reason = syntra_core::phrase!("Could not check whether this session was used in another program. Nothing was sent. Try again.", "Не удалось проверить, использовалась ли эта сессия в другой программе. Ничего не отправлено. Повторите попытку.");
            self.failure(Some(id), self.local(reason));
        } else {
            let (count, unchecked) = self.continuation.retries.get(&id).map_or((0, 0), |retry| (retry.count, retry.unchecked));
            let pause = if missing { Duration::ZERO } else { UNREAD_PAUSE * (1 << unchecked.min(2)) };
            self.continuation.retries.insert(id, Retry { count, unchecked: unchecked.saturating_add(1), after: self.now + pause });
        }
        self.save_limits();
        self.reconcile_limits();
    }

    fn review_wait(&mut self, id: SessionId) {
        self.continuation.checks.remove(&id);
        self.continuation.retries.remove(&id);
        self.continuation.busy.remove(&id);
        self.continuation.attempts.remove(&id);
        if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id && w.phase != Phase::Review) {
            w.phase = Phase::Review;
            self.save_limits();
        }
    }

    pub(super) fn limit_effect(&mut self, effect: &Effect) {
        if self.quota.continuations.is_empty() {
            return;
        }
        let id = match effect {
            Effect::DeleteSession { session } | Effect::ClearSession { session, .. } | Effect::EditSession { session, edit: SessionEdit::Archived(true) | SessionEdit::Settings(_) } => *session,
            Effect::DeleteProject { project } | Effect::SaveProject(syntra_core::records::Project { id: project, archived: true, .. }) => {
                let ids: Vec<_> = self
                    .quota
                    .continuations
                    .iter()
                    .filter_map(|w| {
                        let meta = self.sessions.get(&w.session).map(|s| &s.meta).or_else(|| self.saved.get(&w.session).map(|p| &p.0))?;
                        (meta.project == *project).then_some(w.session)
                    })
                    .collect();
                for id in ids {
                    self.forget_wait(id);
                }
                return;
            }
            _ => return,
        };
        if matches!(effect, Effect::DeleteSession { .. } | Effect::ClearSession { .. }) {
            self.forget_wait(id);
        } else {
            self.replace_wait(id);
        }
    }

    pub(super) fn suspend_check(&mut self, id: SessionId) {
        self.continuation.checks.remove(&id);
        if self.continuation.attempts.get(&id).is_some_and(|a| !a.sent) {
            self.release_attempt(id);
            self.save_limits();
            self.reconcile_limits();
        }
    }

    pub(super) fn replace_wait(&mut self, id: SessionId) {
        if !self.continuation.attempts.get(&id).is_some_and(|a| a.sent) || self.wait(id).is_some_and(|w| w.phase == Phase::Review) {
            self.forget_wait(id);
        }
    }

    pub(super) fn limit_signal(&mut self, id: SessionId, conn: ConnectionId, limit: UsageLimit) {
        if self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.during(&limit.turn) && !s.meta.provider.uses_acp()) {
            self.continuation.signals.insert(id, (conn, limit));
        }
    }

    pub(super) fn continuation_rejected(&mut self, id: SessionId, key: &NativeId) {
        if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.continuation_key.as_ref() == Some(key)) {
            s.continuation_key = None;
        }
        if self.continuation.attempts.get(&id).is_some_and(|a| &a.key == key) {
            self.review_wait(id);
        }
    }

    pub(super) fn internal_echo(&self, id: SessionId, event: &AgentEvent) -> bool {
        matches!(event,AgentEvent::UserMessage{key,text,..} if self.continuation.attempts.get(&id).is_some_and(|a| a.key==*key || text.as_ref()==CONTINUE_INSTRUCTION))
    }

    fn sent_attempt(&mut self, id: SessionId, conn: ConnectionId) -> Option<&mut Attempt> {
        self.continuation.attempts.get_mut(&id).filter(|a| a.sent && a.connection == conn)
    }

    fn confirm_continuation(&mut self, id: SessionId, turn: &NativeId) {
        let Some(a) = self.continuation.attempts.get_mut(&id).filter(|a| !a.confirmed) else { return };
        a.turn = Some(turn.clone());
        a.confirmed = true;
        if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
            w.phase = Phase::Running;
            let text = self.local(syntra_core::phrase!("Continued after the usage limit", "Работа продолжена после лимита"));
            self.apply(id, Scope::Foreground, AgentEvent::Notice { severity: Severity::Info, text, detail: Some(CONTINUE_INSTRUCTION.into()) });
            self.save_limits();
        }
    }

    pub(super) fn continuation_unconfirmed(&mut self, id: SessionId, key: &NativeId) {
        if !self.continuation.attempts.get(&id).is_some_and(|a| a.sent && !a.confirmed && a.key == *key) {
            return;
        }
        if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id && w.phase == Phase::Dispatching) {
            w.phase = Phase::Review;
            self.save_limits();
        }
    }

    pub(super) fn continuation_answered(&mut self, id: SessionId, conn: ConnectionId, key: &NativeId, turn: &str) {
        let running = self.sessions.get(&id).is_some_and(|s| s.during(&turn.into()));
        if !running && self.sent_attempt(id, conn).is_some_and(|a| !a.confirmed && a.key == *key) && self.wait(id).is_some_and(|w| w.phase == Phase::Dispatching) {
            self.forget_wait(id);
        }
    }

    pub(super) fn limit_event(&mut self, id: SessionId, conn: ConnectionId, event: &AgentEvent) -> Option<Interruption> {
        match event {
            AgentEvent::TurnStarted { turn, origin } if self.sessions.get(&id).is_some_and(|s| !s.during(turn)) => match (self.sent_attempt(id, conn), origin) {
                (Some(a), TurnOrigin::User { message }) if *message == a.key => self.confirm_continuation(id, turn),
                (Some(a), TurnOrigin::Unknown) => a.turn = Some(turn.clone()),
                (Some(_), TurnOrigin::Worker { .. }) => {}
                _ => self.forget_wait(id),
            },
            AgentEvent::UserTurnConfirmed { turn, message } if self.sessions.get(&id).is_some_and(|s| s.during(turn)) => match self.sent_attempt(id, conn) {
                Some(a) if a.key == *message => self.confirm_continuation(id, turn),
                Some(a) if a.turn.as_ref() == Some(turn) => self.forget_wait(id),
                _ => {}
            },
            AgentEvent::BackgroundTurn { turn, .. } => {
                if let Some(a) = self.sent_attempt(id, conn).filter(|a| a.turn.as_ref() == Some(turn)) {
                    a.turn = None;
                }
            }
            AgentEvent::MessageAccepted { key } => {
                let until = self.now + TURN_WAIT;
                if let Some(a) = self.sent_attempt(id, conn).filter(|a| !a.confirmed && a.key == *key) {
                    a.accepted = Some(until);
                }
            }
            AgentEvent::MessageUnconfirmed { key } => self.continuation_unconfirmed(id, key),
            AgentEvent::TurnEnded { turn, outcome } if self.sessions.get(&id).is_some_and(|s| s.during(turn)) => {
                let signal = self.continuation.signals.remove(&id).filter(|(source, l)| *source == conn && &l.turn == turn && matches!(outcome, TurnOutcome::Failed { .. }));
                let until = self.now + TURN_WAIT;
                let unresolved = self.sent_attempt(id, conn).is_some_and(|a| {
                    a.accepted = a.accepted.map(|_| until);
                    !a.confirmed
                });
                if unresolved && (signal.is_none() || self.sent_attempt(id, conn).is_some_and(|a| a.turn.take().is_none())) {
                    return None;
                }
                let attempt = self.continuation.attempts.remove(&id);
                let attempted = attempt.is_some();
                if attempted {
                    self.forget_wait(id);
                }
                if let Some(a) = attempt.filter(|_| unresolved) {
                    self.continuation.attempts.insert(id, a);
                }
                let (_, mut limit) = signal?;
                let s = self.sessions.get(&id)?;
                let status = s.state.status();
                let ready = status.ready.as_ref()?;
                if status.turn.as_ref().is_none_or(|t| matches!(t.origin, TurnOrigin::Worker { .. }) || s.was_stopped(conn, &t.id)) {
                    return None;
                }
                let scope = s.scope();
                let account = self.processes.get(&conn)?.adapter.continuation_account();
                let applied = status.applied.clone().unwrap_or_else(|| ready.settings.clone());
                let model = status.effective_model.clone().or_else(|| applied.model.clone());
                let uncertain = status.turn.as_ref().is_some_and(|t| s.state.transcript().live().any(|b| matches!(&b.body, Body::Work(g) if g.operations.iter().any(|op| op.started_ms >= t.started_ms && op.result.status == OperationStatus::Unknown))));
                if uncertain || !safe(s) || account.is_none() || limit.account.is_none() || !ready.capabilities.resume || s.meta.archived || applied.permissions != s.meta.settings.permissions || s.meta.history.issue.is_some() {
                    limit.resumable = false;
                }
                limit.resets_at_ms = limit.resets_at_ms.filter(|ms| *ms > self.ms && *ms <= self.ms.saturating_add(366 * 86400000));
                let phase = Interruption::new_phase(self.settings.limit_policy, limit.resumable && !attempted, limit.resets_at_ms.is_some() || !limit.windows.is_empty());
                return Some(Interruption {
                    session: id,
                    generation: NativeId::unique(),
                    limit,
                    phase,
                    scope,
                    account,
                    external: ready.external_id.clone(),
                    workspace: s.meta.workspace,
                    root: s.meta.root.clone(),
                    facts: s.meta.facts.clone(),
                    settings: s.meta.settings.clone(),
                    applied,
                    model,
                    version: ready.provider_version.clone(),
                    executable: ready.executable.clone(),
                    interrupted_ms: self.ms,
                    blocks: 0,
                    mark: None,
                    busy: false,
                });
            }
            _ => {}
        }
        None
    }

    pub(super) fn interrupted(&mut self, mut wait: Interruption) {
        let id = wait.session;
        if self.wait(id).is_some() {
            return;
        }
        if self.quota.continuations.len() >= MAX_INTERRUPTED {
            self.failure(Some(id), self.local(syntra_core::phrase!("Too many interrupted chats. Continue manually.", "Слишком много приостановленных чатов. Продолжите вручную.")));
            return;
        }
        let Some(s) = self.sessions.get(&id) else { return };
        wait.blocks = s.state.transcript().len() as u32;
        let rejected = wait.phase == Phase::Review && wait.limit.resumable;
        let scope = wait.scope.clone();
        let resumable = wait.limit.resumable;
        self.quota.continuations.push(wait);
        if resumable {
            self.mark_session(id);
        }
        self.emit(Update::Quota(self.quota.clone()));
        self.publish_one(id);
        self.commit_session(id);
        self.write(Write::Quota(self.quota.clone()));
        if rejected && self.settings.limit_policy != LimitPolicy::Nothing {
            self.read_usage(scope, true);
        }
    }
}

impl Engine {
    pub(super) fn continuation_lost(&mut self, id: SessionId, conn: ConnectionId) {
        if self.continuation.signals.get(&id).is_some_and(|(c, _)| *c == conn) {
            self.continuation.signals.remove(&id);
        }
        if self.continuation.attempts.get(&id).is_some_and(|a| a.connection == conn) {
            self.review_wait(id);
        } else if self.continuation.checks.get(&id).is_some_and(|c| c.asked.is_some_and(|(source, _)| source == conn)) && self.closing.is_none() {
            self.postpone_check(id);
        }
    }

    pub(super) fn choose_limit(&mut self, id: SessionId, key: NativeId, choice: LimitChoice) {
        let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id && w.generation == key) else { return };
        match choice {
            LimitChoice::Schedule if w.phase == Phase::Question && self.settings.limit_policy != LimitPolicy::Nothing && w.limit.resumable && (w.limit.resets_at_ms.is_some() || !w.limit.windows.is_empty()) => {
                w.phase = Phase::Consented;
            }
            LimitChoice::Cancel if w.phase == Phase::Question || w.phase.scheduled() || w.phase == Phase::Dispatching && self.continuation.attempts.get(&id).is_some_and(|a| !a.sent) => {
                self.continuation.attempts.remove(&id);
                w.phase = Phase::Paused;
                self.continuation.checks.remove(&id);
                self.continuation.retries.remove(&id);
                self.continuation.busy.remove(&id);
            }
            LimitChoice::Refresh => {
                let scope = w.scope.clone();
                self.check_usage(scope.clone(), self.quota.profile(&scope), ids::ConnectionId::fresh().0);
                return;
            }
            LimitChoice::Resume if (matches!(w.phase, Phase::Question | Phase::Paused | Phase::Review) || w.phase.scheduled() && w.limit.resets_at_ms.is_none()) && w.limit.resumable && !self.continuation.checks.contains_key(&id) => {
                self.begin_check(id, true);
                return;
            }
            _ => return,
        }
        self.save_limits();
    }

    fn due(&self, w: &Interruption) -> Option<Instant> {
        if let Some(check) = self.continuation.checks.get(&w.session) {
            return Some(check.until);
        }
        if !w.phase.scheduled() || self.sessions.get(&w.session).is_some_and(|s| s.pending.is_some()) {
            return None;
        }
        let retry = self.continuation.retries.get(&w.session).map(|retry| retry.after);
        let busy = self.continuation.busy.get(&w.session).map(|busy| busy.after);
        let retry = retry.max(busy);
        let at = w.limit.resets_at_ms.or_else(|| (retry.is_some() || self.continuation.available.contains(&w.session)).then_some(self.ms))?;
        let delay = at.saturating_sub(self.ms).clamp(0, 60000);
        let due = self.now + Duration::from_millis(delay as u64);
        let due = retry.map_or(due, |after| due.max(after));
        Some(w.account.and_then(|tag| self.continuation.stagger.get(&(w.scope.provider, tag))).map_or(due, |until| due.max(*until)))
    }

    pub(super) fn continuation_deadline(&self) -> Option<Instant> {
        let looks = self.continuation.attempts.values().filter_map(|a| Some(a.look.as_ref()?.1));
        let accepted = self.unnamed().map(|(_, _, until)| until);
        self.quota.continuations.iter().filter_map(|w| self.due(w)).chain(looks).chain(accepted).min()
    }

    fn unnamed(&self) -> impl Iterator<Item = (SessionId, &NativeId, Instant)> {
        let idle = |id| self.sessions.get(id).is_some_and(|s| s.state.status().turn.is_none()) && self.wait(*id).is_some_and(|w| w.phase == Phase::Dispatching);
        self.continuation.attempts.iter().filter(move |(id, a)| !a.confirmed && idle(id)).filter_map(|(id, a)| Some((*id, &a.key, a.accepted?)))
    }

    pub(super) fn resume_due(&mut self) {
        if self.quota.continuations.is_empty() {
            return;
        }
        self.continuation.stagger.retain(|_, until| *until > self.now);
        let unnamed: Vec<_> = self.unnamed().filter(|(_, _, until)| *until <= self.now).map(|(id, key, _)| (id, key.clone())).collect();
        for (id, key) in unnamed {
            self.continuation_unconfirmed(id, &key);
        }
        let late: Vec<_> = self.continuation.attempts.iter().filter_map(|(id, a)| a.look.as_ref().filter(|(_, until)| *until <= self.now).map(|(token, _)| (*id, token.clone()))).collect();
        for (id, token) in late {
            self.looked(id, &token, import::Look::default());
        }
        let ids: Vec<_> = self.quota.continuations.iter().filter(|w| self.continuation.checks.contains_key(&w.session) || self.due(w).is_some_and(|due| due <= self.now)).map(|w| w.session).collect();
        for id in ids {
            if self.continuation.checks.contains_key(&id) {
                self.advance_check(id);
            } else if self.wait(id).is_some_and(|w| self.due(w).is_some_and(|due| due <= self.now)) {
                self.begin_check(id, false);
            }
        }
    }

    fn begin_check(&mut self, id: SessionId, manual: bool) {
        self.continuation.available.remove(&id);
        let Some(w) = self.wait(id) else { return };
        if !w.limit.resumable || !self.settings.enabled(w.scope.provider) || !self.settings.accepts_login(&w.scope) || self.settings.hidden_logins.contains(&w.scope) || self.closing.is_some() || self.storage.clearing(id) || self.storage.deleting(id) {
            self.refuse_check(id, manual);
            return;
        }
        if self.signing_in(&w.scope) || self.updating(w.scope.provider, &w.scope.target) {
            self.continuation.checks.insert(id, Check { until: self.now, asked: None, look: None, seen: None, manual });
            self.postpone_check(id);
            return;
        }
        if !self.sessions.contains_key(&id) {
            let Some((meta, _)) = self.saved.get(&id).filter(|(m, _)| w.matches(m)) else {
                self.refuse_check(id, manual);
                return;
            };
            self.open(meta.clone(), Open::Resume(w.external.clone()));
        }
        let Some(w) = self.wait(id) else { return };
        if !self.sessions.get(&id).is_some_and(|s| w.matches(&s.meta) && safe(s) && s.state.status().turn.is_none()) {
            self.refuse_check(id, manual);
            return;
        }
        if let Some(tag) = w.account {
            self.continuation.stagger.insert((w.scope.provider, tag), self.now + Duration::from_secs(2));
        }
        self.continuation.checks.insert(id, Check { until: self.now + CHECK_TIMEOUT, asked: None, look: None, seen: None, manual });
        self.advance_check(id);
    }

    fn unconfirmed(&self, conn: ConnectionId) -> bool {
        self.processes.get(&conn).is_some_and(|p| p.adapter.account_unconfirmed())
    }

    fn verified(&self, w: &Interruption, conn: ConnectionId) -> bool {
        self.suitable(w, conn) && self.processes.get(&conn).is_some_and(|p| p.adapter.continuation_account() == w.account)
    }

    fn suitable(&self, w: &Interruption, conn: ConnectionId) -> bool {
        let Some(s) = self.sessions.get(&w.session) else { return false };
        let Some(p) = self.processes.get(&conn) else { return false };
        let status = s.state.status();
        let Some(ready) = status.ready.as_ref() else { return false };
        self.closing.is_none()
            && w.matches(&s.meta)
            && w.limit.resumable
            && safe(s)
            && !self.reviews.contains_key(&w.session)
            && !self.storage.deleting(w.session)
            && !self.storage.clearing(w.session)
            && self.settings.enabled(w.scope.provider)
            && self.settings.accepts_login(&w.scope)
            && !self.settings.hidden_logins.contains(&w.scope)
            && !self.signing_in(&w.scope)
            && !self.updating(w.scope.provider, &w.scope.target)
            && s.connection() == Some(conn)
            && status.link == Link::Ready
            && status.turn.is_none()
            && status.effective_model.as_ref().is_none_or(|m| Some(m) == w.model.as_ref())
            && status.applied.as_ref() == Some(&w.applied)
            && ready.external_id == w.external
            && ready.capabilities.resume
            && ready.cwd == w.root.path.as_ref()
            && ready.executable == w.executable
            && w.account.is_some()
            && p.account_error(s.meta.history.account).is_none()
            && p.scope == w.scope
    }

    fn advance_check(&mut self, id: SessionId) {
        let Some(c) = self.continuation.checks.get(&id) else { return };
        if self.now >= c.until {
            match c.look.clone() {
                Some(token) => self.looked(id, &token, import::Look::default()),
                None => self.postpone_check(id),
            }
            return;
        }
        if c.seen.is_none() {
            if c.look.is_none() {
                let look = self.look_at(id);
                if let Some(c) = self.continuation.checks.get_mut(&id) {
                    c.look = look;
                }
            }
            return;
        }
        if c.asked.is_some() {
            return;
        }
        let Some(s) = self.sessions.get(&id) else {
            self.review_wait(id);
            return;
        };
        if s.state.status().link == Link::Connecting {
            return;
        }
        let Some(conn) = s.connection() else {
            self.postpone_check(id);
            return;
        };
        let Some(w) = self.wait(id) else { return };
        if !c.manual && !self.refresh_free(&w.scope) {
            return;
        }
        if self.updating(w.scope.provider, &w.scope.target) {
            self.postpone_check(id);
            return;
        }
        let unconfirmed = self.unconfirmed(conn);
        if !(self.verified(w, conn) || unconfirmed && self.suitable(w, conn)) {
            self.refuse_check(id, c.manual);
            return;
        }
        let scope = w.scope.clone();
        if c.manual {
            if unconfirmed {
                self.postpone_check(id);
                self.read_on(scope, true, Some(conn));
            } else {
                self.reserve(id, conn);
            }
            return;
        }
        if let Some(c) = self.continuation.checks.get_mut(&id) {
            c.asked = Some((conn, self.ms));
        }
        self.read_on(scope, true, Some(conn));
    }

    pub(super) fn limit_observation(&mut self, conn: ConnectionId, scope: &QuotaScope, seen: QuotaObservation) {
        let ids: Vec<_> = self.quota.continuations.iter().filter(|w| w.scope == *scope && !matches!(w.phase, Phase::Review | Phase::Running)).map(|w| w.session).collect();
        for id in ids {
            let Some(w) = self.wait(id) else { continue };
            let asked = match seen.coverage {
                QuotaCoverage::Full { asked_ms } => Some(asked_ms),
                _ => None,
            };
            let current = self.continuation.checks.get(&id).and_then(|c| c.asked).is_some_and(|(source, at)| source == conn && asked == Some(at));
            if !current && asked.is_some_and(|ms| ms < w.interrupted_ms) {
                continue;
            }
            let observed = &seen;
            if observed.account.is_none() && !current && !matches!(observed.availability, QuotaAvailability::SignedOut | QuotaAvailability::Unsupported) {
                continue;
            }
            if matches!(&observed.availability, QuotaAvailability::Failed { .. }) && (observed.account.is_none() || observed.account == w.limit.account) {
                if current {
                    self.postpone_check(id);
                }
                continue;
            }
            let result = w.limit.assess(scope.provider, w.model.as_deref(), observed, self.ms);
            match result {
                LimitState::Waiting(at) if w.phase != Phase::Dispatching => {
                    if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
                        w.busy = false;
                        w.limit.resets_at_ms = Some(if asked.is_none() { at.max(w.limit.resets_at_ms.unwrap_or(at)) } else { at });
                        w.limit.remember_windows(scope.provider, w.model.as_deref(), observed);
                    }
                    self.continuation.available.remove(&id);
                    self.continuation.checks.remove(&id);
                    self.continuation.retries.remove(&id);
                    self.continuation.busy.remove(&id);
                }
                LimitState::Available if current && self.unconfirmed(conn) => self.postpone_check(id),
                LimitState::Available if current && w.phase.scheduled() && w.limit.resets_at_ms.is_none_or(|ms| ms <= self.ms) => self.reserve(id, conn),
                LimitState::Available if w.phase.scheduled() && w.limit.resets_at_ms.is_none() && asked.is_some_and(|ms| ms > w.interrupted_ms) => {
                    self.continuation.available.insert(id);
                }
                LimitState::Available => {}
                LimitState::Unknown if w.phase != Phase::Dispatching && observed.availability == QuotaAvailability::Reported && observed.buckets.iter().any(|b| w.limit.matches_window(scope.provider, w.model.as_deref(), &b.id) && b.status == BucketStatus::Exhausted) => {
                    if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
                        w.limit.remember_windows(scope.provider, w.model.as_deref(), observed);
                        w.busy = false;
                        w.limit.resets_at_ms = None;
                    }
                    self.continuation.available.remove(&id);
                    self.continuation.checks.remove(&id);
                    self.continuation.retries.remove(&id);
                    self.continuation.busy.remove(&id);
                }
                LimitState::Unknown if asked.is_none() && !observed.buckets.iter().any(|b| w.limit.matches_window(scope.provider, w.model.as_deref(), &b.id) && b.status == BucketStatus::Exhausted) => {}
                LimitState::Unknown if !current && !w.phase.scheduled() && w.phase != Phase::Dispatching => {}
                _ => self.review_wait(id),
            }
        }
    }

    fn mark_session(&mut self, id: SessionId) {
        let Some(w) = self.wait(id) else { return };
        let Some(probe) = self.facts.get(&w.scope.target).map(|facts| import::Probe::mark(w, &facts.home, self.now)) else { return };
        let _ = self.probe_session(probe);
    }

    fn look_at(&mut self, id: SessionId) -> Option<NativeId> {
        let target = self.wait(id)?.scope.target.clone();
        if !self.hosts.get(&target).is_some_and(|host| host.ready) {
            self.connect(target);
            return None;
        }
        let token = NativeId::unique();
        let probe = import::Probe::look(self.wait(id)?, &self.facts.get(&target)?.home, token.clone(), self.now);
        self.probe_session(probe).is_ok().then_some(token)
    }

    pub(super) fn session_checked(&mut self, probe: &import::Probe, finding: import::Finding) {
        let id = probe.session;
        let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id && w.generation == probe.generation) else { return };
        match (finding, probe.token()) {
            (import::Finding::Marked(mark), _) if self.now.saturating_duration_since(probe.started) <= CHECK_TIMEOUT && w.mark.is_none() => {
                w.mark = Some(mark);
                self.save_limits();
            }
            (import::Finding::Looked(look), Some(token)) => self.looked(id, token, look),
            _ => {}
        }
    }

    pub(super) fn looked(&mut self, id: SessionId, token: &NativeId, look: import::Look) {
        let first = self.continuation.checks.get(&id).filter(|c| c.look.as_ref() == Some(token)).map(|c| (c.manual, None));
        let last = || self.continuation.attempts.get(&id).filter(|a| a.look.as_ref().is_some_and(|(key, _)| key == token)).map(|a| (a.manual, Some(a.seen)));
        let Some((manual, seen)) = first.or_else(last) else { return };
        let unreadable = self.continuation.retries.get(&id).is_some_and(|retry| retry.unchecked >= CHANGED_CHECKS);
        if !self.sessions.get(&id).is_some_and(|s| safe(s) && s.state.status().turn.is_none()) {
            self.refuse_check(id, manual);
        } else if self.occupied(id, &look) {
            self.wait_for_session(id, manual);
        } else if look.prompts > 0 && !(manual && look.records.is_empty()) {
            self.take_over(id, look.records);
        } else if seen.is_some_and(|seen| !seen.confirmed_by(&look) && (seen.checked || !manual && !look.missing && !unreadable)) {
            self.postpone_unchecked(id, manual, look.missing);
        } else if seen.is_some_and(|seen| seen.confirmed_by(&look) && look.steps != seen.steps) && self.continuation.busy.get(&id).is_none_or(|busy| busy.count < CHANGED_CHECKS) {
            self.wait_for_session(id, manual);
        } else if seen.is_some() {
            self.send_continuation(id);
        } else {
            self.join_session(id, Seen { steps: look.steps, checked: look.checked && !unreadable });
        }
    }

    #[cfg(test)]
    pub(super) fn looks(&self) -> Vec<(SessionId, NativeId)> {
        let first = self.continuation.checks.iter().filter_map(|(id, c)| Some((*id, c.look.clone()?)));
        let last = self.continuation.attempts.iter().filter_map(|(id, a)| Some((*id, a.look.clone()?.0)));
        first.chain(last).collect()
    }

    fn occupied(&mut self, id: SessionId, look: &import::Look) -> bool {
        let limit = match look.turn {
            Some(Turn::Open) => QUIET_OPEN,
            Some(Turn::Unclear) => QUIET_UNCLEAR,
            _ if look.torn => QUIET_UNCLEAR,
            _ => return false,
        };
        let local = self.wait(id).is_some_and(|w| w.scope.target.is_local());
        let idle = if local { self.ms.saturating_sub(look.modified_ms).max(0) } else { 0 };
        let busy = self.continuation.busy.entry(id).or_insert(Busy { stamp: look.stamp, since: self.now, count: 0, after: self.now });
        if busy.stamp != look.stamp {
            busy.stamp = look.stamp;
            busy.since = self.now;
        }
        self.now.saturating_duration_since(busy.since).max(Duration::from_millis(idle as u64)) < limit
    }

    fn release_attempt(&mut self, id: SessionId) {
        if let Some(a) = self.continuation.attempts.remove(&id) {
            if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
                w.phase = a.authorization;
            }
        }
    }

    fn wait_for_session(&mut self, id: SessionId, manual: bool) {
        self.continuation.checks.remove(&id);
        self.release_attempt(id);
        if manual {
            let reason = syntra_core::phrase!("This session is in use in another program. Nothing was sent. Wait until it finishes and try again.", "Эта сессия сейчас занята в другой программе. Ничего не отправлено. Дождитесь, пока она закончит, и повторите.");
            self.failure(Some(id), self.local(reason));
        } else {
            let busy = self.continuation.busy.entry(id).or_insert(Busy { stamp: 0, since: self.now, count: 0, after: self.now });
            busy.after = self.now + (BUSY_FLOOR * (1 << busy.count.min(5))).min(BUSY_CEILING);
            busy.count = busy.count.saturating_add(1);
            if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
                w.busy = true;
            }
        }
        self.save_limits();
        self.reconcile_limits();
    }

    fn join_session(&mut self, id: SessionId, seen: Seen) {
        if let Some(c) = self.continuation.checks.get_mut(&id) {
            c.look = None;
            c.seen = Some(seen);
            c.until = self.now + CHECK_TIMEOUT;
        }
        if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id && w.busy) {
            w.busy = false;
            self.save_limits();
        }
        if seen.steps > 0 || !seen.checked {
            self.forget_context(id);
            self.leave_stale(id);
        }
        if self.sessions.get(&id).is_some_and(|s| s.connection().is_none()) {
            self.reconnect(id);
        }
        self.advance_check(id);
    }

    fn forget_context(&mut self, id: SessionId) {
        self.apply(id, Scope::Foreground, AgentEvent::ContextUnavailable);
        if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.meta.history.context.is_some()) {
            Arc::make_mut(&mut s.meta.history).context = None;
            self.save_history(id);
        }
    }

    fn take_over(&mut self, id: SessionId, records: Vec<(i64, syntra_core::history::Record)>) {
        self.continuation.checks.remove(&id);
        self.release_attempt(id);
        self.forget_context(id);
        self.leave_stale(id);
        if records.is_empty() {
            self.continuation.retries.remove(&id);
            self.continuation.busy.remove(&id);
            if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
                w.phase = Phase::Paused;
            }
            self.save_limits();
            let reason = syntra_core::phrase!(
                "This session was continued outside Syntra, so nothing was sent. The new messages could not be shown here. To go on, press “Continue now”.",
                "Эту сессию продолжили вне Syntra, поэтому ничего не отправлено. Показать новые сообщения здесь не удалось. Чтобы продолжить, нажмите «Продолжить сейчас»."
            );
            self.failure(Some(id), self.local(reason));
            return;
        }
        for (index, (at, mut record)) in records.into_iter().enumerate() {
            self.local_record(&mut record);
            if let Some(s) = self.sessions.get_mut(&id) {
                s.state.import_record_in(Scope::Foreground, at, record);
            }
            if index % 256 == 255 {
                self.publish_one(id);
            }
        }
        let note = self.local(syntra_core::phrase!("This session was continued outside Syntra. The new messages are shown above. Syntra sent nothing.", "Эту сессию продолжили вне Syntra. Новые сообщения показаны выше. Syntra ничего не отправила."));
        if let Some(s) = self.sessions.get_mut(&id) {
            s.state.finish_import();
            s.state.note(self.ms, &note);
        }
        self.publish_one(id);
        self.commit_session(id);
        self.forget_wait(id);
    }

    fn reserve(&mut self, id: SessionId, conn: ConnectionId) {
        if self.unconfirmed(conn) {
            self.postpone_check(id);
            return;
        }
        let Some(check) = self.continuation.checks.remove(&id) else { return };
        let Some(w) = self.wait(id) else { return };
        if !self.verified(w, conn) || !check.manual && (!w.phase.scheduled() || w.phase.reconcile(self.settings.limit_policy) != w.phase) {
            self.refuse_check(id, check.manual);
            return;
        }
        let key = NativeId::unique();
        let authorization = w.phase;
        self.continuation.attempts.insert(id, Attempt { connection: conn, key: key.clone(), authorization, look: None, seen: check.seen.unwrap_or_default(), manual: check.manual, sent: false, turn: None, confirmed: false, accepted: None });
        if let Some(w) = self.quota.continuations.iter_mut().find(|w| w.session == id) {
            w.phase = Phase::Dispatching;
            w.busy = false;
        }
        self.write(Write::Reserve(id, key, self.quota.clone()));
        self.emit(Update::Quota(self.quota.clone()));
    }

    pub(super) fn allow_continuation_line(&mut self, id: SessionId, conn: ConnectionId, key: &NativeId) -> bool {
        let Some(s) = self.sessions.get(&id) else { return false };
        if s.continuation_key.as_ref() != Some(key) {
            return true;
        }
        let allowed = self.wait(id).is_some_and(|w| w.phase == Phase::Dispatching && self.verified(w, conn))
            && self.continuation.attempts.get(&id).is_some_and(|a| a.connection == conn && a.key == *key && !a.sent && a.authorization.reconcile(self.settings.limit_policy) == a.authorization);
        if let Some(s) = self.sessions.get_mut(&id) {
            s.continuation_key = None;
        }
        if allowed {
            if let Some(a) = self.continuation.attempts.get_mut(&id) {
                a.sent = true;
            }
        } else if self.wait(id).is_some_and(|w| w.phase == Phase::Dispatching) {
            self.review_wait(id);
        }
        allowed
    }

    pub(super) fn reserved(&mut self, id: SessionId, key: NativeId, success: bool) {
        let Some(a) = self.continuation.attempts.get(&id).filter(|a| a.key == key && a.look.is_none() && !a.sent) else { return };
        let manual = a.manual;
        if !success {
            self.review_wait(id);
        } else if let Some(token) = self.look_at(id) {
            if let Some(a) = self.continuation.attempts.get_mut(&id) {
                a.look = Some((token, self.now + CHECK_TIMEOUT));
            }
        } else {
            self.wait_for_session(id, manual);
        }
    }

    fn send_continuation(&mut self, id: SessionId) {
        let Some(a) = self.continuation.attempts.get_mut(&id).filter(|a| !a.sent) else { return };
        a.look = None;
        let conn = a.connection;
        let key = a.key.clone();
        let Some(a) = self.continuation.attempts.get(&id) else { return };
        let Some(w) = self.wait(id) else { return };
        if a.authorization.scheduled() && w.phase == Phase::Dispatching && self.unconfirmed(conn) {
            self.release_attempt(id);
            self.postpone_check(id);
            self.save_limits();
            self.reconcile_limits();
            return;
        }
        if w.phase != Phase::Dispatching || a.authorization.reconcile(self.settings.limit_policy) != a.authorization || !self.verified(w, conn) || a.authorization.scheduled() && w.limit.resets_at_ms.is_some_and(|at| at > self.ms) {
            self.review_wait(id);
            return;
        }
        let settings = w.applied.clone();
        if let Some(s) = self.sessions.get_mut(&id) {
            s.continuation_key = Some(key.clone());
            s.permitted = Some(key.clone());
            s.waiting = Some(key.clone());
            s.unconfirmed = Some(queue::Unconfirmed::new(key.clone()));
        }
        let now = self.ms;
        self.call(conn, |a, out| a.command(now, id, AgentCommand::Send { message: key, text: CONTINUE_INSTRUCTION.into(), attachments: Vec::new(), settings }, out));
    }
}
