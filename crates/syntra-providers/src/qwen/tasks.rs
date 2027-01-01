use super::*;

const LIMIT_ROWS: usize = 128;

#[derive(Default)]
pub(super) struct Directory {
    pub serial: u32,
    pub poll: Option<Instant>,
    pub refresh: bool,
    timestamp: Option<i64>,
    entries: HashMap<String, Task>,
    launches: VecDeque<(String, Worker)>,
}

struct Task {
    worker: Worker,
    kind: String,
    raw: String,
    tool: String,
}

fn active(status: WorkerStatus) -> bool {
    matches!(status, WorkerStatus::Running | WorkerStatus::Idle)
}

impl Directory {
    pub fn active(&self) -> bool {
        self.entries.values().any(|task| active(task.worker.status))
    }

    pub fn launch(&mut self, raw: &str, worker: &mut Worker) {
        if let Some(task) = self.entries.values().find(|t| t.kind == "agent" && t.tool == raw && active(t.worker.status)) {
            worker.id = task.worker.id.clone();
            worker.run = task.worker.run;
        } else {
            self.serial = self.serial.saturating_add(1);
            worker.run = self.serial;
        }
        self.launches.push_back((raw.into(), worker.clone()));
        if self.launches.len() > LIMIT_ROWS {
            self.launches.pop_front();
        }
    }

    pub fn tracked(&self, id: &NativeId) -> bool {
        self.entries.values().any(|t| &t.worker.id == id)
    }

    pub fn ended(&mut self, child: &Worker) {
        if let Some((_, entry)) = self.launches.iter_mut().rev().find(|(_, w)| w.id == child.id && w.run == child.run) {
            entry.clone_from(child);
        }
    }

    fn task(&self, run: &WorkerRun) -> Option<&Task> {
        self.entries.values().find(|t| t.worker.id == run.id && t.worker.run == run.run)
    }
}

fn describe(row: &Value) -> Option<String> {
    if row["kind"] == "session" {
        let cwd = field(row, "workspaceCwd");
        let session = field(row, "sessionId");
        if safe(cwd) && route_id(session) {
            return Some(format!("{cwd} · {session}"));
        }
        return None;
    }
    if let Some(error) = row["error"].as_str().filter(|s| safe(s)) {
        return Some(error.to_owned());
    }
    if let Some(code) = row["exitCode"].as_i64() {
        return Some(format!("{} {code}", phrase!("Exit code", "Код выхода")));
    }
    row["description"].as_str().filter(|s| safe(s)).map(str::to_owned)
}

fn state(row: &Value) -> Option<WorkerStatus> {
    Some(match field(row, "status") {
        _ if row["lostContact"] == true => WorkerStatus::Lost,
        "running" if row["isIdle"] == true || row["waitingForInput"] == true => WorkerStatus::Idle,
        "running" => WorkerStatus::Running,
        "completed" => WorkerStatus::Completed,
        "failed" => WorkerStatus::Failed,
        "paused" => WorkerStatus::Paused,
        "cancelled" | "stopped" => WorkerStatus::Stopped,
        "interrupted" => WorkerStatus::Lost,
        _ => return None,
    })
}

impl QwenAdapter {
    pub(super) fn schedule_tasks(&mut self) {
        self.work.poll = (self.has("session_tasks") && !self.closed && (self.turn.is_some() || self.work.active())).then(|| Instant::now() + Duration::from_secs(5));
    }

    pub(super) fn tasks(&mut self, out: &mut Outbox) {
        self.work.poll = None;
        if self.has("session_tasks") && !self.closed {
            self.work.refresh = self.outstanding.values().any(|(_, r)| matches!(r, Request::Tasks));
            if !self.work.refresh {
                self.request(Request::Tasks, "/tasks?includeSubSessions=true", Value::Null, out);
            }
        }
    }

