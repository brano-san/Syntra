use super::*;
use serde_json::{json, Value};
use syntra_core::quota::QuotaProfile;
use syntra_providers::claude::init_account_tag;
use syntra_providers::codex::sample;

const MAX_BYTES: usize = 65_536;
const INIT: &str = "side-init";
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(35);
const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(18);

enum Phase {
    Launch,
    Initialize,
    Answer,
    Latest { thread: NativeId, finished: u32 },
    Sample { thread: NativeId, turn: NativeId },
}

pub(super) struct Call {
    pub(super) session: SessionId,
    parent: ConnectionId,
    request: Option<u64>,
    profile: QuotaProfile,
    owner: u64,
    pub deadline: Instant,
    phase: Phase,
    input: String,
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
    fn prompt_ready(&self, id: SessionId, conn: ConnectionId, turn: &NativeId) -> bool {
        let Some(s) = self.sessions.get(&id) else { return false };
        let status = s.state.status();
        self.settings.prompt_suggestions
            && self.closing.is_none()
            && self.settings.enabled(s.meta.provider)
            && !s.meta.archived
            && !s.failed
            && !s.replacing
            && !self.storage.deleting(id)
            && !self.queues.contains_key(&id)
            && s.pending.is_none()
            && s.waiting.is_none()
            && s.resuming.is_none()
            && s.connection() == Some(conn)
            && self.processes.get(&conn).is_some_and(|p| p.members.contains(&id) && !p.signed_out)
            && status.link == Link::Ready
            && status.turn.is_none()
            && status.approvals.is_empty()
            && status.last_finished_turn.as_ref() == Some(turn)
            && status.last_outcome == Some(TurnOutcome::Completed)
    }

    pub(super) fn offer_prompt(&mut self, session: SessionId, connection: ConnectionId, turn: NativeId, text: String) {
        if self.prompt_ready(session, connection, &turn) && syntra_providers::valid_prompt_suggestion(&text) {
            self.publish_one(session);
            self.emit(Update::PromptSuggestion { session, connection, turn, text: text.trim().into() });
        }
    }

    pub(super) fn suggest_prompt(&mut self, session: SessionId, parent: ConnectionId, turn: NativeId) {
        if !self.prompt_ready(session, parent, &turn) || self.sides.len() >= 8 || self.sides.values().any(|q| q.session == session) {
            return;
        }
        let s = &self.sessions[&session];
        let status = s.state.status();
        let stamp = (parent, status.finished_turns);
        if s.meta.provider != ProviderKind::Codex || s.suggested_turn == Some(stamp) {
            return;
        }
        let profile = self.quota.profile(&s.scope());
        let Some(owner) = self.side_owner(session, parent, profile) else { return };
        let Some(thread) = status.ready.as_ref().map(|r| r.external_id.clone()).filter(|id| !id.as_str().trim().is_empty()) else { return };
        let id = ConnectionId::fresh();
        let bytes = sample::suggest(id, &thread, &turn);
        let Some(s) = self.sessions.get_mut(&session) else { return };
        s.suggested_turn = Some(stamp);
        self.sides.insert(id, Call { session, parent, request: None, profile, owner, deadline: self.now + SUGGESTION_TIMEOUT, phase: Phase::Sample { thread, turn }, input: String::new(), reply: String::new(), last: self.now });
        self.write_sample(id, parent, bytes);
    }

    fn side_owner(&self, session: SessionId, parent: ConnectionId, profile: QuotaProfile) -> Option<u64> {
        let s = self.sessions.get(&session)?;
        let p = self.processes.get(&parent)?;
        if self.closing.is_some()
            || self.storage.deleting(session)
            || s.meta.archived
            || !self.settings.enabled(s.meta.provider)
            || p.adapter.provider() != s.meta.provider
            || !p.members.contains(&session)
            || s.connection() != Some(parent)
            || s.state.status().link != Link::Ready
            || p.signed_out
            || self.signing_in(&p.scope)
            || p.scope != s.scope()
            || self.quota.profile(&p.scope) != profile
            || self.quota.entry(&p.scope).is_some_and(|entry| entry.availability == QuotaAvailability::SignedOut)
        {
            return None;
        }
        let owner = p.adapter.account_tag()?;
        s.meta.history.account.is_none_or(|tag| tag == owner).then_some(owner)
    }

