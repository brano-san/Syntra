pub mod acp;
pub use acp::antigravity;
pub mod claude;
pub mod codex;
mod diagnostic;
mod images;
mod instant;
pub mod history;
pub mod opencode;
pub use acp::kimi;
pub mod qwen;
pub mod zcode;

use syntra_core::command::{AgentCommand, SessionSpec, WorkerRun};
use syntra_core::event::{AgentEvent, DisconnectReason, ProviderKind, Scope, TurnOutcome};
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use std::fmt;

fn hidden_text(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::String(s) => s.contains(['\u{1e}', '\u{1f}']),
        Value::Array(values) => values.iter().any(hidden_text),
        Value::Object(fields) => fields.iter().any(|(key, value)| key.contains(['\u{1e}', '\u{1f}']) || hidden_text(value)),
        _ => false,
    }
}

fn credential(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["bearer ", "authorization", "cookie", "sk-", "password", "access_token", "refresh_token", "client_secret"].iter().any(|word| text.contains(word))
}

pub fn valid_prompt_suggestion(text: &str) -> bool {
    if text.chars().nth(320).is_some() {
        return false;
    }
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("<none>")
        && !trimmed.starts_with(['/', '!', '$', '@', '#', '>', '`'])
        && !text.contains(|c: char| {
            c.is_control()
                || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
                || matches!(c, '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
        })
        && !credential(trimmed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, Option<String>)>,
    pub cwd: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    PerSession,
    PerTarget,
}

pub enum AccountCheck {
    Pending,
    Verified,
    Invalidated(DisconnectReason),
}

#[derive(Default)]
pub struct Outbox {
    pub opencode_inventory: Option<opencode::Inventory>,
    pub qwen_inventory: Option<syntra_core::records::QwenInventory>,
    pub qwen_workspace: Option<(SessionId, syntra_core::records::QwenInventory)>,
    pub opencode_receipts: Vec<(SessionId, ApprovalId, bool)>,
    pub opencode_control: Option<(u64, Option<syntra_core::opencode::Server>)>,
    pub opencode_history: Option<(u64, Option<opencode::History>)>,
    pub qwen_cursor: Option<(SessionId, syntra_core::session::QwenCursor)>,
    pub qwen_vote: Option<(SessionId, ApprovalId, syntra_core::event::ApprovalResolution)>,
    pub codex_deprecations: Vec<(String, Option<String>)>,
    pub account_required: Option<bool>,
    pub auth_methods: Option<Vec<(String, String)>>,
    pub retrying: bool,
    pub version: Option<String>,
    pub title: Option<(SessionId, String)>,
    pub command_help: Option<(SessionId, Vec<syntra_core::command::CommandHelp>)>,
    pub confirmed_input: Vec<(SessionId, ApprovalId)>,
    pub numbered_turns: Vec<(SessionId, NativeId, u64)>,
    pub unmaterialized_session: Option<(SessionId, NativeId)>,
    pub events: Vec<Routed>,
    pub account: Vec<AgentEvent>,
    pub account_check: Option<AccountCheck>,
    pub lines: Vec<Line>,
    pub withdrawn: Vec<ReplyKey>,
    pub sample: Option<codex::sample::Frame>,
    pub prompt_suggestion: Option<(SessionId, NativeId, String)>,
}

impl fmt::Debug for Outbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outbox").field("events", &self.events).field("account", &self.account).field("lines", &self.lines).field("sample", &self.sample).field("prompt_suggestion", &self.prompt_suggestion.is_some()).finish()
    }
}

#[derive(Debug)]
pub struct Routed {
    pub session: SessionId,
    pub scope: Scope,
    pub event: AgentEvent,
}

#[derive(PartialEq, Eq)]
pub enum ReplyKey {
    OpenCode(serde_json::Value),
    Qwen(String),
    ZCode(serde_json::Value),
    Acp(serde_json::Value),
    Claude(serde_json::Value),
    Codex { thread: String, rpc: serde_json::Value },
}

pub struct Line {
    pub session: Option<SessionId>,
    pub message: Option<NativeId>,
    pub approval: Option<(ApprovalId, ReplyKey)>,
    pub slash: Option<String>,
    pub only_during: Option<NativeId>,
    pub scope: Scope,
    pub stop: Option<WorkerRun>,
    rpc: Option<i64>,
    pub urgent: bool,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { session, message, only_during, urgent, bytes, .. } = self;
        write!(f, "Line({session:?}, {message:?}, {only_during:?}, urgent: {urgent}, {} bytes)", bytes.len())
    }
}

impl Outbox {
    pub fn emit(&mut self, session: SessionId, scope: Scope, event: AgentEvent) {
        if self.events.capacity() == 0 {
            self.events.reserve_exact(1);
        }
        self.events.push(Routed { session, scope, event });
    }

    pub fn write(&mut self, session: Option<SessionId>, bytes: Vec<u8>) {
        self.lines.push(Line { session, message: None, approval: None, slash: None, only_during: None, scope: Scope::Foreground, stop: None, urgent: false, rpc: None, bytes });
    }

