use super::*;
use std::sync::atomic::AtomicU32;
use syntra_core::target::{Target, TargetPath};

pub(crate) mod errors;
pub(super) mod forms;
mod requests;
mod session;
pub(crate) mod tools;
#[cfg(test)]
mod tests;

pub(super) use session::State;

pub const AGENT_NAME: &str = "Kimi Code CLI";
const WRONG_CLI: &str = phrase!("The selected file is not the current Kimi Code CLI. Check its path, or install Kimi Code.", "Выбранный файл не является актуальным Kimi Code CLI. Проверьте путь или установите Kimi Code.");
const NO_STEER: &str = phrase!("Kimi Code cannot take a clarification right now. The message stays in the queue.", "Kimi Code сейчас не может принять уточнение. Сообщение останется в очереди.");
const ATTACHMENT: &str = phrase!("This attachment is unavailable to the agent in this environment.", "В этой среде агент не может использовать данное вложение.");
const NO_ANSWER: &str = phrase!("Kimi Code did not respond in time. Check the CLI and try again.", "Kimi Code не ответил вовремя. Проверьте CLI и повторите попытку.");
const OTHER_SOURCE: &str = phrase!("May be charged separately · another provider", "Может оплачиваться отдельно · другой провайдер");
const SLOT: u32 = 32;

pub(super) fn capabilities(result: &Value) -> Capabilities {
    let caps = &result["agentCapabilities"];
    let session = &caps["sessionCapabilities"];
    Capabilities { interrupt: true, approvals: true, resume: session["resume"].is_object(), fork: session["fork"].is_object(), images: caps["promptCapabilities"]["image"] == true, steer: result["_meta"]["steering"]["supported"] == true, ..Capabilities::default() }
}

enum Call {
    Initialize,
    Probe,
    Discard,
}

pub struct KimiAdapter {
    connection: ConnectionId,
    session: SessionId,
    cwd: TargetPath,
    probe: bool,
    closed: bool,
    hello: Option<Value>,
    serial: u64,
    slots: u64,
    approvals: Arc<AtomicU32>,
    calls: HashMap<u64, (Call, Instant)>,
    orphans: HashMap<u64, bool>,
    chats: HashMap<SessionId, AcpAdapter>,
    models: Vec<ModelInfo>,
}

impl KimiAdapter {
    pub fn new(connection: ConnectionId, target: Target, probe: bool) -> Self {
        Self {
            connection,
            session: SessionId::fresh(),
            cwd: TargetPath { target, path: "".into() },
            probe,
            closed: false,
            hello: None,
            serial: 0,
            slots: 0,
            approvals: Arc::default(),
            calls: HashMap::new(),
            orphans: HashMap::new(),
            chats: HashMap::new(),
            models: vec![],
        }
    }

    fn call(&mut self, call: Call, method: &str, params: Value, out: &mut Outbox) {
        self.serial += 1;
        let mut frame = json!({"jsonrpc":"2.0","id":self.serial,"method":method});
        frame["params"] = params;
        self.calls.insert(self.serial, (call, Instant::now() + Duration::from_secs(30)));
        out.write(None, encode(frame));
    }

    fn fail(&mut self, reason: DisconnectReason, detail: &str, out: &mut Outbox) {
        self.closed = true;
        self.calls.clear();
        out.account.push(AgentEvent::Disconnected { reason, detail: detail.to_owned(), resumable: true });
    }

    fn look(&mut self, out: &mut Outbox) {
        self.probe = false;
        if self.closed || self.hello.is_none() || self.cwd.path.is_empty() || self.calls.values().any(|(call, _)| matches!(call, Call::Probe)) {
            return;
        }
        let params = json!({"cwd":self.cwd.path.as_ref(),"mcpServers":[]});
        self.call(Call::Probe, "session/new", params, out);
    }

    fn join(&mut self, id: SessionId, out: &mut Outbox) {
        let Some(hello) = self.hello.clone() else { return };
        self.with(id, out, |chat, out| chat.initialized(&hello, out));
    }