    pub(super) fn ask_side(&mut self, session: SessionId, parent: ConnectionId, request: u64, prompt: &str, profile: QuotaProfile, codex: Option<NativeId>) {
        if let Some(id) = self.sides.iter().find_map(|(&k, q)| (q.session == session && q.parent == parent && q.request.is_none()).then_some(k)) {
            self.abort_side(id);
        }
        let ready = self.side_owner(session, parent, profile).zip(self.processes.get(&parent)).and_then(|(owner, p)| {
            let host = self.hosts.get(&p.scope.target).filter(|h| h.ready)?;
            Some((owner, p, host.generation))
        });
        let Some((owner, process, generation)) = ready.filter(|_| self.sides.len() < 8 && !self.sides.values().any(|q| q.session == session) && prompt.len() <= MAX_BYTES && !prompt.trim().is_empty()) else {
            self.emit(Update::SideReply { session, request, text: String::new(), done: true, failed: true });
            return;
        };
        let connection = ConnectionId::fresh();
        let mut call = Call { session, parent, request: Some(request), profile, owner, deadline: self.now + Duration::from_secs(120), phase: Phase::Launch, input: String::new(), reply: String::new(), last: self.now };
        if process.scope.provider == ProviderKind::Codex {
            call.deadline = self.now + SAMPLE_TIMEOUT;
            let status = self.sessions[&session].state.status();
            let Some(ready) = status.ready.as_ref().filter(|r| !r.external_id.as_str().trim().is_empty() && status.turn.as_ref().map(|t| &t.id) == codex.as_ref()) else {
                self.emit(Update::SideReply { session, request, text: String::new(), done: true, failed: true });
                return;
            };
            let thread = ready.external_id.clone();
            let bytes = if let Some(turn) = codex {
                let bytes = sample::request(connection, &thread, &turn, true, prompt);
                call.phase = Phase::Sample { thread, turn };
                bytes
            } else {
                let bytes = sample::latest(connection, &thread);
                call.phase = Phase::Latest { thread, finished: status.finished_turns };
                call.input = prompt.to_owned();
                bytes
            };
            self.sides.insert(connection, call);
            self.write_sample(connection, parent, bytes);
            return;
        }
        let Some(mut launch) = self.profile_launch(process) else {
            self.emit(Update::SideReply { session, request, text: String::new(), done: true, failed: true });
            return;
        };
        launch.args = options();
        if let Some(model) = &self.sessions[&session].meta.settings.model {
            launch.args.extend(["--model".into(), model.clone()]);
        }
        call.input = json!({"type":"user","message":{"role":"user","content":prompt},"session_id":"","parent_tool_use_id":null}).to_string();
        self.sides.insert(connection, call);
        if self.ports.host.send(HostCommand::Spawn { generation, connection, provider: process.scope.provider, launch, refresh_path: false }).is_err() {
            self.finish_side(connection, true)
        }
    }

    pub(super) fn stop_prompt_sample_for_clear(&mut self, session: SessionId) -> bool {
        if self.sides.values().any(|q| q.session == session && q.request.is_some()) {
            return false;
        }
        if let Some(id) = self.sides.iter().find_map(|(&k, q)| (q.session == session && q.request.is_none()).then_some(k)) {
            self.abort_side(id);
        }
        true
    }

    pub(super) fn cancel_side(&mut self, id: SessionId, req: u64) {
        if let Some(conn) = self.sides.iter().find_map(|(&k, v)| (v.session == id && v.request == Some(req)).then_some(k)) {
            self.abort_side(conn);
        }
    }

    fn side_active(&self, q: &Call) -> bool {
        if q.deadline <= self.now || self.side_owner(q.session, q.parent, q.profile) != Some(q.owner) {
            return false;
        }
        let status = self.sessions[&q.session].state.status();
        match &q.phase {
            Phase::Sample { turn, .. } if q.request.is_none() && !self.prompt_ready(q.session, q.parent, turn) => false,
            Phase::Latest { finished, .. } if status.finished_turns != *finished || status.turn.is_some() => false,
            Phase::Latest { thread, .. } | Phase::Sample { thread, .. } => status.ready.as_ref().is_some_and(|r| &r.external_id == thread),
            _ => true,
        }
    }

    pub(super) fn expire_sides(&mut self) {
        let expired: Vec<_> = self.sides.iter().filter_map(|(&k, q)| (!self.side_active(q)).then_some(k)).collect();
        for connection in expired {
            self.abort_side(connection)
        }
    }

    fn abort_side(&mut self, id: ConnectionId) {
        if let Some(call) = self.sides.get(&id).filter(|q| matches!(q.phase, Phase::Sample { .. }) && self.processes.contains_key(&q.parent)) {
            let parent = call.parent;
            if let Some(p) = self.processes.get_mut(&parent) {
                if let Some(index) = p.samples.iter().position(|(key, _)| *key == Some(id)) {
                    p.samples.remove(index);
                } else if p.samples.len() < 16 {
                    p.samples.push_back((None, sample::cancel(id)));
                    self.pump_samples(parent);
                }
            }
        }
        self.finish_side(id, true);
    }

