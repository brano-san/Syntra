use super::*;
use serde::Deserialize;
use ureq::http::{HeaderValue, Response};

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub(super) enum Method {
    Get,
    Post,
    Patch,
    Delete,
}

#[derive(Deserialize)]
pub(super) struct Request {
    pub(super) id: u64,
    pub(super) method: Method,
    pub(super) path: String,
    #[serde(default)]
    pub(super) directory: String,
    pub(super) body: Option<Value>,
}

impl Request {
    pub(super) fn route(&self) -> &str {
        self.path.split_once('?').map_or(&self.path, |(route, _)| route)
    }

    pub(super) fn long_running(&self) -> bool {
        self.method == Method::Post && matches!(self.route().rsplit('/').next(), Some("command" | "summarize"))
    }

    fn allowed(&self) -> bool {
        let route = self.route();
        if self.path.len() > 8192 || self.directory.len() > 32768 || self.path.contains(['#', '\\']) || self.path.chars().any(char::is_control) {
            return false;
        }
        let segment = |s: &str| !s.is_empty() && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
        match (&self.method, route.split('/').collect::<Vec<_>>().as_slice()) {
            (Method::Get, ["", "experimental", "session"]) => true,
            (Method::Get, ["", "global", "health"] | ["", "agent" | "provider" | "command" | "permission" | "question" | "session" | "path" | "skill" | "mcp"] | ["", "provider", "auth"] | ["", "project", "current"] | ["", "experimental", "tool", "ids"]) => true,
            (Method::Get, ["", "session", id] | ["", "session", id, "children" | "message" | "diff" | "todo"]) => segment(id),
            (Method::Get, ["", "session", id, "message", message]) => segment(id) && segment(message),
            (Method::Post, ["", "control"]) => self.path == "/control" && self.body.is_some(),
            (Method::Post, ["", "session"]) => true,
            (Method::Patch, ["", "session", id]) => segment(id) && id.starts_with("ses_") && self.body.as_ref() == Some(&json!({"permission":[{"permission":"*","pattern":"*","action":"ask"}]})),
            (Method::Post, ["", "session", id, "fork"]) => segment(id) && id.starts_with("ses_"),
            (Method::Post, ["", "session", id, "prompt_async" | "abort" | "summarize" | "command"] | ["", "permission", id, "reply"] | ["", "question", id, "reply" | "reject"]) => segment(id),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Client {
    pub(super) origin: String,
    auth: HeaderValue,
    api: ureq::Agent,
    stream: ureq::Agent,
}

pub(super) fn content_type(response: &Response<ureq::Body>, expected: &str) -> bool {
    response.headers().get("content-type").and_then(|v| v.to_str().ok()).and_then(|v| v.split(';').next()).is_some_and(|v| v.trim().eq_ignore_ascii_case(expected))
}

fn client(deadline: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .max_idle_age(Duration::from_secs(2))
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(deadline)
        .timeout_recv_response(Some(Duration::from_secs(12)))
        .timeout_per_read(Some(Duration::from_secs(40)))
        .build()
        .new_agent()
}

impl Client {
    pub(super) fn new(port: u16, auth: String) -> Result<Self, HostError> {
        let mut auth = HeaderValue::from_str(&auth).map_err(|_| authentication())?;
        auth.set_sensitive(true);
        Ok(Self { origin: format!("http://127.0.0.1:{port}"), auth, api: client(Some(Duration::from_secs(15))), stream: client(None) })
    }

    pub(super) fn verify(&self, pid: u32) -> Result<(), HostError> {
        let url = format!("{}/api/info", self.origin);
        let response = self.api.get(&url).call().map_err(|_| unavailable())?;
        if response.status() != 401 {
            return Err(authentication());
        }
        let response = self.api.get(&url).header("Authorization", self.auth.clone()).call().map_err(|_| unavailable())?;
        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(authentication());
        }
        if response.status() != 200 || !content_type(&response, "application/json") {
            return Err(incompatible());
        }
        let info: Value = serde_json::from_reader(response.into_body().into_reader().take(4096)).map_err(|_| incompatible())?;
        if info["pid"] != pid || !info["version"].as_str().is_some_and(syntra_core::maintenance::supported_opencode_version) {
            return Err(incompatible());
        }
        Ok(())
    }

    pub(super) fn events(&self) -> Result<Response<ureq::Body>, HostError> {
        self.stream.get(format!("{}/api/event", self.origin)).header("Authorization", self.auth.clone()).header("Accept", "text/event-stream").call().map_err(|_| unavailable())
    }

    pub(super) fn call(&self, method: Method, path: &str, params: &[(&str, &str)], body: Option<&Value>) -> Result<Value, u16> {
        let url = format!("{}/api{path}", self.origin);
        let auth = || self.auth.clone();
        let response = match method {
            Method::Get => self.api.get(url).header("Authorization", auth()).query_pairs(params.iter().copied()).call(),
            Method::Delete => self.api.delete(url).header("Authorization", auth()).query_pairs(params.iter().copied()).call(),
            Method::Post | Method::Patch => {
                let req = if method == Method::Post { self.api.post(url) } else { self.api.patch(url) };
                let req = req.header("Authorization", auth()).query_pairs(params.iter().copied());
                if let Some(data) = body {
                    req.header("Content-Type", "application/json").send(serde_json::to_vec(data).map_err(|_| 0u16)?)
                } else {
                    req.send_empty()
                }
            }
        }
        .map_err(|_| 0u16)?;
        let status = response.status().as_u16();
        if status == 204 {
            return Ok(Value::Null);
        }
        if status != 200 {
            return Err(status);
        }
        if !content_type(&response, "application/json") {
            return Err(0);
        }
        let mut bytes = Vec::new();
        response.into_body().into_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut bytes).map_err(|_| 0u16)?;
        if bytes.len() > MAX_BODY {
            return Err(0);
        }
        serde_json::from_slice(&bytes).map_err(|_| 0u16)
    }
    pub(super) fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, u16> {
        self.call(Method::Get, path, params, None)
    }
    pub(super) fn execute(&self, request: Request, _long: bool) -> Value {
        let id = request.id;
        if !request.allowed() {
            return json!({"id":id,"status":0});
        }
        match self.operation(&request) {
            Ok(body) => json!({"id":id,"status":200,"body":body}),
            Err(status) => json!({"id":id,"status":status}),
        }
    }
}
