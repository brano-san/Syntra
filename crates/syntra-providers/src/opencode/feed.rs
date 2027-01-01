use crate::{Outbox, ReplyKey};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use syntra_core::command::{Answers, credential_marker};
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::phrase;

mod approvals;
mod telemetry;
pub(super) mod tools;
#[cfg(test)]
mod tests;

const MAX_PARTS: usize = 4096;
const MAX_MESSAGES: usize = 1024;
const MAX_CHILDREN: usize = 64;
const RECENT_EVENTS: usize = 2048;

fn key(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty() && s.len() <= 192 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
}

fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn safe(text: &str) -> bool {
    !text.contains(['\0', '\u{1e}', '\u{1f}']) && !credential_marker(text)
}

fn visible(text: &str) -> &str {
    if safe(text) {
        text
    } else {
        phrase!("Sensitive content hidden", "Скрыто потенциально конфиденциальное содержимое")
    }
}

fn operation_key(session: &str, message: &str, call: &str) -> NativeId {
    format!("oc:{session}:{message}:{call}").into()
}

#[derive(Default)]
struct Message {
    cwd: Option<String>,
    usage: Option<TurnUsage>,
    complete: bool,
}

enum Part {
    Text { bytes: usize, done: bool },
    Tool { done: bool, input: Option<String> },
}

struct Turn {
    id: NativeId,
    parent: NativeId,
    model: Option<String>,
    retry: Option<u64>,
    quota: bool,
    stopped: bool,
    denied: bool,
    changes: Vec<FileChange>,
    writes: Vec<(NativeId, String, OperationResult)>,
}

pub(super) struct Feed {
    session: SessionId,
    connection: ConnectionId,
    external: NativeId,
    turn: Option<Turn>,
    telemetry: telemetry::Telemetry,
    pub(super) worker_floor: u32,
    children: HashMap<String, Worker>,
    messages: HashMap<(Scope, String), Message>,
    parts: HashMap<(Scope, NativeId), Part>,
    approvals: approvals::Approvals,
    recent: VecDeque<String>,
    seen: HashSet<String>,
    overflow: bool,
}

impl Feed {
    pub(super) fn new(connection: ConnectionId, session: SessionId, external: NativeId) -> Self {
        Self {
            session,
            connection,
            external,
            worker_floor: 0,
            turn: None,
            telemetry: Default::default(),
            children: HashMap::new(),
            messages: HashMap::new(),
            parts: HashMap::new(),
            approvals: Default::default(),
            recent: VecDeque::new(),
            seen: HashSet::new(),
            overflow: false,
        }
    }

    pub(super) fn children(&self) -> Vec<String> {
        self.children.keys().cloned().collect()
    }

    pub(super) fn active_children(&self) -> Vec<String> {
        self.children.iter().filter(|(_, c)| c.status == WorkerStatus::Running).map(|(id, _)| id.clone()).collect()
    }
    pub(super) fn denied(&self) -> bool {
        self.turn.as_ref().is_some_and(|t| t.denied)
    }

    pub(super) fn begin(&mut self, turn: NativeId, parent: NativeId) {
        self.turn = Some(Turn { id: turn, parent, model: None, retry: None, quota: false, stopped: false, denied: false, changes: Vec::new(), writes: Vec::new() });
        self.telemetry.begin();
        self.overflow = false;
        self.messages.retain(|(scope, _), _| matches!(scope,Scope::Worker(id) if self.children.get(id.as_str()).is_some_and(|w| w.status==WorkerStatus::Running)));
        self.parts.retain(|(scope, _), _| matches!(scope,Scope::Worker(id) if self.children.get(id.as_str()).is_some_and(|w| w.status==WorkerStatus::Running)));
    }

    fn scope(&self, sid: &str) -> Option<Scope> {
        if sid == self.external.as_str() {
            self.turn.as_ref().map(|_| Scope::Foreground)
        } else {
            self.children.get(sid).filter(|child| child.status != WorkerStatus::Stopped).map(|w| Scope::Worker(w.id.clone()))
        }
    }

    fn limit(&mut self, out: &mut Outbox) {
        if !self.overflow {
            self.overflow = true;
            out.emit(
                self.session,
                Scope::Foreground,
                AgentEvent::Notice {
                    severity: Severity::Warning,
                    text: phrase!("OpenCode exceeded the live display limit. Stop and reopen this conversation to check the remaining work.", "OpenCode превысил лимит отображения. Остановите ход и снова откройте чат для проверки оставшейся работы.").into(),
                    detail: None,
                },
            );
        }
    }

