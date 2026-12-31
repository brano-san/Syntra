use super::*;
use crate::diagnostic;
use syntra_core::phrase;
use serde::{Deserialize, Serialize};
use serde::de::{value::MapAccessDeserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;

const SETTINGS_REJECTED: &str = phrase!("Codex did not confirm the requested settings. Check the model, reasoning effort and permissions before resending.", "Codex не подтвердил настройки. Перед повторной отправкой проверьте модель, уровень усилия и разрешения.");

pub(super) fn cyber_warning(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if !has(&["cybersecurity", "cyber security", "cyber_security", "cyber risk", "cyber_risk", "cyberrisk"]) || !has(&["flagged", "risk", "restricted", "safety", "blocked", "policy"]) {
        return None;
    }
    Some(syntra_core::failure::CYBER_WARNING)
}

fn safe_word(word: &str) -> bool {
    if matches!(word.trim_end_matches(['.', ',', ')']), "https://chatgpt.com/cyber" | "https://help.openai.com" | "https://help.openai.com/") {
        return true;
    }
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    word.len() <= 72 && (!word.is_ascii() || word.len() <= 32) && digits <= 6 && (digits == 0 || word.len() <= 12 || !word.bytes().any(|c| c.is_ascii_alphabetic())) && word.chars().all(|ch| ch.is_alphanumeric() || ".,?!()'’-:;".contains(ch))
}

pub(super) fn safe_message(text: &str) -> Option<String> {
    let text = text.trim();
    if !(6..=1024).contains(&text.len()) || crate::credential(text) || !text.contains(' ') || text.contains(|ch: char| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')) {
        return None;
    }
    let lower = text.to_lowercase();
    let sensitive = [
        "otp",
        "passcode",
        "verification code",
        "security code",
        "single use",
        "one time",
        "one-time",
        "2fa",
        "mfa",
        "pin:",
        "cookie",
        "код подтвержден",
        "код безопасност",
        "код входа",
        "одноразов",
        "пароль",
        "секрет",
        "токен",
        "ключ доступа",
        "private",
        "secret",
        "token",
        "bearer",
        "key:",
        "key ",
        "password",
        "basic ",
        "eyj",
        "sk-",
        "ghp-",
        "gho-",
        "auth",
        "api key",
        "apikey",
        "credential",
        "passwd",
        "passphrase",
        "session id",
        "signed",
        "header",
        "signature",
        "pin code",
        "access key",
    ];
    if sensitive.iter().any(|s| lower.contains(s)) || !text.split_whitespace().all(safe_word) {
        return None;
    }
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub(super) fn cyber_details<'a>(messages: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut details = Vec::new();
    for message in messages.into_iter().flatten() {
        let message = match message.trim() {
            link @ ("https://help.openai.com" | "https://help.openai.com/" | "https://chatgpt.com/cyber") => link.to_owned(),
            text => match safe_message(text) {
                Some(message) => message,
                None => continue,
            },
        };
        if !details.contains(&message) {
            details.push(message);
        }
    }
    (!details.is_empty()).then(|| details.join("\n"))
}

pub(super) fn cause(error: &Value, redacted: bool) -> Option<Cow<'static, str>> {
    if redacted {
        return None;
    }
    let info = error.get("codexErrorInfo").unwrap_or(&error["data"]["codexErrorInfo"]);
    let tag = info.as_str().or_else(|| info.as_object()?.keys().next().map(String::as_str));
    let messages = [error.as_str(), string(error, "message"), string(error, "additionalDetails"), string(&error["data"], "message"), string(error, "details"), string(error, "summary")];
    if tag.into_iter().chain(messages.into_iter().flatten()).any(|s| cyber_warning(s).is_some()) {
        let mut reason = syntra_core::failure::CYBER_BLOCKED.to_owned();
        if let Some(status @ 400..=599) = info.as_object().and_then(|object| object.values().next()).and_then(|v| v["httpStatusCode"].as_u64()) {
            reason.push_str(&format!("\nHTTP {status}"));
        }
        if let Some(detail) = cyber_details(messages) {
            reason.push('\n');
            reason.push_str(&detail);
        }
        return Some(reason.into());
    }
    let specific = [tag, string(error, "code"), string(error, "message"), string(error, "additionalDetails"), string(&error["data"], "code")]
        .into_iter()
        .flatten()
        .find(|text| matches!(syntra_core::failure::FailureKind::classify(text), syntra_core::failure::FailureKind::Quota | syntra_core::failure::FailureKind::Billing | syntra_core::failure::FailureKind::Region))
        .and_then(diagnostic::cause);
    let message = || string(error, "message").and_then(diagnostic::cause);
    if let Some((tag, value)) = info.as_object().and_then(|object| object.iter().next()) {
        if let Some(status @ 400..=599) = value["httpStatusCode"].as_u64() {
            let reason = specific
                .or_else(message)
                .map(Cow::Borrowed)
                .or_else(|| messages.into_iter().flatten().find_map(safe_message).map(Cow::Owned))
                .or_else(|| diagnostic::http(status).or_else(|| diagnostic::cause(tag)).map(Cow::Borrowed))
                .unwrap_or(Cow::Borrowed(phrase!("The provider rejected the request. Check the CLI and account settings.", "Провайдер отклонил запрос. Проверьте настройки CLI и аккаунта.")));
            return Some(format!("HTTP {status}. {reason}").into());
        }
        if let Some(reason) = specific.or_else(|| diagnostic::cause(tag)) {
            return Some(reason.into());
        }
    }
    specific.or_else(|| info.as_str().and_then(diagnostic::cause)).or_else(message).map(Cow::Borrowed).or_else(|| messages.into_iter().flatten().find_map(safe_message).map(Cow::Owned))
}

