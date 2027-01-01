use super::*;
use std::sync::Arc;

#[derive(Default)]
struct Progress {
    snapshot: Option<Arc<str>>,
    streams: Option<CommandStreams>,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    reset: bool,
}

pub(super) struct Tool {
    pub key: NativeId,
    operation: Operation,
    scope: Scope,
    start: i64,
    pub decision: Option<ApprovalResolution>,
    questions: Option<Vec<Question>>,
    progress: Progress,
    cancelled: bool,
    changes: Vec<FileChange>,
}

pub(super) struct Turn {
    pub id: NativeId,
    pub message: NativeId,
    pub started: bool,
    pub compact: bool,
    compacted: bool,
    compressing: bool,
    pub cancelling: bool,
    cancel_sent: bool,
    pub tools: HashMap<String, Tool>,
    done: Recent,
    children: HashMap<String, Worker>,
    streams: HashMap<Scope, NativeId>,
    usage: Option<TurnUsage>,
    rounds: Recent,
    retrying: bool,
    resync: bool,
    final_sync: bool,
    promoted: Option<NativeId>,
    terminal: Option<TurnOutcome>,
}

impl Turn {
    pub fn new(id: NativeId, message: NativeId, compact: bool) -> Self {
        Self {
            id,
            message,
            started: false,
            compact,
            compacted: false,
            compressing: compact,
            cancelling: false,
            cancel_sent: false,
            tools: HashMap::new(),
            done: Recent::default(),
            children: HashMap::new(),
            streams: HashMap::new(),
            usage: None,
            rounds: Recent::default(),
            retrying: false,
            resync: false,
            final_sync: false,
            promoted: None,
            terminal: None,
        }
    }

    pub(super) fn accepts_decisions(&self) -> bool {
        self.started && !self.cancelling && self.terminal.is_none()
    }

    fn usage(&mut self, frame: &Value) {
        let v = &frame["_meta"]["usage"];
        if !v.is_object() {
            return;
        }
        let segment = field(&frame["_meta"]["qwenTranscript"], "segmentId");
        if safe(segment) && !self.rounds.insert(segment) {
            return;
        }
        let missing = list(&frame["_meta"]["usageMissing"]);
        let prev = self.usage;
        let mut usage = prev.unwrap_or_default();
        let sum = |total: Option<u64>, field: &str| -> Option<u64> {
            if field == "inputTokens" && missing.iter().any(|side| side == "input")
                || field == "outputTokens" && missing.iter().any(|side| side == "output")
                || field == "totalTokens" && v[field] == 0 && (!missing.is_empty() || v["inputTokens"] != 0 || v["outputTokens"] != 0)
            {
                return None;
            }
            if prev.is_some() {
                total?.checked_add(v[field].as_u64()?)
            } else {
                v[field].as_u64()
            }
        };
        usage.input = sum(usage.input, "inputTokens");
        usage.output = sum(usage.output, "outputTokens");
        usage.cached_input = sum(usage.cached_input, "cachedReadTokens");
        usage.cache_write = sum(usage.cache_write, "cachedWriteTokens");
        usage.reasoning = sum(usage.reasoning, if v["thoughtTokens"].is_number() { "thoughtTokens" } else { "reasoningTokens" });
        usage.total = sum(usage.total, "totalTokens");
        usage.partial |= self.resync || usage.input.is_none() || usage.output.is_none();
        usage.usage_source = Some(UsageSource::MainAgent);
        self.usage = Some(usage);
    }

    fn close(&mut self, s: SessionId, scope: &Scope, out: &mut Outbox) {
        if let Some(key) = self.streams.remove(scope) {
            out.emit(s, scope.clone(), AgentEvent::TextClosed { key });
        }
    }
}

fn failed() -> TurnOutcome {
    TurnOutcome::Failed { message: FAILED.into() }
}

