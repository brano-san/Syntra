use crate::event::{Worker, WorkerKind, WorkerStatus};
use crate::ids::NativeId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workers {
    entries: Vec<Worker>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indicator {
    Agents(usize),
    Tasks(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Active {
    pub agents: usize,
    pub tasks: usize,
}

impl Active {
    pub fn indicator(self) -> Option<Indicator> {
        match self {
            Self { agents: 0, tasks: 0 } => None,
            Self { agents: 0, tasks } => Some(Indicator::Tasks(tasks)),
            Self { agents, .. } => Some(Indicator::Agents(agents)),
        }
    }
}

const FINISHED_LIMIT: usize = 500;

impl Workers {
    pub fn restore(entries: Vec<Worker>) -> Self {
        Self { entries }
    }

    pub fn all(&self) -> &[Worker] {
        &self.entries
    }

    pub fn get(&self, id: &NativeId) -> Option<&Worker> {
        self.entries.iter().find(|worker| worker.id == *id)
    }

    pub fn active(&self) -> Active {
        let mut active = Active::default();
        for worker in self.entries.iter().filter(|worker| worker.status == WorkerStatus::Running) {
            match worker.kind {
                WorkerKind::Agent => active.agents += 1,
                WorkerKind::Task => active.tasks += 1,
            }
        }
        active
    }

    pub fn running(&self, kind: WorkerKind) -> impl Iterator<Item = &Worker> {
        self.entries.iter().filter(move |worker| worker.kind == kind && worker.status == WorkerStatus::Running)
    }

    pub fn finished(&self, kind: WorkerKind) -> impl Iterator<Item = &Worker> {
        self.entries.iter().rev().filter(move |worker| worker.kind == kind && worker.status != WorkerStatus::Running)
    }

    pub fn children<'a>(&'a self, parent: &'a NativeId) -> impl Iterator<Item = &'a Worker> {
        self.entries.iter().filter(move |worker| worker.parent.as_ref() == Some(parent))
    }

    pub fn depth(&self, id: &NativeId) -> usize {
        let mut depth = 0;
        let mut current = self.get(id).and_then(|worker| worker.parent.as_ref());
        while let Some(parent) = current.and_then(|parent| self.get(parent)) {
            depth += 1;
            if depth >= self.entries.len() {
                break;
            }
            current = parent.parent.as_ref();
        }
        depth
    }

    pub fn upsert(&mut self, worker: Worker) -> bool {
        let same_work = |known: &Worker| known.id == worker.id || (known.operation.is_some() && known.operation == worker.operation && known.kind != worker.kind);
        let Some(at) = self.entries.iter().position(same_work) else {
            self.entries.push(worker);
            self.trim();
            return true;
        };
        let known = &mut self.entries[at];
        if known.id != worker.id {
            if known.kind == WorkerKind::Agent {
                return false;
            }
            *known = worker;
            return true;
        }
        let before = known.clone();
        let terminal = matches!(known.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped);
        let restarted = worker.status == WorkerStatus::Running && worker.started_ms.is_some() && worker.started_ms > known.ended_ms;
        let status = if terminal && !restarted { known.status } else { worker.status };
        let ended_ms = if status == WorkerStatus::Running { None } else { known.ended_ms.or(worker.ended_ms) };
        *known = Worker {
            status,
            ended_ms,
            parent: worker.parent.or_else(|| before.parent.clone()),
            operation: worker.operation.or_else(|| before.operation.clone()),
            title: if worker.title.is_empty() { before.title.clone() } else { worker.title },
            role: worker.role.or_else(|| before.role.clone()),
            started_ms: before.started_ms.filter(|_| !restarted).or(worker.started_ms),
            summary: worker.summary.or_else(|| before.summary.clone()),
            output_path: worker.output_path.or_else(|| before.output_path.clone()),
            ..worker
        };
        *known != before
    }

    pub fn reconcile(&mut self, running: Vec<Worker>, at_ms: i64) -> bool {
        let ids: Vec<NativeId> = running.iter().map(|worker| worker.id.clone()).collect();
        let mut changed = false;
        for worker in running {
            changed |= self.upsert(worker);
        }
        changed | self.lose(at_ms, |id| ids.contains(id))
    }

    pub fn lose(&mut self, at_ms: i64, still_running: impl Fn(&NativeId) -> bool) -> bool {
        let mut changed = false;
        for worker in self.entries.iter_mut().filter(|worker| worker.status == WorkerStatus::Running && !still_running(&worker.id)) {
            worker.status = WorkerStatus::Lost;
            worker.ended_ms = Some(at_ms);
            changed = true;
        }
        changed
    }

    fn trim(&mut self) {
        let finished = self.entries.iter().filter(|worker| worker.status != WorkerStatus::Running).count();
        if finished > FINISHED_LIMIT {
            if let Some(oldest) = self.entries.iter().position(|worker| worker.status != WorkerStatus::Running) {
                self.entries.remove(oldest);
            }
        }
    }
}

#[cfg(test)]
mod tests;
