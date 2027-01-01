use crate::{Adapter, LaunchPlan, Outbox, ReplyKey, Sharing};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::phrase;
use syntra_core::target::TargetPath;

mod settings;
mod interactions;
pub(crate) use interactions::{parse_async_reply, ASYNC_REPLY_START};
mod media;
mod stream;
mod tasks;
#[cfg(test)]
mod tests;

const PROTOCOL: &str = phrase!("Qwen Code sent an incompatible response. Check the CLI version and reconnect.", "Несовместимый ответ Qwen Code. Проверьте версию CLI и подключитесь заново.");
const ACCESS: &str = phrase!("Cannot verify Qwen Code approval mode. Select Default in Qwen Code and reconnect.", "Не удалось проверить режим разрешений Qwen Code. Выберите Default в Qwen Code и подключитесь заново.");
const HISTORY: &str = phrase!("Qwen Code cannot verify this session. Keep its saved history and continue in a new chat.", "Qwen Code не может подтвердить эту сессию. Сохраните историю и продолжите в новом чате.");
const FAILED: &str = phrase!("Qwen Code rejected the request. Check the model and account.", "Qwen Code отклонил запрос. Проверьте модель и аккаунт.");
const UNKNOWN: &str = phrase!("Qwen Code delivery is uncertain. Check the session before sending again.", "Доставка в Qwen Code не подтверждена. Проверьте сессию перед повторной отправкой.");
const CAPACITY: &str = phrase!("Qwen Code is at capacity. Wait for another session to finish.", "Достигнут лимит одновременной работы Qwen Code. Дождитесь завершения другой сессии.");
const RATE: &str = phrase!("Qwen Code is limiting requests. Wait and try again. No reset time was reported.", "Qwen Code ограничил частоту запросов. Повторите позже. Время сброса не указано.");
const QUOTA: &str = phrase!("The provider reported a quota limit. Check usage in Qwen Code before continuing.", "Провайдер сообщил об исчерпании квоты. Проверьте расход в Qwen Code перед продолжением.");
const BALANCE: &str = phrase!("Insufficient API balance. Check the current provider in Qwen Code.", "Недостаточно средств на балансе API. Проверьте текущего провайдера в Qwen Code.");
const AUTH: &str = phrase!("Sign in using Qwen Code in this environment, then recheck.", "Войдите через Qwen Code в этой среде и повторите проверку.");
const TIMEOUT: &str = phrase!("Qwen Code did not respond in time. Check the session before reconnecting.", "Истекло время ожидания Qwen Code. Проверьте сессию перед повторным подключением.");
const WORKSPACE: &str = phrase!("Verify this folder and its trust setting in Qwen Code.", "Проверьте папку и настройки доверия в Qwen Code.");
const LIMIT: &str = phrase!("Qwen Code exceeded a resource limit. Reconnect and verify the session.", "Превышен лимит ресурсов Qwen Code. Подключитесь заново и проверьте сессию.");