fn terminal(v: &Value) -> TurnOutcome {
    if v["promptCancelled"] == true || matches!(field(v, "stopReason"), "cancelled" | "canceled") {
        TurnOutcome::Interrupted
    } else if failure_detail(0, v) != FAILED {
        TurnOutcome::Failed { message: failure_detail(0, v).into() }
    } else if v["promptBlocked"] == true || matches!(field(v, "stopReason"), "refusal" | "max_tokens" | "max_turn_requests") {
        failed()
    } else {
        TurnOutcome::Completed
    }
}

impl Tool {
    fn update_progress(&mut self, session: SessionId, v: &Value, out: &mut Outbox) {
        let p = &mut self.progress;
        let raw = &v["rawOutput"];
        p.exit_code = raw["exitCode"].as_i64().or_else(|| raw["exit_code"].as_i64()).or_else(|| v["_meta"]["exitCode"].as_i64()).and_then(|n| i32::try_from(n).ok()).or(p.exit_code);
        p.duration_ms = raw["durationMs"].as_u64().or_else(|| v["_meta"]["durationMs"].as_u64()).or(p.duration_ms);
        if raw["type"] == "ask_user_question_answers" {
            p.snapshot = None;
            p.streams = None;
            return;
        }
        let Some(mut output) = crate::acp::output(v) else { return };
        let terminal = matches!(field(v, "status"), "completed" | "failed" | "cancelled");
        let limit = if terminal { 2 << 20 } else { 128 << 10 };
        p.streams = None;
        if credential_marker(&output) {
            p.snapshot = None;
            p.reset = true;
            return;
        }
        if output.len() > limit {
            let end = output.floor_char_boundary(limit);
            output = format!("{}\n…", &output[..end]).into();
        } else if let (Some(stdout), Some(_)) = (raw["stdout"].as_str(), raw["stderr"].as_str()) {
            p.streams = Some(CommandStreams { stdout_end: stdout.len() as u64, stderr_start: stdout.len() as u64 });
        }
        if !terminal && !p.reset {
            if let Some(chunk) = output.strip_prefix(p.snapshot.as_deref().unwrap_or_default()) {
                if !chunk.is_empty() {
                    out.emit(session, self.scope.clone(), AgentEvent::OperationOutput { key: self.key.clone(), chunk: chunk.into() });
                }
            } else {
                p.reset = true;
            }
        }
        p.snapshot = Some(output);
    }
}

fn finish_tool(session: SessionId, tool: Tool, status: OperationStatus, now: i64, out: &mut Outbox) {
    let Progress { snapshot: output, streams, exit_code, duration_ms, .. } = tool.progress;
    let duration_ms = duration_ms.or_else(|| u64::try_from(now.checked_sub(tool.start)?).ok());
    let changes = if status == OperationStatus::Succeeded { tool.changes } else { vec![] };
    let result = OperationResult { status, streams, exit_code, duration_ms, output, changes, error: None };
    out.emit(session, tool.scope, AgentEvent::OperationFinished { key: tool.key, result });
}

impl QwenAdapter {
    pub(super) fn active(&self, id: &NativeId) -> bool {
        self.turn.as_ref().is_some_and(|t| t.id == *id)
    }
    pub(super) fn begin(&mut self, out: &mut Outbox) {
        let Some(t) = self.turn.as_mut().filter(|t| !t.started) else { return };
        t.started = true;
        out.emit(self.session, Scope::Foreground, AgentEvent::MessageAccepted { key: t.message.clone() });
        out.emit(self.session, Scope::Foreground, AgentEvent::TurnStarted { turn: t.id.clone(), origin: TurnOrigin::User { message: t.message.clone() } });
        if t.compact {
            out.emit(self.session, Scope::Foreground, AgentEvent::Compacting(true));
        }
        if let Some(model) = &self.settings.accepted.model {
            self.emit(out, AgentEvent::EffectiveModel(model.clone()));
        }
        self.schedule_tasks();
    }

