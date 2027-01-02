use super::*;
use crate::diagnostic::warnings;
use serde::Deserialize;
use std::borrow::Cow;

pub(super) struct Turn {
    pub id: NativeId,
    pub message: NativeId,
    pub started: bool,
    pub slash: Option<(String, u64)>,
    pub cancelling: bool,
    pub activity: Option<Instant>,
    pub access: PermissionMode,
    pub tools: HashMap<String, tools::Tool>,
    pub(super) streams: HashMap<Scope, Stream>,
    pub(super) children: HashMap<NativeId, Worker>,
    compactions: HashSet<String>,
    retrying: bool,
}

#[derive(Default)]
pub(super) struct Stream {
    pub(super) text: Option<NativeId>,
    message: Option<String>,
    thought: String,
    notices: warnings::Recent,
}

impl Stream {
    pub(super) fn close(&mut self, session: SessionId, scope: &Scope, out: &mut Outbox) {
        if let Some(key) = self.text.take() {
            out.emit(session, scope.clone(), AgentEvent::TextClosed { key });
        }
        if !self.thought.is_empty() {
            out.emit(session, scope.clone(), AgentEvent::ReasoningSummary { key: NativeId::unique(), text: std::mem::take(&mut self.thought).into() });
        }
    }
}

impl Turn {
    pub(super) fn new(message: NativeId, access: PermissionMode) -> Self {
        Self { id: NativeId::unique(), message, slash: None, started: false, cancelling: false, activity: None, access, tools: HashMap::new(), streams: HashMap::new(), children: HashMap::new(), compactions: HashSet::new(), retrying: false }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextFrame<'a> {
    #[serde(borrow)]
    jsonrpc: Cow<'a, str>,
    #[serde(borrow)]
    method: Cow<'a, str>,
    #[serde(borrow)]
    params: TextParams<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextParams<'a> {
    #[serde(borrow, rename = "sessionId")]
    session: Cow<'a, str>,
    #[serde(borrow)]
    update: TextUpdate<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextUpdate<'a> {
    #[serde(borrow, rename = "sessionUpdate")]
    kind: Cow<'a, str>,
    #[serde(borrow, default, rename = "messageId")]
    message: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: TextContent<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextContent<'a> {
    #[serde(borrow, rename = "type")]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

impl<'a> TextFrame<'a> {
    fn parse(line: &'a [u8]) -> Option<Self> {
        const KIND: &[u8] = b"agent_message_chunk";
        if !line[..line.len().min(1024)].windows(KIND.len()).any(|part| part == KIND) {
            return None;
        }
        let frame: Self = serde_json::from_slice(line).ok()?;
        let update = &frame.params.update;
        let plain = |text: &str| !text.contains(['\u{1e}', '\u{1f}']);
        let known = frame.jsonrpc == "2.0" && frame.method == "session/update" && update.kind == "agent_message_chunk" && update.content.kind == "text";
        (known && plain(&frame.params.session) && update.message.as_deref().is_none_or(plain) && plain(&update.content.text)).then_some(frame)
    }
}

fn command_names(agent: ProviderKind, v: &Value) -> Vec<String> {
    let allowed = if agent == ProviderKind::Kimi { kimi_command_name } else { acp_slash_allowed };
    let mut names: Vec<_> = items(&v["availableCommands"]).iter().filter_map(|c| identifier(field(c, "name"))).filter(|name| allowed(name)).take(256).map(str::to_owned).collect();
    names.sort_unstable();
    names.dedup();
    names
}

pub(super) fn context(v: &Value) -> Option<ContextUsage> {
    Some(ContextUsage { used_tokens: v["used"].as_u64()?, window_tokens: v["size"].as_u64().filter(|n| *n > 0) })
}

pub(super) fn parent_update(v: &Value) -> bool {
    let meta = &v["_meta"];
    meta["opencode/child-session"].is_null() && meta["parentToolCallId"].is_null() && meta["agent"]["kind"] != "subagent"
}

impl AcpAdapter {
    fn session_notice(&self, v: &Value) -> AgentEvent {
        let severity = field(v, "severity");
        let title = field(v, "title");
        let mut event = warnings::notice(self.agent.label(), None, title, v["description"].as_str(), false);
        if let AgentEvent::Notice { text, severity: level, .. } = &mut event {
            if severity == "error" {
                *text = format!("{} · {text}", phrase!("Agent error", "Ошибка агента"));
            } else if severity != "warning" {
                *level = Severity::Info;
            }
        }
        event
    }

    pub(super) fn opening_update(&mut self, params: &Value) {
        let v = &params["update"];
        let Some(id) = identifier(field(params, "sessionId")).filter(|_| parent_update(v)) else { return };
        match field(v, "sessionUpdate") {
            "notice" if self.opening_notices.len() < 8 => {
                let event = self.session_notice(v);
                if !self.opening_notices.iter().any(|(old, notice)| old.as_str() == id && notice == &event) {
                    self.opening_notices.push((id.into(), event));
                }
            }
            "available_commands_update" => self.opening_commands = Some((id.into(), command_names(self.agent, v))),
            "usage_update" => {
                if let Some(usage) = context(v) {
                    self.opening_context = Some((id.into(), usage));
                }
            }
            _ => {}
        }
    }

    pub(super) fn set_commands(&mut self, names: Vec<String>, out: &mut Outbox) {
        if self.commands != names {
            self.command_revision = self.command_revision.wrapping_add(1);
            self.commands.clone_from(&names);
            self.emit(out, AgentEvent::CommandsListed { names });
        }
    }

    pub(super) fn begin(&mut self, out: &mut Outbox) {
        if let Some(turn) = self.turn.as_mut().filter(|t| !t.started) {
            turn.started = true;
            self.notices.clear();
            let origin = if turn.activity.is_some() {
                TurnOrigin::Worker { id: turn.message.clone() }
            } else {
                out.emit(self.session, Scope::Foreground, AgentEvent::MessageAccepted { key: turn.message.clone() });
                TurnOrigin::User { message: turn.message.clone() }
            };
            out.emit(self.session, Scope::Foreground, AgentEvent::TurnStarted { turn: turn.id.clone(), origin });
            if let Some(model) = &self.config.settings.model {
                self.emit(out, AgentEvent::EffectiveModel(model.clone()));
            }
        }
    }

    pub(super) fn scope(&mut self, v: &Value, out: &mut Outbox) -> Option<Scope> {
        if self.agent == ProviderKind::Acp(AcpAgent::Qwen) {
            return self.qwen_scope(v, out);
        }
        let child = &v["_meta"]["opencode/child-session"];
        if self.agent != ProviderKind::Acp(AcpAgent::OpenCode) || !child.is_object() {
            return Some(Scope::Foreground);
        }
        let id = NativeId::from(identifier(field(child, "id"))?);
        let turn = self.turn.as_mut()?;
        if !turn.children.contains_key(&id) {
            if turn.children.len() >= 32 {
                return None;
            }
            let parent = identifier(field(child, "parentID")).map(NativeId::from).filter(|p| turn.children.contains_key(p));
            let title = identifier(field(child, "title")).unwrap_or(id.as_str()).to_string();
            let worker = Worker { id: id.clone(), run: 1, kind: WorkerKind::Agent, parent, operation: None, title, role: None, status: WorkerStatus::Running, started_ms: None, ended_ms: None, summary: None, output_path: None, can_stop: false, can_message: false };
            turn.children.insert(id.clone(), worker.clone());
            out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker));
            out.emit(self.session, Scope::Worker(id.clone()), AgentEvent::TurnStarted { turn: turn.id.clone(), origin: TurnOrigin::Worker { id: id.clone() } });
        }
        Some(Scope::Worker(id))
    }

