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
    WorktreeBranch(String),
}

impl Utility {
    pub fn creates_copy(&self) -> bool {
        matches!(self, Self::Worktree(_) | Self::WorktreeBranch(_))
    }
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
    OpenCodeCompact { model: String },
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

const KEY_PREFIXES: [&str; 8] = ["bearer ", "bearer\t", "sk-", "ghp_", "github_pat_", "-----begin private key", "-----begin rsa private key", "-----begin openssh private key"];
const SECRET_FIELDS: [&str; 12] = ["authorization", "cookie", "password", "access_token", "refresh_token", "client_secret", "api_key", "api-key", "apikey", "accesstoken", "refreshtoken", "clientsecret"];

const MARKER_STARTS: [[u8; 256]; 3] = [letter_groups(["br", "s", "g", "-", "a", "c", "p", "t"]), letter_groups(["e", "k", "hi", "-", "ucp", "ol", "a", "o"]), letter_groups(["af", "-", "pt", "-", "tci", "oi", "s", "k"])];

const fn letter_groups(groups: [&str; 8]) -> [u8; 256] {
    let mut table = [0; 256];
    let mut group = 0;
    while group < groups.len() {
        let letters = groups[group].as_bytes();
        let mut at = 0;
        while at < letters.len() {
            table[letters[at] as usize] |= 1 << group;
            table[letters[at].to_ascii_uppercase() as usize] |= 1 << group;
            at += 1;
        }
        group += 1;
    }
    table
}

pub fn credential_marker(text: &str) -> bool {
    let [first, second, third] = &MARKER_STARTS;
    let starts = text.as_bytes().windows(3).enumerate().filter(|(_, next)| first[usize::from(next[0])] & second[usize::from(next[1])] & third[usize::from(next[2])] != 0);
    starts.map(|(at, _)| at).any(|at| key_at(text, at) || secret_at(text, at) || token_at(text, at))
}

fn after_word<'a>(text: &'a str, at: usize, word: &str) -> Option<&'a str> {
    let end = at + word.len();
    text.as_bytes().get(at..end).filter(|found| found.eq_ignore_ascii_case(word.as_bytes())).and_then(|_| text.get(end..))
}

fn ends_escaped(text: &str, escapes: &[u8]) -> bool {
    matches!(text.as_bytes(), [.., b'\\', last] if escapes.contains(&last.to_ascii_lowercase()))
}

fn key_at(text: &str, at: usize) -> bool {
    KEY_PREFIXES.iter().any(|prefix| after_word(text, at, prefix).is_some()) && (!text[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) || ends_escaped(&text[..at], b"nrt"))
}

fn secret_at(text: &str, at: usize) -> bool {
    let before = &text[..at];
    SECRET_FIELDS.iter().filter_map(|field| after_word(text, at, field)).any(|rest| {
        let rest = rest.strip_prefix(['s', 'S']).unwrap_or(rest);
        let tail = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']);
        tail.starts_with([':', '=', '>'])
            || before.ends_with('-') && (rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(['"', '\'']) || tail.starts_with(','))
            || before.ends_with('"') && rest.starts_with('"')
            || after_word(rest, 0, " is ").is_some()
    })
}

