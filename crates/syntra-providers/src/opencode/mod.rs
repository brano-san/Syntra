use crate::{Adapter, LaunchPlan, Line, Outbox, ReplyKey, Sharing};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, SessionId, NativeId};
use syntra_core::target::{Target, PathStyle};
use syntra_core::phrase;

mod catalog;
mod branch;
mod inventory;
pub use inventory::Inventory;
mod archive;
pub use archive::{Query, History};
mod feed;
mod session;
#[cfg(test)]
mod tests;

const PROVIDER: ProviderKind = ProviderKind::Acp(AcpAgent::OpenCode);
const PROTOCOL: &str = phrase!("OpenCode server unavailable or incompatible. Check the CLI version (2.7.0+) and reconnect.", "Сервер OpenCode недоступен или несовместим. Проверьте версию CLI (2.7.0+) и переподключитесь.");
const HISTORY: &str =
    phrase!("Cannot verify the original OpenCode session in this folder. Saved history is available. Start a new chat to continue.", "Не удалось подтвердить исходную сессию OpenCode в этой папке. История сохранена. Для продолжения создайте новый чат.");
const UNKNOWN: &str = phrase!("OpenCode did not confirm delivery. Check the original session before sending anything again.", "OpenCode не подтвердил доставку. Перед повторной отправкой проверьте исходную сессию.");
const SETTINGS: &str = phrase!("Check the OpenCode backend, model, variant, agent and attachments. Use a supported command or send plain text.", "Проверьте сервис OpenCode, модель, вариант, агента и вложения. Используйте поддерживаемую команду или обычный текст.");
const FAILED: &str = phrase!("OpenCode could not complete this request. Check the selected backend and sign-in.", "OpenCode не смог выполнить запрос. Проверьте выбранный сервис и вход в аккаунт.");

#[derive(Deserialize)]
struct Health {
    healthy: bool,
    version: String,
}
#[derive(Deserialize)]
struct SessionInfo {
    id: String,
    directory: String,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Frame {
    Response {
        id: u64,
        status: u16,
        #[serde(default)]
        body: Value,
    },
    Event {
        event: Value,
        #[serde(default)]
        directory: Option<String>,
        #[serde(default)]
        workspace: Value,
    },
    Gap {
        reconnect: bool,
    },
}

enum Request {
    Control(u64),
    History(Box<Query>),
    Health,
    Inventory(inventory::Item),
    Fork(branch::Step),
    Providers,
    Auth,
    Agents,
    Commands,
    Verify,
    Open,
    CheckIdle,
    Send(NativeId),
    Abort(NativeId),
    Reply(ApprovalId),
    Compact,
    Snapshot { generation: u64, path: String },
}

#[derive(Default)]
struct Client {
    version: Option<String>,
    next: u64,
    pending: HashMap<u64, (Option<SessionId>, Request)>,
}

struct Channel<'a> {
    client: &'a mut Client,
    session: Option<SessionId>,
    cwd: String,
    out: &'a mut Outbox,
}

impl Channel<'_> {
    fn encode(&mut self, req: Request, path: &str, body: Option<Value>) -> Vec<u8> {
        let method = if body.is_some() { "POST" } else { "GET" };
        self.encode_method(req, path, body, method)
    }
    fn encode_method(&mut self, req: Request, path: &str, body: Option<Value>, method: &str) -> Vec<u8> {
        self.client.next += 1;
        let id = self.client.next;
        let mut frame = json!({"id":id,"method":method,"path":path,"directory":self.cwd});
        if let Some(value) = body.filter(|b| !b.is_null()) {
            frame["body"] = value
        }
        self.client.pending.insert(id, (self.session, req));
        let mut bytes = frame.to_string().into_bytes();
        bytes.push(b'\n');
        bytes
    }
    fn get(&mut self, req: Request, path: &str) {
        let data = self.encode(req, path, None);
        self.out.write(self.session, data);
    }
    fn patch(&mut self, req: Request, path: &str, body: Value) {
        let data = self.encode_method(req, path, Some(body), "PATCH");
        self.out.write(self.session, data);
    }
    fn post(&mut self, req: Request, path: &str, body: Value) {
        let data = self.encode(req, path, Some(body));
        self.out.write(self.session, data);
    }
    fn emit(&mut self, event: AgentEvent) {
        if let Some(id) = self.session {
            self.out.emit(id, Scope::Foreground, event)
        } else {
            self.out.account.push(event)
        }
    }
    fn fail(&mut self, reason: DisconnectReason, detail: &str) {
        self.emit(AgentEvent::Disconnected { reason, detail: detail.into(), resumable: self.session.is_some() })
    }
    fn reject(&mut self, message: Option<NativeId>, reason: RejectReason, detail: &str) {
        self.emit(AgentEvent::CommandRejected { message, reason, detail: Some(detail.into()) })
    }
}

