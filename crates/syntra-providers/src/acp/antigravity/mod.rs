use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use syntra_core::target::TargetPath;

pub(super) mod forms;
#[cfg(test)]
mod tests;

pub(super) const WRONG_CLI: &str = phrase!("The selected CLI did not identify itself as Antigravity ACP Server. Check its path and version.", "Выбранный CLI не представился как Antigravity ACP Server. Проверьте путь и версию.");
pub(super) const NO_PROBE: &str = phrase!("This Antigravity version cannot check sessions without opening a new chat. Update the CLI.", "Эта версия Antigravity не может проверить сессии без создания чата. Обновите CLI.");
const BACKGROUND_STEER: &str = phrase!("The agent is finishing background work. Queue the message.", "Агент завершает фоновую работу. Добавьте сообщение в очередь.");
const STEER_GRACE: Duration = Duration::from_secs(5);
const UNSUPPORTED_STEER: &str = phrase!("This Antigravity version does not have verified steering support. Queue the message.", "Для этой версии Antigravity не подтверждена поддержка уточнений во время ответа. Добавьте сообщение в очередь.");
const MEDIA: &str = phrase!("Antigravity cannot use this attachment. Check the file type, environment and CLI capabilities.", "Antigravity не может использовать это вложение. Проверьте тип файла, среду и возможности CLI.");

#[derive(Clone, Copy, Default)]
pub(super) struct Features {
    pub list: bool,
    close: bool,
    audio: bool,
    embedded: bool,
}

pub(super) fn identified(response: &Value) -> bool {
    let agent = &response["agentInfo"];
    agent["name"] == "Antigravity ACP Server" && identifier(field(agent, "version")).is_some()
}

fn steers(version: &str) -> bool {
    let version = version.strip_prefix('v').unwrap_or(version);
    let version = version.split_once('+').map_or(version, |(version, _)| version);
    let (release, preview) = version.split_once('-').map_or((version, false), |(release, _)| (release, true));
    syntra_core::maintenance::version(release).is_some_and(|release| release > [1, 6, 7] || release == [1, 6, 7] && !preview)
}

impl Features {
    pub(super) fn negotiate(&mut self, response: &Value, caps: &mut Capabilities, out: &mut Outbox) -> bool {
        let agent = &response["agentInfo"];
        if !identified(response) {
            out.auth_methods = None;
            return false;
        }
        let capabilities = &response["agentCapabilities"];
        let session = &capabilities["sessionCapabilities"];
        self.list = session["list"].is_object();
        self.close = session["close"].is_object();
        self.audio = capabilities["promptCapabilities"]["audio"] == true;
        self.embedded = capabilities["promptCapabilities"]["embeddedContext"] == true;
        caps.images = capabilities["promptCapabilities"]["image"] == true;
        caps.quota_read = true;
        caps.steer = agent["version"].as_str().is_some_and(steers);
        out.version = agent["version"].as_str().map(str::to_string);
        true
    }

    pub(super) fn accepts(self, file: &Attachment, images: bool) -> bool {
        let media = file.media_type.as_str();
        let path = file.source.path.as_ref();
        if path.split(['/', '\\']).any(|s| matches!(s, ".." | ".")) || path.ends_with(['/', '\\']) || file.image != media.starts_with("image/") {
            return false;
        }
        match media {
            "image/jpeg" | "image/png" | "image/webp" | "image/gif" => images,
            "audio/mpeg" | "audio/mp3" | "audio/wav" | "audio/ogg" | "audio/flac" | "audio/mp4" | "audio/aac" | "audio/webm" => self.audio,
            "application/pdf" | "video/mp4" | "video/webm" | "video/quicktime" | "video/mpeg" => self.embedded,
            "application/octet-stream" | "text/plain" | "text/markdown" | "application/json" => true,
            _ => false,
        }
    }
}

pub struct AntigravityAdapter {
    acp: AcpAdapter,
    steering: HashMap<u64, NativeId>,
    grace: Option<Instant>,
}

pub(super) struct Media {
    message: NativeId,
    files: Vec<(TargetPath, Vec<u8>)>,
}