    fn with(&mut self, id: SessionId, out: &mut Outbox, f: impl FnOnce(&mut AcpAdapter, &mut Outbox)) {
        let Some(chat) = self.chats.get_mut(&id) else { return };
        f(chat, out);
        chat.unconfirmed(out);
        chat.media = None;
        let mut lists = vec![];
        out.account.retain_mut(|event| match event {
            AgentEvent::ModelsListed { models } => {
                lists.push(std::mem::take(models));
                false
            }
            _ => true,
        });
        for models in lists {
            self.learn(models, false, out);
        }
    }

    fn learn(&mut self, mut models: Vec<ModelInfo>, fresh: bool, out: &mut Outbox) {
        for model in &mut models {
            if model.description.is_empty() && !ProviderKind::Kimi.account_model(&model.id) {
                OTHER_SOURCE.clone_into(&mut model.description);
            }
            if let Some(known) = self.models.iter().find(|known| known.id == model.id) {
                if model.efforts.is_empty() {
                    model.efforts.clone_from(&known.efforts);
                }
                if !fresh {
                    model.default_effort.clone_from(&known.default_effort);
                }
            }
        }
        if !fresh && self.models.iter().any(|known| known.is_default && models.iter().any(|model| model.id == known.id)) {
            for model in &mut models {
                model.is_default = self.models.iter().any(|known| known.is_default && known.id == model.id);
            }
        }
        if fresh || models != self.models {
            self.models.clone_from(&models);
            out.account.push(AgentEvent::ModelsListed { models });
        }
    }

    fn answer(&mut self, call: Call, frame: &Value, out: &mut Outbox) {
        let result = &frame["result"];
        match call {
            Call::Initialize => {
                if result["protocolVersion"] != 1 || result["agentInfo"]["name"] != AGENT_NAME {
                    self.fail(DisconnectReason::ProtocolError, WRONG_CLI, out);
                    return;
                }
                out.version = identifier(field(&result["agentInfo"], "version")).map(str::to_owned);
                self.hello = Some(result.clone());
                if self.probe {
                    self.look(out);
                }
                for id in self.chats.keys().copied().collect::<Vec<_>>() {
                    self.join(id, out);
                }
            }
            Call::Probe => {
                let external = identifier(field(result, "sessionId")).map(NativeId::from);
                let catalog = external.as_ref().and_then(|_| config::Catalog::parse(ProviderKind::Kimi, Some(&modes::KIMI), result).ok());
                if let Some(id) = &external {
                    self.call(Call::Discard, "session/delete", json!({"sessionId":id}), out);
                }
                let (Some(external_id), Some(catalog), Some(hello)) = (external, catalog, &self.hello) else {
                    let cause = errors::explain(&frame["error"], true);
                    if self.chats.is_empty() || cause.reason == Some(DisconnectReason::SignedOut) {
                        self.fail(cause.reason.unwrap_or(DisconnectReason::ProtocolError), &cause.text, out);
                    } else {
                        out.account.push(AgentEvent::Notice { severity: Severity::Warning, text: cause.text, detail: None });
                    }
                    return;
                };
                let ready = SessionReady { external_id, settings: catalog.settings, cwd: self.cwd.path.to_string(), executable: None, provider_version: identifier(field(&hello["agentInfo"], "version")).map(str::to_owned), capabilities: capabilities(hello) };
                self.learn(catalog.models, true, out);
                out.emit(self.session, Scope::Foreground, AgentEvent::Ready(ready));
            }
            Call::Discard => {}
        }
    }

    fn response(&mut self, frame: Value, out: &mut Outbox) {
        let Some(id) = frame["id"].as_u64() else { return };
        if let Some((call, _)) = self.calls.remove(&id) {
            self.answer(call, &frame, out);
            return;
        }
        if let Some(created) = self.orphans.remove(&id) {
            if let Some(external) = identifier(field(&frame["result"], "sessionId")) {
                self.call(Call::Discard, if created { "session/delete" } else { "session/close" }, json!({"sessionId":external}), out);
            }
            return;
        }
        let owner = self.chats.iter().find(|(_, chat)| chat.serial >> SLOT == id >> SLOT).map(|(id, _)| *id);
        if let Some(owner) = owner {
            self.with(owner, out, |chat, out| chat.kimi_response(frame, out));
        }
    }

