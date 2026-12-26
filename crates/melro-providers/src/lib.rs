use melro_core::command::{AgentCommand, SessionSpec};
use melro_core::event::{AgentEvent, ProviderKind};
use melro_core::ids::SessionId;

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
    pub events: Vec<(SessionId, AgentEvent)>,
    pub account: Vec<AgentEvent>,
    pub lines: Vec<Vec<u8>>,
}

pub trait Adapter: Send {
    fn provider(&self) -> ProviderKind;
    fn sharing(&self) -> Sharing;
    fn launch(&self) -> LaunchPlan;
    fn started(&mut self, out: &mut Outbox);
    fn attach(&mut self, session: SessionId, spec: SessionSpec, out: &mut Outbox);
    fn detach(&mut self, session: SessionId, out: &mut Outbox);
    fn command(&mut self, session: SessionId, command: AgentCommand, out: &mut Outbox);
    fn refresh_account(&mut self, out: &mut Outbox);
    fn line(&mut self, line: &[u8], out: &mut Outbox);
    fn exited(&mut self, code: Option<i32>, stderr_tail: &str, out: &mut Outbox);
}
