use super::*;

pub(super) struct Read {
    pub session: SessionId,
    worker: WorkerRun,
    parent: NativeId,
    owner: Option<u64>,
    verified: bool,
}

impl Read {
    pub(super) fn report(&self, state: WorkerHistory, out: &mut Outbox) {
        out.emit(self.session, Scope::Worker(self.worker.id.clone()), AgentEvent::WorkerHistory { run: self.worker.run, state });
    }

    pub(super) fn thread(&self) -> &Arc<str> {
        &self.worker.id.0
    }

    fn valid(&self, adapter: &CodexAdapter) -> bool {
        !adapter.account.signed_out
            && !adapter.account.stale
            && self.owner == adapter.account.tag
            && adapter.streams.get(&self.worker.id.0).is_some_and(|stream| stream.route.session == self.session && stream.agent.as_ref().is_some_and(|w| w.run == self.worker.run && w.id == self.worker.id) && stream.child_owner == adapter.owner_epoch)
    }
}

impl CodexAdapter {
    pub(super) fn read_worker(&mut self, session: SessionId, worker: WorkerRun, out: &mut Outbox) {
        if self.pending.values().any(|p| matches!(p, Pending::Child(read) if read.session == session && read.worker == worker)) {
            return;
        }
        if self.retired.iter().any(|old| old.session == session && old.worker.id == worker.id) {
            self.recall(worker.id.as_str(), worker.id.as_str());
        }
        let Some(root) = self.sessions.get(&session).and_then(|s| s.thread.clone()) else { return };
        let parent = self.streams.get(&worker.id.0).and_then(|s| s.agent.as_ref()).and_then(|w| w.parent.clone()).unwrap_or(root);
        let read = Read { session, worker, parent, owner: self.account.tag, verified: false };
        if !read.valid(self) || self.approvals.secret_sent {
            read.report(WorkerHistory::Unavailable, out);
            return;
        }
        let params = json!({"threadId":read.worker.id,"includeTurns":false});
        read.report(WorkerHistory::Loading, out);
        self.call(Pending::Child(read), "thread/read", params, out);
    }

    pub(super) fn child_reply(&mut self, now: i64, mut read: Read, result: &Value, out: &mut Outbox) {
        if !read.valid(self) || self.approvals.secret_sent {
            read.report(WorkerHistory::Unavailable, out);
            return;
        }
        let id = read.worker.id.as_str();
        if !read.verified {
            let thread = &result["thread"];
            let parent = string(thread, "parentThreadId").or_else(|| string(&thread["source"]["subAgent"]["thread_spawn"], "parent_thread_id"));
            if string(thread, "id") != Some(id) || parent != Some(read.parent.as_str()) {
                read.report(WorkerHistory::Unavailable, out);
                return;
            }
            read.verified = true;
            let params = json!({"threadId":id,"limit":8,"sortDirection":"desc","itemsView":"full"});
            self.call(Pending::Child(read), "thread/turns/list", params, out);
            return;
        }
        let Some(turns) = result["data"].as_array() else {
            read.report(WorkerHistory::Failed, out);
            return;
        };
        let mut partial = result["nextCursor"].is_string() || turns.len() > 8;
        let mut budget = 512;
        for turn in turns.iter().take(8).rev() {
            let Some(turn_id) = string(turn, "id").filter(|id| !id.is_empty()) else {
                partial = true;
                continue;
            };
            let active = turn["status"] == "inProgress";
            if active && self.streams.get(id).is_some_and(|s| s.agent.as_ref().is_some_and(|w| w.status == WorkerStatus::Running)) {
                self.begin(now, id, turn_id, TurnOrigin::Unknown, out);
            }
            let items = array(turn, "items");
            partial |= !turn["items"].is_array() || items.len() > budget;
            for entry in items.iter().take(budget) {
                let Some(kind) = string(entry, "type") else { continue };
                let done = match kind {
                    "userMessage" => true,
                    "agentMessage" if !active || entry["phase"] == "final_answer" => true,
                    "commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall" | "webSearch" => !active || matches!(string(entry, "status"), Some("completed" | "failed" | "cancelled" | "declined")),
                    _ => continue,
                };
                self.item(now, id, turn_id, entry, done, out);
            }
            budget = budget.saturating_sub(items.len());
            if !active && self.streams.get(id).and_then(|s| s.active.as_ref()).is_some_and(|t| t.as_str() == turn_id) {
                self.end(now, id, turn, out);
            }
        }
        read.report(if partial { WorkerHistory::Partial } else { WorkerHistory::Ready }, out);
    }
}
