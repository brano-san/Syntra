use super::*;
use crate::diagnostic::warnings;
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Frame<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    subtype: &'a str,
    uuid: Option<&'a str>,
    user_message_uuid: Option<&'a str>,
    user_message_uuids: Value,
    #[serde(rename = "isReplay")]
    replay: bool,
    supersedes: Value,
    command_uuid: Option<&'a str>,
    state: Value,
    session_id: Option<&'a str>,
    #[serde(borrow)]
    suggestion: Option<&'a serde_json::value::RawValue>,
    pub parent_tool_use_id: Option<&'a str>,
    agent_id: Option<&'a str>,
    api_message_id: Option<&'a str>,
    #[serde(borrow)]
    event: Event<'a>,
    model: Option<String>,
    message: Value,
    tool_use_result: Value,
    tool_result_meta: Value,
    request_id: Value,
    request: Value,
    response: Value,
    rate_limit_info: Value,
    pub tasks: Value,
    pub task_id: Option<&'a str>,
    pub tool_use_id: Option<&'a str>,
    pub run_id: Option<&'a str>,
    pub task_type: Option<&'a str>,
    pub subagent_type: Option<&'a str>,
    pub description: Option<String>,
    pub prompt: Value,
    pub summary: Option<String>,
    pub output_file: Option<String>,
    pub patch: Value,
    pub status: Value,
    pub start_time: Option<i64>,
    pub is_backgrounded: Option<bool>,
    #[serde(rename = "permissionMode")]
    mode: Option<&'a str>,
    compact_metadata: Value,
    slash_commands: Value,
    terminal_slash_commands: Value,
    commands: Value,
    usage: Value,
    model_usage_since_last_result: Value,
    #[serde(rename = "modelUsage")]
    models: Value,
    terminal_reason: Option<&'a str>,
    is_error: bool,
    errors: Value,
    result: Option<String>,
    num_turns: Option<u64>,
    result_index: Option<u64>,
    #[serde(deserialize_with = "present_origin")]
    origin: Option<Value>,
    api_error_status: Option<u16>,
    error_status: Option<u16>,
    retry_delay_ms: Option<u64>,
    error_category: Value,
    level: Value,
    tag: Value,
    content: Value,
    prevent_continuation: Value,
    attempt: Option<u64>,
    error: Value,
}

fn present_origin<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl Frame<'_> {
    fn prompt_ids(&self) -> impl Iterator<Item = &str> {
        let (single, many) = if self.kind == "user" && self.replay { (self.uuid, &[][..]) } else { (self.user_message_uuid, items(&self.user_message_uuids)) };
        single.into_iter().chain(many.iter().filter_map(Value::as_str)).filter(|id| !id.is_empty())
    }

    fn progress(&self) -> bool {
        match (self.kind, self.subtype) {
            ("system", "hook_started" | "hook_progress" | "hook_response" | "compact_boundary" | "thinking_tokens" | "init") => true,
            ("system", "status") => self.status == "compacting" || self.status == "requesting",
            ("stream_event", _) => !matches!(self.event.kind, "" | "ping"),
            ("assistant", _) => true,
            _ => false,
        }
    }
}

#[derive(Default)]
pub(super) struct Parent {
    pub user: bool,
    pub slash: bool,
    saw_text: bool,
    identified: bool,
    followed: Vec<NativeId>,
    prompt: Option<NativeId>,
    after_write: bool,
    notification: Option<NativeId>,
    pub(super) paused: bool,
    resumed: bool,
    pending: VecDeque<Option<String>>,
    usage: Option<TurnUsage>,
    missing_usage: bool,
    pub had_agents: bool,
}

impl Parent {
    pub fn notify(&mut self, run: Option<&str>) {
        if self.pending.len() == LIMIT {
            self.pending.pop_front();
        }
        self.pending.push_back(run.map(str::to_owned));
    }