#[derive(Clone, Debug, Deserialize, Serialize, Hash, PartialEq, Eq)]
#[serde(untagged)]
pub(super) enum RpcId {
    Int(i64),
    Unsigned(u64),
    Str(String),
}

#[derive(Deserialize)]
struct Text<'a>(#[serde(borrow)] Cow<'a, str>);

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params<'a> {
    #[serde(borrow)]
    thread_id: Option<Text<'a>>,
    #[serde(borrow)]
    turn_id: Option<Text<'a>>,
    #[serde(borrow)]
    item_id: Option<Text<'a>>,
    #[serde(borrow)]
    delta: Option<Text<'a>>,
    #[serde(flatten)]
    other: serde_json::Map<String, Value>,
}

impl Params<'_> {
    fn value(self) -> Value {
        let mut map = self.other;
        for (name, value) in [("threadId", self.thread_id), ("turnId", self.turn_id), ("itemId", self.item_id), ("delta", self.delta)] {
            if let Some(Text(text)) = value {
                map.insert(name.into(), Value::String(text.into_owned()));
            }
        }
        Value::Object(map)
    }
}

fn parameters<'de: 'a, 'a, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Params<'a>, D::Error> {
    struct Parameters;

    impl<'de> Visitor<'de> for Parameters {
        type Value = Params<'de>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("JSON-RPC parameters")
        }

        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            Params::deserialize(MapAccessDeserializer::new(map))
        }

        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(Params::default())
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(Params::default())
        }
    }

    deserializer.deserialize_any(Parameters)
}

#[derive(Deserialize)]
struct Envelope<'a> {
    id: Option<RpcId>,
    #[serde(default, borrow)]
    method: Cow<'a, str>,
    #[serde(default, borrow, deserialize_with = "parameters")]
    params: Params<'a>,
    result: Option<Value>,
    error: Option<Value>,
}