fn token_at(text: &str, at: usize) -> bool {
    let Some(rest) = after_word(text, at, "token") else { return false };
    let before = &text[..at];
    if let Some(prefix) = before.strip_suffix("--") {
        if !prefix.is_empty() && !prefix.ends_with([' ', '\t', '\n', '"', '\'']) && !ends_escaped(prefix, b"nt") {
            return false;
        }
        let argument = rest.strip_prefix("\",\"").filter(|_| prefix.ends_with("[\"") || prefix.ends_with(",\""));
        let value = rest.strip_prefix('=').or_else(|| rest.strip_prefix(char::is_whitespace)).or_else(|| after_word(rest, 0, "\\t")).or(argument).unwrap_or_default();
        let value = value.trim_start_matches([' ', '\t', '\\', '"', '\'', '}', ']', ',']);
        return !value.is_empty() && !value.starts_with(['$', '<', '-']);
    }
    if before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-')) && !ends_escaped(before, b"nt") {
        return false;
    }
    let Some(value) = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']).strip_prefix([':', '=']) else { return false };
    let literal = value.trim_start().trim_start_matches('\\');
    let Some(quote @ ('"' | '\'')) = literal.chars().next() else { return false };
    let Some((key, _)) = literal[1..].split_once(quote) else { return false };
    let key = key.trim_end_matches('\\');
    key.len() >= 16 && !key.contains(char::is_whitespace) && key.bytes().any(|b| b.is_ascii_alphabetic()) && key.bytes().any(|b| b.is_ascii_digit())
}

pub fn review_target(args: &str) -> bool {
    let args = args.trim();
    args.is_empty()
        || args.strip_prefix("--base ").is_some_and(|branch| !branch.trim().is_empty() && branch.len() <= 255 && !branch.trim().starts_with('-') && !branch.trim().contains(|c: char| c.is_whitespace() || c.is_control()) && !credential_marker(branch))
        || args.strip_prefix("--commit ").is_some_and(|sha| (7..=64).contains(&sha.len()) && sha.bytes().all(|c| c.is_ascii_hexdigit()))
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandHelp {
    pub name: String,
    pub description: String,
    pub hint: String,
}

pub fn kimi_command_name(name: &str) -> bool {
    valid_claude_name(name)
        && !name.starts_with("__")
        && !matches!(name.to_ascii_lowercase().as_str(), "login" | "logout" | "exit" | "quit" | "upgrade" | "update" | "web" | "server" | "model" | "new" | "sessions" | "resume" | "fork" | "yolo" | "auto" | "plan" | "permission" | "settings" | "editor" | "theme")
}

pub fn opencode_command_name(name: &str) -> bool {
    valid_claude_name(name)
        && !name.starts_with("__")
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "compact"
                | "autocompact"
                | "undo"
                | "redo"
                | "revert"
                | "unrevert"
                | "share"
                | "unshare"
                | "connect"
                | "disconnect"
                | "quit"
                | "exit"
                | "stop"
                | "login"
                | "logout"
                | "auth"
                | "models"
                | "sessions"
                | "fork"
                | "init-server"
                | "upgrade"
                | "update"
                | "restart"
                | "terminal"
                | "editor"
                | "tui"
                | "permissions"
        )
}

pub fn confirmed_slash_invocation(provider: crate::event::ProviderKind, text: &str) -> Option<&str> {
    use crate::event::ProviderKind;
    match provider {
        ProviderKind::Claude => claude_slash_invocation(text),
        p if p.is_opencode() => claude_slash_name(text).filter(|name| opencode_command_name(name) && !text.contains(['\0', '\u{1e}', '\u{1f}'])),
        ProviderKind::Kimi => claude_slash_name(text).filter(|name| kimi_command_name(name) && !text.contains(['\0', '\u{1e}', '\u{1f}'])),
        ProviderKind::Qwen => claude_slash_name(text).filter(|name| matches!(*name, "compact" | "review") && text.trim() == format!("/{name}")),
        ProviderKind::Antigravity if claude_slash_name(text) == Some("usage") => (text.trim() == "/usage").then_some("usage"),
        ProviderKind::Antigravity | ProviderKind::Acp(_) => claude_slash_name(text).filter(|name| acp_slash_allowed(name) && !text.contains(['\0', '\u{1e}', '\u{1f}'])),
        ProviderKind::ZCode => claude_slash_name(text).filter(|name| matches!(*name, "compact" | "clear") && text.trim() == format!("/{name}")),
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
    pub opencode_agent: Option<String>,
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
    Auto,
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

#[cfg(test)]
mod tests;
