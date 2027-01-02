use super::*;
use serde_json::{Value, json};
use syntra_host::proto::{Launch, Program, Request, Reply};
use syntra_ui::effect::{AuthMethod, AuthResult as Status};

#[derive(PartialEq, Eq)]
enum Phase {
    QwenStart,
    QwenPending,
    Initialize,
    Account,
    Start,
    Waiting(String),
    Verify,
    Terminal,
    Status(bool),
    Device { url: String, code: String, failure: Option<Status> },
    Link,
    Browser,
}

pub(super) struct Login {
    request: u64,
    pub scope: QuotaScope,
    method: AuthMethod,
    executable: String,
    override_path: Option<String>,
    generation: ConnectionId,
    pub deadline: Instant,
    phase: Phase,
}

fn login_failure(value: &Value) -> Status {
    let code = value["data"]["status"].as_i64().or_else(|| value["code"].as_i64());
    let message = value["message"].as_str().or_else(|| value.as_str()).unwrap_or_default().to_ascii_lowercase();
    match code {
        Some(401) => Status::Expired,
        Some(403) => Status::Denied,
        Some(-32601) => Status::Unsupported,
        _ if message.contains("expired") => Status::Expired,
        _ if message.contains("denied") || message.contains("forbidden") => Status::Denied,
        _ if message.contains("network") || message.contains("offline") || message.contains("connection") => Status::Offline,
        _ => Status::Failed,
    }
}

fn login_url(s: &str) -> bool {
    s.len() <= 8192 && syntra_ui::effect::web_link(s) && ["https://auth.openai.com/", "https://chatgpt.com/"].iter().any(|prefix| s.starts_with(prefix))
}