pub(super) enum Pending {
    Initialize,
    Models(Vec<ModelInfo>, u16),
    Account,
    Limits(i64),
    Open(SessionId),
    CheckFork(SessionId, NativeId, Box<Value>),
    Slash(slash::Query),
    Skills(SessionId),
    Detached(SessionId),
    Unsubscribe(SessionId),
    Latest(SessionId, NativeId),
    Child(child::Read),
    ChildStop(SessionId, WorkerRun, NativeId),
    Configure(SessionId, Box<AgentCommand>),
    Start(SessionId, NativeId),
    LateStart(SessionId, NativeId),
    FormerStart(NativeId),
    Steer(SessionId, NativeId, NativeId),
    Interrupt(SessionId, NativeId),
    Probe(SessionId, NativeId, NativeId),
    Compact(SessionId),
    List(SessionId, NativeId),
    Stop(SessionId, NativeId, NativeId, u32),
}

impl Pending {
    pub(super) fn session(&self) -> Option<SessionId> {
        match self {
            Self::Slash(q) => Some(q.session),
            Self::Child(read) => Some(read.session),
            Self::Skills(id) => Some(*id),
            Self::ChildStop(id, ..)
            | Self::Configure(id, _)
            | Self::Open(id)
            | Self::CheckFork(id, ..)
            | Self::Unsubscribe(id)
            | Self::Latest(id, _)
            | Self::Start(id, ..)
            | Self::LateStart(id, ..)
            | Self::Steer(id, ..)
            | Self::Probe(id, ..)
            | Self::Interrupt(id, _)
            | Self::Compact(id)
            | Self::List(id, _)
            | Self::Stop(id, ..) => Some(*id),
            Self::Initialize | Self::Account | Self::Limits(_) | Self::Models(..) | Self::Detached(_) | Self::FormerStart(_) => None,
        }
    }
}

impl Pending {
    pub(super) fn child(&self) -> Option<&Arc<str>> {
        match self {
            Self::Child(read) => Some(read.thread()),
            Self::ChildStop(_, worker, _) => Some(&worker.id.0),
            Self::List(_, thread) | Self::Stop(_, thread, ..) => Some(&thread.0),
            _ => None,
        }
    }
}

