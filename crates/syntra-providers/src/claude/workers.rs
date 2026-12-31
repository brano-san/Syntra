use super::*;
use syntra_core::phrase;
use syntra_core::workers::Workers;

#[derive(Default)]
pub(super) struct Registry {
    rows: Workers,
    pub prior: u32,
    operations: HashMap<Arc<str>, NativeId>,
    recent: VecDeque<(Arc<str>, NativeId)>,
    current: HashMap<NativeId, String>,
    children: HashMap<NativeId, u32>,
    previous: VecDeque<(NativeId, String)>,
    announced: VecDeque<String>,
    notified: HashMap<NativeId, u32>,
    foreground: HashSet<NativeId>,
    inline: HashSet<NativeId>,
}

impl Registry {
    pub fn running_agents(&self) -> bool {
        self.rows.running(WorkerKind::Agent).any(|w| w.parent.is_none() && self.children.get(&w.id) == Some(&w.run))
    }

    pub fn end_parent(&mut self) {
        self.children.clear();
    }

    pub fn prior_run(&self, run: &str) -> bool {
        self.previous.iter().any(|(_, id)| id == run) || self.current.iter().any(|(id, token)| token == run && !self.children.contains_key(id))
    }

    fn announce(&mut self, id: &NativeId) {
        let Some(run) = self.current.get(id).filter(|run| !self.announced.contains(run)) else { return };
        if self.announced.len() == LIMIT {
            self.announced.pop_front();
        }
        self.announced.push_back(run.clone());
    }

    pub fn take_announced(&mut self, run: &str) -> bool {
        let count = self.announced.len();
        self.announced.retain(|known| known != run);
        self.announced.len() != count
    }

    fn track_child(&mut self, w: &Worker) {
        if self.rows.get(&w.id).is_none_or(|old| old.run != w.run) && self.children.len() < LIMIT {
            self.children.insert(w.id.clone(), w.run);
        }
    }

    pub fn run_id(&self, id: &NativeId) -> Option<&str> {
        self.current.get(id).map(String::as_str)
    }

    pub fn bound(&self, id: &str) -> Option<&NativeId> {
        self.operations.get(id)
    }

    pub fn operation(&self, connection: ConnectionId, id: &str) -> NativeId {
        self.bound(id).cloned().unwrap_or_else(|| operation_key(connection, id))
    }

    pub fn bind(&mut self, id: Arc<str>, key: NativeId) {
        self.operations.insert(id, key);
    }

    pub fn retire(&mut self, id: Arc<str>, key: NativeId) {
        self.recent.push_back((id, key));
        if self.recent.len() > LIMIT {
            let Some((id, key)) = self.recent.pop_front() else { return };
            if self.operations.get(&id) == Some(&key) {
                self.operations.remove(&id);
            }
        }
    }

    pub fn active(&self) -> bool {
        self.rows.active().indicator().is_some()
    }

    pub fn scope(&self, connection: ConnectionId, parent: Option<&str>, agent: Option<&str>) -> Scope {
        if let Some(parent) = parent {
            let key = self.operation(connection, parent);
            if let Some(w) = self.rows.all().iter().rev().find(|w| w.operation.as_ref() == Some(&key)) {
                return Scope::Worker(w.id.clone());
            }
            return Scope::Worker(agent.unwrap_or(parent).into());
        }
        agent.map_or(Scope::Foreground, |id| Scope::Worker(id.into()))
    }

