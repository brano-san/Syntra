use super::*;
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Wakeup {
    Schedule,
    Stop,
}

pub(super) struct Call {
    raw: Arc<str>,
    pub scope: Scope,
    name: String,
    started: bool,
    pub denied: bool,
    pub ended: bool,
    task: Option<PlanStep>,
    wakeup: Option<Wakeup>,
    path: Option<String>,
    pub assignment: Option<Arc<str>>,
}

pub(super) fn capped_input(input: &Value) -> String {
    struct Field(String);
    impl std::fmt::Write for Field {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            let room = FIELD_BYTES - self.0.len();
            if s.len() <= room {
                self.0.push_str(s);
                return Ok(());
            }
            self.0.push_str(&s[..s.floor_char_boundary(room)]);
            Err(std::fmt::Error)
        }
    }
    let mut field = Field(String::new());
    if write!(field, "{input}").is_err() {
        field.0.truncate(field.0.floor_char_boundary(FIELD_BYTES - TRUNCATED.len()));
        field.0.push_str(TRUNCATED);
    }
    field.0
}

fn kind(name: &str) -> OperationKind {
    match name {
        "Bash" | "PowerShell" | "Powershell" => OperationKind::Command,
        "Read" | "NotebookRead" => OperationKind::Read,
        "Grep" | "Glob" => OperationKind::Search,
        "LS" | "List" => OperationKind::List,
        "Edit" | "MultiEdit" | "NotebookEdit" => OperationKind::Edit,
        "Write" => OperationKind::Create,
        "Delete" => OperationKind::Delete,
        "Agent" | "Task" => OperationKind::SpawnAgent,
        "SendMessage" => OperationKind::AgentMessage,
        "TaskStop" | "TaskOutput" | "KillShell" => OperationKind::TaskControl,
        "WebFetch" => OperationKind::WebFetch,
        "WebSearch" => OperationKind::WebSearch,
        _ => OperationKind::Tool,
    }
}

fn operation(name: &str, input: &Value, path: Option<String>) -> Operation {
    let kind = kind(name);
    let description = string(input, "description").trim();
    let title = match kind {
        OperationKind::Command if description.is_empty() => string(input, "command").lines().next().unwrap_or_default(),
        OperationKind::Command | OperationKind::SpawnAgent => description,
        OperationKind::Search => string(input, "pattern"),
        OperationKind::WebSearch => string(input, "query"),
        OperationKind::WebFetch => string(input, "url").split_once("://").map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default().rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default()),
        OperationKind::Tool => name,
        _ => path.as_deref().and_then(|p| p.rsplit(['/', '\\']).next()).unwrap_or(name),
    };
    let title = if let Some(mcp) = name.strip_prefix("mcp__") { capped(&mcp.replace("__", " / "), 180) } else { capped(if title.is_empty() { name } else { title }, 180) };
    let invocation = match name {
        "Bash" => Some(Invocation::Bash),
        "PowerShell" | "Powershell" => Some(Invocation::PowerShell),
        _ => None,
    };
    Operation { kind, invocation, title, input: Some(capped_input(input).into()), cwd: input["cwd"].as_str().map(str::to_owned), paths: path.into_iter().collect(), background: input["run_in_background"] == true }
}

fn plan_status(s: &str) -> PlanStatus {
    match s {
        "completed" | "done" => PlanStatus::Done,
        "in_progress" | "active" => PlanStatus::Active,
        _ => PlanStatus::Pending,
    }
}

fn step(v: &Value) -> PlanStep {
    PlanStep { text: capped(v["subject"].as_str().or(v["content"].as_str()).unwrap_or_default(), 1024), status: plan_status(string(v, "status")) }
}

fn is_plan(name: &str) -> bool {
    matches!(name, "TaskCreate" | "TaskList" | "TaskUpdate" | "TaskGet" | "TodoWrite" | "ExitPlanMode" | "AskUserQuestion")
}

impl ClaudeAdapter {
    pub(super) fn requested_tool(&mut self, scope: &Scope, raw: &str, name: &str) -> Option<NativeId> {
        let key = self.turn_operation(scope, raw);
        if !self.calls.contains_key(&key) {
            if self.calls.len() >= 2 * LIMIT {
                return None;
            }
            let call = Call { raw: raw.into(), scope: scope.clone(), name: name.into(), started: false, denied: false, ended: false, task: None, wakeup: None, path: None, assignment: None };
            self.workers.bind(call.raw.clone(), key.clone());
            self.calls.insert(key.clone(), call);
        }
        Some(key)
    }