    pub(super) fn update(&mut self, v: &Value, source: tools::Source, out: &mut Outbox) {
        if self.kimi.is_some() && self.kimi_update(v, out) {
            return;
        }
        let kind = field(v, "sessionUpdate");
        let meta = &v["_meta"];
        if kind == "notice" {
            let event = self.session_notice(v);
            if parent_update(v) {
                if !self.notices.repeated(&event) {
                    self.emit(out, event);
                }
            } else if self.turn.is_some() {
                if let Some(scope @ Scope::Worker(_)) = self.scope(v, out) {
                    if let Some(turn) = self.turn.as_mut() {
                        if !turn.streams.entry(scope.clone()).or_default().notices.repeated(&event) {
                            out.emit(self.session, scope, event);
                        }
                    }
                }
            }
            return;
        }
        if parent_update(v) {
            match kind {
                "session_info_update" => {
                    if let Some(name) = v["title"].as_str().filter(|s| s.len() <= 1024 && !s.contains(char::is_control) && !tools::credentials(s)) {
                        out.title = Some((self.session, name.to_owned()));
                    }
                    if self.agent != ProviderKind::Acp(AcpAgent::OpenCode) || !(meta["opencode/retry"].is_object() || meta["opencode/compaction"].is_object()) {
                        return;
                    }
                }
                "usage_update" => {
                    if let Some(usage) = context(v) {
                        self.emit(out, AgentEvent::Context(usage));
                    }
                    return;
                }
                "available_commands_update" => {
                    self.set_commands(command_names(self.agent, v), out);
                    return;
                }
                "config_option_update" => {
                    self.config_update(v, out);
                    return;
                }
                "current_mode_update" => {
                    self.changed_mode(field(v, "currentModeId"), out);
                    return;
                }
                _ => {}
            }
        }
        if !self.wake(v) {
            return;
        }
        self.touch();
        self.begin(out);
        let Some(scope) = self.scope(v, out) else { return };
        let Some(turn) = self.turn.as_mut() else { return };
        let stream = turn.streams.entry(scope.clone()).or_default();
        let content = &v["content"];
        match kind {
            "agent_message_chunk" | "agent_thought_chunk" if content["type"] == "text" => {
                self.text_chunk(scope, kind == "agent_thought_chunk", v["messageId"].as_str(), field(content, "text"), out);
            }
            "agent_message_chunk" => {
                if let Some(image) = crate::images::part(content) {
                    stream.close(self.session, &scope, out);
                    out.emit(self.session, scope, AgentEvent::Image { key: NativeId::unique(), image, alt: String::new() });
                }
            }
            "tool_call" | "tool_call_update" => {
                stream.close(self.session, &scope, out);
                self.tool(scope, v, source, out);
            }
            "plan" if v["entries"].is_array() => {
                stream.close(self.session, &scope, out);
                let steps = items(&v["entries"])
                    .iter()
                    .take(512)
                    .filter_map(|entry| {
                        let status = match field(entry, "status") {
                            "completed" => PlanStatus::Done,
                            "in_progress" => PlanStatus::Active,
                            "pending" => PlanStatus::Pending,
                            _ => return None,
                        };
                        Some(PlanStep { status, text: entry["content"].as_str()?.to_owned() })
                    })
                    .collect();
                out.emit(self.session, scope, AgentEvent::Plan { key: turn.id.clone(), steps })
            }
            "session_info_update" if self.agent == ProviderKind::Acp(AcpAgent::OpenCode) => {
                let marker = &meta["opencode/compaction"];
                if let Some(id) = identifier(field(marker, "messageId")).filter(|_| marker["status"] == "completed" && turn.compactions.len() < 256) {
                    if turn.compactions.insert(id.into()) {
                        out.emit(self.session, scope, AgentEvent::HistoryBoundary { compacted: true, automatic: marker["reason"] == "auto" })
                    }
                } else if scope == Scope::Foreground && !turn.cancelling && !turn.retrying && meta["opencode/retry"].is_object() {
                    turn.retrying = true;
                    let retry = &meta["opencode/retry"];
                    let error = &retry["error"];
                    let reason = error["message"].as_str().or(error["type"].as_str()).or(retry["message"].as_str());
                    let event = warnings::retry(self.agent.label(), error["status"].as_u64(), reason, retry["attempt"].as_u64(), retry["retryDelayMs"].as_u64());
                    out.emit(self.session, scope, event);
                }
            }
            _ => {}
        }
    }

