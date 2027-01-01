use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use syntra_core::quota::{QuotaProfile, REFRESH_FLOOR_MS};

const TIMEOUT: Duration = Duration::from_secs(15);
const FLOOR: Duration = Duration::from_millis(REFRESH_FLOOR_MS as u64);

pub(super) struct Refresh {
    last: Instant,
    last_read_ms: Option<i64>,
    failures: u8,
    automatic: Option<u64>,
    flight: Option<(ConnectionId, i64, Instant)>,
    shared_with: Option<QuotaScope>,
    obsolete: Option<(ConnectionId, i64)>,
    probe: Option<ConnectionId>,
}

impl Refresh {
    fn new(now: Instant) -> Self {
        Self { last: now, last_read_ms: None, failures: 0, automatic: None, flight: None, shared_with: None, obsolete: None, probe: None }
    }

    fn cancel(&mut self, now: Instant) {
        if let Some((id, asked, _)) = self.flight.take() {
            self.obsolete = Some((id, asked));
        }
        self.last = now;
        self.failures = self.failures.saturating_add(1);
    }

    fn retry_after(&self) -> Duration {
        if self.failures == 0 {
            Duration::ZERO
        } else {
            FLOOR * (1 << (self.failures - 1).min(6))
        }
    }

    fn due(&self, scope: &QuotaScope, minutes: u8) -> Instant {
        let mut hash = DefaultHasher::new();
        scope.hash(&mut hash);
        self.last.hash(&mut hash);
        let jitter = Duration::from_millis(hash.finish() % 15_000);
        self.last + Duration::from_secs(u64::from(minutes) * 60).max(self.retry_after()) + jitter
    }
}

impl Engine {
    fn usage_launcher(&self, p: &Process) -> bool {
        p.scope.provider != ProviderKind::ANTIGRAVITY || p.agy_override.as_deref() == self.settings.provider_path(p.scope.provider, &p.scope.target)
    }

    fn usage_available(&self, scope: &QuotaScope) -> bool {
        matches!(scope.provider, ProviderKind::Claude | ProviderKind::Codex | ProviderKind::ANTIGRAVITY)
            && self.settings.enabled(scope.provider)
            && !self.updating(scope.provider, &scope.target)
            && self.settings.accepts_login(scope)
            && !self.settings.hidden_logins.contains(scope)
            && self.closing.is_none()
            && (scope.target.is_local() || self.hosts.get(&scope.target).is_some_and(|host| host.ready))
            && !self.quota.entry(scope).is_some_and(|q| matches!(q.availability, QuotaAvailability::SignedOut | QuotaAvailability::Unsupported))
    }

    pub(super) fn check_usage(&mut self, scope: QuotaScope, profile: QuotaProfile, request: u64) {
        if !self.usage_available(&scope) || profile != self.quota.profile(&scope) || self.checks.contains_key(&scope) || self.refresh.get(&scope).is_some_and(|r| r.flight.is_none() && self.now < r.last + r.retry_after()) {
            self.emit(Update::QuotaChecked { request, success: false });
            return;
        }
        self.checks.insert(scope.clone(), (request, self.now + TIMEOUT));
        if self.refresh.get(&scope).is_some_and(|state| state.flight.is_some()) {
            return;
        }
        if let Some(entry) = self.quota.entry(&scope) {
            if let Some(peer) = self.quota.entries().iter().find(|peer| self.refresh.get(&peer.scope).is_some_and(|r| r.flight.is_some()) && entry.equivalent(peer)) {
                self.refresh.entry(scope).or_insert_with(|| Refresh::new(self.now)).shared_with = Some(peer.scope.clone());
                return;
            }
        }
        if self.processes.values().any(|p| p.scope == scope && self.usage_launcher(p) && p.can_refresh() && !p.signed_out) {
            self.read_usage(scope, true);
        } else if !self.processes.values().any(|p| p.scope == scope && self.usage_launcher(p)) {
            self.start(scope, None);
        }
    }

