use super::*;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Workers {
    pub floor: u32,
    pub refresh: Option<Instant>,
    pub stale: bool,
    running: HashMap<NativeId, Worker>,
    misses: u8,
    known: HashMap<NativeId, u32>,
}

impl Workers {
    pub(super) fn soon(&mut self) {
        self.stale = true;
        let at = Instant::now() + Duration::from_millis(200);
        self.refresh = Some(self.refresh.map_or(at, |known| known.min(at)));
    }
}

#[derive(Default)]
pub(super) struct Live {
    end: u64,
    last: String,
    muted: bool,
}

impl Live {
    fn advance(&mut self, bytes: u64, text: &str) -> Option<String> {
        if self.muted || credential_marker(text) || text.contains(['\u{1e}', '\u{1f}']) {
            self.muted = true;
            return None;
        }
        let lines = text.rfind('\n')? + 1;
        let end = bytes.max(text.len() as u64) - (text.len() - lines) as u64;
        let fresh = end.checked_sub(self.end).filter(|fresh| *fresh > 0)?;
        let chunk = match usize::try_from(fresh).ok().and_then(|fresh| lines.checked_sub(fresh)) {
            Some(at) => {
                let (before, known) = (&text.as_bytes()[..at], self.last.as_bytes());
                let shared = before.len().min(known.len());
                if !text.is_char_boundary(at) || before[at - shared..] != known[known.len() - shared..] {
                    self.muted = true;
                    return None;
                }
                text[at..lines].to_owned()
            }
            None => {
                let from = text.find('\n')? + 1;
                if from >= lines {
                    return None;
                }
                format!("…\n{}", &text[from..lines])
            }
        };
        self.end = end;
        self.last = chunk[chunk.ceil_char_boundary(chunk.len().saturating_sub(64))..].to_owned();
        Some(chunk)
    }
}

#[derive(Default)]
pub(super) struct Edits {
    pending: Vec<(NativeId, String)>,
    displayed: HashSet<String>,
    summary: HashMap<String, FileChange>,
    version: Option<u64>,
}

impl Edits {
    pub(super) fn flush(&mut self, session: SessionId, out: &mut Outbox) {
        let mut described = Vec::with_capacity(self.pending.len());
        for (key, path) in self.pending.drain(..).rev() {
            let change = if self.displayed.contains(&path) { None } else { self.summary.remove(&path) };
            described.push((key, change.into_iter().collect()));
        }
        for (key, changes) in described.into_iter().rev() {
            out.emit(session, Scope::Foreground, AgentEvent::EditChanges { key, changes });
        }
    }
}

fn path_key(cwd: &str, path: &str) -> String {
    let windows = cwd.as_bytes().get(1) == Some(&b':') || cwd.starts_with("\\\\");
    let normalize = |s: &str| if windows { s.replace('\\', "/").to_ascii_lowercase() } else { s.to_owned() };
    let path = normalize(path);
    if path.starts_with('/') || windows && path.as_bytes().get(1) == Some(&b':') {
        return path;
    }
    format!("{}/{}", normalize(cwd).trim_end_matches('/'), path.trim_start_matches("./"))
}

fn operation(p: &Value, cwd: &str) -> Operation {
    let name = field(p, "toolName");
    let input = &p["input"];
    let kind = match name {
        "Bash" | "PowerShell" => OperationKind::Command,
        "Read" => OperationKind::Read,
        "Grep" | "Glob" => OperationKind::Search,
        "LS" => OperationKind::List,
        "Write" | "Edit" | "ApplyPatch" => OperationKind::Edit,
        "WebSearch" => OperationKind::WebSearch,
        "WebFetch" => OperationKind::WebFetch,
        "Agent" => OperationKind::SpawnAgent,
        "TaskStop" | "TaskOutput" => OperationKind::TaskControl,
        _ => OperationKind::Tool,
    };
    let invocation = match name {
        "Bash" => Some(Invocation::Bash),
        "PowerShell" => Some(Invocation::PowerShell),
        _ => None,
    };
    let raw = input.to_string();
    let safe = !credential_marker(&raw) && !crate::hidden_text(input) && raw.len() <= 128 << 10;
    let title = if safe { input["command"].as_str().filter(|s| valid(s)).unwrap_or(name) } else { name };
    let paths = ["file_path", "path"].into_iter().filter_map(|k| input[k].as_str().filter(|s| valid(s)).map(str::to_owned)).collect();
    Operation { kind, invocation, title: title.into(), input: (safe && !input.is_null()).then(|| raw.into()), cwd: Some(input["cwd"].as_str().filter(|s| valid(s)).unwrap_or(cwd).into()), paths, background: input["run_in_background"] == true || p["background"] == true }
}

