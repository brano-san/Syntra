use crate::{Adapter, LaunchPlan, Outbox, ReplyKey, Sharing};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::phrase;

pub mod antigravity;
mod background;
mod config;
mod delegation;
pub mod kimi;
mod modes;
mod requests;
mod stream;
mod tools;
pub(crate) use config::resource;
pub(crate) use tools::{changes, operation, output};

pub(crate) fn credentials(text: &str) -> bool {
    tools::credentials(text)
}
#[cfg(test)]
mod tests;

const PROTOCOL: &str = phrase!("Invalid ACP response. Check the CLI version and reconnect.", "Некорректный ответ ACP. Проверьте версию CLI и подключитесь заново.");
const ACCESS: &str = phrase!("Unsafe or unsupported access mode. Check the agent settings.", "Небезопасный или неподдерживаемый режим доступа. Проверьте настройки агента.");
const HISTORY: &str = phrase!("The agent cannot reopen this session. Its saved transcript is still available.", "Агент не может открыть эту сессию. Сохранённая переписка доступна.");
const AUTH: &str = phrase!("Sign in with the agent CLI in this environment and reconnect.", "Войдите через CLI агента в этой среде и подключитесь заново.");
const LIMIT: &str = phrase!("The ACP session exceeded a safety limit. Reconnect to continue.", "Сессия ACP превысила безопасный лимит. Подключитесь заново для продолжения.");
const FAILED: &str = phrase!("The agent rejected the ACP request. Check the CLI and model settings.", "Агент отклонил запрос ACP. Проверьте настройки CLI и модели.");

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn identifier(s: &str) -> Option<&str> {
    (!s.trim().is_empty() && s.len() <= 512 && !s.contains(char::is_control) && !tools::credentials(s)).then_some(s)
}

fn different_agent(provider: ProviderKind, name: &str) -> bool {
    ProviderKind::all_providers().any(|p| p.uses_cli_policy() && p != provider && (name.eq_ignore_ascii_case(p.program()) || name.eq_ignore_ascii_case(p.label()) || p == ProviderKind::Antigravity && name == "Antigravity ACP Server"))
}

pub fn auth_methods(result: &Value, agent: ProviderKind) -> Option<Vec<(String, String)>> {
    if !agent.uses_cli_policy() || result["protocolVersion"] != 1 || different_agent(agent, field(&result["agentInfo"], "name")) {
        return None;
    }
    let mut methods = Vec::new();
    if agent == ProviderKind::Antigravity && !antigravity::identified(result) {
        return None;
    }
    for method in items(&result["authMethods"]).iter().take(16) {
        if method.get("type").is_some_and(|t| t != "agent") {
            continue;
        }
        let public = |s: &str| s.len() <= 96 && identifier(s).is_some() && !s.contains("://") && !s.contains(['?', '=', '&']);
        let id = field(method, "id");
        let name = if agent == ProviderKind::Antigravity {
            match id {
                "oauth-personal" => "Continue with Google",
                "gemini-api-key" => "Gemini API key",
                "agent-platform" => "Gemini Enterprise Agent Platform",
                _ => continue,
            }
        } else {
            field(method, "name")
        };
        if (agent == ProviderKind::Antigravity || public(id) && public(name)) && !methods.iter().any(|(i, _)| i == id) {
            methods.push((id.to_owned(), name.to_owned()));
        }
    }
    if agent == ProviderKind::Antigravity {
        methods.sort_by_key(|(id, _)| id != "oauth-personal");
    }
    Some(methods)
}

fn tool_id(s: &str) -> Option<&str> {
    identifier(s.strip_prefix("task-").unwrap_or(s)).filter(|_| s.len() <= 512).map(|_| s)
}

fn encode(frame: Value) -> Vec<u8> {
    let mut line = frame.to_string().into_bytes();
    line.push(b'\n');
    line
}

fn valid_rpc(id: &Value) -> bool {
    id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 512 && !s.contains(char::is_control))
}