fn failure_detail(status: u16, body: &Value) -> &'static str {
    let code = body["code"].as_str().or_else(|| body["error"]["code"].as_str()).or_else(|| body["stopReason"].as_str());
    match code.unwrap_or_default() {
        "session_limit_exceeded" | "pending_prompt_limit_exceeded" | "capacity" => CAPACITY,
        "rate_limit_exceeded" | "rate_limited" => RATE,
        "insufficient_quota" | "quota_exceeded" => QUOTA,
        "insufficient_balance" => BALANCE,
        _ if status == 429 => RATE,
        _ if status == 401 => AUTH,
        _ => FAILED,
    }
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn belongs_to_prompt(v: &Value, id: &str, current: bool) -> bool {
    let meta = &v["_meta"];
    if let Some(prompt) = meta.get("promptId") {
        return prompt == id;
    }
    current && (v["sessionUpdate"] != "user_message_chunk" || meta["source"] == "mid_turn_message_injected" && meta["qwenDiscreteMessage"] == true)
}
fn safe(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.contains(char::is_control) && !credential_marker(s)
}
fn route_id(s: &str) -> bool {
    safe(s) && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn uuid4(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}
fn encode(v: Value) -> Vec<u8> {
    let mut b = v.to_string().into_bytes();
    b.push(b'\n');
    b
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Frame {
    Ready {
        session: Value,
        capabilities: Value,
        version: Option<String>,
    },
    Response {
        id: u64,
        status: u16,
        #[serde(default)]
        body: Value,
    },
    Event {
        event: String,
        #[serde(default)]
        id: Value,
        data: Value,
        generation: Option<String>,
        workspace: Option<String>,
        epoch: Option<String>,
    },
    Resync {
        status: Value,
        transcript: Value,
        #[serde(default)]
        pending: Value,
        #[serde(default)]
        tasks: Value,
        #[serde(default)]
        queue: Value,
    },
    Error {
        code: String,
        #[serde(default, rename = "authMethods")]
        methods: Value,
    },
}

enum Request {
    Context,
    Usage,
    Tasks,
    CancelTask(WorkerRun),
    TaskRuntime(WorkerRun, String),
    Commands,
    Mode(PermissionMode),
    Model(String),
    Effort(String),
    Prompt(NativeId),
    Vote(String),
    Cancel(NativeId),
    Steer(NativeId, NativeId),
    SendNow,
    Turn(NativeId),
    Status(NativeId, Option<String>),
}

struct Prompt {
    message: NativeId,
    settings: ProviderSettings,
    content: Vec<Value>,
    slash: Option<u64>,
    compact: bool,
    switched: bool,
}

#[derive(Default)]
struct Recent {
    set: HashSet<String>,
    order: VecDeque<String>,
}
impl Recent {
    fn insert(&mut self, id: &str) -> bool {
        if !self.set.insert(id.to_owned()) {
            return false;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > 4096 {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        true
    }
}

pub struct QwenAdapter {
    connection: ConnectionId,
    session: SessionId,
    spec: SessionSpec,
    probe: bool,
    started: bool,
    closed: bool,
    ready: bool,
    version: Option<String>,
    external: Option<NativeId>,
    client: Option<String>,
    direct_compact: Option<NativeId>,
    features: HashSet<String>,
    serial: u64,
    outstanding: HashMap<u64, (Instant, Request)>,
    opening: Option<Instant>,
    syncing: Option<Instant>,
    generation: Option<String>,
    workspace: Option<String>,
    epoch: Option<String>,
    settings: settings::Catalog,
    prompt: Option<Prompt>,
    media: Option<Media>,
    commands: Vec<String>,
    revision: u64,
    turn: Option<stream::Turn>,
    decisions: interactions::Decisions,
    work: tasks::Directory,
    seen: Recent,
    accepted_mid_turn: VecDeque<(NativeId, bool)>,
    recovery: Option<std::sync::Arc<syntra_core::session::QwenCursor>>,
    legacy: Option<std::sync::Arc<[String; 2]>>,
}

type Media = (NativeId, Vec<(TargetPath, Vec<u8>)>);

impl QwenAdapter {
    pub fn new(connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self {
            connection,
            session,
            spec,
            probe: false,
            started: false,
            closed: false,
            ready: false,
            version: None,
            external: None,
            client: None,
            direct_compact: None,
            features: HashSet::new(),
            serial: 0,
            outstanding: HashMap::new(),
            opening: None,
            syncing: None,
            generation: None,
            workspace: None,
            epoch: None,
            settings: Default::default(),
            prompt: None,
            media: None,
            commands: Vec::new(),
            revision: 0,
            turn: None,
            decisions: Default::default(),
            work: Default::default(),
            seen: Default::default(),
            accepted_mid_turn: VecDeque::new(),
            recovery: None,
            legacy: None,
        }
    }
    pub fn probe(connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self { probe: true, ..Self::new(connection, session, spec) }
    }
    fn has(&self, f: &str) -> bool {
        self.features.contains(f)
    }
    fn emit(&self, out: &mut Outbox, event: AgentEvent) {
        out.emit(self.session, Scope::Foreground, event)
    }
    fn reject(&self, out: &mut Outbox, message: Option<NativeId>, reason: RejectReason, detail: Option<&str>) {
        self.emit(out, AgentEvent::CommandRejected { message, reason, detail: detail.map(str::to_owned) })
    }
    fn warn(&self, out: &mut Outbox, text: &str) {
        self.emit(out, AgentEvent::Notice { severity: Severity::Warning, text: text.into(), detail: None })
    }
    fn disconnect(&mut self, reason: DisconnectReason, detail: &str, out: &mut Outbox) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.opening = None;
        self.syncing = None;
        self.outstanding.clear();
        self.work.poll = None;
        if let Some(prompt) = self.prompt.take() {
            self.reject(out, Some(prompt.message), RejectReason::Refused, Some(detail));
        }
        self.finish(TurnOutcome::Unknown, out);
        let resumable = (self.external.is_some() || matches!(self.spec.open, Open::Resume(_))) && !matches!(reason, DisconnectReason::MissingHistory | DisconnectReason::TargetMismatch | DisconnectReason::HistoryUnverified);
        let event = AgentEvent::Disconnected { reason, detail: detail.into(), resumable };
        if self.probe {
            out.account.push(event)
        } else {
            self.emit(out, event)
        }
    }
    fn fail(&mut self, code: &str, out: &mut Outbox) {
        let (reason, detail) = match code {
            "auth_required" | "signed_out" | "authentication_required" => (DisconnectReason::SignedOut, AUTH),
            "session_not_found" | "session_archived" | "history_unverified" | "missing_history" => (DisconnectReason::MissingHistory, HISTORY),
            "session_limit_exceeded" | "capacity" | "restore_in_progress" => (DisconnectReason::ProtocolError, CAPACITY),
            "workspace_mismatch" | "untrusted_workspace" | "session_workspace_conflict" => (DisconnectReason::TargetMismatch, WORKSPACE),
            "history_limit" => (DisconnectReason::ProtocolError, LIMIT),
            "rate_limit_exceeded" => (DisconnectReason::ProtocolError, RATE),
            "init_timeout" | "session_restore_timeout" | "timeout" => (DisconnectReason::ProtocolError, TIMEOUT),
            "session_died" | "daemon_restarted" | "daemon_lost" => (DisconnectReason::ProcessExited, phrase!("Qwen Code stopped. Reopen this session to continue.", "Qwen Code остановлен. Откройте сессию заново, чтобы продолжить.")),
            "existing_unavailable" => (DisconnectReason::PermissionDenied, phrase!("The existing Qwen Code daemon could not be verified.", "Не удалось проверить запущенный сервер Qwen Code.")),
            _ => (DisconnectReason::ProtocolError, PROTOCOL),
        };
        self.disconnect(reason, detail, out)
    }
    fn request(&mut self, request: Request, path: &str, body: Value, out: &mut Outbox) {
        if self.closed {
            return;
        }
        if self.outstanding.len() >= 64 {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return;
        }
        self.serial += 1;
        let method = if matches!(request, Request::Cancel(_)) {
            "DELETE"
        } else if body.is_null() {
            "GET"
        } else {
            "POST"
        };
        let bytes = encode(json!({"op":"request","id":self.serial,"method":method,"path":path,"body":body}));
        match &request {
            Request::Prompt(_) => {
                let Some(t) = &self.turn else {
                    return;
                };
                if t.compact {
                    let message = (self.direct_compact.as_ref() != Some(&t.message)).then(|| t.message.clone());
                    out.write_slash(self.session, message, "compact", bytes)
                } else {
                    out.write_message(self.session, t.message.clone(), None, bytes)
                }
            }
            Request::Steer(t, m) => out.write_message(self.session, m.clone(), Some(t.clone()), bytes),
            Request::Cancel(t) => out.write_urgent(self.session, Some(t.clone()), bytes),
            Request::CancelTask(run) => out.write_stop(self.session, run.clone(), bytes),
            Request::Vote(key) => {
                let Some(p) = self.decisions.pending.get(key) else {
                    return;
                };
                if let Some((_, resolution)) = p.vote.as_ref() {
                    out.qwen_vote = Some((self.session, p.attempt, *resolution));
                }
                out.write_scoped(self.session, p.scope.clone(), self.turn.as_ref().map(|t| t.id.clone()), Some((p.attempt, ReplyKey::Qwen(key.clone()))), bytes)
            }
            Request::SendNow => out.write_urgent(self.session, self.turn.as_ref().map(|t| t.id.clone()), bytes),
            _ => out.write(Some(self.session), bytes),
        }
        self.outstanding.insert(self.serial, (Instant::now() + Duration::from_secs(45), request));
    }
    fn receive(&mut self, now: i64, frame: Frame, out: &mut Outbox) {
        match frame {
            Frame::Ready { session, capabilities, version } if self.opening.is_some() && self.external.is_none() => self.open(session, capabilities, version, out),
            Frame::Response { id, status, body } => {
                let Some((_, request)) = self.outstanding.remove(&id) else {
                    return;
                };
                if !self.same(&body) {
                    self.disconnect(DisconnectReason::TargetMismatch, HISTORY, out);
                    return;
                }
                self.respond(request, status, &body, out);
            }
            Frame::Event { event, id, data, generation, workspace, epoch } if self.external.is_some() && !self.probe => {
                if !self.same(&data) || !self.same(&data["data"]) || event != "permission_request" && crate::hidden_text(&data) {
                    return;
                }
                if self.generation.is_some() && self.generation != generation || self.epoch.is_some() && self.epoch != epoch {
                    self.fail("daemon_restarted", out);
                    return;
                }
                if self.workspace.is_some() && self.workspace != workspace {
                    self.fail("workspace_mismatch", out);
                    return;
                }
                self.generation.clone_from(&generation);
                self.epoch.clone_from(&epoch);
                self.workspace.clone_from(&workspace);
                if !id.is_null() {
                    let key = id.to_string();
                    if key.len() > 512 {
                        self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
                        return;
                    }
                    if !self.seen.insert(&key) {
                        return;
                    }
                }
                self.event(now, &event, &data, out);
                if let (Some(external), Some(generation), Some(workspace), Some(id)) = (self.external.clone(), generation, workspace, id.as_str()) {
                    if !self.closed && safe(id) && safe(&generation) && safe(&workspace) && epoch.as_deref().is_none_or(safe) {
                        out.qwen_cursor = Some((self.session, syntra_core::session::QwenCursor { generation, workspace, epoch, id: id.to_owned(), external }));
                    }
                }
            }
            Frame::Resync { status, transcript, pending, tasks, queue } if self.ready => {
                self.syncing = None;
                self.reconcile(&status, &transcript, &pending, &tasks, &queue, out)
            }
            Frame::Error { code, methods } => {
                if code == "auth_required" && methods.is_array() {
                    out.auth_methods = Some(
                        list(&methods)
                            .iter()
                            .take(16)
                            .filter_map(|m| {
                                let id = field(m, "id");
                                let name = field(m, "name");
                                (route_id(id) && safe(name) && !name.contains("://")).then(|| (id.to_owned(), name.to_owned()))
                            })
                            .collect(),
                    );
                }
                self.fail(&code, out)
            }
            _ => self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out),
        }
    }
    fn same(&self, v: &Value) -> bool {
        v.get("sessionId").is_none_or(|id| self.external.as_ref().is_some_and(|s| id == s.as_str()))
    }
    fn respond(&mut self, request: Request, status: u16, body: &Value, out: &mut Outbox) {
        let ok = (200..300).contains(&status);
        match request {
            Request::Prompt(id) if self.active(&id) => {
                if status == 202 && body["promptId"] == id.as_str() {
                    self.begin(out)
                } else if (400..500).contains(&status) && status != 409 && self.turn.as_ref().is_some_and(|t| !t.started) {
                    if let Some(t) = self.turn.take() {
                        self.reject(out, Some(t.message), RejectReason::Refused, Some(failure_detail(status, body)));
                    }
                } else {
                    self.sync(out)
                }
            }
            Request::Vote(key) => {
                self.vote_result(key, status, body, out);
                self.finish_after_vote(out);
            }
            Request::Steer(t, m) => {
                if ok && body["accepted"] == true && body["messageId"] == m.as_str() {
                    self.remember_mid_turn(m.clone(), false);
                    self.emit(out, AgentEvent::MessageAccepted { key: m });
                    if self.active(&t) {
                        self.request(Request::SendNow, "/mid-turn-messages/send-now", json!({}), out)
                    }
                } else if status == 0 || status >= 500 || body["accepted"] == true {
                    self.emit(out, AgentEvent::MessageUnconfirmed { key: m });
                    self.warn(out, UNKNOWN)
                } else {
                    self.reject(out, Some(m), RejectReason::Refused, Some(FAILED))
                }
            }
            Request::SendNow if !ok || body["requested"] != true => self.warn(out, phrase!("Qwen Code accepted the message. Immediate delivery was not confirmed.", "Qwen Code принял сообщение. Немедленная доставка не подтверждена.")),
            Request::Cancel(t) if self.active(&t) && (!ok || body["removed"] != true) => self.turn_status(t, out),
            Request::Turn(t) if self.active(&t) => self.status(&t, ok, body, out),
            Request::Status(turn, Some(key)) if self.active(&turn) => {
                self.vote_status(&key, ok, body, out);
                self.finish_after_vote(out);
            }
            Request::Status(turn, None) if ok && self.active(&turn) => self.withdraw_stale(&body["pendingInteractions"], out),
            Request::Commands if ok => self.commands(body, out),
            Request::Tasks => {
                if ok {
                    self.task_update(body, out);
                }
                if self.work.refresh {
                    self.tasks(out);
                } else {
                    self.schedule_tasks();
                }
            }
            Request::CancelTask(_) => {
                if !ok || body["cancelled"] != true {
                    self.warn(out, phrase!("Qwen Code could not confirm the task stopped. Check its current status.", "Qwen Code не подтвердил остановку задачи. Проверьте её состояние."));
                }
                self.tasks(out);
            }
            Request::TaskRuntime(run, key) if ok && body["taskId"] == key => self.task_output(run, &body["runtime"], out),
            Request::Usage => {
                let usage = &body["usage"];
                if let (Some(used_tokens), Some(window_tokens)) = (usage["totalTokens"].as_u64(), usage["contextWindowSize"].as_u64().filter(|n| *n > 0 && ok && usage["isEstimated"] != true)) {
                    self.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens: Some(window_tokens) }))
                }
            }
            Request::Mode(_) | Request::Model(_) | Request::Effort(_) | Request::Context => self.configured(request, ok, body, out),
            _ => {}
        }
    }
}

