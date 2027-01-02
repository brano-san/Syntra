use crate::{Adapter, LaunchPlan, Outbox, ReplyKey, Sharing, Unread};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::phrase;
use syntra_core::target::{Target, TargetPath};

mod interactions;
mod shown;
mod stream;
mod tools;
#[cfg(test)]
mod tests;

const PROTOCOL: &str = phrase!("Incompatible ZCode app-server. Check the Agent CLI path and version.", "Несовместимый ZCode app-server. Проверьте путь и версию Agent CLI.");
const HISTORY: &str = phrase!("Cannot resume this ZCode session. The local transcript is still available.", "Не удалось возобновить эту сессию ZCode. Локальная переписка сохранена.");
const LOST: &str = phrase!("ZCode connection lost. Delivery is uncertain. Check the session before retrying.", "Связь с ZCode потеряна. Доставка не подтверждена. Проверьте сессию перед повтором.");
const MODEL: &str = phrase!(
    "Choose an available ZCode model. Sign in with Z.ai in provider settings, or add a provider with an API key in ZCode in this environment.",
    "Выберите доступную модель ZCode. Войдите через Z.ai в настройках провайдера или добавьте в ZCode в этой среде провайдера с ключом API."
);
const ACCESS: &str = phrase!("ZCode did not confirm the requested permission mode.", "ZCode не подтвердил выбранный режим доступа.");
const AUTH: &str = phrase!(
    "The model provider rejected the request. Sign in with Z.ai again in provider settings, or check the API key in ZCode, then reconnect.",
    "Поставщик модели отклонил запрос. Войдите через Z.ai заново в настройках провайдера или проверьте ключ API в ZCode и подключитесь снова."
);
const VERIFICATION: &str = phrase!(
    "ZCode asks for a security check that Syntra cannot complete. Send a message in ZCode Desktop to pass it, then try again here.",
    "ZCode запросил проверку безопасности, которую нельзя пройти в Syntra. Отправьте сообщение в ZCode Desktop, пройдите её там и повторите попытку здесь."
);
const REJECTED: &str = phrase!("ZCode rejected the request. Check the Agent CLI and model configuration.", "ZCode отклонил запрос. Проверьте Agent CLI и настройки модели.");
const WORKER: &str = phrase!("ZCode did not stop this background work. Check the refreshed list.", "ZCode не остановил эту фоновую работу. Проверьте обновлённый список.");
const COMPACT: &str = phrase!("ZCode could not compact the conversation. The history is unchanged. Retry or start a new chat.", "Не удалось сжать переписку в ZCode. История не изменилась. Повторите попытку или начните новый чат.");
const HELD: &str = phrase!(
    "This message was waiting in ZCode behind work that was stopped or failed, so it was not run. Send it again if you still need it.",
    "Сообщение ожидало в ZCode завершения работы, но она была остановлена или завершилась ошибкой, поэтому оно не выполнено. Отправьте его снова, если оно ещё нужно."
);
const VERSION: &str = "ZCode Protocol 1";
const DELIVERY: Duration = Duration::from_secs(45);
const ACKNOWLEDGED: Duration = Duration::from_secs(300);
const HOLD: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
struct Frame {
    #[serde(default)]
    id: Value,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    result: Option<Value>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct TextFrame<'a> {
    id: Option<serde::de::IgnoredAny>,
    method: &'a str,
    #[serde(borrow)]
    params: TextEvent<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextEvent<'a> {
    session_id: &'a str,
    turn_id: &'a str,
    seq: u64,
    r#type: &'a str,
    #[serde(borrow)]
    payload: TextDelta<'a>,
}

#[derive(Deserialize)]
struct TextDelta<'a> {
    kind: &'a str,
    #[serde(borrow)]
    delta: std::borrow::Cow<'a, str>,
}

struct Waiting {
    key: NativeId,
    deadline: Instant,
    queued: bool,
    held: bool,
    guidance: Option<String>,
}

enum Request {
    Capabilities,
    Open,
    ProbeClose,
    Subscribe,
    Send(NativeId),
    Stop(NativeId),
    Compact,
    Context,
    StopWorker(WorkerRun),
}

impl Request {
    fn optional(&self) -> bool {
        matches!(self, Self::Context | Self::StopWorker(_))
    }
}

struct Model {
    info: ModelInfo,
    vision: bool,
    pdf: bool,
}

