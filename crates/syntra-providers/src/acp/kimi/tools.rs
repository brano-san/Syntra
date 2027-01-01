use super::*;
use crate::acp::tools::{directory, patch, text_part};

const FIELD: usize = 256 << 10;
const INPUT: usize = 64 << 10;
const CALLS: usize = 256;
const RECENT: usize = 64;
const CUT: &str = phrase!("[truncated]", "[обрезано]");

pub(super) struct Call {
    pub key: NativeId,
    pub turn: NativeId,
    pub name: String,
    pub operation: Operation,
    pub started: bool,
    pub quiet: bool,
    pub denied: bool,
    pub worker: Option<Worker>,
    pub label: String,
    output: String,
    jumped: bool,
    speech: Option<NativeId>,
    changes: Vec<FileChange>,
}

pub(super) enum Origin {
    Main(Option<u64>),
    Agent,
}

pub(super) fn origin(raw: &str) -> Origin {
    let mut parts = raw.split(':');
    match (parts.next().map(str::parse::<u64>), parts.next().map(str::parse::<u64>), parts.next()) {
        (Some(Ok(turn)), Some(_), _) => Origin::Main(Some(turn)),
        (Some(Err(_)), Some(Ok(_)), Some(_)) => Origin::Agent,
        _ => Origin::Main(None),
    }
}

pub(crate) fn capped(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    format!("{}\n{CUT}", &text[..text.floor_char_boundary(limit)])
}

pub(crate) fn quiet(name: &str) -> bool {
    matches!(name, "TodoList" | "AskUserQuestion" | "ExitPlanMode" | "EnterPlanMode")
}

pub(crate) fn kind(name: &str, v: &Value, old: Option<OperationKind>) -> OperationKind {
    match name {
        "Bash" => OperationKind::Command,
        "Read" | "ReadMediaFile" => OperationKind::Read,
        "Write" | "Edit" => OperationKind::Edit,
        "Glob" | "Grep" => OperationKind::Search,
        "WebSearch" => OperationKind::WebSearch,
        "FetchURL" => OperationKind::WebFetch,
        "Agent" | "AgentSwarm" => OperationKind::SpawnAgent,
        "TaskList" | "TaskOutput" | "TaskStop" => OperationKind::TaskControl,
        _ => match field(v, "kind") {
            "read" => OperationKind::Read,
            "search" => OperationKind::Search,
            "execute" => OperationKind::Command,
            "fetch" => OperationKind::WebFetch,
            "" => old.unwrap_or(OperationKind::Tool),
            _ => OperationKind::Tool,
        },
    }
}

pub(crate) fn title(name: &str, raw: &Value, paths: &[String]) -> String {
    let text = |key: &str| raw[key].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned);
    let known = match name {
        "Read" | "ReadMediaFile" | "Write" | "Edit" => paths.first().cloned().or_else(|| text("path")),
        "Glob" | "Grep" => text("pattern"),
        "WebSearch" => text("query"),
        "FetchURL" => text("url"),
        "Bash" | "Agent" | "AgentSwarm" => text("description"),
        "AskUserQuestion" => raw["questions"][0]["question"].as_str().map(str::to_owned),
        "Skill" => text("skill").or_else(|| text("name")).map(|skill| format!("{} · {skill}", phrase!("Skill", "Навык"))),
        _ => name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")).map(|(server, tool)| format!("{server}/{tool}")),
    };
    capped(&known.filter(|title| !credentials(title)).unwrap_or_else(|| name.to_owned()), 2048)
}

pub(crate) fn input(kind: OperationKind, raw: &Value) -> Option<Arc<str>> {
    if raw.is_null() || raw.as_object().is_some_and(serde_json::Map::is_empty) || matches!(kind, OperationKind::Edit) {
        return None;
    }
    let text = match raw["command"].as_str().filter(|command| kind == OperationKind::Command && !command.trim().is_empty()) {
        Some(command) => command.to_owned(),
        None => raw.to_string(),
    };
    (text.len() <= INPUT && !credentials(&text)).then(|| text.into())
}