impl Media {
    pub(super) fn new(message: NativeId, files: Vec<(TargetPath, Vec<u8>)>) -> Self {
        Self { message, files }
    }

    pub(super) fn take(self, message: &NativeId) -> Option<Vec<(TargetPath, Vec<u8>)>> {
        (self.message == *message).then_some(self.files)
    }

    pub(super) fn inline(file: &Attachment, uri: &Value, bytes: Vec<u8>) -> Value {
        let data = STANDARD.encode(bytes);
        let mime = &file.media_type;
        if file.image || mime.starts_with("audio/") {
            let mut part = json!({"type":if file.image { "image" } else { "audio" },"mimeType":mime});
            part["data"] = Value::String(data);
            part
        } else {
            let mut part = json!({"type":"resource","resource":{"uri":uri,"mimeType":mime}});
            part["resource"]["blob"] = Value::String(data);
            part
        }
    }
}

impl AntigravityAdapter {
    pub fn new(connection: ConnectionId, id: SessionId, spec: SessionSpec) -> Self {
        let mut acp = AcpAdapter::with_provider(ProviderKind::Antigravity, &["acp"], connection, id, spec);
        acp.google = Some(Features::default());
        acp.dialect = Some(&modes::ANTIGRAVITY);
        Self { acp, steering: HashMap::new(), grace: None }
    }

    pub fn probe(connection: ConnectionId, id: SessionId, spec: SessionSpec) -> Self {
        let mut adapter = Self::new(connection, id, spec);
        adapter.acp.probe = true;
        adapter
    }

    fn steer(&mut self, turn: NativeId, message: NativeId, text: Arc<str>, attachments: Vec<Attachment>, out: &mut Outbox) {
        let acp = &mut self.acp;
        let Some(active) = acp.turn.as_ref().filter(|t| t.started && t.id == turn && !t.cancelling) else {
            acp.reject(out, Some(message), RejectReason::StaleTurn, None);
            return;
        };
        if !acp.capabilities.steer {
            acp.reject(out, Some(message), RejectReason::Unsupported, Some(UNSUPPORTED_STEER));
            return;
        }
        if active.activity.is_some() {
            acp.reject(out, Some(message), RejectReason::Busy, Some(BACKGROUND_STEER));
            return;
        }
        if active.slash.is_some() || claude_slash_name(text.trim_start()).is_some() {
            acp.reject(out, Some(message), RejectReason::Unsupported, None);
            return;
        }
        if self.steering.len() >= 16 || self.steering.values().any(|id| id == &message) || message == active.message || acp.approvals.waiting() {
            acp.reject(out, Some(message), RejectReason::Busy, None);
            return;
        }
        let Some(content) = acp.content(&message, text, &attachments) else {
            acp.reject(out, Some(message), RejectReason::Unsupported, Some(MEDIA));
            return;
        };
        acp.serial += 1;
        let id = acp.serial;
        let mut request = json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":{"sessionId":acp.external}});
        request["params"]["prompt"] = Value::Array(content);
        let bytes = encode(request);
        self.steering.insert(id, message.clone());
        out.write_message(acp.session, message, Some(turn), bytes);
    }

    fn steer_result(&mut self, frame: &Value, out: &mut Outbox) -> bool {
        if frame.get("method").is_some() || frame["jsonrpc"] != "2.0" {
            return false;
        }
        let Some(key) = frame["id"].as_u64().and_then(|id| self.steering.remove(&id)) else { return false };
        if frame["result"]["stopReason"] == "end_turn" && frame.get("error").is_none() {
            self.acp.emit(out, AgentEvent::MessageAccepted { key });
        } else if frame["error"].is_object() && frame.get("result").is_none() {
            self.acp.reject(out, Some(key), RejectReason::Refused, Some(FAILED));
            if matches!(frame["error"]["code"].as_i64(), Some(-32000 | -32002)) || frame["error"]["data"]["status"] == 401 {
                self.acp.failure(Request::Prompt, &frame["error"], out);
            }
        } else {
            self.acp.emit(out, AgentEvent::MessageUnconfirmed { key });
        }
        true
    }