    fn incoming(&mut self, frame: Value, out: &mut Outbox) {
        let external = field(&frame["params"], "sessionId");
        let owner = self.chats.iter().find(|(_, chat)| !chat.closed && chat.external.as_ref().is_some_and(|id| id.as_str() == external)).map(|(id, _)| *id);
        if let Some(owner) = owner.filter(|_| !external.is_empty()) {
            if frame["params"]["update"]["sessionUpdate"] == "available_commands_update" {
                out.command_help = Some((owner, command_help(&frame["params"]["update"])));
            }
            self.with(owner, out, |chat, out| chat.receive(frame, out));
            return;
        }
        if frame["method"] == "$/cancel_request" {
            for id in self.chats.keys().copied().collect::<Vec<_>>() {
                self.with(id, out, |chat, out| chat.receive(frame.clone(), out));
            }
        } else if let Some(rpc) = frame.get("id").filter(|rpc| valid_rpc(rpc)) {
            out.write(None, super::requests::invalid(rpc, -32602));
        } else if frame["method"] == "session/update" {
            for id in self.chats.iter().filter(|(_, chat)| chat.external.is_none()).map(|(id, _)| *id).collect::<Vec<_>>() {
                self.with(id, out, |chat, out| chat.receive(frame.clone(), out));
            }
        }
    }
}

fn command_help(update: &Value) -> Vec<CommandHelp> {
    let text = |v: &Value| v.as_str().filter(|text| text.len() <= 2048 && !text.contains(['\0', '\u{1e}', '\u{1f}'])).unwrap_or_default().trim().to_owned();
    items(&update["availableCommands"])
        .iter()
        .filter_map(|command| {
            let name = identifier(field(command, "name")).filter(|name| kimi_command_name(name))?;
            Some(CommandHelp { name: name.to_owned(), description: text(&command["description"]), hint: text(&command["input"]["hint"]) })
        })
        .take(256)
        .collect()
}