pub(crate) fn changes(name: &str, v: &Value) -> Vec<FileChange> {
    let diffs = items(&v["content"])
        .iter()
        .filter(|part| part["type"] == "diff")
        .take(128)
        .filter_map(|part| {
            let old = part["oldText"].as_str();
            Some(patch(path(&part["path"])?, if old.is_some() { ChangeKind::Modify } else { ChangeKind::Add }, old.unwrap_or_default(), part["newText"].as_str()?))
        })
        .collect::<Vec<_>>();
    if !diffs.is_empty() || name != "Write" {
        return diffs;
    }
    let raw = &v["rawInput"];
    let Some(content) = raw["content"].as_str() else { return diffs };
    let Some(path) = path(&v["locations"][0]["path"]).or_else(|| path(&raw["path"])) else { return diffs };
    let kind = if raw["mode"] == "append" { ChangeKind::Modify } else { ChangeKind::Add };
    vec![patch(path, kind, "", content)]
}

fn path(value: &Value) -> Option<&str> {
    value.as_str().filter(|path| !path.is_empty() && path.len() <= 8192 && !path.contains(char::is_control))
}

pub(crate) fn bounded(mut changes: Vec<FileChange>) -> Vec<FileChange> {
    let mut left = FIELD;
    for change in &mut changes {
        let size = change.diff.as_ref().map_or(0, |diff| diff.len());
        if size > left {
            change.diff = None;
        } else {
            left -= size;
        }
    }
    changes
}

