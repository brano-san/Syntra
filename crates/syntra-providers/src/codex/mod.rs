mod account;
mod child;
mod approvals;
mod items;
mod rpc;
pub mod sample;
mod slash;
mod shell;
mod skills;
mod threads;
mod usage;
mod workers;

#[cfg(test)]
mod tests;

use crate::{Adapter, LaunchPlan, Outbox, Sharing};
use syntra_core::command::*;
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, ConnectionId, NativeId, SessionId};
use syntra_core::target::Target;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use rpc::{Pending, RpcId};
use threads::{Route, Stream};

const MAX_PENDING: usize = 1024;
const MAX_FORMER: usize = 64;
const MAX_INPUT: usize = 256 << 10;
const MAX_BUFFER: usize = 512 << 10;
const IGNORED_NOTIFICATIONS: &[&str] = &["remoteControl/status/changed", "mcpServer/startupStatus/updated", "turn/diff/updated", "rawResponseItem/completed", "rawResponse/completed", "item/reasoning/textDelta", "item/reasoning/summaryPartAdded", "item/plan/delta"];

#[derive(Default, Clone, Copy, Debug)]
pub struct Diagnostics {
    pub unknown: u64,
    pub deprecated: u64,
    pub malformed: u64,
    pub dropped: u64,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Initial,
    Initializing,
    Ready,
    Closed,
}

struct Session {
    spec: SessionSpec,
    thread: Option<NativeId>,
    queued: Option<Box<AgentCommand>>,
    prior: u32,
    skills: Option<skills::Catalog>,
}

struct ModelDefaults {
    id: String,
    is_default: bool,
    effort: Option<String>,
    supports_fast: bool,
}

pub struct CodexAdapter {
    connection: ConnectionId,
    target: Target,
    phase: Phase,
    next_id: i64,
    pending: HashMap<i64, Pending>,
    sessions: BTreeMap<SessionId, Session>,
    models: Vec<ModelDefaults>,
    streams: HashMap<Arc<str>, Stream>,
    detached: VecDeque<Arc<str>>,
    retired: VecDeque<workers::Retired>,
    child_added: bool,
    earlier: VecDeque<(Arc<str>, threads::Earlier)>,
    buffered: VecDeque<threads::Deferred>,
    buffered_bytes: usize,
    approvals: approvals::Approvals,
    account: account::Account,
    refresh_abandoned: bool,
    owner_epoch: u64,
    terminals_unavailable: bool,
    supports_177: bool,
    supports_steer: bool,
    diagnostics: Diagnostics,
    warned_invalid_response: bool,
}

fn string<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value.get(field)?.as_str()
}

fn field(value: &Value, name: &str) -> Option<String> {
    string(value, name).map(str::to_owned)
}

fn array<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name].as_array().map_or(&[], Vec::as_slice)
}

fn notice(severity: Severity, text: impl Into<String>) -> AgentEvent {
    AgentEvent::Notice { severity, text: text.into(), detail: None }
}

fn reject(out: &mut Outbox, session: SessionId, message: Option<NativeId>, reason: RejectReason, detail: Option<String>) {
    out.emit(session, Scope::Foreground, AgentEvent::CommandRejected { message, reason, detail });
}

fn message_key(command: &AgentCommand) -> Option<NativeId> {
    match command {
        AgentCommand::Send { message, .. } | AgentCommand::Steer { message, .. } | AgentCommand::ConfirmedSlash { message, .. } => Some(message.clone()),
        _ => None,
    }
}

impl CodexAdapter {
    pub fn new(connection: ConnectionId, target: Target) -> Self {
        Self {
            connection,
            target,
            phase: Phase::Initial,
            next_id: 0,
            pending: HashMap::new(),
            sessions: BTreeMap::new(),
            models: Vec::new(),
            streams: HashMap::new(),
            detached: VecDeque::new(),
            retired: VecDeque::new(),
            child_added: false,
            earlier: VecDeque::new(),
            buffered: VecDeque::new(),
            buffered_bytes: 0,
            approvals: Default::default(),
            account: Default::default(),
            refresh_abandoned: false,
            owner_epoch: 0,
            terminals_unavailable: false,
            supports_177: false,
            supports_steer: false,
            diagnostics: Default::default(),
            warned_invalid_response: false,
        }
    }

    pub fn diagnostics(&self) -> Diagnostics {
        self.diagnostics
    }

    fn broadcast(&self, event: AgentEvent, out: &mut Outbox) {
        for &id in self.sessions.keys() {
            out.emit(id, Scope::Foreground, event.clone());
        }
    }