fn change(display: &Value) -> Option<FileChange> {
    if display["kind"] != "file_diff" {
        return None;
    }
    let path = display["filePath"].as_str().filter(|s| valid(s))?;
    let mut diff = String::new();
    for hunk in items(&display["structuredPatch"]) {
        writeln!(&mut diff, "@@ -{},{} +{},{} @@", hunk["oldStart"].as_i64()?, hunk["oldLines"].as_i64()?, hunk["newStart"].as_i64()?, hunk["newLines"].as_i64()?).ok()?;
        for line in items(&hunk["lines"]) {
            let text = line.as_str()?;
            if diff.len() + text.len() > 512 << 10 {
                return None;
            }
            writeln!(&mut diff, "{text}").ok()?;
        }
    }
    let complete = !diff.is_empty() && display["truncated"] != true && !credential_marker(&diff) && !diff.contains(['\u{1e}', '\u{1f}']);
    Some(FileChange { path: path.into(), kind: ChangeKind::Modify, moved_to: None, added: display["additions"].as_u64()?.try_into().ok()?, removed: display["deletions"].as_u64()?.try_into().ok()?, diff: complete.then(|| diff.into()) })
}

fn steps(operation: &Operation) -> Option<Vec<PlanStep>> {
    let input: Value = serde_json::from_str(operation.input.as_deref().filter(|_| operation.title == "TodoWrite")?).ok()?;
    let step = |todo: &Value| {
        let text = todo["content"].as_str()?;
        let status = match field(todo, "status") {
            "completed" => PlanStatus::Done,
            "in_progress" => PlanStatus::Active,
            _ => PlanStatus::Pending,
        };
        Some(PlanStep { text: text[..text.floor_char_boundary(1024.min(text.len()))].to_owned(), status })
    };
    input["todos"].as_array()?.iter().take(1024).map(step).collect()
}

fn tool_error(error: &Value) -> Option<String> {
    let text = error["message"].as_str()?.trim();
    let hidden = credential_marker(text) || crate::hidden_text(&error["message"]) || text.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
    (!text.is_empty() && !hidden).then(|| text[..text.floor_char_boundary(2048.min(text.len()))].to_owned())
}

fn command_report(result: &Value) -> &Value {
    &result["perf"]["detail"]["command"]
}

fn bounded_output(text: &str) -> Option<std::sync::Arc<str>> {
    if text.is_empty() || credential_marker(text) || text.contains(['\u{1e}', '\u{1f}']) {
        return None;
    }
    if text.len() <= 256 << 10 {
        return Some(text.into());
    }
    let mut end = 256 << 10;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!("{}…", &text[..end]).into())
}

