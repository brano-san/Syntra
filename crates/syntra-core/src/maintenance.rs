use crate::event::ProviderKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Method {
    Npm,
    Native,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Issue {
    Version,
    Network,
    Channel,
    Manual,
    Changed,
    Update,
    Verification,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    Install(Installer),
    Update(Box<Ticket>),
    Cancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Installer {
    Official,
    Npm,
    WinGet,
}

impl Installer {
    pub const ALL: [Self; 3] = [Self::Official, Self::Npm, Self::WinGet];

    pub fn command(self, provider: ProviderKind, windows: bool) -> Option<&'static str> {
        match (self, provider, windows) {
            (Self::Official, ProviderKind::Codex, true) => Some("irm https://chatgpt.com/codex/install.ps1 | iex"),
            (Self::Official, ProviderKind::Claude, true) => Some("irm https://claude.ai/install.ps1 | iex"),
            (Self::Official, ProviderKind::Codex, false) => Some("curl -q -fsSL --proto =https https://chatgpt.com/codex/install.sh | sh"),
            (Self::Official, ProviderKind::Claude, false) => Some("curl -q -fsSL --proto =https https://claude.ai/install.sh | bash"),
            (Self::WinGet, ProviderKind::Claude, true) => Some("winget install --id Anthropic.ClaudeCode --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::Npm, ProviderKind::Claude | ProviderKind::Codex, _) => Some(provider.install_command()),
            _ => None,
        }
    }
}
