use super::*;
use std::time::Instant;
use syntra_core::records::QwenInventory;

#[cfg(test)]
mod tests;

const STATUS: &str = "/workspace/auth/status";
const FLOW: &str = "/workspace/auth/device-flow";
const PROVIDER: &str = "qwen-oauth";

fn available(status: &Value, cwd: &str) -> bool {
    status["v"] == 1 && status["workspaceCwd"] == cwd && status["supportedDeviceFlowProviders"].as_array().is_some_and(|providers| providers.iter().any(|id| id == PROVIDER))
}

fn names(value: &Value, field: &str) -> Option<Vec<String>> {
    let rows = value[field].as_array()?;
    if rows.is_empty() && value["errors"].as_array().is_some_and(|errors| !errors.is_empty()) {
        return None;
    }
    let mut result = Vec::new();
    for row in rows.iter().take(512) {
        let Some(name) = row["name"].as_str().or_else(|| row.as_str()).filter(|name| QwenInventory::valid_name(name)) else { continue };
        if !result.iter().any(|item| item == name) {
            result.push(name.to_owned());
            if result.len() >= 128 {
                break;
            }
        }
    }
    Some(result)
}

fn outcome(result: &Value) -> &'static str {
    match (result["status"].as_str(), result["errorKind"].as_str()) {
        (Some("authorized"), None) => "authorized",
        (Some("expired"), _) | (Some("error"), Some("expired_token")) => "expired",
        (Some("error"), Some("access_denied")) => "denied",
        (Some("error"), Some("upstream_error")) => "offline",
        (Some("cancelled"), _) => "cancelled",
        _ => "failed",
    }
}

impl Http {
    fn optional(&self, path: &str, deadline: Instant) -> Option<Value> {
        if !matches!(self.stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
            return None;
        }
        let timeout = deadline.checked_duration_since(Instant::now())?.min(Duration::from_secs(1));
        let response = self.api.get(format!("{}{path}", self.url)).header("Authorization", self.token.clone()).config().timeout_global(Some(timeout)).build().call().ok()?;
        if response.status() != 200 {
            return None;
        }
        let mut bytes = Vec::new();
        response.into_body().into_reader().take((1 << 20) + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() > 1 << 20 {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }

    pub(super) fn inventory(&self, cwd: &str, workspace: &str, probe: bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(if probe { 3 } else { 1 });
        let browser = probe && self.optional(STATUS, deadline).is_some_and(|v| available(&v, cwd));
        let scoped = |path: &str| {
            self.optional(&format!("/workspaces/{workspace}/{path}"), deadline)
                .filter(|v| v["v"] == 1 && v["workspaceCwd"] == cwd && (path == "memory" || v["initialized"] != false) && v["trusted"] != false && v.get("workspaceId").is_none_or(|id| id == workspace))
                .unwrap_or_default()
        };
        let memory = scoped("memory");
        let instruction_files = memory["files"].as_array().map(Vec::len).filter(|&n| memory["fileCount"] == n && memory["errors"].as_array().is_none_or(Vec::is_empty));
        let inventory = QwenInventory {
            instruction_files,
            browser,
            tools: names(&scoped("tools"), "tools"),
            skills: names(&scoped("skills"), "skills"),
            mcp: names(&scoped("mcp"), "servers"),
            agents: names(&scoped("agents"), "agents"),
            extensions: names(&scoped("extensions"), "extensions"),
            hooks: scoped("hooks")["hooks"].as_array().map(Vec::len),
        };
        json!(inventory)
    }

    pub(super) fn login(&mut self, cwd: &str, sink: &Sink<'_>) -> Result<()> {
        let status = self.get(STATUS)?;
        if !available(&status, cwd) {
            return Err("unsupported");
        }
        if status["pendingDeviceFlows"].as_array().is_none_or(|pending| pending.iter().any(|flow| flow["providerId"] == PROVIDER)) {
            return Err("busy");
        }
        self.client = super::super::random_id().map_err(|_| "auth")?;
        let (code, flow) = self.call(FLOW, Some(&json!({"providerId":PROVIDER})))?;
        match code {
            200 | 409 | 429 => return Err("busy"),
            400 | 404 => return Err("unsupported"),
            502..=504 => return Err("offline"),
            201 if flow["attached"] == false && flow["providerId"] == PROVIDER && flow["initiatorClientId"] == self.client => {}
            _ => return Err("auth"),
        }
        let id = flow["deviceFlowId"].as_str().filter(|id| key(id)).ok_or("auth")?;
        let path = format!("{FLOW}/{id}");
        let result = self.poll_login(&path, id, &flow, sink);
        if result.is_err() {
            let _ = self.api.delete(format!("{}{path}", self.url)).header("Authorization", self.token.clone()).header("X-Qwen-Client-Id", &self.client).config().timeout_global(Some(Duration::from_millis(500))).build().call();
        }
        result
    }

    fn poll_login(&self, path: &str, id: &str, flow: &Value, sink: &Sink<'_>) -> Result<()> {
        let url = flow["verificationUriComplete"].as_str().filter(|url| QwenInventory::verification_url(url)).ok_or("unsupported")?;
        if flow["status"] != "pending" {
            return Err("auth");
        }
        sink.send(json!({"type":"login","status":"pending","url":url}))?;
        let deadline = Instant::now() + Duration::from_secs(290);
        let mut interval = flow["intervalMs"].as_u64().unwrap_or(2000);
        loop {
            if Instant::now() >= deadline {
                return Err("expired");
            }
            if !matches!(sink.stop.recv_timeout(Duration::from_millis(interval.clamp(1000, 5000))), Err(crossbeam_channel::RecvTimeoutError::Timeout)) {
                return Err("closed");
            }
            let current = self.get(path)?;
            if current["deviceFlowId"] != id || current["providerId"] != PROVIDER || current["initiatorClientId"] != self.client {
                return Err("auth");
            }
            if current["status"] != "pending" {
                return sink.send(json!({"type":"login","status":outcome(&current)}));
            }
            interval = current["intervalMs"].as_u64().unwrap_or(interval);
        }
    }
}