pub(super) fn encode(v: &Value) -> Vec<u8> {
    let mut bytes = v.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

pub(super) fn rpc_error(out: &mut Outbox, owner: Option<SessionId>, id: RpcId, code: i32) {
    let message = match code {
        -32601 => "Method not found",
        -32602 => "Invalid params",
        _ => "Request unavailable",
    };
    let bytes = encode(&json!({"id":id,"error":{"code":code,"message":message}}));
    if let Some(session) = owner {
        out.write_urgent(session, None, bytes)
    } else {
        out.write(None, bytes)
    }
}

impl CodexAdapter {
    pub(super) fn call(&mut self, p: Pending, method: &str, params: Value, out: &mut Outbox) {
        if self.pending.len() >= MAX_PENDING {
            self.failed(p, &Value::Null, out);
            return;
        }
        self.next_id += 1;
        let mut envelope = json!({"id":self.next_id,"method":method});
        envelope["params"] = params;
        let bytes = encode(&envelope);
        match &p {
            Pending::Start(s, m) => out.write_message(*s, m.clone(), None, bytes),
            Pending::Steer(s, m, t) => out.write_message(*s, m.clone(), Some(t.clone()), bytes),
            Pending::Interrupt(s, t) => out.write_urgent(*s, Some(t.clone()), bytes),
            Pending::ChildStop(s, worker, turn) => {
                out.write_scoped(*s, Scope::Worker(worker.id.clone()), Some(turn.clone()), None, bytes);
                if let Some(line) = out.lines.last_mut() {
                    line.stop = Some(worker.clone());
                }
            }
            Pending::Stop(s, _, id, run) => out.write_stop(*s, WorkerRun { id: id.clone(), run: *run }, bytes),
            _ => out.write(p.session(), bytes),
        }
        if let Some(line) = out.lines.last_mut() {
            line.rpc = Some(self.next_id);
        }
        self.pending.insert(self.next_id, p);
    }

    fn malformed(&mut self, out: &mut Outbox) {
        self.diagnostics.malformed += 1;
        if !self.warned_invalid_response {
            self.warned_invalid_response = true;
            self.broadcast(
                notice(Severity::Warning, phrase!("Syntra could not read a Codex response. If this repeats, update the Codex CLI and reconnect.", "Syntra не смогла прочитать ответ Codex. Если ошибка повторится, обновите CLI Codex и подключитесь заново.")),
                out,
            );
        }
    }

    pub(super) fn receive(&mut self, now: i64, line: &[u8], out: &mut Outbox) {
        let Ok(Envelope { id, method, params, result, error }) = serde_json::from_slice(line) else {
            #[derive(Deserialize)]
            struct Header {
                id: RpcId,
                method: String,
            }
            if let Ok(Header { id, method }) = serde_json::from_slice(line) {
                let code = if super::approvals::supported(&method) {
                    -32602
                } else {
                    self.diagnostics.unknown += 1;
                    -32601
                };
                self.approvals.reject(out, None, id, code);
            }
            self.malformed(out);
            return;
        };
        if method.is_empty() {
            if let Some(RpcId::Str(key)) = &id {
                if sample::reply(key, result.as_ref().filter(|_| error.is_none()), out) {
                    return;
                }
            }
            let Some(RpcId::Int(id)) = id else {
                self.malformed(out);
                return;
            };
            if result.is_some() == error.is_some() || result.as_ref().or(error.as_ref()).is_none_or(|value| !value.is_object()) {
                self.malformed(out);
                return;
            }
            let Some(p) = self.pending.remove(&id) else { return };
            let account = matches!(p, Pending::Account | Pending::Limits(_));
            if let Some(error) = error {
                self.failed(p, &error, out)
            } else if let Some(result) = result {
                self.reply(now, p, result, out)
            }
            if account {
                self.account_followup(now, out);
            }
            return;
        }
        if params.thread_id.as_ref().and_then(|thread| self.streams.get(thread.0.as_ref())).is_some_and(|s| s.agent.is_some() && s.child_owner != self.owner_epoch) {
            self.diagnostics.dropped += 1;
            if let Some(id) = id {
                self.approvals.reject(out, None, id, -32000);
            }
            return;
        }
        if let Some(id) = id {
            self.request(now, id, &method, params.value(), line.len(), out);
            return;
        }
        if method == "thread/sample/textDelta" {
            if let Some(key) = params.other.get("requestId").and_then(Value::as_str) {
                sample::delta(key, params.delta.as_ref().map(|d| d.0.as_ref()), out);
            }
            return;
        }
        if let (Some(Text(thread)), Some(Text(turn)), Some(Text(item)), Some(Text(delta))) = (&params.thread_id, &params.turn_id, &params.item_id, &params.delta) {
            match method.as_ref() {
                "item/agentMessage/delta" | "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" | "item/reasoning/summaryTextDelta" => {
                    if self.streams.get(thread.as_ref()).is_some_and(|s| s.unknown_turn) {
                        self.begin(now, thread, turn, TurnOrigin::Unknown, out);
                    }
                    if let Some(stream) = self.streams.get_mut(thread.as_ref()) {
                        stream.delta(&method, turn, item, delta, out);
                        return;
                    }
                }
                "item/reasoning/textDelta" | "item/plan/delta" => return,
                _ => {
                    self.diagnostics.unknown += 1;
                    return;
                }
            }
        }
        match method.as_ref() {
            "account/updated" | "account/rateLimits/updated" => self.account_update(now, &method, params.value(), out),
            "skills/changed" => {
                for session in self.sessions.keys().copied().collect::<Vec<_>>() {
                    self.list_skills(session, true, out);
                }
            }
            name if IGNORED_NOTIFICATIONS.contains(&name) => {}
            _ => self.notification(now, &method, params.value(), line.len(), out),
        }
    }

    fn reply(&mut self, now: i64, p: Pending, result: Value, out: &mut Outbox) {
        match p {
            Pending::Initialize => {
                self.phase = Phase::Ready;
                let version = string(&result, "userAgent").and_then(|s| s.split_ascii_whitespace().next()).and_then(|s| s.split_once('/')).map(|(_, version)| version);
                out.version = version.filter(|s| syntra_core::maintenance::version(s).is_some()).map(str::to_owned);
                self.supports_177 = version.and_then(|v| v.strip_prefix("0.177.")).and_then(|patch| patch.parse::<u32>().ok()).is_some_and(|patch| patch >= 4);
                self.supports_steer = version.is_some_and(|v| {
                    let mut parts = v.split('.');
                    let mut number = || parts.next()?.parse::<u32>().ok();
                    matches!((number(),number(),number()),(Some(major),Some(minor),Some(_)) if major>0 || minor>=99) && parts.next().is_none()
                });
                out.write(None, encode(&json!({"method":"initialized"})));
                self.call(Pending::Models(Vec::new(), 0), "model/list", json!({}), out);
                self.read_account(now, out);
                for id in self.sessions.keys().copied().collect::<Vec<_>>() {
                    self.open(id, out);
                }
            }
            Pending::Models(models, page) => self.models(models, page, &result, out),
            Pending::Account => self.account_read(now, &result, out),
            Pending::Limits(asked) => self.limits(asked, &result, out),
            Pending::Slash(q) => q.finish(self, &result, out),
            Pending::Skills(session) => self.skills_reply(session, &result, out),
            Pending::Open(id) => self.check_open(now, id, result, out),
            Pending::CheckFork(id, expected, opened) => {
                if matches!(array(&result,"data"), [turn] if string(turn,"id")==Some(expected.as_str()) && turn["status"]=="completed") {
                    self.opened(now, id, &opened, out);
                } else {
                    self.reject_fork(id, &opened, out);
                }
            }
            Pending::Detached(id) => {
                if let Some(thread) = string(&result["thread"], "id").filter(|id| !self.streams.contains_key(*id)) {
                    self.unsubscribe(id, thread, out);
                }
            }
            Pending::Child(read) => self.child_reply(now, read, &result, out),
            Pending::ChildStop(..) => {}
            Pending::Latest(_, thread) => {
                if self.streams.get(&thread.0).is_some_and(|s| s.unknown_turn) {
                    if let Some(turn) = array(&result, "data").first().filter(|v| v["status"] == "inProgress").and_then(|v| string(v, "id")) {
                        self.resume_turn(now, thread.as_str(), turn, out);
                    }
                }
            }
            Pending::Configure(session, command) => {
                let Some(thread) = self.sessions.get(&session).and_then(|s| s.thread.clone()) else { return };
                let Some(stream) = self.streams.get_mut(&thread.0) else { return };
                let valid = stream.preparing.take().is_some();
                if !valid || !result.is_object() {
                    reject(out, session, message_key(&command), RejectReason::Refused, Some(SETTINGS_REJECTED.into()));
                    return;
                }
                if let AgentCommand::Send { settings, .. } = &*command {
                    stream.settings = settings.clone();
                    stream.route.emit(out, AgentEvent::SettingsApplied(settings.clone()));
                }
                self.dispatch(session, thread, *command, out);
            }
            Pending::Start(session, message) => {
                let Some(thread) = self.sessions.get(&session).and_then(|s| s.thread.clone()) else { return };
                let Some(turn) = string(&result["turn"], "id").filter(|s| !s.is_empty()) else {
                    self.malformed(out);
                    self.disconnect(
                        session,
                        DisconnectReason::ProtocolError,
                        phrase!("Codex returned no turn ID. Reconnect and check the history before resending.", "Codex не вернул идентификатор хода. Подключитесь заново и проверьте историю перед повторной отправкой.").into(),
                        out,
                    );
                    return;
                };
                let Some(stream) = self.streams.get_mut(&thread.0) else { return };
                stream.named_by_reply(turn);
                let completed = stream.starting.take().filter(|s| s.message == message && stream.active.is_none()).and_then(|mut s| s.completions.remove(turn));
                out.emit(session, Scope::Foreground, AgentEvent::SettingsApplied(stream.settings.clone()));
                if let Some((outcome, limit)) = completed {
                    let turn = NativeId::from(turn);
                    stream.failed = matches!(outcome, TurnOutcome::Failed { .. }).then(|| turn.clone());
                    stream.reported = match &outcome {
                        TurnOutcome::Failed { message } => Some(message.clone()),
                        _ => None,
                    };
                    let quota = stream.child_owner == self.owner_epoch && matches!(&outcome, TurnOutcome::Failed { message } if super::account::exhausted(message));
                    stream.route.emit(out, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message } });
                    if let Some(limit) = limit {
                        stream.route.emit(out, AgentEvent::UsageLimit(limit));
                    }
                    stream.route.emit(out, AgentEvent::TurnEnded { turn, outcome });
                    if quota {
                        self.quota_exhausted(out);
                    }
                    self.list_terminals(thread.as_str(), out);
                } else if stream.active.is_some() || stream.over(turn) {
                    if stream.active.as_ref().map(NativeId::as_str) == Some(turn) {
                        out.emit(session, Scope::Foreground, AgentEvent::UserTurnConfirmed { turn: turn.into(), message: message.clone() });
                    }
                    out.emit(session, Scope::Foreground, AgentEvent::MessageAccepted { key: message });
                } else {
                    self.begin(now, thread.as_str(), turn, TurnOrigin::User { message }, out);
                }
            }
            Pending::LateStart(session, message) => self.late_reply(now, session, message, &result, out),
            Pending::FormerStart(thread) => self.former_reply(&thread, &result),
            Pending::List(_, thread) => self.terminal_page(now, thread, &result, out),
            Pending::Stop(_, thread, process, run) => self.stopped(now, thread, process, run, result["terminated"] == true, out),
            Pending::Steer(session, key, turn) => {
                if string(&result, "turnId") == Some(turn.as_str()) {
                    out.emit(session, Scope::Foreground, AgentEvent::MessageAccepted { key });
                } else {
                    self.disconnect(
                        session,
                        DisconnectReason::ProtocolError,
                        phrase!("Codex did not confirm which turn received the follow-up. Check the history before resending.", "Codex не подтвердил, в какой ход попало уточнение. Проверьте историю перед повторной отправкой.").into(),
                        out,
                    );
                }
            }
            Pending::Probe(session, thread, turn) => {
                if self.streams.get(&thread.0).is_some_and(|s| s.route.session == session && s.active.as_ref() == Some(&turn)) {
                    if let Some(terminal) = array(&result, "data").iter().find(|t| string(t, "id") == Some(turn.as_str()) && matches!(string(t, "status"), Some("completed" | "failed" | "interrupted"))) {
                        self.end(now, thread.as_str(), terminal, out);
                    }
                }
            }
            Pending::Interrupt(..) | Pending::Compact(_) | Pending::Unsubscribe(_) => {}
        }
    }

    fn failed(&mut self, p: Pending, error: &Value, out: &mut Outbox) {
        let message = string(error, "message").unwrap_or_default();
        let unavailable = error["code"] == -32601 || message.contains("experimentalApi") || message.contains("Method not found");
        let cause = if error.is_null() {
            Some(Cow::Borrowed(phrase!("Too many requests are pending in Codex. Wait for one to finish and retry.", "В Codex слишком много незавершённых запросов. Дождитесь завершения одного из них и повторите попытку.")))
        } else if unavailable {
            Some(Cow::Borrowed(phrase!("This Codex CLI does not support the request. Update Codex and reconnect.", "Эта версия CLI Codex не поддерживает запрос. Обновите Codex и подключитесь заново.")))
        } else {
            cause(error, self.approvals.secret_sent)
        };
        let detail = |fallback: &str| {
            let reason = cause.as_deref().unwrap_or(fallback);
            match error["code"].as_i64() {
                Some(code @ -32768..=-32000) => format!("{reason} (RPC {code})"),
                _ => reason.to_owned(),
            }
        };
        let steering = matches!(p, Pending::Steer(..));
        match p {
            Pending::Initialize => {
                let detail = detail(phrase!("Codex rejected the connection. Check the CLI version and configuration.", "Codex отклонил подключение. Проверьте версию и настройки CLI."));
                if self.sessions.is_empty() {
                    out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail: detail.clone(), resumable: false });
                }
                self.close(DisconnectReason::ProtocolError, detail, out);
            }
            Pending::Slash(q) => q.finish(self, &Value::Null, out),
            Pending::Skills(session) => self.skills_reply(session, &Value::Null, out),
            Pending::CheckFork(id, _, opened) => self.reject_fork(id, &opened, out),
            Pending::Open(s) => {
                let open = self.sessions.get(&s).map(|s| &s.spec.open);
                let reason = match open {
                    Some(Open::Resume(expected)) => resume_error(message, expected),
                    _ => DisconnectReason::ProtocolError,
                };
                let fallback = match reason {
                    DisconnectReason::PermissionDenied => phrase!("Cannot read this session. Check file permissions.", "Нет доступа к истории. Проверьте права на чтение."),
                    DisconnectReason::ProcessExited => phrase!("Lost connection to Codex while opening the session. Check the network and retry.", "При открытии сессии потеряна связь с Codex. Проверьте сеть и повторите попытку."),
                    DisconnectReason::ProtocolError => match open {
                        Some(Open::Resume(_)) => phrase!("Codex could not resume this chat. Check that the CLI can read its history.", "Codex не смог продолжить чат. Проверьте, доступна ли история для чтения в CLI."),
                        Some(Open::Fork { .. }) => phrase!("Codex could not branch this chat. Check the original chat’s history.", "Codex не смог создать ветку. Проверьте историю исходного чата."),
                        _ => phrase!("Codex could not start a chat. Check the project folder and CLI configuration.", "Codex не смог создать чат. Проверьте папку проекта и настройки CLI."),
                    },
                    _ => "",
                };
                let detail = if reason == DisconnectReason::ProtocolError { detail(fallback) } else { fallback.into() };
                self.disconnect(s, reason, detail, out);
            }
            Pending::Account | Pending::Limits(_) => self.account_error(p, error, out),
            Pending::Models(..) => {
                self.models.clear();
                out.account.push(AgentEvent::ModelsListed { models: Vec::new() });
                self.broadcast(notice(Severity::Warning, detail(phrase!("Codex could not load the model list. Check your sign-in and refresh the list.", "Codex не смог загрузить список моделей. Проверьте вход в аккаунт и обновите список."))), out);
                self.models_ready(out);
            }
            Pending::Configure(s, command) => {
                if let Some(stream) = self.sessions.get(&s).and_then(|s| s.thread.as_ref()).and_then(|id| self.streams.get_mut(&id.0)) {
                    if let Some(requested) = stream.preparing.take() {
                        stream.route.emit(out, AgentEvent::TuningRejected { requested, accepted: stream.settings.clone() });
                    }
                }
                reject(out, s, message_key(&command), RejectReason::Refused, Some(detail(SETTINGS_REJECTED)));
            }
            Pending::Probe(..) => {}
            Pending::Compact(s) => {
                out.emit(s, Scope::Foreground, AgentEvent::Compacting(false));
                if let Some(stream) = self.sessions.get(&s).and_then(|s| s.thread.as_ref()).and_then(|id| self.streams.get_mut(&id.0)) {
                    stream.compacting = false;
                    stream.manual_compaction = false;
                }
                reject(out, s, None, RejectReason::Refused, Some(detail(phrase!("Codex could not compact the history. Wait for the turn to finish and retry.", "Codex не смог сжать историю. Дождитесь завершения хода и повторите попытку."))));
            }
            Pending::Start(s, message) | Pending::Steer(s, message, _) => {
                if let Some(stream) = self.sessions.get(&s).and_then(|s| s.thread.as_ref()).and_then(|id| self.streams.get_mut(&id.0)) {
                    if stream.starting.as_ref().is_some_and(|start| start.message == message) {
                        stream.starting = None;
                    }
                    stream.messages.retain(|m| m != &message);
                    if stream.child_owner == self.owner_epoch && cause.as_deref().is_some_and(super::account::exhausted) {
                        self.quota_exhausted(out);
                    }
                }
                let fallback = if steering {
                    phrase!("Codex rejected the follow-up. Check whether the turn has finished and send a new message if needed.", "Codex отклонил уточнение. Проверьте, завершился ли ход, и при необходимости отправьте новое сообщение.")
                } else {
                    phrase!("Codex rejected the message. Check the selected model and attachments, then retry.", "Codex отклонил сообщение. Проверьте выбранную модель и вложения, затем повторите отправку.")
                };
                reject(out, s, Some(message), RejectReason::Refused, Some(detail(fallback)));
            }
            Pending::Child(read) => read.report(if unavailable { WorkerHistory::Unavailable } else { WorkerHistory::Failed }, out),
            Pending::ChildStop(s, worker, _) => {
                out.emit(s, Scope::Worker(worker.id), notice(Severity::Warning, detail(phrase!("Codex did not confirm the agent stopped. Check the list of running agents.", "Codex не подтвердил остановку агента. Проверьте список работающих агентов."))))
            }
            Pending::List(s, thread) | Pending::Stop(s, thread, _, _) => {
                self.terminal_error(&thread, unavailable, out);
                out.emit(s, Scope::Foreground, notice(Severity::Warning, detail(phrase!("Codex could not confirm the terminal state. Refresh the list of running terminals.", "Codex не подтвердил состояние терминалов. Обновите список запущенных терминалов."))));
            }
            Pending::Latest(s, _) => reject(out, s, None, RejectReason::Refused, Some(detail(phrase!("Codex could not find the active turn. Reconnect to refresh the chat.", "Codex не нашёл активный ход. Подключитесь заново, чтобы обновить чат.")))),
            Pending::Interrupt(s, turn) => out.emit(
                s,
                Scope::Foreground,
                AgentEvent::InterruptRejected {
                    turn, detail: detail(phrase!("Codex did not confirm the stop request. Check whether the turn is still running.", "Codex не подтвердил остановку. Проверьте, продолжается ли ход."))
                },
            ),
            Pending::Detached(_) | Pending::Unsubscribe(_) | Pending::LateStart(..) | Pending::FormerStart(_) => {}
        }
    }
}

fn resume_error(message: &str, expected: &NativeId) -> DisconnectReason {
    let lower = message.to_ascii_lowercase();
    if lower.contains("permission denied") || lower.contains("access is denied") || lower.contains("forbidden") {
        DisconnectReason::PermissionDenied
    } else if lower.contains("unauthorized") || lower.contains("not signed in") || lower.contains("authentication required") {
        DisconnectReason::SignedOut
    } else if lower.contains("wrong account") || lower.contains("different account") {
        DisconnectReason::AccountMismatch
    } else if lower.contains("connection") || lower.contains("network") || lower.contains("timed out") {
        DisconnectReason::ProcessExited
    } else if message.trim().strip_prefix("no rollout found for thread id ").is_some_and(|id| id.trim() == expected.as_str()) {
        DisconnectReason::MissingHistory
    } else {
        DisconnectReason::ProtocolError
    }
}
