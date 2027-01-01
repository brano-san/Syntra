use crate::{Adapter, LaunchPlan, Outbox, Sharing};
use syntra_core::phrase;
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod wire;
mod control;
mod approval;
pub(crate) mod tools;
mod workers;
mod quota;
#[cfg(test)]
mod tests;

const LIMIT: usize = 4096;
const DELIVERY_WAIT: Duration = Duration::from_secs(120);
const AGENT_WAIT: Duration = Duration::from_secs(3);
const SLASH_EXPIRED: &str = phrase!("Command unavailable in this Claude session", "Команда недоступна в этой сессии Claude");
const UNEXPECTED_FULL: &str = phrase!("Claude Code enabled full access without approval", "Claude Code включил полный доступ без подтверждения");
const FIELD_BYTES: usize = 256 << 10;
const TRUNCATED: &str = concat!("\n[", phrase!("truncated", "обрезано"), "]");

fn capped(s: &str, limit: usize) -> String {
    if s.len() <= limit {
        return s.to_owned();
    }
    let cut = s.floor_char_boundary(limit - TRUNCATED.len());
    format!("{}{TRUNCATED}", &s[..cut])
}

fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub fn init_account_tag(data: &Value) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let account = &data["account"];
    let identifier = |value: &Value| value.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 512 && !s.contains(char::is_control));
    let owner = [&account["accountId"], &account["account_id"], &account["id"], &data["account_id"], &account["email"]].into_iter().find(|v| identifier(v))?;
    let organization = [&data["stored_login_organization_uuid"], &account["organizationUuid"], &account["organization_uuid"], &account["organization"]["uuid"]].into_iter().find(|v| identifier(v));
    let mut tag = DefaultHasher::new();
    owner.as_str()?.hash(&mut tag);
    organization.and_then(Value::as_str).hash(&mut tag);
    Some(tag.finish())
}

fn encode(value: Value) -> Vec<u8> {
    let mut bytes = value.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

fn mode(p: PermissionMode) -> &'static str {
    match p {
        PermissionMode::Ask | PermissionMode::Auto => "default",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Plan | PermissionMode::ReadOnly => "plan",
        PermissionMode::Full => "bypassPermissions",
    }
}

fn permission(s: &str) -> Option<PermissionMode> {
    match s {
        "default" | "manual" => Some(PermissionMode::Ask),
        "acceptEdits" => Some(PermissionMode::AcceptEdits),
        "plan" => Some(PermissionMode::Plan),
        "bypassPermissions" => Some(PermissionMode::Full),
        _ => None,
    }
}

struct Pending {
    key: NativeId,
    text: Arc<str>,
    settings: ProviderSettings,
    slash: bool,
}

struct Sent {
    key: NativeId,
    uuid: NativeId,
    written: bool,
}

struct LatePrompt {
    key: NativeId,
    uuid: NativeId,
    replayed: bool,
}

enum DeliveryWait {
    FirstResponse(Instant),
    NextTurn(Instant),
}

enum Control {
    Init,
    Model(Option<String>),
    Effort(Option<String>),
    Mode(PermissionMode),
    LiveMode(PermissionMode, u64),
    Usage(i64),
    Remote(u64, bool),
    Interrupt(NativeId),
    Probe,
    Context,
    Stop(WorkerRun),
}

#[derive(Default)]
struct Stream {
    warnings: crate::diagnostic::warnings::Recent,
    retrying: bool,
    assistant_error: Option<&'static str>,
    exhausted: bool,
    blocked_window: Option<UsageLimit>,
    turn: Option<NativeId>,
    model: Option<String>,
    assistant_tokens: Option<u64>,
    compacted: bool,
    messages: HashMap<NativeId, wire::Message>,
    snapshots: VecDeque<NativeId>,
    assistant_blocks: HashMap<NativeId, Vec<NativeId>>,
    tracked_blocks: usize,
    current: Option<NativeId>,
    tasks: Vec<(String, PlanStep)>,
}

