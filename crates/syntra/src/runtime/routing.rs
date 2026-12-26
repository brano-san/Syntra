use super::*;
use syntra_core::quota::{REFRESH_FLOOR_MS, REFRESH_IDLE_MS};
use syntra_core::transcript::Body;

const FLOOR: Duration = Duration::from_millis(REFRESH_FLOOR_MS as u64);
const IDLE: Duration = Duration::from_millis(REFRESH_IDLE_MS as u64);

pub(super) struct Refresh {
    last: Instant,
    pub(super) flight: Option<(ConnectionId, i64)>,
}

impl Engine {
    fn apply(&mut self, id: SessionId, scope: Scope, mut event: AgentEvent) {
        let localize = |text: &mut String| {
            if text.contains('\u{1e}') {
                *text = self.local(text);
            }
        };
        match &mut event {
            AgentEvent::Notice { text, detail, .. } => {
                localize(text);
                if let Some(detail) = detail {
                    localize(detail)
                }
            }
            AgentEvent::CommandRejected { detail: Some(detail), .. } => localize(detail),
            _ => {}
        }
        self.queue_event(id, &scope, &event);
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        if let Some(connection) = slot.connection() {
            if scope == Scope::Foreground {
                let key = match &event {
                    AgentEvent::MessageAccepted { key } | AgentEvent::CommandRejected { message: Some(key), .. } | AgentEvent::TurnStarted { origin: TurnOrigin::User { message: key }, .. } => Some(key),
                    _ => None,
                };
                if key.is_some() && key == slot.waiting.as_ref() {
                    slot.waiting = None;
                    slot.permitted = None;
                }
            }
            slot.text_only = matches!(event, AgentEvent::TextDelta { .. }) && (slot.text_only || !slot.state.has_changes());
            metrics::event(&event);
            slot.state.apply(SessionEvent { connection, session: id, scope, event, at_ms: self.ms });
        }
    }

    pub(super) fn reject(&mut self, id: SessionId, message: Option<NativeId>, reason: RejectReason) {
        let message_text = match reason {
            RejectReason::StaleConnection => syntra_core::phrase!("Connection changed", "Соединение изменилось"),
            RejectReason::StaleTurn => syntra_core::phrase!("Turn is no longer active", "Ход уже завершён"),
            RejectReason::StaleApproval => syntra_core::phrase!("Approval is no longer pending", "Запрос разрешения уже закрыт"),
            RejectReason::StaleWorker => syntra_core::phrase!("Worker is no longer running", "Работник уже завершил работу"),
            RejectReason::Busy => syntra_core::phrase!("Session is busy", "Сессия занята"),
            RejectReason::Unsupported => syntra_core::phrase!("Action is unsupported", "Действие не поддерживается"),
            RejectReason::Refused => syntra_core::phrase!("Command refused", "Команда отклонена"),
        };
        let detail = self.local(message_text);
        if self.sessions.get(&id).and_then(Session::connection).is_some() {
            self.apply(id, Scope::Foreground, AgentEvent::CommandRejected { message, reason, detail: Some(detail) });
        } else {
            self.failure(Some(id), detail);
        }
    }