    fn text_chunk(&mut self, scope: Scope, thought: bool, message: Option<&str>, text: &str, out: &mut Outbox) {
        let Some(turn) = self.turn.as_mut().filter(|_| !text.is_empty()) else { return };
        if scope == Scope::Foreground && !turn.cancelling && std::mem::take(&mut turn.retrying) {
            out.emit(self.session, scope.clone(), crate::diagnostic::recovered());
        }
        let stream = turn.streams.entry(scope.clone()).or_default();
        if let Some(message) = message.filter(|id| stream.message.as_deref() != Some(*id)).and_then(identifier) {
            if stream.message.replace(message.to_owned()).is_some() {
                stream.close(self.session, &scope, out);
            }
        }
        if !thought {
            if !stream.thought.is_empty() {
                stream.close(self.session, &scope, out)
            }
            let key = stream.text.get_or_insert_with(NativeId::unique).clone();
            out.emit(self.session, scope, AgentEvent::TextDelta { key, text: text.into() })
        } else {
            if stream.text.is_some() || stream.thought.len() + text.len() > 64 << 10 {
                stream.close(self.session, &scope, out)
            }
            stream.thought.push_str(text);
            if stream.thought.len() >= 64 << 10 {
                stream.close(self.session, &scope, out)
            }
        }
    }