pub struct ClaudeAdapter {
    asks_only: bool,
    connection: ConnectionId,
    session: SessionId,
    spec: SessionSpec,
    external: NativeId,
    applied: ProviderSettings,
    default_efforts: HashMap<String, String>,
    mode_unconfirmed: bool,
    mode_deadline: Option<(Instant, String)>,
    initialized: bool,
    started: bool,
    prompt_suggestions: bool,
    suggestion_turn: Option<NativeId>,
    closed: bool,
    signed_out: bool,
    no_login_source: bool,
    metered_api: bool,
    renewable: bool,
    secret_sent: bool,
    result_index: Option<u64>,
    echoes_prompt_ids: bool,
    user_turn_ended: bool,
    account: Option<String>,
    account_tag: Option<u64>,
    plan: Option<String>,
    quota_read: bool,
    remote_available: bool,
    remote_enabled: bool,
    requests: HashMap<String, Control>,
    serial: u64,
    pending: Option<Pending>,
    sent: Option<Sent>,
    late_prompts: VecDeque<LatePrompt>,
    delivery_wait: Option<DeliveryWait>,
    live_input: Option<(NativeId, NativeId)>,
    input_deadline: Option<Instant>,
    context_deadline: Option<(Instant, bool)>,
    result_deadline: Option<Instant>,
    commands: Vec<String>,
    catalogue_revision: Option<u64>,
    check_window: bool,
    slash_messages: VecDeque<NativeId>,
    compacting: bool,
    interrupt: Option<NativeId>,
    turn_count: u64,
    notification: Option<NativeId>,
    parent: wire::Parent,
    streams: HashMap<Scope, Stream>,
    approvals: approval::Approvals,
    workers: workers::Registry,
    calls: HashMap<NativeId, tools::Call>,
    late: VecDeque<NativeId>,
    recent: VecDeque<NativeId>,
    uuids: HashSet<NativeId>,
    malformed: u64,
    unknown: u64,
}

impl ClaudeAdapter {
    pub fn account_only(connection: ConnectionId, session: SessionId, mut spec: SessionSpec) -> Self {
        spec.settings = ProviderSettings::default();
        Self { asks_only: true, ..Self::new(connection, session, spec) }
    }

    pub fn new(connection: ConnectionId, session: SessionId, spec: SessionSpec) -> Self {
        let external = match &spec.open {
            Open::New { wanted } | Open::Resume(wanted) => wanted.clone(),
            Open::Fork { .. } => {
                let a = connection.0;
                let b = session.0;
                format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", a >> 32, (a >> 16) & 65535, a & 4095, ((a >> 12) & 15) << 8 | ((b >> 48) & 255), b & 0xffffffffffff).into()
            }
        };
        let mut applied = spec.settings.clone();
        applied.fast = false;
        if applied.permissions == PermissionMode::ReadOnly {
            applied.permissions = PermissionMode::Plan;
        }
        Self {
            asks_only: false,
            connection,
            session,
            spec,
            external,
            applied,
            default_efforts: HashMap::new(),
            mode_unconfirmed: false,
            mode_deadline: None,
            initialized: false,
            started: false,
            prompt_suggestions: false,
            suggestion_turn: None,
            closed: false,
            signed_out: false,
            no_login_source: false,
            metered_api: false,
            renewable: false,
            secret_sent: false,
            result_index: None,
            echoes_prompt_ids: false,
            user_turn_ended: false,
            account: None,
            account_tag: None,
            plan: None,
            quota_read: false,
            remote_available: false,
            remote_enabled: false,
            requests: HashMap::new(),
            serial: 0,
            pending: None,
            sent: None,
            late_prompts: VecDeque::new(),
            delivery_wait: None,
            live_input: None,
            input_deadline: None,
            context_deadline: None,
            result_deadline: None,
            commands: Vec::new(),
            catalogue_revision: None,
            check_window: true,
            slash_messages: VecDeque::new(),
            compacting: false,
            interrupt: None,
            turn_count: 0,
            notification: None,
            parent: Default::default(),
            streams: HashMap::new(),
            approvals: Default::default(),
            workers: Default::default(),
            calls: HashMap::new(),
            late: VecDeque::new(),
            recent: VecDeque::new(),
            uuids: HashSet::new(),
            malformed: 0,
            unknown: 0,
        }
    }