    fn row(&mut self, now: i64, id: NativeId, run_id: Option<&str>, kind: Option<&str>) -> Option<Worker> {
        let known = self.rows.get(&id);
        let mut run = known.map_or(self.prior.saturating_add(1), |w| w.run);
        if let Some(token) = run_id {
            if let Some(current) = self.current.get(&id).filter(|s| *s != token) {
                if self.previous.iter().any(|(i, t)| i == &id && t == token) {
                    return None;
                }
                run = run.saturating_add(1);
                self.previous.push_back((id.clone(), current.clone()));
                if self.previous.len() > LIMIT {
                    self.previous.pop_front();
                }
            }
            self.current.insert(id.clone(), token.into());
        }
        if let Some(w) = known.filter(|w| w.run == run) {
            let mut row = w.clone();
            if let Some(t) = kind {
                row.kind = worker_kind(t)
            }
            return Some(row);
        }
        Some(Worker {
            id,
            run,
            kind: kind.map_or_else(|| known.map_or(WorkerKind::Task, |w| w.kind), worker_kind),
            parent: known.and_then(|w| w.parent.clone()),
            operation: None,
            title: known.map_or_else(String::new, |w| w.title.clone()),
            role: known.and_then(|w| w.role.clone()),
            status: WorkerStatus::Running,
            started_ms: Some(now),
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: true,
            can_message: false,
        })
    }

    fn trim(&mut self) {
        if self.notified.len() > 1024 {
            self.notified.retain(|id, _| self.rows.get(id).is_some());
        }
        if self.current.len() > 1024 {
            self.current.retain(|id, _| self.rows.get(id).is_some());
        }
    }
}

fn worker_kind(kind: &str) -> WorkerKind {
    if kind == "local_agent" {
        WorkerKind::Agent
    } else {
        WorkerKind::Task
    }
}

fn status(s: &str) -> Option<WorkerStatus> {
    match s {
        "completed" | "done" | "success" => Some(WorkerStatus::Completed),
        "failed" | "error" => Some(WorkerStatus::Failed),
        "killed" | "stopped" | "cancelled" => Some(WorkerStatus::Stopped),
        "running" | "in_progress" => Some(WorkerStatus::Running),
        "paused_by_limit" | "rate_limited" | "usage_limit_reached" => Some(WorkerStatus::Paused),
        "pending" | "queued" | "idle" => Some(WorkerStatus::Idle),
        _ => None,
    }
}

fn terminal(s: WorkerStatus) -> bool {
    matches!(s, WorkerStatus::Failed | WorkerStatus::Stopped | WorkerStatus::Completed | WorkerStatus::Paused)
}

fn limited(message: &str) -> bool {
    use syntra_core::failure::FailureKind;
    matches!(FailureKind::classify(message), FailureKind::Quota | FailureKind::RateLimit) || message.to_ascii_lowercase().contains("hit your limit")
}

fn reactivate(worker: &mut Worker, now: i64) {
    if terminal(worker.status) {
        worker.run = worker.run.saturating_add(1);
        worker.started_ms = Some(now);
        worker.summary = None;
    }
    worker.status = WorkerStatus::Running;
    worker.ended_ms = None;
    worker.can_stop = true;
}

impl ClaudeAdapter {
    pub(super) fn worker_progress(&mut self, scope: &Scope, run: Option<&str>, now: i64, out: &mut Outbox) {
        let Scope::Worker(id) = scope else { return };
        if run.is_some() && self.workers.run_id(id) != run {
            return;
        }
        let Some(mut worker) = self.workers.rows.get(id).filter(|w| w.kind == WorkerKind::Agent && matches!(w.status, WorkerStatus::Paused | WorkerStatus::Idle | WorkerStatus::Lost)).cloned() else { return };
        reactivate(&mut worker, now);
        self.upsert(worker, out);
    }

    pub(super) fn settle_agents(&mut self, now: i64, scope: &Scope, interrupted: bool, out: &mut Outbox) {
        let mut owners = vec![scope.clone()];
        while let Some(owner) = owners.pop() {
            let ids: Vec<_> = self
                .workers
                .foreground
                .iter()
                .filter(|id| {
                    self.workers.rows.get(id).is_some_and(|w| match &owner {
                        Scope::Foreground => w.parent.is_none(),
                        Scope::Worker(id) => w.parent.as_ref() == Some(id),
                    })
                })
                .cloned()
                .collect();
            for id in ids {
                self.workers.foreground.remove(&id);
                if let Some(mut w) = self.workers.rows.get(&id).cloned() {
                    w.status = if interrupted { WorkerStatus::Stopped } else { WorkerStatus::Lost };
                    w.ended_ms = Some(now);
                    w.can_stop = false;
                    owners.push(Scope::Worker(id.clone()));
                    self.upsert(w, out);
                    self.end(&Scope::Worker(id), TurnOutcome::Unknown, out)
                }
            }
        }
    }

