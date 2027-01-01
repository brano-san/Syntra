use crate::target::Target;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub local: Vec<Local>,
    pub instructions: Vec<Instruction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instruction {
    pub target: Target,
    pub agent: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Local {
    pub target: Target,
    pub port: u16,
    pub minutes: Option<u16>,
}

impl Preferences {
    pub fn endpoint(&self, target: &Target) -> Local {
        self.local.iter().find(|x| &x.target == target).cloned().unwrap_or_else(|| Local { target: target.clone(), port: 0, minutes: None })
    }
    pub fn instruction(&self, target: &Target, agent: Option<&str>) -> Option<&str> {
        self.instructions.iter().find(|x| &x.target == target && x.agent == agent.unwrap_or_default() && x.text.len() <= 4096 && !x.text.is_empty()).map(|x| x.text.as_str())
    }
}

pub fn local_model(id: &str) -> Option<&str> {
    let name = id.strip_prefix("ollama/")?;
    valid_name(name).then_some(name)
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 240
        && name.split('/').all(|part| !part.is_empty() && part.as_bytes()[0].is_ascii_alphanumeric() && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':')))
        && !name.to_ascii_lowercase().ends_with(":cloud")
        && !name.to_ascii_lowercase().ends_with("-cloud")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Task {
    Scan,
    Start,
    Load(String, Option<u16>),
    Keep(String, Option<u16>),
    Unload(String),
    Pull(String),
    Remove(String, String),
}

impl Task {
    pub fn operation_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::Pull(_) => 3600,
            Self::Load(..) | Self::Keep(..) => 300,
            Self::Unload(_) | Self::Remove(..) => 60,
            Self::Scan | Self::Start => 10,
        })
    }

    pub fn exclusive(&self) -> bool {
        !matches!(self, Self::Scan | Self::Start | Self::Keep(..))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub digest: String,
    pub bytes: u64,
    pub memory: Option<Memory>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    pub size: u64,
    pub vram: u64,
    pub context: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub port: u16,
    pub version: Option<String>,
    pub models: Vec<Model>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    Offline,
    Invalid,
    Unavailable,
    Busy,
    Changed,
    Failed,
    Unknown,
    Foreign,
    TooLarge,
}

pub type Report = Result<Inventory, Failure>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    Inspect,
    Restart,
    Mcp { server: String, connect: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub version: String,
    pub agents: Vec<String>,
    pub mcp: Vec<(String, String)>,
    pub integrations: usize,
    pub models: usize,
}

pub fn integration_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.as_bytes()[0].is_ascii_alphanumeric() && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
