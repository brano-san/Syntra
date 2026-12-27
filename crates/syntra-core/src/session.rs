use crate::command::{Attachment, ProviderSettings};
use crate::event::*;
use crate::git::{AgentEdit, EditDecision, GitStats, MAX_PATCH_BYTES, MAX_PATCHES};
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use crate::phrase;
use crate::transcript::{BlockId, Delivery, Patch, Transcript};
use crate::workers::Workers;
use hashbrown::{HashMap, HashSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    pub link: Link,
    pub connection: Option<ConnectionId>,
    pub ready: Option<SessionReady>,
    pub applied: Option<ProviderSettings>,
    pub effective_model: Option<String>,
    pub turn: Option<Turn>,
    pub last_outcome: Option<TurnOutcome>,
    pub last_finished_turn: Option<NativeId>,
    pub approvals: Vec<PendingApproval>,
    pub context: Option<ContextUsage>,
    pub turn_files: Option<Arc<TurnFiles>>,
    pub finished_turns: u32,
    pub worker_history: HashMap<NativeId, (u32, WorkerHistory)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnFiles {
    pub files: BTreeMap<Arc<str>, BlockId>,
    pub review: BTreeMap<Arc<str>, Option<EditDecision>>,
    pub partial: bool,
    bytes: usize,
}

#[derive(Default, Debug)]
struct Edits {
    base: Option<Arc<GitStats>>,
    patches: BTreeMap<Arc<str>, Option<Vec<Arc<str>>>>,
    bytes: usize,
}

impl Edits {
    fn record(&mut self, files: &mut TurnFiles, changes: &[FileChange], cwd: Option<&str>) {
        if self.base.is_none() || files.partial {
            files.review.clear();
            return;
        }
        for change in changes {
            let Some((path, _)) = files.files.get_key_value(change.moved_to.as_deref().unwrap_or(&change.path)) else { continue };
            if change.moved_to.is_some() {
                files.review.remove(change.path.as_str());
                self.patches.remove(change.path.as_str());
            }
            let entry = self.patches.entry(path.clone()).or_insert_with(|| Some(Vec::new()));
            let Some(patches) = entry.as_mut() else { continue };
            let allow = change.kind == ChangeKind::Modify && change.moved_to.is_none() && cwd.is_none_or(|dir| self.base.as_ref().is_some_and(|base| dir == base.worktree));
            let patch = change.diff.as_ref().filter(|s| allow && !s.is_empty() && s.len() + self.bytes <= MAX_PATCH_BYTES && patches.len() < MAX_PATCHES);
            if let Some(patch) = patch {
                self.bytes += patch.len();
                patches.push(patch.clone());
                files.review.insert(path.clone(), None);
            } else {
                *entry = None;
                files.review.remove(path);
            }
        }
    }
}

impl TurnFiles {
    fn record(&mut self, changes: &[FileChange], block: BlockId) {
        const LIMIT: usize = 128;
        self.partial |= changes.is_empty() || changes.len() > LIMIT;
        for change in changes.iter().take(LIMIT) {
            let path = change.moved_to.as_deref().unwrap_or(&change.path);
            if path.len() > 4096 || path.trim().is_empty() || path.contains(char::is_control) || change.path.trim().is_empty() {
                self.partial = true;
                continue;
            }
            if change.moved_to.is_some() && self.files.remove(change.path.as_str()).is_some() {
                self.bytes -= change.path.len();
            }
            if let Some(previous) = self.files.get_mut(path) {
                *previous = block;
            } else if self.files.len() < LIMIT && self.bytes + path.len() <= 32 << 10 {
                self.bytes += path.len();
                self.files.insert(Arc::from(path), block);
            } else {
                self.partial = true;
            }
        }
    }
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
    pub fn turn_id(&self) -> Option<&NativeId> {
        self.turn.as_ref().map(|t| &t.id).or(self.last_finished_turn.as_ref())
    }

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnRecord {
    pub turn: NativeId,
    pub source: Option<NativeId>,
    pub first: u32,
    pub end: u32,
    pub completed: bool,
    #[serde(default)]
    pub usage: Option<TurnUsage>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Turn(TurnRecord),
    Block { stream: Scope, patch: Patch },
    Workers(Workers),
    Status(Box<SessionStatus>),
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub session: SessionId,
    pub from: u64,
    pub through: u64,
    pub changes: Arc<Vec<Change>>,
}

impl Batch {
    pub fn weight(&self) -> usize {
        self.changes
            .iter()
            .map(|change| match change {
                Change::Block { patch, .. } => patch.weight(),
                Change::Workers(_) | Change::Turn(_) => size_of::<Change>(),
                Change::Status(s) => size_of::<SessionStatus>() + s.turn_files.as_ref().map_or(0, |files| files.bytes + (files.files.len() + files.review.len()) * 64),
            })
            .sum()
    }
}

const LIVE_BLOCKS: usize = 16;
const LIVE_BYTES: usize = 512 << 10;

#[derive(Debug, Default)]
struct Stream {
    transcript: Transcript,
    turn: Option<NativeId>,
}

impl Stream {
    fn at(next: u32) -> Self {
        Self { transcript: Transcript::resume(BlockId(next)), turn: None }
    }

    fn end(&mut self, turn: &NativeId, left_running: OperationStatus) -> bool {
        if self.turn.as_ref() != Some(turn) {
            return false;
        }
        self.turn = None;
        self.transcript.settle(left_running, None);
        self.transcript.begin_turn();
        true
    }
}

#[derive(Debug)]
pub struct SessionState {
    id: SessionId,
    main: Stream,
    streams: HashMap<NativeId, Stream>,
    workers: Workers,
    status: SessionStatus,
    first_turn_block: usize,
    turn_start: u32,
    recorded_end: u32,
    finished: Vec<TurnRecord>,
    usage: Option<TurnUsage>,
    edits: Edits,
    closed_approvals: HashSet<ApprovalId>,
    unwritten_replies: HashSet<ApprovalId>,
    flushed: u64,
    revision: u64,
    workers_dirty: bool,
    status_dirty: bool,
}

#[derive(Debug, Default)]
pub struct Resume {
    pub through: u64,
    pub next_block: u32,
    pub streams: Vec<(NativeId, u32)>,
    pub workers: Workers,
}

impl SessionState {
    pub fn new(id: SessionId, resume: Resume) -> Self {
        Self {
            id,
            main: Stream::at(resume.next_block),
            streams: resume.streams.into_iter().map(|(worker, next)| (worker, Stream::at(next))).collect(),
            workers: resume.workers,
            status: SessionStatus::default(),
            first_turn_block: 0,
            turn_start: 0,
            recorded_end: resume.next_block,
            finished: vec![],
            usage: None,
            edits: Edits::default(),
            closed_approvals: HashSet::new(),
            unwritten_replies: HashSet::new(),
            flushed: resume.through,
            revision: resume.through,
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

    pub fn capture_git(&mut self, git: Arc<GitStats>) {
        if self.status.turn.is_some() && self.status.turn_files.is_none() && self.edits.base.is_none() && !git.partial && git.changed as usize == git.files.len() && git.baseline.as_ref().is_some_and(|id| matches!(id.len(), 40 | 64)) {
            self.edits.base = Some(git);
        }
    }

    pub fn agent_edit(&self, connection: ConnectionId, turn: &NativeId, path: &str) -> Option<AgentEdit> {
        let st = &self.status;
        if st.connection != Some(connection) || st.turn.is_some() || st.last_finished_turn.as_ref() != Some(turn) || st.last_outcome != Some(TurnOutcome::Completed) || st.turn_files.as_ref()?.review.get(path) != Some(&None) {
            return None;
        }
        let base = self.edits.base.as_ref()?;
        let other_paths = st.turn_files.as_ref()?.files.keys().filter(|other| other.as_ref() != path).cloned().collect();
        Some(AgentEdit { head: base.baseline.clone()?, worktree: base.worktree.clone(), dirty: base.files.iter().map(|file| file.path.clone()).collect(), path: path.into(), other_paths, patches: self.edits.patches.get(path)?.clone()? })
    }

    pub fn reviewed(&mut self, connection: ConnectionId, turn: &NativeId, path: &str, decision: EditDecision) {
        if self.status.connection == Some(connection) && self.status.last_finished_turn.as_ref() == Some(turn) {
            if let Some(entry) = self.status.turn_files.as_mut().and_then(|files| Arc::make_mut(files).review.get_mut(path)).filter(|entry| entry.is_none()) {
                *entry = Some(decision);
                self.edits.patches.remove(path);
                self.changed_status();
            }
        }
    }

    pub fn workers(&self) -> &Workers {
        &self.workers
    }

    pub fn transcript(&self) -> &Transcript {
        &self.main.transcript
    }

    pub fn stream(&self, worker: &NativeId) -> Option<&Transcript> {
        self.streams.get(worker).map(|stream| &stream.transcript)
    }

    pub fn during(&self, scope: &Scope, turn: &NativeId) -> bool {
        let stream = match scope {
            Scope::Foreground => Some(&self.main),
            Scope::Worker(id) => self.streams.get(id),
        };
        stream.and_then(|s| s.turn.as_ref()) == Some(turn)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn spooled_bytes(&self) -> usize {
        self.main.transcript.spooled_bytes() + self.streams.values().map(|stream| stream.transcript.spooled_bytes()).sum::<usize>()
    }

    fn changed_status(&mut self) {
        self.revision += 1;
        self.status_dirty = true;
    }

    pub fn connecting(&mut self, connection: ConnectionId) {
        self.status.link = Link::Connecting;
        self.status.worker_history.clear();
        self.status.connection = Some(connection);
        self.status.last_finished_turn = None;
        self.status.turn_files = None;
        self.edits = Edits::default();
        self.status.applied = None;
        self.status.effective_model = None;
        self.status.context = None;
        self.closed_approvals.clear();
        self.unwritten_replies.clear();
        self.changed_status();
    }

    pub fn queue_message(&mut self, at_ms: i64, key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool) -> u64 {
        self.revision += 1;
        self.main.transcript.user_message(at_ms, key, text, attachments, steering, Delivery::Queued);
        self.revision
    }

    pub fn interrupting(&mut self, turn: &NativeId) -> bool {
        let Some(current) = self.status.turn.as_mut().filter(|current| current.id == *turn) else { return false };
        current.interrupting = true;
        self.changed_status();
        true
    }

    pub fn answered(&mut self, id: ApprovalId) -> bool {
        self.mark_answered(id, true)
    }

    fn mark_answered(&mut self, id: ApprovalId, answered: bool) -> bool {
        let Some(pending) = self.status.approvals.iter_mut().find(|pending| pending.request.id == id && pending.answered != answered) else { return false };
        pending.answered = answered;
        self.changed_status();
        true
    }

    pub fn apply(&mut self, envelope: SessionEvent) -> bool {
        if envelope.session != self.id || self.status.connection != Some(envelope.connection) {
            return false;
        }
        self.revision += 1;
        let SessionEvent { at_ms, scope, event, .. } = envelope;
        let foreground = scope == Scope::Foreground;
        match event {
            AgentEvent::Ready(ready) if foreground => {
                self.status.effective_model = None;
                self.status.context = None;
                self.status.link = Link::Ready;
                self.status.applied = Some(ready.settings.clone());
                self.status.ready = Some(ready);
                self.status_dirty = true;
            }
            AgentEvent::EffectiveModel(id) => {
                if foreground && self.status.effective_model.as_ref() != Some(&id) {
                    self.status.context = None;
                    self.status.effective_model = Some(id);
                    self.status_dirty = true;
                }
            }
            AgentEvent::SettingsApplied(settings) if foreground => {
                if self.status.applied.as_ref().is_none_or(|current| current.model != settings.model) {
                    self.status.effective_model = None;
                    self.status.context = None;
                }
                self.status_dirty |= self.status.applied.as_ref() != Some(&settings);
                self.status.applied = Some(settings);
            }
            AgentEvent::ContextUnavailable => {
                if foreground {
                    self.status_dirty |= self.status.context.take().is_some();
                }
            }
            AgentEvent::Context(context) if foreground => {
                self.status_dirty |= self.status.context != Some(context);
                self.status.context = Some(context);
            }
            AgentEvent::Disconnected { reason, detail, resumable } if foreground => self.disconnected(at_ms, reason, detail, resumable),
            AgentEvent::Ready(_) | AgentEvent::SettingsApplied(_) | AgentEvent::Context(_) | AgentEvent::Disconnected { .. } | AgentEvent::ModelsListed { .. } | AgentEvent::CommandResult { .. } | AgentEvent::CommandsListed { .. } | AgentEvent::Quota(_) => {}
            AgentEvent::OperationFinished { key, result } if foreground && self.main.turn.is_some() && result.status == OperationStatus::Succeeded && !key.as_str().is_empty() => {
                if let Some((block, cwd)) = self.main.transcript.active_edit(&key).filter(|(id, _)| id.0 as usize >= self.first_turn_block) {
                    let files = self.status.turn_files.get_or_insert_with(Arc::default);
                    let files = Arc::make_mut(files);
                    files.record(&result.changes, block);
                    self.edits.record(files, &result.changes, cwd);
                    self.status_dirty = true;
                }
                self.main.transcript.operation_finished(at_ms, &key, result);
            }
            AgentEvent::TurnUsage { turn, usage } => {
                if foreground && self.main.turn.as_ref() == Some(&turn) {
                    self.usage = Some(usage);
                }
            }
            AgentEvent::TurnStarted { turn, origin } => self.turn_started(at_ms, scope, turn, origin),
            AgentEvent::TurnEnded { turn, outcome } => self.turn_ended(at_ms, scope, &turn, outcome),
            AgentEvent::ApprovalRequested(request) => self.approval_requested(at_ms, scope, request),
            AgentEvent::ApprovalResolved { id, resolution } => self.close_approval(id, resolution),
            AgentEvent::ApprovalReplyFailed { id, retryable: true } => {
                self.mark_answered(id, false);
            }
            AgentEvent::ApprovalReplyFailed { id, .. } => self.close_approval(id, ApprovalResolution::Withdrawn),
            AgentEvent::WorkerHistory { run, state } => {
                if let Scope::Worker(id) = scope {
                    if self.workers.get(&id).is_some_and(|worker| worker.run == run) {
                        if self.status.worker_history.len() >= 128 && !self.status.worker_history.contains_key(&id) {
                            if let Some(old) = self.status.worker_history.keys().next().cloned() {
                                self.status.worker_history.remove(&old);
                            }
                        }
                        self.status_dirty |= self.status.worker_history.insert(id, (run, state)) != Some((run, state));
                    }
                }
            }
            AgentEvent::WorkerUpserted(worker) => {
                let id = worker.id.clone();
                let before = self.workers.get(&id).map(worker_state);
                let named = self.workers.get(&id).is_some_and(|old| old.title != worker.title && !worker.title.is_empty() && worker.title != id.as_str());
                if self.workers.upsert(worker) {
                    self.workers_dirty = true;
                    if let Some(worker) = self.workers.get(&id).filter(|w| w.kind == WorkerKind::Agent && (named || Some(worker_state(w)) != before)).cloned() {
                        if named {
                            let parent = worker.parent.clone().map_or(Scope::Foreground, Scope::Worker);
                            self.stream_mut(parent).transcript.name_agent(&worker);
                        }
                        if Some(worker_state(&worker)) != before {
                            self.record_agent(at_ms, worker);
                        }
                    }
                }
            }
            AgentEvent::WorkersRunning { kind, workers } => {
                self.reconcile_workers(at_ms, |current| current.reconcile(kind, workers, at_ms));
            }
            AgentEvent::MessageSent { key } => self.main.transcript.delivered(&key, Delivery::Sent),
            AgentEvent::MessageAccepted { key } => self.main.transcript.delivered(&key, Delivery::Accepted),
            AgentEvent::CommandRejected { message, detail, .. } => {
                if let Some(message) = message {
                    self.main.transcript.delivered(&message, Delivery::Rejected);
                }
                if let Some(detail) = detail {
                    self.main.transcript.notice(at_ms, Severity::Warning, detail, None);
                }
            }
            event => {
                if foreground && matches!(event, AgentEvent::HistoryBoundary { compacted: true, .. }) {
                    self.status_dirty |= self.status.context.take().is_some();
                }
                transcribe(&mut self.stream_mut(scope).transcript, at_ms, event);
            }
        }
        true
    }

    fn record_agent(&mut self, at_ms: i64, worker: Worker) {
        let scope = worker.parent.clone().map_or(Scope::Foreground, Scope::Worker);
        self.stream_mut(scope).transcript.agent_activity(at_ms, &worker);
    }

    fn reconcile_workers(&mut self, at_ms: i64, update: impl FnOnce(&mut Workers) -> bool) {
        let before: HashMap<_, _> = self.workers.all().iter().filter(|w| w.kind == WorkerKind::Agent).map(|w| (w.id.clone(), worker_state(w))).collect();
        if update(&mut self.workers) {
            self.workers_dirty = true;
            let changed: Vec<_> = self.workers.all().iter().filter(|w| w.kind == WorkerKind::Agent && before.get(&w.id) != Some(&worker_state(w))).cloned().collect();
            for worker in changed {
                self.record_agent(at_ms, worker);
            }
        }
    }

    fn stream_mut(&mut self, scope: Scope) -> &mut Stream {
        match scope {
            Scope::Foreground => &mut self.main,
            Scope::Worker(worker) => self.streams.entry(worker).or_default(),
        }
    }

    fn turn_started(&mut self, at_ms: i64, scope: Scope, id: NativeId, origin: TurnOrigin) {
        let foreground = scope == Scope::Foreground;
        if let Some(previous) = self.stream_mut(scope.clone()).turn.clone() {
            if previous == id {
                return;
            }
            self.turn_ended(at_ms, scope.clone(), &previous, TurnOutcome::Unknown);
        }
        let stream = self.stream_mut(scope);
        stream.turn = Some(id.clone());
        stream.transcript.begin_turn();
        if foreground {
            if let TurnOrigin::User { message } = &origin {
                self.main.transcript.delivered(message, Delivery::Accepted);
            }
            self.usage = None;
            self.first_turn_block = self.main.transcript.len();
            self.turn_start = match &origin {
                TurnOrigin::User { message } => self.main.transcript.message_id(message).map(|id| id.0),
                TurnOrigin::Unknown => self.main.transcript.live().last().filter(|b| matches!(b.body, crate::transcript::Body::User { steering: false, delivery: Delivery::Queued | Delivery::Sent | Delivery::Accepted, .. })).map(|b| b.id.0),
                _ => None,
            }
            .unwrap_or(self.first_turn_block as u32)
            .max(self.recorded_end);
            self.status.turn_files = None;
            self.edits = Edits::default();
            self.status.turn = Some(Turn { id, origin, started_ms: at_ms, interrupting: false });
            self.status.last_finished_turn = None;
            self.status_dirty = true;
        }
    }

    fn turn_ended(&mut self, at_ms: i64, scope: Scope, turn: &NativeId, outcome: TurnOutcome) {
        let left_running = match outcome {
            TurnOutcome::Interrupted => OperationStatus::Cancelled,
            _ => OperationStatus::Unknown,
        };
        let (owner, stream) = match scope {
            Scope::Foreground => (None, &mut self.main),
            Scope::Worker(worker) => {
                let Some(stream) = self.streams.get_mut(&worker) else { return };
                (Some(worker), stream)
            }
        };
        if !stream.end(turn, left_running) {
            return;
        }
        if let TurnOutcome::Failed { message } = &outcome {
            stream.transcript.notice(at_ms, Severity::Error, message.clone(), None);
        }
        if outcome == TurnOutcome::Interrupted {
            stream.transcript.notice(at_ms, Severity::Info, phrase!("Stopped", "Остановлено").into(), None);
        }
        let withdrawn: Vec<ApprovalId> = self.status.approvals.iter().filter(|pending| pending.worker == owner).map(|pending| pending.request.id).collect();
        for id in withdrawn {
            self.close_approval(id, ApprovalResolution::Withdrawn);
        }
        if owner.is_none() {
            let end = self.main.transcript.len() as u32;
            if end > self.turn_start {
                self.recorded_end = end;
                self.finished.push(TurnRecord { usage: self.usage.take(), turn: turn.clone(), source: self.status.ready.as_ref().map(|r| r.external_id.clone()), first: self.turn_start, end, completed: outcome == TurnOutcome::Completed });
            }
            self.status.turn = None;
            self.status.last_finished_turn = Some(turn.clone());
            self.status.last_outcome = Some(outcome);
            self.status.finished_turns += 1;
            self.status_dirty = true;
        }
    }

    fn approval_requested(&mut self, at_ms: i64, scope: Scope, request: ApprovalRequest) {
        if Some(request.id.connection) != self.status.connection || self.closed_approvals.contains(&request.id) {
            return;
        }
        let worker = match scope {
            Scope::Foreground => None,
            Scope::Worker(worker) => Some(worker),
        };
        let Some(block) = self.main.transcript.approval(at_ms, request.clone(), worker.clone()) else { return };
        self.status.approvals.push(PendingApproval { request, worker, block, answered: false });
        self.status_dirty = true;
    }

    fn close_approval(&mut self, id: ApprovalId, resolution: ApprovalResolution) {
        if self.closed_approvals.contains(&id) {
            return;
        }
        if resolution != ApprovalResolution::Withdrawn && self.status.approvals.iter().any(|p| p.request.id == id && p.answered) {
            self.unwritten_replies.insert(id);
        }
        self.main.transcript.approval_resolved(id, resolution);
        self.status.approvals.retain(|pending| pending.request.id != id);
        self.closed_approvals.insert(id);
        self.status_dirty = true;
    }

    pub fn approval_written(&mut self, id: ApprovalId) {
        self.unwritten_replies.remove(&id);
    }

    pub fn approval_withdrawn(&mut self, id: ApprovalId) {
        if self.unwritten_replies.remove(&id) {
            self.revision += 1;
            self.main.transcript.approval_resolved(id, ApprovalResolution::Withdrawn);
        }
    }

    fn unconfirmed_reply(&mut self, at_ms: i64) {
        self.revision += 1;
        self.main.transcript.notice(at_ms, Severity::Warning, phrase!("Reply accepted on this PC. Execution was not confirmed.", "Ответ принят на ПК. Исполнение не подтверждено.").into(), None);
    }

    pub fn import_record(&mut self, at_ms: i64, record: crate::history::Record) {
        use crate::history::Record;
        self.revision += 1;
        let t = &mut self.main.transcript;
        match record {
            Record::User { key, text, attachments } => t.user_message(at_ms, key, text, attachments, false, Delivery::Accepted),
            Record::Assistant { key, text } => t.text_finished(at_ms, &key, &text),
            Record::Tool { key, operation } => t.operation_started(at_ms, &key, operation),
            Record::Result { key, result } => t.operation_finished(at_ms, &key, result),
            Record::Notice(text) => t.notice(at_ms, Severity::Info, text, None),
        }
    }

    pub fn finish_import(&mut self) {
        self.main.transcript.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
        self.main.transcript.close();
    }

    pub fn note(&mut self, at_ms: i64, text: &str) {
        self.revision += 1;
        self.main.transcript.notice(at_ms, Severity::Info, text.into(), None);
    }

    fn disconnected(&mut self, at_ms: i64, reason: DisconnectReason, detail: String, resumable: bool) {
        for stream in self.streams.values_mut().chain([&mut self.main]) {
            stream.turn = None;
            stream.transcript.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
            stream.transcript.begin_turn();
            stream.transcript.close();
        }
        if self.status.turn.is_some() {
            self.note(at_ms, phrase!("Interrupted: the connection was lost", "Прервано: связь потеряна"));
        }
        if !self.unwritten_replies.is_empty() {
            self.unwritten_replies.clear();
            self.unconfirmed_reply(at_ms);
        }
        self.reconcile_workers(at_ms, |current| current.lose(at_ms, |_| true));
        let quiet = reason == DisconnectReason::Requested;
        self.status.link = if quiet { Link::Idle } else { Link::Lost { reason, detail, resumable } };
        self.status.connection = None;
        self.status.last_finished_turn = None;
        self.status.turn_files = None;
        self.edits = Edits::default();
        if self.status.turn.take().is_some() {
            self.status.last_outcome = Some(TurnOutcome::Unknown);
        }
        self.status.approvals.clear();
        self.status_dirty = true;
    }

    pub fn has_changes(&self) -> bool {
        self.workers_dirty || self.status_dirty || self.main.transcript.is_dirty() || self.streams.values().any(|stream| stream.transcript.is_dirty())
    }

    pub fn take_batch(&mut self) -> Option<Batch> {
        if !self.has_changes() {
            return None;
        }
        let mut changes = Vec::new();
        let streams = self.streams.iter_mut().map(|(worker, stream)| (Scope::Worker(worker.clone()), stream));
        for (scope, stream) in streams.chain([(Scope::Foreground, &mut self.main)]) {
            changes.extend(stream.transcript.take_patches().into_iter().map(|patch| Change::Block { stream: scope.clone(), patch }));
            stream.transcript.evict(LIVE_BLOCKS, LIVE_BYTES);
        }
        changes.extend(self.finished.drain(..).map(Change::Turn));
        if std::mem::take(&mut self.workers_dirty) {
            changes.push(Change::Workers(self.workers.clone()));
        }
        if std::mem::take(&mut self.status_dirty) {
            changes.push(Change::Status(Box::new(self.status.clone())));
        }
        let from = std::mem::replace(&mut self.flushed, self.revision);
        Some(Batch { session: self.id, from, through: self.revision, changes: Arc::new(changes) })
    }
}

fn worker_state(worker: &Worker) -> (WorkerKind, u32, WorkerStatus) {
    (worker.kind, worker.run, worker.status)
}

fn transcribe(stream: &mut Transcript, at_ms: i64, event: AgentEvent) {
    match event {
        AgentEvent::UserMessage { key, text, steering } => stream.user_message(at_ms, key, text, Vec::new(), steering, Delivery::Accepted),
        AgentEvent::TextDelta { key, text } => stream.text_delta(at_ms, &key, &text),
        AgentEvent::TextFinished { key, text } => stream.text_finished(at_ms, &key, &text),
        AgentEvent::TextClosed { key } => stream.text_closed(&key),
        AgentEvent::ReasoningSummary { key, text } => stream.reasoning(at_ms, &key, text),
        AgentEvent::OperationStarted { key, operation } | AgentEvent::OperationUpdated { key, operation } => stream.operation_started(at_ms, &key, operation),
        AgentEvent::OperationOutput { key, chunk } => stream.operation_output(&key, &chunk),
        AgentEvent::OperationFinished { key, result } => stream.operation_finished(at_ms, &key, result),
        AgentEvent::Plan { key, steps } => stream.plan(at_ms, key, steps),
        AgentEvent::PlanProposed { key, text } => stream.plan_proposed(at_ms, key, text),
        AgentEvent::ImageViewed { key, image, alt, operation } => stream.viewed(at_ms, key, image, alt, operation),
        AgentEvent::Image { key, image, alt } => stream.image(at_ms, key, image, alt),
        AgentEvent::Notice { severity, text, detail } => stream.notice(at_ms, severity, text, detail),
        AgentEvent::HistoryBoundary { compacted, automatic } => stream.boundary(at_ms, compacted, automatic),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