    pub(super) fn text_delta(&mut self, line: &[u8], out: &mut Outbox) -> bool {
        if self.closed || self.probe || self.kimi.is_some() || line.len() > 64 << 10 || !self.turn.as_ref().is_some_and(|turn| turn.started) {
            return false;
        }
        let Some(delta) = TextFrame::parse(line).filter(|delta| self.external.as_ref().is_some_and(|id| id.as_str() == delta.params.session)) else { return false };
        self.release(out);
        self.touch();
        let update = &delta.params.update;
        self.text_chunk(Scope::Foreground, false, update.message.as_deref(), &update.content.text, out);
        true
    }

    pub(super) fn interrupt(&mut self, turn: NativeId, out: &mut Outbox) {
        let Some(active) = self.turn.as_mut().filter(|t| t.id == turn && t.started) else {
            self.reject(out, None, RejectReason::StaleTurn, None);
            return;
        };
        if active.cancelling {
            self.reject(out, None, RejectReason::Busy, None);
            return;
        }
        active.cancelling = true;
        if let Some(activity) = active.activity.as_mut() {
            *activity = Instant::now();
        }
        self.deadline = self.kimi.as_ref().and_then(kimi::State::stop_deadline);
        out.write_urgent(self.session, Some(turn), encode(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.external}})));
        self.cancel_requests(true, out)
    }

    pub(super) fn completed(&mut self, result: &Value, out: &mut Outbox) {
        self.begin(out);
        let usage = &result["usage"];
        if let Some(turn) = self.turn.as_ref().filter(|_| usage.is_object()) {
            let input = usage["inputTokens"].as_u64();
            let output = usage["outputTokens"].as_u64();
            let total = usage["totalTokens"].as_u64();
            if input.is_some() || output.is_some() || total.is_some() {
                let usage = TurnUsage {
                    input,
                    output,
                    total,
                    partial: total.is_none() && (input.is_none() || output.is_none()) || self.agent == ProviderKind::Acp(AcpAgent::MiniMax) && result["_meta"]["minimax-code/turn"]["usageIncomplete"] == true,
                    cached_input: usage["cachedReadTokens"].as_u64(),
                    cache_write: usage["cachedWriteTokens"].as_u64(),
                    reasoning: usage["thoughtTokens"].as_u64(),
                    ..Default::default()
                };
                self.emit(out, AgentEvent::TurnUsage { turn: turn.id.clone(), usage });
            }
        }
        let outcome = match field(result, "stopReason") {
            "end_turn" => TurnOutcome::Completed,
            "cancelled" => TurnOutcome::Interrupted,
            "max_tokens" => TurnOutcome::Failed { message: phrase!("The agent reached the token limit.", "Агент достиг лимита токенов.").into() },
            "max_turn_requests" => TurnOutcome::Failed { message: phrase!("The agent reached the request limit for this turn.", "Агент достиг лимита запросов за ход.").into() },
            "refusal" => TurnOutcome::Failed { message: phrase!("The agent declined this request.", "Агент отказался выполнить запрос.").into() },
            _ => TurnOutcome::Failed { message: PROTOCOL.into() },
        };
        self.finish(outcome, out)
    }

    pub(super) fn finish(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        if !self.closed {
            self.begin(out)
        }
        self.cancel_requests(false, out);
        let Some(turn) = self.turn.take() else { return };
        if !turn.started {
            return;
        }
        self.kimi_settle(&turn.id, &outcome, out);
        if turn.retrying && !turn.cancelling && outcome == TurnOutcome::Completed {
            self.emit(out, crate::diagnostic::recovered());
        }
        for (scope, mut stream) in turn.streams {
            stream.close(self.session, &scope, out)
        }
        let status = if outcome == TurnOutcome::Interrupted { OperationStatus::Cancelled } else { OperationStatus::Unknown };
        self.detached_tools = if outcome == TurnOutcome::Completed { turn.tools.iter().filter(|(_, tool)| !tool.denied).map(|(raw, _)| raw.clone()).collect() } else { HashSet::new() };
        for (raw, tool) in turn.tools {
            self.completed_tools.insert(raw);
            out.emit(self.session, tool.scope.clone(), tool.finish(status));
        }
        for (id, mut worker) in turn.children {
            if worker.status != WorkerStatus::Running {
                continue;
            }
            out.emit(self.session, Scope::Worker(id), AgentEvent::TurnEnded { turn: turn.id.clone(), outcome: TurnOutcome::Unknown });
            worker.status = WorkerStatus::Lost;
            self.emit(out, AgentEvent::WorkerUpserted(worker));
        }
        if !self.closed {
            self.emit(out, AgentEvent::TurnEnded { turn: turn.id, outcome })
        }
    }
}