    pub(super) fn foreground_agent(&mut self, now: i64, scope: &Scope, key: NativeId, title: String, role: Option<String>, out: &mut Outbox) {
        let Some(mut w) = self.workers.row(now, key.clone(), None, Some("local_agent")) else { return };
        if let Scope::Worker(id) = scope {
            w.parent = Some(id.clone());
        }
        w.operation = Some(self.workers.operation(self.connection, key.as_str()));
        w.title = title;
        w.role = role;
        w.can_stop = false;
        self.workers.foreground.insert(key);
        self.upsert(w, out);
    }

    pub(super) fn agent_result(&mut self, now: i64, key: &NativeId, success: bool, output: Option<&str>, out: &mut Outbox) {
        let Some(id) = self.workers.foreground.iter().find(|id| self.workers.rows.get(id).is_some_and(|w| w.operation.as_ref() == Some(key))).cloned() else { return };
        self.workers.foreground.remove(&id);
        if let Some(mut w) = self.workers.rows.get(&id).cloned() {
            w.status = if !success && output.is_some_and(limited) {
                WorkerStatus::Paused
            } else if success {
                WorkerStatus::Completed
            } else {
                WorkerStatus::Failed
            };
            w.summary = output.filter(|s| !s.trim().is_empty() && !crate::credential(s)).map(|s| capped(s, 4096));
            w.ended_ms = Some(now);
            self.upsert(w, out)
        }
    }

    fn upsert(&mut self, w: Worker, out: &mut Outbox) {
        let scope = Scope::Worker(w.id.clone());
        if self.workers.rows.get(&w.id).is_some_and(|old| old.run < w.run) {
            self.end(&scope, TurnOutcome::Unknown, out);
        }
        self.workers.track_child(&w);
        if self.workers.rows.upsert(w.clone()) {
            if w.kind == WorkerKind::Agent && self.workers.children.contains_key(&w.id) && self.turn(&Scope::Foreground).is_some() {
                self.parent.had_agents = true;
            }
            self.emit(out, AgentEvent::WorkerUpserted(w.clone()));
            if terminal(w.status) {
                self.end(
                    &scope,
                    match w.status {
                        WorkerStatus::Completed => TurnOutcome::Completed,
                        WorkerStatus::Stopped => TurnOutcome::Interrupted,
                        WorkerStatus::Paused => TurnOutcome::Failed { message: syntra_core::failure::FailureKind::Quota.label().into() },
                        _ => TurnOutcome::Failed {
                            message: phrase!("The Claude agent did not finish its task. Review its last action before restarting.", "Агент Claude не завершил задачу. Проверьте его последнее действие перед повторным запуском.").into()
                        },
                    },
                    out,
                )
            }
        }
        self.workers.trim();
    }