    pub(super) fn settle_calls(&mut self, scope: &Scope) {
        for (id, call) in &mut self.calls {
            if &call.scope == scope && !call.ended {
                call.ended = true;
                self.late.push_back(id.clone());
            }
        }
        while self.late.len() > LIMIT {
            if let Some(key) = self.late.pop_front() {
                if let Some(call) = self.calls.remove(&key) {
                    self.workers.retire(call.raw, key);
                }
            }
        }
    }

    pub(super) fn tool(&mut self, now: i64, scope: &Scope, b: &Value, out: &mut Outbox) {
        let Some(raw) = b["id"].as_str() else { return };
        if raw.is_empty() {
            return;
        }
        let key = self.turn_operation(scope, raw);
        if self.workers.bound(raw).is_some_and(|previous| previous != &key && self.calls.get(previous).is_some_and(|call| !call.ended)) {
            return;
        }
        let previous = self.calls.get(&key);
        if previous.is_some_and(|call| call.started || call.ended) {
            return;
        }
        if previous.is_none() && self.calls.len() >= 2 * LIMIT {
            self.overflow(out);
            return;
        }
        let denied = previous.is_some_and(|call| call.denied);
        let input = &b["input"];
        let name = string(b, "name");
        let path = ["file_path", "notebook_path", "path"].into_iter().find_map(|k| input[k].as_str().map(str::to_owned));
        let wakeup = if name != "ScheduleWakeup" || *scope != Scope::Foreground {
            None
        } else if input["stop"] == true {
            Some(Wakeup::Stop)
        } else if matches!(input["delaySeconds"].as_i64(), Some(60..=3600)) {
            Some(Wakeup::Schedule)
        } else {
            None
        };
        let mut call = Call { raw: raw.into(), scope: scope.clone(), name: name.into(), started: true, denied, ended: false, task: None, wakeup, path: path.clone(), assignment: None };
        self.workers.bind(call.raw.clone(), key.clone());
        if !is_plan(name) {
            let op = operation(name, input, path);
            if op.kind == OperationKind::SpawnAgent {
                call.assignment = input["prompt"].as_str().filter(|s| !s.trim().is_empty() && !crate::credential(s)).map(|s| capped(s, 8192).into());
                if !op.background {
                    self.foreground_agent(now, scope, raw.into(), op.title.clone(), input["subagent_type"].as_str().map(str::to_owned), out);
                    if let Some(text) = &call.assignment {
                        out.emit(self.session, Scope::Worker(raw.into()), AgentEvent::UserMessage { key: key.clone(), text: text.clone(), steering: false });
                    }
                }
            }
            out.emit(self.session, scope.clone(), AgentEvent::OperationStarted { key: key.clone(), operation: op });
        } else if name == "ExitPlanMode" {
            if let Some(plan) = input["plan"].as_str() {
                out.emit(self.session, scope.clone(), AgentEvent::PlanProposed { key: key.clone(), text: capped(plan, FIELD_BYTES).into() })
            }
        } else if name == "TodoWrite" {
            self.plan_list(scope, &key, &input["todos"], out)
        } else if name == "TaskUpdate" {
            let tasks = &mut self.streams.entry(scope.clone()).or_default().tasks;
            let id = string(input, "taskId");
            if input["status"] == "deleted" {
                tasks.retain(|(k, _)| k != id)
            } else if let Some((_, task)) = tasks.iter_mut().find(|(k, _)| k == id) {
                if let Some(s) = input["status"].as_str() {
                    task.status = plan_status(s)
                }
                if let Some(s) = input["subject"].as_str() {
                    task.text = capped(s, 1024)
                }
            } else if tasks.len() < 1024 {
                tasks.push((id.into(), step(input)))
            }
            self.push_plan(scope, &key, out)
        } else if name == "TaskCreate" {
            call.task = Some(step(input))
        }
        self.calls.insert(key, call);
    }

    fn plan_list(&mut self, scope: &Scope, key: &NativeId, list: &Value, out: &mut Outbox) {
        self.streams.entry(scope.clone()).or_default().tasks = items(list).iter().take(1024).enumerate().map(|(i, t)| (t["id"].as_str().map_or_else(|| i.to_string(), str::to_owned), step(t))).collect();
        self.push_plan(scope, key, out);
    }

    fn push_plan(&self, scope: &Scope, key: &NativeId, out: &mut Outbox) {
        if let Some(stream) = self.streams.get(scope) {
            out.emit(self.session, scope.clone(), AgentEvent::Plan { key: key.clone(), steps: stream.tasks.iter().map(|(_, task)| task.clone()).collect() })
        }
    }