    pub(super) fn finish(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        if !self.closed && self.decisions.pending.values().any(|p| p.vote.is_some()) {
            if let Some(t) = self.turn.as_mut() {
                t.terminal = Some(outcome);
            }
            return;
        }
        let Some(t) = self.turn.take() else { return };
        self.outstanding.retain(|_, (_, r)| !matches!(r, Request::Prompt(_) | Request::Turn(_) | Request::Cancel(_) | Request::SendNow | Request::Vote(_) | Request::Status(..)));
        for key in self.decisions.pending.keys().cloned().collect::<Vec<_>>() {
            self.withdraw(&key, ApprovalResolution::Withdrawn, out);
        }
        if !t.started {
            self.emit(out, AgentEvent::MessageUnconfirmed { key: t.message });
            return;
        }
        for (scope, key) in t.streams {
            out.emit(self.session, scope, AgentEvent::TextClosed { key });
        }
        let status = if outcome == TurnOutcome::Interrupted { OperationStatus::Cancelled } else { OperationStatus::Unknown };
        for tool in t.tools.into_values() {
            finish_tool(self.session, tool, status, -1, out);
        }
        for mut child in t.children.into_values().filter(|c| c.status == WorkerStatus::Running) {
            child.status = WorkerStatus::Lost;
            out.emit(self.session, Scope::Worker(child.id.clone()), AgentEvent::TurnEnded { turn: t.id.clone(), outcome: TurnOutcome::Unknown });
            if !self.work.tracked(&child.id) {
                self.emit(out, AgentEvent::WorkerUpserted(child));
            }
        }
        if t.compressing {
            self.emit(out, AgentEvent::Compacting(false));
        }
        if let Some(usage) = t.usage {
            self.emit(out, AgentEvent::TurnUsage { turn: t.id.clone(), usage });
        }
        self.emit(out, AgentEvent::TurnEnded { turn: t.id, outcome });
        self.tasks(out);
        if t.compact || t.compacted {
            self.refresh_context(self.session, out);
        }
        if let Some(next) = t.promoted.filter(|_| !self.closed) {
            self.promote(next.as_str(), out);
            self.sync(out);
        }
    }

    pub(super) fn finish_after_vote(&mut self, out: &mut Outbox) {
        if let Some(outcome) = self.turn.as_mut().and_then(|t| t.terminal.take()) {
            self.finish(outcome, out)
        }
    }

    pub(super) fn scope(&self, v: &Value) -> Option<Scope> {
        let t = self.turn.as_ref()?;
        let meta = &v["_meta"];
        if let Some(parent) = meta["parentToolCallId"].as_str() {
            return t.children.get(parent).filter(|child| child.status == WorkerStatus::Running).map(|child| Scope::Worker(child.id.clone()));
        }
        if let Some(tool) = t.tools.get(field(v, "toolCallId")) {
            return Some(tool.scope.clone());
        }
        (meta["agent"]["kind"] != "subagent" && meta["subagentProgress"] != true).then_some(Scope::Foreground)
    }