impl ZCode {
    pub(super) fn file_changes(&mut self, payload: &Value) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        if turn.edits.pending.is_empty() || payload.get("querySource").is_some_and(|source| source != "main_turn") {
            return;
        }
        let summary = payload.get("fileChanges").unwrap_or(payload);
        let Some(entries) = summary["items"].as_array() else { return };
        if entries.len() > 1024 || summary["discontinuous"] == true || turn.message_id.as_ref().is_some_and(|id| summary["messageId"] != *id) {
            return;
        }
        let version = summary["version"].as_u64().unwrap_or_default();
        if turn.edits.version.is_some_and(|v| v >= version) {
            return;
        }
        turn.edits.version = Some(version);
        turn.edits.summary.clear();
        for item in entries {
            let Some(path) = item["path"].as_str().filter(|s| valid(s)) else { continue };
            if item["discontinuous"] == true || item["checkpointMissing"] == true {
                continue;
            }
            let count = |key: &str| item[key].as_u64().and_then(|n| u32::try_from(n).ok());
            let (Some(added), Some(removed)) = (count("additions"), count("deletions")) else {
                continue;
            };
            turn.edits.summary.insert(path_key(&self.spec.cwd.path, path), FileChange { path: path.to_owned(), kind: ChangeKind::Modify, moved_to: None, added, removed, diff: None });
        }
    }

    pub(super) fn tool(&mut self, p: &Value, out: &mut Outbox) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        let call = field(p, "toolCallId");
        if !valid(call) || turn.finished.contains(call) {
            return;
        }
        if turn.tools.len() >= 1024 && !turn.tools.contains_key(call) {
            return;
        }
        let key = turn.tool_key(call);
        match field(p, "kind") {
            "tool_call" | "scheduled" | "started" => {
                let name = field(p, "toolName");
                if valid(name) && (!turn.tools.contains_key(call) || p["input"].is_object()) {
                    turn.tools.insert(call.to_owned(), operation(p, &self.spec.cwd.path));
                }
                if p["kind"] == "tool_call" {
                    return;
                }
                let Some(operation) = turn.tools.get(call).cloned() else {
                    return;
                };
                if let Some(steps) = steps(&operation).filter(|_| p["source"] != "subagent" && !turn.running.contains(call)) {
                    turn.finished.insert(call.to_owned());
                    turn.close_text(self.session, out);
                    out.emit(self.session, Scope::Foreground, AgentEvent::Plan { key, steps });
                    return;
                }
                if turn.running.insert(call.to_owned()) {
                    turn.close_text(self.session, out);
                    out.emit(self.session, Scope::Foreground, AgentEvent::OperationStarted { key, operation });
                }
            }
            "progress" if turn.running.contains(call) && turn.tools.get(call).is_some_and(|operation| operation.kind == OperationKind::Command) => {
                let (Some(bytes), Some(text)) = (p["stdoutBytes"].as_u64(), p["stdoutTail"].as_str()) else { return };
                if let Some(chunk) = turn.live.entry(call.to_owned()).or_default().advance(bytes, text) {
                    out.emit(self.session, Scope::Foreground, AgentEvent::OperationOutput { key, chunk: chunk.into() });
                }
            }
            "error" | "result" => {
                let command = command_report(&p["result"]);
                let exited = command["exitCode"].as_i64().is_some_and(|code| code != 0);
                let status = match field(command, "status") {
                    _ if p["kind"] == "error" || p["result"]["success"] == false => OperationStatus::Failed,
                    "cancelled" => OperationStatus::Cancelled,
                    "failed" | "timed_out" | "spawn_error" => OperationStatus::Failed,
                    "" if exited => OperationStatus::Failed,
                    _ => OperationStatus::Succeeded,
                };
                self.tool_end(call, status, &p["result"], tool_error(&p["error"]), p["duration"].as_f64(), out);
            }
            _ => {}
        }
    }

    pub(super) fn part(&mut self, part: &Value, out: &mut Outbox) {
        let call = field(part, "callId");
        if part["state"]["status"] == "completed" && part["metadata"]["display"].is_object() {
            if let (Some(turn), Some(change)) = (&mut self.turn, change(&part["metadata"]["display"])) {
                let key = turn.tool_key(call);
                if let Some(index) = turn.edits.pending.iter().position(|(k, _)| *k == key) {
                    if turn.edits.pending[index].1 == path_key(&self.spec.cwd.path, &change.path) {
                        let (key, path) = turn.edits.pending.remove(index);
                        turn.edits.displayed.insert(path);
                        self.emit(out, AgentEvent::EditChanges { key, changes: vec![change] });
                    }
                    return;
                }
            }
            let result = json!({"content":part["state"]["output"],"display":part["metadata"]["display"]});
            self.tool_end(call, OperationStatus::Succeeded, &result, None, None, out);
        }
    }

    pub(super) fn denied(&mut self, call: &str, out: &mut Outbox) {
        self.tool_end(call, OperationStatus::Denied, &Value::Null, None, None, out);
    }

    fn tool_end(&mut self, call: &str, status: OperationStatus, result: &Value, reason: Option<String>, duration: Option<f64>, out: &mut Outbox) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        if !turn.running.remove(call) {
            return;
        }
        turn.finished.insert(call.into());
        turn.live.remove(call);
        let key = turn.tool_key(call);
        let display = &result["display"];
        let changes = change(display).into_iter().collect();
        let command = command_report(result);
        let exit_code = command["exitCode"].as_i64().or_else(|| display["exitCode"].as_i64()).and_then(|code| i32::try_from(code).ok());
        let output = bounded_output(field(result, "content"));
        let error = match status {
            OperationStatus::Failed if command["status"] == "timed_out" => Some(phrase!("The command timed out.", "Время выполнения команды истекло.").to_owned()),
            OperationStatus::Failed if exit_code.is_none_or(|code| code == 0) => Some(reason.unwrap_or_else(|| phrase!("ZCode tool failed.", "Ошибка инструмента ZCode.").to_owned())),
            _ => None,
        };
        let result = OperationResult { status, streams: None, exit_code, duration_ms: duration.filter(|n| *n >= 0.).map(|n| n.round() as u64), output, changes, error };
        if status == OperationStatus::Succeeded {
            let cwd = &self.spec.cwd.path;
            if let Some(change) = result.changes.first() {
                turn.edits.displayed.insert(path_key(cwd, &change.path));
            } else if turn.edits.pending.len() < 32 {
                if let Some(op) = turn.tools.get(call).filter(|op| op.kind == OperationKind::Edit && op.paths.len() == 1) {
                    turn.edits.pending.push((key.clone(), path_key(op.cwd.as_deref().unwrap_or(cwd), &op.paths[0])));
                    self.emit(out, AgentEvent::EditFinished { key, result });
                    return;
                }
            }
        }
        self.emit(out, AgentEvent::OperationFinished { key, result });
    }

    pub(super) fn jobs_unavailable(&mut self, out: &mut Outbox) {
        if self.workers.running.is_empty() && !self.workers.stale {
            return;
        }
        self.workers.misses = self.workers.misses.saturating_add(1);
        if self.workers.misses < 3 {
            self.workers.refresh = Some(Instant::now() + Duration::from_secs(5 << self.workers.misses));
        } else {
            self.workers.refresh = None;
            self.lose_workers(out);
        }
    }

    fn lose_workers(&mut self, out: &mut Outbox) {
        for (_, mut worker) in std::mem::take(&mut self.workers.running) {
            worker.status = WorkerStatus::Lost;
            self.emit(out, AgentEvent::WorkerUpserted(worker));
        }
    }

    pub(super) fn jobs(&mut self, jobs: &Value, out: &mut Outbox) {
        if !jobs.is_array() {
            return self.jobs_unavailable(out);
        }
        let mut running = HashMap::new();
        self.workers.misses = 0;
        let timestamp = |value: &Value| value.as_i64().or_else(|| value.as_str().and_then(crate::instant::iso_ms));
        self.workers.refresh = None;
        for job in items(jobs).iter().take(256) {
            let Some(id) = job["taskId"].as_str().filter(|s| valid(s)).map(NativeId::from) else {
                continue;
            };
            let status = match field(job, "status") {
                "running" => WorkerStatus::Running,
                "completed" => WorkerStatus::Completed,
                "cancelled" => WorkerStatus::Stopped,
                "failed" | "timed_out" | "spawn_error" => WorkerStatus::Failed,
                "lost" => WorkerStatus::Lost,
                _ => continue,
            };
            let run = if let Some(run) = self.workers.known.get(&id) {
                *run
            } else {
                if self.workers.known.len() >= 1024 {
                    continue;
                }
                self.workers.floor = self.workers.floor.saturating_add(1);
                self.workers.known.insert(id.clone(), self.workers.floor);
                self.workers.floor
            };
            if status == WorkerStatus::Running {
                self.workers.refresh = Some(Instant::now() + Duration::from_secs(5));
            }
            let kind = if job["taskKind"] == "subagent" { WorkerKind::Agent } else { WorkerKind::Task };
            let title = job["description"].as_str().or_else(|| job["command"].as_str()).filter(|s| valid(s)).unwrap_or(id.as_str()).to_owned();
            let worker = Worker {
                id,
                run,
                kind,
                operation: None,
                parent: None,
                title,
                role: None,
                status,
                started_ms: timestamp(&job["startedAt"]),
                ended_ms: timestamp(&job["completedAt"]),
                summary: None,
                output_path: None,
                can_stop: status == WorkerStatus::Running && job["cancellable"] == true,
                can_message: false,
            };
            self.workers.running.remove(&worker.id);
            if status == WorkerStatus::Running {
                running.insert(worker.id.clone(), worker.clone());
            }
            self.emit(out, AgentEvent::WorkerUpserted(worker));
        }
        self.lose_workers(out);
        self.workers.running = running;
        if self.workers.stale {
            self.workers.soon();
        }
    }

    pub(super) fn stop_workers(&mut self, kind: WorkerKind, confirmed: Vec<WorkerRun>, out: &mut Outbox) {
        let mut sent = false;
        for run in confirmed {
            let known = self.workers.running.get(&run.id).is_some_and(|worker| worker.run == run.run && worker.kind == kind && worker.can_stop);
            if !known || self.pending.values().any(|(request, _)| matches!(request, Request::StopWorker(asked) if *asked == run)) {
                continue;
            }
            let params = json!({"sessionId":self.external,"taskId":run.id});
            self.call(Request::StopWorker(run), "session/cancelBackgroundTask", params, out);
            sent = true;
        }
        if !sent {
            self.reject(None, RejectReason::StaleWorker, None, out);
        }
    }
}