    fn usage_done(&mut self, scope: &QuotaScope, success: bool) {
        if let Some(state) = self.refresh.get_mut(scope) {
            state.shared_with = None;
        }
        let joined: Vec<_> = self
            .refresh
            .iter_mut()
            .filter(|(_, r)| r.shared_with.as_ref() == Some(scope))
            .map(|(key, r)| {
                r.shared_with = None;
                key.clone()
            })
            .collect();
        for key in joined {
            if let Some((request, _)) = self.checks.remove(&key) {
                let equivalent = self.quota.entry(scope).zip(self.quota.entry(&key)).is_some_and(|(a, b)| a.equivalent(b));
                self.emit(Update::QuotaChecked { request, success: success && equivalent });
            }
            self.read_waiting_probe(&key);
        }
        if let Some(request) = self.refresh.get_mut(scope).and_then(|state| state.automatic.take()) {
            self.emit(Update::QuotaChecked { request, success });
        }
        if let Some((request, _)) = self.checks.remove(scope) {
            self.emit(Update::QuotaChecked { request, success });
        }
        if !success {
            if let Some(state) = self.refresh.get(scope).filter(|r| r.failures > 0) {
                self.emit(Update::QuotaCooldown { scope: scope.clone(), until: state.last + state.retry_after() });
            }
        }
        self.read_waiting_probe(scope);
    }

    fn read_waiting_probe(&mut self, scope: &QuotaScope) {
        let Some(conn) = self.refresh.get_mut(scope).filter(|r| r.flight.is_none() && r.shared_with.is_none()).and_then(|r| r.probe.take()) else { return };
        if self.processes.get(&conn).is_some_and(|p| p.catalog_owner && p.probe_until.is_some()) {
            self.read_probe(conn, scope.clone());
        }
    }

    fn read_probe(&mut self, conn: ConnectionId, scope: QuotaScope) {
        let until = self.now + TIMEOUT;
        self.read_on(scope.clone(), true, Some(conn));
        if self.refresh.get(&scope).is_some_and(|r| r.flight.is_some_and(|(id, ..)| id == conn)) {
            if let Some(p) = self.processes.get_mut(&conn) {
                p.allow_probe(until);
            }
        }
    }

    pub(super) fn refresh_process(&mut self, conn: ConnectionId, scope: QuotaScope) {
        let Some(owner) = self.processes.get(&conn).filter(|p| p.probe_until.is_some()).map(|p| p.catalog_owner) else {
            self.refresh_scope(scope);
            return;
        };
        if self.refresh_free(&scope) {
            self.read_probe(conn, scope);
            return;
        }
        let flight = |state: &Refresh| state.flight.map(|(id, _, end)| (id, end));
        let state = self.refresh.get(&scope);
        let busy = state.and_then(flight).or_else(|| self.refresh.get(state?.shared_with.as_ref()?).and_then(flight));
        if !owner || busy.is_some_and(|(id, _)| id == conn) {
            return;
        }
        if let Some(state) = self.refresh.get_mut(&scope) {
            state.probe = Some(conn);
        }
        if let Some(p) = self.processes.get_mut(&conn) {
            p.allow_probe(busy.map_or(self.now, |(_, end)| end) + TIMEOUT);
        }
    }

    pub(super) fn disable_usage(&mut self) {
        for (scope, state) in &mut self.refresh {
            if !self.settings.enabled(scope.provider) || !self.settings.accepts_login(scope) || self.settings.hidden_logins.contains(scope) {
                if let Some(p) = state.flight.and_then(|(conn, ..)| self.processes.get_mut(&conn)) {
                    p.adapter.abandon_refresh();
                }
                state.cancel(self.now);
                state.failures = 0;
            }
        }
        let disabled: HashSet<_> = self.checks.keys().chain(self.refresh.keys()).filter(|s| !self.settings.enabled(s.provider) || !self.settings.accepts_login(s) || self.settings.hidden_logins.contains(s)).cloned().collect();
        for scope in disabled {
            self.usage_done(&scope, false);
        }
    }