fn device_url(link: &str) -> bool {
    let host = link.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or_default();
    link.len() <= 2048 && syntra_ui::effect::web_link(link) && ["kimi.com", "kimi.ai"].iter().any(|domain| host == *domain || host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.') && !sub.contains(['@', ':', '\\'])))
}

fn device_code(code: &str) -> bool {
    (4..=32).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn device_failure(line: &str) -> Option<Status> {
    let text = line.to_ascii_lowercase();
    if !text.starts_with("login cancelled") && !text.starts_with("login failed") {
        return None;
    }
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    Some(if has(&["denied"]) {
        Status::Denied
    } else if has(&["expired", "timed out waiting", "timeout waiting"]) {
        Status::Expired
    } else if has(&["fetch failed", "network", "econn", "enotfound", "timed out", "timeout", "proxy"]) {
        Status::Offline
    } else {
        Status::Failed
    })
}

fn zcode_login_url(line: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(line).ok()?.trim();
    (text.len() <= 8192 && syntra_ui::effect::web_link(text) && text.starts_with("https://chat.z.ai/api/oauth/authorize?")).then(|| text.to_owned())
}

pub(super) const LOGIN_PENDING: &str = syntra_core::phrase!("Sign-in is in progress for this profile. Wait for it to finish or cancel it before sending.", "Для этого профиля выполняется вход. Дождитесь завершения или отмените вход перед отправкой.");

impl Engine {
    pub(super) fn signing_in(&self, scope: &QuotaScope) -> bool {
        self.auth.values().any(|a| &a.scope == scope)
    }

    fn auth_valid(&self, a: &Login) -> bool {
        self.closing.is_none()
            && self.settings.enabled(a.scope.provider)
            && self.settings.accepts_login(&a.scope)
            && !self.settings.hidden_logins.contains(&a.scope)
            && self.settings.provider_path(a.scope.provider, &a.scope.target) == a.override_path.as_deref()
            && self.hosts.get(&a.scope.target).is_some_and(|h| h.ready && h.generation == a.generation)
    }

    pub(super) fn expire_authentication(&mut self) {
        let abort: Vec<_> = self
            .auth
            .iter()
            .filter_map(|(&id, a)| {
                if a.deadline <= self.now {
                    Some((id, Status::TimedOut))
                } else if !self.auth_valid(a) {
                    Some((id, Status::Changed))
                } else {
                    None
                }
            })
            .collect();
        for (id, status) in abort {
            self.finish_auth(id, status);
        }
    }

    pub(super) fn cancel_authentication(&mut self, request: u64) {
        if let Some(id) = self.auth.iter().find_map(|(&id, a)| (a.request == request).then_some(id)) {
            self.finish_auth(id, Status::Cancelled);
        }
    }

    fn finish_auth(&mut self, connection: ConnectionId, result: Status) {
        let Some(login) = self.auth.remove(&connection) else { return };
        self.pool.cancel_login(connection);
        if let Phase::Waiting(id) = &login.phase {
            let frame = json!({"method":"account/login/cancel","id":5,"params":{"loginId":id}});
            let _ = self.send_login_frame(connection, frame);
        }
        if login.phase != Phase::Terminal {
            let _ = self.ports.host.send(HostCommand::Kill { connection, grace: Duration::from_millis(100) });
        }
        let result = if result == Status::Recheck && !self.auth_valid(&login) { Status::Changed } else { result };
        self.emit(Update::Authentication { request: login.request, result });
        if result == Status::Recheck {
            self.recheck_provider(login.scope);
        }
    }

    pub(super) fn authenticate(&mut self, request: u64, scope: QuotaScope, method: AuthMethod, executable: String) {
        let Some(generation) = self.hosts.get(&scope.target).filter(|h| h.ready).map(|h| h.generation) else {
            self.emit(Update::Authentication { request, result: Status::Offline });
            return;
        };
        if self.auth.len() >= 4
            || self.auth.values().any(|a| a.scope == scope || a.request == request)
            || scope.provider.is_opencode() && self.processes.values().any(|p| p.scope == scope && (!p.adapter.is_idle() || p.opencode_import.is_some()))
            || self.updating(scope.provider, &scope.target)
            || self.sides.values().any(|side| self.sessions.get(&side.session).is_some_and(|s| s.scope() == scope))
            || self.reviews.values().any(|review| review.uses_profile(&scope))
            || self.sessions.values().any(|s| s.scope() == scope && (s.state.status().turn.is_some() || s.pending.is_some() || s.waiting.is_some() || s.state.workers().active() != Default::default() || !s.state.status().approvals.is_empty()))
        {
            self.emit(Update::Authentication { request, result: Status::Busy });
            return;
        }
        let phase = match (&method, scope.provider) {
            (AuthMethod::Browser, ProviderKind::Codex) => Phase::Initialize,
            (AuthMethod::Browser, ProviderKind::Qwen) if self.settings.qwen_daemon != syntra_core::records::QwenDaemonMode::Existing => Phase::QwenStart,
            (AuthMethod::OpenCode(id), provider) if provider.is_opencode() && syntra_core::opencode::integration_id(id) => Phase::Terminal,
            (AuthMethod::Agent(_), provider) if provider.uses_acp() => Phase::Initialize,
            (AuthMethod::Device, provider) if provider.device_login() => Phase::Device { url: String::new(), code: String::new(), failure: None },
            (AuthMethod::Browser, ProviderKind::ZCode) if scope.target.is_local() => Phase::Link,
            (AuthMethod::Terminal, ProviderKind::Claude) | (AuthMethod::Device, ProviderKind::Codex) => Phase::Status(false),
            (AuthMethod::Terminal, ProviderKind::Antigravity) => Phase::Terminal,
            (AuthMethod::Terminal, ProviderKind::Acp(agent)) if !matches!(agent, AcpAgent::DeepSeek | AcpAgent::Vibe) => Phase::Terminal,
            _ => {
                self.emit(Update::Authentication { request, result: Status::Unsupported });
                return;
            }
        };
        let limit = Duration::from_secs(if matches!(phase, Phase::Device { .. }) { 930 } else { 300 });
        let login = Login { request, override_path: self.settings.provider_path(scope.provider, &scope.target).map(str::to_owned), scope, method, executable, generation, deadline: self.now + limit, phase };
        if !self.auth_valid(&login) || login.executable.is_empty() {
            self.emit(Update::Authentication { request, result: Status::Changed });
            return;
        }
        if login.scope.provider.is_opencode() || matches!(login.scope.provider, ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi) {
            let connections: Vec<_> = self.processes.iter().filter_map(|(&id, p)| (p.scope == login.scope).then_some(id)).collect();
            for id in connections {
                self.stop(id, DisconnectReason::Requested, String::new());
            }
        }
        self.launch_auth(login);
    }

    fn launch_auth(&mut self, mut login: Login) {
        let connection = ConnectionId::fresh();
        let scope = &login.scope;
        let provider = scope.provider;
        let Some((adapter, home)) = self.ports.adapters.create(connection, scope, None).ok().zip(self.facts.get(&scope.target).map(|f| f.home.clone())) else {
            self.emit(Update::Authentication { request: login.request, result: Status::Unsupported });
            return;
        };
        let mut plan = adapter.launch();
        self.apply_provider_override(scope, &mut plan);
        plan.cwd.clone_from(&home);
        if scope.login.is_some() {
            let Some(env) = scope.isolated_env(&home) else {
                self.emit(Update::Authentication { request: login.request, result: Status::Changed });
                return;
            };
            plan.env.extend(env);
        }
        if let Phase::Status(_) = login.phase {
            login.deadline = self.now + Duration::from_secs(30);
            plan.args = if provider == ProviderKind::Codex { vec!["login".into(), "status".into()] } else { vec!["auth".into(), "status".into()] };
        }
        if matches!(login.phase, Phase::Device { .. }) {
            plan.args = vec!["login".into()];
        }
        if login.phase == Phase::Link {
            plan.args = ["login", "zai", "--no-browser"].map(str::to_owned).into();
        }
        let result = if login.phase == Phase::Terminal {
            login.deadline = self.now + Duration::from_secs(300);
            let mut args = match provider {
                ProviderKind::Antigravity => vec!["login"],
                ProviderKind::Claude => vec!["auth", "login"],
                ProviderKind::Codex => vec!["login", "--device-auth"],
                ProviderKind::Acp(AcpAgent::OpenCode | AcpAgent::Devin | AcpAgent::Mimo) => vec!["auth", "login"],
                ProviderKind::Acp(AcpAgent::MiniMax | AcpAgent::Grok) => vec!["login"],
                ProviderKind::ZCode | ProviderKind::Acp(_) => vec![],
            };
            if provider == ProviderKind::Antigravity && !scope.target.is_local() {
                plan.env.push(("AGY_CLI_DISABLE_AUTO_UPDATE".into(), Some("true".into())));
            }
            if let AuthMethod::OpenCode(id) = &login.method {
                args.push(id.as_str())
            }
            let launch = Launch { program: Program::Named(plan.program), cwd: plan.cwd, env: plan.env, args: args.into_iter().map(str::to_owned).collect() };
            let expected = login.executable.clone();
            let target = scope.target.clone();
            let port = self.ports.work.clone();
            self.pool.login_worker(connection, move |cancel| {
                cancel.check()?;
                let (executable, launch) = if target.is_local() {
                    (expected, launch)
                } else {
                    if !matches!(port.request(&target, Request::Resolve { launch: launch.clone() }, cancel)?, Reply::Resolved { executable, .. } if executable == expected) {
                        return Err(Error::TargetMismatch);
                    }
                    (expected, launch)
                };
                if !syntra_host::program::interactive_login(&target, &executable, launch, || cancel.check().is_err())? {
                    return Err(Error::Cancelled);
                }
                Ok(())
            })
        } else {
            self.ports.host.send(HostCommand::Spawn { generation: login.generation, connection, provider, launch: plan, refresh_path: true })
        };
        if result.is_err() {
            self.emit(Update::Authentication { request: login.request, result: Status::Failed });
        } else {
            self.auth.insert(connection, login);
        }
    }

    pub(super) fn auth_worker_finished(&mut self, connection: ConnectionId, success: bool) {
        let Some(a) = self.auth.get(&connection) else { return };
        if !self.auth_valid(a) {
            self.finish_auth(connection, Status::Changed);
        } else if a.phase == Phase::Terminal {
            if !success {
                self.finish_auth(connection, Status::Failed);
            } else if a.scope.provider.uses_acp() || a.scope.provider.is_opencode() || a.scope.provider == ProviderKind::Qwen {
                self.finish_auth(connection, Status::Recheck);
            } else if let Some(mut login) = self.auth.remove(&connection) {
                login.phase = Phase::Status(true);
                self.launch_auth(login);
            }
        } else if !success {
            self.finish_auth(connection, Status::BrowserFailed);
        }
    }

    fn send_login_frame(&mut self, connection: ConnectionId, value: Value) -> Result<()> {
        let mut bytes = value.to_string().into_bytes();
        bytes.push(b'\n');
        self.ports.host.send(HostCommand::Write { connection, bytes, urgent: false, tag: None })
    }

    pub(super) fn authentication_event(&mut self, event: &HostEvent) -> bool {
        use HostEvent::*;
        let id = match *event {
            Spawned { connection, .. } | SpawnFailed { connection, .. } | Written { connection, .. } | Line { connection, .. } | LineTooLong { connection, .. } | Exited { connection, .. } => connection,
            _ => return false,
        };
        let Some(a) = self.auth.get(&id) else {
            return false;
        };
        let result = if !self.auth_valid(a) {
            Some(Status::Changed)
        } else {
            match event {
                Spawned { executable, .. } if executable != &a.executable => Some(Status::Changed),
                Spawned { .. } if a.phase == Phase::QwenStart => self.send_login_frame(id, json!({"op":"login"})).err().map(|_| Status::Failed),
                Spawned { .. } if a.phase == Phase::Initialize => {
                    let client = json!({"name":"syntra","version":env!("CARGO_PKG_VERSION")});
                    let frame = if a.scope.provider.uses_acp() {
                        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{},"clientInfo":client}})
                    } else {
                        json!({"id":1,"method":"initialize","params":{"clientInfo":client,"capabilities":{}}})
                    };
                    self.send_login_frame(id, frame).err().map(|_| Status::Failed)
                }
                Spawned { .. } | Written { .. } => None,
                Line { .. } if matches!(a.phase, Phase::Status(_) | Phase::Browser) => None,
                Line { bytes, .. } if a.phase == Phase::Link => zcode_login_url(bytes).and_then(|url| self.open_login(id, url, Phase::Browser)),
                Exited { code: Some(0), .. } if a.phase == Phase::Browser => Some(Status::Recheck),
                SpawnFailed { error, .. } if error.kind == syntra_host::proto::HostErrorKind::Unsupported => Some(Status::Unsupported),
                Line { bytes, .. } if matches!(a.phase, Phase::Device { .. }) => {
                    self.device_line(id, &String::from_utf8_lossy(bytes));
                    None
                }
                Exited { code: Some(0), .. } if matches!(a.phase, Phase::Device { .. }) => Some(Status::Recheck),
                Exited { .. } if matches!(a.phase, Phase::Device { .. }) => match &a.phase {
                    Phase::Device { failure: Some(failure), .. } => Some(*failure),
                    _ => Some(Status::Failed),
                },
                Line { bytes, .. } if bytes.len() <= 256 * 1024 => match serde_json::from_slice(bytes) {
                    Ok(v) => self.login_frame(id, v),
                    Err(_) => Some(Status::Failed),
                },
                Exited { code: Some(0), .. } if matches!(a.phase, Phase::Status(_)) => Some(Status::Recheck),
                Exited { code: Some(1), .. } if a.phase == Phase::Status(false) => {
                    if let Some(mut login) = self.auth.remove(&id) {
                        login.phase = Phase::Terminal;
                        self.launch_auth(login);
                    }
                    None
                }
                _ => Some(Status::Failed),
            }
        };
        if let Some(status) = result {
            self.finish_auth(id, status);
        }
        true
    }

    fn device_line(&mut self, id: ConnectionId, line: &str) {
        let Some(login) = self.auth.get_mut(&id) else { return };
        let Phase::Device { url, code, failure } = &mut login.phase else { return };
        let line = line.trim();
        if let Some(reason) = device_failure(line) {
            *failure = Some(reason);
            return;
        }
        if let Some(link) = line.find("https://").and_then(|at| line[at..].split_whitespace().next()).filter(|link| device_url(link)) {
            link.clone_into(url);
            code.clear();
        } else if let Some(value) = line.rsplit_once("enter code:").map(|(_, value)| value.trim()).filter(|value| device_code(value)) {
            value.clone_into(code);
        } else {
            return;
        }
        if !url.is_empty() && !code.is_empty() {
            let update = Update::SignInCode { request: login.request, url: url.clone(), code: code.clone() };
            self.emit(update);
        }
    }

    fn open_login(&mut self, id: ConnectionId, url: String, phase: Phase) -> Option<Status> {
        self.auth.get_mut(&id)?.phase = phase;
        let port = self.ports.work.clone();
        self.pool
            .login_worker(id, move |cancel| {
                cancel.check()?;
                port.open_url(&url, cancel)
            })
            .err()
            .map(|_| Status::BrowserFailed)
    }

    fn login_frame(&mut self, id: ConnectionId, v: Value) -> Option<Status> {
        let login = self.auth.get_mut(&id)?;
        if login.scope.provider == ProviderKind::Qwen {
            if v["type"] == "error" {
                return Some(match v["code"].as_str() {
                    Some("busy") => Status::Busy,
                    Some("unsupported") => Status::Unsupported,
                    Some("offline" | "daemon_lost") => Status::Offline,
                    Some("expired") => Status::Expired,
                    _ => Status::Failed,
                });
            }
            if v["type"] != "login" {
                return Some(Status::Failed);
            }
            if login.phase == Phase::QwenStart && v["status"] == "pending" {
                let Some(url) = v["url"].as_str().filter(|url| syntra_core::records::QwenInventory::verification_url(url)).map(str::to_owned) else { return Some(Status::BrowserFailed) };
                login.phase = Phase::QwenPending;
                let port = self.ports.work.clone();
                return self
                    .pool
                    .login_worker(id, move |cancel| {
                        cancel.check()?;
                        port.open_url(&url, cancel)
                    })
                    .err()
                    .map(|_| Status::BrowserFailed);
            }
            return Some(match (&login.phase, v["status"].as_str()) {
                (Phase::QwenPending, Some("authorized")) => Status::Recheck,
                (_, Some("expired")) => Status::Expired,
                (_, Some("denied")) => Status::Denied,
                (_, Some("cancelled")) => Status::Cancelled,
                (_, Some("offline")) => Status::Offline,
                _ => Status::Failed,
            });
        }
        let result = &v["result"];
        let rpc = v["id"].as_u64();
        if let Some(error) = v.get("error") {
            return Some(login_failure(error));
        }
        if login.scope.provider.uses_acp() {
            if v["jsonrpc"] != "2.0" {
                return Some(Status::Unsupported);
            }
            match (&login.phase, rpc) {
                (Phase::Initialize, Some(1)) => {
                    let AuthMethod::Agent(method) = &login.method else { return Some(Status::Unsupported) };
                    if !syntra_providers::acp::auth_methods(result, login.scope.provider).is_some_and(|m| m.iter().any(|(i, _)| i == method)) {
                        return Some(Status::Changed);
                    }
                    login.phase = Phase::Start;
                    let frame = json!({"jsonrpc":"2.0","method":"authenticate","id":2,"params":{"methodId":method}});
                    return self.send_login_frame(id, frame).err().map(|_| Status::Failed);
                }
                (Phase::Start, Some(2)) if result.is_object() => return Some(Status::Recheck),
                _ if rpc.is_none() => return None,
                _ => return Some(Status::Unsupported),
            }
        }
        let frame = match (&login.phase, rpc) {
            (Phase::Initialize, Some(1)) if result.is_object() => {
                login.phase = Phase::Account;
                if self.send_login_frame(id, json!({"method":"initialized"})).is_err() {
                    return Some(Status::Failed);
                }
                json!({"id":2,"method":"account/read","params":{"refreshToken":false}})
            }
            (Phase::Account, Some(2)) if result.get("account") == Some(&Value::Null) && result["requiresOpenaiAuth"] == true => {
                login.phase = Phase::Start;
                json!({"id":3,"method":"account/login/start","params":{"type":"chatgpt"}})
            }
            (Phase::Account, Some(2)) if result["account"].is_object() || result["requiresOpenaiAuth"] == false => return Some(Status::Recheck),
            (Phase::Start, Some(3)) => {
                let Some(token) = result["loginId"].as_str().filter(|s| !s.is_empty() && s.len() <= 128) else {
                    return Some(Status::Unsupported);
                };
                let waiting = Phase::Waiting(token.into());
                let Some(url) = result["authUrl"].as_str().filter(|s| login_url(s)).map(str::to_owned) else {
                    login.phase = waiting;
                    return Some(Status::BrowserFailed);
                };
                return self.open_login(id, url, waiting);
            }
            (Phase::Waiting(token), None) if v["method"] == "account/login/completed" && v["params"]["loginId"].as_str() == Some(token) => {
                login.phase = Phase::Verify;
                if v["params"]["success"] != true {
                    return Some(login_failure(&v["params"]["error"]));
                }
                json!({"id":4,"method":"account/read","params":{"refreshToken":false}})
            }
            (Phase::Verify, Some(4)) if result["account"]["type"] == "chatgpt" => return Some(Status::Recheck),
            (_, None) => return None,
            _ => return Some(Status::Unsupported),
        };
        self.send_login_frame(id, frame).err().map(|_| Status::Failed)
    }
}