pub struct ZCode {
    connection: ConnectionId,
    session: SessionId,
    spec: SessionSpec,
    probe: bool,
    ready: bool,
    closed: bool,
    serial: u64,
    pending: HashMap<u64, (Request, Instant)>,
    external: Option<NativeId>,
    models: Vec<Model>,
    started_ms: i64,
    waiting: Option<Waiting>,
    turn: Option<stream::Turn>,
    stopped: VecDeque<NativeId>,
    supports_compact: bool,
    compaction: Option<(NativeId, Instant)>,
    last_seq: u64,
    workers: tools::Workers,
    agents: HashMap<NativeId, stream::Agent>,
    approvals: interactions::Approvals,
    unread: Unread,
}

pub fn compatible(result: &Value) -> bool {
    result["sessionLifecycleWorkspace"] == true && result["historyFirst"] == true && result["independentPlanState"] == true
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn valid(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.contains(char::is_control) && !credential_marker(value)
}

fn encode(v: Value) -> Vec<u8> {
    let text = v.to_string();
    let mut bytes = Vec::with_capacity(text.len() + 1);
    for c in text.chars() {
        if c.is_ascii() {
            bytes.push(c as u8);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            bytes.extend_from_slice(format!("\\u{unit:04x}").as_bytes());
        }
    }
    bytes.push(b'\n');
    bytes
}

fn mode(m: PermissionMode) -> Option<&'static str> {
    match m {
        PermissionMode::Ask => Some("build"),
        PermissionMode::Plan => Some("plan"),
        PermissionMode::AcceptEdits => Some("edit"),
        PermissionMode::Full => Some("yolo"),
        _ => None,
    }
}

fn model_key(selection: &Value) -> Option<String> {
    let provider = field(selection, "providerId");
    let model = field(selection, "modelId");
    (valid(provider) && valid(model) && !provider.contains('/')).then(|| format!("{provider}/{model}"))
}

fn catalog(settings: &Value) -> Vec<Model> {
    let current = model_key(&settings["model"]["current"]);
    let mut seen = HashSet::new();
    items(&settings["model"]["available"])
        .iter()
        .take(512)
        .filter_map(|entry| {
            let id = model_key(&entry["ref"])?;
            if !seen.insert(id.clone()) {
                return None;
            }
            let is_default = current.as_ref() == Some(&id);
            let levels = if is_default && !entry["reasoning"].is_object() { &settings["thoughtLevel"]["available"] } else { &entry["reasoning"]["levels"] };
            let efforts: Vec<_> = items(levels).iter().take(32).filter_map(|v| v["value"].as_str().filter(|v| valid(v)).map(str::to_owned)).collect();
            let default_effort = entry["ref"]["options"]["reasoningLevel"]
                .as_str()
                .or_else(|| entry["reasoning"]["defaultLevel"].as_str())
                .or_else(|| is_default.then(|| settings["thoughtLevel"]["defaultLevel"].as_str()).flatten())
                .filter(|v| efforts.iter().any(|e| e == v))
                .map(str::to_owned);
            let format = &entry["properties"]["inputFormat"];
            let label = entry["label"].as_str().filter(|s| valid(s)).unwrap_or(&id).to_owned();
            let provider = entry["providerLabel"].as_str().filter(|s| valid(s)).unwrap_or_else(|| field(&entry["ref"], "providerId"));
            let description = entry["contextWindow"].as_u64().map_or_else(|| provider.to_owned(), |window| format!("{provider} · {window}"));
            Some(Model {
                vision: format["supportsImage"] == true,
                pdf: format["supportsPdf"] == true,
                info: ModelInfo { id, label, description, is_default, efforts, default_effort, aliases: vec![], supports_fast: false, unavailable: entry["disabledReason"].is_string() || format["supportsText"] == false },
            })
        })
        .collect()
}

fn status(error: &Value) -> Option<u64> {
    let attribution = &error["attribution"];
    error["data"]["status"].as_u64().or_else(|| attribution["statusCode"].as_u64().filter(|_| attribution["source"] == "provider"))
}

fn kind(error: &Value) -> syntra_core::failure::FailureKind {
    use syntra_core::failure::FailureKind::{self, Auth, Billing, Quota};
    let found = ["message", "underlyingErrorMessage"].map(|key| FailureKind::classify(field(error, key)));
    found.into_iter().find(|kind| matches!(kind, Auth | Billing | Quota)).unwrap_or(found[0])
}