fn clean_text(value: &mut Value) {
    let clean = |s: &str| s.replace('\u{1e}', "␞").replace('\u{1f}', "␟");
    match value {
        Value::String(s) if s.contains(['\u{1e}', '\u{1f}']) => *s = clean(s),
        Value::Array(values) => values.iter_mut().for_each(clean_text),
        Value::Object(fields) => {
            if fields.keys().any(|key| key.contains(['\u{1e}', '\u{1f}'])) {
                *fields = std::mem::take(fields).into_iter().map(|(key, value)| (clean(&key), value)).collect();
            }
            for (key, value) in fields {
                if value.is_string() && matches!(key.as_str(), "id" | "requestId" | "sessionId" | "toolCallId" | "parentToolCallId" | "modelId" | "currentModelId" | "value" | "currentValue") {
                    continue;
                }
                clean_text(value);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct Recent<T> {
    keys: HashSet<T>,
    order: VecDeque<T>,
}

impl<T: Eq + std::hash::Hash + Clone> Recent<T> {
    fn insert(&mut self, id: T) -> Option<T> {
        if !self.keys.insert(id.clone()) {
            return None;
        }
        self.order.push_back(id);
        if self.order.len() <= 4096 {
            return None;
        }
        let oldest = self.order.pop_front()?;
        self.keys.remove(&oldest);
        Some(oldest)
    }
}

enum Request {
    Initialize,
    AuthStatus(bool),
    Open,
    ProbeList,
    Options,
    Configure(config::Step, config::Prompt),
    Prompt,
}

pub struct AcpAdapter {
    agent: ProviderKind,
    args: &'static [&'static str],
    connection: ConnectionId,
    session: SessionId,
    spec: SessionSpec,
    probe: bool,
    closed: bool,
    serial: u64,
    pending_serial: u64,
    request: Option<Request>,
    deadline: Option<Instant>,
    external: Option<NativeId>,
    version: Option<String>,
    capabilities: Capabilities,
    google: Option<antigravity::Features>,
    kimi: Option<kimi::State>,
    dialect: Option<&'static modes::Dialect>,
    media: Option<antigravity::Media>,
    config: config::Catalog,
    commands: Vec<String>,
    command_revision: u64,
    opening_commands: Option<(NativeId, Vec<String>)>,
    opening_notices: Vec<(NativeId, AgentEvent)>,
    notices: crate::diagnostic::warnings::Recent,
    opening_context: Option<(NativeId, ContextUsage)>,
    turn: Option<stream::Turn>,
    approvals: requests::Approvals,
    completed_tools: Recent<String>,
    detached_tools: HashSet<String>,
    prompted: bool,
    deferred: background::Deferred,
}

impl AcpAdapter {
    pub fn new(agent: AcpAgent, connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self::with_provider(ProviderKind::Acp(agent), agent.args(), connection, session, spec)
    }

    fn with_provider(agent: ProviderKind, args: &'static [&'static str], connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self {
            agent,
            args,
            connection,
            session,
            spec,
            probe: false,
            closed: false,
            serial: 0,
            pending_serial: 0,
            request: None,
            deadline: None,
            external: None,
            version: None,
            capabilities: Capabilities::default(),
            google: None,
            kimi: None,
            dialect: None,
            media: None,
            config: config::Catalog::default(),
            commands: vec![],
            command_revision: 0,
            opening_commands: None,
            opening_context: None,
            opening_notices: Vec::new(),
            notices: Default::default(),
            turn: None,
            approvals: requests::Approvals::default(),
            completed_tools: Recent::default(),
            detached_tools: HashSet::new(),
            prompted: false,
            deferred: background::Deferred::default(),
        }
    }

    pub fn probe(agent: AcpAgent, connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self { probe: true, ..Self::new(agent, connection, session, spec) }
    }

    fn emit(&self, out: &mut Outbox, event: AgentEvent) {
        out.emit(self.session, Scope::Foreground, event)
    }

    fn reject(&self, out: &mut Outbox, message: Option<NativeId>, reason: RejectReason, detail: Option<&str>) {
        self.emit(out, AgentEvent::CommandRejected { message, reason, detail: detail.map(str::to_owned) });
    }

    fn disconnect(&mut self, reason: DisconnectReason, detail: &str, out: &mut Outbox) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.deadline = None;
        if let Some(Request::Configure(_, prompt)) = self.request.take() {
            self.reject(out, Some(prompt.message), RejectReason::Refused, Some(detail));
        }
        self.finish(TurnOutcome::Unknown, out);
        let resumable = self.capabilities.resume && (self.external.is_some() || matches!(self.spec.open, Open::Resume(_))) && !matches!(reason, DisconnectReason::MissingHistory | DisconnectReason::TargetMismatch);
        let event = AgentEvent::Disconnected { reason, detail: detail.into(), resumable };
        if self.probe {
            out.account.push(event)
        } else {
            self.emit(out, event)
        }
    }

    fn call(&mut self, request: Request, method: &str, params: Value, out: &mut Outbox) {
        self.deadline = match request {
            Request::Prompt => None,
            Request::Open => Some(Instant::now() + Duration::from_secs(60)),
            Request::Initialize | Request::AuthStatus(_) | Request::Options | Request::ProbeList | Request::Configure(..) => Some(Instant::now() + Duration::from_secs(30)),
        };
        self.serial += 1;
        self.pending_serial = self.serial;
        let mut frame = json!({"jsonrpc":"2.0","id":self.serial,"method":method});
        frame["params"] = params;
        let bytes = encode(frame);
        if let Some(turn) = &self.turn {
            if let Some((name, _)) = &turn.slash {
                out.write_slash(self.session, Some(turn.message.clone()), name, bytes);
            } else {
                out.write_message(self.session, turn.message.clone(), None, bytes);
            }
        } else {
            out.write(Some(self.session), bytes);
        }
        self.request = Some(request);
    }

    fn initialized(&mut self, result: &Value, out: &mut Outbox) {
        if result["protocolVersion"] != 1 {
            self.disconnect(DisconnectReason::ProtocolError, phrase!("This CLI does not support ACP version 1.", "Эта версия CLI не поддерживает ACP версии 1."), out);
            return;
        }
        if let Some(name) = identifier(field(&result["agentInfo"], "name")) {
            if different_agent(self.agent, name) {
                self.disconnect(DisconnectReason::ProtocolError, phrase!("A different ACP agent answered. Check the selected CLI path.", "Ответил другой агент ACP. Проверьте путь к выбранному CLI."), out);
                return;
            }
        }
        out.auth_methods = auth_methods(result, self.agent);
        let caps = &result["agentCapabilities"];
        let session = &caps["sessionCapabilities"];
        let resume = session["resume"].is_object();
        self.version = identifier(field(&result["agentInfo"], "version")).map(str::to_owned);
        self.capabilities = Capabilities {
            interrupt: true,
            approvals: true,
            resume: resume || caps["loadSession"] == true,
            fork: session["fork"].is_object(),
            images: self.agent == ProviderKind::Acp(AcpAgent::OpenCode) && caps["promptCapabilities"]["image"] == true,
            ..Capabilities::default()
        };
        if let Some(features) = self.google.as_mut() {
            if !features.negotiate(result, &mut self.capabilities, out) {
                self.disconnect(DisconnectReason::ProtocolError, antigravity::WRONG_CLI, out);
                return;
            }
        }
        if self.kimi.is_some() {
            self.capabilities = kimi::capabilities(result);
        }
        let options = session["options"].is_object();
        if self.probe && caps["auth"]["status"].is_object() {
            self.call(Request::AuthStatus(options), "auth/status", json!({}), out);
        } else {
            self.begin_session(resume, options, out);
        }
    }

    fn begin_session(&mut self, resume: bool, options: bool, out: &mut Outbox) {
        let cwd = self.spec.cwd.path.as_ref();
        if !config::absolute(cwd) {
            self.disconnect(DisconnectReason::TargetMismatch, phrase!("ACP requires an absolute working directory.", "ACP требует абсолютный путь к рабочей папке."), out);
            return;
        }
        if self.probe && options {
            self.call(Request::Options, "session/options", json!({"cwd":cwd}), out);
            return;
        }
        if self.probe && self.google.is_some() {
            if self.google.is_some_and(|g| g.list) {
                self.call(Request::ProbeList, "session/list", json!({}), out);
            } else {
                self.disconnect(DisconnectReason::ProtocolError, antigravity::NO_PROBE, out);
            }
            return;
        }
        let mut params = json!({"cwd":cwd,"mcpServers":[]});
        let method = match &self.spec.open {
            _ if self.probe => "session/new",
            Open::New { .. } => "session/new",
            Open::Resume(id) if self.capabilities.resume && identifier(id.as_str()).is_some() => {
                params["sessionId"] = json!(id);
                if resume {
                    "session/resume"
                } else {
                    "session/load"
                }
            }
            Open::Fork { source, last_turn: None } if self.capabilities.fork && identifier(source.as_str()).is_some() => {
                params["sessionId"] = json!(source);
                "session/fork"
            }
            _ => {
                self.disconnect(DisconnectReason::MissingHistory, HISTORY, out);
                return;
            }
        };
        self.call(Request::Open, method, params, out);
    }

    fn opened(&mut self, result: &Value, options: bool, out: &mut Outbox) {
        let id = identifier(field(result, "sessionId")).map(NativeId::from);
        let external = match &self.spec.open {
            _ if options && self.probe && result["configOptions"].is_array() => Some(NativeId::unique()),
            Open::Resume(expected) if !self.probe => {
                if result.get("sessionId").is_some() && id.as_ref() != Some(expected) {
                    None
                } else {
                    Some(expected.clone())
                }
            }
            Open::Fork { source, .. } if id.as_ref() == Some(source) => None,
            _ => id,
        };
        let Some(external_id) = external else {
            self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
            return;
        };
        self.external = Some(external_id.clone());
        self.catalog(result, out);
        if self.closed {
            return;
        }
        let early = self.opening_commands.take().filter(|(id, _)| id == &external_id);
        let context = self.opening_context.take().filter(|(id, _)| id == &external_id);
        self.emit(out, AgentEvent::Ready(SessionReady { external_id, settings: self.config.settings.clone(), cwd: self.spec.cwd.path.to_string(), executable: None, provider_version: self.version.clone(), capabilities: self.capabilities }));
        for (id, notice) in std::mem::take(&mut self.opening_notices) {
            if self.external.as_ref() == Some(&id) && !self.notices.repeated(&notice) {
                self.emit(out, notice);
            }
        }
        if let Some((_, commands)) = early {
            self.set_commands(commands, out);
        }
        if let Some((_, usage)) = context {
            self.emit(out, AgentEvent::Context(usage));
        }
    }

    fn failure(&mut self, request: Request, error: &Value, out: &mut Outbox) {
        let code = error["code"].as_i64();
        if self.google.is_some() && code == Some(-32002) && !self.probe && self.external.is_some() {
            match request {
                Request::Configure(_, prompt) => self.reject(out, Some(prompt.message), RejectReason::Refused, Some(HISTORY)),
                Request::Prompt => self.finish(TurnOutcome::Failed { message: HISTORY.into() }, out),
                _ => {}
            }
            self.disconnect(DisconnectReason::MissingHistory, HISTORY, out);
            return;
        }
        if self.kimi.is_some() {
            self.kimi_failure(request, error, out);
            return;
        }
        let http = error["data"]["status"].as_u64();
        let auth = code == Some(-32000) || http == Some(401);
        let cause = if auth { AUTH } else { http.and_then(crate::diagnostic::http).or_else(|| crate::diagnostic::cause(field(error, "message"))).unwrap_or(FAILED) };
        match request {
            Request::Configure(_, prompt) => self.reject(out, Some(prompt.message), RejectReason::Refused, Some(cause)),
            Request::Prompt => self.finish(TurnOutcome::Failed { message: cause.into() }, out),
            Request::Open if !self.probe && !matches!(self.spec.open, Open::New { .. }) && code == Some(-32002) => {
                self.disconnect(DisconnectReason::MissingHistory, HISTORY, out);
                return;
            }
            _ if !auth => {
                self.disconnect(DisconnectReason::ProtocolError, cause, out);
                return;
            }
            _ => {}
        }
        if auth {
            self.disconnect(DisconnectReason::SignedOut, AUTH, out)
        }
    }

    fn decode(&mut self, line: &[u8], out: &mut Outbox) -> Option<Value> {
        if self.closed || line.iter().all(u8::is_ascii_whitespace) {
            return None;
        }
        if line.len() > 8 << 20 {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return None;
        }
        serde_json::from_slice(line).map_err(|_| self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out)).ok()
    }

    fn handle(&mut self, mut v: Value, out: &mut Outbox) {
        if v["jsonrpc"] != "2.0" {
            self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
            return;
        }
        let request = v.get("id").is_some() && v["method"].is_string();
        let mut source = tools::Source::Update;
        if !request && crate::hidden_text(&v) {
            let update = &v["params"]["update"];
            source = tools::Source::Redacted { original: tools::ToolDigest::raw(update), redacted_input: crate::hidden_text(&update["rawInput"]) };
            if let Some(paths) = v.pointer_mut("/params/update/locations").and_then(Value::as_array_mut) {
                for path in paths.iter_mut().filter(|p| crate::hidden_text(p)) {
                    *path = Value::Null;
                }
            }
            clean_text(&mut v);
        }
        if let Some(method) = v["method"].as_str() {
            let params = &v["params"];
            if let Some(id) = v.get("id") {
                if valid_rpc(id) {
                    self.incoming(method, id, params, out)
                } else {
                    self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out)
                }
            } else if method == "session/update" && !self.probe && self.same_session(params) {
                self.update(&params["update"], source, out);
            } else if method == "session/update" && !self.probe && matches!(self.request, Some(Request::Open)) {
                self.opening_update(params);
            } else if method == "$/cancel_request" {
                self.withdraw(params.get("requestId").unwrap_or(&params["id"]), out);
            }
            return;
        }
        if v["id"].as_u64() != Some(self.pending_serial) {
            return;
        }
        let Some(request) = self.request.take() else { return };
        self.deadline = None;
        if matches!(request, Request::Open) && !self.probe && matches!(self.spec.open, Open::Resume(_)) && v.get("result") == Some(&Value::Null) {
            v["result"] = json!({});
        }
        let result = &v["result"];
        if v["error"].is_object() && v.get("result").is_none() {
            self.failure(request, &v["error"], out);
        } else if !result.is_object() || v.get("error").is_some() {
            self.request = Some(request);
            self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        } else {
            match request {
                Request::Initialize => self.initialized(result, out),
                Request::AuthStatus(options) => {
                    let state = field(result, "state");
                    if state == "unauthenticated" {
                        self.disconnect(DisconnectReason::SignedOut, AUTH, out);
                    } else {
                        out.account_required = Some(state != "not_required");
                        self.begin_session(false, options, out);
                    }
                }
                Request::Open => self.opened(result, false, out),
                Request::ProbeList if result["sessions"].is_array() => {
                    let external_id = NativeId::unique();
                    self.external = Some(external_id.clone());
                    self.emit(out, AgentEvent::Ready(SessionReady { external_id, settings: ProviderSettings::default(), cwd: self.spec.cwd.path.to_string(), executable: None, provider_version: self.version.clone(), capabilities: self.capabilities }));
                }
                Request::ProbeList => self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out),
                Request::Options => self.opened(result, true, out),
                Request::Configure(step, prompt) => self.configured(step, prompt, result, out),
                Request::Prompt => self.completed(result, out),
            }
        }
    }

    fn escalates(&self, mode: PermissionMode) -> bool {
        self.dialect.is_some_and(|dialect| !dialect.changes_during_turn()) && self.turn.as_ref().is_some_and(|turn| !modes::within(mode, turn.access))
    }

    fn same_session(&self, params: &Value) -> bool {
        self.external.as_ref().is_some_and(|id| id.as_str() == field(params, "sessionId"))
    }
}