impl Adapter for QwenAdapter {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::Qwen, resume: crate::history::Resume::NewThread }
    }
    fn provider(&self) -> ProviderKind {
        ProviderKind::Qwen
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerSession
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: "qwen".into(), args: vec!["--syntra-qwen-http".into()], env: vec![], cwd: self.spec.cwd.path.to_string() }
    }
    fn set_probe_cwd(&mut self, cwd: &str) {
        if self.probe && !self.started {
            self.spec.cwd.path = cwd.into();
        }
    }
    fn set_worker_run_floor(&mut self, session: SessionId, prior: u32) {
        if self.session == session {
            self.work.serial = self.work.serial.max(prior);
        }
    }
    fn qwen_recovery(&mut self, history: &syntra_core::records::SessionHistory) {
        self.recovery.clone_from(&history.qwen_cursor);
        self.legacy.clone_from(&history.qwen_legacy);
    }
    fn started(&mut self, _: i64, out: &mut Outbox) {
        if self.started || self.closed {
            return;
        }
        self.started = true;
        let mut open = json!({"op":"open","resume":null,"probe":self.probe});
        match &self.spec.open {
            Open::New { .. } => {}
            Open::Resume(id) if route_id(id.as_str()) => {
                open["resume"] = json!(id);
                open["cursor"] = json!(self.recovery.take());
                open["legacy"] = json!(self.legacy.take());
            }
            Open::Fork { source, last_turn: Some(turn) } if route_id(source.as_str()) && uuid4(turn.as_str()) => {
                open["branch"] = json!({"source":source,"turn":turn});
            }
            _ => {
                self.disconnect(DisconnectReason::MissingHistory, HISTORY, out);
                return;
            }
        };
        self.opening = Some(Instant::now() + Duration::from_secs(100));
        out.write(Some(self.session), encode(open));
    }
    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if session != self.session || self.closed || self.probe || self.spec != spec {
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message: None, reason: RejectReason::StaleConnection, detail: None });
        }
    }
    fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        if session == self.session {
            self.disconnect(DisconnectReason::Requested, "", out);
        }
    }
    fn slash_revision(&self) -> u64 {
        self.revision
    }
    fn supports_slash(&self, name: &str) -> bool {
        self.ready && !self.closed && !self.probe && self.commands.iter().any(|c| c == name)
    }
    fn discard(&mut self, line: &crate::Line) {
        if let Some(key) = &line.message {
            if self.turn.as_ref().is_some_and(|t| !t.started && t.message == *key) {
                self.turn = None;
            }
        }
        if let Ok(frame) = serde_json::from_slice::<Value>(&line.bytes) {
            if let Some(id) = frame["id"].as_u64() {
                self.outstanding.remove(&id);
            }
        }
        if let Some((attempt, ReplyKey::Qwen(key))) = &line.approval {
            if let Some(p) = self.decisions.pending.get_mut(key).filter(|p| p.attempt == *attempt) {
                p.discarded = true;
            }
        }
    }
    fn reopen_discarded(&mut self, out: &mut Outbox) {
        self.reopen_votes(out);
    }
    fn stage_media(&mut self, message: NativeId, media: Vec<(TargetPath, Vec<u8>)>) {
        self.media = Some((message, media));
    }
    fn command(&mut self, _: i64, session: SessionId, command: AgentCommand, out: &mut Outbox) {
        let message = match &command {
            AgentCommand::Send { message, .. } | AgentCommand::Steer { message, .. } | AgentCommand::ConfirmedSlash { message, .. } => Some(message.clone()),
            _ => None,
        };
        if session != self.session || !self.ready || self.closed || self.probe {
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message, reason: RejectReason::StaleConnection, detail: None });
            return;
        }
        match command {
            AgentCommand::Send { message, text, attachments, settings } if !text.trim_start().starts_with('/') => self.send(message, &text, &attachments, settings, false, out),
            AgentCommand::ConfirmedSlash { connection, .. } if connection != self.connection => self.reject(out, message, RejectReason::StaleConnection, None),
            AgentCommand::ConfirmedSlash { message, text, settings, .. } if text.trim().strip_prefix('/').is_some_and(|name| self.supports_slash(name)) => self.send(message, text.trim(), &[], settings, true, out),
            AgentCommand::Compact if self.supports_slash("compact") => {
                let id = NativeId::unique();
                self.direct_compact = Some(id.clone());
                self.send(id, "/compact", &[], self.settings.accepted.clone(), true, out);
            }
            AgentCommand::Steer { turn, .. } | AgentCommand::Interrupt { turn } if !self.active(&turn) => self.reject(out, message, RejectReason::StaleTurn, None),
            AgentCommand::Steer { turn, message, text, attachments }
                if self.has("session_mid_turn_send_now")
                    && !text.trim_start().starts_with('/')
                    && (!text.trim().is_empty() || !attachments.is_empty())
                    && text.trim().encode_utf16().count() <= 16 * 1024
                    && self.turn.as_ref().is_some_and(|t| t.started && !t.cancelling) =>
            {
                let mut body = json!({"messageId":message,"message":text.trim()});
                if !attachments.is_empty() {
                    let Some(content) = self.content(&message, "", &attachments, self.settings.modalities(None), true) else {
                        self.reject(out, Some(message), RejectReason::Unsupported, Some(media::FILE));
                        return;
                    };
                    body["content"] = Value::Array(content);
                }
                self.request(Request::Steer(turn, message), "/mid-turn-message", body, out);
            }
            AgentCommand::Interrupt { turn } => self.interrupt(turn, out),
            AgentCommand::StopWorkers { kind, confirmed } => self.stop_tasks(kind, confirmed, out),
            AgentCommand::ResolveApproval { id, option, answers, note: None } => self.resolve(id, &option, answers, out),
            _ => self.reject(out, message, RejectReason::Unsupported, None),
        }
    }
    fn refresh_context(&mut self, s: SessionId, out: &mut Outbox) -> bool {
        if s != self.session || !self.ready || self.closed || self.probe || !self.has("session_context_usage") || self.prompt.is_some() || self.outstanding.values().any(|(_, r)| matches!(r, Request::Usage)) {
            return false;
        }
        self.request(Request::Usage, "/context-usage", Value::Null, out);
        true
    }
    fn refresh_models(&mut self, out: &mut Outbox) {
        if !self.ready || self.closed {
            return;
        }
        if !self.probe && self.has("session_context") && self.prompt.is_none() && !self.outstanding.values().any(|(_, r)| matches!(r, Request::Context)) {
            self.request(Request::Context, "/context", Value::Null, out)
        } else {
            out.account.push(AgentEvent::ModelsListed { models: self.settings.models.clone() });
        }
    }
    fn refresh_account(&mut self, _: i64, _: &mut Outbox) {}
    fn probe_turn(&mut self, session: SessionId, turn: &NativeId, out: &mut Outbox) {
        if self.session == session && self.active(turn) && self.has("session_turn_status") {
            self.turn_status(turn.clone(), out);
        }
    }
    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        if session == self.session {
            if let Some(t) = self.turn.as_mut().filter(|t| t.id == *turn) {
                t.cancelling = false;
            }
        }
    }
    fn line(&mut self, now: i64, line: &[u8], out: &mut Outbox) {
        if self.closed {
            return;
        }
        if line.len() > 32 << 20 {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return;
        }
        match serde_json::from_slice(line) {
            Ok(frame) => self.receive(now, frame, out),
            Err(_) => self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out),
        }
    }
    fn exited(&mut self, _: Option<i32>, _: &str, out: &mut Outbox) {
        self.fail("daemon_lost", out)
    }
    fn is_idle(&self) -> bool {
        self.closed || self.turn.is_none() && self.prompt.is_none() && self.opening.is_none() && self.outstanding.is_empty() && !self.work.active()
    }
    fn response_deadline(&self) -> Option<Instant> {
        self.opening.into_iter().chain(self.syncing).chain(self.work.poll).chain(self.outstanding.values().map(|(d, _)| *d)).min()
    }
    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        if self.opening.is_some_and(|d| now >= d) || self.syncing.is_some_and(|d| now >= d) {
            self.disconnect(DisconnectReason::ProtocolError, TIMEOUT, out);
            return;
        }
        let expired = self.outstanding.iter().filter_map(|(id, (d, _))| (*d <= now).then_some(*id)).collect::<Vec<_>>();
        if self.work.poll.is_some_and(|at| now >= at) {
            self.tasks(out);
        }
        for id in expired {
            if let Some((_, req)) = self.outstanding.remove(&id) {
                self.respond(req, 0, &Value::Null, out)
            }
        }
    }
}
