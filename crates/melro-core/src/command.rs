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
    pub connection: Option<ConnectionId>,
    pub command: AgentCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentCommand {
    Send { message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Steer { turn: NativeId, message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Interrupt { turn: NativeId },
    ResolveApproval { id: ApprovalId, option: String, answers: Answers, note: Option<String> },
    StopWorker { id: NativeId },
    StopWorkers { kind: WorkerKind, confirmed: Vec<NativeId> },
    MessageWorker { id: NativeId, text: String },
    SetModel(String),
    SetEffort(String),
    SetPermissions(PermissionMode),
    RefreshQuota,
    Compact,
}

impl AgentCommand {
    pub fn needs_live_connection(&self) -> bool {
        !matches!(self, Self::Send { .. } | Self::SetModel(_) | Self::SetEffort(_) | Self::SetPermissions(_) | Self::RefreshQuota)
    }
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSpec {
    pub cwd: TargetPath,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: PermissionMode,
    pub open: Open,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Open {
    New,
    Resume(NativeId),
    Fork { source: NativeId },
}