fn failure(error: &Value) -> &'static str {
    let code = field(&error["data"], "code");
    let msg = field(error, "message");
    let status = status(error);
    if msg.contains("security verification") {
        return VERIFICATION;
    }
    if status == Some(401) || code.contains("Auth") || [code, field(error, "code")].contains(&"provider_not_configured") || msg.contains("missing an API key") || msg.to_ascii_lowercase().contains("sign in") {
        return AUTH;
    }
    match kind(error) {
        syntra_core::failure::FailureKind::Auth => return AUTH,
        syntra_core::failure::FailureKind::Quota => return phrase!("Usage limit reached. Check the reset time in ZCode before retrying manually.", "Лимит использования исчерпан. Проверьте время сброса в ZCode перед повторной отправкой вручную."),
        syntra_core::failure::FailureKind::Billing => return phrase!("Check billing and the available API balance in ZCode.", "Проверьте оплату и остаток средств API в ZCode."),
        _ => {}
    }
    if code.contains("Model") || error["reasonCode"] == "modelUnavailable" {
        return MODEL;
    }
    status.and_then(crate::diagnostic::http).or_else(|| crate::diagnostic::cause(msg)).or_else(|| crate::diagnostic::cause(field(error, "underlyingErrorMessage"))).unwrap_or(REJECTED)
}

fn compaction_failure(error: &Value) -> &'static str {
    match failure(error) {
        REJECTED => COMPACT,
        detail => detail,
    }
}

impl ZCode {
    pub fn new(connection: ConnectionId) -> Self {
        Self {
            connection,
            session: SessionId(0),
            spec: SessionSpec { cwd: TargetPath { target: Target::Local, path: "".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: NativeId::unique() } },
            probe: true,
            ready: false,
            closed: false,
            serial: 0,
            pending: HashMap::new(),
            external: None,
            models: vec![],
            started_ms: 0,
            waiting: None,
            turn: None,
            stopped: VecDeque::new(),
            supports_compact: false,
            compaction: None,
            last_seq: 0,
            workers: Default::default(),
            agents: HashMap::new(),
            approvals: Default::default(),
            unread: Unread::default(),
        }
    }

    pub fn session(connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        Self { session, spec, probe: false, ..Self::new(connection) }
    }

    fn emit(&self, out: &mut Outbox, event: AgentEvent) {
        if self.probe {
            out.account.push(event)
        } else {
            out.emit(self.session, Scope::Foreground, event)
        }
    }

    fn reject(&self, message: Option<NativeId>, reason: RejectReason, detail: Option<&str>, out: &mut Outbox) {
        self.emit(out, AgentEvent::CommandRejected { message, reason, detail: detail.map(str::to_owned) });
    }

