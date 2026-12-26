use crate::event::WorkerKind;
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use crate::target::TargetPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct CommandEnvelope {
    pub session: SessionId,
    pub connection: ConnectionId,
    pub command: AgentCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentCommand {
    Send { message: NativeId, text: Arc<str>, attachments: Vec<Attachment>, settings: ProviderSettings },
    Steer { turn: NativeId, message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Interrupt { turn: NativeId },
    ResolveApproval { id: ApprovalId, option: String, answers: Answers, note: Option<String> },
    StopWorkers { kind: WorkerKind, confirmed: Vec<WorkerRun> },
    MessageWorker { worker: WorkerRun, text: String },
    ReadWorker { worker: WorkerRun },
    Compact,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkerRun {
    pub id: NativeId,
    pub run: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettings {
    #[serde(default)]
    pub awaiting_catalog: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: PermissionMode,
    #[serde(default)]
    pub fast: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Answers(pub BTreeMap<String, Vec<String>>);

impl fmt::Debug for Answers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Answers({} redacted)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    StaleConnection,
    StaleTurn,
    StaleApproval,
    StaleWorker,
    Unsupported,
    Busy,
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub source: TargetPath,
    pub media_type: String,
    pub image: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    #[default]
    Ask,
    AcceptEdits,
    Plan,
    ReadOnly,
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSpec {
    pub cwd: TargetPath,
    pub settings: ProviderSettings,
    pub open: Open,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Open {
    New { wanted: NativeId },
    Resume(NativeId),
    Fork { source: NativeId },
}
