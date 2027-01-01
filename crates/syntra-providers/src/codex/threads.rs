use super::*;
use crate::diagnostic::warnings;
use syntra_core::phrase;

#[derive(Clone)]
pub(super) struct Route {
    pub session: SessionId,
    pub scope: Scope,
}

impl Route {
    pub fn emit(&self, out: &mut Outbox, event: AgentEvent) {
        out.emit(self.session, self.scope.clone(), event);
    }
}

pub(super) struct Deferred {
    pub thread: String,
    pub rpc: Option<RpcId>,
    pub method: String,
    pub params: Value,
    pub now: i64,
    pub size: usize,
}

const MAX_EARLIER: usize = 64;

pub(super) struct Earlier {
    turn: NativeId,
    ended: bool,
}

pub(super) struct Starting {
    pub message: NativeId,
    pub completions: HashMap<Arc<str>, (TurnOutcome, Option<UsageLimit>)>,
    pub answered: VecDeque<NativeId>,
}

impl Starting {
    fn answered_elsewhere(&mut self, turn: &str) {
        self.completions.remove(turn);
        if self.answered.len() >= MAX_EARLIER {
            self.answered.pop_front();
        }
        self.answered.push_back(turn.into());
    }

    fn enrich(&mut self, id: &str, outcome: &TurnOutcome) -> bool {
        let Some((previous, _)) = self.completions.get_mut(id) else { return false };
        if let (TurnOutcome::Failed { message: old }, TurnOutcome::Failed { message }) = (previous, outcome) {
            use syntra_core::failure::FailureKind;
            let category = FailureKind::classify(message);
            if old == TURN_FAILED {
                *old = items::capped(message, 4096);
            } else if let Some(status) = ["HTTP 429", "HTTP 403"].into_iter().find(|code| old.contains(code)) {
                if matches!(category, FailureKind::Quota | FailureKind::Billing | FailureKind::Region) && !matches!(FailureKind::classify(old), FailureKind::Quota | FailureKind::Billing | FailureKind::Region) {
                    let prefix = if message.contains("HTTP ") { String::new() } else { format!("{status}. ") };
                    *old = items::capped(&format!("{prefix}{message}"), 4096);
                }
            }
        }
        true
    }
}

pub(super) struct Stream {
    pub route: Route,
    pub settings: ProviderSettings,
    pub active: Option<NativeId>,
    pub failed: Option<NativeId>,
    pub(super) reported: Option<String>,
    warned: warnings::Recent,
    pub(super) review_answer: Option<u64>,
    usage: usage::Meter,
    routed_model: Option<String>,
    pub starting: Option<Starting>,
    pub unknown_turn: bool,
    pub compacting: bool,
    pub manual_compaction: bool,
    last_boundary: Option<NativeId>,
    last_context_turn: Option<NativeId>,
    retried: Option<NativeId>,
    pub preparing: Option<ProviderSettings>,
    pub closed: VecDeque<NativeId>,
    pub earlier: VecDeque<Earlier>,
    superseded: bool,
    pub messages: VecDeque<NativeId>,
    pub items: items::Items,
    pub agent: Option<Worker>,
    pub assignment: Option<Arc<str>>,
    pub child_owner: u64,
    pub after_replay: Option<(i64, WorkerStatus)>,
    pub terminals: workers::Terminals,
}

impl Stream {
    pub(super) fn retried_pending(&self) -> bool {
        self.retried.is_some()
    }
    pub(super) fn recovered(&mut self, turn: &str, out: &mut Outbox) {
        if self.retried.as_ref().is_some_and(|t| t.as_str() == turn) && self.active.as_ref() == self.retried.as_ref() {
            self.retried = None;
            self.route.emit(out, crate::diagnostic::recovered());
        }
    }
    pub fn new(connection: ConnectionId, thread: &str, route: Route, settings: ProviderSettings) -> Self {
        Self {
            route,
            settings,
            compacting: false,
            manual_compaction: false,
            last_boundary: None,
            last_context_turn: None,
            retried: None,
            preparing: None,
            active: None,
            failed: None,
            reported: None,
            warned: warnings::Recent::default(),
            review_answer: None,
            usage: Default::default(),
            routed_model: None,
            starting: None,
            unknown_turn: false,
            closed: Default::default(),
            earlier: Default::default(),
            superseded: false,
            messages: Default::default(),
            items: items::Items::new(connection, thread),
            agent: None,
            assignment: None,
            child_owner: 0,
            after_replay: None,
            terminals: Default::default(),
        }
    }

    pub(super) fn compacted(&mut self, turn: &str, out: &mut Outbox) {
        self.usage.compacted();
        if self.last_boundary.as_ref().is_some_and(|id| id.as_str() == turn) {
            return;
        }
        self.last_boundary = Some(turn.into());
        self.last_context_turn = None;
        let automatic = !self.manual_compaction && self.active.is_some();
        self.compacting = false;
        self.manual_compaction = false;
        self.route.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic });
    }

    fn missing_start(&self, id: &str) -> bool {
        let first_child = self.closed.is_empty() && self.agent.as_ref().is_some_and(|agent| agent.status == WorkerStatus::Running);
        self.active.is_none() && (self.unknown_turn || first_child || self.items.observed(id)) && !self.over(id)
    }

    pub(super) fn over(&self, id: &str) -> bool {
        self.closed.iter().any(|turn| turn.as_str() == id) || self.earlier.iter().any(|known| known.turn.as_str() == id && (known.ended || self.superseded))
    }

    pub(super) fn remember_earlier(&mut self, turn: NativeId, ended: bool) {
        if let Some(known) = self.earlier.iter_mut().find(|known| known.turn == turn) {
            known.ended |= ended;
            return;
        }
        if self.earlier.len() >= MAX_EARLIER {
            self.earlier.pop_front();
        }
        self.earlier.push_back(Earlier { turn, ended });
    }

    pub(super) fn known_turns(&mut self) -> VecDeque<Earlier> {
        let recent: Vec<_> = self.closed.iter().rev().take(MAX_EARLIER / 2).cloned().collect();
        for turn in recent.into_iter().rev() {
            self.remember_earlier(turn, true);
        }
        if let Some(turn) = self.active.clone() {
            self.remember_earlier(turn, false);
        }
        std::mem::take(&mut self.earlier)
    }

    pub(super) fn named_by_reply(&mut self, id: &str) {
        self.earlier.retain(|known| known.ended || known.turn.as_str() != id);
    }

    fn remember_end(&mut self, turn: NativeId) {
        self.items.retire_turn(&turn);
        if self.closed.len() >= 256 {
            if let (Some(old), Some(start)) = (self.closed.pop_front(), self.starting.as_mut()) {
                start.completions.remove(&old.0);
            }
        }
        self.closed.push_back(turn);
    }

    pub(super) fn busy(&self) -> bool {
        self.preparing.is_some() || self.compacting || self.active.is_some() || self.unknown_turn || self.starting.is_some()
    }
}

