use crate::event::ProviderKind;
use serde::{Deserialize, Serialize};

pub const NPM_STAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct InstallTools {
    pub npm: bool,
    pub winget: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Method {
    Npm,
    Native,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Issue {
    Version,
    Network,
    Channel,
    Manual,
    Changed,
    Update,
    Verification,
    NpmDownload,
    NpmTimeout { prefix: String },
    NpmInterrupted { prefix: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NpmRepair {
    pub target: crate::target::Target,
    pub provider: ProviderKind,
    pub prefix: String,
    pub version: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub executable: String,
    pub provider: ProviderKind,
    pub method: Method,
    pub installed: String,
    pub latest: String,
    pub channel: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub executable: String,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub method: Method,
    pub channel: Option<String>,
    pub issue: Option<Issue>,
    pub ticket: Option<Ticket>,
}

impl Report {
    pub fn available(&self) -> bool {
        let installed = self.installed.as_deref().and_then(version);
        let latest = self.latest.as_deref().and_then(version);
        matches!((installed, latest), (Some(old), Some(new)) if old < new)
    }
}

pub fn version(text: &str) -> Option<[u32; 3]> {
    let mut fields = text.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = fields.next()?;
        if part.len() > 1 && part.starts_with('0') || !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    fields.next().is_none().then_some(numbers)
}