    pub(super) fn event(&mut self, event: &Value, out: &mut Outbox) {
        let p = &event["properties"];
        let name = field(event, "type");
        if matches!(name, "session.created" | "session.updated") {
            self.child(&p["info"], name == "session.created", out);
            return;
        }
        let sid = if name == "session.deleted" { key(&p["info"]["id"]).or_else(|| key(&p["sessionID"])) } else { key(&p["sessionID"]).or_else(|| key(&p["info"]["sessionID"])).or_else(|| key(&p["part"]["sessionID"])) };
        let Some(sid) = sid else { return };
        let Some(scope) = self.scope(sid) else { return };
        if let Some(id) = key(&event["id"]) {
            if !self.seen.insert(id.to_owned()) {
                return;
            }
            self.recent.push_back(id.to_owned());
            if self.recent.len() > RECENT_EVENTS {
                if let Some(old) = self.recent.pop_front() {
                    self.seen.remove(&old);
                }
            }
        }
        match name {
            "message.updated" if p["info"]["sessionID"] == sid => {
                self.message(&p["info"], out);
                self.retry_waiting(out);
            }
            "message.part.updated" if p["part"]["sessionID"] == sid => {
                if scope == Scope::Foreground && p["part"]["type"] == "compaction" && p["part"]["auto"] == true {
                    self.start_compaction(&p["part"], out)
                } else {
                    self.part(&p["part"], false, out)
                }
            }
            "message.part.delta" if p["field"] == "text" => {
                let (Some(message), Some(part), Some(text)) = (key(&p["messageID"]), key(&p["partID"]), p["delta"].as_str()) else { return };
                let id = operation_key(sid, message, part);
                if let Some(Part::Text { bytes, done: false }) = self.parts.get_mut(&(scope.clone(), id.clone())) {
                    *bytes = bytes.saturating_add(text.len());
                    out.emit(self.session, scope, AgentEvent::TextDelta { key: id, text: text.into() });
                }
            }
            "permission.asked" | "question.asked" => self.ask(p, name == "question.asked", out),
            "permission.replied" | "question.replied" | "question.rejected" => self.resolve(p, name, out),
            "session.status" => self.status(sid, &p["status"], out),
            "session.idle" => self.child_status(sid, WorkerStatus::Idle, out),
            "session.deleted" => self.child_status(sid, WorkerStatus::Stopped, out),
            "session.compacted" if scope == Scope::Foreground => self.finish_automatic_compaction(out),
            "session.compacted" => out.emit(self.session, scope, AgentEvent::HistoryBoundary { compacted: true, automatic: true }),
            _ => {}
        }
    }