    pub(super) fn refresh_scope(&mut self, scope: QuotaScope) {
        let probe = self.processes.values().any(|p| p.scope == scope && p.probe_until.is_some());
        let immediate = probe || self.checks.contains_key(&scope);
        self.read_usage(scope, immediate);
    }

    pub(super) fn refresh_free(&self, scope: &QuotaScope) -> bool {
        self.refresh.get(scope).is_none_or(|r| r.flight.is_none() && r.shared_with.is_none())
    }
    pub(super) fn read_usage(&mut self, scope: QuotaScope, immediate: bool) {
        self.read_on(scope, immediate, None);
    }

    fn settle_clock(&mut self, slack_ms: i64) {
        if self.quota.settle(self.ms, slack_ms) {
            self.emit(Update::Quota(self.quota.clone()));
        }
    }

    pub(super) fn read_on(&mut self, scope: QuotaScope, immediate: bool, source: Option<ConnectionId>) {
        if !self.settings.enabled(scope.provider)
            || !self.settings.accepts_login(&scope)
            || self.settings.hidden_logins.contains(&scope)
            || self.closing.is_some()
            || self.refresh.get(&scope).is_some_and(|r| r.flight.is_some() || r.shared_with.is_some() || (!immediate && self.now < r.last + FLOOR.max(r.retry_after())))
        {
            return;
        }
        let Some((&conn, _)) =
            self.processes.iter().filter(|(id, p)| source.is_none_or(|conn| conn == **id) && p.scope == scope && self.usage_launcher(p) && p.can_refresh()).min_by_key(|(_, p)| (p.signed_out, scope.provider == ProviderKind::ANTIGRAVITY && !p.catalog_owner))
        else {
            return;
        };
        self.settle_clock(0);
        let now = self.ms;
        let state = self.refresh.entry(scope).or_insert_with(|| Refresh::new(self.now));
        state.last_read_ms = Some(now);
        state.flight = Some((conn, now, self.now + TIMEOUT));
        state.obsolete = state.obsolete.filter(|(id, at)| *id != conn || *at != now);
        if self.processes.get(&conn).is_some_and(|p| p.scope.provider == ProviderKind::ANTIGRAVITY) {
            let scope = self.processes[&conn].scope.clone();
            if self.check_antigravity(conn, &scope, false).is_err() {
                self.antigravity_result(conn, None);
            }
        } else {
            self.call(conn, |a, out| a.refresh_account(now, out));
        }
    }