    pub(super) fn task(&mut self, now: i64, subtype: &str, f: &wire::Frame<'_>, out: &mut Outbox) {
        if subtype == "background_tasks_changed" {
            self.snapshot(now, &f.tasks, out);
            return;
        }
        let Some(id) = f.task_id.map(NativeId::from) else { return };
        if self.workers.rows.all().len() >= LIMIT && self.workers.rows.get(&id).is_none() {
            self.overflow(out);
            return;
        }
        let inline = f.is_backgrounded == Some(false) && f.task_type.is_some_and(|kind| worker_kind(kind) == WorkerKind::Task);
        if inline && self.workers.rows.get(&id).is_none() && !self.workers.inline.contains(&id) {
            if self.workers.inline.len() >= LIMIT {
                self.overflow(out);
                return;
            }
            self.workers.inline.insert(id);
            return;
        }
        if self.workers.inline.contains(&id) {
            if f.is_backgrounded != Some(true) && f.patch["is_backgrounded"] != true {
                if f.patch["status"].as_str().or(f.status.as_str()).and_then(status).is_some_and(terminal) {
                    self.workers.inline.remove(&id);
                }
                return;
            }
            self.workers.inline.remove(&id);
        }
        let run = f.run_id.or(f.patch["run_id"].as_str());
        let Some(mut w) = self.workers.row(now, id.clone(), run, f.task_type) else { return };
        self.workers.track_child(&w);
        let next = f.patch["status"].as_str().or(f.status.as_str()).and_then(status);
        let active = next == Some(WorkerStatus::Running) || next.is_none() && matches!(subtype, "task_started" | "task_progress");
        if w.kind == WorkerKind::Agent && active && matches!(w.status, WorkerStatus::Idle | WorkerStatus::Paused | WorkerStatus::Lost) {
            reactivate(&mut w, now);
        }
        if let Some(raw) = f.tool_use_id {
            let op = self.workers.operation(self.connection, raw);
            if w.kind == WorkerKind::Agent && w.operation.is_none() {
                let prompt = f.prompt.as_str().filter(|s| !s.trim().is_empty() && !crate::credential(s)).map(|s| Arc::from(capped(s, 8192)));
                if let Some(text) = prompt.or_else(|| self.calls.get(&op)?.assignment.clone()) {
                    out.emit(self.session, Scope::Worker(id.clone()), AgentEvent::UserMessage { key: op.clone(), text, steering: false });
                }
            }
            if let Some(call) = self.calls.get(&op) {
                if let Scope::Worker(worker) = &call.scope {
                    w.parent = Some(worker.clone())
                }
            }
            let previous = NativeId::from(raw);
            if previous != id && self.workers.foreground.remove(&previous) {
                if let Some(mut old) = self.workers.rows.get(&previous).cloned() {
                    old.status = WorkerStatus::Lost;
                    old.ended_ms = Some(now);
                    self.upsert(old, out);
                    self.end(&Scope::Worker(previous), TurnOutcome::Unknown, out);
                }
            }
            w.operation = Some(op);
        }
        if let Scope::Worker(parent) = self.workers.scope(self.connection, f.parent_tool_use_id, None) {
            if parent != id {
                w.parent = Some(parent)
            }
        }
        if let Some(d) = f.description.as_deref().or(f.patch["description"].as_str()) {
            w.title = capped(d, 512)
        }
        if let Some(role) = f.subagent_type {
            w.role = Some(role.into())
        }
        if let Some(path) = &f.output_file {
            w.output_path = Some(path.clone())
        }
        let summary = f.summary.as_deref().or(f.patch["summary"].as_str());
        if let Some(summary) = summary.filter(|s| !crate::credential(s)) {
            w.summary = Some(capped(summary, 4096))
        }
        if let Some(start) = f.start_time {
            w.started_ms = Some(start)
        }
        if f.is_backgrounded == Some(true) {
            self.workers.foreground.remove(&id);
        }
        if f.is_backgrounded == Some(false) {
            self.workers.foreground.insert(id.clone());
        }
        let exhausted = w.kind == WorkerKind::Agent && [summary, f.patch["error"].as_str()].into_iter().flatten().any(limited);
        if w.status == WorkerStatus::Failed && exhausted {
            w.status = WorkerStatus::Paused;
        }
        if !terminal(w.status) {
            if let Some(next) = next {
                w.status = if next == WorkerStatus::Failed && exhausted { WorkerStatus::Paused } else { next };
            }
        }
        let foreground = self.workers.foreground.contains(&id);
        if terminal(w.status) {
            self.requests.retain(|_, r| !matches!(r,Control::Stop(target) if target.id==id && target.run==w.run));
            w.ended_ms = f.patch["end_time"].as_i64().or(w.ended_ms).or(Some(now));
            self.workers.foreground.remove(&id);
            w.can_stop = false;
        }
        if subtype == "task_notification" && w.status != WorkerStatus::Stopped && w.parent.is_none() && self.workers.notified.insert(id.clone(), w.run) != Some(w.run) && !foreground {
            if w.kind == WorkerKind::Agent && self.turn(&Scope::Foreground).is_some() {
                if self.workers.children.get(&id) == Some(&w.run) {
                    self.parent.notify(self.workers.run_id(&id));
                    if self.parent.paused {
                        self.result_deadline = Some(Instant::now() + AGENT_WAIT);
                    }
                }
            } else {
                self.workers.announce(&id);
                self.notification = Some(id)
            }
        }
        let stopped = w.status == WorkerStatus::Stopped;
        self.upsert(w, out);
        if stopped {
            self.finish_wait(out);
        }
    }