    pub(super) fn image(&self, scope: &Scope, key: NativeId, b: &Value, operation: Option<&NativeId>, out: &mut Outbox) {
        let source = &b["source"];
        let image = if let Some(image) = crate::images::part(b) {
            image
        } else if let Some(url) = source["url"].as_str() {
            ImageSource::Remote(url.into())
        } else {
            return;
        };
        let alt = string(b, "alt").into();
        let event = match operation {
            Some(id) => AgentEvent::ImageViewed { key, image, alt, operation: Some(id.clone()) },
            None => AgentEvent::Image { key, image, alt },
        };
        out.emit(self.session, scope.clone(), event);
    }

    pub(super) fn tool_result(&mut self, now: i64, scope: &Scope, b: &Value, data: &Value, meta: &Value, out: &mut Outbox) {
        let Some(raw) = b["tool_use_id"].as_str() else { return };
        let (key, call) = if let Some(key) = self.workers.bound(raw).cloned() {
            let Some(call) = self.calls.remove(&key) else { return };
            self.workers.retire(call.raw.clone(), key.clone());
            (key, Some(call))
        } else {
            (self.turn_operation(scope, raw), None)
        };
        let scope = call.as_ref().map_or(scope, |c| &c.scope);
        let failed = b["is_error"] == true;
        if let Some(c) = call.as_ref().filter(|c| is_plan(&c.name)) {
            if failed || c.ended {
                return;
            }
            if data["tasks"].is_array() {
                self.plan_list(scope, &key, &data["tasks"], out)
            } else if c.task.is_some() || c.name == "TaskGet" {
                let task = &data["task"];
                let id = task["id"].as_str().or(data["taskId"].as_str()).unwrap_or(key.as_str());
                let value = if task["subject"].is_string() {
                    step(task)
                } else if let Some(step) = &c.task {
                    step.clone()
                } else {
                    return;
                };
                let tasks = &mut self.streams.entry(scope.clone()).or_default().tasks;
                if let Some((_, old)) = tasks.iter_mut().find(|(k, _)| k == id) {
                    *old = value
                } else if tasks.len() < 1024 {
                    tasks.push((id.into(), value))
                }
                self.push_plan(scope, &key, out)
            }
            return;
        }
        let denied = call.as_ref().is_some_and(|c| c.denied) || items(meta).iter().any(|m| m["id"] == raw && matches!(string(&m["permission_decision"], "decision"), "reject" | "deny"));
        let exit_code = data["exitCode"].as_i64().or(data["exit_code"].as_i64()).and_then(|n| i32::try_from(n).ok());
        let status = if denied {
            OperationStatus::Denied
        } else if data["interrupted"] == true {
            OperationStatus::Cancelled
        } else if failed || exit_code.is_some_and(|c| c != 0) {
            OperationStatus::Failed
        } else {
            OperationStatus::Succeeded
        };
        if status == OperationStatus::Succeeded && data["success"] != false && data["error"].is_null() {
            match call.as_ref().filter(|c| !c.ended).and_then(|c| c.wakeup) {
                Some(Wakeup::Stop) => self.emit(out, AgentEvent::WakeupCancelled),
                Some(Wakeup::Schedule) => {
                    let scheduled = &data["scheduledFor"];
                    let deadline = scheduled.as_i64().or_else(|| scheduled.as_str().and_then(crate::history::timestamp));
                    if let Some(at_ms) = deadline.filter(|at| *at > now && *at <= now.saturating_add(3_600_000)) {
                        self.emit(out, AgentEvent::WakeupScheduled { at_ms });
                    }
                }
                None => {}
            }
        }
        let mut text = std::borrow::Cow::Borrowed("");
        let content = &b["content"];
        for (i, part) in items(content).iter().enumerate() {
            if status == OperationStatus::Succeeded && part["type"] == "image" {
                self.image(scope, format!("image/{i}/{}", key.as_str()).into(), part, Some(&key), out)
            } else if let Some(s) = part["text"].as_str() {
                append(text.to_mut(), s)
            }
        }
        if status == OperationStatus::Succeeded && !items(content).iter().any(|part| part["type"] == "image") && data["type"] == "image" {
            let path = call.as_ref().filter(|c| c.name == "Read").and_then(|c| c.path.as_deref());
            if let Some(image) = crate::images::claude_result(data).or_else(|| path.map(|p| ImageSource::Path(p.into()))) {
                out.emit(self.session, scope.clone(), AgentEvent::ImageViewed { key: format!("image/0/{}", key.as_str()).into(), image, alt: path.unwrap_or_default().into(), operation: Some(key.clone()) });
            }
        }
        if let Some(s) = content.as_str() {
            text = std::borrow::Cow::Borrowed(s)
        }
        let stdout = string(data, "stdout");
        let stderr = string(data, "stderr");
        if !stdout.is_empty() || !stderr.is_empty() {
            text = std::borrow::Cow::Borrowed(if stdout.is_empty() { stderr } else { stdout });
            if !stdout.is_empty() && !stderr.is_empty() {
                append(text.to_mut(), stderr)
            }
        }
        if text.is_empty() {
            if let Some(s) = data.as_str() {
                text = std::borrow::Cow::Borrowed(s)
            }
        }
        let error = if status != OperationStatus::Succeeded && !text.is_empty() { Some(capped(if stderr.is_empty() { &text } else { stderr }, 4096)) } else { None };
        let incomplete = data["truncated"] == true || data["isTruncated"] == true || data["persistedOutputPath"].is_string() || data["file"]["numLines"].as_u64().zip(data["file"]["totalLines"].as_u64()).is_some_and(|(n, total)| n < total);
        let output = if text.is_empty() && (!content.is_string() || incomplete) {
            None
        } else if incomplete {
            out.emit(self.session, scope.clone(), AgentEvent::OperationOutput { key: key.clone(), chunk: text.as_ref().into() });
            None
        } else {
            Some(text.as_ref().into())
        };
        let changes = change(data, call.as_ref().and_then(|c| c.path.as_deref())).into_iter().collect();
        let streams = (!incomplete && (!stdout.is_empty() || !stderr.is_empty())).then(|| CommandStreams { stdout_end: stdout.len() as u64, stderr_start: (text.len() - stderr.len()) as u64 });
        let result = OperationResult { streams, status, exit_code, duration_ms: data["durationMs"].as_u64().or(data["duration_ms"].as_u64()), output, changes, error };
        self.agent_result(now, &key, status == OperationStatus::Succeeded, result.output.as_deref(), out);
        out.emit(self.session, scope.clone(), AgentEvent::OperationFinished { key, result })
    }
}