fn output(v: &Value) -> Option<String> {
    if let Some(text) = v["rawOutput"].as_str() {
        return Some(text.to_owned());
    }
    let parts = items(&v["content"]).iter().filter_map(text_part).collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

pub(crate) fn exit_code(text: &str) -> Option<i32> {
    text.trim_end().rsplit_once("Command failed with exit code: ")?.1.trim_end_matches('.').parse().ok()
}

pub(crate) fn summary(text: &str) -> Option<&str> {
    let body = text.split_once("\n[summary]\n").map(|(_, body)| body).or_else(|| text.split_once("\nsubagent error: ").map(|(_, body)| body.split("\n\n").next().unwrap_or(body)))?;
    Some(body.trim()).filter(|body| !body.is_empty())
}

pub(crate) fn role(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("actual_subagent_type: ")?;
    identifier(rest.lines().next()?).map(str::to_owned)
}

impl Call {
    fn describe(&self, v: &Value, root: &str) -> Operation {
        let raw = &v["rawInput"];
        let kind = kind(&self.name, v, Some(self.operation.kind));
        let mut paths = items(&v["locations"]).iter().filter_map(|l| path(&l["path"])).take(32).map(str::to_owned).collect::<Vec<_>>();
        if paths.is_empty() {
            paths.clone_from(&self.operation.paths);
        }
        if raw.is_null() {
            return Operation { paths, ..self.operation.clone() };
        }
        Operation {
            kind,
            invocation: (kind == OperationKind::Command).then_some(Invocation::CommandLine),
            title: title(&self.name, raw, &paths),
            input: input(kind, raw),
            cwd: directory(raw, root, None).or_else(|| Some(root.to_owned())),
            paths,
            background: self.operation.background || raw["run_in_background"] == true || self.quiet && raw["background"] == true,
        }
    }
}

impl AcpAdapter {
    pub(super) fn kimi_tool(&mut self, v: &Value, out: &mut Outbox) {
        let raw = field(v, "toolCallId");
        if raw.is_empty() || raw.len() > 512 || raw.contains(char::is_control) {
            return;
        }
        let status = match field(v, "status") {
            "completed" => Some(OperationStatus::Succeeded),
            "failed" => Some(OperationStatus::Failed),
            _ => None,
        };
        let number = match origin(raw) {
            Origin::Main(number) => number,
            Origin::Agent => {
                if status.is_some() {
                    self.tool_closed(&raw.into(), out);
                }
                return;
            }
        };
        if let Some(key) = self.kimi.as_ref().and_then(|kimi| kimi.finished.iter().find(|(id, _)| id == raw)).map(|(_, key)| key.clone()) {
            self.kimi_images(&key, v, out);
            return;
        }
        if self.completed_tools.keys.contains(raw) {
            return;
        }
        let known = self.kimi.as_ref().and_then(|kimi| kimi.calls.get(raw)).map(|call| call.operation.background);
        if known != Some(true) && !self.kimi_turn(number, out) {
            return;
        }
        if known.is_none() && !self.kimi_call(raw, v, out) {
            return;
        }
        let root = self.spec.cwd.path.clone();
        let session = self.session;
        let Some(call) = self.kimi.as_mut().and_then(|kimi| kimi.calls.get_mut(raw)) else { return };
        let operation = call.describe(v, &root);
        let fresh = changes(&call.name, v);
        if !fresh.is_empty() {
            call.changes = bounded(fresh);
        }
        let launched = !v["rawInput"].is_null() && !call.started;
        call.started |= launched;
        let background = operation.background;
        if operation != call.operation {
            call.operation = operation.clone();
            if !call.quiet {
                out.emit(session, Scope::Foreground, AgentEvent::OperationUpdated { key: call.key.clone(), operation });
            }
        }
        if launched && (background || call.operation.kind == OperationKind::SpawnAgent) {
            field(&v["rawInput"], "description").clone_into(&mut call.label);
            let role = identifier(field(&v["rawInput"], "subagent_type")).map(str::to_owned);
            self.kimi_worker(raw, role, out);
        }
        if let Some(status) = status {
            self.kimi_finish(raw, status, v, out);
        } else if !launched && v["status"].is_null() && v["rawInput"].is_null() {
            self.kimi_progress(raw, v, out);
        }
    }

    fn kimi_call(&mut self, raw: &str, v: &Value, out: &mut Outbox) -> bool {
        let Some(name) = v["title"].as_str().filter(|name| !name.trim().is_empty()) else { return false };
        let (Some(kimi), Some(turn)) = (self.kimi.as_mut(), self.turn.as_mut()) else { return false };
        if kimi.calls.len() >= CALLS {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return false;
        }
        turn.streams.entry(Scope::Foreground).or_default().close(self.session, &Scope::Foreground, out);
        let name = capped(name, 256);
        let kind = kind(&name, v, None);
        let operation = Operation { kind, invocation: (kind == OperationKind::Command).then_some(Invocation::CommandLine), title: title(&name, &Value::Null, &[]), input: None, cwd: Some(self.spec.cwd.path.to_string()), paths: vec![], background: false };
        let key = NativeId::unique();
        let quiet = quiet(&name);
        kimi.calls
            .insert(raw.to_owned(), Call { key: key.clone(), turn: turn.id.clone(), name, operation: operation.clone(), started: false, quiet, denied: false, worker: None, label: String::new(), output: String::new(), jumped: false, speech: None, changes: vec![] });
        if !quiet {
            self.emit(out, AgentEvent::OperationStarted { key, operation });
        }
        true
    }

    fn kimi_worker(&mut self, raw: &str, role: Option<String>, out: &mut Outbox) {
        let Some(call) = self.kimi.as_mut().and_then(|kimi| kimi.calls.get_mut(raw)).filter(|call| call.worker.is_none()) else { return };
        let agent = call.operation.kind == OperationKind::SpawnAgent;
        let id = NativeId::unique();
        let command = call.operation.input.as_deref().filter(|_| !agent && call.operation.title == call.name).map(|command| capped(command, 200));
        let worker = Worker {
            id: id.clone(),
            run: 1,
            kind: if agent { WorkerKind::Agent } else { WorkerKind::Task },
            parent: None,
            operation: Some(call.key.clone()),
            title: command.unwrap_or_else(|| call.operation.title.clone()),
            role,
            status: WorkerStatus::Running,
            started_ms: None,
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: false,
            can_message: false,
        };
        call.worker = Some(worker.clone());
        let turn = call.key.clone();
        self.emit(out, AgentEvent::WorkerUpserted(worker));
        if agent {
            out.emit(self.session, Scope::Worker(id.clone()), AgentEvent::TurnStarted { turn, origin: TurnOrigin::Worker { id } });
        }
    }

    pub(super) fn kimi_background(&mut self, raw: &str, out: &mut Outbox) {
        let Some(call) = self.kimi.as_mut().and_then(|kimi| kimi.calls.get_mut(raw)) else { return };
        call.operation.background = true;
        let (key, operation) = (call.key.clone(), call.operation.clone());
        self.emit(out, AgentEvent::OperationUpdated { key, operation });
        self.kimi_worker(raw, None, out);
    }

    fn kimi_progress(&mut self, raw: &str, v: &Value, out: &mut Outbox) {
        let session = self.session;
        let Some(call) = self.kimi.as_mut().and_then(|kimi| kimi.calls.get_mut(raw)).filter(|call| call.started && !call.quiet && !call.jumped) else { return };
        let Some(snapshot) = output(v).filter(|text| text.len() <= FIELD) else { return };
        let Some(chunk) = snapshot.strip_prefix(call.output.as_str()).map(Arc::<str>::from) else {
            call.jumped = true;
            return;
        };
        call.output = snapshot;
        if chunk.is_empty() {
            return;
        }
        if let Some(worker) = call.worker.as_ref().filter(|worker| worker.kind == WorkerKind::Agent) {
            let key = call.speech.get_or_insert_with(NativeId::unique).clone();
            out.emit(session, Scope::Worker(worker.id.clone()), AgentEvent::TextDelta { key, text: chunk });
        } else {
            out.emit(session, Scope::Foreground, AgentEvent::OperationOutput { key: call.key.clone(), chunk });
        }
    }

    pub(super) fn kimi_finish(&mut self, raw: &str, status: OperationStatus, v: &Value, out: &mut Outbox) {
        let stopping = self.turn.as_ref().is_some_and(|turn| turn.cancelling);
        let Some(kimi) = self.kimi.as_mut() else { return };
        let Some(call) = kimi.calls.remove(raw) else { return };
        kimi.finished.push_back((raw.to_owned(), call.key.clone()));
        if kimi.finished.len() > RECENT {
            kimi.finished.pop_front();
        }
        if call.operation.background && self.turn.is_none() {
            kimi.woken = call.worker.as_ref().map(|worker| worker.id.clone());
        }
        self.completed_tools.insert(raw.to_owned());
        let text = output(v).unwrap_or_else(|| call.output.clone());
        let status = match status {
            OperationStatus::Failed if call.denied => OperationStatus::Denied,
            OperationStatus::Failed if stopping && !call.operation.background || text.contains("\nstop_reason: cancelled\n") => OperationStatus::Cancelled,
            status => status,
        };
        if let Some(mut worker) = call.worker {
            let (state, outcome) = match status {
                OperationStatus::Succeeded => (WorkerStatus::Completed, TurnOutcome::Completed),
                OperationStatus::Cancelled => (WorkerStatus::Stopped, TurnOutcome::Interrupted),
                OperationStatus::Failed | OperationStatus::Denied => (WorkerStatus::Failed, TurnOutcome::Failed { message: phrase!("The Kimi subagent did not finish its task.", "Субагент Kimi не завершил задачу.").into() }),
                _ => (WorkerStatus::Lost, TurnOutcome::Unknown),
            };
            worker.status = state;
            if worker.kind == WorkerKind::Agent {
                let scope = Scope::Worker(worker.id.clone());
                worker.role = role(&text).or(worker.role);
                let report = summary(&text);
                worker.summary = report.map(|text| capped(text, 8192));
                if let Some(report) = report {
                    out.emit(self.session, scope.clone(), AgentEvent::TextFinished { key: call.speech.unwrap_or_else(NativeId::unique), text: capped(report, FIELD).into() });
                } else if let Some(key) = call.speech {
                    out.emit(self.session, scope.clone(), AgentEvent::TextClosed { key });
                }
                out.emit(self.session, scope, AgentEvent::TurnEnded { turn: call.key.clone(), outcome });
            }
            self.emit(out, AgentEvent::WorkerUpserted(worker));
        }
        self.tool_closed(&call.key, out);
        if call.quiet {
            return;
        }
        let command = call.operation.kind == OperationKind::Command;
        let result = OperationResult {
            status,
            exit_code: if command { exit_code(&text).or((status == OperationStatus::Succeeded && !call.operation.background).then_some(0)) } else { None },
            output: (!text.is_empty()).then(|| capped(&text, FIELD).into()),
            changes: if status == OperationStatus::Succeeded { call.changes } else { vec![] },
            streams: None,
            duration_ms: None,
            error: None,
        };
        self.emit(out, AgentEvent::OperationFinished { key: call.key.clone(), result });
        self.kimi_images(&call.key, v, out);
    }

    fn kimi_images(&self, key: &NativeId, v: &Value, out: &mut Outbox) {
        for image in items(&v["content"]).iter().filter_map(|part| crate::images::part(&part["content"])).take(16) {
            self.emit(out, AgentEvent::ImageViewed { key: NativeId::unique(), operation: Some(key.clone()), image, alt: String::new() });
        }
    }
}