    fn snapshot(&mut self, now: i64, tasks: &Value, out: &mut Outbox) {
        let Some(tasks) = tasks.as_array() else { return };
        if tasks.len() > LIMIT {
            self.overflow(out);
            return;
        }
        let mut ids = HashSet::new();
        for task in tasks {
            let Some(id) = task["task_id"].as_str() else { return };
            if !ids.insert(id) {
                return;
            }
            if let Some(run) = task["run_id"].as_str() {
                if self.workers.previous.iter().any(|(i, r)| i.as_str() == id && r == run) {
                    return;
                }
            }
        }
        let mut rows = Vec::new();
        for t in tasks {
            let Some(id) = t["task_id"].as_str().map(NativeId::from) else { continue };
            self.workers.inline.remove(&id);
            self.workers.foreground.remove(&id);
            let Some(mut row) = self.workers.row(now, id, t["run_id"].as_str(), t["task_type"].as_str()) else { return };
            let next = t["status"].as_str().and_then(status);
            if row.status == WorkerStatus::Paused && next == Some(WorkerStatus::Running) {
                reactivate(&mut row, now);
            } else if terminal(row.status) {
                continue;
            }
            row.status = next.unwrap_or(WorkerStatus::Running);
            row.ended_ms = terminal(row.status).then_some(now);
            row.can_stop = row.status == WorkerStatus::Running;
            if let Some(d) = t["description"].as_str() {
                row.title = capped(d, 512)
            }
            if let Some(role) = t["subagent_type"].as_str() {
                row.role = Some(role.into())
            }
            row.started_ms = t["start_time"].as_i64().or(row.started_ms);
            if let Some(op) = t["tool_use_id"].as_str() {
                row.operation = Some(self.workers.operation(self.connection, op))
            }
            if let Scope::Worker(parent) = self.workers.scope(self.connection, t["parent_tool_use_id"].as_str(), None) {
                row.parent = Some(parent)
            }
            self.workers.track_child(&row);
            rows.push(row);
        }
        for id in &self.workers.foreground {
            if let Some(w) = self.workers.rows.get(id).filter(|w| !rows.iter().any(|r| r.id == w.id)) {
                rows.push(w.clone())
            }
        }
        let gone: Vec<_> = self.workers.rows.all().iter().filter(|w| w.status == WorkerStatus::Running && !rows.iter().any(|r| r.id == w.id && r.run == w.run)).map(|w| w.id.clone()).collect();
        self.workers.rows.reconcile(None, rows.clone(), now);
        self.requests.retain(|_, r| !matches!(r,Control::Stop(target) if !self.workers.rows.is_running(target)));
        self.workers.trim();
        self.emit(out, AgentEvent::WorkersRunning { kind: None, workers: rows });
        for id in gone {
            self.end(&Scope::Worker(id), TurnOutcome::Unknown, out)
        }
        self.finish_wait(out);
    }

    pub(super) fn stop(&mut self, kind: WorkerKind, confirmed: Vec<WorkerRun>, out: &mut Outbox) {
        let mut sent = false;
        for run in confirmed {
            if !self.workers.rows.is_running(&run) || !self.workers.rows.get(&run.id).is_some_and(|w| w.kind == kind && w.can_stop) {
                continue;
            }
            if self.requests.values().any(|r| matches!(r,Control::Stop(other) if *other==run)) {
                continue;
            }
            if self.requests.len() >= LIMIT {
                self.reject(out, None, RejectReason::Busy, None);
                return;
            }
            let request = json!({"subtype":"stop_task","task_id":run.id});
            self.control(out, Control::Stop(run), request);
            sent = true;
        }
        if !sent {
            self.reject(out, None, RejectReason::StaleWorker, None)
        }
    }
}
