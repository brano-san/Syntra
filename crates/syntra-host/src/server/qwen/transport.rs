use super::{Endpoint, WorkspaceRoute};
use crossbeam_channel::{Receiver, Sender, bounded, select_biased};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;
use ureq::http::HeaderValue;

mod access;
mod stream;
mod replay;

#[derive(Deserialize)]
struct Opening {
    resume: Option<String>,
    probe: bool,
    cursor: Option<syntra_core::session::QwenCursor>,
    legacy: Option<[String; 2]>,
    branch: Option<Branch>,
}

#[derive(Deserialize)]
struct Branch {
    source: String,
    turn: String,
}
mod history;
#[cfg(test)]
mod tests;

const MAX_BODY: usize = 12 << 20;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Command {
    Login,
    Open(Box<Opening>),
    Request { id: u64, method: Method, path: String, body: Option<Value> },
    Sync,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Method {
    Delete,
    Get,
    Post,
}

fn key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn allowed(method: &Method, path: &str) -> bool {
    if path.len() > 512 {
        return false;
    }
    match (method, path.split('/').collect::<Vec<_>>().as_slice()) {
        (Method::Get, ["", "status" | "context" | "context-usage" | "supported-commands" | "tasks" | "pending-prompts" | "mid-turn-messages" | "transcript" | "agents" | "stats"])
        | (Method::Post, ["", "approval-mode" | "model" | "config-option" | "prompt" | "mid-turn-message" | "compact"] | ["", "mid-turn-messages", "send-now" | "reorder"]) => true,
        (Method::Get, ["", "tasks?includeSubSessions=true"]) => true,
        (Method::Delete, ["", "pending-prompts", id]) | (Method::Get, ["", "tasks", id, "runtime"]) | (Method::Post, ["", "tasks", id, "cancel"]) | (Method::Get, ["", "turns", id]) | (Method::Post, ["", "permission" | "user-question", id]) => key(id),
        _ => false,
    }
}

struct Http {
    methods: Vec<Value>,
    stop: Receiver<()>,
    url: String,
    token: HeaderValue,
    client: String,
    api: ureq::Agent,
    stream: ureq::Agent,
    session: String,
    features: Vec<String>,
    workspace: String,
}

fn agent(stream: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .max_idle_connections(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_recv_response(Some(Duration::from_secs(if stream { 10 } else { 20 })))
        .timeout_per_read(Some(Duration::from_secs(40)))
        .timeout_global((!stream).then_some(Duration::from_secs(25)))
        .build()
        .new_agent()
}

impl Http {
    fn new(endpoint: &Endpoint, stop: Receiver<()>) -> Result<Self> {
        let mut token = HeaderValue::from_str(&format!("Bearer {}", endpoint.token)).map_err(|_| "auth")?;
        token.set_sensitive(true);
        Ok(Self { methods: Vec::new(), stop, url: format!("http://127.0.0.1:{}", endpoint.port), token, client: String::new(), api: agent(false), stream: agent(true), session: String::new(), workspace: String::new(), features: vec![] })
    }

    fn call(&self, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        self.dispatch(path, body, false)
    }

    fn dispatch(&self, path: &str, body: Option<&Value>, delete: bool) -> Result<(u16, Value)> {
        if !matches!(self.stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
            return Err("closed");
        }
        let url = format!("{}{path}", self.url);
        let response = if let Some(value) = body {
            let mut r = self.api.post(&url).header("Authorization", self.token.clone()).header("Content-Type", "application/json");
            if !self.client.is_empty() {
                r = r.header("X-Qwen-Client-Id", &self.client)
            }
            r.send(serde_json::to_vec(value).map_err(|_| "invalid_json")?)
        } else {
            let mut r = if delete { self.api.delete(&url) } else { self.api.get(&url) }.header("Authorization", self.token.clone());
            if !self.client.is_empty() {
                r = r.header("X-Qwen-Client-Id", &self.client)
            }
            r.call()
        }
        .map_err(|_| "daemon_lost")?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        response.into_body().into_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut bytes).map_err(|_| "daemon_lost")?;
        if bytes.len() > MAX_BODY {
            return Err("capacity");
        }
        let value = if bytes.is_empty() {
            Value::Null
        } else if status >= 400 {
            serde_json::from_slice(&bytes).unwrap_or_default()
        } else {
            serde_json::from_slice(&bytes).map_err(|_| "invalid_json")?
        };
        Ok((status, value))
    }

    fn get(&self, path: &str) -> Result<Value> {
        match self.call(path, None)? {
            (200, body) => Ok(body),
            (401 | 403, _) => Err("auth"),
            (404, _) => Err("session_not_found"),
            (429, _) => Err("rate_limit_exceeded"),
            (503, _) => Err("capacity"),
            _ => Err("unsupported"),
        }
    }

    fn scoped(&self, path: &str) -> Result<Value> {
        let v = self.get(&format!("/session/{}{path}", self.session))?;
        if v.get("sessionId").is_some_and(|id| id != &self.session) {
            return Err("history_unverified");
        }
        Ok(v)
    }

    fn capabilities(&self) -> Result<Value> {
        let response = self.api.get(format!("{}/health", self.url)).call().map_err(|_| "daemon_lost")?;
        if response.status() != 401 || self.get("/health")?["status"] != "ok" {
            return Err("auth");
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(14);
        let caps = loop {
            let caps = self.get("/capabilities")?;
            if caps["workspaces"].is_array() || caps["v"] != 1 {
                break caps;
            }
            if std::time::Instant::now() >= deadline {
                return Err("init_timeout");
            }
            if !matches!(self.stop.recv_timeout(Duration::from_millis(200)), Err(crossbeam_channel::RecvTimeoutError::Timeout)) {
                return Err("closed");
            }
        };
        let has = |feature: &str| caps["features"].as_array().is_some_and(|a| a.iter().any(|f| f == feature));
        if caps["v"] != 1 || !["session_create", "session_scope_override", "session_events", "client_identity", "session_prompt", "non_blocking_prompt", "caller_prompt_id", "session_permission_vote", "session_status", "session_cancel"].into_iter().all(has) {
            return Err("unsupported");
        }
        Ok(caps)
    }

    fn workspace(&self, cwd: &str, caps: &Value, allow_registration: bool) -> Result<String> {
        let find = |v: &Value| -> Result<Option<Value>> {
            let rows = v["workspaces"].as_array().ok_or("workspace_mismatch")?;
            let mut matching = rows.iter().filter(|row| row["cwd"] == cwd);
            let Some(row) = matching.next() else { return Ok(None) };
            if matching.next().is_some() || rows.iter().any(|other| other["cwd"] != cwd && other["id"] == row["id"]) {
                return Err("workspace_mismatch");
            }
            Ok(Some(row.clone()))
        };
        let mut row = find(caps)?;
        if allow_registration && row.is_none() && caps["workspaceCwd"] != cwd {
            let (status, added) = self.call("/workspaces", Some(&json!({"cwd":cwd})))?;
            match status {
                200 | 201 => row = Some(added),
                409 if added["code"] == "workspace_exists" => {}
                _ => return Err("workspace_mismatch"),
            }
        }
        let row = match row {
            Some(v) => v,
            None => find(&self.get("/capabilities")?)?.ok_or("workspace_mismatch")?,
        };
        if row["cwd"] != cwd || row["trusted"] != true || !row["ssh"].is_null() {
            return Err("untrusted_workspace");
        }
        row["id"].as_str().filter(|id| key(id)).map(String::from).ok_or("workspace_mismatch")
    }

    fn probe(&self, workspace: &str) -> Result<Value> {
        let models = self.get(&format!("/workspaces/{workspace}/models"))?;
        let rows: Vec<_> = models["models"]
            .as_array()
            .ok_or("unsupported")?
            .iter()
            .take(512)
            .filter_map(|row| {
                let id = row["modelId"].as_str()?;
                let auth = row["authType"].as_str()?;
                if !key(auth) || id.len() > 512 || id.chars().any(char::is_control) {
                    return None;
                }
                Some(json!({"modelId":format!("{id}({auth})"),"name":row["name"],"_meta":{"authType":auth}}))
            })
            .collect();
        Ok(json!({"models":{"availableModels":rows}}))
    }

    fn open(&mut self, cwd: &str, opening: &Opening, registered: &Sender<(String, String)>) -> Result<Value> {
        let child = opening.branch.as_ref().map(|branch| self.branch(cwd, branch)).transpose()?;
        let resume = child.as_deref().or(opening.resume.as_deref());
        let path = if let Some(id) = resume {
            if !key(id) || !self.has("session_resume") {
                return Err("history_unverified");
            }
            if child.is_none() {
                match self.recent(id) {
                    Ok(transcript) => replay::verify(&transcript, opening.legacy.as_ref())?,
                    Err("history_limit") if opening.legacy.is_none() => {}
                    Err("history_limit") => return Err("history_unverified"),
                    Err(code) => return Err(code),
                }
            }
            format!("/session/{id}/resume")
        } else {
            "/session".into()
        };
        let mut body = json!({"cwd":cwd,"approvalMode":"default"});
        if resume.is_none() {
            body["sessionScope"] = "thread".into()
        }
        let (status, mut session) = self.call(&path, Some(&body))?;
        if !(200..300).contains(&status) {
            return Err(match status {
                _ if session["data"]["authMethods"].is_array() => {
                    for method in session["data"]["authMethods"].as_array().into_iter().flatten().take(16) {
                        if let (Some(id), Some(name)) = (method["id"].as_str().filter(|s| key(s)), method["name"].as_str().filter(|s| s.len() <= 128 && !s.chars().any(char::is_control))) {
                            self.methods.push(json!({"id":id,"name":name}));
                        }
                    }
                    "auth_required"
                }
                404 => "session_not_found",
                429 => "rate_limit_exceeded",
                503 => "capacity",
                409 => "restore_in_progress",
                400 | 403 => "workspace_mismatch",
                _ => "unsupported",
            });
        }
        let id = session["sessionId"].as_str().filter(|id| key(id)).ok_or("history_unverified")?;
        if session["workspaceCwd"] != cwd || resume.is_some_and(|r| r != id) || (resume.is_none() && session["attached"] != false) {
            return Err("history_unverified");
        }
        self.session = id.to_owned();
        self.client = session["clientId"].as_str().filter(|s| key(s)).ok_or("invalid_client_id")?.to_owned();
        registered.try_send((self.session.clone(), self.client.clone())).map_err(|_| "closed")?;
        let status = self.scoped("/status")?;
        if status["workspaceCwd"] != cwd || status["sessionId"] != id {
            return Err("workspace_mismatch");
        }
        if status["hasActivePrompt"] != false || status["pendingPromptCount"] != 0 {
            return Err("restore_in_progress");
        }
        let context = self.scoped("/context")?;
        for field in ["models", "modes", "configOptions", "modelSwitchGuard"] {
            session[field] = context["state"].get(field).unwrap_or(&context[field]).clone();
        }
        if let Some(branch) = &opening.branch {
            session["forkedFrom"] = json!(branch.source);
        }
        Ok(session)
    }

    fn sync(&self) -> Result<Value> {
        let status = self.scoped("/status")?;
        let tasks = if self.has("session_tasks") { self.scoped("/tasks?includeSubSessions=true")? } else { self.scoped("/tasks").unwrap_or_default() };
        let mut queue = self.scoped("/pending-prompts")?;
        if !queue["pendingPrompts"].is_array() {
            return Err("invalid_json");
        }
        if self.has("session_mid_turn_message_query") {
            queue["midTurn"] = self.scoped("/mid-turn-messages")?;
        }
        let transcript = if self.has("workspace_persisted_transcript") && self.has("session_transcript_pagination") { self.recent(&self.session) } else { self.scoped("/transcript") };
        let transcript = match transcript {
            Err("history_limit" | "capacity" | "rate_limit_exceeded" | "unsupported") => json!({"sessionId":self.session,"events":[]}),
            result => result?,
        };
        Ok(json!({"type":"resync","pending":status["pendingInteractions"],"status":status,"tasks":tasks,"queue":queue,"transcript":transcript}))
    }
}

struct Sink<'a> {
    output: &'a Sender<Vec<u8>>,
    stop: &'a Receiver<()>,
}
impl Sink<'_> {
    fn send(&self, v: Value) -> Result<()> {
        let bytes = serde_json::to_vec(&v).map_err(|_| "invalid_json")?;
        select_biased! {
            recv(self.stop)->_=>Err("closed"),
            send(self.output,bytes)->r=>r.map_err(|_|"closed"),
        }
    }
}

