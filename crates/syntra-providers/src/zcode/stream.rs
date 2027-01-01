use super::*;
use crate::diagnostic::warnings;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    User,
    Background,
    Compaction,
}

pub(super) struct Agent {
    pub turn: String,
    pub child: String,
}

pub(super) struct Turn {
    pub id: NativeId,
    pub kind: Kind,
    pub execution: Option<String>,
    pub terminal: Option<(TurnOutcome, Instant)>,
    pub tools: HashMap<String, Operation>,
    pub running: HashSet<String>,
    pub finished: HashSet<String>,
    pub edits: tools::Edits,
    pub live: HashMap<String, tools::Live>,
    pub message_id: Option<String>,
    text: Option<NativeId>,
    emitted: bool,
    retrying: bool,
    compacting: bool,
    input: Option<NativeId>,
}

impl Turn {
    pub(super) fn tool_key(&self, call: &str) -> NativeId {
        format!("zcode-tool-{}-{call}", self.id.as_str()).into()
    }
    pub(super) fn close_text(&mut self, session: SessionId, out: &mut Outbox) {
        if let Some(key) = self.text.take() {
            out.emit(session, Scope::Foreground, AgentEvent::TextClosed { key });
        }
    }
}

fn display_text(s: &str) -> std::sync::Arc<str> {
    if s.contains(['\u{1e}', '\u{1f}']) {
        s.replace(['\u{1e}', '\u{1f}'], "�").into()
    } else {
        s.into()
    }
}

impl ZCode {
    pub(super) fn same_session(&self, v: &Value) -> bool {
        self.external.as_ref().is_some_and(|id| v["sessionId"] == id.as_str())
    }