fn append(text: &mut String, s: &str) {
    if s.is_empty() {
        return;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n')
    }
    text.push_str(s)
}

fn change(data: &Value, path: Option<&str>) -> Option<FileChange> {
    if data["userModified"] == true || data["truncated"] == true || data["isTruncated"] == true {
        return None;
    }
    let path = data["filePath"].as_str().or(path)?;
    let hunks = items(&data["structuredPatch"]);
    let kind = match string(data, "type") {
        "create" => ChangeKind::Add,
        "delete" => ChangeKind::Delete,
        _ if !hunks.is_empty() => ChangeKind::Modify,
        _ => return None,
    };
    let mut diff = Diff::new(path);
    for h in hunks {
        diff.header(h["oldStart"].as_u64()?, h["oldLines"].as_u64()?, h["newStart"].as_u64()?, h["newLines"].as_u64()?);
        for line in h["lines"].as_array()? {
            let line = line.as_str()?;
            if line.contains('\n') {
                return None;
            }
            diff.line("", line)
        }
    }
    if hunks.is_empty() && kind == ChangeKind::Add {
        let text = string(data, "content");
        diff.header(0, 0, 1, text.lines().count() as u64);
        for line in text.lines() {
            diff.line("+", line)
        }
    }
    Some(diff.finish(path, kind))
}

pub(super) fn proposed(path: &str, old: &str, new: &str, kind: ChangeKind) -> FileChange {
    let mut diff = Diff::new(path);
    diff.header(1, old.lines().count() as u64, 1, new.lines().count() as u64);
    for line in old.lines() {
        diff.line("-", line)
    }
    for line in new.lines() {
        diff.line("+", line)
    }
    diff.finish(path, kind)
}

struct Diff {
    body: String,
    added: u32,
    removed: u32,
}

impl Diff {
    fn new(path: &str) -> Self {
        Self { body: format!("--- a/{path}\n+++ b/{path}\n"), added: 0, removed: 0 }
    }
    fn header(&mut self, old: u64, n: u64, new: u64, m: u64) {
        if self.body.len() < FIELD_BYTES {
            let _ = writeln!(self.body, "@@ -{old},{n} +{new},{m} @@");
        }
    }
    fn line(&mut self, sign: &str, line: &str) {
        match if sign.is_empty() { line } else { sign }.as_bytes().first() {
            Some(b'+') => self.added += 1,
            Some(b'-') => self.removed += 1,
            _ => {}
        }
        if self.body.len() < FIELD_BYTES {
            let end = line.ceil_char_boundary(line.len().min(FIELD_BYTES - self.body.len()));
            let _ = writeln!(self.body, "{sign}{}", &line[..end]);
        }
    }
    fn finish(self, path: &str, kind: ChangeKind) -> FileChange {
        FileChange { path: path.into(), moved_to: None, kind, added: self.added, removed: self.removed, diff: Some(capped(&self.body, FIELD_BYTES).into()) }
    }
}
