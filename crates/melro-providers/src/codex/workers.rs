use super::*;
use melro_core::phrase;
use std::collections::HashSet;

const MAX_WORKERS: usize = 1024;

#[derive(Default)]
pub(super) struct Terminals {
    tasks: HashMap<NativeId, Worker>,
    pages: Option<Pages>,
    ended: VecDeque<NativeId>,
}

#[derive(Default)]
struct Pages {
    workers: HashMap<NativeId, Worker>,
    cursors: HashSet<String>,
    dirty: bool,
}

fn worker(id: NativeId, kind: WorkerKind, title: String, route: &Route, now: i64) -> Worker {
    let parent = match &route.scope {
        Scope::Foreground => None,
        Scope::Worker(id) => Some(id.clone()),
    };
    Worker { id, run: 1, kind, parent, operation: None, title, role: None, status: WorkerStatus::Running, started_ms: Some(now), ended_ms: None, summary: None, output_path: None, can_stop: false, can_message: false }
}

fn status(s: &str) -> WorkerStatus {
    match s {
        "interrupted" | "shutdown" => WorkerStatus::Stopped,
        "completed" => WorkerStatus::Completed,
        "errored" | "failed" | "systemError" => WorkerStatus::Failed,
        "notFound" => WorkerStatus::Lost,
        "idle" => WorkerStatus::Idle,
        _ => WorkerStatus::Running,
    }
}

impl Stream {
    pub(super) fn agent_status(&mut self, now: i64, status: WorkerStatus, out: &mut Outbox) {
        let Some(agent) = self.agent.as_mut() else { return };
        if !matches!(agent.status, WorkerStatus::Running | WorkerStatus::Idle | WorkerStatus::Lost) {
            return;
        }
        agent.status = status;
        agent.ended_ms = (status != WorkerStatus::Running).then_some(now);
        self.route.emit(out, AgentEvent::WorkerUpserted(agent.clone()));
    }

    pub(super) fn agent_started(&mut self, now: i64, out: &mut Outbox) {
        let Some(agent) = self.agent.as_mut() else { return };
        if !self.closed.is_empty() || matches!(agent.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped) {
            agent.run = agent.run.saturating_add(1);
            agent.summary = None;
            agent.started_ms = Some(now);
            agent.status = WorkerStatus::Running;
        }
        self.agent_status(now, WorkerStatus::Running, out);
    }

    pub(super) fn agent_ended(&mut self, now: i64, outcome: &TurnOutcome, out: &mut Outbox) {
        self.agent_status(
            now,
            match outcome {
                TurnOutcome::Completed => WorkerStatus::Completed,
                TurnOutcome::Interrupted => WorkerStatus::Stopped,
                TurnOutcome::Failed { .. } => WorkerStatus::Failed,
                TurnOutcome::Unknown => WorkerStatus::Lost,
            },
            out,
        );
    }

    pub(super) fn background(&mut self, now: i64, turn: &NativeId, out: &mut Outbox) {
        for item in self.items.running(turn) {
            let Some(op) = item.command.as_mut() else { continue };
            op.background = true;
            self.route.emit(out, AgentEvent::OperationUpdated { key: item.key.clone(), operation: op.clone() });
            self.terminals.provisional(item, now, &self.route, out);
        }
    }
}

impl Terminals {
    fn provisional(&mut self, item: &items::Item, now: i64, route: &Route, out: &mut Outbox) {
        let id = item.process.clone().unwrap_or_else(|| item.key.clone());
        if self.tasks.contains_key(&id) || self.ended.contains(&id) || self.tasks.len() >= MAX_WORKERS {
            return;
        }
        let title = item.command.as_ref().map_or_else(|| id.as_str().into(), |op| op.title.clone());
        let mut task = worker(id.clone(), WorkerKind::Task, title, route, now);
        task.operation = Some(item.key.clone());
        self.tasks.insert(id, task.clone());
        route.emit(out, AgentEvent::WorkerUpserted(task));
    }

    fn finish(&mut self, id: NativeId, status: WorkerStatus, now: i64, route: &Route, out: &mut Outbox) {
        if let Some(mut task) = self.tasks.remove(&id) {
            task.status = status;
            task.can_stop = false;
            task.ended_ms = Some(now);
            route.emit(out, AgentEvent::WorkerUpserted(task));
        }
        self.ended.push_back(id);
        if self.ended.len() > MAX_WORKERS {
            self.ended.pop_front();
        }
    }