    fn tool(&mut self, now: i64, scope: Scope, v: &Value, out: &mut Outbox) {
        let raw = field(v, "toolCallId");
        let Some(t) = self.turn.as_mut() else { return };
        if !safe(raw) || t.done.set.contains(raw) {
            return;
        }
        if t.tools.len() >= 64 && !t.tools.contains_key(raw) {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return;
        }
        if !t.tools.contains_key(raw) {
            t.close(self.session, &scope, out);
        }
        let previous = t.tools.get(raw);
        if previous.is_some_and(|op| op.scope != scope) {
            return;
        }
        let mut operation = crate::acp::operation(ProviderKind::Qwen, v, &self.spec.cwd.path, previous.map(|op| &op.operation));
        if operation.title == "ACP" {
            operation.title = "Qwen Code".into();
        }
        let questions = (scope == Scope::Foreground).then(|| interactions::async_questions(v)).flatten();
        if operation.input.as_deref().is_some_and(credential_marker) || v["_meta"]["toolName"] == "ask_user_question_async" && questions.is_none() {
            operation.input = None;
        }
        operation.background = previous.is_some_and(|op| op.operation.background) || v["rawInput"]["run_in_background"] == true || v["rawInput"]["is_background"] == true;
        let mut changes = crate::acp::changes(v, operation.kind);
        let mut budget = 256usize << 10;
        for change in &mut changes {
            if let Some(diff) = change.diff.as_deref() {
                if diff.len() > budget || credential_marker(diff) {
                    change.diff = None;
                } else {
                    budget -= diff.len();
                }
            }
        }
        let fresh = previous.is_none();
        let tool = t.tools.entry(raw.to_owned()).or_insert_with(|| Tool { key: NativeId::unique(), operation: operation.clone(), scope: scope.clone(), start: now, changes: vec![], decision: None, questions: None, progress: Progress::default(), cancelled: false });
        if scope == Scope::Foreground && (v["rawInput"].is_object() || v["_meta"]["provenance"] == "mcp") {
            tool.questions = questions;
        }
        tool.cancelled |= v["_meta"]["toolLifecycle"]["outcome"] == "cancelled";
        if !changes.is_empty() {
            tool.changes = changes;
        }
        let key = tool.key.clone();
        if fresh {
            out.emit(self.session, scope.clone(), AgentEvent::OperationStarted { key: key.clone(), operation: operation.clone() });
        } else if tool.operation != operation {
            tool.operation = operation.clone();
            out.emit(self.session, scope.clone(), AgentEvent::OperationUpdated { key: key.clone(), operation: operation.clone() });
        }
        if operation.kind == OperationKind::SpawnAgent && !t.children.contains_key(raw) && t.children.len() < 32 {
            let parent = match &scope {
                Scope::Worker(key) => Some(key.clone()),
                _ => None,
            };
            let role = v["_meta"]["subagentType"].as_str().or_else(|| v["rawInput"]["subagent_type"].as_str()).filter(|s| safe(s)).map(str::to_owned);
            let mut worker = Worker {
                id: NativeId::unique(),
                run: 0,
                kind: WorkerKind::Agent,
                parent,
                operation: Some(key),
                title: operation.title.clone(),
                role,
                status: WorkerStatus::Running,
                started_ms: Some(now),
                ended_ms: None,
                summary: None,
                output_path: None,
                can_stop: false,
                can_message: false,
            };
            self.work.launch(raw, &mut worker);
            let id = worker.id.clone();
            t.children.insert(raw.to_owned(), worker.clone());
            out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker));
            out.emit(self.session, Scope::Worker(id.clone()), AgentEvent::TurnStarted { turn: t.id.clone(), origin: TurnOrigin::Worker { id } });
        }
        tool.update_progress(self.session, v, out);
        let status = match field(v, "status") {
            "completed" => OperationStatus::Succeeded,
            "cancelled" => OperationStatus::Cancelled,
            "failed" if tool.decision == Some(ApprovalResolution::Denied) => OperationStatus::Denied,
            "failed" if tool.cancelled || v["_meta"]["wasCancelled"] == true => OperationStatus::Cancelled,
            "failed" => OperationStatus::Failed,
            _ => return,
        };
        if let Some(child) = t.children.get_mut(raw).filter(|w| w.status == WorkerStatus::Running) {
            let scope = Scope::Worker(child.id.clone());
            if let Some(key) = t.streams.remove(&scope) {
                out.emit(self.session, scope.clone(), AgentEvent::TextClosed { key });
            }
            let (state, outcome) = match status {
                OperationStatus::Succeeded => (WorkerStatus::Completed, TurnOutcome::Completed),
                OperationStatus::Cancelled => (WorkerStatus::Stopped, TurnOutcome::Interrupted),
                _ => (WorkerStatus::Failed, failed()),
            };
            child.status = state;
            child.ended_ms = Some(now);
            child.summary = tool.progress.snapshot.as_deref().filter(|text| !text.trim().is_empty() && text.len() <= 8192).map(str::to_owned);
            self.work.ended(child);
            out.emit(self.session, scope, AgentEvent::TurnEnded { turn: t.id.clone(), outcome });
            if !self.work.tracked(&child.id) {
                out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(child.clone()));
            }
        }
        if let Some(mut tool) = t.tools.remove(raw) {
            t.done.insert(raw);
            if let Some(questions) = tool.questions.take().filter(|_| status == OperationStatus::Succeeded) {
                self.offer_questions(raw, Some(tool.key.clone()), questions, out);
            }
            finish_tool(self.session, tool, status, now, out);
        }
        if operation.kind == OperationKind::SpawnAgent || operation.background {
            self.tasks(out);
        }
    }

    fn update(&mut self, now: i64, v: &Value, out: &mut Outbox) {
        let Some(scope) = self.scope(v) else { return };
        let Some(t) = self.turn.as_mut() else { return };
        let content = &v["content"];
        if scope == Scope::Foreground {
            let phase = field(&v["_meta"]["contextCompression"], "phase");
            if phase == "progress" && !t.compressing {
                t.compressing = true;
                out.emit(self.session, scope.clone(), AgentEvent::Compacting(true));
            }
            if phase == "done" && (!t.compacted || t.compressing) {
                t.compacted = true;
                out.emit(self.session, scope.clone(), AgentEvent::HistoryBoundary { compacted: true, automatic: !t.compact });
            }
            if t.compressing && matches!(phase, "done" | "noop" | "failed" | "error") {
                t.compressing = false;
                out.emit(self.session, scope.clone(), AgentEvent::Compacting(false));
            }
        }
        match field(v, "sessionUpdate") {
            "agent_message_chunk" => {
                if scope == Scope::Foreground {
                    t.usage(v);
                }
                if content["type"] == "text" {
                    let text = field(content, "text");
                    if text.is_empty() {
                        return;
                    }
                    let key = t.streams.entry(scope.clone()).or_insert_with(NativeId::unique).clone();
                    out.emit(self.session, scope, AgentEvent::TextDelta { key, text: text.into() })
                } else if let Some(image) = crate::images::part(content) {
                    t.close(self.session, &scope, out);
                    out.emit(self.session, scope, AgentEvent::Image { key: NativeId::unique(), image, alt: String::new() });
                }
            }
            "usage_update" if scope == Scope::Foreground => {
                if let Some(used_tokens) = v["used"].as_u64() {
                    self.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens: v["size"].as_u64().filter(|n| *n > 0) }));
                }
            }
            "tool_call" | "tool_call_update" => self.tool(now, scope, v, out),
            "plan" => {
                let steps = list(&v["entries"])
                    .iter()
                    .take(256)
                    .filter_map(|row| {
                        let status = match field(row, "status") {
                            "pending" => PlanStatus::Pending,
                            "in_progress" => PlanStatus::Active,
                            "completed" => PlanStatus::Done,
                            _ => return None,
                        };
                        let text = row["content"].as_str().filter(|s| s.len() <= 8192 && !credential_marker(s))?.to_owned();
                        Some(PlanStep { text, status })
                    })
                    .collect();
                out.emit(self.session, scope, AgentEvent::Plan { key: t.id.clone(), steps });
            }
            _ => {}
        }
    }

    pub(super) fn remember_mid_turn(&mut self, message: NativeId, answer: bool) {
        if self.accepted_mid_turn.len() >= 128 {
            self.accepted_mid_turn.pop_front();
        }
        self.accepted_mid_turn.push_back((message, answer));
    }

    fn promote(&mut self, prompt: &str, out: &mut Outbox) {
        let Some(index) = self.accepted_mid_turn.iter().position(|(id, _)| id.as_str() == prompt) else { return };
        if self.turn.is_some() {
            return;
        }
        let Some((id, answer)) = self.accepted_mid_turn.remove(index) else { return };
        let mut turn = Turn::new(id.clone(), id.clone(), false);
        turn.started = true;
        self.turn = Some(turn);
        let origin = if answer { TurnOrigin::Unknown } else { TurnOrigin::User { message: id.clone() } };
        self.emit(out, AgentEvent::TurnStarted { turn: id, origin });
        if let Some(model) = &self.settings.accepted.model {
            self.emit(out, AgentEvent::EffectiveModel(model.clone()));
        }
        self.schedule_tasks();
    }

    pub(super) fn event(&mut self, now: i64, name: &str, envelope: &Value, out: &mut Outbox) {
        let v = if envelope["type"] == name { &envelope["data"] } else { envelope };
        if !self.same(v) || name != "permission_request" && crate::hidden_text(v) {
            return;
        }
        let update = v.get("update").unwrap_or(v);
        if matches!(name, "session_update" | "permission_request" | "turn_complete" | "turn_error" | "pending_prompt_started" | "retry_status")
            && [envelope.get("originatorClientId"), v.get("originatorClientId")].into_iter().flatten().any(|id| id.as_str() != self.client.as_deref())
        {
            return;
        }
        let prompt = envelope["promptId"].as_str().or_else(|| v["promptId"].as_str()).or_else(|| update["_meta"]["promptId"].as_str());
        match name {
            "session_died" | "session_closed" => return self.fail("session_died", out),
            "permission_resolved" | "permission_already_resolved" => {
                self.resolved(v, name == "permission_resolved", out);
                self.finish_after_vote(out);
                return;
            }
            "pending_prompt_started" if self.turn.as_ref().is_none_or(|t| t.terminal.is_some()) => {
                if let Some(id) = prompt.filter(|id| v["promptId"] == *id && envelope.get("originatorClientId").is_none_or(|s| s.as_str() == self.client.as_deref()) && v["backgroundTurn"].is_null() && envelope["backgroundTurn"].is_null()) {
                    if let Some(t) = self.turn.as_mut() {
                        t.promoted = self.accepted_mid_turn.iter().find(|(mid, _)| mid.as_str() == id).map(|(mid, _)| mid.clone());
                    } else {
                        self.promote(id, out);
                    }
                }
                return;
            }
            "mid_turn_message_injected" => {
                if self.turn.as_ref().is_none_or(|t| prompt.is_some_and(|id| id != t.id.as_str())) || !v["backgroundTurn"].is_null() || !envelope["backgroundTurn"].is_null() {
                    return;
                }
                for (i, message) in list(&v["messages"]).iter().enumerate() {
                    if let Some(text) = message.as_str() {
                        let id = v["messageIds"][i].as_str().unwrap_or_default();
                        self.accepted_mid_turn.retain(|(m, _)| m.as_str() != id);
                        if self.has("session_async_user_questions") {
                            self.observe_reply(text, id, out);
                        }
                    }
                }
                if self.decisions.pending.values().all(|p| p.vote.is_none()) {
                    self.finish_after_vote(out);
                }
                return;
            }
            "session_update" if update["sessionUpdate"] == "available_commands_update" => return self.commands(update, out),
            "session_update" if update["sessionUpdate"] == "session_info_update" => {
                let title = field(update, "title");
                if safe(title) {
                    out.title = Some((self.session, title.to_owned()));
                }
            }
            "model_switched" if self.ready && self.prompt.is_none() => {
                self.refresh_models(out);
                return;
            }
            "model_switch_failed" if self.prompt.is_none() => {
                self.warn(out, MODEL_CHANGE);
                return;
            }
            "approval_mode_changed" if self.ready && self.prompt.is_none() => {
                self.settings.mode_changed(v["next"].as_str().unwrap_or_else(|| field(v, "mode")), out, self.session);
                return;
            }
            "state_resync_required" | "client_evicted" => return self.sync(out),
            "sub_session_task_changed" if self.has("session_tasks") => {
                self.tasks(out);
                return;
            }
            _ => {}
        }
        let Some(t) = &self.turn else { return };
        if prompt.is_some_and(|id| id != t.id.as_str())
            || v.get("promptId").is_some_and(|id| id != t.id.as_str())
            || update["_meta"].get("promptId").is_some_and(|id| id != t.id.as_str())
            || !v["backgroundTurn"].is_null()
            || !envelope["backgroundTurn"].is_null()
            || !update["_meta"]["backgroundTurn"].is_null()
        {
            return;
        }
        if prompt.is_none() {
            if name == "permission_request" {
                self.sync(out);
            }
            return;
        }
        self.begin(out);
        match name {
            "session_update" => self.update(now, update, out),
            "permission_request" => self.permission(v, out),
            "retry_status" => {
                out.retrying = true;
                if let Some(t) = self.turn.as_mut().filter(|t| !t.retrying) {
                    t.retrying = true;
                    self.warn(out, phrase!("Qwen Code is retrying this turn.", "Qwen Code повторяет попытку в текущем ходе."));
                }
            }
            "turn_complete" | "turn_error" => {
                let outcome = if name == "turn_complete" { terminal(v) } else { TurnOutcome::Failed { message: failure_detail(0, v).into() } };
                let can_reconcile = self.has("session_turn_status");
                if let Some(t) = self.turn.as_mut().filter(|t| t.resync && can_reconcile) {
                    t.terminal = Some(outcome);
                    let id = t.id.clone();
                    self.turn_status(id, out);
                } else {
                    self.finish(outcome, out);
                }
            }
            _ => {}
        }
    }

    pub(super) fn turn_status(&mut self, id: NativeId, out: &mut Outbox) {
        if !self.outstanding.values().any(|(_, r)| matches!(r,Request::Turn(t) if t==&id)) {
            let path = format!("/turns/{}", id.as_str());
            self.request(Request::Turn(id), &path, Value::Null, out);
        }
    }
    pub(super) fn interrupt(&mut self, id: NativeId, out: &mut Outbox) {
        if !self.has("session_cancel") || !self.has("session_turn_status") {
            self.reject(out, None, RejectReason::Unsupported, None);
            return;
        }
        let Some(t) = self.turn.as_mut().filter(|t| t.started && !t.cancelling) else {
            self.reject(out, None, RejectReason::Busy, None);
            return;
        };
        t.cancelling = true;
        t.cancel_sent = false;
        self.turn_status(id, out)
    }
    fn cancel(&mut self, id: NativeId, out: &mut Outbox) {
        let Some(t) = self.turn.as_mut().filter(|t| !t.cancel_sent) else {
            return;
        };
        t.cancel_sent = true;
        let path = format!("/pending-prompts/{}", id.as_str());
        self.request(Request::Cancel(id), &path, Value::Null, out)
    }
    pub(super) fn status(&mut self, id: &NativeId, ok: bool, v: &Value, out: &mut Outbox) {
        if !ok || v["promptId"] != id.as_str() || v.get("originatorClientId").is_some_and(|client| client.as_str() != self.client.as_deref()) {
            self.disconnect(DisconnectReason::ProtocolError, UNKNOWN, out);
            return;
        }
        self.begin(out);
        let Some(t) = self.turn.as_mut() else { return };
        match field(v, "state") {
            "running" | "queued" if t.cancelling && t.cancel_sent => {
                self.emit(out, AgentEvent::InterruptRejected { turn: id.clone(), detail: UNKNOWN.into() });
            }
            "running" | "queued" if t.cancelling => self.cancel(id.clone(), out),
            "running" if t.terminal.is_none() => {}
            "queued" => {}
            "completed" | "cancelled" | "error" => {
                if t.resync {
                    if let Some(text) = v["resultText"].as_str().filter(|text| !text.is_empty() && v["resultTruncated"] != true && !crate::hidden_text(v)) {
                        let key = t.streams.entry(Scope::Foreground).or_insert_with(NativeId::unique).clone();
                        out.emit(self.session, Scope::Foreground, AgentEvent::TextFinished { key, text: text.into() });
                    } else if v["resultTruncated"] == true && !t.final_sync {
                        t.final_sync = true;
                        self.sync(out);
                        return;
                    } else if t.terminal.is_none() || v["resultTruncated"] == true {
                        self.warn(out, phrase!("Some Qwen Code output may be missing. Check the original session.", "Часть ответа Qwen Code могла не сохраниться. Проверьте исходную сессию."));
                    }
                }
                let outcome = match field(v, "state") {
                    "cancelled" => TurnOutcome::Interrupted,
                    "error" => TurnOutcome::Failed { message: failure_detail(0, v).into() },
                    _ => terminal(v),
                };
                self.finish(outcome, out)
            }
            _ => self.disconnect(DisconnectReason::ProtocolError, UNKNOWN, out),
        }
    }
    pub(super) fn sync(&mut self, out: &mut Outbox) {
        if self.syncing.is_some() {
            return;
        }
        self.syncing = Some(Instant::now() + Duration::from_secs(60));
        if let Some(t) = self.turn.as_mut() {
            t.resync = true;
        }
        out.write(Some(self.session), encode(json!({"op":"sync"})));
    }
    pub(super) fn reconcile(&mut self, status: &Value, transcript: &Value, pending: &Value, tasks: &Value, queue: &Value, out: &mut Outbox) {
        if [status, transcript, tasks, queue].iter().any(|v| !self.same(v)) {
            self.disconnect(DisconnectReason::TargetMismatch, HISTORY, out);
            return;
        }
        self.task_update(tasks, out);
        let mut active = list(&queue["pendingPrompts"]).iter().filter(|row| row["state"] == "running");
        let running = active.next().filter(|row| active.next().is_none() && status["hasActivePrompt"] == true && row.get("originatorClientId").is_none_or(|s| s.as_str() == self.client.as_deref())).and_then(|row| row["promptId"].as_str());
        if let Some(id) = running {
            if let Some(t) = &mut self.turn {
                if t.id.as_str() != id {
                    t.promoted = self.accepted_mid_turn.iter().find(|(mid, _)| mid.as_str() == id).map(|(mid, _)| mid.clone());
                }
            } else {
                self.promote(id, out);
            }
        }
        let Some(t) = self.turn.as_mut() else { return };
        t.resync = true;
        if let Some(u) = &mut t.usage {
            u.partial = true;
        }
        let id = t.id.clone();
        let mut records = HashSet::new();
        let mut text = String::new();
        let mut belongs = false;
        for event in list(&transcript["events"]) {
            let v = &event["data"];
            let meta = &v["_meta"];
            if event["type"] != "session_update" || !self.same(v) || crate::hidden_text(v) {
                continue;
            }
            belongs = belongs_to_prompt(v, id.as_str(), belongs);
            if !belongs || meta.get("parentToolCallId").is_some() {
                continue;
            }
            let key = field(&meta["qwenTranscript"], "segmentId");
            if !safe(key) || !records.insert(key) {
                continue;
            }
            match field(v, "sessionUpdate") {
                "tool_call" | "tool_call_update" => text.clear(),
                "agent_message_chunk" if v["content"]["type"] == "text" => text.push_str(field(&v["content"], "text")),
                _ => {}
            }
        }
        if !text.is_empty() && status["hasActivePrompt"] == false && self.turn.as_ref().is_some_and(|t| t.started) {
            if let Some(t) = self.turn.as_mut() {
                let key = t.streams.entry(Scope::Foreground).or_insert_with(NativeId::unique).clone();
                self.emit(out, AgentEvent::TextFinished { key, text: text.into() });
            }
        }
        self.recheck_votes(running == Some(id.as_str()), pending, out);
        if !self.active(&id) {
            return;
        }
        if running == Some(id.as_str()) {
            self.begin(out);
            self.reconcile_questions(transcript, queue, out);
            self.pending_snapshot(pending, out);
        } else {
            self.withdraw_stale(pending, out);
        }
        if self.has("session_turn_status") {
            self.turn_status(id, out)
        } else if status["hasActivePrompt"] != true {
            self.disconnect(DisconnectReason::ProtocolError, UNKNOWN, out);
        }
    }
}
const MODEL_CHANGE: &str = phrase!("Qwen Code could not switch models.", "Qwen Code не смог сменить модель.");