    fn finish_side(&mut self, connection: ConnectionId, failed: bool) {
        if let Some(q) = self.sides.remove(&connection) {
            if !matches!(q.phase, Phase::Latest { .. } | Phase::Sample { .. }) {
                let _ = self.ports.host.send(HostCommand::Kill { connection, grace: Duration::from_millis(300) });
            }
            if let Some(request) = q.request {
                self.emit(Update::SideReply { session: q.session, request, text: if failed { String::new() } else { q.reply }, done: true, failed });
            } else if let Phase::Sample { turn, .. } = q.phase {
                if !failed {
                    self.offer_prompt(q.session, q.parent, turn, q.reply);
                }
            }
        }
    }

    fn write_side(&mut self, connection: ConnectionId, bytes: Vec<u8>) {
        if self.ports.host.send(HostCommand::Write { connection, bytes, urgent: false, tag: None }).is_err() {
            self.finish_side(connection, true)
        }
    }

    fn write_sample(&mut self, id: ConnectionId, parent: ConnectionId, bytes: Vec<u8>) {
        if let Some(p) = self.processes.get_mut(&parent).filter(|p| p.samples.len() < 16) {
            p.samples.push_back((Some(id), bytes));
            self.pump_samples(parent);
        } else {
            self.finish_side(id, true);
        }
    }

    pub(super) fn pump_samples(&mut self, parent: ConnectionId) {
        while let Some((id, bytes)) = self.processes.get_mut(&parent).filter(|p| p.writing.is_none()).and_then(|p| p.samples.pop_front()) {
            if id.is_some_and(|id| !self.sides.get(&id).is_some_and(|q| self.side_active(q))) {
                continue;
            }
            let tag = Some(NativeId::unique());
            if self.ports.host.send(HostCommand::Write { connection: parent, bytes, urgent: false, tag: tag.clone() }).is_ok() {
                if let Some(p) = self.processes.get_mut(&parent) {
                    p.writing = Some((None, tag, None));
                }
                return;
            }
            if let Some(id) = id {
                self.finish_side(id, true);
            }
        }
    }

    fn side_delta(&mut self, id: ConnectionId, delta: &str) {
        let Some(q) = self.sides.get_mut(&id) else { return };
        let Some(request) = q.request else { return };
        if q.reply.len() + delta.len() > MAX_BYTES {
            self.abort_side(id);
            return;
        }
        q.reply.push_str(delta);
        if self.now.duration_since(q.last) >= Duration::from_millis(80) {
            q.last = self.now;
            let update = Update::SideReply { session: q.session, request, text: q.reply.clone(), done: false, failed: false };
            self.emit(update);
        }
    }

    pub(super) fn sample_event(&mut self, parent: ConnectionId, frame: sample::Frame) {
        let id = frame.id;
        let Some(q) = self.sides.get(&id).filter(|q| q.parent == parent && matches!(q.phase, Phase::Latest { .. } | Phase::Sample { .. })) else { return };
        if !self.side_active(q) {
            self.abort_side(id);
            return;
        }
        let Some(q) = self.sides.get_mut(&id) else { return };
        match (&q.phase, frame.event) {
            (Phase::Latest { thread, .. }, sample::Event::Latest(turn)) => {
                let bytes = sample::request(id, thread, &turn, false, &q.input);
                q.input = String::new();
                q.deadline = self.now + SAMPLE_TIMEOUT;
                q.phase = Phase::Sample { thread: thread.clone(), turn };
                self.write_sample(id, parent, bytes);
            }
            (Phase::Sample { .. }, sample::Event::Delta(text)) => self.side_delta(id, &text),
            (Phase::Sample { turn, .. }, sample::Event::Answer { turn: source, text }) if *turn == source => {
                q.reply = text;
                self.finish_side(id, false);
            }
            (Phase::Sample { .. }, sample::Event::Latest(_)) => {}
            _ => self.finish_side(id, true),
        }
    }

    pub(super) fn side_event(&mut self, event: &HostEvent) -> bool {
        use HostEvent::*;
        let connection = match *event {
            Spawned { connection, .. } | SpawnFailed { connection, .. } | Written { connection, .. } | Line { connection, .. } | LineTooLong { connection, .. } | Exited { connection, .. } => connection,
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
                        self.write_side(connection, input.into_bytes());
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
                    self.side_delta(connection, v["event"]["delta"]["text"].as_str().unwrap_or_default());
                }
            }
            _ => self.finish_side(connection, true),
        }
        true
    }
}
