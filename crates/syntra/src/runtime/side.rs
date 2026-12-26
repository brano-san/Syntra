use super::*;
use serde_json::{json, Value};
use syntra_core::quota::QuotaProfile;
use syntra_providers::claude::init_account_tag;

const MAX_BYTES: usize = 65_536;
const INIT: &str = "side-init";

enum Phase {
    Launch,
    Initialize,
    Answer,
}

pub(super) struct Call {
    session: SessionId,
    parent: ConnectionId,
    request: u64,
    profile: QuotaProfile,
    owner: u64,
    pub deadline: Instant,
    phase: Phase,
    input: Vec<u8>,
    reply: String,
    last: Instant,
}

fn options() -> Vec<String> {
    [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--safe-mode",
        "--tools",
        "",
        "--disallowedTools",
        "*",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "--no-session-persistence",
        "--permission-mode",
        "dontAsk",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn unsafe_frame(frame: &Value) -> bool {
    let uses_tool = |item: &Value| item["type"].as_str().is_some_and(|kind| kind.contains("tool_use") || kind.contains("tool_result"));
    frame["type"] == "control_request"
        || frame["tools"].as_array().is_some_and(|tools| !tools.is_empty())
        || frame["permissionMode"].as_str().is_some_and(|mode| mode != "dontAsk")
        || uses_tool(&frame["event"]["content_block"])
        || frame["message"]["content"].as_array().is_some_and(|content| content.iter().any(uses_tool))
}

impl Engine {
    fn side_owner(&self, session: SessionId, parent: ConnectionId, profile: QuotaProfile) -> Option<u64> {
        let s = self.sessions.get(&session)?;
        let p = self.processes.get(&parent)?;
        if self.closing.is_some()
            || self.storage.deleting(session)
            || s.meta.archived
            || s.meta.provider != ProviderKind::Claude
            || !self.settings.enabled(ProviderKind::Claude)
            || s.connection() != Some(parent)
            || s.state.status().link != Link::Ready
            || p.signed_out
            || p.scope != s.scope()
            || self.quota.profile(&p.scope) != profile
            || self.quota.entry(&p.scope).is_some_and(|entry| entry.availability == QuotaAvailability::SignedOut)
        {
            return None;
        }
        let owner = p.adapter.account_tag()?;
        s.meta.history.account.is_none_or(|tag| tag == owner).then_some(owner)
    }

    pub(super) fn ask_side(&mut self, session: SessionId, parent: ConnectionId, request: u64, prompt: &str, profile: QuotaProfile) {
        let ready = self.side_owner(session, parent, profile).zip(self.processes.get(&parent)).and_then(|(owner, p)| {
            let host = self.hosts.get(&p.scope.target).filter(|h| h.ready)?;
            Some((owner, p, host.generation))
        });
        let Some((owner, process, generation)) = ready.filter(|_| self.sides.len() < 8 && !self.sides.values().any(|q| q.session == session) && prompt.len() <= MAX_BYTES && !prompt.trim().is_empty()) else {
            self.emit(Update::SideReply { session, request, text: String::new(), done: true, failed: true });
            return;
        };
        let mut launch = process.adapter.launch();
        launch.args = options();
        if let Some(model) = &self.sessions[&session].meta.settings.model {
            launch.args.extend(["--model".into(), model.clone()]);
        }
        let connection = ConnectionId::fresh();
        let input = json!({"type":"user","message":{"role":"user","content":prompt},"session_id":"","parent_tool_use_id":null}).to_string().into_bytes();
        let call = Call { session, parent, request, profile, owner, deadline: self.now + Duration::from_secs(120), phase: Phase::Launch, input, reply: String::new(), last: self.now };
        self.sides.insert(connection, call);
        if self.ports.host.send(HostCommand::Spawn { generation, connection, launch }).is_err() {
            self.finish_side(connection, true)
        }
    }

    pub(super) fn cancel_side(&mut self, id: SessionId, req: u64) {
        if let Some(conn) = self.sides.iter().find_map(|(&k, v)| (v.session == id && v.request == req).then_some(k)) {
            self.finish_side(conn, true);
        }
    }

    fn side_active(&self, q: &Call) -> bool {
        q.deadline > self.now && self.side_owner(q.session, q.parent, q.profile) == Some(q.owner)
    }

    pub(super) fn expire_sides(&mut self) {
        let expired: Vec<_> = self.sides.iter().filter_map(|(&k, q)| (!self.side_active(q)).then_some(k)).collect();
        for connection in expired {
            self.finish_side(connection, true)
        }
    }

    fn finish_side(&mut self, connection: ConnectionId, failed: bool) {
        if let Some(q) = self.sides.remove(&connection) {
            let _ = self.ports.host.send(HostCommand::Kill { connection, grace: Duration::from_millis(300) });
            self.emit(Update::SideReply { session: q.session, request: q.request, text: if failed { String::new() } else { q.reply }, done: true, failed });
        }
    }

    fn write_side(&mut self, connection: ConnectionId, bytes: Vec<u8>) {
        if self.ports.host.send(HostCommand::Write { connection, bytes, urgent: false, tag: None }).is_err() {
            self.finish_side(connection, true)
        }
    }

    pub(super) fn side_event(&mut self, event: &HostEvent) -> bool {
        use HostEvent::*;
        let connection = match *event {
            Spawned { connection, .. } | SpawnFailed { connection, .. } | Written { connection, .. } | Line { connection, .. } | LineTooLong { connection } | Exited { connection, .. } => connection,
            _ => return false,
        };
        let Some(q) = self.sides.get(&connection) else { return false };
        if !self.side_active(q) {
            self.finish_side(connection, true);
            return true;
        }
        let Some(q) = self.sides.get_mut(&connection) else { return false };
        match event {
            Spawned { executable, .. } => {
                if self.processes.get(&q.parent).and_then(|p| p.executable.as_ref()) != Some(executable) {
                    self.finish_side(connection, true);
                } else if matches!(q.phase, Phase::Launch) {
                    q.phase = Phase::Initialize;
                    self.write_side(connection, json!({"type":"control_request","request_id":INIT,"request":{"subtype":"initialize"}}).to_string().into_bytes());
                }
            }
            Written { .. } => {}
            Line { bytes, .. } => {
                let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
                    self.finish_side(connection, true);
                    return true;
                };
                if unsafe_frame(&v) || !v["type"].is_string() {
                    self.finish_side(connection, true);
                } else if v["type"] == "control_response" {
                    let response = &v["response"];
                    let data = &response["response"];
                    if !matches!(q.phase, Phase::Initialize) || response["request_id"] != INIT || response["subtype"] != "success" || data["current_permission_mode"] != "dontAsk" || unsafe_frame(data) || init_account_tag(data) != Some(q.owner) {
                        self.finish_side(connection, true);
                    } else {
                        q.phase = Phase::Answer;
                        let input = std::mem::take(&mut q.input);
                        self.write_side(connection, input);
                    }
                } else if !matches!(q.phase, Phase::Answer) {
                    if v["type"] != "system" && v["type"] != "rate_limit_event" {
                        self.finish_side(connection, true);
                    }
                } else if v["type"] == "result" {
                    let result = v["result"].as_str().unwrap_or_default();
                    if result.len() > MAX_BYTES || v["subtype"] != "success" || v["is_error"] == true {
                        self.finish_side(connection, true);
                    } else {
                        if !result.is_empty() {
                            q.reply = result.to_owned();
                        }
                        let failed = q.reply.trim().is_empty();
                        self.finish_side(connection, failed);
                    }
                } else if v["type"] == "stream_event" && v["event"]["delta"]["type"] == "text_delta" {
                    let delta = v["event"]["delta"]["text"].as_str().unwrap_or_default();
                    if q.reply.len() + delta.len() > MAX_BYTES {
                        self.finish_side(connection, true);
                        return true;
                    }
                    q.reply.push_str(delta);
                    if self.now.duration_since(q.last) >= Duration::from_millis(80) {
                        q.last = self.now;
                        let update = Update::SideReply { session: q.session, request: q.request, text: q.reply.clone(), done: false, failed: false };
                        self.emit(update)
                    }
                }
            }
            _ => self.finish_side(connection, true),
        }
        true
    }
}
