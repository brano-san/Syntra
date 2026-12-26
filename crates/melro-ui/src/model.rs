use melro_core::event::{Capabilities, ModelInfo, ProviderKind};
pub use melro_core::records::*;
use melro_core::target::{Target, TargetFacts};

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
    SignedOut { executable: String, command: String },
    Missing { searched: String },
    Foreign { found: String },
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: Target,
    pub provider: ProviderKind,
}