    fn disconnect(&mut self, reason: DisconnectReason, detail: &str, out: &mut Outbox) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.pending.clear();
        self.workers.refresh = None;
        if self.compaction.take().is_some() {
            self.emit(out, AgentEvent::Compacting(false));
        }
        if let Some(waiting) = self.waiting.take() {
            self.emit(out, AgentEvent::MessageUnconfirmed { key: waiting.key });
        }
        self.finish(TurnOutcome::Unknown, out);
        self.agents.clear();
        self.clear_requests(|_| true, out);
        self.emit(
            out,
            AgentEvent::Disconnected { reason, detail: detail.into(), resumable: !self.probe && (self.external.is_some() || matches!(self.spec.open, Open::Resume(_))) && !matches!(reason, DisconnectReason::MissingHistory | DisconnectReason::TargetMismatch) },
        );
    }

    fn call(&mut self, request: Request, method: &str, params: Value, out: &mut Outbox) {
        self.serial += 1;
        let bytes = encode(json!({"id":self.serial,"method":method,"params":params}));
        match &request {
            Request::Send(message) => {
                let guided = self.turn.as_ref().filter(|_| self.waiting.as_ref().is_some_and(|waiting| waiting.guidance.is_some()));
                out.write_message(self.session, message.clone(), guided.map(|turn| turn.id.clone()), bytes)
            }
            Request::Stop(turn) => out.write_urgent(self.session, Some(turn.clone()), bytes),
            Request::StopWorker(run) => out.write_stop(self.session, run.clone(), bytes),
            _ => out.write((!self.probe).then_some(self.session), bytes),
        }
        self.pending.insert(self.serial, (request, Instant::now() + Duration::from_secs(30)));
    }

    fn open(&mut self, out: &mut Outbox) {
        let Some(_) = mode(self.spec.settings.permissions) else { return self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out) };
        let cwd = self.spec.cwd.path.as_ref();
        if cwd.is_empty() {
            return self.disconnect(DisconnectReason::TargetMismatch, HISTORY, out);
        }
        let workspace = json!({"workspacePath":cwd,"workspaceKey":cwd});
        match &self.spec.open {
            Open::New { wanted } if valid(wanted.as_str()) => {
                let params = json!({"workspace":workspace,"sessionId":wanted,"mode":"build","titleGenerationEnabled":false,"persistence":"deferred"});
                self.call(Request::Open, "session/create", params, out);
            }
            Open::Resume(session) if valid(session.as_str()) => {
                self.call(Request::Open, "session/resume", json!({"workspace":workspace,"sessionId":session}), out);
            }
            _ => self.disconnect(DisconnectReason::MissingHistory, HISTORY, out),
        }
    }

    fn valid_snapshot(&self, snapshot: &Value) -> bool {
        snapshot["protocol"]["name"] == "ZCode Protocol"
            && snapshot["protocol"]["version"] == 1
            && snapshot["session"]["workspace"]["workspacePath"] == self.spec.cwd.path.as_ref()
            && snapshot["session"]["workspace"]["workspaceKey"] == self.spec.cwd.path.as_ref()
            && match &self.spec.open {
                Open::New { wanted: id } | Open::Resume(id) => snapshot["session"]["sessionId"] == id.as_str(),
                _ => false,
            }
    }

    fn opened(&mut self, snapshot: &Value, out: &mut Outbox) {
        if !self.valid_snapshot(snapshot) {
            return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        }
        if snapshot["runtime"]["activeTurnId"].is_string() || !items(&snapshot["runtime"]["pendingRequestIds"]).is_empty() {
            return self.disconnect(DisconnectReason::HistoryUnverified, HISTORY, out);
        }
        let external = NativeId::from(field(&snapshot["session"], "sessionId"));
        self.external = Some(external.clone());
        self.models = catalog(&snapshot["settings"]);
        self.supports_compact = items(&snapshot["slashCommands"]).iter().any(|entry| entry["source"] == "builtin" && entry["name"] == "compact");
        out.version = Some(VERSION.into());
        if self.probe {
            self.call(Request::ProbeClose, "session/close", json!({"sessionId":external,"expectedPersistence":"deferred"}), out);
            return;
        }
        self.refresh_models(out);
        self.context(snapshot, out);
        self.call(Request::Subscribe, "session/subscribe", json!({"sessionId":self.external,"deliveryKind":"desktop-continuous"}), out);
    }

    fn subscribed(&mut self, result: &Value, out: &mut Outbox) {
        let Some(_) = self.external.as_ref().filter(|id| result["sessionId"] == id.as_str()) else { return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out) };
        let Some(seq) = result["eventSeq"].as_u64() else { return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out) };
        self.last_seq = seq;
        self.ready = true;
        self.announce(out);
        let names = if self.supports_compact { vec!["compact".into()] } else { Vec::new() };
        self.emit(out, AgentEvent::CommandsListed { names });
    }
    fn announce(&self, out: &mut Outbox) {
        let Some(external) = self.external.clone() else { return };
        self.emit(
            out,
            AgentEvent::Ready(SessionReady {
                external_id: external,
                settings: self.spec.settings.clone(),
                cwd: self.spec.cwd.path.to_string(),
                executable: None,
                provider_version: Some(VERSION.into()),
                capabilities: Capabilities { interrupt: true, steer: true, stop_worker: true, resume: true, approvals: true, images: self.models.iter().any(|m| m.vision && !m.info.unavailable), ..Default::default() },
            }),
        );
    }

    fn probe_result(&mut self, out: &mut Outbox) {
        self.refresh_models(out);
        self.announce(out);
        self.emit(out, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Unsupported, buckets: vec![], coverage: QuotaCoverage::Full { asked_ms: self.started_ms }, blocked: None }));
    }

    fn selection(&self, settings: &ProviderSettings) -> Option<(&Model, Value)> {
        let id = settings.model.as_deref()?;
        let model = self.models.iter().find(|m| m.info.id == id && !m.info.unavailable)?;
        let (provider, id) = id.split_once('/')?;
        let mut selection = json!({"providerId":provider,"modelId":id});
        if let Some(level) = settings.effort.as_ref().or(model.info.default_effort.as_ref()) {
            if !model.info.efforts.contains(level) {
                return None;
            }
            selection["options"] = json!({"reasoningLevel":level});
        }
        Some((model, selection))
    }

    fn submit(&mut self, now: i64, command: NativeId, request: Request, kind: &str, payload: Value, out: &mut Outbox) {
        let params = json!({"clientId":"syntra","commandId":command,"issuedAt":now.max(0),"sessionId":self.external,"type":kind,"payload":payload});
        self.call(request, "v4/command", params, out);
    }

    fn send(&mut self, now: i64, message: NativeId, text: &str, attachments: &[Attachment], settings: ProviderSettings, out: &mut Outbox) {
        if !self.is_idle() {
            return self.reject(Some(message), RejectReason::Busy, None, out);
        }
        if settings.fast || claude_slash_name(text.trim_start()).is_some() || !valid(message.as_str()) {
            return self.reject(Some(message), RejectReason::Unsupported, None, out);
        }
        let Some(access) = mode(settings.permissions) else { return self.reject(Some(message), RejectReason::Unsupported, Some(ACCESS), out) };
        let Some((model, selection)) = self.selection(&settings) else { return self.reject(Some(message), RejectReason::Refused, Some(MODEL), out) };
        let mut files = Vec::new();
        for attachment in attachments {
            let path = attachment.source.path.as_ref();
            let mime = attachment.media_type.to_ascii_lowercase();
            if attachment.source.target != self.spec.cwd.target
                || path.is_empty()
                || path.contains("://")
                || path.contains(char::is_control)
                || attachment.image != mime.starts_with("image/")
                || attachment.image && !model.vision
                || mime == "application/pdf" && !model.pdf
                || mime.starts_with("video/")
                || mime.starts_with("audio/")
            {
                return self.reject(Some(message), RejectReason::Unsupported, Some(phrase!("Unsupported attachment for this ZCode model or environment.", "Вложение не поддерживается этой моделью или средой ZCode.")), out);
            }
            files.push(json!({"ref":path,"fileName":path.rsplit(['\\','/']).next(),"mime":mime,"bytes":0}));
        }
        let plan = settings.permissions == PermissionMode::Plan;
        let payload = json!({"text":text,"mode":if plan{"build"}else{access},"planEnabled":plan,"modelSelection":selection,"attachments":files,"heldQueueDisposition":"clearQueueAndSend"});
        self.spec.settings = settings;
        self.waiting = Some(Waiting { key: message.clone(), deadline: Instant::now() + DELIVERY, queued: false, held: false, guidance: None });
        self.submit(now, message.clone(), Request::Send(message), "sendText", payload, out);
    }

    fn steer(&mut self, now: i64, turn: &NativeId, message: NativeId, text: &str, attachments: &[Attachment], out: &mut Outbox) {
        let stopping = self.pending.values().any(|(request, _)| matches!(request, Request::Stop(id) if id == turn));
        if stopping || !self.turn.as_ref().is_some_and(|active| active.id == *turn && active.terminal.is_none() && active.kind != stream::Kind::Compaction) {
            return self.reject(Some(message), RejectReason::StaleTurn, None, out);
        }
        if self.waiting.is_some() || self.compaction.is_some() {
            return self.reject(Some(message), RejectReason::Busy, None, out);
        }
        if !attachments.is_empty() {
            let detail = phrase!("ZCode accepts attachments only in a new turn. Send this message after the current turn.", "ZCode принимает вложения только в новом ходе. Отправьте это сообщение после текущего.");
            return self.reject(Some(message), RejectReason::Unsupported, Some(detail), out);
        }
        if claude_slash_name(text.trim_start()).is_some() || !valid(message.as_str()) {
            return self.reject(Some(message), RejectReason::Unsupported, None, out);
        }
        self.waiting = Some(Waiting { key: message.clone(), deadline: Instant::now() + DELIVERY, queued: false, held: false, guidance: Some(String::new()) });
        self.submit(now, message.clone(), Request::Send(message), "sendText", json!({"text":text,"requestedDelivery":"guide"}), out);
    }

    fn interrupt(&mut self, now: i64, turn: NativeId, out: &mut Outbox) {
        let Some(active) = self.turn.as_ref().filter(|t| t.id == turn) else { return self.reject(None, RejectReason::StaleTurn, None, out) };
        if active.terminal.is_some() || self.pending.values().any(|(r, _)| matches!(r,Request::Stop(id) if *id==turn)) {
            return;
        }
        let payload = match &active.execution {
            Some(execution) => json!({"expectedForegroundExecutionId":execution}),
            None if active.kind == stream::Kind::Compaction => json!({}),
            None => {
                self.emit(out, AgentEvent::InterruptRejected { turn, detail: phrase!("ZCode did not identify this execution. Check its state.", "ZCode не указал идентификатор выполнения. Проверьте состояние хода.").into() });
                return;
            }
        };
        if self.stopped.len() == 32 {
            self.stopped.pop_front();
        }
        self.stopped.push_back(turn.clone());
        self.submit(now, NativeId::unique(), Request::Stop(turn), "stop", payload, out);
    }

    fn compact(&mut self, now: i64, out: &mut Outbox) {
        if !self.supports_compact {
            return self.reject(None, RejectReason::Unsupported, None, out);
        }
        if !self.is_idle() {
            return self.reject(None, RejectReason::Busy, None, out);
        }
        let Some((_, selection)) = self.selection(&self.spec.settings) else { return self.reject(None, RejectReason::Refused, Some(MODEL), out) };
        let command = NativeId::unique();
        self.compaction = Some((command.clone(), Instant::now() + ACKNOWLEDGED));
        self.emit(out, AgentEvent::Compacting(true));
        self.submit(now, command, Request::Compact, "compact", json!({"modelSelection":selection}), out);
    }

    fn materialized(&mut self) {
        if let Open::New { wanted } = &self.spec.open {
            self.spec.open = Open::Resume(wanted.clone());
        }
    }

    fn response(&mut self, request: Request, result: &Value, out: &mut Outbox) {
        match request {
            Request::Capabilities if compatible(result) => self.open(out),
            Request::Open => self.opened(result, out),
            Request::ProbeClose if result["closed"] == true => self.probe_result(out),
            Request::Subscribe => self.subscribed(result, out),
            Request::Send(message) if result["commandId"] == message.as_str() => {
                let delivery = field(&result["result"], "delivery");
                if result["status"] == "accepted" && result["result"]["type"] == "inputAccepted" && matches!(delivery, "startNow" | "queue" | "guide") && result["result"]["inputId"] == message.as_str() {
                    self.materialized();
                    let Some(waiting) = self.waiting.as_mut().filter(|waiting| waiting.key == message) else { return };
                    waiting.queued = delivery != "startNow";
                    waiting.deadline = Instant::now() + if waiting.queued && waiting.held { HOLD } else { ACKNOWLEDGED };
                    if !waiting.queued {
                        self.emit(out, AgentEvent::MessageAccepted { key: message });
                    }
                } else if matches!(field(result, "status"), "rejected" | "failed" | "stale" | "noop") {
                    self.failed(Request::Send(message), result, out)
                } else {
                    self.disconnect(DisconnectReason::ProtocolError, LOST, out);
                }
            }
            Request::Stop(turn) if result["status"] != "accepted" => self.failed(Request::Stop(turn), result, out),
            Request::Compact if result["status"] != "accepted" => self.failed(Request::Compact, result, out),
            Request::Stop(_) | Request::Compact => {}
            Request::Context if self.valid_snapshot(result) => self.context(result, out),
            Request::StopWorker(_) => {
                if result["cancelled"] != true && result["status"] == "running" {
                    self.reject(None, RejectReason::Refused, Some(WORKER), out);
                }
                self.workers.soon();
            }
            _ => self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out),
        }
    }

    fn failed(&mut self, request: Request, error: &Value, out: &mut Outbox) {
        let detail = failure(error);
        match request {
            Request::Stop(turn) => {
                if error["reasonCode"] != "guard.stopTargetChanged" && self.turn.as_ref().is_some_and(|active| active.id == turn && active.terminal.is_none()) {
                    self.emit(out, AgentEvent::InterruptRejected { turn, detail: detail.into() });
                }
            }
            Request::Send(message) => {
                if self.waiting.as_ref().is_some_and(|waiting| waiting.key == message) {
                    if error["status"] == "rejected" && error["reasonCode"] == "modelUnavailable" {
                        if let Open::New { wanted } = &self.spec.open {
                            out.unmaterialized_session = Some((self.session, wanted.clone()));
                        }
                    } else {
                        self.materialized();
                    }
                    self.waiting = None;
                    self.reject(Some(message), RejectReason::Refused, Some(detail), out);
                } else {
                    self.disconnect(DisconnectReason::ProtocolError, LOST, out);
                }
            }
            Request::Compact => {
                if self.turn.as_ref().is_none_or(|turn| turn.kind != stream::Kind::Compaction) && self.compaction.take().is_some() {
                    self.emit(out, AgentEvent::Compacting(false));
                    self.reject(None, RejectReason::Refused, Some(compaction_failure(error)), out);
                }
            }
            Request::Context => {
                self.jobs_unavailable(out);
                self.emit(out, AgentEvent::ContextUnavailable);
            }
            Request::StopWorker(_) => {
                self.reject(None, RejectReason::Refused, Some(WORKER), out);
                self.workers.soon();
            }
            _ if detail == AUTH => self.disconnect(DisconnectReason::PermissionDenied, AUTH, out),
            Request::Open if matches!(self.spec.open, Open::Resume(_)) && error["code"] == -32004 => self.disconnect(DisconnectReason::MissingHistory, HISTORY, out),
            _ => self.disconnect(DisconnectReason::ProtocolError, detail, out),
        }
    }

    fn required_deadline(&self) -> Option<Instant> {
        let replies = self.pending.values().filter(|(request, _)| !request.optional()).map(|(_, deadline)| *deadline);
        let next = self.waiting.as_ref().map(|waiting| waiting.deadline).into_iter().chain(self.compaction.as_ref().map(|(_, deadline)| *deadline));
        replies.chain(next.filter(|_| self.turn.is_none())).min()
    }

    fn text_frame(&mut self, line: &[u8], out: &mut Outbox) -> bool {
        const MARK: &[u8] = b"\"text_delta\"";
        if !self.ready || line.len() > 4096 || !line.windows(MARK.len()).any(|part| part == MARK) {
            return false;
        }
        let Ok(TextFrame { id: None, method: "session/event", params }) = serde_json::from_slice::<TextFrame>(line) else { return false };
        if params.r#type != "model.streaming" || params.payload.kind != "text_delta" || self.external.as_ref().is_none_or(|id| id.as_str() != params.session_id) {
            return false;
        }
        if self.advance(params.seq) && self.streaming(params.turn_id) {
            self.text_delta(&params.payload.delta, out);
        }
        true
    }

    fn receive(&mut self, frame: Frame, out: &mut Outbox) {
        if let Some(method) = frame.method {
            if !frame.id.is_null() {
                self.callback(frame.id, &method, &frame.params, out);
            } else {
                match method.as_str() {
                    "session/event" => self.event(&frame.params, out),
                    "state.updated" => self.state(&frame.params, out),
                    "startup/storageState" if frame.params["phase"] == "failed" => {
                        self.disconnect(DisconnectReason::ProtocolError, phrase!("ZCode storage could not start. Check the CLI profile and available disk space.", "Не удалось открыть хранилище ZCode. Проверьте профиль CLI и место на диске."), out)
                    }
                    "startup/storageState" | "process/resourceSample" | "computer-use/operation-event" => {}
                    _ => self.unread.unknown = self.unread.unknown.saturating_add(1),
                }
            }
        } else if let Some(id) = frame.id.as_u64() {
            let Some((request, _)) = self.pending.remove(&id) else {
                return;
            };
            match (frame.result, frame.error) {
                (Some(result), None) => self.response(request, &result, out),
                (None, Some(error)) => self.failed(request, &error, out),
                _ => self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out),
            }
        } else {
            self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        }
    }
}