fn policies(mode: PermissionMode) -> (&'static str, &'static str) {
    match mode {
        PermissionMode::Ask | PermissionMode::Auto => ("untrusted", "workspace-write"),
        PermissionMode::AcceptEdits => ("on-request", "workspace-write"),
        PermissionMode::Plan | PermissionMode::ReadOnly => ("never", "read-only"),
        PermissionMode::Full => ("never", "danger-full-access"),
    }
}

fn service_tier(fast: bool) -> &'static str {
    if fast {
        "priority"
    } else {
        "default"
    }
}

fn applied(value: &Value, wanted: &ProviderSettings) -> Option<ProviderSettings> {
    let sandbox = value.get("sandboxPolicy").unwrap_or(&value["sandbox"]);
    if sandbox["networkAccess"] == true || !array(sandbox, "writableRoots").is_empty() {
        return None;
    }
    let permissions = match string(sandbox, "type").or_else(|| sandbox.as_str()) {
        Some("readOnly" | "read-only") if wanted.permissions == PermissionMode::Plan => PermissionMode::Plan,
        Some("readOnly" | "read-only") => PermissionMode::ReadOnly,
        Some("workspaceWrite" | "workspace-write") if value["approvalPolicy"] == "on-request" => PermissionMode::AcceptEdits,
        Some("workspaceWrite" | "workspace-write") if value["approvalPolicy"].is_null() || value["approvalPolicy"] == "untrusted" => PermissionMode::Ask,
        Some("dangerFullAccess" | "danger-full-access") if wanted.permissions == PermissionMode::Full && value["approvalPolicy"] == "never" => PermissionMode::Full,
        None if sandbox.is_null() && wanted.permissions != PermissionMode::Full => wanted.permissions,
        _ => return None,
    };
    if matches!(permissions, PermissionMode::Ask | PermissionMode::AcceptEdits) && value.get("approvalsReviewer").is_some_and(|reviewer| reviewer != "user") {
        return None;
    }
    let effort = if value.get("reasoningEffort").is_some() || value.get("effort").is_some() { field(value, "reasoningEffort").or_else(|| field(value, "effort")) } else { wanted.effort.clone() };
    let fast = string(value, "serviceTier").is_some_and(account::fast_tier);
    Some(ProviderSettings { opencode_agent: None, resume_window: None, awaiting_catalog: false, model: field(value, "model").or_else(|| field(&value["thread"], "model")).or_else(|| wanted.model.clone()), effort, permissions, fast })
}

impl CodexAdapter {
    pub(super) fn remember_turn(&mut self, thread: &Arc<str>, Earlier { turn, ended }: Earlier) {
        if let Some((_, known)) = self.earlier.iter_mut().find(|(id, known)| id == thread && known.turn == turn) {
            known.ended |= ended;
            return;
        }
        if self.earlier.len() >= 1024 {
            self.earlier.pop_front();
        }
        self.earlier.push_back((thread.clone(), Earlier { turn, ended }));
    }

    pub(super) fn former_reply(&mut self, thread: &NativeId, result: &Value) {
        let Some(turn) = string(&result["turn"], "id").filter(|id| !id.is_empty()) else { return };
        let Some(stream) = self.streams.get_mut(&thread.0) else {
            self.remember_turn(&thread.0, Earlier { turn: turn.into(), ended: !running(result) });
            return;
        };
        if let Some(start) = stream.starting.as_mut() {
            start.answered_elsewhere(turn);
        }
        if stream.active.as_ref().map(NativeId::as_str) != Some(turn) && !stream.closed.iter().any(|id| id.as_str() == turn) {
            stream.remember_earlier(turn.into(), !running(result));
        }
    }

    pub(super) fn late_reply(&mut self, now: i64, session: SessionId, message: NativeId, result: &Value, out: &mut Outbox) {
        out.emit(session, Scope::Foreground, AgentEvent::MessageAccepted { key: message.clone() });
        let Some(turn) = string(&result["turn"], "id").filter(|id| !id.is_empty()) else { return };
        let Some(thread) = self.sessions.get(&session).and_then(|s| s.thread.clone()) else { return };
        let Some(stream) = self.streams.get_mut(&thread.0) else { return };
        if let Some(start) = stream.starting.as_mut() {
            start.answered_elsewhere(turn);
        }
        if stream.active.as_ref().map(NativeId::as_str) == Some(turn) {
            out.emit(session, Scope::Foreground, AgentEvent::UserTurnConfirmed { turn: turn.into(), message });
        } else if running(result) {
            stream.named_by_reply(turn);
            self.begin(now, thread.as_str(), turn, TurnOrigin::User { message }, out);
        }
    }

    pub(super) fn resume_turn(&mut self, now: i64, thread: &str, turn: &str, out: &mut Outbox) {
        if let Some(stream) = self.streams.get_mut(thread).filter(|s| s.over(turn)) {
            stream.unknown_turn = false;
            return;
        }
        self.begin(now, thread, turn, TurnOrigin::Unknown, out);
    }

    fn broadcast_warning(&mut self, event: AgentEvent, out: &mut Outbox) {
        for (&session, state) in &self.sessions {
            if let Some(stream) = state.thread.as_ref().and_then(|id| self.streams.get_mut(id.as_str())) {
                if stream.warned.repeated(&event) {
                    continue;
                }
            }
            out.emit(session, Scope::Foreground, event.clone());
        }
    }

