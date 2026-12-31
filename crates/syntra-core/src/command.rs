use crate::event::WorkerKind;
use crate::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use crate::target::TargetPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Utility {
    Worktree(String),
    Prompt(String),
    Report { provider: crate::event::ProviderKind, description: String },
    Logout(crate::event::ProviderKind),
    Daemon(String),
    Cloud { environment: String, prompt: String },
}

impl Utility {
    pub fn account_bound(&self) -> bool {
        matches!(self, Self::Cloud { .. } | Self::Logout(_)) || matches!(self,Self::Daemon(name) if name!="version")
    }
}

impl fmt::Debug for Utility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Utility")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandEnvelope {
    pub session: SessionId,
    pub connection: ConnectionId,
    pub command: AgentCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentCommand {
    Send { message: NativeId, text: Arc<str>, attachments: Vec<Attachment>, settings: ProviderSettings },
    ConfirmedSlash { connection: ConnectionId, message: NativeId, text: Arc<str>, settings: ProviderSettings },
    Steer { turn: NativeId, message: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Interrupt { turn: NativeId },
    ChangePermission { turn: NativeId, mode: PermissionMode, request: u64 },
    ResolveApproval { id: ApprovalId, option: String, answers: Answers, note: Option<String> },
    StopWorkers { kind: WorkerKind, confirmed: Vec<WorkerRun> },
    MessageWorker { worker: WorkerRun, text: String },
    ReadWorker { worker: WorkerRun },
    ClaudeRemote { request: u64, profile: crate::quota::QuotaProfile, enabled: bool },
    Codex { request: u64, op: CodexOperation, args: String },
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexOperation {
    Feedback,
    Daybreak,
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

pub fn claude_terminal_only(name: &str) -> bool {
    matches!(name, "terminal-setup" | "focus" | "color" | "reload-plugins")
}

pub fn claude_slash_allowed(name: &str) -> bool {
    valid_claude_name(name)
        && match name.to_ascii_lowercase().as_str() {
            name if claude_terminal_only(name) || name.starts_with("__") || name == "workflow-launch-exec" => false,
            canonical @ ("ship" | "schedule" | "routines" | "auto-mode-setup" | "autocompact" | "compact") => name == canonical,
            "cd" | "project" | "export" | "advisor" | "design-login" | "heapdump" | "pr-comments" | "ultraplan" | "vim" | "stop" | "clean" | "btw" | "side" | "exit" | "quit" | "login" | "logout" | "share" | "feedback" | "bug" | "restart" | "update" | "upgrade"
            | "remote-control" | "rc" | "permissions" | "allowed-tools" | "sandbox" | "background" | "bg" | "fork" | "branch" | "access" | "passes" | "rate-limit-options" | "usage-credits" => false,
            _ => true,
        }
}

pub fn acp_slash_allowed(name: &str) -> bool {
    matches!(name, "compact" | "review" | "usage" | "session-stats" | "stats" | "context" | "summary" | "explain" | "test" | "web")
}

pub fn confirmed_slash_invocation(provider: crate::event::ProviderKind, text: &str) -> Option<&str> {
    use crate::event::ProviderKind;
    match provider {
        ProviderKind::Claude => claude_slash_invocation(text),
        ProviderKind::Acp(_) => claude_slash_name(text).filter(|name| acp_slash_allowed(name) && !text.contains(['\0', '\u{1e}', '\u{1f}'])),
        ProviderKind::Codex => None,
    }
}

pub fn claude_slash_invocation(text: &str) -> Option<&str> {
    let name = claude_slash_name(text)?;
    if name == "autocompact" {
        AutoCompact::parse(text.strip_prefix("/autocompact")?)?;
    }
    if name == "auto-mode-setup" {
        let mut words = text.split_whitespace().skip(1);
        if words.next() != Some("--wizard")
            || !matches!(words.next(), Some("posture=personal" | "posture=open-source" | "posture=enterprise" | "posture=mixed"))
            || !matches!(words.next(), Some("scope=project" | "scope=all"))
            || !matches!(words.next(), Some("depth=here" | "depth=repos" | "depth=shell" | "depth=both"))
            || words.next() != Some("--propose")
            || words.next().is_some()
        {
            return None;
        }
    }
    let retired = name.eq_ignore_ascii_case("design") && text.split_whitespace().nth(1).is_some_and(|arg| arg.eq_ignore_ascii_case("consent") || arg.eq_ignore_ascii_case("revoke"));
    (claude_slash_allowed(name) && !retired && !text.contains(['\0', '\u{1e}', '\u{1f}'])).then_some(name)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkerRun {
    pub id: NativeId,
    pub run: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoCompact {
    Auto,
    Tokens(u32),
}

impl AutoCompact {
    pub fn parse(arg: &str) -> Option<Self> {
        let arg = arg.trim();
        if arg == "auto" {
            return Some(Self::Auto);
        }
        let (digits, zeros) = if let Some(value) = arg.strip_suffix(['k', 'K']) {
            (value, 3)
        } else if let Some(value) = arg.strip_suffix(['m', 'M']) {
            (value, 6)
        } else {
            (arg, 0)
        };
        let (whole, fraction) = match digits.split_once('.') {
            Some((whole, fraction)) if !fraction.is_empty() && fraction.len() <= zeros => (whole, fraction),
            Some(_) => return None,
            None => (digits, ""),
        };
        if whole.is_empty() || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut tokens = whole.parse::<u32>().ok()?.checked_mul(10_u32.pow(zeros as u32))?;
        if !fraction.is_empty() {
            tokens = tokens.checked_add(fraction.parse::<u32>().ok()? * 10_u32.pow((zeros - fraction.len()) as u32))?;
        }
        if zeros == 0 && (100..=1000).contains(&tokens) {
            tokens *= 1000;
        }
        (tokens >= 100_000).then_some(Self::Tokens(tokens))
    }

    pub fn argument(self) -> String {
        match self {
            Self::Auto => "auto".into(),
            Self::Tokens(count) => count.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeWindow {
    pub external: NativeId,
    pub tokens: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_window: Option<Arc<ResumeWindow>>,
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
    Unconfirmed,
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
    New {
        wanted: NativeId,
    },
    Resume(NativeId),
    Fork {
        source: NativeId,
        #[serde(default)]
        last_turn: Option<NativeId>,
    },
}