    fn disconnect(&mut self, session: SessionId, reason: DisconnectReason, detail: String, out: &mut Outbox) {
        if let Some(state) = self.sessions.remove(&session) {
            let resumable = state.thread.is_some() || matches!(state.spec.open, Open::Resume(_));
            if let Some(command) = state.queued {
                reject(out, session, message_key(&command), RejectReason::Refused, None);
            }
            let mut threads: Vec<_> = self.retired.iter().filter(|old| old.session == session).map(|old| old.worker.id.0.clone()).collect();
            self.retired.retain(|old| old.session != session);
            if let Some(thread) = &state.thread {
                for known in self.streams.get_mut(&thread.0).map(Stream::known_turns).unwrap_or_default() {
                    self.remember_turn(&thread.0, known);
                }
            }
            self.streams.retain(|thread, stream| {
                if stream.route.session != session {
                    return true;
                }
                threads.push(thread.clone());
                false
            });
            for thread in threads {
                self.forget(thread);
            }
            self.approvals.detach(session, out);
            for pending in self.pending.values_mut().filter(|p| p.session() == Some(session)) {
                if let (Pending::Start(..) | Pending::LateStart(..), Some(thread)) = (&*pending, &state.thread) {
                    *pending = Pending::FormerStart(thread.clone());
                }
            }
            self.pending.retain(|_, p| p.session() != Some(session));
            let mut former: Vec<_> = self.pending.iter().filter_map(|(&id, p)| matches!(p, Pending::FormerStart(_)).then_some(id)).collect();
            former.sort_unstable_by(|a, b| b.cmp(a));
            for id in former.into_iter().skip(MAX_FORMER) {
                self.pending.remove(&id);
            }
            out.emit(session, Scope::Foreground, AgentEvent::Disconnected { reason, detail, resumable });
        }
    }

    fn forget(&mut self, thread: Arc<str>) {
        if self.detached.len() == 4096 {
            self.detached.pop_front();
        }
        self.detached.push_back(thread);
    }

    fn close(&mut self, reason: DisconnectReason, detail: String, out: &mut Outbox) {
        self.phase = Phase::Closed;
        self.pending.clear();
        self.buffered.clear();
        self.buffered_bytes = 0;
        self.approvals = Default::default();
        self.account = Default::default();
        while let Some(&session) = self.sessions.keys().next() {
            self.disconnect(session, reason, detail.clone(), out);
        }
    }
}

impl Adapter for CodexAdapter {
    fn unread(&self) -> crate::Unread {
        crate::Unread { unknown: self.diagnostics.unknown, malformed: self.diagnostics.malformed }
    }