    pub(super) fn command_done(&mut self, item: &items::Item, result: OperationStatus, now: i64, live: bool, route: &Route, out: &mut Outbox) {
        if live {
            self.provisional(item, now, route, out);
            return;
        }
        let status = match result {
            OperationStatus::Succeeded => WorkerStatus::Completed,
            OperationStatus::Failed => WorkerStatus::Failed,
            _ => WorkerStatus::Stopped,
        };
        if let Some(process) = &item.process {
            self.finish(process.clone(), status, now, route, out);
        }
        if self.tasks.contains_key(&item.key) {
            self.finish(item.key.clone(), status, now, route, out);
        }
    }
}

impl CodexAdapter {
    fn child(&mut self, now: i64, parent: &str, id: &str) -> Option<&mut Stream> {
        let owner = &self.streams.get(parent)?.route;
        let session = owner.session;
        if !self.streams.contains_key(id) {
            if self.streams.len() >= MAX_WORKERS + self.sessions.len() || id.is_empty() {
                self.diagnostics.dropped += 1;
                return None;
            }
            let key = NativeId::from(id);
            let mut child = Stream::new(Route { session, scope: Scope::Worker(key.clone()) }, ProviderSettings::default());
            child.agent = Some(worker(key.clone(), WorkerKind::Agent, id.into(), owner, now));
            self.streams.insert(key.0, child);
        }
        self.streams.get_mut(id).filter(|s| s.route.session == session && s.agent.is_some())
    }

    pub(super) fn child_started(&mut self, now: i64, parent: &str, v: &Value, out: &mut Outbox) {
        let Some(id) = string(v, "id") else { return };
        let Some(child) = self.child(now, parent, id) else { return };
        if let Some(agent) = child.agent.as_mut() {
            if let Some(title) = field(v, "agentNickname") {
                agent.title = title;
            }
            agent.role = field(v, "agentRole");
        }
        child.agent_status(now, status(string(&v["status"], "type").unwrap_or_default()), out);
    }

    pub(super) fn collaboration(&mut self, now: i64, parent: &str, v: &Value, key: NativeId, out: &mut Outbox) {
        let states = v["agentsStates"].as_object();
        let mut ids = std::collections::BTreeSet::new();
        ids.extend(array(v, "receiverThreadIds").iter().filter_map(Value::as_str));
        if let Some(states) = states {
            ids.extend(states.keys().map(String::as_str));
        }
        ids.extend(string(v, "agentThreadId"));
        for id in ids {
            let buffered_start = self.buffered.iter().any(|event| event.thread == id && event.method == "turn/started");
            let Some(child) = self.child(now, parent, id) else { continue };
            let state = &v["agentsStates"][id];
            if let Some(agent) = child.agent.as_mut() {
                if agent.operation.is_none() {
                    agent.operation = Some(key.clone());
                }
                if let Some(title) = field(v, "agentPath") {
                    agent.title = title;
                }
                if let Some(summary) = string(state, "message") {
                    agent.summary = Some(items::capped(summary, 4096));
                }
            }
            let next = string(state, "status").or_else(|| string(v, "kind")).unwrap_or("running");
            let status = status(next);
            if buffered_start && status != WorkerStatus::Running {
                child.agent_status(now, WorkerStatus::Running, out);
                child.after_replay = Some((now, status));
            } else {
                child.agent_status(now, status, out);
            }
        }
    }

    pub fn refresh_terminals(&mut self, session: SessionId, out: &mut Outbox) {
        let threads: Vec<_> = self.streams.iter().filter(|(_, s)| s.route.session == session).map(|(id, _)| id.clone()).collect();
        for thread in threads {
            self.list_terminals(&thread, out);
        }
    }

    pub(super) fn list_terminals(&mut self, id: &str, out: &mut Outbox) {
        if self.terminals_unavailable {
            return;
        }
        let Some(stream) = self.streams.get_mut(id) else { return };
        if let Some(pages) = stream.terminals.pages.as_mut() {
            pages.dirty = true;
            return;
        }
        stream.terminals.pages = Some(Pages::default());
        let session = stream.route.session;
        self.call(Pending::List(session, id.into()), "thread/backgroundTerminals/list", json!({"threadId":id}), out);
    }

