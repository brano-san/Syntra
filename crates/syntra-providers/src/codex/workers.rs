use super::*;
use syntra_core::phrase;
use std::collections::HashSet;

const MAX_WORKERS: usize = 1024;

pub(super) struct Retired {
    pub session: SessionId,
    pub worker: Worker,
    owner: u64,
    closed: VecDeque<NativeId>,
}

#[derive(Default)]
pub(super) struct Terminals {
    tasks: HashMap<NativeId, Worker>,
    identities: HashMap<NativeId, (NativeId, u32)>,
    pages: Option<Pages>,
    ended: VecDeque<NativeId>,
}

#[derive(Default)]
struct Pages {
    workers: HashMap<NativeId, Worker>,
    items: HashMap<NativeId, NativeId>,
    cursors: HashSet<String>,
    dirty: bool,
}

fn worker(id: NativeId, kind: WorkerKind, title: String, route: &Route, now: i64) -> Worker {
    let parent = match &route.scope {
        Scope::Foreground => None,
        Scope::Worker(id) => Some(id.clone()),
    };
    let id = match (kind, &parent) {
        (WorkerKind::Task, Some(thread)) => NativeId::from(format!("terminal/{}:{}/{}", thread.as_str().len(), thread.as_str(), id.as_str())),
        _ => id,
    };
    Worker { id, run: 1, kind, parent, operation: None, title, role: None, status: WorkerStatus::Running, started_ms: Some(now), ended_ms: None, summary: None, output_path: None, can_stop: false, can_message: false }
}

fn status(s: &str) -> WorkerStatus {
    match s {
        "interrupted" | "shutdown" => WorkerStatus::Stopped,
        "completed" => WorkerStatus::Completed,
        "errored" | "failed" | "systemError" => WorkerStatus::Failed,
        "notFound" => WorkerStatus::Lost,
        "idle" | "queued" | "pending" => WorkerStatus::Idle,
        "rateLimited" | "usageLimitExceeded" | "pausedByLimit" => WorkerStatus::Paused,
        _ => WorkerStatus::Running,
    }
}

fn limited(message: &str) -> bool {
    use syntra_core::failure::FailureKind;
    matches!(FailureKind::classify(message), FailureKind::Quota | FailureKind::RateLimit)
}

impl Stream {
    pub(super) fn agent_status(&mut self, now: i64, status: WorkerStatus, out: &mut Outbox) {
        let Some(agent) = self.agent.as_mut() else { return };
        if !matches!(agent.status, WorkerStatus::Running | WorkerStatus::Idle | WorkerStatus::Lost) {
            return;
        }
        agent.status = status;
        agent.can_stop = status == WorkerStatus::Running && self.active.is_some();
        agent.ended_ms = (status != WorkerStatus::Running).then_some(now);
        self.route.emit(out, AgentEvent::WorkerUpserted(agent.clone()));
    }