    fn emit(&self, out: &mut Outbox, event: AgentEvent) {
        out.emit(self.session, Scope::Foreground, event)
    }

    fn reject(&self, out: &mut Outbox, message: Option<NativeId>, reason: RejectReason, detail: Option<&str>) {
        self.emit(out, AgentEvent::CommandRejected { message, reason, detail: detail.map(str::to_owned) })
    }

    fn turn(&self, scope: &Scope) -> Option<&NativeId> {
        self.streams.get(scope)?.turn.as_ref()
    }

    fn turn_operation(&self, scope: &Scope, raw: &str) -> NativeId {
        let turn = self.turn(scope).cloned().unwrap_or_else(|| format!("t{}", self.turn_count + 1).into());
        format!("c{}/{}/op/{raw}", self.connection.0, turn.as_str()).into()
    }

    fn busy(&self) -> bool {
        self.turn(&Scope::Foreground).is_some()
            || self.pending.is_some()
            || self.sent.is_some()
            || self.live_input.is_some()
            || self.compacting
            || self.requests.values().any(|r| matches!(r, Control::Model(_) | Control::Effort(_) | Control::Mode(_) | Control::LiveMode(..)))
    }

    fn remember_prompt(&mut self, sent: Sent, replayed: bool) {
        if self.late_prompts.len() == syntra_core::transcript::LATE_PROMPT_LIMIT {
            self.late_prompts.pop_front();
        }
        self.late_prompts.push_back(LatePrompt { key: sent.key, uuid: sent.uuid, replayed });
    }

    fn unconfirmed(&mut self, out: &mut Outbox) {
        self.delivery_wait = None;
        if let Some(sent) = self.sent.take() {
            self.emit(out, AgentEvent::MessageUnconfirmed { key: sent.key.clone() });
            self.remember_prompt(sent, false);
        }
    }

    fn with_attachments(&self, message: &NativeId, text: Arc<str>, attachments: Vec<Attachment>, out: &mut Outbox) -> Option<Arc<str>> {
        if claude_slash_name(text.trim_start()).is_some() {
            self.reject(out, Some(message.clone()), RejectReason::Refused, Some(phrase!("Confirm the command in the composer", "Подтвердите команду в поле ввода")))
        } else if attachments.iter().any(|a| a.source.target != self.spec.cwd.target) {
            self.reject(
                out,
                Some(message.clone()),
                RejectReason::Unsupported,
                Some(phrase!("Claude Code cannot read an attachment from another host. Choose files from the same host as the project.", "Claude Code не может прочитать вложение с другого компьютера. Выберите файлы там, где открыт проект.")),
            )
        } else if attachments.iter().any(|a| a.source.path.contains(['\n', '\r', '"'])) {
            self.reject(
                out,
                Some(message.clone()),
                RejectReason::Unsupported,
                Some(phrase!(
                    "Claude Code cannot read paths containing a double quote or line break. Rename the file or folder and attach it again.",
                    "Claude Code не принимает пути с двойной кавычкой или переносом строки. Переименуйте файл или папку и прикрепите вложение заново."
                )),
            )
        } else {
            return Some(if attachments.is_empty() {
                text
            } else {
                let mut content = text.to_string();
                for a in attachments {
                    content.push_str("\n@\"");
                    content.push_str(&a.source.path);
                    content.push('"')
                }
                content.into()
            });
        }
        None
    }