    pub(super) fn terminal_page(&mut self, now: i64, thread: NativeId, v: &Value, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(&thread.0) else { return };
        let session = stream.route.session;
        let Some(mut pages) = stream.terminals.pages.take() else { return };
        if pages.dirty {
            self.list_terminals(thread.as_str(), out);
            return;
        }
        for terminal in array(v, "data") {
            let Some(id) = string(terminal, "processId").map(NativeId::from) else { continue };
            let item = string(terminal, "itemId").and_then(|id| stream.items.get(id));
            if item.is_some_and(|item| item.command.as_ref().is_some_and(|c| !c.background)) {
                continue;
            }
            let mut task = worker(id.clone(), WorkerKind::Task, items::clean(string(terminal, "command").unwrap_or_default()), &stream.route, now);
            task.operation = item.map(|i| i.key.clone());
            task.can_stop = true;
            pages.workers.insert(id, task);
        }
        let cursor = string(v, "nextCursor");
        if pages.workers.len() > MAX_WORKERS || pages.cursors.len() >= 128 || cursor.is_some_and(|c| !pages.cursors.insert(c.into())) {
            stream.route.emit(out, notice(Severity::Warning, phrase!("Incomplete terminal list", "Неполный список терминалов")));
            return;
        }
        if let Some(cursor) = cursor {
            stream.terminals.pages = Some(pages);
            let params = json!({"threadId":thread,"cursor":cursor});
            self.call(Pending::List(session, thread), "thread/backgroundTerminals/list", params, out);
            return;
        }
        pages.workers.retain(|id, _| !stream.terminals.ended.contains(id));
        stream.terminals.tasks = pages.workers;
        let workers = self.streams.values().filter(|s| s.route.session == session).flat_map(|s| s.terminals.tasks.values().cloned()).collect();
        out.emit(session, Scope::Foreground, AgentEvent::WorkersRunning { kind: Some(WorkerKind::Task), workers });
    }

    pub(super) fn terminal_error(&mut self, thread: &NativeId, unavailable: bool, out: &mut Outbox) {
        if let Some(s) = self.streams.get_mut(&thread.0) {
            s.terminals.pages = None;
        }
        if unavailable {
            self.terminals_unavailable = true;
            for stream in self.streams.values_mut() {
                stream.terminals.pages = None;
                for task in stream.terminals.tasks.values_mut() {
                    task.can_stop = false;
                    stream.route.emit(out, AgentEvent::WorkerUpserted(task.clone()));
                }
            }
        }
    }

    pub(super) fn stop_workers(&mut self, session: SessionId, kind: WorkerKind, confirmed: Vec<WorkerRun>, out: &mut Outbox) {
        let mut stopped = false;
        for WorkerRun { id, run } in confirmed {
            if kind != WorkerKind::Task || run != 1 || self.pending.values().any(|p| matches!(p,Pending::Stop(s,_,process) if *s==session && *process==id)) {
                continue;
            }
            let mut owners = self.streams.iter().filter(|(_, s)| s.route.session == session && s.terminals.tasks.get(&id).is_some_and(|w| w.can_stop && w.status == WorkerStatus::Running));
            let Some((thread, _)) = owners.next() else { continue };
            if owners.next().is_some() {
                continue;
            }
            let params = json!({"threadId":thread,"processId":id});
            self.call(Pending::Stop(session, NativeId(thread.clone()), id), "thread/backgroundTerminals/terminate", params, out);
            stopped = true;
        }
        if !stopped {
            reject(out, session, None, RejectReason::StaleWorker, None);
        }
    }

    pub(super) fn stopped(&mut self, now: i64, thread: NativeId, id: NativeId, terminated: bool, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(&thread.0) else { return };
        if terminated {
            stream.terminals.finish(id, WorkerStatus::Stopped, now, &stream.route, out);
        } else {
            reject(out, stream.route.session, None, RejectReason::Refused, Some(phrase!("Terminal not stopped", "Терминал не остановлен").into()));
            self.list_terminals(thread.as_str(), out);
        }
    }
}