    pub(super) fn antigravity_result(&mut self, conn: ConnectionId, result: Option<Box<syntra_core::maintenance::AntigravityProbe>>) {
        use syntra_core::maintenance::AntigravityHealth as Health;
        let Some(p) = self.processes.get(&conn) else { return };
        let scope = p.scope.clone();
        let Some((_, asked_ms, _)) = self.refresh.get(&scope).and_then(|r| r.flight).filter(|(id, ..)| *id == conn) else { return };
        if scope.provider != ProviderKind::ANTIGRAVITY || p.agy_override.as_deref() != self.settings.provider_path(scope.provider, &scope.target) || self.signing_in(&scope) || self.closing.is_some() || !self.settings.enabled(scope.provider) {
            self.forget_refresh(conn, &scope);
            return;
        }
        if result.as_ref().is_some_and(|probe| probe.quota.coverage != (QuotaCoverage::Full { asked_ms })) {
            return;
        }
        let owner = p.catalog_owner || !self.processes.values().any(|other| other.scope == scope && other.catalog_owner);
        if let Some(p) = self.processes.get_mut(&conn) {
            p.agy_job = None;
            p.catalog_owner = owner;
        }
        let mut health = Health::Unknown;
        let mut seen = if let Some(probe) = result {
            health = probe.health;
            if let Some(p) = self.processes.get_mut(&conn) {
                if let ProviderSetup::Ready { models, version, .. } = &mut p.setup {
                    if p.probe_until.is_some() && models.is_empty() {
                        *models = probe.models;
                    }
                    if version.is_none() {
                        *version = Some(probe.version);
                    }
                }
            }
            probe.quota
        } else {
            QuotaObservation {
                account: None,
                plan: None,
                buckets: Vec::new(),
                coverage: QuotaCoverage::Full { asked_ms },
                blocked: None,
                availability: QuotaAvailability::Failed { reason: self.local(syntra_core::phrase!("Could not verify Antigravity usage.", "Не удалось проверить лимиты Antigravity.")) },
            }
        };
        let known = self.quota.entry(&scope).and_then(|entry| entry.account.clone());
        let mut signed_out = matches!(health, Health::SignedOut | Health::Expired);
        if signed_out && known.is_none() && self.processes.get(&conn).is_some_and(|p| p.initialized) && self.processes.values().all(|p| p.scope != scope || p.agy_account.is_none()) {
            signed_out = false;
            health = Health::Unknown;
            seen.availability = QuotaAvailability::Failed { reason: String::new() };
        } else if seen.account.is_none() && seen.availability == QuotaAvailability::Reported {
            seen.account = known;
        }
        if let QuotaAvailability::Failed { reason } = &mut seen.availability {
            *reason = self.local(syntra_core::phrase!("Could not verify Antigravity usage.", "Не удалось проверить лимиты Antigravity."));
        }
        let tag = seen.account.as_deref().and_then(|s| s.strip_prefix("agy:")).and_then(|s| u64::from_str_radix(s, 16).ok());
        for other in self.processes.values_mut().filter(|other| other.scope == scope && other.probe_until.is_none()) {
            match other.agy_account {
                Some(account) => {
                    other.signed_out |= signed_out;
                    other.agy_changed |= tag.is_some_and(|tag| tag != account);
                }
                None if other.initialized && other.account_until.is_none() && health != Health::AccountChanged => other.agy_account = tag,
                None => {}
            }
        }
        self.observe_usage(conn, scope.clone(), seen);
        if owner {
            self.emit(Update::AntigravityHealth { scope, health });
        }
    }

    pub(super) fn forget_refresh(&mut self, conn: ConnectionId, scope: &QuotaScope) {
        if let Some(state) = self.refresh.get_mut(scope) {
            if state.flight.is_some_and(|(id, ..)| id == conn) {
                state.cancel(self.now);
                self.usage_done(scope, false);
                return;
            }
        }
        if !self.processes.values().any(|p| &p.scope == scope && self.usage_launcher(p) && p.can_refresh()) {
            self.usage_done(scope, false);
        }
    }

    fn timer(&self, scope: &QuotaScope, state: &Refresh) -> Option<Instant> {
        if let Some((_, _, deadline)) = state.flight {
            return Some(deadline);
        }
        if state.shared_with.is_some()
            || !self.window
            || !self.settings.auto_refresh
            || !self.usage_available(scope)
            || !self.processes.values().any(|p| p.scope == *scope && self.usage_launcher(p) && !p.members.is_empty() && !p.signed_out && p.probe_until.is_none() && p.can_refresh() && p.reports_usage())
        {
            return None;
        }
        let regular = state.due(scope, self.settings.refresh_interval());
        let Some(entry) = self.quota.entry(scope) else { return Some(regular) };
        let mut checked = state.last_read_ms;
        let mut earliest = state.last + FLOOR.max(state.retry_after());
        for peer in self.quota.entries().iter().filter(|other| other.scope != *scope && entry.equivalent(other)) {
            if let Some(other) = self.refresh.get(&peer.scope) {
                if other.flight.is_some() {
                    return None;
                }
                checked = checked.max(other.last_read_ms);
                earliest = earliest.max(other.last + FLOOR.max(other.retry_after()));
            }
        }
        let reset = entry.buckets.iter().filter_map(|m| m.bucket.resets_at_ms).filter(|at| Some(*at) > checked).min();
        let reset_due = reset.and_then(|at| self.now.checked_add(Duration::from_millis(at.saturating_sub(self.ms).max(0) as u64)));
        Some(regular.min(reset_due.unwrap_or(regular)).max(earliest))
    }