    fn prepare(&mut self, pending: Pending, out: &mut Outbox) {
        if pending.slash && !self.initialized {
            self.reject(out, Some(pending.key), RejectReason::Unsupported, Some(SLASH_EXPIRED));
        } else if self.busy() || pending.slash && !self.approvals.is_empty() {
            self.reject(out, Some(pending.key), RejectReason::Busy, None);
        } else if pending.settings.fast {
            self.reject(out, Some(pending.key), RejectReason::Unsupported, Some(phrase!("Fast mode is only available for Codex", "Режим Fast доступен только для Codex")));
        } else if pending.settings.permissions == PermissionMode::ReadOnly {
            self.reject(
                out,
                Some(pending.key),
                RejectReason::Unsupported,
                Some(phrase!("Claude Code does not support read-only mode for this request. The message was not sent.", "Claude Code не поддерживает режим только для чтения для этого запроса. Сообщение не отправлено.")),
            );
        } else {
            self.discard_context();
            self.suggestion_turn = None;
            self.pending = Some(pending);
            self.advance(out);
        }
    }

    fn invalid_response(&mut self, out: &mut Outbox) {
        self.malformed += 1;
        if self.malformed == 1 {
            self.emit(
                out,
                AgentEvent::Notice {
                    severity: Severity::Warning,
                    text: phrase!("Syntra could not read a Claude Code response. If this repeats, update the CLI and reconnect.", "Syntra не смогла прочитать ответ Claude Code. Если ошибка повторится, обновите CLI и подключитесь заново.").into(),
                    detail: None,
                },
            );
        }
    }

    fn overflow(&mut self, out: &mut Outbox) {
        self.disconnect(
            out,
            "",
            DisconnectReason::ProtocolError,
            phrase!("The Claude Code session exceeded Syntra’s processing limit. Reconnect or start a new chat.", "Данные сессии Claude Code превысили лимит обработки Syntra. Подключитесь заново или начните новый чат.").into(),
        );
    }

    fn disconnect(&mut self, out: &mut Outbox, error: &str, mut reason: DisconnectReason, detail: String) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.delivery_wait = None;
        self.live_input = None;
        self.input_deadline = None;
        self.mode_deadline = None;
        self.context_deadline = None;
        self.result_deadline = None;
        if signed_out(error) || self.signed_out {
            reason = DisconnectReason::SignedOut;
            self.sign_out(out)
        }
        let detail = if matches!(&self.spec.open, Open::Resume(id) if error.lines().any(|line| line.trim().strip_prefix("No conversation found with session ID: ").is_some_and(|s| s.trim_end_matches('.') == id.as_str()))) && reason != DisconnectReason::SignedOut {
            reason = DisconnectReason::MissingHistory;
            String::new()
        } else {
            detail
        };
        let event = AgentEvent::Disconnected { reason, detail, resumable: self.turn_count > 0 || matches!(self.spec.open, Open::Resume(_)) };
        if self.asks_only {
            out.account.push(event);
        } else {
            self.emit(out, event);
        }
        self.approvals = Default::default();
        self.pending = None;
        self.requests.clear();
        self.calls.clear();
        self.late.clear();
        self.streams.clear();
    }
}

fn operation_key(connection: ConnectionId, id: &str) -> NativeId {
    format!("c{}/op/{id}", connection.0).into()
}

fn user_line(text: &str, uuid: &NativeId) -> Vec<u8> {
    encode(json!({"type":"user","uuid":uuid,"message":{"role":"user","content":text},"session_id":"","parent_tool_use_id":null}))
}

fn signed_out(error: &str) -> bool {
    let s = error.to_ascii_lowercase();
    s.lines().any(|line| {
        let line = line.trim();
        matches!(line, "401" | "unauthorized")
            || ["not logged in", "not_logged_in", "signed out", "signed_out", "authentication_failed", "authentication_error", "invalid api key", "please run /login", "http 401", "http/1.1 401", "http/2 401", "api error: 401", "status code 401", "401 unauthorized"]
                .iter()
                .any(|term| {
                    line.match_indices(term).any(|(i, matched)| {
                        let boundary = |c: char| c.is_whitespace() || ":,;!()[]{}'\"".contains(c);
                        line[..i].chars().next_back().is_none_or(boundary) && line[i + matched.len()..].chars().next().is_none_or(|c| boundary(c) || c == '.')
                    })
                })
    })
}