    pub fn write_message(&mut self, session: SessionId, message: NativeId, during: Option<NativeId>, bytes: Vec<u8>) {
        self.lines.push(Line { session: Some(session), message: Some(message), approval: None, slash: None, only_during: during, scope: Scope::Foreground, stop: None, urgent: false, rpc: None, bytes });
    }

    fn write_slash(&mut self, session: SessionId, message: Option<NativeId>, name: &str, bytes: Vec<u8>) {
        self.lines.push(Line { session: Some(session), message, approval: None, slash: Some(name.into()), only_during: None, scope: Scope::Foreground, stop: None, urgent: false, rpc: None, bytes });
    }

    pub fn write_urgent(&mut self, session: SessionId, during: Option<NativeId>, bytes: Vec<u8>) {
        self.write_scoped(session, Scope::Foreground, during, None, bytes);
    }

    fn write_scoped(&mut self, session: SessionId, scope: Scope, during: Option<NativeId>, approval: Option<(ApprovalId, ReplyKey)>, bytes: Vec<u8>) {
        self.lines.push(Line { session: Some(session), message: None, approval, slash: None, only_during: during, scope, stop: None, urgent: true, rpc: None, bytes });
    }

    fn write_stop(&mut self, session: SessionId, stop: WorkerRun, bytes: Vec<u8>) {
        self.lines.push(Line { session: Some(session), message: None, approval: None, slash: None, only_during: None, scope: Scope::Foreground, stop: Some(stop), urgent: true, rpc: None, bytes });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unread {
    pub unknown: u64,
    pub malformed: u64,
}

pub trait Adapter: Send {
    fn history() -> history::Capability
    where
        Self: Sized;
    fn account_tag(&self) -> Option<u64> {
        None
    }
    fn continuation_account(&self) -> Option<u64> {
        None
    }
    fn account_unconfirmed(&self) -> bool {
        false
    }
    fn legacy_account_tag(&self) -> Option<u64> {
        None
    }
    fn provider(&self) -> ProviderKind;
    fn sharing(&self) -> Sharing;
    fn connection(&self) -> ConnectionId;
    fn set_prompt_suggestions(&mut self, _enabled: bool) {}
    fn prompt_suggestions_enabled(&self) -> bool {
        false
    }
    fn launch(&self) -> LaunchPlan;
    fn set_worker_run_floor(&mut self, _session: SessionId, _prior: u32) {}
    fn set_probe_cwd(&mut self, _cwd: &str) {}
    fn qwen_recovery(&mut self, _history: &syntra_core::records::SessionHistory) {}
    fn started(&mut self, now_ms: i64, out: &mut Outbox);
    fn written(&mut self, _message: &NativeId, _out: &mut Outbox) {}
    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox);
    fn detach(&mut self, session: SessionId, out: &mut Outbox);
    fn discard(&mut self, _line: &Line) {}
    fn reopen_discarded(&mut self, _out: &mut Outbox) {}
    fn slash_revision(&self) -> u64 {
        0
    }
    fn supports_slash(&self, _name: &str) -> bool {
        false
    }
    fn session_slash_revision(&self, _session: SessionId) -> u64 {
        self.slash_revision()
    }
    fn session_supports_slash(&self, _session: SessionId, name: &str) -> bool {
        self.supports_slash(name)
    }
    fn stage_session_media(&mut self, _session: SessionId, message: NativeId, media: Vec<(syntra_core::target::TargetPath, Vec<u8>)>) {
        self.stage_media(message, media);
    }
    fn stage_media(&mut self, _message: NativeId, _media: Vec<(syntra_core::target::TargetPath, Vec<u8>)>) {}
    fn command(&mut self, now_ms: i64, session: SessionId, command: AgentCommand, out: &mut Outbox);
    fn opencode_recovery(&mut self, _session: SessionId, _message: NativeId) {}
    fn opencode_control(&mut self, _request: u64, _action: syntra_core::opencode::Control, _out: &mut Outbox) {}
    fn opencode_history(&mut self, _query: opencode::Query, _out: &mut Outbox) {}
    fn refresh_models(&mut self, _out: &mut Outbox) {}
    fn refresh_context(&mut self, _session: SessionId, _out: &mut Outbox) -> bool {
        false
    }
    fn probe_turn(&mut self, _session: SessionId, _turn: &NativeId, _out: &mut Outbox) {}
    fn retry_interrupt(&mut self, _session: SessionId, _turn: &NativeId) {}
    fn refresh_account(&mut self, now_ms: i64, out: &mut Outbox);
    fn abandon_refresh(&mut self) {}
    fn line(&mut self, now_ms: i64, line: &[u8], out: &mut Outbox);
    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox);
    fn answered_elsewhere(&self, _session: SessionId, _message: &NativeId, _turn: &NativeId) -> bool {
        false
    }
    fn unanswered_end(&self, _session: SessionId, _message: &NativeId) -> Option<(NativeId, TurnOutcome)> {
        None
    }
    fn forget_reply(&mut self, _session: SessionId, _message: &NativeId) {}
    fn response_deadline(&self) -> Option<std::time::Instant> {
        None
    }
    fn expire_response(&mut self, _now: std::time::Instant, _out: &mut Outbox) {}
    fn is_idle(&self) -> bool;
    fn unread(&self) -> Unread {
        Unread::default()
    }
}

#[cfg(test)]
mod tests;