    fn timers(&self) -> impl Iterator<Item = (&QuotaScope, Instant)> {
        self.refresh.iter().filter_map(|(scope, state)| self.timer(scope, state).map(|due| (scope, due)))
    }

    fn usage_timeout(&mut self, scope: &QuotaScope) {
        let state = self.refresh.entry(scope.clone()).or_insert_with(|| Refresh::new(self.now));
        if scope.provider == ProviderKind::ANTIGRAVITY {
            if let Some((conn, ..)) = state.flight {
                self.pool.cancel_agy_probe(conn);
                self.antigravity_result(conn, None);
                return;
            }
        }
        let asked_ms = state.flight.map_or(self.ms, |(_, asked, _)| asked.min(self.ms));
        if let Some(p) = state.flight.and_then(|(conn, ..)| self.processes.get_mut(&conn)) {
            p.adapter.abandon_refresh();
        }
        state.cancel(self.now);
        if self.usage_available(scope) && self.quota.entry(scope).is_some_and(|q| !q.buckets.is_empty()) {
            let reason = self.local(syntra_core::phrase!("Usage check timed out.", "Время проверки лимитов истекло."));
            let failed = QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Failed { reason }, buckets: Vec::new(), coverage: QuotaCoverage::Full { asked_ms }, blocked: None };
            if self.quota.observe(scope.clone(), self.ms, failed) {
                self.write(Write::Quota(self.quota.clone()));
                self.emit(Update::Quota(self.quota.clone()));
            }
        }
        self.usage_done(scope, false);
    }

    fn check_deadline(&self, scope: &QuotaScope, asked_until: Instant) -> Instant {
        self.refresh.get(scope).and_then(|state| state.flight).map_or(asked_until, |(_, _, read_until)| asked_until.max(read_until))
    }

    pub(super) fn quota_deadline(&self) -> Option<Instant> {
        self.timers().map(|(_, at)| at).chain(self.checks.iter().map(|(scope, (_, at))| self.check_deadline(scope, *at))).min()
    }

    pub(super) fn quotas(&mut self) {
        let due: Vec<_> = self.timers().filter(|(_, at)| *at <= self.now).map(|(scope, _)| scope.clone()).collect();
        for scope in due {
            if self.refresh.get(&scope).is_some_and(|state| state.flight.is_some()) {
                self.usage_timeout(&scope);
            } else if self.refresh.get(&scope).and_then(|state| self.timer(&scope, state)).is_none_or(|at| at > self.now) {
                continue;
            } else {
                let request = ids::WindowId::fresh().0;
                if let Some(state) = self.refresh.get_mut(&scope) {
                    state.automatic = Some(request);
                }
                self.emit(Update::QuotaPolling { scope: scope.clone(), request });
                self.refresh_scope(scope);
            }
        }
        let expired: Vec<_> = self.checks.iter().filter(|(scope, (_, at))| self.now >= self.check_deadline(scope, *at)).map(|(s, _)| s.clone()).collect();
        for scope in expired {
            self.usage_timeout(&scope);
        }
    }

    pub(super) fn observe_usage(&mut self, conn: ConnectionId, scope: QuotaScope, seen: QuotaObservation) {
        if !self.settings.enabled(scope.provider) || !self.settings.accepts_login(&scope) {
            return;
        }
        self.settle_clock(REFRESH_FLOOR_MS);
        let full = matches!(seen.coverage, QuotaCoverage::Full { .. });
        let success = matches!(seen.availability, QuotaAvailability::Reported | QuotaAvailability::Unlimited);
        let signed_out = seen.availability == QuotaAvailability::SignedOut;
        let previous = self.quota.entry(&scope);
        let changed = signed_out || seen.updates_owner() && previous.is_some_and(|q| q.account.is_some() && q.account != seen.account);
        let state = self.refresh.entry(scope.clone()).or_insert_with(|| Refresh::new(self.now));
        let mut finished = false;
        if let QuotaCoverage::Full { asked_ms } = seen.coverage {
            if state.obsolete == Some((conn, asked_ms)) || previous.is_some_and(|entry| asked_ms < entry.owner_since(self.ms) && (seen.account.is_none() || seen.account != entry.account)) {
                return;
            }
            if let Some((id, at, _)) = state.flight {
                if conn != id || asked_ms < at {
                    return;
                }
                state.flight = None;
                finished = true;
            }
        }
        let complete_read = full || !seen.buckets.is_empty() && previous.is_none_or(|q| q.buckets.iter().all(|m| seen.buckets.iter().any(|b| b.id == m.bucket.id && b.window_minutes == m.bucket.window_minutes && b.used_percent.is_some())));
        let coverage = seen.coverage;
        let signal = self.quota.continuations.iter().any(|w| w.scope == scope).then(|| seen.clone());
        if !self.quota.observe(scope.clone(), self.ms, seen) {
            if finished {
                state.last = self.now;
                state.failures = state.failures.saturating_add(1);
                self.usage_done(&scope, false);
                if scope.provider == ProviderKind::ANTIGRAVITY {
                    if let Some(p) = self.processes.get(&conn).filter(|p| p.probe_until.is_some()) {
                        if p.catalog_owner {
                            self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target.clone(), setup: p.setup.clone() });
                        }
                        self.finish_probe(conn);
                    }
                }
            }
            return;
        }
        if changed {
            state.cancel(self.now);
            state.failures = 0;
            state.last_read_ms = None;
        }
        if let QuotaCoverage::Full { asked_ms } = coverage {
            state.last_read_ms = state.last_read_ms.max(Some(asked_ms));
        }
        if complete_read {
            state.last = self.now;
            state.failures = if success { 0 } else { state.failures.saturating_add(1) };
            if success {
                if let Some(entry) = self.quota.entry(&scope) {
                    for peer in self.quota.entries().iter().filter(|other| other.scope != scope && entry.equivalent(other)) {
                        if let Some(other) = self.refresh.get_mut(&peer.scope) {
                            other.last = self.now;
                            other.failures = 0;
                        }
                    }
                }
            }
        }
        let Some(p) = self.processes.get_mut(&conn) else { return };
        if changed && p.initialized && p.probe_until.is_none() {
            if let ProviderSetup::Ready { models, .. } = &mut p.setup {
                models.clear();
            }
        }
        let probing = p.probe_until.is_some();
        if probing && full && !signed_out {
            p.probe_authenticated = true;
        }
        let complete = probing && (signed_out || full && (scope.provider != ProviderKind::Codex || p.initialized));
        let publish_setup = complete || changed || p.signed_out && full;
        if publish_setup {
            p.signed_out = signed_out;
        }
        if p.catalog_owner && publish_setup {
            let setup = if complete && !signed_out { p.setup.clone() } else { p.setup_status() };
            self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target.clone(), setup });
        }
        if let Some(snapshot) = signal {
            self.limit_observation(conn, &scope, snapshot);
        }
        self.write(Write::Quota(self.quota.clone()));
        self.emit(Update::Quota(self.quota.clone()));
        if finished || complete || changed {
            self.usage_done(&scope, success && !changed);
        }
        if complete {
            self.finish_probe(conn);
        }
    }
}
