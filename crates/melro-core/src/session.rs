use crate::command::Attachment;
use crate::event::*;
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use crate::transcript::{BlockId, Delivery, Patch, Transcript};
use crate::workers::Workers;
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    pub link: Link,
    pub connection: Option<ConnectionId>,
    pub ready: Option<SessionReady>,
    pub turn: Option<Turn>,
    pub approvals: Vec<PendingApproval>,
    pub context: Option<ContextUsage>,
    pub queued: u32,
    pub finished_turns: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Idle,
    Connecting,
    Ready,
    Lost {
        reason: DisconnectReason,
        detail: String,
        resumable: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub id: NativeId,
    pub origin: TurnOrigin,
    pub started_ms: i64,
    pub interrupting: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingApproval {
    pub request: ApprovalRequest,
    pub worker: Option<NativeId>,
    pub block: BlockId,
    pub answered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    Quiet,
    Running,
    NeedsAnswer,
}

impl SessionStatus {
    pub fn activity(&self) -> Activity {
        if self.approvals.iter().any(|pending| !pending.answered) {
            Activity::NeedsAnswer
        } else if self.turn.is_some() {
            Activity::Running
        } else {
            Activity::Quiet
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Block { stream: Scope, patch: Patch },
    Workers(Workers),
    Status(Box<SessionStatus>),
}

const LIVE_BLOCKS: usize = 32;

#[derive(Debug)]
pub struct SessionState {
    id: SessionId,
    main: Transcript,
    streams: HashMap<NativeId, Transcript>,
    workers: Workers,
    status: SessionStatus,
    sequence: u64,
    workers_dirty: bool,
    status_dirty: bool,
}

#[derive(Debug, Default)]
pub struct Resume {
    pub next_block: u32,
    pub streams: Vec<(NativeId, u32)>,
    pub workers: Workers,
}

impl SessionState {
    pub fn new(id: SessionId, resume: Resume) -> Self {
        Self {
            id,
            main: Transcript::resume(BlockId(resume.next_block)),
            streams: resume.streams.into_iter().map(|(worker, next)| (worker, Transcript::resume(BlockId(next)))).collect(),
            workers: resume.workers,
            status: SessionStatus::default(),
            sequence: 0,
            workers_dirty: false,
            status_dirty: false,
        }
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn status(&self) -> &SessionStatus {
        &self.status
    }

    pub fn workers(&self) -> &Workers {
        &self.workers
    }

    pub fn transcript(&self) -> &Transcript {
        &self.main
    }

    pub fn through(&self) -> u64 {
        self.sequence
    }

    pub fn connecting(&mut self, connection: ConnectionId) {
        self.status.link = Link::Connecting;
        self.status.connection = Some(connection);
        self.status_dirty = true;
    }

    pub fn queue_message(&mut self, at_ms: i64, key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool) {
        self.main.user_message(at_ms, key, text, attachments, steering, Delivery::Queued);
        self.status.queued += 1;
        self.status_dirty = true;
    }

    pub fn message_sent(&mut self, key: &NativeId) {
        self.main.delivered(key, Delivery::Sent);
        self.status.queued = self.status.queued.saturating_sub(1);
        self.status_dirty = true;
    }

    pub fn interrupting(&mut self, turn: &NativeId) {
        if let Some(current) = self.status.turn.as_mut().filter(|current| current.id == *turn) {
            current.interrupting = true;
            self.status_dirty = true;
        }
    }

    pub fn answered(&mut self, id: ApprovalId) -> bool {
        let Some(pending) = self.status.approvals.iter_mut().find(|pending| pending.request.id == id && !pending.answered) else { return false };
        pending.answered = true;
        self.status_dirty = true;
        true
    }

    pub fn apply(&mut self, envelope: SessionEvent) -> bool {
        if envelope.session != self.id || self.status.connection != Some(envelope.connection) {
            return false;
        }
        self.sequence += 1;
        let SessionEvent { at_ms, scope, event, .. } = envelope;
        match event {
            AgentEvent::Ready(ready) => {
                self.status.link = Link::Ready;
                self.status.ready = Some(ready);
                self.status_dirty = true;
            }
            AgentEvent::Context(context) if scope == Scope::Foreground => {
                self.status_dirty |= self.status.context != Some(context);
                self.status.context = Some(context);
            }
            AgentEvent::Context(_) | AgentEvent::ModelsListed { .. } | AgentEvent::Quota(_) => {}
            AgentEvent::TurnStarted { turn, origin } => self.turn_started(at_ms, scope, turn, origin),
            AgentEvent::TurnEnded { turn, outcome } => self.turn_ended(at_ms, scope, &turn, outcome),
            AgentEvent::ApprovalRequested(request) => self.approval_requested(at_ms, scope, request),
            AgentEvent::ApprovalResolved { id, resolution } => {
                self.main.approval_resolved(id, resolution);
                self.status.approvals.retain(|pending| pending.request.id != id);
                self.status_dirty = true;
            }
            AgentEvent::WorkerUpserted(worker) => self.workers_dirty |= self.workers.upsert(worker),
            AgentEvent::WorkersRunning { workers } => self.workers_dirty |= self.workers.reconcile(workers, at_ms),
            AgentEvent::MessageAccepted { key } => self.main.delivered(&key, Delivery::Accepted),
            AgentEvent::CommandRejected { message: Some(message), .. } => self.main.delivered(&message, Delivery::Rejected),
            AgentEvent::CommandRejected { message: None, detail, .. } => {
                if let Some(detail) = detail {
                    self.main.notice(at_ms, Severity::Warning, detail, None);
                }
            }
            AgentEvent::Disconnected { reason, detail, resumable } => self.disconnected(at_ms, reason, detail, resumable),
            event => transcribe(self.stream(scope), at_ms, event),
        }
        true
    }

    fn stream(&mut self, scope: Scope) -> &mut Transcript {
        match scope {
            Scope::Foreground => &mut self.main,
            Scope::Worker(worker) => self.streams.entry(worker).or_default(),
        }
    }

    fn turn_started(&mut self, at_ms: i64, scope: Scope, id: NativeId, origin: TurnOrigin) {
        self.stream(scope.clone()).begin_turn();
        if scope == Scope::Foreground {
            if let TurnOrigin::User { message } = &origin {
                self.main.delivered(message, Delivery::Accepted);
            }
            self.status.turn = Some(Turn { id, origin, started_ms: at_ms, interrupting: false });
            self.status_dirty = true;
        }
    }

    fn turn_ended(&mut self, at_ms: i64, scope: Scope, turn: &NativeId, outcome: TurnOutcome) {
        let left_running = match outcome {
            TurnOutcome::Interrupted => OperationStatus::Cancelled,
            _ => OperationStatus::Unknown,
        };
        let foreground = scope == Scope::Foreground;
        if foreground && self.status.turn.as_ref().is_some_and(|current| current.id != *turn) {
            return;
        }
        let stream = self.stream(scope);
        stream.settle(left_running, None);
        if let TurnOutcome::Failed { message } = outcome {
            stream.notice(at_ms, Severity::Error, message, None);
        }
        if foreground {
            self.status.turn = None;
            self.status.approvals.retain(|pending| pending.worker.is_some());
            self.status.finished_turns += 1;
            self.status_dirty = true;
        }
    }

    fn approval_requested(&mut self, at_ms: i64, scope: Scope, request: ApprovalRequest) {
        if self.status.approvals.iter().any(|pending| pending.request.id == request.id) {
            return;
        }
        let worker = match scope {
            Scope::Foreground => None,
            Scope::Worker(worker) => Some(worker),
        };
        let block = BlockId(self.main.len() as u32);
        self.main.approval(at_ms, request.clone(), worker.clone());
        self.status.approvals.push(PendingApproval { request, worker, block, answered: false });
        self.status_dirty = true;
    }

    fn disconnected(&mut self, at_ms: i64, reason: DisconnectReason, detail: String, resumable: bool) {
        for stream in self.streams.values_mut().chain([&mut self.main]) {
            stream.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
        }
        self.workers_dirty |= self.workers.lose(at_ms, |_| false);
        let quiet = reason == DisconnectReason::Requested;
        self.status.link = if quiet { Link::Idle } else { Link::Lost { reason, detail, resumable } };
        self.status.connection = None;
        self.status.turn = None;
        self.status.approvals.clear();
        self.status.queued = 0;
        self.status_dirty = true;
    }

    pub fn has_changes(&self) -> bool {
        self.workers_dirty || self.status_dirty || self.main.is_dirty() || self.streams.values().any(Transcript::is_dirty)
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        let streams = self.streams.iter_mut().map(|(worker, stream)| (Scope::Worker(worker.clone()), stream));
        for (scope, stream) in streams.chain([(Scope::Foreground, &mut self.main)]) {
            changes.extend(stream.take_patches().into_iter().map(|patch| Change::Block { stream: scope.clone(), patch }));
            stream.evict(LIVE_BLOCKS);
        }
        if std::mem::take(&mut self.workers_dirty) {
            changes.push(Change::Workers(self.workers.clone()));
        }
        if std::mem::take(&mut self.status_dirty) {
            changes.push(Change::Status(Box::new(self.status.clone())));
        }
        changes
    }
}

fn transcribe(stream: &mut Transcript, at_ms: i64, event: AgentEvent) {
    match event {
        AgentEvent::UserMessage { key, text, steering } => stream.user_message(at_ms, key, text, Vec::new(), steering, Delivery::Accepted),
        AgentEvent::TextDelta { key, text } => stream.text_delta(at_ms, &key, &text),
        AgentEvent::TextFinished { key, text } => stream.text_finished(at_ms, &key, &text),
        AgentEvent::ReasoningSummary { key, text } => stream.reasoning(at_ms, &key, text),
        AgentEvent::OperationStarted { key, operation } | AgentEvent::OperationUpdated { key, operation } => stream.operation_started(at_ms, &key, operation),
        AgentEvent::OperationOutput { key, chunk } => stream.operation_output(&key, &chunk),
        AgentEvent::OperationFinished { key, result } => stream.operation_finished(at_ms, &key, result),
        AgentEvent::Plan { key, steps } => stream.plan(at_ms, key, steps),
        AgentEvent::PlanProposed { key, text } => stream.plan_proposed(at_ms, key, text),
        AgentEvent::Image { key, image, alt } => stream.image(at_ms, key, image, alt),
        AgentEvent::Notice { severity, text, detail } => stream.notice(at_ms, severity, text, detail),
        AgentEvent::HistoryBoundary { compacted } => stream.boundary(at_ms, compacted),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
