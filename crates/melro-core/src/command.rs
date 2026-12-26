use crate::event::WorkerKind;
use crate::ids::NativeId;
use crate::target::TargetPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum AgentCommand {
    Send { message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Steer { message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Interrupt,
    ResolveApproval { id: NativeId, option: String, answers: BTreeMap<String, Vec<String>>, note: Option<String> },
    StopWorker { id: NativeId },
    StopWorkers { kind: Option<WorkerKind> },
    MessageWorker { id: NativeId, text: String },
    SetModel(String),
    SetEffort(String),
    SetPermissions(PermissionMode),
    RefreshQuota,
    Compact,
    Shutdown,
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
    pub resume: Option<NativeId>,
    pub fork: bool,
}