    pub(super) fn context(&mut self, result: &Value, out: &mut Outbox) {
        let usage = &result["runtime"]["contextUsage"];
        if let (Some(used_tokens), Some(window)) = (usage["used"].as_u64(), usage["size"].as_u64().filter(|n| *n > 0)) {
            self.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens: Some(window) }));
        } else {
            self.emit(out, AgentEvent::ContextUnavailable);
        }
        self.jobs(&result["projection"]["backgroundJobs"], out);
    }

    pub(super) fn state(&mut self, state: &Value, out: &mut Outbox) {
        if !self.same_session(state) || state["scope"] != "session" {
            return;
        }
        match field(state, "reason") {
            "prompt_completed" | "prompt_failed" => {
                if self.settle(out) {
                    self.refresh_context(self.session, out);
                }
            }
            reason @ ("session_compacted" | "session_compact_cancelled" | "session_compact_failed") if self.compaction.is_some() => {
                if self.turn.as_ref().is_some_and(|turn| turn.kind == Kind::Compaction) {
                    if !self.settle(out) {
                        let outcome = match reason {
                            "session_compacted" => TurnOutcome::Completed,
                            "session_compact_cancelled" => TurnOutcome::Interrupted,
                            _ => TurnOutcome::Failed { message: COMPACT.into() },
                        };
                        self.finish(outcome, out);
                    }
                } else {
                    self.compaction = None;
                    self.emit(out, AgentEvent::Compacting(false));
                    if reason == "session_compacted" {
                        self.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic: false });
                    } else if reason == "session_compact_failed" {
                        self.reject(None, RejectReason::Refused, Some(COMPACT), out);
                    }
                }
                self.refresh_context(self.session, out);
            }
            _ => {}
        }
    }

    fn begin(&mut self, id: &str, payload: &Value, out: &mut Outbox) {
        if !valid(id) || self.turn.as_ref().is_some_and(|turn| turn.id.as_str() == id) {
            return;
        }
        if !self.settle(out) {
            self.finish(TurnOutcome::Unknown, out);
        }
        let turn = NativeId::from(id);
        let named = |value: &Value| value.as_str().filter(|id| valid(id)).map(NativeId::from);
        let input = named(&payload["inputId"]);
        let message = self.waiting.take_if(|waiting| input.as_ref() == Some(&waiting.key)).map(|waiting| waiting.key);
        let kind = if message.is_some() {
            Kind::User
        } else if input.is_some() && input.as_ref() == self.compaction.as_ref().map(|(command, _)| command) {
            Kind::Compaction
        } else {
            Kind::Background
        };
        self.materialized();
        self.turn = Some(Turn {
            id: turn.clone(),
            kind,
            execution: payload["foregroundExecutionId"].as_str().filter(|s| valid(s)).map(str::to_owned),
            terminal: None,
            tools: HashMap::new(),
            running: HashSet::new(),
            finished: HashSet::new(),
            edits: tools::Edits::default(),
            live: HashMap::new(),
            message_id: payload["messageId"].as_str().filter(|s| valid(s)).map(str::to_owned),
            text: None,
            emitted: false,
            retrying: false,
            compacting: false,
            input: input.clone(),
        });
        if let Some(message) = message {
            self.emit(out, AgentEvent::SettingsApplied(self.spec.settings.clone()));
            return self.emit(out, AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } });
        }
        let id = named(&payload["originMeta"]["workId"]).or(input).unwrap_or_else(|| turn.clone());
        match self.waiting.as_ref().map(|waiting| waiting.key.clone()) {
            Some(pending) => {
                self.emit(out, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown });
                self.emit(out, AgentEvent::BackgroundTurn { turn, id: Some(id), pending });
            }
            None => self.emit(out, AgentEvent::TurnStarted { turn, origin: TurnOrigin::Worker { id } }),
        }
    }

    pub(super) fn text_delta(&mut self, delta: &str, out: &mut Outbox) {
        let Some(turn) = self.turn.as_mut().filter(|turn| !delta.is_empty() && turn.kind != Kind::Compaction) else {
            return;
        };
        turn.retrying = false;
        let key = turn.text.get_or_insert_with(NativeId::unique).clone();
        turn.emitted = true;
        self.emit(out, AgentEvent::TextDelta { key, text: display_text(delta) });
    }

    fn model_stream(&mut self, payload: &Value, out: &mut Outbox) {
        if let Some(turn) = &mut self.turn {
            turn.retrying = false;
        }
        match field(payload, "kind") {
            "text_delta" => self.text_delta(field(payload, "delta"), out),
            "tool_call" => self.tool(payload, out),
            _ => {}
        }
    }

    fn terminal(&mut self, failed: bool, payload: &Value, out: &mut Outbox) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        if payload.get("inputId").is_some_and(|v| turn.input.as_ref().is_some_and(|input| v != input.as_str())) {
            return;
        }
        let id = turn.id.clone();
        let response = field(payload, "response");
        if !turn.emitted && !response.is_empty() && !failed && turn.kind != Kind::Compaction {
            out.emit(self.session, Scope::Foreground, AgentEvent::TextFinished { key: NativeId::unique(), text: display_text(response) });
        }
        turn.close_text(self.session, out);
        let usage = &payload["usage"];
        if usage["source"] == "provider" {
            let usage = TurnUsage {
                input: usage["inputTokens"].as_u64(),
                output: usage["outputTokens"].as_u64(),
                cached_input: usage["cacheReadTokens"].as_u64(),
                cache_write: usage["cacheWriteTokens"].as_u64(),
                total: usage["totalTokens"].as_u64(),
                reasoning: usage["reasoningTokens"].as_u64(),
                usage_source: Some(UsageSource::MainAgent),
                partial: !usage["inputTokens"].is_u64() || !usage["outputTokens"].is_u64() || turn.tools.values().any(|operation| operation.kind == OperationKind::SpawnAgent),
                ..Default::default()
            };
            out.emit(self.session, Scope::Foreground, AgentEvent::TurnUsage { turn: id.clone(), usage });
        }
        let outcome = match field(payload, "resultType") {
            "success" if !failed => TurnOutcome::Completed,
            "cancelled" if !failed => TurnOutcome::Interrupted,
            _ => {
                let error = &payload["error"];
                if super::kind(error) == syntra_core::failure::FailureKind::Quota {
                    out.emit(self.session, Scope::Foreground, AgentEvent::UsageLimit(UsageLimit { turn: id, account: None, limit_id: "zcode".into(), resets_at_ms: None, resumable: false, windows: vec![], blocking_ids: vec![] }));
                }
                TurnOutcome::Failed { message: if turn.kind == Kind::Compaction { compaction_failure(error) } else { failure(error) }.into() }
            }
        };
        let grace = if turn.kind == Kind::Background { Duration::from_millis(500) } else { Duration::from_secs(3) };
        turn.terminal = Some((outcome, Instant::now() + grace));
        self.clear_requests(|agent| agent.is_none(), out);
    }

    pub(super) fn settle(&mut self, out: &mut Outbox) -> bool {
        let Some((outcome, _)) = self.turn.as_mut().and_then(|turn| turn.terminal.take()) else { return false };
        self.finish(outcome, out);
        true
    }

    pub(super) fn finish(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        self.clear_requests(|agent| agent.is_none(), out);
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        self.pending.retain(|_, (request, _)| !matches!(request,Request::Stop(id) if *id==turn.id));
        turn.edits.flush(self.session, out);
        turn.close_text(self.session, out);
        if let Some(waiting) = &mut self.waiting {
            waiting.held |= !matches!(outcome, TurnOutcome::Completed | TurnOutcome::Unknown);
            waiting.deadline = Instant::now() + if waiting.queued && waiting.held { HOLD } else { ACKNOWLEDGED };
        }
        if turn.kind != Kind::Compaction {
            if let Some((_, deadline)) = &mut self.compaction {
                *deadline = Instant::now() + ACKNOWLEDGED;
            }
            self.end(turn.id, outcome, out);
            if turn.compacting {
                self.emit(out, AgentEvent::Compacting(false));
            }
            return;
        }
        if outcome == TurnOutcome::Completed {
            self.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic: false });
        }
        self.end(turn.id, outcome, out);
        if self.compaction.take().is_some() {
            self.emit(out, AgentEvent::Compacting(false));
        }
    }

    fn end(&self, turn: NativeId, outcome: TurnOutcome, out: &mut Outbox) {
        if !self.closed {
            self.emit(out, AgentEvent::TurnEnded { turn, outcome });
        }
    }

    pub(super) fn advance(&mut self, seq: u64) -> bool {
        let fresh = seq > self.last_seq;
        self.last_seq = self.last_seq.max(seq);
        fresh
    }

    pub(super) fn streaming(&self, turn: &str) -> bool {
        self.turn.as_ref().is_some_and(|active| active.id.as_str() == turn && active.terminal.is_none())
    }

    fn agent(&mut self, turn: &str, payload: &Value, out: &mut Outbox) {
        let Some(id) = payload["taskId"].as_str().filter(|id| valid(id)).map(NativeId::from) else { return };
        let child = field(payload, "childSessionId");
        if payload["status"] != "running" {
            self.agents.remove(&id);
            self.clear_requests(|agent| agent == Some(&id), out);
        } else if valid(turn) && valid(child) && (self.agents.len() < 256 || self.agents.contains_key(&id)) {
            self.agents.insert(id, Agent { turn: turn.into(), child: child.into() });
        }
    }

    fn retry(&mut self, payload: &Value, out: &mut Outbox) {
        let reason = field(payload, "reason");
        if payload["modelRequestSessionType"] != "main" || matches!(reason, "reasoning_signature_repair" | "auth_refresh") {
            return;
        }
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.terminal.is_none() && !turn.retrying) else { return };
        if self.pending.values().any(|(request, _)| matches!(request, Request::Stop(id) if *id == turn.id)) {
            return;
        }
        turn.retrying = true;
        self.emit(out, warnings::retry("ZCode", payload["statusCode"].as_u64(), Some(reason), payload["attempt"].as_u64(), payload["delayMs"].as_u64()));
    }

    fn superseded(&mut self, payload: &Value, out: &mut Outbox) {
        if payload["discardedTextBytes"].as_u64().is_none_or(|bytes| bytes == 0) {
            return;
        }
        let Some(turn) = &mut self.turn else { return };
        if let Some(key) = turn.text.clone() {
            turn.close_text(self.session, out);
            out.emit(self.session, Scope::Foreground, AgentEvent::AssistantSuperseded { turn: turn.id.clone(), key });
        }
    }

    fn compacted(&mut self, payload: &Value, out: &mut Outbox) {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.kind != Kind::Compaction) else { return };
        let compacting = matches!(field(payload, "status"), "started" | "retrying");
        let changed = std::mem::replace(&mut turn.compacting, compacting) != compacting;
        if payload["status"] == "completed" {
            turn.close_text(self.session, out);
            self.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic: true });
            self.workers.soon();
        }
        if changed {
            self.emit(out, AgentEvent::Compacting(compacting));
        }
    }

    fn guidance_queued(&mut self, payload: &Value) {
        if let Some(waiting) = self.waiting.as_mut().filter(|waiting| payload["inputId"] == waiting.key.as_str()) {
            if let Some(input) = &mut waiting.guidance {
                *input = field(payload, "pendingInputId").to_owned();
            }
        }
    }

    fn guidance_read(&mut self, payload: &Value, out: &mut Outbox) {
        let read = self.waiting.take_if(|waiting| {
            let Some(input) = &waiting.guidance else { return false };
            let named = !input.is_empty() && items(&payload["pendingInputIds"]).iter().any(|id| id == input.as_str());
            named || items(&payload["drainedInputs"]).iter().any(|entry| entry["intent"]["sourceCommandId"] == waiting.key.as_str())
        });
        if let Some(waiting) = read {
            if let Some(turn) = &mut self.turn {
                turn.close_text(self.session, out);
            }
            self.emit(out, AgentEvent::MessageAccepted { key: waiting.key });
        }
    }

    pub(super) fn event(&mut self, event: &Value, out: &mut Outbox) {
        if !self.ready || !self.same_session(event) {
            return;
        }
        let Some(seq) = event["seq"].as_u64() else {
            self.unread.malformed = self.unread.malformed.saturating_add(1);
            return;
        };
        if !self.advance(seq) {
            return;
        }
        let payload = &event["payload"];
        let kind = field(event, "type");
        let turn_id = field(event, "turnId");
        if kind == "turn.started" {
            return self.begin(turn_id, payload, out);
        }
        if kind == "session.closed" {
            return self.disconnect(DisconnectReason::ProcessExited, LOST, out);
        }
        if kind == "session.updated" && payload["taskId"].is_string() {
            self.workers.soon();
            if payload["taskKind"] == "subagent" {
                self.agent(turn_id, payload, out);
            }
            return;
        }
        if kind == "session.updated" && self.turn.as_ref().is_some_and(|t| t.id.as_str() == turn_id) {
            if payload["type"] == "model_retry_scheduled" {
                self.retry(payload, out);
            } else if payload["operationId"].is_string() && matches!(field(payload, "trigger"), "auto" | "reactive") {
                self.compacted(payload, out);
            } else {
                self.file_changes(payload);
            }
            return;
        }
        if !self.streaming(turn_id) {
            if matches!(kind, "permission.resolved" | "userInput.resolved") {
                self.withdraw(field(payload, "requestId"), out);
            }
            return;
        }
        match kind {
            "model.streaming" => self.model_stream(payload, out),
            "tool.updated" => self.tool(payload, out),
            "streamRecovery.updated" => self.superseded(payload, out),
            "turn.steerQueued" => self.guidance_queued(payload),
            "turn.steerDrained" => self.guidance_read(payload, out),
            "permission.resolved" | "userInput.resolved" => {
                self.withdraw(field(payload, "requestId"), out);
                if payload["decision"] == "deny" {
                    self.denied(field(payload, "toolCallId"), out);
                }
            }
            "part.upserted" if payload["part"]["type"] == "tool" => self.part(&payload["part"], out),
            "turn.completed" | "turn.failed" => self.terminal(kind == "turn.failed", payload, out),
            "permission.requested" | "userInput.requested" | "message.upserted" | "part.started" | "part.upserted" | "part.delta" | "session.titleUpdated" | "checkpoint.created" => {}
            _ => self.unread.unknown = self.unread.unknown.saturating_add(1),
        }
    }
}