fn next(bytes: Vec<u8>) -> Result<Command> {
    serde_json::from_slice(&bytes).map_err(|_| "invalid_command")
}

pub(super) fn detach(endpoint: &Endpoint, session: &str, client: &str) -> bool {
    if !key(session) || !key(client) {
        return false;
    }
    let Ok(http) = Http::new(endpoint, bounded(0).1) else { return false };
    http.api
        .post(format!("{}/session/{session}/detach", http.url))
        .header("Authorization", http.token)
        .header("X-Qwen-Client-Id", client)
        .config()
        .timeout_global(Some(Duration::from_millis(300)))
        .build()
        .send_empty()
        .is_ok_and(|r| matches!(r.status().as_u16(), 204 | 404))
}

pub(super) fn run(endpoint: Endpoint, route: WorkspaceRoute, commands: Receiver<Vec<u8>>, output: Sender<Vec<u8>>, stop: Receiver<()>, registered: Sender<(String, String)>) -> std::result::Result<(), ()> {
    let sink = Sink { output: &output, stop: &stop };
    match session(endpoint, route, commands, &sink, registered) {
        Ok(()) | Err("closed") => Ok(()),
        Err(code) => {
            let _ = sink.send(json!({"type":"error","code":code}));
            Err(())
        }
    }
}

