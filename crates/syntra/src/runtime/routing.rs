use super::*;
use syntra_core::transcript::Body;
use syntra_store::{Decision, DecisionStep};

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
            let capture = scope == Scope::Foreground && matches!(&event, AgentEvent::TurnStarted { turn, .. } if !slot.state.during(&scope, turn));
            metrics::event(&event);
            slot.state.apply(SessionEvent { connection, session: id, scope, event, at_ms: self.ms });
            if capture {
                slot.edit_preview = None;
                if let Some(base) = self.pool.git_base(&slot.meta.root) {
                    slot.state.capture_git(base);
                }
            }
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
        self.submit_kind(sub, None);
    }

    pub(super) fn submit_kind(&mut self, sub: Submission, claude_slash: Option<ConnectionId>) {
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
        } else if s.pending.is_some() || s.waiting.is_some() || self.reviews.contains_key(&id) {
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
            if claude_slash.is_some() {
                self.submit_result(id, sub.message, false);
                self.reject(id, None, RejectReason::StaleConnection);
                return;
            }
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
        s.pending = Some(Pending { submission: sub, claude_slash, through, submitted: false, acknowledged: false });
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
        let Some(Pending { submission: Submission { steer, text, attachments, message, mut settings, .. }, claude_slash, .. }) = s.pending.take() else { return };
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
            if let Some(connection) = claude_slash {
                if connection != conn || s.meta.provider != ProviderKind::Claude || !self.settings.enabled(ProviderKind::Claude) {
                    self.reject(id, Some(message), RejectReason::StaleConnection);
                    return;
                }
                AgentCommand::ClaudeSlash { message: message.clone(), connection, text, settings }
            } else {
                AgentCommand::Send { message: message.clone(), text, attachments, settings }
            }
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
            AgentCommand::Send { .. } | AgentCommand::Steer { .. } | AgentCommand::ClaudeSlash { .. } => Some(RejectReason::Refused),
            AgentCommand::ClaudeRemote { request, profile, enabled }
                if s.meta.provider != ProviderKind::Claude
                    || self.quota.profile(&s.scope()) != *profile
                    || *enabled && (s.meta.archived || s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || self.queues.contains_key(&id)) =>
            {
                self.emit(Update::CommandResult { session: id, connection, request: *request, rows: None });
                return;
            }
            AgentCommand::Codex { request, op, args }
                if s.meta.provider != ProviderKind::Codex
                    || s.meta.archived
                    || (matches!(op, syntra_core::command::CodexOperation::Review) || !args.is_empty()) && (s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || self.queues.contains_key(&id)) =>
            {
                self.emit(Update::CommandResult { session: id, connection, request: *request, rows: None });
                return;
            }
            AgentCommand::Compact if s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || s.meta.archived || self.queues.contains_key(&id) => Some(RejectReason::Busy),
            AgentCommand::Interrupt { turn } if !s.during(turn) => Some(RejectReason::StaleTurn),
            AgentCommand::Interrupt { .. } if s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) => Some(RejectReason::Busy),
            AgentCommand::ResolveApproval { id, option, .. } if id.connection != connection || !s.state.status().approvals.iter().any(|p| p.request.id == *id && !p.answered && p.request.options.iter().any(|o| o.id == *option)) => Some(RejectReason::StaleApproval),
            AgentCommand::StopWorkers { kind, confirmed } if confirmed.is_empty() || confirmed.iter().any(|r| !s.state.workers().is_running(r) || !s.state.workers().get(&r.id).is_some_and(|w| w.kind == *kind && w.can_stop)) => Some(RejectReason::StaleWorker),
            AgentCommand::ReadWorker { worker } if !s.state.workers().get(&worker.id).is_some_and(|w| w.run == worker.run && w.kind == WorkerKind::Agent) => Some(RejectReason::StaleWorker),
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

    fn decision(&mut self, session: SessionId, id: ids::ApprovalId, step: DecisionStep) {
        self.write(Write::Decision(Decision { run: self.run_id.clone(), session, id, step }));
    }

    pub(super) fn route(&mut self, conn: ConnectionId, out: Outbox) {
        let mut journal = Vec::new();
        let mut attached = Vec::new();
        for event in out.account {
            self.account(conn, event);
        }
        if let Some(frame) = out.sample {
            self.sample_event(conn, frame);
        }
        let replies: Vec<_> = out
            .events
            .iter()
            .filter_map(|r| match &r.event {
                AgentEvent::ApprovalResolved { id, resolution } => Some((r.session, *id, *resolution)),
                _ => None,
            })
            .collect();
        for routed in out.events {
            if self.review_event(conn, &routed) {
                continue;
            }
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
                    AgentEvent::TuningRejected { requested, accepted } => {
                        self.emit(Update::TuningRejected { session: id, connection: conn, requested, accepted });
                        continue;
                    }
                    AgentEvent::CommandResult { request, rows } => {
                        self.emit(Update::CommandResult { session: id, connection: conn, request, rows });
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
        if let Some((id, turn, text)) = out.prompt_suggestion {
            if self.sessions.get(&id).is_some_and(|s| s.meta.provider == ProviderKind::Claude) {
                self.offer_prompt(id, conn, turn, text);
            }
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
            if let Some((id, _)) = &line.approval {
                let Some(&(session, _, resolution)) = replies.iter().find(|(session, approval, _)| Some(*session) == line.session && *id == *approval && id.connection == conn) else {
                    self.stop(conn, DisconnectReason::ProtocolError, self.local(syntra_core::phrase!("Invalid approval response", "Неверный ответ на запрос разрешения")));
                    return;
                };
                journal.push((session, *id, DecisionStep::Accepted { action: NativeId::unique(), resolution }));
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
        if !out.withdrawn.is_empty() {
            p.urgent.retain(|line| {
                let Some((id, key)) = &line.approval else { return true };
                if !out.withdrawn.contains(key) {
                    return true;
                }
                p.bytes -= line.bytes.len();
                if let Some(session) = line.session.and_then(|id| self.sessions.get_mut(&id)).filter(|s| s.connection() == Some(conn)) {
                    session.state.approval_withdrawn(*id);
                    journal.push((session.meta.id, *id, DecisionStep::Withdrawn));
                }
                false
            });
        }
        for (session, id, step) in journal {
            self.decision(session, id, step);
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
        if matches!(&slot.open, Open::Fork { source, .. } if *source == external)
            || self.duplicate(&scope, id, &external)
            || slot.meta.external_id.as_ref().or(slot.binding.as_ref()).is_some_and(|k| k != &external)
            || matches!(&slot.open,Open::Resume(key) if *key!=external)
        {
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
        if p.catalog_owner && p.probe_until.is_none() {
            let setup = p.setup_status();
            self.emit(Update::Setup { target: scope.target.clone(), provider: scope.provider, setup });
        }
        if scope.provider == ProviderKind::Claude {
            self.refresh_scope(scope);
        }
    }

    pub(super) fn pump(&mut self, conn: ConnectionId) {
        if self.closing.is_some() {
            return;
        }
        loop {
            if !self.reviews.is_empty() && self.discard_stale_review(conn) {
                continue;
            }
            let Some(p) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none() && p.launched && p.executable.is_some()) else { return };
            if p.urgent.front().is_some_and(|line| line.session.zip(line.approval.as_ref()).is_some_and(|(session, (id, _))| self.storage.awaiting_decisions.contains(&(session, *id)))) {
                return;
            }
            let Some(line) = p.urgent.pop_front().or_else(|| p.normal.pop_front()) else { return };
            p.bytes -= line.bytes.len();
            if let Some((session, (approval, _))) = line.session.zip(line.approval.as_ref()) {
                if p.signed_out || !self.settings.enabled(p.scope.provider) || !self.sessions.get(&session).is_some_and(|s| !s.failed && !s.meta.archived && s.connection() == Some(conn)) {
                    p.adapter.discard(&line);
                    if let Some(s) = self.sessions.get_mut(&session).filter(|s| s.connection() == Some(conn)) {
                        s.state.approval_withdrawn(*approval);
                    }
                    self.decision(session, *approval, DecisionStep::Withdrawn);
                    continue;
                }
            }
            if line.slash.as_deref().is_some_and(|name| p.signed_out || !p.adapter.supports_slash(name)) {
                p.adapter.discard(&line);
                if let Some(id) = line.session {
                    self.reject(id, line.message, RejectReason::Unsupported);
                }
                continue;
            }
            if (line.message.is_some() || line.slash.is_some()) && !self.settings.enabled(p.scope.provider) {
                p.adapter.discard(&line);
                if let Some(id) = line.session {
                    self.reject(id, line.message, RejectReason::Refused);
                }
                continue;
            }
            if (line.message.is_some() || line.slash.is_some()) && line.only_during.is_none() {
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
                    if let Some((approval, _)) = line.approval {
                        if let Some(session) = self.sessions.get_mut(&id) {
                            session.state.approval_withdrawn(approval);
                        }
                        self.decision(id, approval, DecisionStep::Withdrawn);
                    }
                    self.reject(id, line.message, RejectReason::StaleTurn);
                    continue;
                }
            }
            let approval = line.approval.map(|(id, _)| id);
            let tag = line.message.or_else(|| approval.map(|_| NativeId::unique()));
            p.writing = Some((line.session, tag.clone(), approval));
            if let Err(e) = self.ports.host.send(HostCommand::Write { connection: conn, bytes: line.bytes, urgent: line.urgent, tag }) {
                self.stop(conn, DisconnectReason::ProcessExited, e.to_string());
            }
            return;
        }
    }

    pub(super) fn written(&mut self, conn: ConnectionId, tag: Option<NativeId>) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        if !p.writing.as_ref().is_some_and(|(_, key, _)| *key == tag) {
            return;
        }
        if let Some((Some(id), Some(key), approval)) = p.writing.take() {
            if let Some(session) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)) {
                if let Some(approval) = approval {
                    session.state.approval_written(approval);
                    self.decision(id, approval, DecisionStep::Written);
                } else {
                    self.apply(id, Scope::Foreground, AgentEvent::MessageSent { key });
                }
            }
        }
        self.pump(conn);
        while let Some(id) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none()).and_then(|p| p.deferred.pop_front()) {
            self.dispatch(id);
        }
        self.pump_samples(conn);
    }

    pub(super) fn sign_out(&mut self, conn: ConnectionId) {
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
                let complete = p.probe_until.is_some() && p.probe_authenticated && scope.provider == ProviderKind::Codex;
                if p.catalog_owner && p.initialized && (p.probe_until.is_none() || complete) {
                    let setup = if complete { p.setup.clone() } else { p.setup_status() };
                    self.emit(Update::Setup { provider: scope.provider, target: scope.target, setup });
                }
                if complete {
                    self.stop(conn, DisconnectReason::Requested, String::new());
                }
            }
            AgentEvent::Quota(seen) => self.observe_usage(conn, scope, seen),
            AgentEvent::Disconnected { reason, detail, .. } => {
                if reason == DisconnectReason::SignedOut {
                    self.sign_out(conn);
                } else if p.catalog_owner && p.probe_until.is_some() {
                    self.emit(Update::Setup { provider: scope.provider, target: scope.target, setup: ProviderSetup::Failed { reason: detail.clone() } });
                }
                self.stop(conn, reason, detail);
            }
            AgentEvent::Notice { text, .. } => self.failure(None, text),
            _ => {}
        }
    }
}