    pub(super) fn snapshot(&mut self, path: &str, body: &Value, out: &mut Outbox) {
        let path = path.split('?').next().unwrap_or_default();
        match path {
            "/permission" | "/question" if body.is_array() => self.requests(items(body), path == "/question", out),
            "/session/status" if body.is_object() => {
                for child in self.children() {
                    if body.get(&child).is_none() {
                        if self.children.get(&child).is_some_and(|c| c.status == WorkerStatus::Running) {
                            self.child_status(&child, WorkerStatus::Idle, out);
                        }
                    } else {
                        self.status(&child, &body[&child], out);
                    }
                }
                let sid = self.external.clone();
                self.status(sid.as_str(), &body[sid.as_str()], out);
            }
            _ => {
                let Some((sid, kind)) = path.strip_prefix("/session/").and_then(|path| path.split_once('/')) else { return };
                if self.scope(sid).is_none() && sid != self.external.as_str() {
                    return;
                }
                match kind {
                    "message" => {
                        if sid == self.external.as_str() {
                            self.restore_context(items(body), out);
                        } else if items(body).iter().rev().map(|r| &r["info"]).find(|i| i["sessionID"] == sid && i["role"] == "assistant").is_some_and(|i| i["time"]["created"].is_number() && i["time"]["completed"].is_null()) {
                            self.child_status(sid, WorkerStatus::Running, out);
                        }
                        for entry in items(body) {
                            let info = &entry["info"];
                            if info["sessionID"] != sid {
                                continue;
                            }
                            self.message(info, out);
                            if info["role"] != "assistant" {
                                continue;
                            }
                            for part in items(&entry["parts"]) {
                                if part["sessionID"] == sid && part["messageID"] == info["id"] {
                                    self.part(part, info["time"]["completed"].is_number(), out);
                                }
                            }
                        }
                        self.retry_waiting(out);
                    }
                    "children" => {
                        for info in items(body) {
                            if info["parentID"] == sid {
                                self.child(info, false, out)
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn message(&mut self, info: &Value, out: &mut Outbox) {
        let (Some(sid), Some(id)) = (key(&info["sessionID"]), key(&info["id"])) else { return };
        let Some(scope) = self.scope(sid) else { return };
        if info["role"] != "assistant" {
            if scope == Scope::Foreground && info["role"] == "user" && info["summary"]["diffs"].is_array() {
                if let Some(turn) = self.turn.as_mut().filter(|t| t.parent.as_str() == id) {
                    turn.changes = items(&info["summary"]["diffs"]).iter().take(256).filter_map(tools::diff).collect();
                }
            }
            return;
        }
        if scope == Scope::Foreground && self.turn.as_ref().is_none_or(|t| info["parentID"] != t.parent.as_str()) {
            return;
        }
        let index = (scope.clone(), id.to_owned());
        if self.messages.len() >= MAX_MESSAGES && !self.messages.contains_key(&index) {
            self.limit(out);
            return;
        }
        let message = self.messages.entry(index).or_default();
        if message.complete && !info["time"]["completed"].is_number() {
            return;
        }
        if let Some(cwd) = info["path"]["cwd"].as_str().filter(|s| s.len() <= 4096 && safe(s)) {
            message.cwd = Some(cwd.into())
        }
        message.complete = info["time"]["completed"].is_number();
        if let Some(usage) = usage(info) {
            message.usage = Some(usage);
        }
        if scope == Scope::Foreground {
            self.measure(info, out);
        } else if let Some(worker) = self.children.get_mut(sid) {
            if let Some(end) = info["time"]["completed"].as_i64().filter(|n| worker.started_ms.is_none_or(|start| *n >= start)) {
                if worker.ended_ms.is_none_or(|old| end > old) {
                    worker.ended_ms = Some(end);
                    if worker.status != WorkerStatus::Running {
                        out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker.clone()));
                    }
                }
            }
        }
    }

    fn part(&mut self, part: &Value, complete: bool, out: &mut Outbox) {
        let (Some(sid), Some(message), Some(id)) = (key(&part["sessionID"]), key(&part["messageID"]), key(&part["id"])) else { return };
        let Some(scope) = self.scope(sid) else { return };
        let Some(info) = self.messages.get(&(scope.clone(), message.into())) else { return };
        let id = operation_key(sid, message, id);
        let index = (scope.clone(), id.clone());
        if self.parts.len() >= MAX_PARTS && !self.parts.contains_key(&index) {
            self.limit(out);
            return;
        }
        match field(part, "type") {
            "text" if part["synthetic"] != true && part["ignored"] != true => {
                let Some(text) = part["text"].as_str() else { return };
                let Part::Text { bytes, done } = self.parts.entry(index).or_insert(Part::Text { bytes: 0, done: false }) else { return };
                if *done {
                    return;
                }
                if complete || part["time"]["end"].is_number() {
                    *done = true;
                    out.emit(self.session, scope, AgentEvent::TextFinished { key: id, text: text.into() });
                } else if let Some(tail) = text.get(*bytes..).filter(|tail| !tail.is_empty()) {
                    *bytes = text.len();
                    out.emit(self.session, scope, AgentEvent::TextDelta { key: id, text: tail.into() });
                }
            }
            "tool" => self.tool(part, scope, info.cwd.clone(), out),
            _ => {}
        }
    }

    pub(super) fn stop(&mut self, out: &mut Outbox) {
        if let Some(turn) = &mut self.turn {
            turn.stopped = true
        }
        self.withdraw_scope(&Scope::Foreground, out);
    }

    pub(super) fn end(&mut self, out: &mut Outbox) {
        self.withdraw_scope(&Scope::Foreground, out);
        self.finish_telemetry(out);
        let Some(mut turn) = self.turn.take() else { return };
        for change in turn.changes {
            let path = change.path.replace('\\', "/");
            if let Some((_, _, result)) = turn.writes.iter_mut().rev().find(|(_, file, _)| file == &path) {
                result.changes.push(change);
            }
        }
        for (key, _, result) in turn.writes {
            out.emit(self.session, Scope::Foreground, AgentEvent::OperationFinished { key, result });
        }
        let mut total = None;
        let mut partial = false;
        for ((scope, _), msg) in &self.messages {
            if scope != &Scope::Foreground {
                continue;
            }
            partial |= !msg.complete;
            if let Some(next) = msg.usage {
                total = Some(total.map_or(next, |sum| add(sum, next)));
            } else {
                partial = true;
            }
        }
        if let Some(mut usage) = total {
            usage.partial = partial;
            out.emit(self.session, Scope::Foreground, AgentEvent::TurnUsage { turn: turn.id, usage });
        }
    }

    fn child(&mut self, info: &Value, created: bool, out: &mut Outbox) {
        let (Some(sid), Some(parent)) = (key(&info["id"]), key(&info["parentID"])) else { return };
        if sid == self.external.as_str() || sid == parent || !info["workspaceID"].is_null() || (parent != self.external.as_str() && !self.children.contains_key(parent)) {
            return;
        }
        if self.children.len() >= MAX_CHILDREN && !self.children.contains_key(sid) {
            self.limit(out);
            return;
        }
        let title = info["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(sid);
        let title = visible(title).chars().take(240).collect::<String>();
        if let Some(child) = self.children.get_mut(sid) {
            if child.parent.as_ref().map_or(self.external.as_str(), NativeId::as_str) != parent {
                return;
            }
            if child.title != title {
                child.title = title;
                out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(child.clone()));
            }
            return;
        }
        let worker = Worker {
            id: sid.into(),
            run: if created { self.worker_floor } else { self.worker_floor.saturating_add(1) },
            kind: WorkerKind::Agent,
            parent: (parent != self.external.as_str()).then(|| parent.into()),
            operation: None,
            title,
            role: info["agent"].as_str().filter(|s| s.len() <= 128 && safe(s)).map(String::from),
            status: WorkerStatus::Idle,
            started_ms: info["time"]["created"].as_i64(),
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: false,
            can_message: false,
        };
        self.children.insert(sid.to_string(), worker.clone());
        if created {
            self.child_status(sid, WorkerStatus::Running, out);
        } else {
            out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker));
        }
    }

    pub(super) fn child_status(&mut self, sid: &str, status: WorkerStatus, out: &mut Outbox) {
        let Some(child) = self.children.get_mut(sid) else { return };
        if child.status == status || child.status == WorkerStatus::Stopped {
            return;
        }
        let scope = Scope::Worker(child.id.clone());
        let running = status == WorkerStatus::Running;
        if running {
            child.run = child.run.saturating_add(1);
            if child.ended_ms.take().is_some() {
                child.started_ms = None;
            }
        }
        child.status = status;
        out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(child.clone()));
        let turn = NativeId::from(format!("oc:{sid}:{}", child.run));
        if running {
            out.emit(self.session, scope, AgentEvent::TurnStarted { turn, origin: TurnOrigin::Worker { id: child.id.clone() } });
        } else {
            self.withdraw_scope(&scope, out);
            out.emit(self.session, scope, AgentEvent::TurnEnded { turn, outcome: if status == WorkerStatus::Stopped { TurnOutcome::Interrupted } else { TurnOutcome::Completed } });
        }
    }

    fn status(&mut self, sid: &str, status: &Value, out: &mut Outbox) {
        let state = field(status, "type");
        if sid != self.external.as_str() {
            match state {
                "busy" | "retry" => self.child_status(sid, WorkerStatus::Running, out),
                "idle" => self.child_status(sid, WorkerStatus::Idle, out),
                _ => {}
            }
        } else if let Some(turn) = &mut self.turn {
            if state == "retry" && !turn.stopped {
                let attempt = status["attempt"].as_u64().unwrap_or(1);
                out.retrying = true;
                if turn.retry.replace(attempt) != Some(attempt) {
                    out.emit(self.session, Scope::Foreground, AgentEvent::Notice { severity: Severity::Warning, text: telemetry::retry_text(status, attempt), detail: None });
                }
            } else if state == "busy" {
                turn.retry = None;
            }
        }
    }
}

fn usage(info: &Value) -> Option<TurnUsage> {
    let tokens = &info["tokens"];
    let read = tokens["cache"]["read"].as_u64()?;
    let write = tokens["cache"]["write"].as_u64()?;
    let input = tokens["input"].as_u64()?.checked_add(read)?.checked_add(write)?;
    let reasoning = tokens["reasoning"].as_u64()?;
    let output = tokens["output"].as_u64()?.checked_add(reasoning)?;
    let cost = info["cost"].as_f64().filter(|n| *n >= 0.0 && *n < 1e10).map(|n| (n * 1e6).round() as u64);
    Some(TurnUsage {
        input: Some(input),
        output: Some(output),
        cached_input: Some(read),
        cache_write: Some(write),
        reasoning: Some(reasoning),
        total: tokens["total"].as_u64().or_else(|| input.checked_add(output)),
        api_list_usd_micros: cost,
        usage_source: Some(UsageSource::MainAgent),
        ..Default::default()
    })
}

fn add(a: TurnUsage, b: TurnUsage) -> TurnUsage {
    let sum = |a: Option<u64>, b: Option<u64>| a?.checked_add(b?);
    TurnUsage {
        input: sum(a.input, b.input),
        output: sum(a.output, b.output),
        cached_input: sum(a.cached_input, b.cached_input),
        cache_write: sum(a.cache_write, b.cache_write),
        reasoning: sum(a.reasoning, b.reasoning),
        total: sum(a.total, b.total),
        api_list_usd_micros: sum(a.api_list_usd_micros, b.api_list_usd_micros),
        usage_source: Some(UsageSource::MainAgent),
        ..Default::default()
    }
}