fn session(endpoint: Endpoint, route: WorkspaceRoute, commands: Receiver<Vec<u8>>, sink: &Sink<'_>, registered: Sender<(String, String)>) -> Result<()> {
    let first = select_biased! {recv(sink.stop)->_=>return Ok(()),recv(commands)->msg=>next(msg.map_err(|_|"closed")?)?};
    if !matches!(first, Command::Open(_) | Command::Login) {
        return Err("invalid_command");
    }
    let mut http = Http::new(&endpoint, sink.stop.clone())?;
    let caps = http.capabilities()?;
    let workspace = route.verify(sink.stop, |allow_registration| http.workspace(&route.cwd, &caps, allow_registration))?;
    let cwd = route.cwd;
    let Command::Open(opening) = first else { return http.login(&cwd, sink) };
    http.workspace.clone_from(&workspace);
    http.features = caps["features"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
    let probe = opening.probe;
    let cursor = opening.checkpoint(&endpoint.generation, &workspace)?;
    let mut session = if probe {
        http.probe(&workspace)?
    } else {
        match http.open(&cwd, &opening, &registered) {
            Err("auth_required") => {
                sink.send(json!({"type":"error","code":"auth_required","authMethods":http.methods}))?;
                return Ok(());
            }
            other => other?,
        }
    };
    session["qwenInventory"] = if probe || http.has("workspace_memory") || http.has("workspace_tools") { http.inventory(&cwd, &workspace, probe) } else { Value::Null };
    let mut stream = if probe { None } else { Some(stream::Subscription::start(&http, endpoint.generation.clone(), workspace.clone(), cursor)?) };
    sink.send(json!({"type":"ready","session":session,"version":caps["qwenCodeVersion"],"capabilities":{"features":caps["features"],"limits":caps["limits"]},"workspace":workspace,"generation":endpoint.generation}))?;
    let Some(ref mut stream) = stream else {
        select_biased! {recv(sink.stop)->_=>return Ok(()),recv(commands)->_=>return Ok(())}
    };
    let heartbeat = crossbeam_channel::tick(Duration::from_secs(15));
    let heartbeat_enabled = caps["features"].as_array().is_some_and(|a| a.iter().any(|f| f == "client_heartbeat"));
    loop {
        crossbeam_channel::select! {
            recv(sink.stop)->_=>return Ok(()),
            recv(heartbeat)->_=>if heartbeat_enabled{
                let (status,_)=http.call(&format!("/session/{}/heartbeat",http.session),Some(&json!({})))?;
                if !(200..300).contains(&status){return Err("client_evicted")}
            },
            recv(stream.events)->frame=>stream.apply(frame.ok(),&http,sink)?,
            recv(commands)->line=>{
                let command=next(line.map_err(|_|"closed")?)?;
                match command {
                    Command::Request{id,method,path,body} if allowed(&method,&path) && (matches!(method,Method::Post)==body.is_some())=>{
                        let (status,result)=http.dispatch(&format!("/session/{}{path}",http.session),body.as_ref(),matches!(method,Method::Delete)).unwrap_or_default();
                        sink.send(json!({"type":"response","id":id,"status":status,"body":result}))?;
                    }
                    Command::Sync=>sink.send(http.sync()?)?,
                    _=>return Err("invalid_command")
                }
            },
        }
    }
}