    fn account(&mut self, next: Option<TurnUsage>) -> Option<TurnUsage> {
        self.missing_usage |= next.is_none();
        if let Some(next) = next {
            self.usage = Some(if let Some(prev) = self.usage {
                let add = |a: Option<u64>, b: Option<u64>| a?.checked_add(b?);
                let input = add(prev.input, next.input);
                let output = add(prev.output, next.output);
                TurnUsage {
                    input,
                    output,
                    cached_input: add(prev.cached_input, next.cached_input),
                    cache_write: add(prev.cache_write, next.cache_write),
                    api_list_usd_micros: add(prev.api_list_usd_micros, next.api_list_usd_micros),
                    main_agent_tokens: add(prev.main_agent_tokens, next.main_agent_tokens),
                    usage_source: if prev.usage_source == next.usage_source { prev.usage_source } else { Some(UsageSource::Mixed) },
                    partial: prev.partial || next.partial || add(input, output).is_none(),
                    ..Default::default()
                }
            } else {
                next
            });
        }
        if let Some(usage) = &mut self.usage {
            if self.missing_usage {
                usage.partial = true;
                usage.main_agent_tokens = None;
            }
            if usage.partial {
                usage.api_list_usd_micros = None;
            }
        }
        self.usage
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    index: u32,
    #[serde(borrow)]
    message: Part<'a>,
    #[serde(borrow)]
    content_block: Part<'a>,
    #[serde(borrow)]
    delta: Part<'a>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Part<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    id: Option<&'a str>,
    usage: Value,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

#[derive(Default)]
pub(super) struct Message {
    next: u32,
    open: BTreeMap<u32, Block>,
}

struct Block {
    kind: String,
    tool: Option<NativeId>,
    key: NativeId,
    stopped: bool,
}

fn listed_micros(models: &serde_json::Map<String, Value>) -> Option<u64> {
    let amount = models.iter().try_fold(0_f64, |sum, (name, model)| {
        if name.trim().is_empty() || model["provider"] != "firstParty" || model["costBasis"] != "list" {
            return None;
        }
        let price = model["costUSD"].as_f64().filter(|v| v.is_finite() && *v >= 0.)?;
        Some(sum + price)
    })?;
    let micros = (amount * 1_000_000.).round();
    (micros.is_finite() && micros >= 1. && micros < u64::MAX as f64).then_some(micros as u64)
}

fn model_totals(data: &Value, metered: bool) -> Option<TurnUsage> {
    let models = data.as_object().filter(|m| !m.is_empty())?;
    let sum = |key: &str| models.values().try_fold(0_u64, |total, model| total.checked_add(model[key].as_u64()?));
    let cached = sum("cacheReadInputTokens")?;
    let written = sum("cacheCreationInputTokens")?;
    let input = sum("inputTokens")?.checked_add(cached)?.checked_add(written)?;
    let output = sum("outputTokens")?;
    input.checked_add(output)?;
    Some(TurnUsage { input: Some(input), output: Some(output), cached_input: Some(cached), cache_write: Some(written), api_list_usd_micros: if metered { listed_micros(models) } else { None }, usage_source: Some(UsageSource::ModelTotals), ..Default::default() })
}

fn result_usage(frame: &Frame<'_>, metered: bool, agents: bool, interrupted: bool) -> Option<TurnUsage> {
    let usage = &frame.usage;
    let input = usage["input_tokens"].as_u64();
    let output = usage["output_tokens"].as_u64();
    let cached_input = usage["cache_read_input_tokens"].as_u64();
    let cache_write = usage["cache_creation_input_tokens"].as_u64();
    let cache = |name: &str| usage.get(name).map_or(Some(0), Value::as_u64);
    let input = input.and_then(|n| n.checked_add(cache("cache_read_input_tokens")?)).and_then(|n| n.checked_add(cache("cache_creation_input_tokens")?));
    let main_agent_tokens = input.zip(output).and_then(|(i, o)| i.checked_add(o));
    if let Some(mut total) = model_totals(&frame.model_usage_since_last_result, metered) {
        total.main_agent_tokens = main_agent_tokens;
        return Some(total);
    }
    if input.is_none() && output.is_none() {
        return None;
    }
    let invalid_models = !frame.model_usage_since_last_result.is_null() && !frame.model_usage_since_last_result.as_object().is_some_and(|m| m.is_empty());
    let partial = agents || invalid_models || main_agent_tokens.is_none() || interrupted && main_agent_tokens == Some(0);
    Some(TurnUsage { input, output, cached_input, cache_write, main_agent_tokens, usage_source: Some(UsageSource::MainAgent), partial, ..Default::default() })
}

fn message_tokens(usage: &Value) -> Option<u64> {
    let mut total = usage["input_tokens"].as_u64()?;
    for key in ["cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"] {
        if let Some(value) = usage.get(key) {
            total = total.saturating_add(value.as_u64()?);
        }
    }
    Some(total)
}

fn context_window(models: &Value, model: Option<&str>) -> Option<u64> {
    let models = models.as_object()?;
    let mut candidates = models.iter().filter(|(id, data)| match model {
        Some(name) => *id == name || data["canonicalModel"] == name,
        None => true,
    });
    let (_, data) = candidates.next()?;
    data["contextWindow"].as_u64().filter(|n| *n > 0 && candidates.next().is_none())
}

impl ClaudeAdapter {
    fn new_uuid(&mut self, uuid: &str) -> bool {
        let id = NativeId::from(uuid);
        if !self.uuids.insert(id.clone()) {
            return false;
        }
        self.recent.push_back(id);
        if self.recent.len() > LIMIT {
            if let Some(old) = self.recent.pop_front() {
                self.uuids.remove(&old);
            }
        }
        true
    }

    fn prompt_suggestion(&mut self, f: &Frame<'_>, size: usize, out: &mut Outbox) {
        if !self.prompt_suggestions || self.signed_out || size > 8192 || f.session_id != Some(self.external.as_str()) {
            return;
        }
        if f.parent_tool_use_id.is_some() || f.agent_id.is_some() || f.task_id.is_some() || f.is_error || !f.error.is_null() || !f.subtype.is_empty() || f.result_index.is_some_and(|index| self.result_index != Some(index)) {
            return;
        }
        let Some(uuid) = f.uuid.filter(|id| !id.trim().is_empty() && id.len() <= 128 && !id.contains(char::is_control)) else { return };
        if !self.new_uuid(uuid) || self.suggestion_turn.is_none() || self.busy() {
            return;
        }
        let Some(text) = f.suggestion.and_then(|raw| serde_json::from_str::<String>(raw.get()).ok()).filter(|s| crate::valid_prompt_suggestion(s)) else { return };
        out.prompt_suggestion = self.suggestion_turn.take().map(|turn| (self.session, turn, text.trim().to_owned()));
    }

    fn acknowledge_input(&mut self, frame: &Frame<'_>, out: &mut Outbox) {
        let Some((key, target)) = self.live_input.as_ref() else { return };
        if frame.session_id != Some(self.external.as_str()) {
            return;
        }
        let accepted = match frame.kind {
            "user" => frame.uuid == Some(key.as_str()),
            "assistant" | "stream_event" | "result" => frame.prompt_ids().any(|id| id == key.as_str()),
            "command_lifecycle" if frame.command_uuid == Some(key.as_str()) => {
                if matches!(frame.state.as_str(), Some("cancelled" | "canceled" | "dropped" | "failed")) {
                    let message = key.clone();
                    self.live_input = None;
                    self.input_deadline = None;
                    self.reject(out, Some(message), RejectReason::Refused, Some(phrase!("Claude Code did not process this follow-up.", "Claude Code не обработал уточнение.")));
                    return;
                }
                if frame.state == "completed" {
                    let key = key.clone();
                    self.live_input = None;
                    self.input_deadline = None;
                    self.emit(out, AgentEvent::MessageAccepted { key });
                    return;
                }
                frame.state == "started"
            }
            _ => false,
        };
        if !accepted {
            return;
        }
        let key = key.clone();
        let same_turn = self.turn(&Scope::Foreground) == Some(target);
        self.live_input = None;
        self.input_deadline = None;
        if same_turn {
            self.emit(out, AgentEvent::MessageAccepted { key });
        } else {
            self.emit(out, AgentEvent::MessageAccepted { key: key.clone() });
            if self.turn(&Scope::Foreground).is_none() {
                self.open(&Scope::Foreground, Some(key), out);
            }
            self.emit(
                out,
                AgentEvent::Notice {
                    severity: Severity::Info,
                    text: phrase!("The previous turn ended before Claude processed your follow-up. Claude is handling it in a new turn.", "Предыдущий ход завершился до обработки уточнения. Claude обрабатывает его в новом ходе.").into(),
                    detail: None,
                },
            );
        }
    }

    pub(super) fn receive(&mut self, now: i64, f: Frame<'_>, size: usize, out: &mut Outbox) {
        if f.kind == "prompt_suggestion" {
            self.prompt_suggestion(&f, size, out);
            return;
        }
        let scope = self.workers.scope(self.connection, f.parent_tool_use_id, f.agent_id);
        if f.kind == "user" && f.replay {
            if scope == Scope::Foreground && f.session_id == Some(self.external.as_str()) && f.message["role"] == "user" {
                if self.live_input.as_ref().is_some_and(|(key, _)| Some(key.as_str()) == f.uuid) {
                    self.echoes_prompt_ids = true;
                    self.acknowledge_input(&f, out);
                } else if self.sent.as_ref().is_some_and(|s| Some(s.uuid.as_str()) == f.uuid) || self.has_late_prompt(&f) {
                    self.identify(&f, out);
                }
            }
            return;
        }
        if scope == Scope::Foreground
            && matches!((f.kind, f.subtype), ("stream_event" | "assistant" | "result", _) | ("system", "api_retry" | "informational" | "warning" | "plugin_install") | ("warning", _))
            && f.session_id.is_some_and(|id| !id.is_empty() && id != self.external.as_str())
        {
            return;
        }
        if scope == Scope::Foreground && self.awaiting_input() && matches!(f.kind, "assistant" | "stream_event") && !self.answers_known_prompt(&f) {
            return;
        }
        if f.uuid.is_some_and(|uuid| !self.new_uuid(uuid)) {
            return;
        }
        if scope == Scope::Foreground {
            self.acknowledge_input(&f, out);
        }
        if f.kind == "stream_event" && f.event.kind == "message_start" && f.event.message.id.or(f.api_message_id).is_some_and(|id| !id.is_empty()) {
            self.worker_progress(&scope, f.run_id, now, out);
        }
        if self.streams.len() >= LIMIT && !self.streams.contains_key(&scope) {
            self.overflow(out);
            return;
        }
        if scope == Scope::Foreground {
            if f.progress() && f.session_id.is_none_or(|id| id == self.external.as_str()) {
                if let Some(DeliveryWait::FirstResponse(deadline) | DeliveryWait::NextTurn(deadline)) = &mut self.delivery_wait {
                    *deadline = Instant::now() + DELIVERY_WAIT;
                }
            }
            if matches!((f.kind, f.subtype), ("assistant" | "stream_event", _) | ("system", "thinking_tokens" | "init")) && f.session_id.is_none_or(|id| id == self.external.as_str()) {
                self.identify(&f, out);
            }
            let model = match (f.kind, f.subtype) {
                ("system", "init") => f.model.as_deref(),
                ("assistant", _) => f.message["model"].as_str(),
                _ => None,
            };
            if let Some(id) = model.filter(|v| !v.is_empty() && v.len() <= 256 && !v.starts_with('<') && !v.contains(char::is_control) && !crate::credential(v)) {
                self.streams.entry(scope.clone()).or_default().model = Some(id.to_owned());
                self.emit(out, AgentEvent::EffectiveModel(id.to_owned()));
            }
        }
        let blocked = f.prevent_continuation == true;
        let settings = f.tag == "settings_not_in_effect";
        let plugin = f.kind == "system" && f.subtype == "plugin_install" && f.status == "failed";
        if plugin || f.kind == "warning" || f.kind == "system" && (f.subtype == "warning" || f.subtype == "informational" && (f.level == "warning" || blocked)) {
            let raw = f.content.as_str().or(f.message.as_str()).or(f.error.as_str()).or(f.summary.as_deref()).unwrap_or_default();
            let text = if blocked {
                Some(phrase!("The request was blocked. Review the hook or policy before trying again.", "Запрос остановлен. Перед повтором проверьте блокирующий хук или правило."))
            } else if settings {
                Some(phrase!("Some settings were skipped. Check the syntax and permissions of settings.json.", "Не удалось применить часть настроек. Проверьте синтаксис и права доступа к settings.json."))
            } else if plugin {
                Some(phrase!("Plugin installation failed. Check the plugin source and connection.", "Не удалось установить плагин. Проверьте источник плагина и подключение."))
            } else {
                None
            };
            let event = warnings::notice("Claude Code", text, raw, None, self.secret_sent);
            if !self.streams.entry(scope.clone()).or_default().warnings.repeated(&event) {
                out.emit(self.session, scope, event);
            }
            return;
        }
        match f.kind {
            "control_response" => self.response(&f.response, out),
            "control_request" => self.request(scope, f.request_id, f.request, size, out),
            "control_cancel_request" => self.cancel(f.request_id, out),
            "rate_limit_event" => {
                if !self.signed_out {
                    let eligible = scope == Scope::Foreground && f.session_id.is_none_or(|id| id == self.external.as_str()) && self.interrupt.is_none();
                    if eligible {
                        if self.turn(&scope).is_none() && self.sent.is_some() && f.rate_limit_info["status"] == "rejected" {
                            self.begin(&scope, out);
                        }
                        if let Some(stream) = self.streams.get_mut(&scope).filter(|s| s.turn.is_some()) {
                            let data = &f.rate_limit_info;
                            if let Some(status) = data["status"].as_str() {
                                stream.exhausted = matches!(status, "rejected" | "blocked") && data["rateLimitType"].as_str().is_some_and(|s| !s.is_empty());
                            }
                        }
                    }
                    self.rate(&f.rate_limit_info, now, eligible, out)
                }
            }
            "system" => match f.subtype {
                "api_retry" => {
                    if scope == Scope::Foreground && self.interrupt.is_none() && f.session_id == Some(self.external.as_str()) && f.attempt.is_some_and(|n| n > 0) {
                        if self.turn(&scope).is_none() && self.sent.is_some() {
                            self.begin(&scope, out);
                        }
                        if let Some(stream) = self.streams.get_mut(&scope).filter(|s| s.turn.is_some() && !s.retrying) {
                            stream.retrying = true;
                            let reason = if self.secret_sent { None } else { f.error_category.as_str().or(f.error["message"].as_str()).or(f.error.as_str()) };
                            let retry = warnings::retry("Claude Code", f.error_status.or(f.api_error_status).map(u64::from), reason, f.attempt, f.retry_delay_ms);
                            out.emit(self.session, scope, retry);
                        }
                    }
                }
                "init" | "status" => {
                    if f.subtype == "status" && f.session_id.is_some_and(|s| !s.is_empty() && s != self.external.as_str()) && scope == Scope::Foreground {
                        return;
                    }
                    if scope == Scope::Foreground && f.subtype == "status" {
                        if f.status == "compacting" && self.interrupt.is_none() && !self.awaiting_input() {
                            self.begin(&scope, out);
                            self.emit(out, AgentEvent::Compacting(true));
                        } else if f.status.is_null() || f.status == "requesting" {
                            self.emit(out, AgentEvent::Compacting(false));
                        }
                    }
                    if let Some(mode) = f.mode.filter(|_| scope == Scope::Foreground) {
                        let reported = permission(mode);
                        self.mode_unconfirmed = reported.is_none();
                        if let Some(p) = reported.filter(|p| *p != self.applied.permissions) {
                            if p == PermissionMode::Full && !self.requests.values().any(|r| matches!(r, Control::Mode(PermissionMode::Full) | Control::LiveMode(PermissionMode::Full, _))) {
                                self.disconnect(out, "", DisconnectReason::ProtocolError, UNEXPECTED_FULL.into());
                                return;
                            }
                            self.applied.permissions = p;
                            self.emit(out, AgentEvent::SettingsApplied(self.applied.clone()));
                        }
                    }
                    if (f.subtype == "init" || f.status == "requesting") && (scope != Scope::Foreground || f.session_id.is_none_or(|id| id.is_empty() || id == self.external.as_str()) && !self.awaiting_input()) {
                        self.begin(&scope, out);
                    }
                    if scope == Scope::Foreground && !f.slash_commands.is_null() {
                        self.commands(&f.slash_commands, out);
                    }
                    if scope == Scope::Foreground && f.terminal_slash_commands.is_array() {
                        let names = items(&f.terminal_slash_commands).iter().filter_map(Value::as_str).filter(|s| valid_claude_name(s)).take(256).map(String::from).collect();
                        self.emit(out, AgentEvent::TerminalCommands(names));
                    }
                }
                "task_started" | "task_updated" | "task_progress" | "task_notification" | "background_tasks_changed" => self.task(now, f.subtype, &f, out),
                "compact_boundary" => {
                    let stream = self.streams.entry(scope.clone()).or_default();
                    stream.assistant_tokens = None;
                    stream.compacted = true;
                    out.emit(self.session, scope, AgentEvent::HistoryBoundary { compacted: true, automatic: f.compact_metadata["trigger"] == "auto" });
                }
                "commands_changed" if scope == Scope::Foreground => self.commands(if f.commands.is_array() { &f.commands } else { &f.slash_commands }, out),
                "thinking_tokens" | "commands_changed" | "hook_started" | "hook_response" | "hook_progress" | "files_persisted" => {}
                _ => self.unknown += 1,
            },
            "stream_event" => {
                if f.event.kind == "message_start" && f.event.message.id.or(f.api_message_id).is_some_and(|id| !id.is_empty()) {
                    self.recovered(&scope, f.session_id, out);
                }
                self.stream(scope, f.api_message_id, f.event, out)
            }
            "assistant" => {
                self.begin(&scope, out);
                if f.is_error || f.error.is_object() || f.error.as_str().is_some_and(|error| !error.is_empty()) {
                    let error = f.error.as_str().or_else(|| f.error["code"].as_str()).or_else(|| f.error["type"].as_str()).or_else(|| f.error["message"].as_str()).unwrap_or_default();
                    if scope == Scope::Foreground {
                        self.provider_error(error, out);
                    }
                    let text = self
                        .request_failure(&scope, error, f.api_error_status)
                        .unwrap_or(phrase!("Claude Code returned an error instead of a reply. Check the latest turn before retrying.", "Claude Code вернул ошибку вместо ответа. Проверьте последний ход перед повторной попыткой."));
                    if let Some(stream) = self.streams.get_mut(&scope) {
                        stream.assistant_error = Some(text);
                    }
                    out.emit(self.session, scope, AgentEvent::Notice { severity: Severity::Error, text: text.into(), detail: None });
                    return;
                }
                let Some(id) = f.message["id"].as_str().or(f.api_message_id).or(f.uuid) else {
                    self.unknown += 1;
                    return;
                };
                if f.message["content"].as_array().is_some_and(|v| !v.is_empty()) {
                    self.recovered(&scope, f.session_id, out);
                }
                if let Some(stream) = self.streams.get_mut(&scope) {
                    if let Some(turn) = &stream.turn {
                        for uuid in items(&f.supersedes).iter().filter_map(Value::as_str) {
                            if let Some(keys) = stream.assistant_blocks.remove(&NativeId::from(uuid)) {
                                stream.tracked_blocks -= keys.len();
                                for key in keys {
                                    out.emit(self.session, scope.clone(), AgentEvent::AssistantSuperseded { turn: turn.clone(), key });
                                }
                            }
                        }
                    }
                    if let Some(used_tokens) = message_tokens(&f.message["usage"]) {
                        stream.assistant_tokens = Some(used_tokens);
                        if scope == Scope::Foreground {
                            self.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens: None }));
                        }
                    }
                }
                let first = out.events.len();
                for block in items(&f.message["content"]) {
                    self.block(now, &scope, id, block, out)
                }
                if let (Some(uuid), Some(stream)) = (f.uuid.filter(|s| !s.is_empty() && s.len() <= 128), self.streams.get_mut(&scope)) {
                    for routed in &out.events[first..] {
                        if let AgentEvent::TextFinished { key, .. } | AgentEvent::Image { key, .. } = &routed.event {
                            if routed.scope == scope && stream.tracked_blocks < LIMIT && key.as_str().len() <= 512 {
                                stream.assistant_blocks.entry(uuid.into()).or_default().push(key.clone());
                                stream.tracked_blocks += 1;
                            }
                        }
                    }
                }
            }
            "user" => {
                for b in items(&f.message["content"]).iter().filter(|b| b["type"] == "tool_result") {
                    self.tool_result(now, &scope, b, &f.tool_use_result, &f.tool_result_meta, out)
                }
            }
            "result" => self.result(now, scope, &f, out),
            "command_lifecycle" | "keep_alive" | "tool_progress" | "tool_use_summary" | "auth_status" => {}
            _ => self.unknown += 1,
        }
    }

    fn recovered(&mut self, scope: &Scope, session: Option<&str>, out: &mut Outbox) {
        if *scope == Scope::Foreground && session == Some(self.external.as_str()) && self.interrupt.is_none() && self.streams.get_mut(scope).is_some_and(|s| s.turn.is_some() && std::mem::take(&mut s.retrying)) {
            if let Some(stream) = self.streams.get_mut(scope) {
                stream.assistant_error = None;
                stream.exhausted = false;
                stream.blocked_window = None;
            }
            self.emit(out, crate::diagnostic::recovered());
        }
    }

    fn has_late_prompt(&self, f: &Frame<'_>) -> bool {
        self.late_prompts.iter().any(|sent| f.prompt_ids().any(|id| id == sent.uuid.as_str()))
    }

    fn names_prompt(&self, f: &Frame<'_>) -> bool {
        self.has_late_prompt(f) || self.sent.iter().map(|sent| &sent.uuid).chain(&self.parent.prompt).any(|uuid| f.prompt_ids().any(|id| id == uuid.as_str()))
    }

    fn answers_known_prompt(&self, f: &Frame<'_>) -> bool {
        self.has_late_prompt(f) || self.live_input.as_ref().is_some_and(|(key, _)| f.prompt_ids().any(|id| id == key.as_str())) || !self.echoes_prompt_ids && self.late_prompts.iter().any(|sent| !sent.replayed)
    }

    fn identify(&mut self, f: &Frame<'_>, out: &mut Outbox) {
        self.echoes_prompt_ids |= f.prompt_ids().next().is_some();
        let mut late = None;
        let replay_only = f.kind == "user" && self.turn(&Scope::Foreground).is_none();
        let bound = self.parent.user || self.live_input.is_some();
        let keep = replay_only || bound && f.kind != "result";
        self.late_prompts.retain_mut(|sent| {
            if !f.prompt_ids().any(|id| id == sent.uuid.as_str()) {
                return true;
            }
            if !sent.replayed {
                out.emit(self.session, Scope::Foreground, AgentEvent::MessageAccepted { key: sent.key.clone() });
                sent.replayed = true;
            }
            late = Some((sent.key.clone(), sent.uuid.clone()));
            keep
        });
        if replay_only && late.is_some() {
            return;
        }
        if f.kind == "result" {
            self.parent.followed.retain(|uuid| !f.prompt_ids().any(|id| id == uuid.as_str()));
        } else if let Some((_, uuid)) = late.as_ref().filter(|(_, uuid)| self.parent.user && f.kind == "user" && !self.parent.followed.contains(uuid)) {
            self.parent.followed.push(uuid.clone());
        }
        let matched = self.sent.as_ref().is_some_and(|sent| f.prompt_ids().any(|id| id == sent.uuid.as_str()));
        if let Some((key, uuid)) = late.filter(|_| !matched && !self.parent.user && self.live_input.is_none()) {
            self.begin(&Scope::Foreground, out);
            self.confirm_turn(key, uuid, out);
            return;
        }
        if self.sent.is_none() || self.parent.user && !matched {
            return;
        }
        self.parent.identified |= f.kind != "user" && f.prompt_ids().next().is_some();
        if !matched && f.kind != "result" {
            return;
        }
        if matched && (self.parent.user || f.kind == "user" && matches!(self.delivery_wait, Some(DeliveryWait::NextTurn(_)))) {
            self.delivery_wait = None;
            self.user_turn_ended &= self.parent.user;
            if let Some(sent) = self.sent.take() {
                self.emit(out, AgentEvent::MessageAccepted { key: sent.key.clone() });
                if self.parent.user && f.kind == "user" {
                    self.parent.followed.push(sent.uuid.clone());
                }
                if f.kind != "result" {
                    self.remember_prompt(sent, true);
                }
            }
            return;
        }
        self.begin(&Scope::Foreground, out);
        let Some(turn) = self.turn(&Scope::Foreground).cloned() else { return };
        if !matched && (f.origin.as_ref().is_some_and(|origin| origin["kind"] != "human") || self.parent.identified) {
            let id = self.parent.notification.take().or_else(|| f.origin.as_ref()?["runId"].as_str().map(NativeId::from));
            if let Some(sent) = &self.sent {
                self.emit(out, AgentEvent::BackgroundTurn { turn, id, pending: sent.key.clone() });
            }
            return;
        }
        let legacy = self.parent.after_write && !self.echoes_prompt_ids && self.late_prompts.is_empty() && (self.parent.notification.is_none() || f.origin.is_some());
        if matched || legacy {
            if let Some(sent) = self.sent.take() {
                self.emit(out, AgentEvent::MessageAccepted { key: sent.key.clone() });
                self.confirm_turn(sent.key, sent.uuid, out);
            }
        } else {
            self.parent.user = true;
            self.parent.slash = self.sent.as_ref().is_some_and(|sent| self.slash_messages.contains(&sent.key));
            self.unconfirmed(out);
        }
    }

    fn confirm_turn(&mut self, key: NativeId, uuid: NativeId, out: &mut Outbox) {
        let Some(turn) = self.turn(&Scope::Foreground).cloned() else { return };
        self.parent.user = true;
        self.parent.prompt = Some(uuid);
        self.parent.slash = self.slash_messages.contains(&key);
        self.suggestion_turn = (self.prompt_suggestions && !self.parent.slash).then(|| turn.clone());
        self.emit(out, AgentEvent::UserTurnConfirmed { turn, message: key });
    }

    pub(super) fn begin(&mut self, scope: &Scope, out: &mut Outbox) {
        self.open(scope, None, out)
    }

    fn open(&mut self, scope: &Scope, message: Option<NativeId>, out: &mut Outbox) {
        if self.turn(scope).is_some() {
            if *scope == Scope::Foreground && std::mem::take(&mut self.parent.paused) {
                self.parent.resumed = true;
                self.result_deadline = None;
            }
            return;
        }
        self.turn_count += 1;
        let turn = NativeId::from(format!("t{}", self.turn_count));
        let origin = match scope {
            Scope::Worker(id) => TurnOrigin::Worker { id: id.clone() },
            Scope::Foreground => {
                self.discard_context();
                self.compacting = false;
                if let Some(pending) = self.pending.take() {
                    self.reject(out, Some(pending.key), RejectReason::Busy, None);
                }
                if let Some(message) = message {
                    self.parent.user = true;
                    self.parent.prompt = Some(message.clone());
                    TurnOrigin::User { message }
                } else if let Some(sent) = &self.sent {
                    self.parent.after_write = sent.written;
                    self.parent.notification = self.notification.take();
                    TurnOrigin::Unknown
                } else if let Some(id) = self.notification.take() {
                    TurnOrigin::Worker { id }
                } else {
                    TurnOrigin::Unknown
                }
            }
        };
        if *scope == Scope::Foreground {
            self.delivery_wait = None;
            self.suggestion_turn = (self.prompt_suggestions && matches!(origin, TurnOrigin::User { .. })).then(|| turn.clone());
        }
        self.streams.entry(scope.clone()).or_default().turn = Some(turn.clone());
        out.emit(self.session, scope.clone(), AgentEvent::TurnStarted { turn, origin });
    }

    pub(super) fn end(&mut self, scope: &Scope, outcome: TurnOutcome, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(scope) else { return };
        let Some(turn) = stream.turn.take() else { return };
        stream.assistant_blocks.clear();
        stream.tracked_blocks = 0;
        if *scope == Scope::Foreground {
            if self.sent.is_some() {
                self.delivery_wait = Some(DeliveryWait::NextTurn(Instant::now() + DELIVERY_WAIT));
            }
            if self.live_input.as_ref().is_some_and(|(_, target)| *target == turn) {
                self.input_deadline = Some(Instant::now() + Duration::from_secs(if outcome == TurnOutcome::Interrupted || self.interrupt.is_some() { 3 } else { 30 }));
            }
            self.user_turn_ended = (self.user_turn_ended || self.parent.user) && self.parent.followed.is_empty();
            self.parent = Parent::default();
            self.workers.end_parent();
        }
        self.close_segment(scope, out);
        if scope == &Scope::Foreground {
            self.interrupt = None;
            self.result_deadline = None;
            self.requests.retain(|_, r| !matches!(r, Control::Interrupt(_) | Control::Probe));
        } else {
            self.streams.remove(scope);
        }
        self.approvals.finish(scope);
        out.emit(self.session, scope.clone(), AgentEvent::TurnEnded { turn, outcome });
    }

    fn close_segment(&mut self, scope: &Scope, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(scope) else { return };
        for msg in stream.messages.values() {
            for block in msg.open.values().filter(|b| b.kind == "text" && !b.stopped) {
                out.emit(self.session, scope.clone(), AgentEvent::TextClosed { key: block.key.clone() })
            }
        }
        stream.warnings.clear();
        stream.retrying = false;
        stream.assistant_error = None;
        stream.exhausted = false;
        stream.blocked_window = None;
        stream.messages.clear();
        stream.snapshots.clear();
        stream.current = None;
        stream.model = None;
        stream.assistant_tokens = None;
        stream.compacted = false;
        self.settle_calls(scope);
    }

    pub(super) fn finish_wait(&mut self, out: &mut Outbox) {
        if self.parent.paused && self.parent.pending.is_empty() && !self.workers.running_agents() {
            self.end(&Scope::Foreground, TurnOutcome::Completed, out);
        }
    }

    fn stream(&mut self, scope: Scope, api: Option<&str>, e: Event<'_>, out: &mut Outbox) {
        if !matches!(e.kind, "message_start" | "content_block_start" | "content_block_delta" | "content_block_stop" | "message_stop" | "message_delta" | "ping") {
            self.unknown += 1;
            return;
        }
        if matches!(e.kind, "ping" | "message_delta") {
            return;
        }
        if matches!(e.kind, "content_block_stop" | "message_stop") && self.turn(&scope).is_none() {
            return;
        }
        self.begin(&scope, out);
        let stream = self.streams.entry(scope.clone()).or_default();
        let Some(id) = api.or(e.message.id).map(|id| stream.current.as_ref().filter(|v| v.as_str() == id).cloned().unwrap_or_else(|| id.into())).or_else(|| stream.current.clone()) else { return };
        if e.kind == "message_stop" {
            if let Some(message) = stream.messages.remove(&id) {
                for b in message.open.into_values().filter(|b| b.kind == "text" && !b.stopped) {
                    out.emit(self.session, scope.clone(), AgentEvent::TextClosed { key: b.key })
                }
            }
            if stream.current.as_ref() == Some(&id) {
                stream.current = None
            }
            return;
        }
        if e.kind == "message_start" {
            if let Some(used_tokens) = message_tokens(&e.message.usage).filter(|n| *n > 0) {
                stream.assistant_tokens = Some(used_tokens);
                out.emit(self.session, scope.clone(), AgentEvent::Context(ContextUsage { used_tokens, window_tokens: None }));
            }
            stream.current = Some(id.clone())
        }
        if stream.messages.len() >= LIMIT && !stream.messages.contains_key(&id) {
            self.overflow(out);
            return;
        }
        let msg = stream.messages.entry(id.clone()).or_default();
        if msg.open.len() >= LIMIT && !msg.open.contains_key(&e.index) {
            self.overflow(out);
            return;
        }
        let index = e.index;
        if index < msg.next && (msg.open.get(&index).is_none_or(|b| b.stopped) || e.kind == "content_block_start") {
            return;
        }
        let Some(turn) = &stream.turn else { return };
        let connection = self.connection.0;
        match e.kind {
            "content_block_start" => {
                let b = e.content_block;
                let key = NativeId::from(format!("c{connection}/{}/{}#{index}", turn.as_str(), id.as_str()));
                msg.next = msg.next.max(index.saturating_add(1));
                if b.kind == "text" && !b.text.is_empty() {
                    if scope == Scope::Foreground {
                        self.parent.saw_text = true;
                    }
                    out.emit(self.session, scope, AgentEvent::TextDelta { key: key.clone(), text: b.text.as_ref().into() })
                }
                msg.open.insert(index, Block { stopped: false, kind: b.kind.into(), tool: b.id.map(NativeId::from), key });
            }
            "content_block_delta" => match e.delta.kind {
                "text_delta" => {
                    let key = msg.open.entry(index).or_insert_with(|| Block { stopped: false, kind: "text".into(), tool: None, key: format!("c{connection}/{}/{}#{index}", turn.as_str(), id.as_str()).into() }).key.clone();
                    msg.next = msg.next.max(index.saturating_add(1));
                    if !e.delta.text.is_empty() {
                        if scope == Scope::Foreground {
                            self.parent.saw_text = true;
                        }
                        out.emit(self.session, scope, AgentEvent::TextDelta { key, text: e.delta.text.as_ref().into() })
                    }
                }
                "thinking_delta" | "signature_delta" | "input_json_delta" | "citations_delta" => {}
                _ => self.unknown += 1,
            },
            "content_block_stop" => {
                if let Some(b) = msg.open.get_mut(&index).filter(|b| b.kind == "text" && !b.stopped) {
                    b.stopped = true;
                    out.emit(self.session, scope, AgentEvent::TextClosed { key: b.key.clone() })
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, now: i64, scope: &Scope, id: &str, b: &Value, out: &mut Outbox) {
        let kind = string(b, "type");
        let stream = self.streams.entry(scope.clone()).or_default();
        let Some(turn) = &stream.turn else { return };
        let messages = &mut stream.messages;
        let id = NativeId::from(id);
        if !messages.contains_key(&id) {
            if stream.snapshots.len() >= 256 {
                if let Some(old) = stream.snapshots.pop_front() {
                    if messages.get(&old).is_some_and(|m| m.open.is_empty()) && stream.current.as_ref() != Some(&old) {
                        messages.remove(&old);
                    }
                }
            }
            stream.snapshots.push_back(id.clone());
        }
        if messages.len() >= LIMIT && !messages.contains_key(&id) {
            self.overflow(out);
            return;
        }
        let msg = messages.entry(id.clone()).or_default();
        let index = msg.open.iter().find(|(_, open)| open.kind == kind && open.tool.as_ref().is_none_or(|t| t.as_str() == string(b, "id"))).map(|(i, _)| *i);
        let key = if let Some(open) = index.and_then(|i| msg.open.remove(&i)) {
            open.key
        } else {
            let i = msg.next;
            msg.next = msg.next.saturating_add(1);
            format!("c{}/{}/{}#{i}", self.connection.0, turn.as_str(), id.as_str()).into()
        };
        let event = match kind {
            "text" => {
                if *scope == Scope::Foreground && !string(b, "text").is_empty() {
                    self.parent.saw_text = true;
                }
                AgentEvent::TextFinished { key, text: string(b, "text").into() }
            }
            "tool_use" | "server_tool_use" => return self.tool(now, scope, b, out),
            "image" => return self.image(scope, key, b, None, out),
            "thinking" | "redacted_thinking" => return,
            _ => {
                self.unknown += 1;
                return;
            }
        };
        out.emit(self.session, scope.clone(), event);
    }

    fn provider_error(&mut self, error: &str, out: &mut Outbox) {
        if signed_out(error) {
            self.sign_out(out);
        } else if syntra_core::failure::FailureKind::classify(error) == syntra_core::failure::FailureKind::Quota {
            self.blocked(out);
        }
    }

    fn request_failure(&self, scope: &Scope, error: &str, status: Option<u16>) -> Option<&'static str> {
        use syntra_core::failure::FailureKind;
        if self.streams.get(scope).is_some_and(|s| s.exhausted) && (status == Some(429) || FailureKind::classify(error) == FailureKind::RateLimit) {
            return Some(FailureKind::Quota.label());
        }
        failure(error, self.secret_sent).or_else(|| status.and_then(|code| crate::diagnostic::http(code.into())))
    }

    fn awaiting_input(&self) -> bool {
        self.user_turn_ended && self.turn(&Scope::Foreground).is_none() && self.sent.is_none() && self.notification.is_none() && !self.compacting
    }

    fn result(&mut self, now: i64, scope: Scope, f: &Frame<'_>, out: &mut Outbox) {
        let origin = f.origin.as_ref().unwrap_or(&Value::Null);
        if scope == Scope::Foreground {
            if self.awaiting_input() && !self.has_late_prompt(f) {
                return;
            }
            if let Some(run) = origin["runId"].as_str().filter(|_| origin["kind"] == "task-notification") {
                let announced = self.workers.take_announced(run);
                if !self.names_prompt(f) && self.workers.prior_run(run) && (self.parent.user || self.sent.is_some() && !announced) {
                    return;
                }
            }
            if let Some(index) = f.result_index {
                if self.result_index.is_some_and(|last| last >= index) {
                    return;
                }
                self.result_index = Some(index);
            }
            self.identify(f, out);
        }
        self.begin(&scope, out);
        let interrupted = matches!(f.terminal_reason, Some("aborted_streaming" | "aborted_tools" | "interrupted" | "aborted")) || (scope == Scope::Foreground && self.interrupt.is_some() && f.is_error);
        if let Some(stream) = self.streams.get(&scope) {
            if scope == Scope::Foreground && f.session_id.is_none_or(|id| id == self.external.as_str()) {
                let agents = self.parent.had_agents || self.workers.running_agents() || !self.parent.pending.is_empty();
                let usage = self.parent.account(result_usage(f, self.metered_api && self.plan.is_none() && !self.signed_out, agents, interrupted));
                if let (Some(turn), Some(usage)) = (stream.turn.as_ref(), usage) {
                    self.emit(out, AgentEvent::TurnUsage { turn: turn.clone(), usage });
                }
            }
            let used = if stream.compacted { stream.assistant_tokens } else { items(&f.usage["iterations"]).last().and_then(message_tokens).or(stream.assistant_tokens) };
            if let Some(used_tokens) = used {
                let model = stream.model.as_deref().or_else(|| self.applied.model.as_deref().filter(|s| *s != "default"));
                let window_tokens = context_window(&f.models, model);
                out.emit(self.session, scope.clone(), AgentEvent::Context(ContextUsage { used_tokens, window_tokens }));
            } else if scope == Scope::Foreground && stream.compacted && f.subtype == "success" {
                self.emit(out, AgentEvent::ContextUnavailable);
            }
        }
        let snapshot = self.streams.get(&scope).and_then(|stream| {
            use syntra_core::failure::FailureKind;
            let error = stream.assistant_error?;
            Some(if stream.exhausted && FailureKind::classify(error) == FailureKind::RateLimit { FailureKind::Quota.label() } else { error })
        });
        let outcome = if interrupted {
            TurnOutcome::Interrupted
        } else if f.is_error || f.subtype.starts_with("error") {
            let error = match f.api_error_status {
                Some(401) => "401",
                Some(404) => "model",
                _ => items(&f.errors).first().and_then(Value::as_str).or(f.error.as_str()).or(f.result.as_deref()).unwrap_or(f.subtype),
            };
            if scope == Scope::Foreground {
                self.provider_error(error, out);
            }
            let reason = match f.subtype {
                "error_max_turns" => phrase!("Claude Code reached the turn limit. Review the progress and send a follow-up to continue.", "Claude Code достиг лимита ходов. Проверьте результат и отправьте новое сообщение для продолжения."),
                "error_max_budget_usd" => phrase!("Claude Code reached the spending limit for this request. Check the configured budget.", "Claude Code достиг лимита расходов на запрос. Проверьте установленный бюджет."),
                "error_max_structured_output_retries" => phrase!("Claude Code could not produce the requested format. Simplify the output requirements.", "Claude Code не смог подготовить ответ в заданном формате. Упростите требования к ответу."),
                _ if f.api_error_status == Some(404) => crate::diagnostic::MODEL,
                _ => self
                    .request_failure(&scope, error, f.api_error_status)
                    .or(snapshot)
                    .unwrap_or(phrase!("Claude Code request failed. Check the last action before retrying.", "Запрос к Claude Code завершился ошибкой. Проверьте последнее действие перед повторной попыткой.")),
            };
            let message = match f.api_error_status {
                Some(status @ 400..=599) => format!("HTTP {status}. {reason}"),
                _ => reason.into(),
            };
            TurnOutcome::Failed { message }
        } else if let Some(message) = snapshot {
            TurnOutcome::Failed { message: message.into() }
        } else if f.subtype == "success" || f.terminal_reason == Some("completed") {
            TurnOutcome::Completed
        } else {
            TurnOutcome::Unknown
        };
        if scope == Scope::Foreground && (outcome != TurnOutcome::Completed || self.interrupt.is_some() || f.session_id.is_some_and(|id| id != self.external.as_str())) {
            self.suggestion_turn = None;
        }
        if scope == Scope::Foreground && !self.parent.saw_text && outcome == TurnOutcome::Completed && (origin["kind"] != "task-notification" || self.parent.user && f.num_turns == Some(0)) {
            if let Some(text) = f.result.as_deref().filter(|s| !s.trim().is_empty()) {
                if self.parent.slash && !self.parent.resumed {
                    self.emit(out, AgentEvent::TextFinished { key: self.turn_operation(&scope, "slash-result"), text: capped(text, FIELD_BYTES).into() });
                } else if f.num_turns == Some(0) && f.subtype == "success" && !self.secret_sent && !crate::credential(text) && !text.contains(['\u{1e}', '\u{1f}']) {
                    self.emit(out, AgentEvent::Notice { severity: Severity::Warning, text: capped(text, FIELD_BYTES), detail: None });
                }
            }
        }
        if outcome == TurnOutcome::Completed {
            self.recovered(&scope, f.session_id, out);
        }
        let unfinished_agents = self.workers.running_agents() || !self.parent.pending.is_empty();
        self.settle_agents(now, &scope, outcome == TurnOutcome::Interrupted, out);
        if scope == Scope::Foreground && outcome == TurnOutcome::Completed && self.interrupt.is_none() && self.parent.user {
            if origin["kind"] == "task-notification" && origin["runId"].is_string() {
                let run_id = origin["runId"].as_str();
                let pending = &mut self.parent.pending;
                if let Some(position) = pending.iter().position(|id| id.as_deref() == run_id).or_else(|| pending.iter().position(Option::is_none)) {
                    pending.remove(position);
                }
            } else if self.parent.resumed {
                self.parent.pending.pop_front();
            }
            if !self.parent.pending.is_empty() || self.workers.running_agents() {
                self.close_segment(&scope, out);
                self.result_deadline = Some(Instant::now() + AGENT_WAIT);
                self.parent.paused = true;
                self.parent.resumed = false;
                return;
            }
        }
        if scope == Scope::Foreground && self.parent.user && !self.parent.slash && !self.signed_out && self.interrupt.is_none() && f.session_id == Some(self.external.as_str()) {
            if let TurnOutcome::Failed { message } = &outcome {
                if let Some(mut limit) = self.streams.get_mut(&scope).and_then(|stream| stream.blocked_window.take()) {
                    let reason = items(&f.errors).first().and_then(Value::as_str).or(f.error.as_str()).or(f.result.as_deref()).unwrap_or_default().to_ascii_lowercase();
                    let disallowed = ["credits_required", "overloaded", "authentication", "insufficient_quota", "spend limit", "credit balance"].iter().any(|label| reason.contains(label));
                    if !disallowed && matches!(f.api_error_status, None | Some(429)) && syntra_core::failure::FailureKind::classify(message) == syntra_core::failure::FailureKind::Quota {
                        limit.resumable &= self.approvals.is_empty() && !unfinished_agents;
                        self.emit(out, AgentEvent::UsageLimit(limit));
                    }
                }
            }
        }
        self.end(&scope, outcome, out);
    }
}
