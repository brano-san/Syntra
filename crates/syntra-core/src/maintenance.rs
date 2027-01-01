use crate::event::{AcpAgent, ModelInfo, ProviderKind, QuotaObservation};
use crate::phrase;
use serde::{Deserialize, Serialize};

pub const NPM_STAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug)]
pub enum Feed {
    Codex,
    Claude,
    Antigravity,
    ZCode,
    OpenCode,
    Registry(&'static str),
    Package(&'static str, &'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct CliSupport {
    pub minimum: &'static str,
    pub feed: Feed,
}

pub fn supported_opencode_version(text: &str) -> bool {
    let provider = ProviderKind::Acp(AcpAgent::OpenCode);
    version(text).is_some() && !provider.cli_below_minimum(text)
}

impl ProviderKind {
    pub fn update_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::ZCode => "ZCode CLI",
            _ => self.display_name(),
        }
    }

    pub fn cli_support(self) -> CliSupport {
        let (minimum, feed) = match self {
            Self::Codex => ("0.177.4", Feed::Codex),
            Self::Claude => ("2.1.347", Feed::Claude),
            Self::ZCode => ("0.18.4", Feed::ZCode),
            Self::Antigravity => ("1.6.7", Feed::Antigravity),
            Self::Acp(agent) => match agent {
                AcpAgent::OpenCode => ("2.7.0", Feed::OpenCode),
                AcpAgent::Qwen => ("0.36.0", Feed::Package("@qwen-code/qwen-code", "qwen")),
                AcpAgent::Kimi => ("2.12.0", Feed::Package("@moonshot-ai/kimi-code", "kimi")),
                AcpAgent::Vibe => ("3.2.8", Feed::Registry("mistral-vibe")),
                AcpAgent::Devin => ("3000.18.13", Feed::Registry("devin")),
                AcpAgent::Grok => ("1.0.122", Feed::Registry("grok-build")),
                AcpAgent::Mimo => ("0.1.18", Feed::Package("@mimo-ai/cli", "mimo")),
                AcpAgent::MiniMax => ("0.9.3", Feed::Registry("minimax-code")),
                AcpAgent::DeepSeek => ("0.4.0-rc.1", Feed::Package("@deepseek-ai/dsh", "dsh")),
                AcpAgent::Muse => ("1.5.5", Feed::Registry("muse-code")),
            },
        };
        CliSupport { minimum, feed }
    }

    pub fn cli_below_minimum(self, installed: &str) -> bool {
        let minimum = self.cli_support().minimum;
        matches!((cli_version(installed), cli_version(minimum)), (Some(actual), Some(required)) if actual < required)
    }
}

fn cli_version(text: &str) -> Option<([u32; 3], u8, u32)> {
    if let Some(stable) = version(text) {
        return Some((stable, 3, 0));
    }
    let (tag, base, number) = preview_version(text)?;
    let rank = match tag {
        "alpha" => 0,
        "beta" => 1,
        "rc" => 2,
        _ => return None,
    };
    Some((base, rank, number))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AntigravityHealth {
    Ready,
    SignedOut,
    Expired,
    Offline,
    AccessDenied,
    QuotaExhausted,
    Unknown,
    AccountChanged,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AntigravityProbe {
    pub version: String,
    pub process_per_session: bool,
    pub health: AntigravityHealth,
    pub models: Vec<ModelInfo>,
    pub quota: QuotaObservation,
}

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
    pub fn requires_update(&self, provider: ProviderKind) -> bool {
        self.installed.as_deref().is_some_and(|v| provider.cli_below_minimum(v))
    }

    pub fn available(&self) -> bool {
        if self.method == Method::Other && self.ticket.is_none() {
            if let Some((channel, base, number)) = self.installed.as_deref().and_then(preview_version) {
                if self.channel.as_deref() != Some(channel) {
                    return false;
                }
                return self.latest.as_deref().is_some_and(|latest| version(latest).is_some_and(|stable| stable >= base) || preview_version(latest).is_some_and(|(tag, release, revision)| tag == channel && (release, revision) > (base, number)));
            }
        }
        let installed = self.installed.as_deref().and_then(version);
        let latest = self.latest.as_deref().and_then(version);
        matches!((installed, latest), (Some(old), Some(new)) if old < new)
    }
}

pub fn preview_version(text: &str) -> Option<(&'static str, [u32; 3], u32)> {
    let (base, suffix) = text.split_once('-')?;
    let (tag, number) = suffix.split_once('.')?;
    let tag = ["rc", "beta", "alpha"].into_iter().find(|candidate| *candidate == tag)?;
    if number.len() > 1 && number.starts_with('0') || !number.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((tag, version(base)?, number.parse().ok()?))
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
    Version,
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

impl ProviderKind {
    pub fn update_limit(self) -> std::time::Duration {
        std::time::Duration::from_secs(if self == Self::Kimi { 600 } else { 120 })
    }
}

impl Installer {
    pub const ALL: [Self; 3] = [Self::Official, Self::WinGet, Self::Npm];

    pub fn limit(self, provider: ProviderKind) -> std::time::Duration {
        provider.update_limit() + std::time::Duration::from_secs(60)
    }

    pub fn command(self, provider: ProviderKind, windows: bool) -> Option<&'static str> {
        match (self, provider, windows) {
            (Self::Official, ProviderKind::Antigravity, true) => Some("irm https://antigravity.google/cli/install.ps1 | iex"),
            (Self::Official, ProviderKind::Antigravity, false) => Some("curl -q -fsSL --proto =https https://antigravity.google/cli/install.sh | bash"),
            (Self::Official, ProviderKind::Codex, true) => Some("irm https://chatgpt.com/codex/install.ps1 | iex"),
            (Self::Official, ProviderKind::Claude, true) => Some("irm https://claude.ai/install.ps1 | iex"),
            (Self::Official, ProviderKind::Codex, false) => Some("curl -q -fsSL --proto =https https://chatgpt.com/codex/install.sh | sh"),
            (Self::Official, ProviderKind::Claude, false) => Some("curl -q -fsSL --proto =https https://claude.ai/install.sh | bash"),
            (Self::WinGet, ProviderKind::Codex, true) => Some("winget install --id OpenAI.Codex --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::Official, ProviderKind::Kimi, true) => Some("irm https://code.kimi.com/kimi-code/install.ps1 | iex"),
            (Self::Official, ProviderKind::Kimi, false) => Some("curl -q -fsSL --proto =https https://code.kimi.com/kimi-code/install.sh | bash"),
            (Self::WinGet, ProviderKind::Kimi, true) => Some("winget install --id MoonshotAI.KimiCodeCLI --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::Npm, ProviderKind::Kimi, _) => Some("npm install -g @moonshot-ai/kimi-code@latest"),
            (Self::WinGet, ProviderKind::Claude, true) => Some("winget install --id Anthropic.ClaudeCode --exact --source winget --no-upgrade --disable-interactivity"),
            (Self::Npm, _, _) => provider.install_command(),
            _ => None,
        }
    }

    pub fn side_effect(self, provider: ProviderKind, windows: bool) -> Option<&'static str> {
        match (self, provider, windows) {
            (Self::Official, ProviderKind::Kimi, true) => {
                Some(phrase!("If the old Python kimi is on PATH, the installer renames the first copy to kimi-legacy and deletes the others.", "Если в PATH есть старая версия kimi на Python, установщик переименует первую копию в kimi-legacy, а остальные удалит."))
            }
            (Self::WinGet, ProviderKind::Kimi, true) => Some(phrase!("WinGet also installs Git if it is missing.", "WinGet также установит Git, если его нет.")),
            _ => None,
        }
    }
}

pub fn desktop_url(provider: ProviderKind) -> Option<&'static str> {
    match provider {
        ProviderKind::Claude => Some("https://claude.com/download"),
        ProviderKind::Codex => Some("https://developers.openai.com/codex/app/"),
        ProviderKind::ZCode => Some("https://zcode.z.ai/en/docs/install"),
        ProviderKind::Antigravity | ProviderKind::Acp(_) => None,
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

pub fn timestamp(s: &str) -> Option<i64> {
    let n = |start, end| s.get(start..end)?.parse::<i64>().ok();
    let (year, month, day, h, m, sec) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !s.is_ascii() || !matches!(s.as_bytes().get(10), Some(b'T')) || !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=days[month as usize - 1]).contains(&day) || !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return None;
    }
    let leap_days = |y: i64| y / 4 - y / 100 + y / 400;
    let d = (year - 1970) * 365 + leap_days(year - 1) - leap_days(1969) + days[..month as usize - 1].iter().sum::<i64>() + day - 1;
    let suffix = s.get(19..)?;
    let (fraction, offset) = if let Some(f) = suffix.strip_suffix('Z') {
        (f, 0)
    } else {
        let pos = s.len().checked_sub(6)?;
        let sign = match s.as_bytes()[pos] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let (oh, om) = (n(pos + 1, pos + 3)?, n(pos + 4, pos + 6)?);
        if oh >= 24 || om >= 60 || s.as_bytes()[pos + 3] != b':' {
            return None;
        }
        (s.get(19..pos)?, sign * (oh * 60 + om))
    };
    let ms = if fraction.is_empty() {
        0
    } else {
        let digits = fraction.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.bytes().take(3).zip([100, 10, 1]).map(|(b, k)| (b - b'0') as i64 * k).sum()
    };
    Some((((d * 24 + h) * 60 + m - offset) * 60 + sec) * 1000 + ms)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderAccess {
    pub subscription: bool,
    pub others: Vec<String>,
    pub overrides: Vec<String>,
}