    pub(super) fn submit(&mut self, sub: Submission) {
        let id = sub.session;
        let Some(s) = self.sessions.get(&id) else {
            self.reject(id, None, RejectReason::Refused);
            return;
        };
        let reason = if s.failed
            || !self.settings.enabled(s.meta.provider)
            || s.meta.settings.awaiting_catalog
            || sub.settings.awaiting_catalog
            || s.meta.settings.model.is_some() && sub.settings.model != s.meta.settings.model
            || s.meta.settings.effort.as_deref().is_some_and(|e| e != "default") && sub.settings.effort != s.meta.settings.effort
            || s.meta.settings.permissions != sub.settings.permissions
            || s.meta.settings.fast != sub.settings.fast
            || s.messages.contains(&sub.message)
            || sub.attachments.iter().any(|a| a.source.target != s.meta.root.target)
            || s.state.transcript().live().any(|b| matches!(&b.body,Body::User{key,..} if key==&sub.message))
        {
            Some(RejectReason::Refused)
        } else if s.pending.is_some() || s.waiting.is_some() {
            Some(RejectReason::Busy)
        } else if let Some((conn, turn)) = &sub.steer {
            if Some(*conn) != s.connection() {
                Some(RejectReason::StaleConnection)
            } else if !s.during(turn) || s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) {
                Some(RejectReason::StaleTurn)
            } else if !s.state.status().ready.as_ref().is_some_and(|r| r.capabilities.steer) {
                Some(RejectReason::Unsupported)
            } else {
                None
            }
        } else if s.state.status().turn.is_some() {
            Some(RejectReason::Busy)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.submitted(id, sub.message, false);
            self.reject(id, None, reason);
            return;
        }
        if s.connection().is_none() {
            self.reconnect(id);
        }
        let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection().is_some()) else { return };
        let target = &s.meta.root.target;
        if (s.meta.facts.is_some() || self.facts.contains_key(target) || !target.is_local()) && !self.hosts.get(target).is_some_and(|h| h.ready) {
            if let Some(conn) = s.connection() {
                self.journal_target(sub, conn);
            }
            return;
        }
        if s.messages.len() == 4096 {
            s.messages.pop_front();
        }
        s.messages.push_back(sub.message.clone());
        let through = s.state.queue_message(self.ms, sub.message.clone(), sub.text.clone(), sub.attachments.clone(), sub.steer.is_some());
        s.pending = Some(Pending { submission: sub, through, submitted: false, acknowledged: false });
        self.publish_one(id);
    }

    pub(super) fn cancel_unwritten(&mut self, id: SessionId) {
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(conn) = s.connection() else { return };
        if let Some(pending) = s.pending.take() {
            if let Some(p) = self.processes.get_mut(&conn) {
                p.deferred.retain(|session| *session != id);
            }
            self.reject(id, Some(pending.submission.message), RejectReason::Busy);
            return;
        }
        let Some(key) = s.waiting.as_ref() else { return };
        let buffered = self.processes.get(&conn).is_some_and(|p| p.normal.iter().chain(&p.urgent).any(|line| line.session == Some(id) && line.message.as_ref() == Some(key) && line.only_during.is_none()));
        if s.permitted.is_some() || buffered {
            let key = s.waiting.take();
            s.permitted = None;
            self.reject(id, key, RejectReason::Busy);
            self.disconnect(id, DisconnectReason::Requested, String::new());
        }
    }

    pub(super) fn dispatch(&mut self, id: SessionId) {
        if self.closing.is_some() {
            return;
        }
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(conn) = s.connection() else { return };
        if !s.bound || s.failed || s.state.status().link != Link::Ready || !s.pending.as_ref().is_some_and(|p| p.acknowledged) {
            return;
        }
        if let Some(p) = self.processes.get_mut(&conn).filter(|p| p.writing.is_some()) {
            if !p.deferred.contains(&id) {
                if p.deferred.len() + p.normal.len() + p.urgent.len() >= 1024 {
                    self.cancel_unwritten(id);
                    return;
                }
                p.deferred.push_back(id);
            }
            return;
        }
        let Some(Pending { submission: Submission { steer, text, attachments, message, mut settings, .. }, .. }) = s.pending.take() else { return };
        let command = if let Some((expected, turn)) = steer {
            if expected != conn || !s.during(&turn) || s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) {
                self.reject(id, Some(message), RejectReason::StaleTurn);
                return;
            }
            AgentCommand::Steer { turn, message: message.clone(), text, attachments }
        } else {
            if s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.meta.archived || self.queues.get(&id).is_some_and(|q| q.blocks(&message, conn)) {
                self.reject(id, Some(message), RejectReason::Busy);
                return;
            }
            if s.meta.provider == ProviderKind::Codex && settings.model.is_none() && s.meta.settings.effort.is_none() {
                settings.effort = None;
            }
            AgentCommand::Send { message: message.clone(), text, attachments, settings }
        };
        s.permitted = Some(message.clone());
        s.waiting = Some(message);
        let now = self.ms;
        self.call(conn, |a, out| a.command(now, id, command, out));
    }

    pub(super) fn command(&mut self, envelope: CommandEnvelope) {
        let CommandEnvelope { session: id, connection, command } = envelope;
        let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection) && s.state.status().link == Link::Ready) else {
            self.reject(id, None, RejectReason::StaleConnection);
            return;
        };
        let reason = match &command {
            _ if !self.settings.allows_command(s.meta.provider, &command) => Some(RejectReason::Refused),
            AgentCommand::Send { .. } | AgentCommand::Steer { .. } => Some(RejectReason::Refused),
            AgentCommand::Interrupt { turn } if !s.during(turn) => Some(RejectReason::StaleTurn),
            AgentCommand::Interrupt { .. } if s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) => Some(RejectReason::Busy),
            AgentCommand::ResolveApproval { id, option, .. } if id.connection != connection || !s.state.status().approvals.iter().any(|p| p.request.id == *id && !p.answered && p.request.options.iter().any(|o| o.id == *option)) => Some(RejectReason::StaleApproval),
            AgentCommand::StopWorkers { kind, confirmed } if confirmed.is_empty() || confirmed.iter().any(|r| !s.state.workers().is_running(r) || !s.state.workers().get(&r.id).is_some_and(|w| w.kind == *kind && w.can_stop)) => Some(RejectReason::StaleWorker),
            AgentCommand::MessageWorker { worker, .. } if !s.state.workers().get(&worker.id).is_some_and(|w| w.run == worker.run && w.can_message) => Some(RejectReason::StaleWorker),
            _ => None,
        };
        if let Some(reason) = reason {
            self.reject(id, None, reason);
            return;
        }
        let Some(p) = self.processes.get_mut(&connection) else { return };
        let mut out = Outbox::default();
        let reply = match &command {
            AgentCommand::ResolveApproval { id, .. } => Some(*id),
            _ => None,
        };
        let interrupt = match &command {
            AgentCommand::Interrupt { turn } => Some(turn.clone()),
            _ => None,
        };
        p.adapter.command(self.ms, id, command, &mut out);
        if !out.events.iter().any(|r| r.session == id && matches!(r.event, AgentEvent::CommandRejected { .. })) {
            if let Some(id) = reply {
                s.state.answered(id);
            }
            if let Some(turn) = interrupt {
                s.state.interrupting(&turn);
                self.pause_queue(id, QueuePause::Stop);
            }
        }
        self.route(connection, out);
    }

    pub(super) fn call(&mut self, conn: ConnectionId, f: impl FnOnce(&mut dyn Adapter, &mut Outbox)) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let mut out = Outbox::default();
        f(p.adapter.as_mut(), &mut out);
        self.route(conn, out);
    }

    pub(super) fn route(&mut self, conn: ConnectionId, out: Outbox) {
        let mut attached = Vec::new();
        for event in out.account {
            self.account(conn, event);
        }
        for routed in out.events {
            let id = routed.session;
            if self.sessions.get(&id).and_then(Session::connection) != Some(conn) {
                match routed.event {
                    AgentEvent::Quota(_) | AgentEvent::ModelsListed { .. } => self.account(conn, routed.event),
                    AgentEvent::Ready(ready) => self.describe(conn, &ready),
                    AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. } => self.sign_out(conn),
                    _ => {}
                }
                continue;
            }
            if routed.scope == Scope::Foreground {
                match routed.event {
                    AgentEvent::Ready(ready) => {
                        self.attached(conn, id, ready);
                        attached.push(id);
                        continue;
                    }
                    AgentEvent::Disconnected { reason, detail, resumable } => {
                        if reason == DisconnectReason::SignedOut {
                            self.sign_out(conn);
                        }
                        self.provider_disconnected(id, reason, detail, resumable);
                        continue;
                    }
                    AgentEvent::CommandsListed { names } => {
                        self.emit(Update::ProviderCommands { session: id, connection: conn, names });
                        continue;
                    }
                    AgentEvent::Quota(_) | AgentEvent::ModelsListed { .. } => {
                        self.account(conn, routed.event);
                        continue;
                    }
                    _ => {}
                }
            }
            if matches!(routed.event, AgentEvent::TurnEnded { .. } | AgentEvent::MessageAccepted { .. }) {
                attached.push(id);
            }
            self.apply(id, routed.scope, routed.event);
        }
        let Some(p) = self.processes.get_mut(&conn) else { return };
        for mut line in out.lines {
            if let Some(key) = &line.message {
                let Some(slot) = line.session.and_then(|id| self.sessions.get_mut(&id)).filter(|s| s.connection() == Some(conn) && s.permitted.as_ref() == Some(key)) else {
                    p.adapter.discard(&line);
                    continue;
                };
                slot.permitted = None;
            }
            if line.session.is_some_and(|s| !p.members.contains(&s)) && !p.members.is_empty() {
                if line.message.is_some() || line.only_during.is_some() || line.stop.is_some() || p.scope.provider != ProviderKind::Codex {
                    p.adapter.discard(&line);
                    continue;
                }
                let cleanup = serde_json::from_slice::<serde_json::Value>(&line.bytes).is_ok_and(|rpc| rpc.get("id").is_some() && rpc.get("result").is_none() && (rpc["method"] == "thread/unsubscribe" || rpc.get("method").is_none() && rpc["error"].is_object()));
                if !cleanup {
                    p.adapter.discard(&line);
                    continue;
                }
                line.session = None;
            }
            p.bytes += line.bytes.len();
            if p.bytes > 64 << 20 || p.normal.len() + p.urgent.len() + p.deferred.len() >= 1024 {
                self.stop(conn, DisconnectReason::ProtocolError, self.local(syntra_core::phrase!("Provider queue full", "Очередь провайдера заполнена")));
                return;
            }
            if line.urgent {
                p.urgent.push_back(line);
            } else {
                p.normal.push_back(line);
            }
        }
        self.pump(conn);
        for id in attached {
            self.dispatch(id);
            self.drive_queue(id);
        }
    }

    fn attached(&mut self, conn: ConnectionId, id: SessionId, ready: SessionReady) {
        let Some(slot) = self.sessions.get(&id) else { return };
        let scope = slot.scope();
        let external = ready.external_id.clone();
        if slot.replacing {
            if slot.binding.as_ref() == Some(&external) {
                return;
            }
            if slot.binding.is_some() || self.duplicate(&scope, id, &external) || slot.meta.external_id.as_ref() == Some(&external) || slot.meta.history.previous.iter().any(|(key, _)| key == &external) {
                self.disconnect(id, DisconnectReason::ProtocolError, self.local(syntra_core::phrase!("External session conflict", "Конфликт внешней сессии")));
                return;
            }
            self.describe(conn, &ready);
            self.replace_history(conn, id, ready);
            return;
        }
        if self.duplicate(&scope, id, &external) || slot.meta.external_id.as_ref().or(slot.binding.as_ref()).is_some_and(|k| k != &external) || matches!(&slot.open,Open::Resume(key) if *key!=external) {
            self.disconnect(id, DisconnectReason::ProtocolError, self.local(syntra_core::phrase!("External session conflict", "Конфликт внешней сессии")));
            return;
        }
        if !self.history_ready(conn, id) {
            self.disconnect(id, DisconnectReason::AccountMismatch, String::new());
            return;
        }
        self.describe(conn, &ready);
        self.apply(id, Scope::Foreground, AgentEvent::Ready(ready));
        self.bind(id, external);
        if let Some(sub) = self.sessions.get_mut(&id).and_then(|s| s.resuming.take()) {
            self.submit(sub);
        }
    }

    fn describe(&mut self, conn: ConnectionId, ready: &SessionReady) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        p.initialized = true;
        if let ProviderSetup::Ready { version, capabilities, .. } = &mut p.setup {
            *version = ready.provider_version.clone();
            *capabilities = ready.capabilities;
        }
        let scope = p.scope.clone();
        if p.probe_until.is_none() {
            let setup = p.setup_status();
            self.emit(Update::Setup { target: scope.target.clone(), provider: scope.provider, setup });
        }
        if scope.provider == ProviderKind::Claude {
            self.refresh_scope(scope);
        }
    }

    fn pump(&mut self, conn: ConnectionId) {
        if self.closing.is_some() {
            return;
        }
        loop {
            let Some(p) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none() && p.launched && p.executable.is_some()) else { return };
            let Some(line) = p.urgent.pop_front().or_else(|| p.normal.pop_front()) else { return };
            p.bytes -= line.bytes.len();
            if line.message.is_some() && !self.settings.enabled(p.scope.provider) {
                p.adapter.discard(&line);
                if let Some(id) = line.session {
                    self.reject(id, line.message, RejectReason::Refused);
                }
                continue;
            }
            if line.message.is_some() && line.only_during.is_none() {
                let Some(id) = line.session else {
                    p.adapter.discard(&line);
                    continue;
                };
                if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.status().turn.is_none() && s.state.status().approvals.is_empty() && !s.meta.archived && self.settings.enabled(s.meta.provider)) {
                    p.adapter.discard(&line);
                    self.reject(id, line.message, RejectReason::Busy);
                    continue;
                }
            }
            if let Some(run) = &line.stop {
                let Some(id) = line.session else { continue };
                if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.workers().is_running(run) && s.state.workers().get(&run.id).is_some_and(|w| w.can_stop)) {
                    p.adapter.discard(&line);
                    self.reject(id, None, RejectReason::StaleWorker);
                    continue;
                }
            }
            if let Some(turn) = &line.only_during {
                let Some(id) = line.session else { continue };
                if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.during(&line.scope, turn)) {
                    p.adapter.discard(&line);
                    self.reject(id, line.message, RejectReason::StaleTurn);
                    continue;
                }
            }
            p.writing = Some((line.session, line.message.clone()));
            if let Err(e) = self.ports.host.send(HostCommand::Write { connection: conn, bytes: line.bytes, urgent: line.urgent, tag: line.message }) {
                self.stop(conn, DisconnectReason::ProcessExited, e.to_string());
            }
            return;
        }
    }

    pub(super) fn written(&mut self, conn: ConnectionId, tag: Option<NativeId>) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        if !p.writing.as_ref().is_some_and(|(_, key)| *key == tag) {
            return;
        }
        if let Some((Some(id), Some(key))) = p.writing.take() {
            if self.sessions.get(&id).and_then(Session::connection) == Some(conn) {
                self.apply(id, Scope::Foreground, AgentEvent::MessageSent { key });
            }
        }
        self.pump(conn);
        while let Some(id) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none()).and_then(|p| p.deferred.pop_front()) {
            self.dispatch(id);
        }
    }

    pub(super) fn check_usage(&mut self, scope: QuotaScope, request: u64) {
        if self.closing.is_some() || !self.settings.enabled(scope.provider) || self.checks.contains_key(&scope) {
            self.emit(Update::QuotaChecked { request, success: false });
            return;
        }
        self.checks.insert(scope.clone(), (request, self.now + Duration::from_secs(15)));
        if self.refresh.get(&scope).is_some_and(|state| state.flight.is_some()) {
            return;
        }
        self.refresh.remove(&scope);
        if self.processes.values().any(|p| p.scope == scope && p.can_refresh()) {
            self.refresh_scope(scope);
        } else if !self.processes.values().any(|p| p.scope == scope && p.probe_until.is_some()) {
            self.start(scope, None);
        }
    }

    fn usage_done(&mut self, scope: &QuotaScope, success: bool) {
        if let Some((request, _)) = self.checks.remove(scope) {
            self.emit(Update::QuotaChecked { request, success });
        }
    }

    pub(super) fn refresh_scope(&mut self, scope: QuotaScope) {
        if !self.settings.enabled(scope.provider) || self.closing.is_some() || self.refresh.get(&scope).is_some_and(|r| r.flight.is_some() || self.now < r.last + FLOOR) {
            return;
        }
        let Some((&conn, _)) = self.processes.iter().find(|(_, p)| p.scope == scope && p.can_refresh()) else { return };
        let now = self.ms;
        self.refresh.insert(scope, Refresh { last: self.now, flight: Some((conn, now)) });
        self.call(conn, |a, out| a.refresh_account(now, out));
    }

    pub(super) fn forget_refresh(&mut self, conn: ConnectionId, scope: &QuotaScope) {
        if let Some(state) = self.refresh.get_mut(scope) {
            if state.flight.is_some_and(|(id, _)| id == conn) {
                state.flight = None;
                self.usage_done(scope, false);
                return;
            }
        }
        if !self.processes.values().any(|p| &p.scope == scope && p.can_refresh()) {
            self.usage_done(scope, false);
        }
    }

    fn timers(&self) -> impl Iterator<Item = (&QuotaScope, Instant)> {
        self.refresh.iter().filter(|(scope, state)| self.window && self.settings.enabled(scope.provider) && state.flight.is_none() && self.processes.values().any(|p| p.scope == **scope && p.can_refresh())).map(|(scope, state)| (scope, state.last + IDLE))
    }
    pub(super) fn quota_deadline(&self) -> Option<Instant> {
        self.timers().map(|(_, at)| at).chain(self.checks.values().map(|(_, at)| *at)).min()
    }
    pub(super) fn quotas(&mut self) {
        let expired: Vec<_> = self.checks.iter().filter(|(s, (_, at))| self.now >= *at || !self.settings.enabled(s.provider)).map(|(s, _)| s.clone()).collect();
        for scope in expired {
            self.usage_done(&scope, false);
            self.refresh.remove(&scope);
        }
        let due: Vec<_> = self.timers().filter(|(_, at)| *at <= self.now).map(|(scope, _)| scope.clone()).collect();
        for scope in due {
            self.refresh_scope(scope);
        }
    }

    fn sign_out(&mut self, conn: ConnectionId) {
        self.account(conn, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None }));
    }

    fn account(&mut self, conn: ConnectionId, event: AgentEvent) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let scope = p.scope.clone();
        match event {
            AgentEvent::ModelsListed { models } => {
                if scope.provider == ProviderKind::Codex {
                    p.initialized = true;
                }
                if let ProviderSetup::Ready { models: known, .. } = &mut p.setup {
                    *known = models;
                }
                if p.initialized && p.probe_until.is_none() {
                    let setup = p.setup_status();
                    self.emit(Update::Setup { provider: scope.provider, target: scope.target, setup });
                }
            }
            AgentEvent::Quota(seen) => {
                let full = matches!(seen.coverage, QuotaCoverage::Full { .. });
                let probing = p.probe_until.is_some();
                let success = matches!(seen.availability, QuotaAvailability::Reported | QuotaAvailability::Unlimited);
                let mut finished = false;
                if seen.availability == QuotaAvailability::SignedOut {
                    self.forget_refresh(conn, &scope);
                }
                if let QuotaCoverage::Full { asked_ms } = seen.coverage {
                    let state = self.refresh.entry(scope.clone()).or_insert(Refresh { last: self.now, flight: None });
                    if state.flight == Some((conn, asked_ms)) || (scope.provider == ProviderKind::Codex && state.flight.is_some_and(|(id, at)| id == conn && at <= asked_ms)) {
                        state.flight = None;
                        finished = true;
                    } else if state.flight.is_some_and(|(_, at)| asked_ms < at) {
                        return;
                    }
                }
                self.quota.observe(scope.clone(), self.ms, seen);
                let Some(p) = self.processes.get_mut(&conn) else { return };
                let signed_out = self.quota.entry(&scope).is_some_and(|e| e.availability == QuotaAvailability::SignedOut);
                let complete = probing && (signed_out || full);
                if complete || signed_out || p.signed_out && full {
                    p.signed_out = signed_out;
                    let setup = if complete && !signed_out { p.setup.clone() } else { p.setup_status() };
                    self.emit(Update::Setup { provider: scope.provider, target: scope.target.clone(), setup });
                }
                self.write(Write::Quota(self.quota.clone()));
                self.emit(Update::Quota(self.quota.clone()));
                if finished || complete || signed_out {
                    self.usage_done(&scope, success);
                }
                if complete {
                    self.stop(conn, DisconnectReason::Requested, String::new());
                }
            }
            AgentEvent::Disconnected { reason, detail, .. } => {
                if reason == DisconnectReason::SignedOut {
                    self.sign_out(conn);
                } else if p.probe_until.is_some() {
                    self.emit(Update::Setup { provider: scope.provider, target: scope.target, setup: ProviderSetup::Failed { reason: detail.clone() } });
                }
                self.stop(conn, reason, detail);
            }
            AgentEvent::Notice { text, .. } => self.failure(None, text),
            _ => {}
        }
    }
}
