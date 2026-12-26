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
    ClaudeSlash { connection: ConnectionId, message: NativeId, text: Arc<str>, settings: ProviderSettings },
    Steer { turn: NativeId, message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Interrupt { turn: NativeId },
    ResolveApproval { id: ApprovalId, option: String, answers: Answers, note: Option<String> },
    StopWorkers { kind: WorkerKind, confirmed: Vec<WorkerRun> },
    MessageWorker { worker: WorkerRun, text: String },
    ReadWorker { worker: WorkerRun },
    Codex { request: u64, op: CodexOperation, args: String },
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexOperation {
    Goal,
    Memories,
    Hooks,
    Plugins,
    Apps,
    Mcp,
    Experimental,
    Remote,
    Sandbox,
    Review,
}

pub fn claude_slash_name(text: &str) -> Option<&str> {
    let word = text.strip_prefix('/')?.split(char::is_whitespace).next()?;
    valid_claude_name(word).then_some(word)
}

pub fn valid_claude_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 96 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
}

pub fn claude_slash_allowed(name: &str) -> bool {
    valid_claude_name(name)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "cd" | "project"
                | "export"
                | "advisor"
                | "design-login"
                | "heapdump"
                | "pr-comments"
                | "ultraplan"
                | "vim"
                | "stop"
                | "clean"
                | "btw"
                | "side"
                | "exit"
                | "quit"
                | "login"
                | "logout"
                | "share"
                | "feedback"
                | "bug"
                | "ship"
                | "restart"
                | "update"
                | "upgrade"
                | "remote-control"
                | "rc"
                | "schedule"
                | "routines"
                | "permissions"
                | "allowed-tools"
                | "sandbox"
                | "auto-mode-setup"
                | "background"
                | "bg"
                | "fork"
                | "branch"
                | "access"
                | "passes"
                | "rate-limit-options"
                | "usage-credits"
        )
}

pub fn claude_slash_invocation(text: &str) -> Option<&str> {
    let name = claude_slash_name(text)?;
    let retired = name.eq_ignore_ascii_case("design") && text.split_whitespace().nth(1).is_some_and(|arg| arg.eq_ignore_ascii_case("consent") || arg.eq_ignore_ascii_case("revoke"));
    (claude_slash_allowed(name) && !retired && !text.contains(['\0', '\u{1e}', '\u{1f}'])).then_some(name)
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