    fn history() -> crate::history::Capability {
        crate::history::Capability::Local { format: crate::history::Format::Codex, resume: crate::history::Resume::NewThread }
    }
    fn account_tag(&self) -> Option<u64> {
        self.account.tag
    }
    fn continuation_account(&self) -> Option<u64> {
        self.account.tag.filter(|_| self.account.verified && self.account.chatgpt && !self.account.stale && !self.account.signed_out)
    }
    fn account_unconfirmed(&self) -> bool {
        self.phase == Phase::Ready && self.account.checked && !self.account.verified && !self.account.stale && !self.account.signed_out
    }
    fn legacy_account_tag(&self) -> Option<u64> {
        self.account.legacy_tag
    }
    fn provider(&self) -> ProviderKind {
        ProviderKind::Codex
    }
    fn sharing(&self) -> Sharing {
        Sharing::PerTarget
    }
    fn connection(&self) -> ConnectionId {
        self.connection
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: "codex".into(), args: vec!["app-server".into()], env: Vec::new(), cwd: self.sessions.values().next().map_or_else(String::new, |s| s.spec.cwd.path.to_string()) }
    }

    fn started(&mut self, _now_ms: i64, out: &mut Outbox) {
        if self.phase != Phase::Initial {
            return;
        }
        self.phase = Phase::Initializing;
        out.account_check = Some(crate::AccountCheck::Pending);
        let params = json!({
            "clientInfo":{"name":"syntra","title":"Syntra","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,"optOutNotificationMethods":IGNORED_NOTIFICATIONS}
        });
        self.call(Pending::Initialize, "initialize", params, out);
    }

    fn set_worker_run_floor(&mut self, session: SessionId, prior: u32) {
        if let Some(slot) = self.sessions.get_mut(&session) {
            slot.prior = prior;
        }
    }

    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox) {
        if self.sessions.contains_key(&session) {
            reject(out, session, None, RejectReason::Busy, None);
            return;
        }
        if spec.cwd.target != self.target || self.phase == Phase::Closed {
            let reason = if self.phase == Phase::Closed { DisconnectReason::ProcessExited } else { DisconnectReason::TargetMismatch };
            out.emit(session, Scope::Foreground, AgentEvent::Disconnected { reason, detail: String::new(), resumable: matches!(spec.open, Open::Resume(_)) });
            return;
        }
        self.sessions.insert(session, Session { spec, thread: None, queued: None, skills: None, prior: 0 });
        if self.phase == Phase::Ready {
            self.open(session, out);
        }
    }

    fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        let mut threads: Vec<_> = self.streams.iter().filter(|(_, s)| s.route.session == session).map(|(id, _)| id.clone()).collect();
        for p in self.pending.values_mut() {
            if let Pending::CheckFork(id, _, result) = p {
                if *id == session {
                    if let Some(thread) = string(&result["thread"], "id") {
                        threads.push(thread.into());
                    }
                }
            }
            if matches!(p,Pending::Open(id) if *id==session) {
                *p = Pending::Detached(session);
            }
        }
        self.disconnect(session, DisconnectReason::Requested, String::new(), out);
        for thread in threads {
            self.unsubscribe(session, &thread, out);
        }
    }

    fn answered_elsewhere(&self, session: SessionId, message: &NativeId, turn: &NativeId) -> bool {
        let Some(thread) = self.sessions.get(&session).and_then(|s| s.thread.as_ref()) else { return false };
        self.streams.get(&thread.0).and_then(|stream| stream.starting.as_ref()).is_some_and(|start| start.message == *message && start.answered.contains(turn))
    }

    fn unanswered_end(&self, session: SessionId, message: &NativeId) -> Option<(NativeId, TurnOutcome)> {
        let thread = self.sessions.get(&session)?.thread.as_ref()?;
        let stream = self.streams.get(&thread.0)?;
        let starting = stream.starting.as_ref().filter(|start| start.message == *message)?;
        stream.closed.iter().rev().find_map(|turn| starting.completions.get(&turn.0).map(|(outcome, _)| (turn.clone(), outcome.clone())))
    }

    fn forget_reply(&mut self, session: SessionId, message: &NativeId) {
        for pending in self.pending.values_mut() {
            if matches!(pending, Pending::Start(id, key) if *id == session && key == message) {
                *pending = Pending::LateStart(session, message.clone());
            }
        }
        for stream in self.streams.values_mut().filter(|s| s.starting.as_ref().is_some_and(|start| start.message == *message)) {
            stream.starting = None;
        }
    }

    fn probe_turn(&mut self, session: SessionId, turn: &NativeId, out: &mut Outbox) {
        let Some(thread) = self.sessions.get(&session).and_then(|s| s.thread.clone()) else { return };
        if self.streams.get(&thread.0).is_some_and(|s| s.active.as_ref() == Some(turn)) {
            let params = json!({"threadId":thread,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"});
            self.call(Pending::Probe(session, thread, turn.clone()), "thread/turns/list", params, out);
        }
    }

    fn retry_interrupt(&mut self, session: SessionId, turn: &NativeId) {
        self.pending.retain(|_, p| !matches!(p, Pending::Interrupt(id, t) | Pending::Probe(id, _, t) if *id == session && t == turn));
    }

    fn discard(&mut self, line: &crate::Line) {
        if let Some(rpc) = line.rpc {
            self.pending.remove(&rpc);
        }
    }

    fn command(&mut self, _now_ms: i64, session: SessionId, command: AgentCommand, out: &mut Outbox) {
        let Some(state) = self.sessions.get_mut(&session) else {
            reject(out, session, message_key(&command), RejectReason::StaleConnection, None);
            return;
        };
        if state.queued.is_some() && matches!(command, AgentCommand::Send { .. } | AgentCommand::Compact) {
            reject(out, session, message_key(&command), RejectReason::Busy, None);
            return;
        }
        let needs_models = matches!(&command, AgentCommand::Send { settings, .. } if settings.fast || settings.effort.is_none()) && self.pending.values().any(|pending| matches!(pending, Pending::Models(..)));
        let Some(thread) = state.thread.clone().filter(|_| !needs_models) else {
            if !matches!(command, AgentCommand::Send { .. }) || state.thread.as_ref().and_then(|id| self.streams.get(&id.0)).is_some_and(Stream::busy) {
                reject(out, session, message_key(&command), RejectReason::Busy, None);
            } else {
                state.queued = Some(Box::new(command));
            }
            return;
        };
        self.dispatch(session, thread, command, out);
    }

    fn refresh_models(&mut self, out: &mut Outbox) {
        if self.phase == Phase::Ready && !self.account.stale && !self.account.signed_out && !self.pending.values().any(|p| matches!(p, Pending::Models(..))) {
            self.call(Pending::Models(Vec::new(), 0), "model/list", json!({}), out);
        }
    }

    fn refresh_account(&mut self, now_ms: i64, out: &mut Outbox) {
        if self.phase == Phase::Ready {
            self.read_account(now_ms, out);
        }
    }

    fn abandon_refresh(&mut self) {
        self.pending.retain(|_, p| !matches!(p, Pending::Limits(_)));
        self.account.deferred = None;
        self.refresh_abandoned = true;
    }

    fn line(&mut self, now_ms: i64, line: &[u8], out: &mut Outbox) {
        if self.phase != Phase::Closed {
            self.child_added = false;
            self.receive(now_ms, line, out);
            if self.child_added && !self.buffered.is_empty() {
                self.replay(out);
            }
        }
    }

    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox) {
        let cause = if self.approvals.secret_sent { None } else { crate::diagnostic::stderr_cause(stderr_tail) };
        let detail = crate::diagnostic::exit("Codex", code, cause);
        self.close(DisconnectReason::ProcessExited, detail, out);
    }

    fn is_idle(&self) -> bool {
        self.sessions.is_empty()
    }
}