fn failure(error: &str, redacted: bool) -> Option<&'static str> {
    if redacted {
        None
    } else if signed_out(error) {
        Some(phrase!("Claude Code could not authenticate. Sign in again.", "Claude Code не смог подтвердить вход. Войдите заново."))
    } else {
        crate::diagnostic::cause(error)
    }
}

const ACCOUNT_ONLY: [&str; 4] = ["--no-session-persistence", "--strict-mcp-config", "--settings", r#"{"disableAllHooks":true}"#];

impl Adapter for ClaudeAdapter {
    fn unread(&self) -> crate::Unread {
        crate::Unread { unknown: self.unknown, malformed: self.malformed }
    }

    fn continuation_account(&self) -> Option<u64> {
        self.account_tag().filter(|_| self.renewable)
    }

    fn account_tag(&self) -> Option<u64> {
        self.account_tag.filter(|_| !self.signed_out)
    }

    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::Claude, resume: crate::history::Resume::NewThread }
    }
    fn provider(&self) -> ProviderKind {
        ProviderKind::Claude
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerSession
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn set_prompt_suggestions(&mut self, enabled: bool) {
        if !self.started && !self.asks_only {
            self.prompt_suggestions = enabled;
        }
    }
    fn prompt_suggestions_enabled(&self) -> bool {
        self.prompt_suggestions
    }
    fn launch(&self) -> LaunchPlan {
        let mut args = vec![
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--forward-subagent-text",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            mode(self.spec.settings.permissions),
        ];
        if let Some(model) = &self.spec.settings.model {
            args.extend(["--model", model]);
        }
        if let Some(effort) = &self.spec.settings.effort {
            args.extend(["--effort", effort]);
        }
        if !self.asks_only && self.spec.settings.permissions != PermissionMode::Full {
            args.push("--allow-dangerously-skip-permissions");
        }
        let override_tokens;
        if let (Open::Resume(id), Some(window)) = (&self.spec.open, &self.spec.settings.resume_window) {
            if !self.asks_only && id == &window.external && window.tokens >= 100_000 {
                override_tokens = window.tokens.to_string();
                args.extend(["--autocompact", &override_tokens]);
            }
        }
        match &self.spec.open {
            Open::New { wanted } => args.extend(["--session-id", wanted.as_str()]),
            Open::Resume(id) => args.extend(["--resume", id.as_str()]),
            Open::Fork { source, .. } => args.extend(["--resume", source.as_str(), "--fork-session", "--session-id", self.external.as_str()]),
        }
        if self.asks_only {
            args.extend(ACCOUNT_ONLY);
        }
        let env = [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_PARENT_SESSION_ID",
            "CLAUDE_CODE_SUBAGENT",
            "CLAUDE_CODE_SUBAGENT_ID",
            "CLAUDE_CODE_PARENT_PID",
            "CLAUDE_CODE_PIPE_NAME",
            "CLAUDE_CODE_AGENT_ID",
            "CLAUDE_CODE_AGENT_NAME",
            "CLAUDE_CODE_TEAM_NAME",
            "CLAUDE_CODE_TASK_LIST_ID",
            "CLAUDE_CODE_SSE_PORT",
            "CLAUDE_CODE_SDK",
            "CLAUDE_CODE_REMOTE",
            "CLAUDE_CODE_NESTED_SESSION",
        ]
        .into_iter()
        .map(|name| (name.into(), None))
        .collect();
        LaunchPlan { program: "claude".into(), cwd: self.spec.cwd.path.to_string(), args: args.into_iter().map(str::to_owned).collect(), env }
    }

    fn started(&mut self, _: i64, out: &mut Outbox) {
        if !self.started && !self.closed {
            self.started = true;
            let mut request = json!({"subtype":"initialize"});
            if self.prompt_suggestions {
                request["promptSuggestions"] = Value::Bool(true);
            }
            self.control(out, Control::Init, request)
        }
    }

    fn set_worker_run_floor(&mut self, session: SessionId, prior: u32) {
        if self.session == session {
            self.workers.prior = prior;
        }
    }

    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if session != self.session || spec != self.spec {
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message: None, reason: RejectReason::StaleConnection, detail: None })
        }
    }

    fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        if session == self.session {
            self.disconnect(out, "", DisconnectReason::Requested, String::new())
        }
    }

    fn written(&mut self, message: &NativeId, _: &mut Outbox) {
        if let Some(sent) = self.sent.as_mut().filter(|s| s.key == *message) {
            sent.written = true;
            if self.turn(&Scope::Foreground).is_none() && self.delivery_wait.is_none() {
                self.delivery_wait = Some(DeliveryWait::FirstResponse(Instant::now() + DELIVERY_WAIT));
            }
        }
    }

    fn discard(&mut self, line: &crate::Line) {
        if self.live_input.as_ref().is_some_and(|(key, _)| Some(key) == line.message.as_ref()) {
            self.live_input = None;
            self.input_deadline = None;
        }
        if line.message.is_some() && self.sent.as_ref().map(|sent| &sent.key) == line.message.as_ref() {
            self.sent = None;
            self.delivery_wait = None;
        } else if line.slash.is_some() {
            self.compacting = false;
        }
        if let Some(run) = &line.stop {
            self.requests.retain(|_, control| !matches!(control, Control::Stop(target) if target == run));
        }
    }

    fn slash_revision(&self) -> u64 {
        self.catalogue_revision.unwrap_or_default()
    }

    fn supports_slash(&self, name: &str) -> bool {
        self.initialized && !self.asks_only && !self.signed_out && !self.closed && self.commands.binary_search_by(|s| s.as_str().cmp(name)).is_ok()
    }

    fn command(&mut self, _: i64, session: SessionId, command: AgentCommand, out: &mut Outbox) {
        if session != self.session || self.closed {
            let message = match command {
                AgentCommand::Send { message, .. } | AgentCommand::Steer { message, .. } | AgentCommand::ConfirmedSlash { message, .. } => Some(message),
                _ => None,
            };
            out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message, reason: RejectReason::StaleConnection, detail: None });
            return;
        }
        let active = self.turn(&Scope::Foreground);
        match command {
            AgentCommand::ConfirmedSlash { connection, message, text, settings } => {
                if self.connection != connection {
                    self.reject(out, Some(message), RejectReason::StaleConnection, None)
                } else if self.slash_messages.contains(&message) {
                    self.reject(out, Some(message), RejectReason::Refused, Some(phrase!("This Claude command has already been submitted. Check the chat before repeating it.", "Эта команда Claude уже отправлена. Проверьте чат перед повторным запуском.")))
                } else {
                    self.prepare(Pending { key: message, text, settings, slash: true }, out);
                }
            }
            AgentCommand::Send { message, text, attachments, settings } => {
                if let Some(text) = self.with_attachments(&message, text, attachments, out) {
                    self.prepare(Pending { key: message, text, settings, slash: false }, out)
                }
            }
            AgentCommand::Steer { turn, message, text, attachments } => {
                if active != Some(&turn) || self.interrupt.is_some() {
                    self.reject(out, Some(message), RejectReason::StaleTurn, None);
                    return;
                }
                if !self.initialized || self.signed_out || self.asks_only || self.mode_unconfirmed || self.live_input.is_some() || self.sent.is_some() || self.parent.slash || !self.approvals.is_empty() {
                    self.reject(out, Some(message), RejectReason::Busy, None);
                    return;
                }
                if let Some(text) = self.with_attachments(&message, text, attachments, out) {
                    let bytes = encode(json!({"type":"user","uuid":message,"session_id":self.external,"message":{"role":"user","content":text},"parent_tool_use_id":null}));
                    self.live_input = Some((message.clone(), turn.clone()));
                    out.write_message(session, message, Some(turn), bytes);
                }
            }
            AgentCommand::ChangePermission { turn, mode: target, request } => {
                if active != Some(&turn) || self.interrupt.is_some() || !self.initialized || self.signed_out || self.asks_only || !self.provider().supports_permission(target) || self.requests.values().any(|r| matches!(r, Control::Mode(_) | Control::LiveMode(..))) {
                    self.emit(out, AgentEvent::CommandResult { request, rows: None });
                } else {
                    self.control(out, Control::LiveMode(target, request), json!({"subtype":"set_permission_mode","mode":mode(target)}));
                }
            }
            AgentCommand::Interrupt { turn } => {
                if active != Some(&turn) {
                    self.reject(out, None, RejectReason::StaleTurn, None)
                } else if self.interrupt.is_some() {
                    self.reject(out, None, RejectReason::Busy, None)
                } else {
                    self.interrupt = Some(turn.clone());
                    self.control(out, Control::Interrupt(turn), json!({"subtype":"interrupt"}))
                }
            }
            AgentCommand::ClaudeRemote { request, enabled, .. } => {
                if !self.initialized || self.asks_only || self.signed_out || !self.remote_available || self.requests.values().any(|r| matches!(r, Control::Remote(..))) || enabled && (self.busy() || !self.approvals.is_empty()) {
                    self.emit(out, AgentEvent::CommandResult { request, rows: None });
                } else {
                    self.control(out, Control::Remote(request, enabled), json!({"subtype":"remote_control","enabled":enabled}));
                }
            }
            AgentCommand::Codex { .. } | AgentCommand::OpenCodeCompact { .. } => self.reject(out, None, RejectReason::Unsupported, None),
            AgentCommand::Compact => {
                if !self.supports_slash("compact") {
                    self.reject(out, None, RejectReason::Unsupported, Some(SLASH_EXPIRED))
                } else if self.busy() || !self.approvals.is_empty() {
                    self.reject(out, None, RejectReason::Busy, None)
                } else {
                    self.suggestion_turn = None;
                    self.discard_context();
                    self.compacting = true;
                    self.emit(out, AgentEvent::Compacting(true));
                    out.write_slash(session, None, "compact", user_line("/compact", &NativeId::unique()))
                }
            }
            AgentCommand::ReadWorker { .. } | AgentCommand::MessageWorker { .. } => self.reject(out, None, RejectReason::Unsupported, None),
            AgentCommand::StopWorkers { kind, confirmed } => self.stop(kind, confirmed, out),
            AgentCommand::ResolveApproval { id, option, answers, note } => self.resolve(id, &option, answers, note, out),
        }
    }

    fn refresh_account(&mut self, now: i64, out: &mut Outbox) {
        if self.closed || !self.initialized || self.signed_out || self.requests.values().any(|r| matches!(r, Control::Usage(_))) {
            return;
        }
        self.control(out, Control::Usage(now), json!({"subtype":"get_usage","skip_behaviors":true}))
    }

    fn abandon_refresh(&mut self) {
        self.requests.retain(|_, r| !matches!(r, Control::Usage(_)));
    }

    fn line(&mut self, now: i64, line: &[u8], out: &mut Outbox) {
        if self.closed || line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        match serde_json::from_slice(line) {
            Ok(frame) => self.receive(now, frame, line.len(), out),
            Err(_) => {
                #[derive(serde::Deserialize)]
                #[serde(tag = "type", rename_all = "snake_case")]
                enum Header {
                    ControlRequest { request_id: Value },
                    PromptSuggestion,
                }
                match serde_json::from_slice::<Header>(line) {
                    Ok(Header::PromptSuggestion) => return,
                    Ok(Header::ControlRequest { request_id }) => self.request(Scope::Foreground, request_id, Value::Null, line.len(), out),
                    Err(_) => {}
                }
                self.invalid_response(out);
            }
        }
    }

    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox) {
        let cause = if self.secret_sent {
            None
        } else if signed_out(stderr_tail) {
            failure(stderr_tail, false)
        } else if stderr_tail.lines().any(|line| {
            let lower = line.trim().to_ascii_lowercase();
            lower.strip_prefix("error:").unwrap_or(&lower).trim_start().starts_with("unknown option ")
        }) {
            Some(phrase!("Update Claude Code to version 2.1.211 or later and reconnect.", "Обновите Claude Code до версии 2.1.211 или новее и подключитесь заново."))
        } else {
            crate::diagnostic::stderr_cause(stderr_tail)
        };
        let detail = crate::diagnostic::exit("Claude Code", code, cause);
        self.disconnect(out, stderr_tail, DisconnectReason::ProcessExited, detail)
    }

    fn refresh_context(&mut self, session: SessionId, out: &mut Outbox) -> bool {
        if self.session != session || self.asks_only || self.closed || !self.initialized || self.signed_out || self.busy() {
            return false;
        }
        if self.context_deadline.is_none() {
            self.read_context(false, out);
        }
        true
    }

    fn probe_turn(&mut self, session: SessionId, turn: &NativeId, out: &mut Outbox) {
        if self.session == session && self.turn(&Scope::Foreground) == Some(turn) && !self.closed {
            if self.parent.paused {
                self.end(&Scope::Foreground, TurnOutcome::Completed, out);
            } else if !self.requests.values().any(|r| matches!(r, Control::Probe)) {
                self.control(out, Control::Probe, json!({"subtype":"get_status"}));
            }
        }
    }

    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        if self.session == session && self.interrupt.as_ref() == Some(turn) {
            self.interrupt = None;
            self.requests.retain(|_, r| !matches!(r, Control::Interrupt(_) | Control::Probe));
        }
    }

    fn response_deadline(&self) -> Option<Instant> {
        let delivery = self.delivery_wait.as_ref().map(|(DeliveryWait::FirstResponse(at) | DeliveryWait::NextTurn(at))| *at);
        delivery.into_iter().chain(self.input_deadline).chain(self.mode_deadline.as_ref().map(|(at, _)| *at)).chain(self.result_deadline).chain(self.context_deadline.map(|(at, _)| at)).min()
    }

    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        if matches!(self.delivery_wait, Some(DeliveryWait::FirstResponse(at) | DeliveryWait::NextTurn(at)) if now >= at) {
            self.unconfirmed(out);
        }
        if self.mode_deadline.as_ref().is_some_and(|(at, _)| now >= *at) {
            let control = self.mode_deadline.take().and_then(|(_, id)| self.requests.remove(&id));
            match control {
                Some(Control::LiveMode(_, request)) => {
                    self.mode_unconfirmed = true;
                    self.emit(out, AgentEvent::CommandResult { request, rows: None });
                }
                Some(Control::Mode(_)) => {
                    self.mode_unconfirmed = true;
                    if let Some(p) = self.pending.take() {
                        self.reject(out, Some(p.key), RejectReason::Refused, Some(phrase!("Claude Code did not confirm the permission mode. The message was not sent.", "Claude Code не подтвердил режим разрешений. Сообщение не отправлено.")));
                    }
                }
                _ => {}
            }
        }
        if self.result_deadline.is_some_and(|at| now >= at) {
            self.result_deadline = None;
            if self.parent.paused {
                self.end(&Scope::Foreground, TurnOutcome::Completed, out);
            }
        }
        if let Some((_, retry)) = self.context_deadline.filter(|(at, _)| now >= *at) {
            self.discard_context();
            if !retry && !self.busy() && !self.closed && !self.signed_out {
                self.read_context(true, out);
            }
        }
        if self.input_deadline.is_some_and(|end| now >= end) {
            self.input_deadline = None;
            if let Some((message, _)) = self.live_input.take() {
                self.remember_prompt(Sent { key: message.clone(), uuid: message.clone(), written: true }, false);
                self.reject(out, Some(message), RejectReason::Unconfirmed, Some(phrase!("Claude Code did not confirm delivery. Check the conversation before resending.", "Claude Code не подтвердил доставку. Перед повторной отправкой проверьте переписку.")));
            }
        }
    }

    fn is_idle(&self) -> bool {
        self.closed || (self.initialized && !self.remote_enabled && !self.busy() && self.approvals.is_empty() && !self.workers.active() && self.requests.is_empty() && !self.streams.values().any(|s| s.turn.is_some()))
    }
}
