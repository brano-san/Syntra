use super::*;

pub(super) struct Turn {
    pub id: NativeId,
    pub execution: Option<String>,
    pub terminal: Option<(TurnOutcome, Instant)>,
    pub tools: HashMap<String, Operation>,
    pub running: HashSet<String>,
    pub finished: HashSet<String>,
    pub edits: tools::Edits,
    pub message_id: Option<String>,
    text: Option<NativeId>,
    emitted: bool,
    input: NativeId,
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
                let Some((outcome, _)) = self.turn.as_mut().and_then(|turn| turn.terminal.take()) else {
                    return;
                };
                self.finish(outcome, out);
                self.refresh_context(self.session, out);
            }
            "session_compacted" | "session_compact_cancelled" | "session_compact_failed" if self.compact_until.is_some() => {
                self.compact_until = None;
                self.emit(out, AgentEvent::Compacting(false));
                if state["reason"] == "session_compacted" {
                    self.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic: false });
                } else if state["reason"] == "session_compact_failed" {
                    self.reject(None, RejectReason::Refused, Some(MODEL), out);
                }
                self.refresh_context(self.session, out);
            }
            _ => {}
        }
    }

    fn begin(&mut self, id: &str, payload: &Value, out: &mut Outbox) {
        if self.turn.is_some() || !valid(id) {
            return;
        }
        let Some((message, _)) = self.waiting.as_ref() else {
            return;
        };
        if payload["inputId"] != message.as_str() {
            return;
        }
        let message = message.clone();
        self.waiting = None;
        self.materialized();
        let turn = NativeId::from(id);
        self.turn = Some(Turn {
            id: turn.clone(),
            execution: payload["foregroundExecutionId"].as_str().filter(|s| valid(s)).map(str::to_owned),
            terminal: None,
            tools: HashMap::new(),
            running: HashSet::new(),
            finished: HashSet::new(),
            edits: tools::Edits::default(),
            message_id: payload["messageId"].as_str().filter(|s| valid(s)).map(str::to_owned),
            text: None,
            emitted: false,
            input: message.clone(),
        });
        self.emit(out, AgentEvent::SettingsApplied(self.spec.settings.clone()));
        self.emit(out, AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } });
    }

    fn model_stream(&mut self, payload: &Value, out: &mut Outbox) {
        match field(payload, "kind") {
            "text_delta" => {
                let delta = field(payload, "delta");
                if delta.is_empty() {
                    return;
                }
                let Some(turn) = &mut self.turn else {
                    return;
                };
                let key = turn.text.get_or_insert_with(NativeId::unique).clone();
                turn.emitted = true;
                self.emit(out, AgentEvent::TextDelta { key, text: display_text(delta) });
            }
            "tool_call" => self.tool(payload, out),
            _ => {}
        }
    }

    fn terminal(&mut self, failed: bool, payload: &Value, out: &mut Outbox) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        if payload.get("inputId").is_some_and(|v| v != turn.input.as_str()) {
            return;
        }
        let id = turn.id.clone();
        let response = field(payload, "response");
        if !turn.emitted && !response.is_empty() && !failed {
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
                usage_source: Some(UsageSource::ModelTotals),
                partial: !usage["inputTokens"].is_u64() || !usage["outputTokens"].is_u64(),
                ..Default::default()
            };
            out.emit(self.session, Scope::Foreground, AgentEvent::TurnUsage { turn: id.clone(), usage });
        }
        let outcome = match field(payload, "resultType") {
            "success" if !failed => TurnOutcome::Completed,
            "cancelled" if !failed => TurnOutcome::Interrupted,
            _ => {
                let error = &payload["error"];
                if syntra_core::failure::FailureKind::classify(field(error, "message")) == syntra_core::failure::FailureKind::Quota {
                    out.emit(self.session, Scope::Foreground, AgentEvent::UsageLimit(UsageLimit { turn: id, account: None, limit_id: "zcode".into(), resets_at_ms: None, resumable: false, windows: vec![], blocking_ids: vec![] }));
                }
                TurnOutcome::Failed { message: failure(error).into() }
            }
        };
        turn.terminal = Some((outcome, Instant::now() + Duration::from_secs(3)));
        self.clear_requests(out);
    }

    pub(super) fn finish(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        self.clear_requests(out);
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        self.pending.retain(|_, (request, _)| !matches!(request,Request::Stop(id) if *id==turn.id));
        turn.edits.flush(self.session, out);
        turn.close_text(self.session, out);
        if !self.closed {
            self.emit(out, AgentEvent::TurnEnded { turn: turn.id, outcome });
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
        if seq <= self.last_seq {
            return;
        }
        self.last_seq = seq;
        let payload = &event["payload"];
        let kind = field(event, "type");
        let turn_id = field(event, "turnId");
        if kind == "turn.started" {
            return self.begin(turn_id, payload, out);
        }
        if kind == "session.closed" {
            return self.disconnect(DisconnectReason::ProcessExited, LOST, out);
        }
        if kind == "session.updated" && self.turn.as_ref().is_some_and(|t| t.id.as_str() == turn_id) {
            self.file_changes(payload);
            return;
        }
        if !self.turn.as_ref().is_some_and(|t| t.id.as_str() == turn_id && t.terminal.is_none()) {
            return;
        }
        match kind {
            "model.streaming" => self.model_stream(payload, out),
            "tool.updated" => self.tool(payload, out),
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