impl Adapter for ZCode {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::ZCode, resume: crate::history::Resume::NewThread }
    }
    fn provider(&self) -> ProviderKind {
        ProviderKind::ZCode
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerSession
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: "zcode".into(), args: vec!["app-server".into(), "--stdio".into()], cwd: self.spec.cwd.path.to_string(), env: vec![] }
    }
    fn set_worker_run_floor(&mut self, id: SessionId, prior: u32) {
        if self.session == id {
            self.workers.floor = prior;
        }
    }
    fn set_probe_cwd(&mut self, cwd: &str) {
        if self.probe && self.serial == 0 {
            self.spec.cwd.path = cwd.into();
        }
    }
    fn started(&mut self, now: i64, out: &mut Outbox) {
        if self.serial == 0 && !self.closed {
            self.started_ms = now;
            self.call(Request::Capabilities, "runtime/capabilities", json!({}), out);
        }
    }
    fn attach(&mut self, id: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if self.probe && self.serial <= 1 && !self.closed {
            self.probe = false;
            self.spec = spec;
            self.session = id;
        } else if self.closed || self.session != id || self.spec != spec {
            out.emit(id, Scope::Foreground, AgentEvent::CommandRejected { message: None, reason: RejectReason::StaleConnection, detail: None });
        }
    }
    fn detach(&mut self, id: SessionId, out: &mut Outbox) {
        if self.session == id {
            self.disconnect(DisconnectReason::Requested, "", out);
        }
    }
    fn command(&mut self, now: i64, id: SessionId, command: AgentCommand, out: &mut Outbox) {
        let message = match &command {
            AgentCommand::Send { message, .. } | AgentCommand::Steer { message, .. } | AgentCommand::ConfirmedSlash { message, .. } => Some(message.clone()),
            _ => None,
        };
        if !self.ready || self.probe || self.closed || self.session != id {
            out.emit(id, Scope::Foreground, AgentEvent::CommandRejected { message, reason: RejectReason::StaleConnection, detail: None });
            return;
        }
        match command {
            AgentCommand::Send { message, text, attachments, settings } => self.send(now, message, &text, &attachments, settings, out),
            AgentCommand::Steer { turn, message, text, attachments } => self.steer(now, &turn, message, &text, &attachments, out),
            AgentCommand::Interrupt { turn } => self.interrupt(now, turn, out),
            AgentCommand::ResolveApproval { id, option, answers, note: None } => self.resolve(now, id, &option, answers, out),
            AgentCommand::Compact => self.compact(now, out),
            AgentCommand::StopWorkers { kind, confirmed } => self.stop_workers(kind, confirmed, out),
            _ => self.reject(message, RejectReason::Unsupported, None, out),
        }
    }
    fn discard(&mut self, line: &crate::Line) {
        if let Some(stop) = &line.stop {
            self.pending.retain(|_, (request, _)| !matches!(request, Request::StopWorker(run) if run == stop));
        }
        if self.waiting.as_ref().is_some_and(|waiting| line.message.as_ref() == Some(&waiting.key)) {
            self.waiting = None;
            self.pending.retain(|_, (request, _)| !matches!(request, Request::Send(_)));
        }
    }
    fn line(&mut self, _: i64, line: &[u8], out: &mut Outbox) {
        if self.closed || line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        if self.text_frame(line, out) {
            return;
        }
        if line.len() <= 32 << 20 {
            if let Ok(frame) = serde_json::from_slice::<Frame>(line) {
                self.receive(frame, out);
                return;
            }
        }
        self.unread.malformed = self.unread.malformed.saturating_add(1);
        self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
    }
    fn exited(&mut self, code: Option<i32>, stderr: &str, out: &mut Outbox) {
        let detail = if self.ready { LOST.to_owned() } else { crate::diagnostic::exit("ZCode", code, crate::diagnostic::stderr_cause(stderr)) };
        self.disconnect(DisconnectReason::ProcessExited, &detail, out);
    }
    fn refresh_context(&mut self, id: SessionId, out: &mut Outbox) -> bool {
        if self.session != id || self.closed || !self.ready || self.pending.values().any(|(r, _)| matches!(r, Request::Context)) {
            return false;
        }
        self.workers.stale = false;
        self.call(Request::Context, "session/read", json!({"sessionId":self.external,"messageLimit":1,"contentProfile":"index"}), out);
        true
    }
    fn refresh_models(&mut self, out: &mut Outbox) {
        if self.external.is_some() && !self.closed {
            out.account.push(AgentEvent::ModelsListed { models: self.models.iter().map(|m| m.info.clone()).collect() });
        }
    }
    fn refresh_account(&mut self, _: i64, _: &mut Outbox) {}
    fn is_idle(&self) -> bool {
        self.turn.is_none() && self.waiting.is_none() && self.compaction.is_none()
    }
    fn response_deadline(&self) -> Option<Instant> {
        let optional = self.pending.values().filter(|(request, _)| request.optional()).map(|(_, deadline)| *deadline);
        self.required_deadline().into_iter().chain(optional).chain(self.workers.refresh).chain(self.turn.as_ref().and_then(|turn| turn.terminal.as_ref().map(|(_, time)| *time))).min()
    }
    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        if self.turn.as_ref().and_then(|turn| turn.terminal.as_ref()).is_some_and(|(_, deadline)| now >= *deadline) {
            let background = self.turn.as_ref().is_some_and(|turn| turn.kind == stream::Kind::Background);
            self.settle(out);
            if background {
                self.refresh_context(self.session, out);
            }
        }
        let late: Vec<_> = self.pending.iter().filter(|(_, (request, deadline))| request.optional() && now >= *deadline).map(|(&id, _)| id).collect();
        for (request, _) in late.into_iter().filter_map(|id| self.pending.remove(&id)).collect::<Vec<_>>() {
            self.failed(request, &Value::Null, out);
        }
        if self.workers.refresh.is_some_and(|deadline| now >= deadline) {
            self.workers.refresh = None;
            self.refresh_context(self.session, out);
        }
        if self.turn.is_none() && self.waiting.as_ref().is_some_and(|waiting| waiting.queued && waiting.held && now >= waiting.deadline) {
            let message = self.waiting.take().map(|waiting| waiting.key);
            self.reject(message, RejectReason::Busy, Some(HELD), out);
        }
        if self.required_deadline().is_some_and(|deadline| now >= deadline) {
            self.disconnect(DisconnectReason::ProtocolError, if self.ready { LOST } else { PROTOCOL }, out);
        }
    }
    fn unread(&self) -> Unread {
        self.unread
    }
}