impl Adapter for KimiAdapter {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::Kimi, resume: crate::history::Resume::NewThread }
    }
    fn provider(&self) -> ProviderKind {
        ProviderKind::Kimi
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerTarget
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: ProviderKind::Kimi.program().into(), args: AcpAgent::Kimi.args().iter().map(|arg| (*arg).into()).collect(), env: vec![("KIMI_CODE_NO_AUTO_UPDATE".into(), Some("1".into()))], cwd: String::new() }
    }
    fn set_probe_cwd(&mut self, cwd: &str) {
        self.cwd.path = cwd.into();
    }
    fn started(&mut self, _: i64, out: &mut Outbox) {
        if !self.closed && self.hello.is_none() && self.calls.is_empty() {
            let capabilities = json!({"elicitation":{"form":{}},"session":{"configOptions":{"boolean":{}},"notices":{}}});
            self.call(Call::Initialize, "initialize", json!({"protocolVersion":1,"clientCapabilities":capabilities,"clientInfo":{"name":"syntra","version":env!("CARGO_PKG_VERSION")}}), out);
        }
    }
    fn written(&mut self, message: &NativeId, out: &mut Outbox) {
        let owner = self.chats.iter().find(|(_, chat)| chat.turn.as_ref().is_some_and(|turn| turn.message == *message)).map(|(id, _)| *id);
        if let Some(owner) = owner {
            self.with(owner, out, |chat, out| chat.written(message, out));
        }
    }
    fn attach(&mut self, id: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if spec.cwd.target != self.cwd.target || self.chats.contains_key(&id) || self.closed {
            out.emit(id, Scope::Foreground, AgentEvent::Disconnected { reason: DisconnectReason::TargetMismatch, detail: HISTORY.into(), resumable: false });
            return;
        }
        let mut chat = AcpAdapter::with_provider(ProviderKind::Kimi, AcpAgent::Kimi.args(), self.connection, id, spec);
        self.slots += 1;
        chat.serial = self.slots << SLOT;
        chat.approvals.serial = self.approvals.clone();
        chat.kimi = Some(State::default());
        chat.dialect = Some(&modes::KIMI);
        self.chats.insert(id, chat);
        self.join(id, out);
    }
    fn detach(&mut self, id: SessionId, out: &mut Outbox) {
        let Some(chat) = self.chats.remove(&id) else { return };
        if self.closed {
            return;
        }
        if let Some(external) = &chat.external {
            self.call(Call::Discard, "session/close", json!({"sessionId":external}), out);
        } else if matches!(chat.request, Some(Request::Open)) {
            self.orphans.insert(chat.pending_serial, matches!(chat.spec.open, Open::New { .. } | Open::Fork { .. }));
        }
    }
    fn discard(&mut self, line: &crate::Line) {
        if let Some(chat) = line.session.and_then(|id| self.chats.get_mut(&id)) {
            chat.kimi_unsent(line);
            chat.discard(line);
        }
    }
    fn session_slash_revision(&self, session: SessionId) -> u64 {
        self.chats.get(&session).map_or(0, AcpAdapter::slash_revision)
    }
    fn session_supports_slash(&self, session: SessionId, name: &str) -> bool {
        self.chats.get(&session).is_some_and(|chat| chat.supports_slash(name))
    }
    fn stage_session_media(&mut self, session: SessionId, message: NativeId, files: Vec<(TargetPath, Vec<u8>)>) {
        if let Some(chat) = self.chats.get_mut(&session) {
            chat.media = Some(antigravity::Media::new(message, files));
        }
    }
    fn command(&mut self, now: i64, id: SessionId, command: AgentCommand, out: &mut Outbox) {
        self.with(id, out, |chat, out| chat.command(now, id, command, out));
    }
    fn refresh_models(&mut self, out: &mut Outbox) {
        self.look(out);
    }
    fn refresh_account(&mut self, _: i64, _: &mut Outbox) {}
    fn line(&mut self, _: i64, line: &[u8], out: &mut Outbox) {
        if self.closed || line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let Ok(frame) = serde_json::from_slice::<Value>(line) else {
            self.fail(DisconnectReason::ProtocolError, PROTOCOL, out);
            return;
        };
        if frame["jsonrpc"] != "2.0" {
            self.fail(DisconnectReason::ProtocolError, PROTOCOL, out);
        } else if frame["method"].is_string() {
            self.incoming(frame, out);
        } else {
            self.response(frame, out);
        }
    }
    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox) {
        let detail = crate::diagnostic::exit(ProviderKind::Kimi.label(), code, crate::diagnostic::stderr_cause(stderr_tail));
        self.fail(DisconnectReason::ProcessExited, &detail, out);
    }
    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        if let Some(chat) = self.chats.get_mut(&session) {
            chat.retry_interrupt(session, turn);
        }
    }
    fn response_deadline(&self) -> Option<Instant> {
        self.calls.values().map(|(_, deadline)| *deadline).chain(self.chats.values().filter_map(Adapter::response_deadline)).min()
    }
    fn expire_response(&mut self, now: Instant, out: &mut Outbox) {
        for id in self.chats.keys().copied().collect::<Vec<_>>() {
            self.with(id, out, |chat, out| chat.expire_response(now, out));
        }
        let expired = self.calls.extract_if(|_, (_, deadline)| now >= *deadline).map(|(_, (call, _))| call).collect::<Vec<_>>();
        if expired.iter().any(|call| matches!(call, Call::Initialize) || matches!(call, Call::Probe) && self.chats.is_empty()) {
            self.fail(DisconnectReason::ProtocolError, NO_ANSWER, out);
        } else if expired.iter().any(|call| matches!(call, Call::Probe)) {
            out.account.push(AgentEvent::Notice { severity: Severity::Warning, text: NO_ANSWER.into(), detail: None });
        }
    }
    fn is_idle(&self) -> bool {
        self.closed || self.calls.is_empty() && self.chats.values().all(Adapter::is_idle)
    }
}