impl Adapter for AcpAdapter {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Unsupported { reason: phrase!("ACP history import is unavailable.", "Импорт истории ACP недоступен.") }
    }
    fn provider(&self) -> ProviderKind {
        self.agent
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerSession
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: self.agent.program().into(), args: self.args.iter().map(|arg| (*arg).into()).collect(), env: vec![], cwd: self.spec.cwd.path.to_string() }
    }
    fn set_probe_cwd(&mut self, cwd: &str) {
        if self.probe && self.serial == 0 {
            self.spec.cwd.path = cwd.into();
        }
    }
    fn started(&mut self, _: i64, out: &mut Outbox) {
        if !self.closed && self.serial == 0 {
            let mut session = json!({"configOptions":{"boolean":{}}});
            if !self.probe {
                session["notices"] = json!({});
            }
            self.call(Request::Initialize, "initialize", json!({"protocolVersion":1,"clientCapabilities":{"elicitation":{"form":{}},"session":session},"clientInfo":{"name":"syntra","version":env!("CARGO_PKG_VERSION")}}), out);
        }
    }
    fn written(&mut self, message: &NativeId, out: &mut Outbox) {
        if self.turn.as_ref().is_some_and(|t| t.message == *message) {
            self.begin(out);
            self.release(out);
        }
    }
    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if self.probe || self.closed || self.session != session || self.spec != spec {
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message: None, reason: RejectReason::StaleConnection, detail: None });
        }
    }
    fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        if self.session == session {
            self.disconnect(DisconnectReason::Requested, "", out)
        }
    }
    fn slash_revision(&self) -> u64 {
        self.command_revision
    }
    fn supports_slash(&self, name: &str) -> bool {
        !self.closed && !self.probe && self.external.is_some() && self.commands.iter().any(|command| command == name) && self.turn.as_ref().and_then(|turn| turn.slash.as_ref()).is_none_or(|(_, revision)| *revision == self.command_revision)
    }
    fn discard(&mut self, line: &crate::Line) {
        if self.turn.as_ref().is_some_and(|turn| !turn.started && line.message.as_ref() == Some(&turn.message)) {
            self.turn = None;
            self.request = None;
            self.deadline = None;
        }
    }
    fn command(&mut self, _: i64, session: SessionId, command: AgentCommand, out: &mut Outbox) {
        let message = match &command {
            AgentCommand::Send { message, .. } | AgentCommand::Steer { message, .. } | AgentCommand::ConfirmedSlash { message, .. } => Some(message.clone()),
            _ => None,
        };
        if self.session != session || self.closed || self.probe || self.external.is_none() {
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message, reason: RejectReason::StaleConnection, detail: None });
            return;
        }
        match command {
            AgentCommand::Send { message, text, attachments, settings } => {
                if claude_slash_name(text.trim_start()).is_some() {
                    self.reject(out, Some(message), RejectReason::Unsupported, None);
                } else {
                    self.send(message, text, attachments, settings, out);
                }
            }
            AgentCommand::ConfirmedSlash { connection, message, text, settings } => {
                if connection != self.connection {
                    self.reject(out, Some(message), RejectReason::StaleConnection, None);
                } else if confirmed_slash_invocation(self.provider(), &text).is_some_and(|name| self.supports_slash(name)) {
                    self.send(message, text, Vec::new(), settings, out);
                } else {
                    self.reject(out, Some(message), RejectReason::Unsupported, None);
                }
            }
            AgentCommand::Interrupt { turn } => self.interrupt(turn, out),
            AgentCommand::ResolveApproval { id, option, answers, note } if note.is_none() => self.resolve(id, &option, answers, out),
            AgentCommand::Steer { turn, message, text, attachments } if self.kimi.is_some() => self.kimi_steer(turn, message, text, &attachments, out),
            AgentCommand::Steer { turn, .. } if !self.turn.as_ref().is_some_and(|t| t.id == turn) => self.reject(out, message, RejectReason::StaleTurn, None),
            _ => self.reject(out, message, RejectReason::Unsupported, None),
        }
    }
    fn refresh_models(&mut self, out: &mut Outbox) {
        if !self.closed && self.external.is_some() {
            out.account.push(AgentEvent::ModelsListed { models: self.config.models.clone() });
        }
    }
    fn refresh_account(&mut self, _: i64, _: &mut Outbox) {}
    fn line(&mut self, _: i64, line: &[u8], out: &mut Outbox) {
        if self.text_delta(line, out) {
            return;
        }
        if let Some(frame) = self.decode(line, out) {
            self.receive(frame, out);
        }
    }
    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox) {
        let detail = crate::diagnostic::exit(self.agent.label(), code, crate::diagnostic::stderr_cause(stderr_tail));
        self.disconnect(DisconnectReason::ProcessExited, &detail, out)
    }
    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        if let Some(active) = self.turn.as_mut().filter(|t| self.session == session && t.id == *turn) {
            active.cancelling = false;
        }
    }

    fn response_deadline(&self) -> Option<Instant> {
        self.deadline.or_else(|| self.background_deadline())
    }
    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        self.settle_background(now, out);
        if self.deadline.is_some_and(|end| now >= end) {
            if self.kimi_stop_expired(out) {
                return;
            }
            let detail = match &self.request {
                Some(Request::Configure(..)) => phrase!("The agent did not confirm the settings in time. No message was sent.", "Агент не подтвердил настройки вовремя. Сообщение не отправлено."),
                Some(Request::Prompt) => phrase!("The agent did not confirm cancellation. Check the result before continuing.", "Агент не подтвердил отмену. Проверьте результат перед продолжением."),
                _ => phrase!("The agent did not connect in time. Check the CLI and reconnect.", "Агент не подключился вовремя. Проверьте CLI и подключитесь заново."),
            };
            self.disconnect(DisconnectReason::ProtocolError, detail, out)
        }
    }
    fn is_idle(&self) -> bool {
        self.closed || (self.external.is_some() && self.request.is_none() && self.turn.is_none() && self.kimi.as_ref().is_none_or(kimi::State::is_idle))
    }
}