    pub(super) fn task_update(&mut self, v: &Value, out: &mut Outbox) {
        if !self.has("session_tasks") || !v["tasks"].is_array() || !self.same(v) {
            return;
        }
        let timestamp = v["now"].as_i64();
        if timestamp.zip(self.work.timestamp).is_some_and(|(new, old)| new < old) {
            return;
        }
        self.work.timestamp = timestamp.or(self.work.timestamp);
        let mut next = HashMap::new();
        let mut read = Vec::new();
        let rows = list(&v["tasks"])
            .iter()
            .filter(|row| matches!(field(row, "kind"), "agent" | "monitor" | "shell"))
            .chain(list(&v["subSessions"]).iter().filter(|row| row["kind"] == "session" && row["daemonLink"].is_null() && route_id(field(row, "sessionId")) && safe(field(row, "workspaceCwd"))));
        let mut rows = rows.filter(|r| safe(field(r, "id")) && safe(field(r, "label")) && state(r).is_some() && !crate::hidden_text(r)).collect::<Vec<_>>();
        rows.sort_by_key(|row| (!state(row).is_some_and(active), std::cmp::Reverse(row["startTime"].as_i64())));
        for row in rows.into_iter().take(LIMIT_ROWS) {
            let raw = field(row, "id");
            let tag = field(row, "kind");
            let index = format!("qwen-{tag}-{raw}");
            if next.contains_key(&index) {
                continue;
            }
            let Some(status) = state(row) else { continue };
            let tool = row["toolUseId"].as_str().filter(|s| safe(s)).unwrap_or_default();
            let start = row["startTime"].as_i64();
            let previous = self.work.entries.get(&index).filter(|t| t.worker.started_ms == start);
            let fresh_run = previous.is_some_and(|t| !active(t.worker.status) && active(status) && t.worker.status != WorkerStatus::Lost);
            let launch = (tag == "agent" && !tool.is_empty()).then(|| self.work.launches.iter().rev().find(|(id, _)| id == tool).map(|(_, w)| w)).flatten();
            let (id, run) = if let Some(task) = previous.filter(|_| !fresh_run) {
                (task.worker.id.clone(), task.worker.run)
            } else if let Some(child) = launch {
                if fresh_run || !active(child.status) && active(status) || previous.is_none() && self.work.entries.contains_key(&index) {
                    self.work.serial = self.work.serial.saturating_add(1);
                    (child.id.clone(), self.work.serial)
                } else {
                    (child.id.clone(), child.run)
                }
            } else {
                self.work.serial = self.work.serial.saturating_add(1);
                (index.clone().into(), self.work.serial)
            };
            let kind = if matches!(tag, "agent" | "session") { WorkerKind::Agent } else { WorkerKind::Task };
            let parent = row["parentAgentId"].as_str().or_else(|| row["ownerAgentId"].as_str()).filter(|p| safe(p) && *p != raw).map(|p| NativeId::from(format!("qwen-agent-{p}")));
            let role = if tag == "session" { Some(field(row, "workspaceCwd").to_owned()) } else { row["subagentType"].as_str().filter(|s| safe(s)).map(str::to_owned) };
            let can_stop = status == WorkerStatus::Running && route_id(raw) && start.is_some() && (tag == "monitor" || tag != "session" && row["isBackgrounded"] == true);
            let mut worker = Worker {
                id,
                run,
                kind,
                parent,
                operation: launch.and_then(|w| w.operation.clone()).or_else(|| self.turn.as_ref()?.tools.get(tool).map(|t| t.key.clone())),
                title: field(row, "label").into(),
                role,
                status,
                started_ms: start,
                ended_ms: row["endTime"].as_i64(),
                summary: launch.and_then(|w| w.summary.clone()).or_else(|| describe(row)),
                output_path: None,
                can_stop,
                can_message: false,
            };
            if !active(status) && tag == "shell" && row["isBackgrounded"] == true && route_id(raw) {
                if previous.is_some_and(|t| active(t.worker.status)) && read.len() < 4 {
                    read.push((WorkerRun { id: worker.id.clone(), run }, raw.to_owned()));
                } else if let Some(task) = previous.filter(|t| t.worker.status == status) {
                    worker.summary.clone_from(&task.worker.summary);
                }
            }
            next.insert(index, Task { worker, kind: tag.to_owned(), raw: raw.to_owned(), tool: tool.to_owned() });
        }
        let parents = next.iter().filter(|(_, t)| t.kind == "agent").map(|(key, t)| (key.clone(), t.worker.id.clone())).collect::<HashMap<_, _>>();
        for (key, t) in &mut next {
            if let Some(parent) = t.worker.parent.as_ref().and_then(|id| parents.get(id.as_str())) {
                t.worker.parent = Some(parent.clone());
            }
            if self.work.entries.get(key).is_none_or(|old| old.worker != t.worker) {
                self.emit(out, AgentEvent::WorkerUpserted(t.worker.clone()));
            }
        }
        for (key, t) in &self.work.entries {
            if active(t.worker.status) && !next.contains_key(key) {
                let mut lost = t.worker.clone();
                lost.status = WorkerStatus::Lost;
                lost.can_stop = false;
                self.emit(out, AgentEvent::WorkerUpserted(lost));
            }
        }
        self.work.entries = next;
        self.schedule_tasks();
        for (run, key) in read {
            if self.outstanding.len() < 48 {
                let path = format!("/tasks/{key}/runtime");
                self.request(Request::TaskRuntime(run, key), &path, Value::Null, out);
            }
        }
    }

    pub(super) fn task_output(&mut self, run: WorkerRun, value: &Value, out: &mut Outbox) {
        let Some(tail) = value["outputTail"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 65536 && !credential_marker(s) && !crate::hidden_text(value)) else { return };
        let Some(task) = self.work.entries.values_mut().find(|t| t.worker.id == run.id && t.worker.run == run.run && t.kind == "shell") else { return };
        let tail = &tail[tail.ceil_char_boundary(tail.len().saturating_sub(8192))..];
        let tail = tail.replace(['\u{1e}', '\u{1f}', '\0'], " ");
        let prefix = task.worker.summary.as_deref().unwrap_or_default();
        task.worker.summary = Some(format!("{prefix}\n{tail}"));
        out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(task.worker.clone()));
    }

    pub(super) fn stop_tasks(&mut self, kind: WorkerKind, confirmed: Vec<WorkerRun>, out: &mut Outbox) {
        let mut seen = HashSet::new();
        let valid = !confirmed.is_empty()
            && self.has("session_tasks")
            && self.syncing.is_none()
            && self.outstanding.len() + confirmed.len() < 64
            && confirmed.iter().all(|run| {
                seen.insert(run) && self.work.task(run).is_some_and(|task| task.worker.kind == kind && task.worker.can_stop && task.worker.status == WorkerStatus::Running) && !self.outstanding.values().any(|(_, r)| matches!(r,Request::CancelTask(w) if w==run))
            });
        if !valid {
            self.reject(out, None, RejectReason::StaleWorker, None);
            return;
        }
        for run in confirmed {
            if let Some(task) = self.work.task(&run) {
                let path = format!("/tasks/{}/cancel", task.raw);
                let body = json!({"kind":task.kind});
                self.request(Request::CancelTask(run), &path, body, out);
            }
        }
    }
}