    pub(super) fn open(&mut self, session: SessionId, out: &mut Outbox) {
        let Some(state) = self.sessions.get(&session) else { return };
        let spec = &state.spec;
        let (policy, sandbox) = policies(spec.settings.permissions);
        let mut params = json!({"cwd":spec.cwd.path,"model":spec.settings.model,"approvalPolicy":policy,"approvalsReviewer":"user","sandbox":sandbox,"serviceTier":service_tier(spec.settings.fast)});
        if self.supports_177 {
            params["config"]["features.default_mode_request_user_input"] = true.into();
        }
        if self.supports_177 && !matches!(spec.open, Open::Fork { .. }) {
            if let Some(effort) = spec.settings.effort.as_deref().filter(|s| !s.is_empty() && *s != "default") {
                params["config"]["model_reasoning_effort"] = effort.into();
            }
        }
        let method = match &spec.open {
            Open::New { .. } => {
                params["ephemeral"] = false.into();
                "thread/start"
            }
            Open::Resume(id) => {
                params["threadId"] = json!(id);
                params["excludeTurns"] = true.into();
                "thread/resume"
            }
            Open::Fork { source, last_turn } => {
                if let Some(turn) = last_turn {
                    if !self.supports_177 || turn.as_str().is_empty() {
                        self.disconnect(session, DisconnectReason::ProtocolError, phrase!("Forking at this turn is unavailable.", "Ветвление с этого хода недоступно.").into(), out);
                        return;
                    }
                    params["lastTurnId"] = json!(turn);
                }
                params["threadId"] = json!(source);
                params["excludeTurns"] = true.into();
                params["ephemeral"] = false.into();
                "thread/fork"
            }
        };
        self.call(Pending::Open(session), method, params, out);
    }

    pub(super) fn unsubscribe(&mut self, session: SessionId, thread: &str, out: &mut Outbox) {
        self.call(Pending::Unsubscribe(session), "thread/unsubscribe", json!({"threadId":thread}), out);
    }

