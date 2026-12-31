use syntra_core::event::{Capabilities, ModelInfo, ProviderKind};
use syntra_core::ids::ConnectionId;
pub use syntra_core::records::*;
use syntra_core::target::{Target, TargetFacts};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    pub cpu_percent: Option<u8>,
    pub ram_mb: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessUsage {
    pub total: Resources,
    pub syntra: Resources,
    pub agents: Vec<(ProviderKind, Resources)>,
    pub processes: Vec<(ProviderKind, ConnectionId, Resources)>,
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HostStatus {
    Idle,
    Connecting,
    Ready(TargetFacts),
    Lost { reason: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderSetup {
    Unknown,
    Checking,
    Ready { executable: String, version: Option<String>, models: Vec<ModelInfo>, capabilities: Capabilities },
    SignedOut { executable: String, command: String, version: Option<String> },
    Missing { searched: String, tools: Option<syntra_core::maintenance::InstallTools> },
    Desktop { reason: String },
    Incompatible { reason: String },
    Foreign { found: String, tools: Option<syntra_core::maintenance::InstallTools> },
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: Target,
    pub provider: ProviderKind,
}