pub struct OpenCode {
    connection: ConnectionId,
    target: Target,
    inventory: Inventory,
    probe_agents: Vec<String>,
    ready: bool,
    cwd: String,
    client: Client,
    chats: HashMap<SessionId, Chat>,
}

struct Chat {
    id: SessionId,
    connection: ConnectionId,
    spec: SessionSpec,
    external: String,
    recovery: Option<NativeId>,
    worker_floor: u32,
    restoring: bool,
    feed: Option<feed::Feed>,
    agents: Vec<String>,
    commands: Vec<String>,
    models: Vec<catalog::Model>,
    turn: Option<Turn>,
    generation: u64,
    child_queue: Vec<String>,
    syncing: bool,
    dirty: bool,
    deadline: Option<Instant>,
    compacting: bool,
}

struct Turn {
    command_message: Option<NativeId>,
    key: NativeId,
    parent: NativeId,
    started: bool,
    stopping: bool,
    failed: bool,
    outcome: Option<TurnOutcome>,
    attempts: u8,
}

impl OpenCode {
    pub fn new(connection: ConnectionId, target: Target) -> Self {
        Self { connection, target, inventory: Inventory::default(), probe_agents: vec![], ready: false, cwd: String::new(), client: Client::default(), chats: HashMap::new() }
    }

