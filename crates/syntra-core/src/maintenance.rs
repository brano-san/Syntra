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

pub fn codex_supports_177(version: &str) -> bool {
    version.strip_prefix("0.177.").and_then(|patch| patch.parse::<u32>().ok()).is_some_and(|patch| patch >= 4)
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
    Inspect,
    Install(Installer, String),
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
    pub const ALL: [Self; 3] = [Self::Official, Self::WinGet, Self::Npm];

    pub fn command(self, provider: ProviderKind, windows: bool) -> Option<&'static str> {
        match (self, provider, windows) {
            (Self::Official, ProviderKind::Codex, true) => Some("irm https://chatgpt.com/codex/install.ps1 | iex"),
            (Self::Official, ProviderKind::Claude, true) => Some("irm https://claude.ai/install.ps1 | iex"),
            (Self::Official, ProviderKind::Codex, false) => Some("curl -q -fsSL --proto =https https://chatgpt.com/codex/install.sh | sh"),
            (Self::Official, ProviderKind::Claude, false) => Some("curl -q -fsSL --proto =https https://claude.ai/install.sh | bash"),
            (Self::WinGet, ProviderKind::Codex, true) => Some("winget install --id OpenAI.Codex --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::WinGet, ProviderKind::Claude, true) => Some("winget install --id Anthropic.ClaudeCode --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::Npm, ProviderKind::Claude | ProviderKind::Codex, _) => provider.install_command(),
            _ => None,
        }
    }
}

pub fn desktop_url(provider: ProviderKind) -> Option<&'static str> {
    match provider {
        ProviderKind::Claude => Some("https://claude.com/download"),
        ProviderKind::Codex => Some("https://developers.openai.com/codex/app/"),
        ProviderKind::Acp(_) => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub desktop: bool,
    pub locations: Vec<(String, bool)>,
    pub commands: Vec<(Installer, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallProgress {
    Started,
    Downloading,
    CheckingPackage,
    Extracting,
    Applying,
    Installed,
    Diagnostic(InstallCause),
    Exit(Option<i32>),
}

impl InstallProgress {
    pub const LIMIT: usize = 12;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallError {
    Launch(Option<i32>),
    Failed { code: Option<i32>, cause: InstallCause },
    TimedOut,
    Changed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallCause {
    #[default]
    Unknown,
    Network,
    Elevation,
    Cancelled,
    Tool,
}
