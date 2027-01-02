use crate::command::{Attachment, ProviderSettings};
use crate::event::*;
use crate::failure::FailureKind;
use crate::git::{AgentEdit, EditDecision, GitCoverage, GitStats, TurnGit, MAX_PATCH_BYTES, MAX_PATCHES};
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use crate::phrase;
use crate::transcript::{Block, BlockId, Delivery, Patch, Transcript};
use crate::workers::Workers;
use hashbrown::{HashMap, HashSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QwenCursor {
    pub generation: String,
    pub workspace: String,
    pub external: NativeId,
    pub epoch: Option<String>,
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    pub qwen_cursor: Option<Arc<QwenCursor>>,
    pub qwen_workspace: Option<Arc<crate::records::QwenInventory>>,
    pub link: Link,
    pub connection: Option<ConnectionId>,
    pub ready: Option<SessionReady>,
    pub applied: Option<ProviderSettings>,
    pub opencode_models: Option<Arc<[ModelInfo]>>,
    pub opencode_agents: Arc<[String]>,
    pub acp_mode: Option<String>,
    pub acp_modes: Vec<crate::command::PermissionMode>,
    pub effective_model: Option<String>,
    pub turn: Option<Turn>,
    pub interrupt_rejections: u64,
    pub wakeup_ms: Option<i64>,
    pub last_outcome: Option<TurnOutcome>,
    pub failure: Option<FailureKind>,
    pub last_finished_turn: Option<NativeId>,
    pub approvals: Vec<PendingApproval>,
    pub async_questions: Option<(BlockId, Arc<[Question]>)>,
    pub reply_question: Option<BlockId>,
    pub compacting: bool,
    pub stop_unconfirmed: bool,
    pub context: Option<ContextUsage>,
    pub auto_compact: Option<(u64, Option<u64>)>,
    pub terminal_commands: Arc<[String]>,
    pub measured_model: Option<String>,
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
    start: Option<TurnGit>,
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
    pub failures: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    Quiet,
    Running,
    NeedsAnswer,
}

impl SessionStatus {
    pub fn question_block(&self) -> Option<BlockId> {
        self.async_questions.as_ref().map(|(id, _)| *id).or(self.reply_question)
    }

    pub fn activity_with(&self, workers: &Workers) -> Activity {
        match self.activity() {
            Activity::Quiet if workers.has_running_agents() => Activity::Running,
            state => state,
        }
    }

    pub fn turn_id(&self) -> Option<&NativeId> {
        self.turn.as_ref().map(|t| &t.id).or(self.last_finished_turn.as_ref())
    }

    pub fn activity(&self) -> Activity {
        if self.approvals.iter().any(|pending| !pending.answered) {
            Activity::NeedsAnswer
        } else if self.turn.is_some() || self.compacting {
            Activity::Running
        } else {
            Activity::Quiet
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<TurnGit>,
    pub turn: NativeId,
    pub source: Option<NativeId>,
    pub first: u32,
    pub end: u32,
    pub completed: bool,
    #[serde(default)]
    pub usage: Option<TurnUsage>,
    #[serde(default)]
    pub summary: Option<Arc<crate::transcript::TurnSummary>>,
    #[serde(default)]
    pub interrupted: bool,
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    pub user_prompt: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum QuestionChange {
    Asked { block: BlockId, key: NativeId, request: Option<ApprovalId>, items: Arc<[Question]>, form: bool },
    Confirmed(ApprovalId),
    Failed(ApprovalId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Question(QuestionChange),
    Turn(TurnRecord),
    TurnUsage { end: u32, usage: TurnUsage },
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
                Change::Question(QuestionChange::Asked { items, .. }) => items.iter().map(|q| q.text.len() + q.header.len() + q.id.len() + q.choices.iter().map(|o| o.label.len() + o.description.len()).sum::<usize>()).sum(),
                Change::Question(_) | Change::TurnUsage { .. } => size_of::<Change>(),
                Change::Workers(_) => size_of::<Change>(),
                Change::Turn(turn) => size_of::<Change>() + turn.summary.as_ref().map_or(0, |summary| summary.weight()) + turn.git.as_ref().map_or(0, |git| git.head.capacity() + git.worktree.capacity()),
                Change::Status(s) => size_of::<SessionStatus>() + s.turn_files.as_ref().map_or(0, |files| files.bytes + (files.files.len() + files.review.len()) * 64),
            })
            .sum()
    }
}

const UNMETERED: usize = 16;
const LIVE_BLOCKS: usize = 16;
const LIVE_BYTES: usize = 512 << 10;
const UNFINISHED_BYTES: usize = 8 << 20;

#[derive(Debug, Default)]
struct Stream {
    transcript: Transcript,
    turn: Option<NativeId>,
    closed: std::collections::VecDeque<NativeId>,
    errors: Vec<BlockId>,
    run: Option<u32>,
    written: u64,
}

impl Stream {
    fn at(next: u32) -> Self {
        Self { transcript: Transcript::resume(BlockId(next)), ..Self::default() }
    }

    fn end(&mut self, turn: &NativeId, left_running: OperationStatus) -> bool {
        if self.turn.as_ref() != Some(turn) {
            return false;
        }
        self.turn = None;
        if self.closed.len() == 64 {
            self.closed.pop_front();
        }
        self.closed.push_back(turn.clone());
        self.transcript.settle(left_running, None);
        self.transcript.close_turn();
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
    deferred_prompt: Option<NativeId>,
    recorded_end: u32,
    questions: Vec<QuestionChange>,
    finished: Vec<TurnRecord>,
    unmetered: std::collections::VecDeque<(NativeId, u32, u32)>,
    metered: Vec<(u32, TurnUsage)>,
    usage: Option<TurnUsage>,
    turn_settings: Option<ProviderSettings>,
    reported_model: Option<String>,
    multiple_models: bool,
    edits: Edits,
    closed_approvals: HashSet<ApprovalId>,
    unwritten_replies: HashSet<ApprovalId>,
    input_receipts: HashMap<ApprovalId, bool>,
    flushed: u64,
    revision: u64,
    workers_dirty: bool,
    status_dirty: bool,
}

#[derive(Debug, Default)]
pub struct Resume {
    pub through: u64,
    pub last_outcome: Option<TurnOutcome>,
    pub failure: Option<FailureKind>,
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
            status: SessionStatus { failure: resume.failure, last_outcome: resume.last_outcome, ..SessionStatus::default() },
            first_turn_block: 0,
            turn_start: 0,
            deferred_prompt: None,
            recorded_end: resume.next_block,
            questions: Vec::new(),
            finished: vec![],
            unmetered: std::collections::VecDeque::new(),
            metered: Vec::new(),
            usage: None,
            turn_settings: None,
            reported_model: None,
            multiple_models: false,
            edits: Edits::default(),
            closed_approvals: HashSet::new(),
            unwritten_replies: HashSet::new(),
            input_receipts: HashMap::new(),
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
        if self.status.turn.is_none() || self.status.turn_files.is_some() || self.edits.base.is_some() {
            return;
        }
        if git.coverage != GitCoverage::IncompleteList && git.changed as usize == git.files.len() && git.baseline.as_ref().is_some_and(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())) {
            self.edits.base = Some(git);
        }
    }

    pub fn remember_turn_git(&mut self, git: &GitStats) {
        if self.status.turn.is_none() || self.status.turn_files.is_some() || self.edits.start.is_some() {
            return;
        }
        let Some(head) = git.baseline.as_ref().filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())) else { return };
        self.edits.start = Some(TurnGit { worktree: git.worktree.clone(), head: head.clone(), dirty: git.changed > 0 || git.coverage != GitCoverage::Complete });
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

    pub fn qwen_workspace(&mut self, connection: ConnectionId, inventory: crate::records::QwenInventory) {
        if self.status.connection == Some(connection) {
            self.status.qwen_workspace = Some(Arc::new(inventory));
            self.changed_status();
        }
    }

    pub fn qwen_checkpoint(&mut self, connection: ConnectionId, cursor: QwenCursor) {
        if self.status.connection == Some(connection) && self.status.ready.as_ref().is_some_and(|s| s.external_id == cursor.external) {
            self.status.qwen_cursor = Some(Arc::new(cursor));
            self.changed_status();
        }
    }

    fn changed_status(&mut self) {
        self.revision += 1;
        self.status_dirty = true;
    }

    pub fn index_interrupted_replies(&mut self, recovery: &crate::records::OpenCodeRecovery) {
        for reply in &recovery.replies {
            self.main.transcript.index_interrupted_reply(reply);
        }
    }

    pub fn connecting(&mut self, connection: ConnectionId) {
        self.status.qwen_cursor = None;
        self.status.qwen_workspace = None;
        for stream in self.streams.values_mut().chain([&mut self.main]) {
            stream.closed.clear();
            stream.errors.clear();
        }
        self.status.async_questions = None;
        self.status.compacting = false;
        self.status.reply_question = None;
        self.status.link = Link::Connecting;
        self.status.auto_compact = None;
        self.status.terminal_commands = Default::default();
        self.status.worker_history.clear();
        self.status.connection = Some(connection);
        self.status.last_finished_turn = None;
        self.status.turn_files = None;
        self.edits = Edits::default();
        self.status.applied = None;
        self.status.acp_mode = None;
        self.status.opencode_models = None;
        self.status.opencode_agents = Arc::default();
        self.status.acp_modes.clear();
        self.status.effective_model = None;
        self.status.context = None;
        self.closed_approvals.clear();
        self.unwritten_replies.clear();
        self.input_receipts.clear();
        self.changed_status();
    }

    pub fn queue_message(&mut self, at_ms: i64, key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool) -> u64 {
        self.revision += 1;
        self.status_dirty |= self.status.async_questions.take().is_some() | self.status.reply_question.take().is_some();
        self.main.transcript.user_message(at_ms, key, text, attachments, steering, Delivery::Queued);
        self.revision
    }

    pub fn stop_unconfirmed(&mut self, turn: &NativeId) {
        if self.status.turn.as_ref().is_some_and(|t| t.id == *turn && t.interrupting) && !self.status.stop_unconfirmed {
            self.status.stop_unconfirmed = true;
            self.changed_status();
        }
    }

    pub fn question_message(&mut self, message: &NativeId, answers: Arc<crate::records::QuestionReply>) {
        if self.id == answers.session {
            self.main.transcript.question_message(message, answers);
        }
    }

    pub fn question_reply(&mut self, id: ApprovalId, answers: &crate::command::Answers) {
        if let Some(p) = self.status.approvals.iter().find(|p| p.request.id == id && !p.answered) {
            if let Some(reply) = crate::records::QuestionReply::from_request(self.id, p.block, &p.request, answers) {
                self.main.transcript.question_reply(p.block, reply)
            }
        }
    }

    pub fn interrupting(&mut self, turn: &NativeId) -> bool {
        let Some(current) = self.status.turn.as_mut().filter(|current| current.id == *turn) else { return false };
        current.interrupting = true;
        self.status.stop_unconfirmed = false;
        self.status.compacting = false;
        self.changed_status();
        true
    }

    pub fn unconfirmed(&mut self, message: &NativeId) {
        self.revision += 1;
        self.main.transcript.delivered(message, Delivery::Unconfirmed);
    }

    pub fn wakeup(&mut self, at_ms: Option<i64>) {
        if self.status.wakeup_ms != at_ms {
            self.status.wakeup_ms = at_ms;
            self.changed_status();
        }
    }

    pub fn answered(&mut self, id: ApprovalId) -> bool {
        let Some(pending) = self.status.approvals.iter_mut().find(|pending| pending.request.id == id && !pending.answered) else { return false };
        pending.answered = true;
        self.changed_status();
        true
    }

    fn reply_failed(&mut self, id: ApprovalId) {
        if let Some(pending) = self.status.approvals.iter_mut().find(|pending| pending.request.id == id) {
            pending.answered = false;
            pending.failures = pending.failures.wrapping_add(1);
            self.changed_status();
        }
    }

    pub fn apply(&mut self, envelope: SessionEvent) -> bool {
        if envelope.session != self.id || self.status.connection != Some(envelope.connection) {
            return false;
        }
        self.revision += 1;
        let SessionEvent { at_ms, scope, event, .. } = envelope;
        let foreground = scope == Scope::Foreground;
        if foreground && matches!(event, AgentEvent::TextDelta { .. } | AgentEvent::TextFinished { .. } | AgentEvent::UserMessage { .. } | AgentEvent::Disconnected { .. }) {
            self.status_dirty |= self.status.async_questions.take().is_some() | self.status.reply_question.take().is_some();
        }
        match event {
            AgentEvent::Compacting(compacting) => {
                if foreground && self.status.turn.as_ref().is_none_or(|t| !t.interrupting) {
                    self.status_dirty |= self.status.compacting != compacting;
                    self.status.compacting = compacting;
                }
            }
            AgentEvent::AsyncQuestions { key, turn, questions } => {
                if foreground && self.main.turn.as_ref() == Some(&turn) && !questions.is_empty() {
                    if let Some(id) = self.main.transcript.message_id(&key) {
                        self.questions.push(QuestionChange::Asked { block: id, key, request: None, items: questions.clone(), form: false });
                        self.status.async_questions = Some((id, questions));
                        self.status_dirty = true;
                    }
                }
            }
            AgentEvent::Ready(ready) if foreground => {
                self.status.auto_compact = None;
                if self.status.ready.as_ref().is_none_or(|prior| prior.external_id != ready.external_id) || self.status.applied.as_ref().is_none_or(|s| s.model != ready.settings.model) {
                    self.status.effective_model = None;
                    self.status.context = None;
                }
                self.status.link = Link::Ready;
                self.status.applied = Some(ready.settings.clone());
                self.status.ready = Some(ready);
                self.status_dirty = true;
            }
            AgentEvent::ModelsListed { models } if foreground => {
                self.status.opencode_models = Some(models.into());
                self.status_dirty = true;
            }
            AgentEvent::OpenCodeAgents(agents) => {
                if foreground && self.status.opencode_agents.as_ref() != agents {
                    self.status.opencode_agents = agents.into();
                    self.status_dirty = true;
                }
            }
            AgentEvent::AcpModes(modes) => {
                if foreground && self.status.acp_modes != modes {
                    self.status.acp_modes = modes;
                    self.status_dirty = true;
                }
            }
            AgentEvent::AcpMode(mode) => {
                if foreground && self.status.acp_mode != mode {
                    self.status.acp_mode = mode;
                    self.status_dirty = true;
                }
            }
            AgentEvent::EffectiveModel(id) => {
                if foreground && self.main.turn.is_some() {
                    self.multiple_models |= self.reported_model.as_ref().is_some_and(|model| *model != id);
                    self.reported_model = Some(id.clone());
                }
                if foreground && self.status.effective_model.as_ref() != Some(&id) {
                    if self.status.effective_model.as_ref().or_else(|| self.status.applied.as_ref()?.model.as_ref()) != Some(&id) {
                        self.status.context = None;
                    }
                    self.status.effective_model = Some(id);
                    self.status.auto_compact = None;
                    self.status_dirty = true;
                }
            }
            AgentEvent::SettingsApplied(settings) if foreground => {
                if self.status.applied.as_ref().is_none_or(|current| current.model != settings.model) {
                    self.status.auto_compact = None;
                    self.status.effective_model = None;
                    self.status.context = None;
                }
                self.status_dirty |= self.status.applied.as_ref() != Some(&settings);
                self.status.applied = Some(settings);
            }
            AgentEvent::AutoCompactWindow { window, threshold } => {
                if foreground && window > 0 {
                    self.status.auto_compact = Some((window, threshold));
                    self.status_dirty = true;
                }
            }
            AgentEvent::TerminalCommands(names) => {
                if foreground {
                    self.status.terminal_commands = names.into();
                    self.status_dirty = true;
                }
            }
            AgentEvent::ContextUnavailable => {
                if foreground {
                    self.status_dirty |= self.status.auto_compact.take().is_some();
                    self.status_dirty |= self.status.context.take().is_some();
                }
            }
            AgentEvent::Context(mut context) if foreground => {
                context.window_tokens = context.window_tokens.filter(|w| *w > 0).or_else(|| self.status.context?.window_tokens);
                self.status_dirty |= self.status.context != Some(context);
                self.status.measured_model.clone_from(&self.status.effective_model);
                self.status.context = Some(context);
            }
            AgentEvent::Disconnected { reason, detail, resumable } if foreground => self.disconnected(at_ms, reason, detail, resumable),
            AgentEvent::Ready(_)
            | AgentEvent::SettingsApplied(_)
            | AgentEvent::Context(_)
            | AgentEvent::Disconnected { .. }
            | AgentEvent::ModelsListed { .. }
            | AgentEvent::CommandResult { .. }
            | AgentEvent::CommandsListed { .. }
            | AgentEvent::Quota(_)
            | AgentEvent::UsageLimit(_) => {}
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
            AgentEvent::EditChanges { key, changes } if foreground && self.main.turn.is_some() => {
                if let Some((block, cwd)) = self.main.transcript.undescribed_edit(&key).filter(|(id, _)| id.0 as usize >= self.first_turn_block) {
                    let files = self.status.turn_files.get_or_insert_with(Arc::default);
                    let files = Arc::make_mut(files);
                    files.record(&changes, block);
                    self.edits.record(files, &changes, cwd);
                    self.status_dirty = true;
                }
                self.main.transcript.edit_changes(&key, changes);
            }
            AgentEvent::TurnUsage { turn, usage } => {
                if foreground && self.main.turn.as_ref() == Some(&turn) {
                    self.usage = Some(usage);
                }
            }
            AgentEvent::TurnStarted { turn, origin } => self.turn_started(at_ms, scope, turn, origin),
            AgentEvent::TurnEnded { turn, outcome } => self.turn_ended(at_ms, scope, &turn, outcome),
            AgentEvent::ApprovalRequested(request) => self.approval_requested(at_ms, scope, request),
            AgentEvent::ApprovalResolved { id, resolution } => self.close_approval(at_ms, id, resolution),
            AgentEvent::ApprovalReplyFailed { id, retryable: true } => {
                self.questions.push(QuestionChange::Failed(id));
                self.reply_failed(id);
            }
            AgentEvent::ApprovalReplyFailed { id, .. } => self.close_approval(at_ms, id, ApprovalResolution::Withdrawn),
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
            AgentEvent::UserTurnConfirmed { turn, message } => {
                if let Some(active) = self.status.turn.as_mut().filter(|a| foreground && a.id == turn && matches!(a.origin, TurnOrigin::Unknown)) {
                    let prompt = self.main.transcript.message_id(&message);
                    self.main.transcript.turn_prompt(prompt);
                    active.origin = TurnOrigin::User { message };
                    self.status_dirty = true;
                }
            }
            AgentEvent::BackgroundTurn { turn, id, pending } => {
                if let Some(active) = self.status.turn.as_mut().filter(|a| foreground && a.id == turn && matches!(a.origin, TurnOrigin::Unknown)) {
                    if let Some(id) = id {
                        active.origin = TurnOrigin::Worker { id };
                    }
                    self.main.transcript.turn_prompt(None);
                    self.deferred_prompt = Some(pending);
                    self.status_dirty = true;
                }
            }
            AgentEvent::AssistantSuperseded { turn, key } => {
                let stream = self.stream_mut(scope);
                if stream.turn.as_ref() == Some(&turn) {
                    stream.transcript.supersede(&key);
                }
            }
            AgentEvent::MessageSent { key } => self.main.transcript.delivered(&key, Delivery::Sent),
            AgentEvent::MessageUnconfirmed { key } if foreground => self.main.transcript.delivered(&key, Delivery::Unconfirmed),
            AgentEvent::MessageAccepted { key } => self.main.transcript.delivered(&key, Delivery::Accepted),
            AgentEvent::InterruptRejected { turn, detail } => {
                if let Some(active) = self.status.turn.as_mut().filter(|t| foreground && t.id == turn && t.interrupting) {
                    active.interrupting = false;
                    self.status.interrupt_rejections = self.status.interrupt_rejections.wrapping_add(1);
                    self.status.stop_unconfirmed = false;
                    self.status_dirty = true;
                    self.main.transcript.notice(at_ms, Severity::Warning, detail, None);
                }
            }
            AgentEvent::CommandRejected { message, detail, reason } => {
                let failed = foreground && message.is_some() && detail.is_some() && self.main.turn.is_none() && reason == crate::command::RejectReason::Refused;
                let prompt = message.as_ref().and_then(|key| self.main.transcript.message_id(key));
                if let Some(message) = message {
                    self.main.transcript.delivered(&message, if reason == crate::command::RejectReason::Unconfirmed { Delivery::Unconfirmed } else { Delivery::Rejected });
                }
                if let Some(detail) = detail {
                    if failed {
                        self.status.failure = Some(FailureKind::classify(&detail));
                        self.status_dirty = true;
                    }
                    if let Some(extra) = detail.strip_prefix(crate::failure::CYBER_BLOCKED).filter(|_| failed) {
                        self.main.transcript.rejected_cyber(at_ms, prompt, extra);
                    } else {
                        self.main.transcript.notice(at_ms, if failed { Severity::Error } else { Severity::Warning }, detail, None);
                    }
                }
            }
            AgentEvent::Notice { severity: Severity::Error, text, detail } => {
                let stream = self.stream_mut(scope);
                let message = stream.transcript.failure(at_ms, &mut stream.errors, text, detail);
                if foreground && stream.turn.is_none() {
                    self.status.failure = Some(FailureKind::classify(&message));
                    if let Some(TurnOutcome::Failed { message: last }) = &mut self.status.last_outcome {
                        *last = message;
                    }
                    self.status_dirty = true;
                }
            }
            event => {
                if foreground && matches!(event, AgentEvent::HistoryBoundary { compacted: true, .. }) {
                    self.status_dirty |= self.status.context.take().is_some() | std::mem::take(&mut self.status.compacting);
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
        if self.stream_mut(scope.clone()).closed.contains(&id) {
            return;
        }
        if let Some(previous) = self.stream_mut(scope.clone()).turn.clone() {
            if previous == id {
                return;
            }
            self.turn_ended(at_ms, scope.clone(), &previous, TurnOutcome::Unknown);
        }
        let run = match &scope {
            Scope::Worker(worker) => self.workers.get(worker).map(|w| w.run),
            Scope::Foreground => None,
        };
        let stream = self.stream_mut(scope);
        stream.run = run;
        stream.errors.clear();
        stream.turn = Some(id.clone());
        stream.transcript.begin_turn();
        if foreground {
            if let Some(ready) = &self.status.ready {
                self.main.transcript.turn_cwd(&ready.cwd);
            }
            if let TurnOrigin::User { message } = &origin {
                self.main.transcript.delivered(message, Delivery::Accepted);
            }
            self.usage = None;
            self.deferred_prompt = None;
            self.status.async_questions = None;
            self.status.reply_question = None;
            self.turn_settings = self.status.applied.clone();
            self.reported_model = None;
            self.multiple_models = false;
            self.first_turn_block = self.main.transcript.len();
            self.turn_start = match &origin {
                TurnOrigin::User { message } => self.main.transcript.message_id(message).map(|id| id.0),
                TurnOrigin::Unknown => self.main.transcript.live().last().filter(|b| matches!(b.body, crate::transcript::Body::User { steering: false, delivery: Delivery::Queued | Delivery::Sent | Delivery::Accepted, .. })).map(|b| b.id.0),
                _ => None,
            }
            .unwrap_or(self.first_turn_block as u32)
            .max(self.recorded_end);
            self.main.transcript.turn_prompt((self.turn_start < self.first_turn_block as u32).then_some(BlockId(self.turn_start)));
            self.status.turn_files = None;
            self.edits = Edits::default();
            if self.status.failure.is_none() || !matches!(origin, TurnOrigin::Worker { .. }) {
                self.status.failure = None;
                self.status.last_finished_turn = None;
            }
            self.status.turn = Some(Turn { id, origin, started_ms: at_ms, interrupting: false });
            self.status_dirty = true;
        }
    }

    fn turn_ended(&mut self, at_ms: i64, scope: Scope, turn: &NativeId, mut outcome: TurnOutcome) {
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
        if outcome != TurnOutcome::Completed && stream.turn.as_ref() == Some(turn) {
            self.workers_dirty |= self.workers.lose(at_ms, |w| w.kind == WorkerKind::Task && w.parent == owner && !w.can_stop && w.operation.as_ref().is_some_and(|key| stream.transcript.foreground_operation(key)));
        }
        if !stream.end(turn, left_running) {
            return;
        }
        if let TurnOutcome::Failed { message } = &mut outcome {
            *message = stream.transcript.failure(at_ms, &mut stream.errors, std::mem::take(message), None);
        }
        if outcome == TurnOutcome::Completed {
            stream.transcript.resolve_cyber_warning();
        }
        if outcome == TurnOutcome::Interrupted {
            stream.transcript.notice(at_ms, Severity::Info, phrase!("Stopped", "Остановлено").into(), None);
        }
        let run = stream.run.take();
        if let Some(worker) = owner.as_ref().and_then(|id| self.workers.get(id)).filter(|w| w.status == WorkerStatus::Running && Some(w.run) == run).cloned() {
            let status = match outcome {
                TurnOutcome::Completed => WorkerStatus::Completed,
                TurnOutcome::Interrupted => WorkerStatus::Stopped,
                TurnOutcome::Failed { .. } => WorkerStatus::Failed,
                TurnOutcome::Unknown => WorkerStatus::Lost,
            };
            let worker = Worker { status, ended_ms: Some(at_ms), can_stop: false, ..worker };
            self.reconcile_workers(at_ms, |current| current.upsert(worker));
        }
        let withdrawn: Vec<ApprovalId> = self.status.approvals.iter().filter(|pending| pending.worker == owner).map(|pending| pending.request.id).collect();
        for id in withdrawn {
            self.close_approval(at_ms, id, ApprovalResolution::Withdrawn);
        }
        if owner.is_none() {
            for (id, _) in self.input_receipts.drain() {
                self.main.transcript.question_delivery(id, Delivery::Unconfirmed);
                self.questions.push(QuestionChange::Failed(id));
            }
            if self.deferred_prompt.is_some() && self.main.transcript.len() == self.first_turn_block && outcome == TurnOutcome::Completed {
                self.deferred_prompt = None;
                self.status.compacting = false;
                self.status.stop_unconfirmed = false;
                self.status.turn = None;
                self.status_dirty = true;
                return;
            }
            let after_failure = self.status.failure.is_some() && self.status.turn.as_ref().is_some_and(|t| matches!(t.origin, TurnOrigin::Worker { .. }));
            self.record_turn(at_ms, turn, &outcome, after_failure);
            self.status.compacting = false;
            self.status.turn = None;
            self.status.stop_unconfirmed = false;
            self.status_dirty = true;
            if after_failure || outcome != TurnOutcome::Completed {
                self.status.async_questions = None;
            }
            if after_failure {
                return;
            }
            self.status.failure = match &outcome {
                TurnOutcome::Failed { message } => Some(FailureKind::classify(message)),
                TurnOutcome::Unknown => Some(FailureKind::Session),
                _ => None,
            };
            self.status.last_finished_turn = Some(turn.clone());
            self.status.last_outcome = Some(outcome);
            self.status.finished_turns += 1;
        }
    }

    fn record_turn(&mut self, at_ms: i64, turn: &NativeId, outcome: &TurnOutcome, after_failure: bool) {
        let summary = self.status.turn.as_ref().and_then(|current| {
            let duration = u64::try_from(at_ms.checked_sub(current.started_ms)?).ok()?;
            let settings = self.turn_settings.as_ref();
            let model = if self.multiple_models { None } else { self.reported_model.take().or_else(|| self.status.effective_model.clone()).or_else(|| settings.and_then(|s| s.model.clone())) };
            let summary = self
                .main
                .transcript
                .turn_summary(duration, crate::transcript::TurnSummary { started_ms: current.started_ms, ended_ms: at_ms, model, effort: settings.and_then(|s| s.effort.clone()), fast: settings.map(|s| s.fast), usage: self.usage, ..Default::default() });
            if *outcome == TurnOutcome::Completed && !after_failure {
                self.main.transcript.finish_reply(self.first_turn_block as u32, duration, summary.clone());
                if self.status.async_questions.is_none() && !current.interrupting && !matches!(current.origin, TurnOrigin::Worker { .. }) {
                    self.status.reply_question = self.main.transcript.live().filter(|b| b.id.0 >= self.first_turn_block as u32).last().and_then(|block| match &block.body {
                        crate::transcript::Body::Assistant { text, complete: true, .. } if asks_for_choice(text) => Some(block.id),
                        _ => None,
                    });
                }
            }
            Some(summary)
        });
        let end = self.main.transcript.len() as u32;
        if let Some(key) = self.deferred_prompt.take() {
            if let Some(id) = self.main.transcript.defer_prompt(&key, self.recorded_end) {
                self.turn_start = id.0;
            }
        }
        if end > self.turn_start {
            self.recorded_end = end;
            let user_prompt = self.status.turn.as_ref().and_then(|current| match current.origin {
                TurnOrigin::User { .. } => Some(true),
                TurnOrigin::Worker { .. } => Some(false),
                TurnOrigin::Unknown => None,
            });
            if self.usage.is_none() {
                if self.unmetered.len() == UNMETERED {
                    self.unmetered.pop_front();
                }
                self.unmetered.push_back((turn.clone(), self.turn_start, end));
            }
            self.finished.push(TurnRecord {
                git: self.edits.start.take(),
                usage: self.usage.take(),
                summary,
                user_prompt,
                interrupted: *outcome == TurnOutcome::Interrupted,
                failed: matches!(outcome, TurnOutcome::Failed { .. }),
                turn: turn.clone(),
                source: self.status.ready.as_ref().map(|r| r.external_id.clone()),
                first: self.turn_start,
                end,
                completed: *outcome == TurnOutcome::Completed,
            });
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
        if worker.is_none() && request.blocking && self.main.turn.is_some() {
            self.main.transcript.request_interval(at_ms, true);
        }
        if worker.is_none() && request.pinned_question() {
            if let ApprovalSubject::Questions(items) = &request.subject {
                self.questions.push(QuestionChange::Asked { block, key: request.question_key(), request: Some(request.id), items: items.clone().into(), form: !request.conversational() });
            }
        }
        self.status.approvals.push(PendingApproval { request, worker, block, answered: false, failures: 0 });
        self.status_dirty = true;
    }

    fn close_approval(&mut self, at_ms: i64, id: ApprovalId, resolution: ApprovalResolution) {
        if self.closed_approvals.contains(&id) {
            return;
        }
        if resolution != ApprovalResolution::Withdrawn && self.status.approvals.iter().any(|p| p.request.id == id && p.answered) {
            self.unwritten_replies.insert(id);
            if let Some(a) = self.status.approvals.iter().find(|a| a.request.id == id && matches!(a.request.subject, ApprovalSubject::Questions(_))) {
                self.input_receipts.insert(id, !a.request.options.iter().any(|o| o.id == "codex-input"));
            }
        }
        if resolution == ApprovalResolution::Withdrawn {
            self.questions.push(QuestionChange::Failed(id));
        }
        self.main.transcript.approval_resolved(id, resolution);
        if self.status.approvals.iter().any(|p| p.request.id == id && p.request.blocking && p.worker.is_none()) {
            self.main.transcript.request_interval(at_ms, false);
        }
        self.status.approvals.retain(|pending| pending.request.id != id);
        self.closed_approvals.insert(id);
        self.status_dirty = true;
    }

    pub fn confirm_input(&mut self, id: ApprovalId) {
        if let Some(confirmed) = self.input_receipts.get_mut(&id) {
            *confirmed = true;
            self.finish_input(id);
        }
    }

    fn finish_input(&mut self, id: ApprovalId) {
        if !self.unwritten_replies.contains(&id) && self.input_receipts.get(&id) == Some(&true) {
            self.input_receipts.remove(&id);
            self.main.transcript.question_delivery(id, Delivery::Accepted);
            self.questions.push(QuestionChange::Confirmed(id));
            self.revision += 1;
        }
    }

    pub fn late_usage(&mut self, turn: &NativeId, usage: TurnUsage) -> bool {
        let Some((_, first, end)) = self.unmetered.iter().position(|(id, ..)| id == turn).and_then(|at| self.unmetered.remove(at)) else { return false };
        self.main.transcript.late_usage(first, end, usage);
        self.metered.push((end, usage));
        self.revision += 1;
        true
    }

    pub fn approval_written(&mut self, id: ApprovalId) {
        if self.unwritten_replies.remove(&id) {
            self.finish_input(id);
        }
    }

    pub fn approval_withdrawn(&mut self, id: ApprovalId) {
        if self.unwritten_replies.remove(&id) {
            self.input_receipts.remove(&id);
            self.revision += 1;
            self.questions.push(QuestionChange::Failed(id));
            self.main.transcript.approval_resolved(id, ApprovalResolution::Withdrawn);
        }
    }

    fn unconfirmed_reply(&mut self, at_ms: i64) {
        self.revision += 1;
        self.main.transcript.notice(at_ms, Severity::Warning, phrase!("Reply accepted on this PC. Execution was not confirmed.", "Ответ принят на ПК. Исполнение не подтверждено.").into(), None);
    }

    pub fn import_record(&mut self, at_ms: i64, record: crate::history::Record) {
        self.import_record_in(Scope::Foreground, at_ms, record);
    }

    pub fn import_agent(&mut self, worker: Worker) {
        if worker.kind != WorkerKind::Agent || worker.status == WorkerStatus::Running || worker.can_stop || worker.can_message || worker.output_path.is_some() {
            return;
        }
        self.revision += 1;
        self.workers_dirty |= self.workers.upsert(worker.clone());
        self.record_agent(worker.started_ms.unwrap_or_default(), worker);
    }

    pub fn import_record_in(&mut self, scope: Scope, at_ms: i64, record: crate::history::Record) {
        use crate::history::Record;
        self.revision += 1;
        let t = &mut self.stream_mut(scope).transcript;
        match record {
            Record::User { key, text, attachments } => t.user_message(at_ms, key, text, attachments, false, Delivery::Accepted),
            Record::Assistant { key, text } => t.text_finished(at_ms, &key, &text),
            Record::Tool { key, operation } => t.operation_started(at_ms, &key, operation),
            Record::Result { key, result } => t.operation_finished(at_ms, &key, result),
            Record::Image { key, image, alt, operation: None } => t.image(at_ms, key, image, alt),
            Record::Image { key, image, alt, operation } => t.viewed(at_ms, key, image, alt, operation),
            Record::Notice(text) => t.notice(at_ms, Severity::Info, text, None),
        }
    }

    pub fn finish_import(&mut self) {
        self.revision += 1;
        for stream in self.streams.values_mut().chain([&mut self.main]) {
            stream.transcript.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
            stream.transcript.close();
        }
    }

    pub fn note(&mut self, at_ms: i64, text: &str) {
        self.revision += 1;
        self.main.transcript.notice(at_ms, Severity::Info, text.into(), None);
    }

    fn disconnected(&mut self, at_ms: i64, reason: DisconnectReason, detail: String, resumable: bool) {
        if let Some(turn) = self.status.turn.as_ref().map(|turn| turn.id.clone()) {
            self.main.transcript.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
            let text = if reason == DisconnectReason::Requested {
                phrase!("Interrupted: Syntra closed the connection. Nothing was sent again.", "Прервано: Syntra закрыла подключение. Повторной отправки не было.")
            } else {
                phrase!("Interrupted: the connection was lost", "Прервано: связь потеряна")
            };
            self.note(at_ms, text);
            self.record_turn(at_ms, &turn, &TurnOutcome::Unknown, false);
        }
        for stream in self.streams.values_mut().chain([&mut self.main]) {
            stream.turn = None;
            stream.transcript.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
            stream.transcript.begin_turn();
            stream.transcript.close();
        }
        self.input_receipts.clear();
        if !self.unwritten_replies.is_empty() {
            self.unwritten_replies.clear();
            self.unconfirmed_reply(at_ms);
        }
        self.reconcile_workers(at_ms, |current| current.lose(at_ms, |_| true));
        let quiet = reason == DisconnectReason::Requested;
        if !quiet && self.status.failure.is_none() {
            self.status.failure = Some(match reason {
                DisconnectReason::SignedOut | DisconnectReason::AccountMismatch => FailureKind::Auth,
                DisconnectReason::MissingHistory | DisconnectReason::HistoryUnverified => FailureKind::Session,
                _ => FailureKind::classify(&detail),
            });
        }
        self.status.link = if quiet { Link::Idle } else { Link::Lost { reason, detail, resumable } };
        self.status.acp_mode = None;
        self.status.opencode_models = None;
        self.status.opencode_agents = Arc::default();
        self.status.acp_modes.clear();
        self.status.wakeup_ms = None;
        self.status.compacting = false;
        self.status.connection = None;
        self.status.qwen_workspace = None;
        self.status.stop_unconfirmed = false;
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
        !self.questions.is_empty() || !self.metered.is_empty() || self.workers_dirty || self.status_dirty || self.main.transcript.is_dirty() || self.streams.values().any(|stream| stream.transcript.is_dirty())
    }

    pub fn take_batch(&mut self) -> Option<Batch> {
        if !self.has_changes() {
            return None;
        }
        let mut changes = Vec::new();
        let streams = self.streams.iter_mut().map(|(worker, stream)| (Scope::Worker(worker.clone()), stream));
        for (scope, stream) in streams.chain([(Scope::Foreground, &mut self.main)]) {
            if stream.transcript.is_dirty() {
                stream.written = self.revision;
            }
            changes.extend(stream.transcript.take_patches().into_iter().map(|patch| Change::Block { stream: scope.clone(), patch }));
            stream.transcript.evict(LIVE_BLOCKS, LIVE_BYTES);
        }
        changes.extend(self.questions.drain(..).map(Change::Question));
        changes.extend(self.finished.drain(..).map(Change::Turn));
        changes.extend(self.metered.drain(..).map(|(end, usage)| Change::TurnUsage { end, usage }));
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

impl SessionState {
    pub fn release_saved(&mut self, through: u64) {
        let (workers, offline) = (&self.workers, self.status.connection.is_none());
        let finished = |id: &NativeId| {
            workers.get(id).is_none_or(|worker| match worker.status {
                WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped | WorkerStatus::Paused => true,
                WorkerStatus::Lost => offline,
                _ => false,
            })
        };
        let mut unfinished = Vec::new();
        for (id, stream) in &mut self.streams {
            if stream.turn.is_none() && stream.written <= through && !stream.transcript.is_dirty() && stream.transcript.live().next().is_some() && finished(id) {
                stream.transcript.release();
                if stream.transcript.live().next().is_some() {
                    unfinished.push((stream.written, stream));
                }
            }
        }
        unfinished.sort_unstable_by_key(|(written, _)| std::cmp::Reverse(*written));
        let mut bytes = 0;
        for (_, stream) in unfinished {
            bytes += stream.transcript.live().map(Block::weight).sum::<usize>();
            if bytes > UNFINISHED_BYTES {
                stream.transcript.close();
                stream.transcript.release();
            }
        }
    }
}

pub fn asks_for_choice(text: &str) -> bool {
    if text.len() > 16_384 || text.contains("```") || text.contains("~~~") {
        return false;
    }
    let mut choices = 0;
    for line in text.lines().rev().filter(|s| !s.trim().is_empty()) {
        if line.starts_with("    ") || line.starts_with('\t') {
            return false;
        }
        let line = line.trim();
        if let Some(choice) = ["- ", "* ", "• ", "+ "].iter().find_map(|prefix| line.strip_prefix(prefix)) {
            if choice.trim().is_empty() || choice.starts_with('>') || choice.len() > 1024 {
                return false;
            }
            choices += 1;
            continue;
        }
        let question = line.trim_matches(['*', '_']).trim().to_lowercase();
        return (2..=12).contains(&choices)
            && question.ends_with('?')
            && [
                "which ",
                "what would you ",
                "what do you ",
                "what should ",
                "how should ",
                "how would you ",
                "would you ",
                "do you want ",
                "do you prefer ",
                "should i ",
                "shall i ",
                "can you choose ",
                "какой ",
                "какую ",
                "какие ",
                "каким ",
                "какое ",
                "что выб",
                "что предпоч",
                "что делаем",
                "что сделать",
                "что дальше",
                "как поступ",
                "как продолж",
                "как лучше ",
                "как хотите",
                "как хочешь",
                "куда ",
                "нужно ли ",
                "хотите ",
                "хочешь ",
                "выберите ",
                "выбери ",
                "продолжить",
                "запросить ",
            ]
            .iter()
            .any(|prefix| question.starts_with(prefix));
    }
    false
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
        AgentEvent::OperationFinished { key, result } | AgentEvent::EditFinished { key, result } => stream.operation_finished(at_ms, &key, result),
        AgentEvent::EditChanges { key, changes } => stream.edit_changes(&key, changes),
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
