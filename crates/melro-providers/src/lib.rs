use melro_core::command::{AgentCommand, SessionSpec};
use melro_core::event::{AgentEvent, ProviderKind, Scope};
use melro_core::ids::{ConnectionId, SessionId};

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

#[derive(Debug, Default)]
pub struct Outbox {
    pub events: Vec<Routed>,
    pub account: Vec<AgentEvent>,
    pub lines: Vec<Line>,
}

#[derive(Debug)]
pub struct Routed {
    pub session: SessionId,
    pub scope: Scope,
    pub event: AgentEvent,
}

#[derive(Debug)]
pub struct Line {
    pub session: Option<SessionId>,
    pub urgent: bool,
    pub bytes: Vec<u8>,
}

impl Outbox {
    pub fn emit(&mut self, session: SessionId, scope: Scope, event: AgentEvent) {
        self.events.push(Routed { session, scope, event });
    }

    pub fn write(&mut self, session: Option<SessionId>, urgent: bool, bytes: Vec<u8>) {
        self.lines.push(Line { session, urgent, bytes });
    }
}

pub trait Adapter: Send {
    fn provider(&self) -> ProviderKind;
    fn sharing(&self) -> Sharing;
    fn connection(&self) -> ConnectionId;
    fn launch(&self) -> LaunchPlan;
    fn started(&mut self, now_ms: i64, out: &mut Outbox);
    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox);
    fn detach(&mut self, session: SessionId, out: &mut Outbox);
    fn command(&mut self, now_ms: i64, session: SessionId, command: AgentCommand, out: &mut Outbox);
    fn refresh_account(&mut self, now_ms: i64, out: &mut Outbox);
    fn line(&mut self, now_ms: i64, line: &[u8], out: &mut Outbox);
    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox);
    fn is_idle(&self) -> bool;
}