    pub(super) fn agent_started(&mut self, now: i64, out: &mut Outbox) {
        let Some(agent) = self.agent.as_mut() else { return };
        if agent.status != WorkerStatus::Running && (!self.closed.is_empty() || matches!(agent.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped | WorkerStatus::Paused)) {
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
                TurnOutcome::Failed { message } if limited(message) => WorkerStatus::Paused,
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
        let Some(id) = item.process.clone().filter(|id| !id.as_str().is_empty()) else { return };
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

    pub(super) fn command_done(&mut self, id: &str, item: &items::Item, result: &OperationResult, now: i64, route: &Route, out: &mut Outbox) -> bool {
        if !item.retired && item.process.is_some() && result.exit_code.is_none() && result.status == OperationStatus::Succeeded {
            self.provisional(item, now, route, out);
            return true;
        }
        let status = match result.status {
            OperationStatus::Succeeded => WorkerStatus::Completed,
            OperationStatus::Failed => WorkerStatus::Failed,
            _ => WorkerStatus::Stopped,
        };
        if let Some(process) = item.process.as_ref().filter(|p| self.identities.get(*p).is_none_or(|(current, _)| current.as_str() == id) && self.tasks.get(*p).is_none_or(|task| task.operation.as_ref().is_none_or(|key| key == &item.key))) {
            self.finish(process.clone(), status, now, route, out);
        }
        false
    }
}

impl CodexAdapter {
    fn make_room(&mut self, parent: &str) -> bool {
        if self.streams.len() < MAX_WORKERS + self.sessions.len() {
            return true;
        }
        let requested: HashSet<&Arc<str>> = self.pending.values().filter_map(Pending::child).collect();
        let finished = self.streams.iter().filter_map(|(thread, stream)| {
            let agent = stream.agent.as_ref()?;
            let settled = matches!(agent.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped | WorkerStatus::Paused | WorkerStatus::Lost);
            let quiet = settled && stream.active.is_none() && !stream.unknown_turn && stream.after_replay.is_none() && stream.terminals.tasks.is_empty() && stream.terminals.pages.is_none();
            (quiet && thread.as_ref() != parent && !requested.contains(thread) && !self.approvals.pending_for(thread)).then_some((agent.ended_ms, thread))
        });
        let Some(oldest) = finished.min().map(|(_, thread)| thread.clone()) else { return false };
        let Some(Stream { route, agent: Some(worker), child_owner, closed, .. }) = self.streams.remove(&oldest) else { return false };
        if self.retired.len() >= MAX_WORKERS {
            if let Some(old) = self.retired.pop_front() {
                self.forget(old.worker.id.0);
            }
        }
        self.retired.push_back(Retired { session: route.session, worker, owner: child_owner, closed });
        true
    }

    pub(super) fn recall(&mut self, thread: &str, parent: &str) -> bool {
        let Some(old) = self.retired.iter().position(|old| old.worker.id.as_str() == thread).and_then(|index| self.retired.remove(index)) else { return false };
        if !self.make_room(parent) {
            self.retired.push_front(old);
            return false;
        }
        let key = old.worker.id.clone();
        let mut child = Stream::new(self.connection, key.as_str(), Route { session: old.session, scope: Scope::Worker(key.clone()) }, ProviderSettings::default());
        child.agent = Some(old.worker);
        child.child_owner = old.owner;
        child.closed = old.closed;
        self.streams.insert(key.0, child);
        self.child_added = true;
        true
    }

    pub(super) fn relaunched(&mut self, thread: &str, turn: &str) {
        let fresh = |old: &Retired| old.worker.id.as_str() == thread && old.owner == self.owner_epoch && !turn.is_empty() && !old.closed.iter().any(|id| id.as_str() == turn);
        if self.retired.iter().any(fresh) {
            self.recall(thread, thread);
        }
    }

    fn child(&mut self, now: i64, parent: &str, id: &str) -> Option<&mut Stream> {
        let owner = &self.streams.get(parent).filter(|s| s.child_owner == self.owner_epoch)?.route;
        let session = owner.session;
        if !self.streams.contains_key(id) {
            let foreign = self.retired.iter().any(|old| old.worker.id.as_str() == id && (old.session != session || old.owner != self.owner_epoch));
            let agent = worker(id.into(), WorkerKind::Agent, id.into(), owner, now);
            if id.is_empty() || foreign {
                self.diagnostics.dropped += 1;
                return None;
            }
            if !self.recall(id, parent) {
                if !self.make_room(parent) {
                    self.diagnostics.dropped += 1;
                    return None;
                }
                let mut agent = agent;
                if let Some(session) = self.sessions.get(&session) {
                    agent.run = session.prior.saturating_add(1);
                }
                let key = agent.id.clone();
                let mut child = Stream::new(self.connection, id, Route { session, scope: Scope::Worker(key.clone()) }, ProviderSettings::default());
                child.agent = Some(agent);
                child.child_owner = self.owner_epoch;
                self.streams.insert(key.0, child);
                self.child_added = true;
            }
        }
        let owner = self.streams.get(parent)?.route.scope.clone();
        let wanted = match owner {
            Scope::Foreground => None,
            Scope::Worker(id) => Some(id),
        };
        self.streams.get_mut(id).filter(|s| s.route.session == session && s.child_owner == self.owner_epoch && s.agent.as_ref().is_some_and(|w| w.parent == wanted))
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
            let state = &v["agentsStates"][id];
            let signal = string(state, "status").or_else(|| string(v, "kind"));
            if matches!(v["tool"].as_str(), Some("sendInput" | "sendMessage" | "resumeAgent")) && matches!(signal, None | Some("queued" | "pending" | "pendingInit")) {
                continue;
            }
            let buffered_start = self.buffered.iter().any(|event| event.thread == id && event.method == "turn/started");
            let Some(child) = self.child(now, parent, id) else { continue };
            if v["tool"] == "spawnAgent" && child.assignment.is_none() {
                if let Some(prompt) = string(v, "prompt").filter(|s| !s.trim().is_empty() && !crate::credential(s)) {
                    let text: Arc<str> = items::capped(prompt, 8192).into();
                    child.assignment = Some(text.clone());
                    child.route.emit(out, AgentEvent::UserMessage { key: key.clone(), text, steering: false });
                }
            }
            if let Some(agent) = child.agent.as_mut() {
                if agent.operation.is_none() {
                    agent.operation = Some(key.clone());
                }
                if let Some(title) = field(v, "agentPath") {
                    agent.title = title.strip_prefix("/root/").map(str::to_owned).unwrap_or(title);
                }
                if let Some(summary) = string(state, "message").filter(|v| !crate::credential(v)) {
                    agent.summary = Some(items::capped(summary, 4096));
                    if matches!(agent.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped) {
                        child.route.emit(out, AgentEvent::WorkerUpserted(agent.clone()));
                    }
                }
            }
            let mut status = status(signal.unwrap_or("running"));
            if status == WorkerStatus::Failed && string(state, "message").is_some_and(limited) {
                status = WorkerStatus::Paused;
            }
            if matches!(signal, Some("started" | "running" | "resumed" | "active")) && child.active.is_none() && child.agent.as_ref().is_some_and(|worker| worker.status != WorkerStatus::Running) {
                child.agent_started(now, out);
                continue;
            }
            if child.active.is_some() && child.agent.as_ref().is_some_and(|w| w.run > 1) && status != WorkerStatus::Running {
                continue;
            }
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
        let invalid = || notice(Severity::Warning, phrase!("Codex returned an incomplete terminal list. Refresh it before stopping a process.", "Codex вернул неполный список терминалов. Обновите список перед остановкой процесса."));
        if !v["data"].is_array() || !(v["nextCursor"].is_null() || v["nextCursor"].is_string()) {
            stream.route.emit(out, invalid());
            return;
        }
        for terminal in array(v, "data") {
            let (Some(id), Some(item_id)) = (string(terminal, "processId").filter(|s| !s.is_empty()).map(NativeId::from), string(terminal, "itemId").filter(|s| !s.is_empty())) else {
                stream.route.emit(out, invalid());
                return;
            };
            if pages.items.len() >= MAX_WORKERS || pages.items.insert(id.clone(), item_id.into()).is_some() {
                stream.route.emit(out, invalid());
                return;
            }
            let item = string(terminal, "itemId").and_then(|id| stream.items.get(id));
            if item.is_some_and(|item| !item.retired && item.command.as_ref().is_some_and(|c| !c.background)) {
                continue;
            }
            let mut task = worker(id.clone(), WorkerKind::Task, items::clean(string(terminal, "command").unwrap_or_default()), &stream.route, now);
            task.operation = item.map(|i| i.key.clone());
            task.can_stop = true;
            pages.workers.insert(id, task);
        }
        let cursor = string(v, "nextCursor");
        if pages.workers.len() > MAX_WORKERS || pages.cursors.len() >= 128 || cursor.is_some_and(|c| !pages.cursors.insert(c.into())) {
            stream.route.emit(out, invalid());
            return;
        }
        if let Some(cursor) = cursor {
            stream.terminals.pages = Some(pages);
            let params = json!({"threadId":thread,"cursor":cursor});
            self.call(Pending::List(session, thread), "thread/backgroundTerminals/list", params, out);
            return;
        }
        let terminals = &mut stream.terminals;
        pages.workers.retain(|id, w| {
            let Some(item) = pages.items.remove(id) else { return false };
            if let Some((old, run)) = terminals.identities.get_mut(id) {
                if *old != item {
                    *run = run.saturating_add(1);
                    *old = item;
                    terminals.ended.retain(|v| v != id);
                }
                w.run = *run;
            } else if terminals.identities.len() < MAX_WORKERS * 4 {
                terminals.identities.insert(id.clone(), (item, 1));
            } else {
                w.can_stop = false;
            }
            !terminals.ended.contains(id)
        });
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
            if kind == WorkerKind::Agent {
                let Some(stream) = self.streams.get(&id.0).filter(|s| s.route.session == session && s.child_owner == self.owner_epoch) else { continue };
                let Some(turn) = stream.active.as_ref() else { continue };
                let worker = WorkerRun { id, run };
                if !stream.agent.as_ref().is_some_and(|w| w.run == run && w.can_stop && w.status == WorkerStatus::Running) || self.pending.values().any(|p| matches!(p, Pending::ChildStop(s, w, _) if *s == session && w == &worker)) {
                    continue;
                }
                let params = json!({"threadId":worker.id, "turnId":turn});
                self.call(Pending::ChildStop(session, worker, turn.clone()), "turn/interrupt", params, out);
                stopped = true;
                continue;
            }
            let mut owners = self.streams.iter().filter(|(_, stream)| stream.route.session == session).flat_map(|(thread, stream)| stream.terminals.tasks.iter().map(move |(process, task)| (thread, process, task))).filter(|(_, _, task)| task.id == id);
            let Some((thread, process, task)) = owners.next() else { continue };
            if owners.next().is_some() || !task.can_stop || task.run != run || task.status != WorkerStatus::Running || self.pending.values().any(|p| matches!(p,Pending::Stop(s,t,p,_) if *s==session && &t.0==thread && p==process)) {
                continue;
            }
            let params = json!({"threadId":thread,"processId":process});
            self.call(Pending::Stop(session, NativeId(thread.clone()), process.clone(), run), "thread/backgroundTerminals/terminate", params, out);
            stopped = true;
        }
        if !stopped {
            reject(out, session, None, RejectReason::StaleWorker, None);
        }
    }

    pub(super) fn stopped(&mut self, now: i64, thread: NativeId, id: NativeId, run: u32, terminated: bool, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(&thread.0) else { return };
        if stream.terminals.tasks.get(&id).is_none_or(|task| task.run != run) {
            return;
        }
        if terminated {
            stream.terminals.finish(id, WorkerStatus::Stopped, now, &stream.route, out);
        } else {
            reject(out, stream.route.session, None, RejectReason::Refused, Some(phrase!("Codex did not stop the terminal. Check the refreshed list of running terminals.", "Codex не остановил терминал. Проверьте обновлённый список запущенных терминалов.").into()));
            self.list_terminals(thread.as_str(), out);
        }
    }
}
