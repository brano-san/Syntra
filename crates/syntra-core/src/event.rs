use crate::command::{ProviderSettings, RejectReason};
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod agents;
pub use agents::{AcpAgent, ProviderKind};

impl ProviderKind {
    pub const ALL: [Self; 7] = [Self::Claude, Self::Codex, Self::ZCode, Self::Antigravity, Self::Acp(AcpAgent::OpenCode), Self::Qwen, Self::Kimi];

    pub fn all_providers() -> impl Iterator<Item = Self> + Clone {
        Self::ALL.into_iter().chain(AcpAgent::ALL.iter().copied().map(Self::Acp).filter(|p| p.uses_acp()))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::ZCode => "ZCode (GLM)",
            Self::Antigravity => "Antigravity",
            Self::Acp(agent) => agent.label(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionEvent {
    pub session: SessionId,
    pub connection: ConnectionId,
    pub at_ms: i64,
    pub scope: Scope,
    pub event: AgentEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    Ready(SessionReady),
    TurnStarted {
        turn: NativeId,
        origin: TurnOrigin,
    },
    TurnEnded {
        turn: NativeId,
        outcome: TurnOutcome,
    },
    UserMessage {
        key: NativeId,
        text: Arc<str>,
        steering: bool,
    },
    TextDelta {
        key: NativeId,
        text: Arc<str>,
    },
    TextFinished {
        key: NativeId,
        text: Arc<str>,
    },
    AsyncQuestions {
        key: NativeId,
        turn: NativeId,
        questions: Arc<[Question]>,
    },
    TextClosed {
        key: NativeId,
    },
    ReasoningSummary {
        key: NativeId,
        text: Arc<str>,
    },
    OperationStarted {
        key: NativeId,
        operation: Operation,
    },
    OperationUpdated {
        key: NativeId,
        operation: Operation,
    },
    OperationOutput {
        key: NativeId,
        chunk: Arc<str>,
    },
    OperationFinished {
        key: NativeId,
        result: OperationResult,
    },
    EditFinished {
        key: NativeId,
        result: OperationResult,
    },
    EditChanges {
        key: NativeId,
        changes: Vec<FileChange>,
    },
    Plan {
        key: NativeId,
        steps: Vec<PlanStep>,
    },
    PlanProposed {
        key: NativeId,
        text: Arc<str>,
    },
    Image {
        key: NativeId,
        image: ImageSource,
        alt: String,
    },
    ApprovalRequested(ApprovalRequest),
    ApprovalResolved {
        id: ApprovalId,
        resolution: ApprovalResolution,
    },
    WorkerUpserted(Worker),
    WorkersRunning {
        kind: Option<WorkerKind>,
        workers: Vec<Worker>,
    },
    SettingsApplied(ProviderSettings),
    OpenCodeAgents(Vec<String>),
    AcpMode(Option<String>),
    AcpModes(Vec<crate::command::PermissionMode>),
    EffectiveModel(String),
    TuningRejected {
        requested: ProviderSettings,
        accepted: ProviderSettings,
    },
    Context(ContextUsage),
    AutoCompactWindow {
        window: u64,
        threshold: Option<u64>,
    },
    TerminalCommands(Vec<String>),
    ModelsListed {
        models: Vec<ModelInfo>,
    },
    CommandResult {
        request: u64,
        rows: Option<Vec<String>>,
    },
    CommandsListed {
        names: Vec<String>,
    },
    Quota(QuotaObservation),
    Notice {
        severity: Severity,
        text: String,
        detail: Option<String>,
    },
    HistoryBoundary {
        compacted: bool,
        #[serde(default)]
        automatic: bool,
    },
    MessageSent {
        key: NativeId,
    },
    MessageAccepted {
        key: NativeId,
    },
    ApprovalReplyFailed {
        id: ApprovalId,
        retryable: bool,
    },
    CommandRejected {
        message: Option<NativeId>,
        reason: RejectReason,
        detail: Option<String>,
    },
    Disconnected {
        reason: DisconnectReason,
        detail: String,
        resumable: bool,
    },
    WorkerHistory {
        run: u32,
        state: WorkerHistory,
    },
    ImageViewed {
        key: NativeId,
        image: ImageSource,
        alt: String,
        operation: Option<NativeId>,
    },
    ContextUnavailable,
    TurnUsage {
        turn: NativeId,
        usage: TurnUsage,
    },
    UserTurnConfirmed {
        turn: NativeId,
        message: NativeId,
    },
    UsageLimit(UsageLimit),
    InterruptRejected {
        turn: NativeId,
        detail: String,
    },
    WakeupScheduled {
        at_ms: i64,
    },
    WakeupCancelled,
    BackgroundTurn {
        turn: NativeId,
        id: Option<NativeId>,
        pending: NativeId,
    },
    AssistantSuperseded {
        turn: NativeId,
        key: NativeId,
    },
    MessageUnconfirmed {
        key: NativeId,
    },
    Compacting(bool),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimit {
    pub turn: NativeId,
    pub account: Option<String>,
    pub limit_id: String,
    pub resets_at_ms: Option<i64>,
    pub resumable: bool,
    #[serde(default)]
    pub windows: Vec<u32>,
    #[serde(default)]
    pub blocking_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached_input: Option<u64>,
    pub cache_write: Option<u64>,
    pub api_list_usd_micros: Option<u64>,
    pub partial: bool,
    #[serde(default)]
    pub reasoning: Option<u64>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub main_agent_tokens: Option<u64>,
    #[serde(default)]
    pub usage_source: Option<UsageSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    ModelTotals,
    MainAgent,
    Mixed,
}

impl TurnUsage {
    pub fn hit_rate(self) -> Option<f64> {
        let input = self.input?;
        let cached = self.cached_input?;
        if self.partial || input == 0 || cached > input {
            return None;
        }
        Some((cached as f64 / input as f64) * 100.)
    }

    pub fn token_count(self) -> Option<u64> {
        if self.partial {
            return None;
        }
        self.total.or_else(|| self.input?.checked_add(self.output?))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkerHistory {
    Loading,
    Ready,
    Partial,
    Unavailable,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Foreground,
    Worker(NativeId),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionReady {
    pub external_id: NativeId,
    pub settings: ProviderSettings,
    pub cwd: String,
    pub executable: Option<String>,
    pub provider_version: Option<String>,
    pub capabilities: Capabilities,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub steer: bool,
    pub interrupt: bool,
    pub resume: bool,
    pub fork: bool,
    #[serde(default)]
    pub separate_review: bool,
    #[serde(default)]
    pub fork_at_turn: bool,
    pub approvals: bool,
    pub stop_worker: bool,
    pub message_worker: bool,
    pub quota_read: bool,
    pub images: bool,
    #[serde(default)]
    pub sandbox_enabled: Option<bool>,
    #[serde(default)]
    pub remote_control_available: Option<bool>,
    #[serde(default)]
    pub remote_control_auto_enable: Option<bool>,
    #[serde(default)]
    pub api_key_billing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    Failed { message: String },
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOrigin {
    User { message: NativeId },
    Worker { id: NativeId },
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub kind: OperationKind,
    #[serde(default)]
    pub invocation: Option<Invocation>,
    pub title: String,
    pub input: Option<Arc<str>>,
    pub cwd: Option<String>,
    pub paths: Vec<String>,
    pub background: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Invocation {
    CommandLine,
    Bash,
    PowerShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Command,
    Read,
    Search,
    List,
    Edit,
    Create,
    Delete,
    WebSearch,
    WebFetch,
    SpawnAgent,
    AgentMessage,
    TaskControl,
    Tool,
    Browser,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationResult {
    pub status: OperationStatus,
    #[serde(default)]
    pub streams: Option<CommandStreams>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub output: Option<Arc<str>>,
    pub changes: Vec<FileChange>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandStreams {
    pub stdout_end: u64,
    pub stderr_start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    Running,
    Succeeded,
    Failed,
    Denied,
    Cancelled,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub moved_to: Option<String>,
    pub kind: ChangeKind,
    pub added: u32,
    pub removed: u32,
    pub diff: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Add,
    Modify,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub text: String,
    pub status: PlanStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    Active,
    Done,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    Path(String),
    Encoded { media_type: String, bytes: Arc<[u8]> },
    Remote(String),
    Stored { session: SessionId, key: NativeId, path: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    pub operation: Option<NativeId>,
    pub blocking: bool,
    pub subject: ApprovalSubject,
    pub reason: Option<String>,
    pub options: Vec<ApprovalOption>,
}

impl ApprovalRequest {
    pub fn pinned_question(&self) -> bool {
        matches!(&self.subject, ApprovalSubject::Questions(items) if !items.is_empty() && items.len() <= 16 && items.iter().all(|q| !q.secret && q.choices.len() <= 64))
            && self.options.iter().any(|o| o.kind == ApprovalChoice::Answer && matches!(o.id.as_str(), "codex-input" | "claude-input" | "zcode-input" | "accept"))
    }

    pub fn question_key(&self) -> NativeId {
        self.operation.clone().unwrap_or_else(|| format!("request-{}-{}", self.id.connection.0, self.id.serial).into())
    }

    pub fn conversational(&self) -> bool {
        self.options.iter().any(|o| o.kind == ApprovalChoice::Answer && matches!(o.id.as_str(), "codex-input" | "claude-input"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSubject {
    Command { command: String, cwd: Option<String>, kind: CommandRequest, extra: Vec<String> },
    Edit { changes: Vec<FileChange> },
    Tool { name: String, input: String },
    Questions(Vec<Question>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandRequest {
    Run,
    WriteStdin,
    HumanOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub choices: Vec<QuestionChoice>,
    pub multiple: bool,
    pub free_text: bool,
    pub secret: bool,
    #[serde(skip)]
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionChoice {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalOption {
    pub id: String,
    pub kind: ApprovalChoice,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalChoice {
    AllowOnce,
    AllowSession,
    AllowRule { rule: String },
    AllowMode { mode: String, destination: String },
    Grant { access: String, whole_session: bool },
    Answer,
    Deny,
    DenyAndStop,
    DenyAlways,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalResolution {
    Allowed,
    Denied,
    Answered,
    Withdrawn,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Worker {
    pub id: NativeId,
    pub run: u32,
    pub kind: WorkerKind,
    pub parent: Option<NativeId>,
    pub operation: Option<NativeId>,
    pub title: String,
    pub role: Option<String>,
    pub status: WorkerStatus,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub summary: Option<String>,
    pub output_path: Option<String>,
    pub can_stop: bool,
    pub can_message: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerKind {
    Agent,
    Task,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerStatus {
    Running,
    Idle,
    Completed,
    Failed,
    Stopped,
    Lost,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub window_tokens: Option<u64>,
}

impl ContextUsage {
    pub fn remaining(self) -> Option<(u64, f64)> {
        let window = self.window_tokens.filter(|n| *n > 0)?;
        let left = window.saturating_sub(self.used_tokens);
        Some((left, left as f64 * 100. / window as f64))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub unavailable: bool,
    pub label: String,
    pub description: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    #[serde(default)]
    pub supports_fast: bool,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuotaObservation {
    pub account: Option<String>,
    pub plan: Option<String>,
    pub availability: QuotaAvailability,
    pub buckets: Vec<QuotaBucket>,
    pub coverage: QuotaCoverage,
    pub blocked: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaCoverage {
    Full { asked_ms: i64 },
    Patch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaAvailability {
    Reported,
    Unlimited,
    SignedOut,
    Unsupported,
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuotaBucket {
    pub id: String,
    pub name: Option<String>,
    pub window_minutes: Option<u32>,
    pub used_percent: Option<f32>,
    pub status: BucketStatus,
    pub resets_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketStatus {
    Normal,
    Warning,
    Exhausted,
    Remaining(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
    Recovered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisconnectReason {
    Requested,
    ExecutableMissing,
    SignedOut,
    ProcessExited,
    TargetLost,
    TargetMismatch,
    ProtocolError,
    PermissionDenied,
    AccountMismatch,
    MissingHistory,
    HistoryUnverified,
    StopUnconfirmed,
}