    fn with_chat(&mut self, id: SessionId, out: &mut Outbox, f: impl FnOnce(&mut Chat, &mut Channel<'_>)) {
        let Some(chat) = self.chats.get_mut(&id) else { return };
        let mut wire = Channel { client: &mut self.client, session: Some(id), cwd: chat.spec.cwd.path.to_string(), out };
        if wire.client.pending.len() >= 1024 {
            wire.fail(DisconnectReason::ProtocolError, PROTOCOL);
            return;
        }
        f(chat, &mut wire);
    }

    fn account(&mut self, request: Request, status: u16, body: Value, out: &mut Outbox) {
        let mut wire = Channel { client: &mut self.client, session: None, cwd: self.cwd.clone(), out };
        match request {
            Request::Control(id) => wire.out.opencode_control = Some((id, if status == 200 { serde_json::from_value(body).ok() } else { None })),
            Request::History(query) => query.complete(status, body, &mut wire),
            Request::Health => {
                let Ok(health) = serde_json::from_value::<Health>(body) else {
                    wire.fail(DisconnectReason::ProtocolError, PROTOCOL);
                    return;
                };
                if status != 200 || !health.healthy || !syntra_core::maintenance::supported_opencode_version(&health.version) {
                    wire.fail(DisconnectReason::ProtocolError, PROTOCOL);
                    return;
                }
                self.client.version = Some(health.version.clone());
                out.version = Some(health.version);
                self.ready = true;
                if self.chats.is_empty() || !self.cwd.is_empty() {
                    self.refresh_models(out)
                }
                for id in self.chats.keys().copied().collect::<Vec<_>>() {
                    self.with_chat(id, out, Chat::start)
                }
            }
            Request::Agents => {
                self.probe_agents = catalog::names(&body, true);
                self.inventory = Inventory::default();
                for item in inventory::Item::ALL {
                    wire.get(Request::Inventory(item), item.path())
                }
                wire.get(Request::Providers, "/provider")
            }
            Request::Inventory(item) => self.inventory.add(item, status, &body),
            Request::Auth => {
                if status == 200 {
                    wire.out.auth_methods = Some(catalog::methods(&body))
                }
                wire.get(Request::Agents, "/agent")
            }
            Request::Providers => {
                if let Some(models) = catalog::models(&body).filter(|_| status == 200) {
                    wire.out.opencode_inventory = Some(std::mem::take(&mut self.inventory));
                    wire.emit(AgentEvent::ModelsListed { models: models.into_iter().map(|m| m.info).collect() });
                    wire.emit(AgentEvent::OpenCodeAgents(self.probe_agents.clone()));
                } else if !self.chats.is_empty() {
                    wire.emit(AgentEvent::Notice {
                        severity: Severity::Warning,
                        text: phrase!("Could not refresh the OpenCode model list. Check the connection and try again.", "Не удалось обновить список моделей OpenCode. Проверьте подключение и повторите попытку.").into(),
                        detail: None,
                    });
                } else {
                    wire.fail(DisconnectReason::ProtocolError, PROTOCOL)
                }
            }
            _ => {}
        }
    }
}

impl Adapter for OpenCode {
    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::OpenCode, resume: crate::history::Resume::NewThread }
    }
    fn provider(&self) -> ProviderKind {
        PROVIDER
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerTarget
    }
    fn set_probe_cwd(&mut self, cwd: &str) {
        self.cwd = cwd.into()
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: "opencode".into(), args: ["serve", "--hostname", "127.0.0.1", "--port", "0"].map(String::from).into(), env: Vec::new(), cwd: String::new() }
    }
    fn started(&mut self, _now: i64, out: &mut Outbox) {
        Channel { client: &mut self.client, session: None, cwd: String::new(), out }.get(Request::Health, "/global/health");
    }
    fn attach(&mut self, id: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if spec.cwd.target != self.target || spec.cwd.path.is_empty() || self.chats.contains_key(&id) {
            out.emit(id, Scope::Foreground, AgentEvent::Disconnected { reason: DisconnectReason::TargetMismatch, detail: HISTORY.into(), resumable: false });
            return;
        }
        self.chats.insert(
            id,
            Chat {
                id,
                connection: self.connection,
                spec,
                worker_floor: 0,
                restoring: false,
                recovery: None,
                external: String::new(),
                feed: None,
                agents: vec![],
                commands: vec![],
                models: vec![],
                turn: None,
                generation: 0,
                child_queue: vec![],
                syncing: false,
                dirty: false,
                deadline: None,
                compacting: false,
            },
        );
        if self.ready {
            self.with_chat(id, out, Chat::start)
        }
    }
    fn detach(&mut self, id: SessionId, _: &mut Outbox) {
        self.chats.remove(&id);
        self.client.pending.retain(|_, (session, _)| *session != Some(id));
    }
    fn supports_slash(&self, name: &str) -> bool {
        name == "compact" || self.chats.values().any(|c| c.commands.iter().any(|s| s == name))
    }
    fn command(&mut self, _now: i64, id: SessionId, cmd: AgentCommand, out: &mut Outbox) {
        self.with_chat(id, out, |chat, w| chat.command(cmd, w));
    }
    fn discard(&mut self, line: &Line) {
        if let Some(chat) = line.session.and_then(|id| self.chats.get_mut(&id)) {
            if chat.turn.as_ref().is_some_and(|t| Some(&t.key) == line.message.as_ref() && !t.started) {
                chat.turn = None;
                chat.deadline = None
            }
            if line.slash.as_deref() == Some("compact") {
                chat.compacting = false
            }
        }
        if let Some(id) = serde_json::from_slice::<Value>(&line.bytes).ok().and_then(|frame| frame["id"].as_u64()) {
            self.client.pending.remove(&id);
        }
    }
    fn set_worker_run_floor(&mut self, id: SessionId, prior: u32) {
        if let Some(c) = self.chats.get_mut(&id) {
            c.worker_floor = prior;
        }
    }
    fn opencode_recovery(&mut self, id: SessionId, message: NativeId) {
        if let Some(c) = self.chats.get_mut(&id).filter(|c| matches!(c.spec.open, Open::Resume(_))) {
            c.recovery = Some(message)
        }
    }
    fn opencode_control(&mut self, request: u64, action: syntra_core::opencode::Control, out: &mut Outbox) {
        if self.client.pending.len() >= 1024 {
            out.opencode_control = Some((request, None));
            return;
        }
        let mut wire = Channel { client: &mut self.client, session: None, cwd: self.cwd.clone(), out };
        wire.post(Request::Control(request), "/control", json!(action));
    }
    fn opencode_history(&mut self, query: Query, out: &mut Outbox) {
        query.start(&mut self.client, out)
    }
    fn refresh_account(&mut self, _now: i64, out: &mut Outbox) {
        self.refresh_models(out)
    }
    fn refresh_models(&mut self, out: &mut Outbox) {
        if self.ready && !self.client.pending.values().any(|(s, r)| s.is_none() && matches!(r, Request::Auth | Request::Agents | Request::Providers | Request::Inventory(_))) {
            Channel { client: &mut self.client, session: None, cwd: self.cwd.clone(), out }.get(Request::Auth, "/provider/auth");
        }
    }
    fn line(&mut self, _now: i64, line: &[u8], out: &mut Outbox) {
        match serde_json::from_slice::<Frame>(line) {
            Ok(Frame::Response { id, status, body }) => {
                let Some((session, request)) = self.client.pending.remove(&id) else { return };
                if let Some(session) = session {
                    self.with_chat(session, out, |chat, w| chat.response(request, status, body, w))
                } else {
                    self.account(request, status, body, out)
                }
            }
            Ok(Frame::Event { event, directory, workspace }) => {
                if !workspace.is_null() && workspace != "" {
                    return;
                }
                for id in self.chats.keys().copied().collect::<Vec<_>>() {
                    self.with_chat(id, out, |chat, w| {
                        if directory.as_deref().is_none_or(|d| d.is_empty() || d == "global" || chat.matches_dir(d)) {
                            chat.event(&event, w)
                        }
                    })
                }
            }
            Ok(Frame::Gap { reconnect: true }) => {
                for id in self.chats.keys().copied().collect::<Vec<_>>() {
                    self.with_chat(id, out, |chat, w| chat.recover(w))
                }
            }
            _ => out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail: PROTOCOL.into(), resumable: true }),
        }
    }
    fn retry_interrupt(&mut self, id: SessionId, turn: &NativeId) {
        if let Some(t) = self.chats.get_mut(&id).and_then(|c| c.turn.as_mut()).filter(|t| t.parent == *turn) {
            t.stopping = false
        }
    }
    fn probe_turn(&mut self, id: SessionId, turn: &NativeId, out: &mut Outbox) {
        self.with_chat(id, out, |chat, w| {
            if chat.turn.as_ref().is_some_and(|t| &t.parent == turn) {
                chat.recover(w)
            }
        })
    }
    fn response_deadline(&self) -> Option<Instant> {
        self.chats.values().filter_map(|c| c.deadline).min()
    }
    fn expire_response(&mut self, _: Instant, out: &mut Outbox) {
        let now = Instant::now();
        for id in self.chats.keys().copied().collect::<Vec<_>>() {
            self.with_chat(id, out, |c, w| {
                if c.deadline.is_some_and(|d| d <= now) {
                    c.deadline = None;
                    c.recover(w)
                }
            })
        }
    }
    fn exited(&mut self, _code: Option<i32>, _stderr: &str, out: &mut Outbox) {
        out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: PROTOCOL.into(), resumable: true });
    }
    fn is_idle(&self) -> bool {
        self.client.pending.is_empty() && self.chats.values().all(|chat| chat.turn.is_none() && !chat.compacting && !chat.syncing && !chat.restoring)
    }
}