    pub(super) fn check_open(&mut self, now: i64, session: SessionId, result: Value, out: &mut Outbox) {
        let Some(Open::Fork { source, last_turn: Some(turn) }) = self.sessions.get(&session).map(|s| &s.spec.open) else {
            self.opened(now, session, &result, out);
            return;
        };
        let Some(id) = string(&result["thread"], "id").filter(|id| !id.is_empty() && *id != source.as_str() && !self.streams.contains_key(*id)) else {
            self.disconnect(
                session,
                DisconnectReason::ProtocolError,
                phrase!("Codex did not return a unique chat ID for the new branch. Reconnect and check the history.", "Codex не вернул уникальный идентификатор новой ветки. Подключитесь заново и проверьте историю.").into(),
                out,
            );
            return;
        };
        if result["thread"]["status"]["type"] == "active" || string(&result["thread"], "forkedFromId") != Some(source.as_str()) {
            self.reject_fork(session, &result, out);
            return;
        }
        let params = json!({"threadId":id,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"});
        self.call(Pending::CheckFork(session, turn.clone(), Box::new(result)), "thread/turns/list", params, out);
    }

    pub(super) fn reject_fork(&mut self, session: SessionId, result: &Value, out: &mut Outbox) {
        self.disconnect(session, DisconnectReason::ProtocolError, phrase!("Could not verify the last turn of the fork.", "Не удалось подтвердить последний ход ветки.").into(), out);
        if let Some(thread) = string(&result["thread"], "id").filter(|id| !self.streams.contains_key(*id)) {
            self.unsubscribe(session, thread, out);
        }
    }

    pub(super) fn opened(&mut self, now: i64, session: SessionId, result: &Value, out: &mut Outbox) {
        let Some(state) = self.sessions.get_mut(&session) else { return };
        let thread = &result["thread"];
        let Some(id) = string(thread, "id").filter(|s| !s.is_empty()) else {
            self.disconnect(session, DisconnectReason::ProtocolError, phrase!("Codex did not return a chat ID. Update the CLI and reconnect.", "Codex не вернул идентификатор чата. Обновите CLI и подключитесь заново.").into(), out);
            return;
        };
        if self.streams.contains_key(id) || matches!(&state.spec.open,Open::Resume(key) if key.as_str()!=id) {
            self.disconnect(session, DisconnectReason::ProtocolError, phrase!("Codex returned the ID of another chat. Reconnect to the intended chat.", "Codex вернул идентификатор другого чата. Подключитесь заново к нужному чату.").into(), out);
            return;
        }
        let external_id = NativeId::from(id);
        state.thread = Some(external_id.clone());
        let initial = ProviderSettings { effort: None, ..state.spec.settings.clone() };
        let Some(settings) = applied(result, &initial) else {
            self.disconnect(session, DisconnectReason::ProtocolError, SANDBOX.into(), out);
            self.unsubscribe(session, id, out);
            return;
        };
        let mut stream = Stream::new(self.connection, id, Route { session, scope: Scope::Foreground }, settings.clone());
        let active = thread["status"]["type"] == "active";
        let separate_review = self.supports_177 && (initial.permissions != PermissionMode::ReadOnly || !result["sandbox"].is_null() || !result["sandboxPolicy"].is_null());
        stream.unknown_turn = active;
        stream.child_owner = self.owner_epoch;
        stream.route.emit(
            out,
            AgentEvent::Ready(SessionReady {
                external_id: external_id.clone(),
                settings,
                cwd: string(result, "cwd").or_else(|| string(thread, "cwd")).unwrap_or(&state.spec.cwd.path).into(),
                executable: None,
                provider_version: field(thread, "cliVersion"),
                capabilities: Capabilities {
                    separate_review,
                    fork_at_turn: self.supports_177,
                    steer: self.supports_steer,
                    interrupt: true,
                    resume: true,
                    fork: true,
                    approvals: true,
                    stop_worker: true,
                    message_worker: false,
                    quota_read: true,
                    images: true,
                    ..Capabilities::default()
                },
            }),
        );
        if let Some(model) = field(result, "model").or_else(|| field(thread, "model")).filter(|model| model.len() <= 256 && !model.contains(char::is_control) && !crate::credential(model)) {
            stream.route.emit(out, AgentEvent::EffectiveModel(model));
        }
        state.skills = string(result, "cwd").or_else(|| string(thread, "cwd")).and_then(|cwd| skills::Catalog::confirmed(&self.target, &state.spec.cwd.path, cwd));
        let queued = state.queued.take();
        self.detached.retain(|thread| thread != &external_id.0);
        self.retired.retain(|old| old.worker.id != external_id);
        let (known, others): (Vec<_>, _) = std::mem::take(&mut self.earlier).into_iter().partition(|(thread, _)| *thread == external_id.0);
        self.earlier = others.into();
        for (_, Earlier { turn, ended }) in known {
            stream.remember_earlier(turn, ended);
        }
        self.streams.insert(external_id.0.clone(), stream);
        if active {
            if let Some(turn) = array(thread, "turns").iter().find(|t| t["status"] == "inProgress").and_then(|v| string(v, "id")) {
                self.resume_turn(now, id, turn, out);
            } else {
                self.call(Pending::Latest(session, external_id.clone()), "thread/turns/list", json!({"threadId":id,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"}), out);
            }
        }
        self.replay(out);
        self.list_skills(session, false, out);
        if let Some(command) = queued {
            self.command(now, session, *command, out);
        }
    }

    pub(super) fn dispatch(&mut self, session: SessionId, thread: NativeId, command: AgentCommand, out: &mut Outbox) {
        let Some(stream) = self.streams.get(&thread.0) else { return };
        let busy = stream.busy() || self.pending.values().any(|p| matches!(p,Pending::Compact(s)|Pending::Configure(s,_) if *s==session));
        match command {
            AgentCommand::ConfirmedSlash { message, .. } => reject(out, session, Some(message), RejectReason::Unsupported, None),
            AgentCommand::Send { message, .. } if busy => reject(out, session, Some(message), RejectReason::Busy, None),
            AgentCommand::Interrupt { ref turn } | AgentCommand::Steer { ref turn, .. } if stream.active.as_ref() != Some(turn) => reject(out, session, message_key(&command), RejectReason::StaleTurn, None),
            AgentCommand::Send { message, text, attachments, mut settings } => {
                if attachments.iter().any(|a| a.source.target != self.target) {
                    reject(out, session, Some(message), RejectReason::Refused, Some(ATTACHMENT.into()));
                    return;
                }
                if stream.messages.contains(&message) {
                    reject(out, session, Some(message), RejectReason::Refused, Some(DUPLICATE.into()));
                    return;
                }
                settings.model = settings.model.or_else(|| stream.settings.model.clone());
                let model = self.models.iter().find(|m| match settings.model.as_deref() {
                    Some(id) if id != "default" => m.id == id,
                    _ => m.is_default || m.id == "default" || self.models.len() == 1,
                });
                if settings.fast && !model.is_some_and(|m| m.supports_fast) {
                    stream.route.emit(out, AgentEvent::TuningRejected { requested: settings, accepted: stream.settings.clone() });
                    reject(out, session, Some(message), RejectReason::Unsupported, Some(phrase!("Fast mode is unavailable for this Codex model", "Для этой модели Codex режим Fast недоступен").into()));
                    return;
                }
                settings.effort = settings.effort.or_else(|| model?.effort.clone()).or_else(|| stream.settings.effort.clone().filter(|_| settings.model == stream.settings.model));
                let (policy, sandbox) = policies(settings.permissions);
                let sandbox = match sandbox {
                    "read-only" => json!({"type":"readOnly","networkAccess":false}),
                    "danger-full-access" => json!({"type":"dangerFullAccess"}),
                    _ => json!({"type":"workspaceWrite","writableRoots":[],"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false}),
                };
                let params = json!({"model":settings.model,"effort":settings.effort,"approvalPolicy":policy,"approvalsReviewer":"user","sandboxPolicy":sandbox,"serviceTier":service_tier(settings.fast)});
                if settings != stream.settings {
                    if let Some(stream) = self.streams.get_mut(&thread.0) {
                        stream.preparing = Some(settings.clone());
                    }
                    let mut params = params;
                    params["threadId"] = json!(thread);
                    let command = AgentCommand::Send { message, text, attachments, settings };
                    self.call(Pending::Configure(session, Box::new(command)), "thread/settings/update", params, out);
                } else {
                    self.send(thread, Pending::Start(session, message), params, &text, attachments, out);
                }
            }
            AgentCommand::Steer { turn, message, text, attachments } => {
                self.send(thread, Pending::Steer(session, message, turn), json!({}), &text, attachments, out);
            }
            AgentCommand::Interrupt { turn } => {
                let params = json!({"threadId":thread,"turnId":turn});
                self.call(Pending::Interrupt(session, turn), "turn/interrupt", params, out);
            }
            AgentCommand::ResolveApproval { id, option, answers, .. } => self.approvals.answer(session, id, &option, answers, out),
            AgentCommand::StopWorkers { kind, confirmed } => self.stop_workers(session, kind, confirmed, out),
            AgentCommand::ReadWorker { worker } => self.read_worker(session, worker, out),
            AgentCommand::ChangePermission { .. } | AgentCommand::MessageWorker { .. } | AgentCommand::ClaudeRemote { .. } | AgentCommand::OpenCodeCompact { .. } => reject(out, session, None, RejectReason::Unsupported, None),
            AgentCommand::Codex { request, op, args } => self.slash(session, thread, (request, op, args), busy, out),
            AgentCommand::Compact if busy => reject(out, session, None, RejectReason::Busy, None),
            AgentCommand::Compact => {
                if let Some(stream) = self.streams.get_mut(&thread.0) {
                    stream.compacting = true;
                    stream.manual_compaction = true;
                    stream.route.emit(out, AgentEvent::Compacting(true));
                }
                self.call(Pending::Compact(session), "thread/compact/start", json!({"threadId":thread}), out)
            }
        }
    }

    fn send(&mut self, thread: NativeId, p: Pending, mut params: Value, text: &str, attachments: Vec<Attachment>, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(&thread.0) else { return };
        let (method, message) = match &p {
            Pending::Start(_, m) => ("turn/start", m),
            Pending::Steer(_, m, turn) => {
                params["expectedTurnId"] = json!(turn);
                ("turn/steer", m)
            }
            _ => return,
        };
        if attachments.iter().any(|a| a.source.target != self.target) {
            reject(out, stream.route.session, Some(message.clone()), RejectReason::Refused, Some(ATTACHMENT.into()));
            return;
        }
        if stream.messages.contains(message) {
            reject(out, stream.route.session, Some(message.clone()), RejectReason::Busy, Some(DUPLICATE.into()));
            return;
        }
        let mut input = vec![json!({"type":"text","text":text,"text_elements":[]})];
        if let Some(skill) = self.sessions.get(&stream.route.session).and_then(|s| s.skills.as_ref()).and_then(|skills| skills.mention(text)) {
            input.push(skill);
        }
        for a in attachments {
            let path = a.source.path;
            input.push(if a.image { json!({"type":"localImage","path":path}) } else { json!({"type":"mention","path":path,"name":path.rsplit(['/','\\']).next()}) });
        }
        params["threadId"] = json!(thread);
        params["input"] = Value::Array(input);
        params["clientUserMessageId"] = json!(message);
        if matches!(p, Pending::Start(..)) {
            stream.failed = None;
            stream.reported = None;
            stream.superseded = true;
            stream.starting = Some(Starting { message: message.clone(), completions: HashMap::new(), answered: VecDeque::new() });
        }
        if stream.messages.len() >= 256 {
            stream.messages.pop_front();
        }
        stream.messages.push_back(message.clone());
        self.call(p, method, params, out);
    }

    pub(super) fn begin(&mut self, now: i64, thread: &str, id: &str, origin: TurnOrigin, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(thread) else { return };
        if id.is_empty() || stream.active.is_some() || stream.over(id) {
            return;
        }
        let turn = NativeId::from(id);
        stream.unknown_turn = false;
        stream.manual_compaction = std::mem::take(&mut stream.compacting);
        stream.preparing = None;
        stream.active = Some(turn.clone());
        stream.last_context_turn = None;
        stream.failed = None;
        stream.reported = None;
        stream.warned.clear();
        stream.review_answer = None;
        stream.usage.begin();
        stream.routed_model = None;
        if stream.route.scope == Scope::Foreground {
            let session = stream.route.session;
            if let Some(command) = self.sessions.get_mut(&session).and_then(|s| s.queued.take()) {
                reject(out, session, message_key(&command), RejectReason::Busy, None);
            }
        }
        stream.agent_started(now, out);
        stream.route.emit(out, AgentEvent::TurnStarted { turn, origin });
    }

    pub(super) fn end(&mut self, now: i64, thread: &str, value: &Value, out: &mut Outbox) {
        let Some(id) = string(value, "id").filter(|s| !s.is_empty()) else { return };
        if value["status"] == "inProgress" {
            return;
        }
        let Some(stream) = self.streams.get_mut(thread) else { return };
        if stream.missing_start(id) {
            self.begin(now, thread, id, TurnOrigin::Unknown, out);
        }
        let Some(stream) = self.streams.get_mut(thread) else { return };
        let outcome = match string(value, "status") {
            Some("completed") => TurnOutcome::Completed,
            Some("interrupted") => TurnOutcome::Interrupted,
            Some("failed") => {
                let error = value.get("error").filter(|v| !v.is_null()).unwrap_or(value);
                let message = rpc::cause(error, self.approvals.secret_sent).or_else(|| stream.reported.as_ref().filter(|_| stream.active.as_ref().is_some_and(|turn| turn.as_str() == id)).cloned().map(Into::into)).unwrap_or_else(|| TURN_FAILED.into());
                TurnOutcome::Failed { message: message.into() }
            }
            _ => TurnOutcome::Unknown,
        };
        let limit = if matches!(&outcome, TurnOutcome::Failed { message } if !message.starts_with(syntra_core::failure::CYBER_BLOCKED)) && stream.child_owner == self.owner_epoch && stream.route.scope == Scope::Foreground {
            self.account.interruption(id, stream.settings.model.as_deref(), &value["error"], now).map(|mut limit| {
                limit.resumable &= !self.approvals.pending_for(thread);
                limit
            })
        } else {
            None
        };
        if stream.active.as_ref().map(NativeId::as_str) != Some(id) {
            if stream.active.is_none() && stream.starting.as_mut().is_some_and(|start| start.enrich(id, &outcome)) {
                return;
            }
            if stream.failed.as_ref().is_some_and(|turn| turn.as_str() == id) {
                if let TurnOutcome::Failed { message } = outcome {
                    if message != TURN_FAILED && stream.reported.as_ref() != Some(&message) {
                        let quota = stream.child_owner == self.owner_epoch && account::exhausted(&message);
                        stream.reported = Some(message.clone());
                        stream.route.emit(out, notice(Severity::Error, message));
                        if quota {
                            self.quota_exhausted(out);
                        }
                    }
                }
                return;
            }
            if let Some(known) = stream.earlier.iter_mut().find(|known| known.turn.as_str() == id) {
                known.ended = true;
            }
            if !stream.over(id) {
                let turn = NativeId::from(id);
                if let Some(start) = stream.starting.as_mut().filter(|_| stream.active.is_none()) {
                    let outcome = match outcome {
                        TurnOutcome::Failed { message } => TurnOutcome::Failed { message: items::capped(&message, 4096) },
                        other => other,
                    };
                    start.completions.insert(turn.0.clone(), (outcome, limit));
                }
                stream.remember_end(turn);
            }
            return;
        }
        if outcome == TurnOutcome::Completed {
            stream.recovered(id, out);
        }
        stream.retried = None;
        let Some(turn) = stream.active.take() else { return };
        stream.manual_compaction = false;
        let mut quota = false;
        if outcome == TurnOutcome::Completed {
            stream.background(now, &turn, out);
        } else if let TurnOutcome::Failed { message } = &outcome {
            stream.failed = Some(turn.clone());
            quota = stream.child_owner == self.owner_epoch && account::exhausted(message);
            stream.reported = Some(message.clone());
        }
        stream.last_context_turn = (stream.last_boundary.as_ref() != Some(&turn)).then(|| turn.clone());
        self.pending.retain(|_, p| !matches!(p, Pending::Interrupt(id, t) | Pending::Probe(id, _, t) if *id == stream.route.session && *t == turn));
        stream.remember_end(turn.clone());
        self.approvals.end(thread, &turn, out);
        stream.agent_ended(now, &outcome, out);
        if stream.route.scope == Scope::Foreground {
            if let Some(usage) = stream.usage.result() {
                stream.route.emit(out, AgentEvent::TurnUsage { turn: turn.clone(), usage });
            }
        }
        if let Some(limit) = limit {
            stream.route.emit(out, AgentEvent::UsageLimit(limit));
        }
        stream.route.emit(out, AgentEvent::TurnEnded { turn, outcome });
        if quota {
            self.quota_exhausted(out);
        }
        self.list_terminals(thread, out);
    }

    pub(super) fn replay(&mut self, out: &mut Outbox) {
        while let Some(index) = self.buffered.iter().position(|v| self.streams.contains_key(v.thread.as_str())) {
            let Some(v) = self.buffered.remove(index) else { break };
            self.buffered_bytes -= v.size;
            if let Some(id) = v.rpc {
                self.request(v.now, id, &v.method, v.params, v.size, out);
            } else {
                self.notification(v.now, &v.method, v.params, v.size, out);
            }
        }
        for stream in self.streams.values_mut() {
            if let Some((now, status)) = stream.after_replay.take() {
                stream.agent_status(now, status, out);
            }
        }
    }

    pub(super) fn defer(&mut self, v: Deferred, out: &mut Outbox) {
        if v.size > MAX_BUFFER || self.retired.iter().any(|old| old.worker.id.as_str() == v.thread) || self.detached.iter().any(|id| id.as_ref() == v.thread) {
            self.diagnostics.dropped += 1;
            if let Some(id) = v.rpc {
                self.approvals.reject(out, None, id, -32000);
            } else if let (Some(turn), "turn/started" | "turn/completed") = (string(&v.params["turn"], "id").filter(|id| !id.is_empty()), v.method.as_str()) {
                if let Some(thread) = self.detached.iter().find(|id| id.as_ref() == v.thread).cloned() {
                    self.remember_turn(&thread, Earlier { turn: turn.into(), ended: v.method == "turn/completed" });
                }
            }
            return;
        }
        while self.buffered_bytes + v.size > MAX_BUFFER || self.buffered.len() >= 256 {
            let Some(old) = self.buffered.pop_front() else { break };
            self.buffered_bytes -= old.size;
            self.diagnostics.dropped += 1;
            if let Some(id) = old.rpc {
                rpc::rpc_error(out, None, id, -32000);
            }
        }
        self.buffered_bytes += v.size;
        self.buffered.push_back(v);
    }

    pub(super) fn notification(&mut self, now: i64, method: &str, params: Value, size: usize, out: &mut Outbox) {
        if method == "windows/worldWritableWarning" {
            let text = if params["failedScan"] == true {
                phrase!("Codex could not finish checking Windows folder permissions. Review write access before running tools.", "Codex не завершил проверку прав на папки Windows. Проверьте права на запись перед запуском инструментов.").into()
            } else {
                let count = (array(&params, "samplePaths").len() as u64).saturating_add(params["extraCount"].as_u64().unwrap_or_default());
                let message = phrase!("Other users can write to folders used by Codex. Review Windows folder permissions.", "Другие пользователи могут изменять папки, которые использует Codex. Проверьте права на запись в Windows.");
                if count > 0 {
                    format!("{message} {} {count}", phrase!("Folders affected", "Затронуто папок"))
                } else {
                    message.into()
                }
            };
            self.broadcast_warning(notice(Severity::Warning, text), out);
            return;
        }
        if !matches!(
            method,
            "thread/started"
                | "turn/started"
                | "turn/completed"
                | "thread/status/changed"
                | "thread/name/updated"
                | "thread/settings/updated"
                | "thread/tokenUsage/updated"
                | "turn/plan/updated"
                | "model/rerouted"
                | "item/mcpToolCall/progress"
                | "item/started"
                | "item/completed"
                | "item/fileChange/patchUpdated"
                | "serverRequest/resolved"
                | "thread/compacted"
                | "error"
                | "warning"
                | "guardianWarning"
                | "configWarning"
                | "deprecationNotice"
                | "thread/closed"
                | "item/agentMessage/delta"
                | "item/commandExecution/outputDelta"
                | "item/fileChange/outputDelta"
                | "item/reasoning/summaryTextDelta"
        ) {
            self.diagnostics.unknown += 1;
            return;
        }
        let thread_data = &params["thread"];
        let parent = string(thread_data, "parentThreadId").or_else(|| string(&thread_data["source"]["subAgent"]["thread_spawn"], "parent_thread_id"));
        let target = if method == "thread/started" { parent.or_else(|| string(thread_data, "id")) } else { string(&params, "threadId") };
        if method == "error" && target.is_none_or(str::is_empty) {
            out.account.push(warning(&params, method, self.approvals.secret_sent));
            return;
        }
        if method == "warning" && self.supports_177 && interactive_questions_notice(&params) {
            return;
        }
        if method == "deprecationNotice" && params["turnId"].is_null() {
            if let AgentEvent::Notice { text, detail, .. } = warning(&params, method, self.approvals.secret_sent) {
                if text != syntra_core::failure::CYBER_WARNING && !self.approvals.secret_sent {
                    self.diagnostics.deprecated += 1;
                    out.codex_deprecations.push((text, detail));
                    return;
                }
            }
        }
        if target.is_none() && matches!(method, "warning" | "configWarning" | "deprecationNotice" | "guardianWarning") {
            self.diagnostics.deprecated += u64::from(method == "deprecationNotice");
            self.broadcast_warning(warning(&params, method, self.approvals.secret_sent), out);
            return;
        }
        let Some(thread) = target else {
            self.diagnostics.unknown += 1;
            return;
        };
        if method == "turn/started" && !self.streams.contains_key(thread) {
            self.relaunched(thread, string(&params["turn"], "id").unwrap_or_default());
        }
        let Some(stream) = self.streams.get_mut(thread) else {
            self.defer(Deferred { thread: thread.to_owned(), rpc: None, method: method.into(), params, now, size }, out);
            return;
        };
        let route = stream.route.clone();
        let turn = string(&params, "turnId").unwrap_or_default();
        if matches!(method, "item/started" | "item/fileChange/patchUpdated" | "turn/plan/updated") && stream.over(turn) {
            self.diagnostics.dropped += 1;
            return;
        }
        match method {
            "model/rerouted" => {
                if stream.active.as_ref().map(NativeId::as_str) == Some(turn) {
                    if let Some(model) = string(&params, "toModel").filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_/.".contains(&c)) && !crate::credential(s)) {
                        stream.routed_model = Some(model.to_owned());
                        route.emit(out, AgentEvent::EffectiveModel(model.to_owned()));
                        route.emit(out, notice(Severity::Info, format!("{} {model}", phrase!("Codex routed this turn to", "Codex направил этот ход в"))));
                    }
                }
            }
            "item/mcpToolCall/progress" => {
                if stream.active.as_ref().map(NativeId::as_str) == Some(turn) && !self.approvals.secret_sent {
                    if let Some(item) = string(&params, "itemId").and_then(|id| stream.items.lookup(turn, id)).filter(|item| item.mcp && !item.retired) {
                        if let Some(msg) = string(&params, "message").filter(|s| !s.trim().is_empty() && s.len() <= 2048 && !crate::credential(s)) {
                            route.emit(out, AgentEvent::OperationOutput { key: item.key.clone(), chunk: format!("{msg}\n").into() });
                        }
                    }
                }
            }
            "thread/name/updated" if route.scope == Scope::Foreground && !self.approvals.secret_sent => {
                if let Some(name) = string(&params, "threadName").filter(|s| s.len() <= 1024 && !crate::credential(s)) {
                    out.title = Some((route.session, name.to_owned()));
                }
            }
            "thread/started" if parent.is_some() => self.child_started(now, thread, thread_data, out),
            "thread/started" => {}
            "turn/started" => {
                if let Some(id) = string(&params["turn"], "id") {
                    self.begin(now, thread, id, TurnOrigin::Unknown, out);
                }
            }
            "turn/completed" => self.end(now, thread, &params["turn"], out),
            "thread/status/changed" => match string(&params["status"], "type") {
                Some("active") if stream.active.is_none() => {
                    stream.unknown_turn = true;
                    stream.agent_started(now, out);
                }
                Some("idle" | "notLoaded") => {
                    stream.unknown_turn = false;
                    if stream.active.is_none() {
                        stream.agent_status(now, WorkerStatus::Idle, out);
                    }
                }
                Some("systemError") if stream.active.is_none() && stream.closed.is_empty() => {
                    stream.unknown_turn = false;
                    stream.agent_status(now, WorkerStatus::Failed, out);
                    route.emit(out, notice(Severity::Error, TURN_FAILED));
                }
                Some("systemError") if stream.active.as_ref().is_some_and(|active| active.as_str() == turn || (turn.is_empty() && stream.closed.is_empty())) => {
                    let failed = json!({"id":stream.active, "status":"failed"});
                    self.end(now, thread, &failed, out);
                }
                _ => {}
            },
            "thread/settings/updated" => {
                if let Some(settings) = applied(&params["threadSettings"], stream.preparing.as_ref().unwrap_or(&stream.settings)) {
                    if stream.preparing.as_ref().is_some_and(|wanted| wanted != &settings) {
                        stream.preparing = None;
                    }
                    stream.settings = settings.clone();
                    route.emit(out, AgentEvent::SettingsApplied(settings));
                } else if route.scope == Scope::Foreground {
                    self.disconnect(route.session, DisconnectReason::ProtocolError, SANDBOX.into(), out);
                    self.unsubscribe(route.session, thread, out);
                }
            }
            "thread/tokenUsage/updated" => {
                let current = stream.active.as_ref().map(NativeId::as_str) == Some(turn);
                let late = stream.active.is_none() && !stream.busy() && stream.last_context_turn.as_ref().map(NativeId::as_str) == Some(turn);
                if !current {
                    stream.usage.remember(&params["tokenUsage"], false);
                }
                if !current && !late {
                    self.diagnostics.dropped += 1;
                    return;
                }
                let usage = &params["tokenUsage"];
                if current {
                    stream.usage.observe(usage);
                }
                let model = stream.routed_model.as_deref().or(stream.settings.model.as_deref()).filter(|id| !id.is_empty() && *id != "default");
                let reported = string(usage, "model").or_else(|| string(&params, "model")).filter(|m| !m.is_empty() && *m != "default");
                if let Some(id) = reported.filter(|id| id.len() <= 256 && !id.contains(char::is_control) && !crate::credential(id)) {
                    if usage["last"]["inputTokens"].is_u64() && usage["last"]["outputTokens"].is_u64() {
                        route.emit(out, AgentEvent::EffectiveModel(id.to_owned()));
                    }
                }
                if let Some(used_tokens) = usage["last"]["totalTokens"].as_u64().filter(|_| reported.is_none() || model.is_none() || reported == model) {
                    let window_tokens = usage["modelContextWindow"].as_u64().filter(|n| *n > 0);
                    route.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens }));
                }
            }
            "turn/plan/updated" => {
                let steps = array(&params, "plan")
                    .iter()
                    .filter_map(|s| {
                        Some(PlanStep {
                            text: field(s, "step")?,
                            status: match string(s, "status") {
                                Some("completed") => PlanStatus::Done,
                                Some("inProgress") => PlanStatus::Active,
                                _ => PlanStatus::Pending,
                            },
                        })
                    })
                    .collect();
                route.emit(out, AgentEvent::Plan { key: stream.items.key(turn, None), steps });
            }
            "item/started" | "item/completed" => {
                if stream.unknown_turn {
                    self.begin(now, thread, turn, TurnOrigin::Unknown, out);
                }
                self.item(now, thread, turn, &params["item"], method == "item/completed", out);
            }
            "item/fileChange/patchUpdated" => stream.patch(turn, &params),
            "serverRequest/resolved" => self.approvals.resolved(thread, &params, out),
            "thread/compacted" => {
                self.diagnostics.deprecated += 1;
                stream.compacted(turn, out);
            }
            "error" if params["willRetry"] == false && !turn.is_empty() && stream.active.as_ref().map_or_else(|| stream.starting.is_some() || stream.missing_start(turn), |active| active.as_str() == turn) => {
                let error = params.get("error").filter(|v| !v.is_null()).unwrap_or(&params);
                let failed = json!({"id":turn,"status":"failed","error":error});
                self.end(now, thread, &failed, out);
            }
            "error" if !turn.is_empty() && stream.active.as_ref().is_none_or(|active| active.as_str() != turn) && (params["willRetry"] == true || stream.failed.as_ref().is_none_or(|failed| failed.as_str() != turn)) => {
                self.diagnostics.dropped += 1;
            }
            "error" if params["willRetry"] == true && !self.approvals.secret_sent => {
                let Some(turn) = stream.active.clone() else { return };
                if stream.retried.as_ref() != Some(&turn) {
                    stream.retried = Some(turn);
                    out.retrying = true;
                    let error = &params["error"];
                    let status = error["codexErrorInfo"].as_object().and_then(|info| info.values().find_map(|value| value["httpStatusCode"].as_u64()));
                    let info = &error["codexErrorInfo"];
                    let reason = string(error, "message").or_else(|| string(error, "additionalDetails")).or(info.as_str()).or_else(|| info.as_object()?.keys().next().map(String::as_str));
                    let mut retry = warnings::retry("Codex", status, reason, None, None);
                    if let AgentEvent::Notice { detail, .. } = &mut retry {
                        if let Some(reason) = rpc::cause(error, false).filter(|s| s.starts_with(syntra_core::failure::CYBER_BLOCKED)) {
                            *detail = Some(reason.into());
                        }
                    }
                    route.emit(out, retry);
                }
            }
            "error" | "warning" | "guardianWarning" | "configWarning" | "deprecationNotice" => {
                self.diagnostics.deprecated += u64::from(method == "deprecationNotice");
                let event = warning(&params, method, self.approvals.secret_sent);
                if let AgentEvent::Notice { severity: Severity::Warning, text, .. } = &event {
                    if text == syntra_core::failure::CYBER_WARNING && !turn.is_empty() && (stream.active.as_ref().is_some_and(|active| active.as_str() != turn) || stream.closed.iter().any(|old| old.as_str() == turn)) {
                        self.diagnostics.dropped += 1;
                        return;
                    }
                    if stream.warned.repeated(&event) {
                        return;
                    }
                }
                if let AgentEvent::Notice { severity: Severity::Error, text, .. } = &event {
                    if stream.reported.as_ref() == Some(text) {
                        return;
                    }
                    stream.reported = Some(text.clone());
                    if stream.active.is_none() && stream.child_owner == self.owner_epoch && account::exhausted(text) {
                        self.quota_exhausted(out);
                    }
                }
                route.emit(out, event);
            }
            "thread/closed" if route.scope == Scope::Foreground => self.disconnect(route.session, DisconnectReason::ProcessExited, phrase!("Codex closed the chat. Reconnect to continue.", "Codex закрыл чат. Подключитесь заново, чтобы продолжить.").into(), out),
            "thread/closed" => {
                self.approvals.close_thread(thread, out);
                if let Some(turn) = stream.active.take() {
                    stream.remember_end(turn.clone());
                    route.emit(out, AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Unknown });
                }
                stream.agent_status(now, WorkerStatus::Lost, out)
            }
            _ if params["delta"].is_string() => stream.delta(method, turn, string(&params, "itemId").unwrap_or_default(), string(&params, "delta").unwrap_or_default(), out),
            _ => self.diagnostics.unknown += 1,
        }
    }
}

pub(super) fn running(result: &Value) -> bool {
    string(&result["turn"], "status").is_none_or(|status| status == "inProgress")
}

const SANDBOX: &str = phrase!("Codex returned an unsupported sandbox policy. Check the CLI version and permission settings.", "Codex вернул неподдерживаемый режим изоляции. Проверьте версию CLI и настройки разрешений.");
const ATTACHMENT: &str = phrase!("An attachment is on another host. Choose files from the same host as the project.", "Вложение находится на другом компьютере. Выберите файлы там, где открыт проект.");
const DUPLICATE: &str = phrase!("Codex is already processing this message. Check the chat before resending.", "Codex уже обрабатывает это сообщение. Проверьте чат перед повторной отправкой.");
pub(super) const TURN_FAILED: &str = phrase!("Codex could not finish the turn. Check the last action before retrying.", "Codex не смог завершить ход. Проверьте последнее действие перед повторной попыткой.");

fn interactive_questions_notice(params: &Value) -> bool {
    const MESSAGE: &str = "Under-development features enabled: default_mode_request_user_input. Under-development features are incomplete and may behave unpredictably.";
    const HINT: &str = " To suppress this warning, set `suppress_unstable_features_warning = true` in ";
    let Some(fields) = params.as_object() else { return false };
    if fields.iter().any(|(key, value)| !matches!(key.as_str(), "message" | "threadId") && !value.is_null()) {
        return false;
    }
    let Some(rest) = string(params, "message").and_then(|s| s.strip_prefix(MESSAGE)) else { return false };
    rest.is_empty() || rest.strip_prefix(HINT).is_some_and(|path| !path.contains(['\n', '\r']) && (path.ends_with("/config.toml.") || path.ends_with("\\config.toml.")))
}

fn warning(v: &Value, method: &str, redacted: bool) -> AgentEvent {
    let severity = if method == "error" && v["willRetry"] != true { Severity::Error } else { Severity::Warning };
    if redacted {
        return notice(severity, phrase!("Codex diagnostic hidden after confidential input", "Диагностика Codex скрыта после ввода секретных данных"));
    }
    let text = match method {
        "configWarning" => phrase!("Diagnostic text hidden to protect sensitive data. Check the reported configuration entry.", "Текст диагностики скрыт для защиты данных. Проверьте указанную настройку."),
        "guardianWarning" => phrase!("Codex raised a safety warning. Review the requested action and permissions before continuing.", "Codex предупредил о риске. Проверьте запрошенное действие и разрешения перед продолжением."),
        "deprecationNotice" => phrase!("Codex detected a deprecated feature. Update the CLI and review its settings.", "Codex обнаружил устаревшую функцию. Обновите CLI и проверьте настройки."),
        "error" => phrase!("Codex reported a request error. Check the last action before retrying.", "Codex сообщил об ошибке запроса. Проверьте последнее действие перед повторной попыткой."),
        "warning" if string(v, "message").is_some_and(|s| s.starts_with("Under-development features enabled: ")) => {
            phrase!("Experimental Codex features are enabled. Their behavior may change.", "Включены экспериментальные функции Codex. Их поведение может измениться.")
        }
        _ if v["message"].is_null() && v["summary"].is_null() => phrase!("Codex sent a warning without a description.", "Codex прислал предупреждение без описания."),
        _ => phrase!("Codex sent a warning. Its contents were hidden to protect sensitive data.", "Codex прислал предупреждение. Его текст скрыт для защиты конфиденциальных данных."),
    };
    let parts = [string(v, "message"), string(v, "summary"), string(v, "details"), string(&v["error"], "message"), string(&v["error"], "additionalDetails")];
    if let Some(warning) = parts.into_iter().flatten().find_map(rpc::cyber_warning) {
        let text = if severity == Severity::Error { rpc::cause(&v["error"], false).filter(|s| s.starts_with(syntra_core::failure::CYBER_BLOCKED)).map(String::from).unwrap_or_else(|| syntra_core::failure::CYBER_BLOCKED.to_owned()) } else { warning.to_owned() };
        return AgentEvent::Notice { severity, text, detail: rpc::cyber_details(parts) };
    }
    let cause = rpc::cause(&v["error"], false).map(String::from).or_else(|| parts.into_iter().flatten().find_map(warnings::explanation).map(String::from));
    let safe = if method == "error" { rpc::safe_message } else { warnings::readable };
    let mut summary = cause.or_else(|| parts.into_iter().flatten().find_map(safe)).unwrap_or_else(|| text.into());
    let mut detail = [parts[2], parts[4], parts[0], parts[1], parts[3]].into_iter().flatten().filter_map(safe).find(|message| message != &summary);
    if method == "configWarning" {
        let start = &v["range"]["start"];
        let mut label = phrase!("Codex configuration", "Настройки Codex").to_owned();
        if string(v, "path").is_some_and(|p| p.rsplit(['/', '\\']).next() == Some("config.toml")) {
            label.push_str(" · config.toml");
        }
        if let Some(line) = start["line"].as_u64().filter(|n| (1..=1_000_000).contains(n)) {
            label.push_str(&format!(" · {} {line}", phrase!("line", "строка")));
            if let Some(col) = start["column"].as_u64().filter(|n| (1..=1_000_000).contains(n)) {
                label.push_str(&format!(", {} {col}", phrase!("column", "столбец")));
            }
        }
        if let Some(original) = parts[1].and_then(safe).filter(|s| *s != summary && detail.as_ref() != Some(s)) {
            detail = Some(match detail {
                Some(d) => format!("{original}\n{d}"),
                None => original,
            });
        }
        summary = format!("{label} · {summary}");
    }
    AgentEvent::Notice { severity, text: summary, detail }
}