    fn reconcile(&mut self, out: &mut Outbox) {
        if self.steering.is_empty() || self.acp.turn.is_some() {
            self.grace = None;
        } else if self.acp.closed {
            self.abandon(out);
        } else if self.grace.is_none() {
            self.grace = Some(Instant::now() + STEER_GRACE);
        }
    }

    fn abandon(&mut self, out: &mut Outbox) {
        self.grace = None;
        for (_, key) in self.steering.drain() {
            self.acp.emit(out, AgentEvent::MessageUnconfirmed { key });
        }
    }
}

impl Adapter for AntigravityAdapter {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::Antigravity, resume: crate::history::Resume::NewThread }
    }

    fn provider(&self) -> ProviderKind {
        self.acp.provider()
    }

    fn sharing(&self) -> Sharing {
        Sharing::PerSession
    }

    fn connection(&self) -> ConnectionId {
        self.acp.connection()
    }

    fn launch(&self) -> LaunchPlan {
        self.acp.launch()
    }

    fn set_probe_cwd(&mut self, cwd: &str) {
        self.acp.set_probe_cwd(cwd);
    }

    fn started(&mut self, now_ms: i64, out: &mut Outbox) {
        self.acp.started(now_ms, out);
    }

    fn written(&mut self, message: &NativeId, out: &mut Outbox) {
        self.acp.written(message, out);
    }

    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox) {
        self.acp.attach(session, spec, out);
    }

    fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        let acp = &mut self.acp;
        if session == acp.session && !acp.probe && !acp.closed && acp.is_idle() && acp.google.is_some_and(|g| g.close) {
            acp.serial += 1;
            out.write(Some(session), encode(json!({"jsonrpc":"2.0","id":acp.serial,"method":"session/close","params":{"sessionId":acp.external}})));
        }
        acp.detach(session, out);
        self.reconcile(out);
    }

    fn discard(&mut self, line: &crate::Line) {
        if let Some(message) = &line.message {
            self.steering.retain(|_, key| key != message);
        }
        self.acp.discard(line);
    }

    fn slash_revision(&self) -> u64 {
        self.acp.slash_revision()
    }

    fn supports_slash(&self, name: &str) -> bool {
        self.acp.supports_slash(name)
    }

    fn stage_media(&mut self, message: NativeId, media: Vec<(TargetPath, Vec<u8>)>) {
        self.acp.media = Some(Media { message, files: media });
    }

    fn command(&mut self, now_ms: i64, session: SessionId, command: AgentCommand, out: &mut Outbox) {
        if session == self.acp.session && !self.acp.closed && !self.acp.probe {
            if let AgentCommand::Steer { turn, message, text, attachments } = command {
                self.steer(turn, message, text, attachments, out);
                self.acp.media = None;
                return;
            }
        }
        let prompt = matches!(command, AgentCommand::Send { .. } | AgentCommand::ConfirmedSlash { .. });
        if prompt && self.acp.turn.is_none() && !self.steering.is_empty() {
            self.abandon(out);
        }
        self.acp.command(now_ms, session, command, out);
        self.acp.media = None;
    }

    fn refresh_models(&mut self, out: &mut Outbox) {
        if !self.acp.probe {
            self.acp.refresh_models(out);
        }
    }

    fn refresh_account(&mut self, _: i64, _: &mut Outbox) {}

    fn line(&mut self, _: i64, line: &[u8], out: &mut Outbox) {
        if self.acp.text_delta(line, out) {
            return;
        }
        if let Some(frame) = self.acp.decode(line, out) {
            if !self.steer_result(&frame, out) {
                self.acp.receive(frame, out);
            }
        }
        self.reconcile(out);
    }

    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox) {
        self.acp.exited(code, stderr_tail, out);
        self.reconcile(out);
    }

    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        self.acp.retry_interrupt(session, turn);
    }

    fn response_deadline(&self) -> Option<Instant> {
        self.acp.response_deadline().into_iter().chain(self.grace).min()
    }

    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        self.acp.expire_response(now, out);
        if self.grace.is_some_and(|end| now >= end) {
            self.abandon(out);
        }
        self.reconcile(out);
    }

    fn is_idle(&self) -> bool {
        self.acp.is_idle() && (self.acp.closed || self.steering.is_empty())
    }
}
