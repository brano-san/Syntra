use syntra_core::target::TargetFacts;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

pub const MAGIC: [u8; 4] = *b"SYNT";
pub const OLDEST_VERSION: u16 = 1;
pub const COPIES_VERSION: u16 = 11;
pub const ZCODE_VERSION: u16 = 12;
pub const ANTIGRAVITY_VERSION: u16 = 13;
pub const CLI_VERSION: u16 = 14;
pub const OPENCODE_VERSION: u16 = 15;
pub const QWEN_VERSION: u16 = 16;
pub const QWEN_HISTORY_VERSION: u16 = 17;
pub const LOCAL_MODELS_VERSION: u16 = 18;
pub const ACCESS_VERSION: u16 = 19;
pub const NEWEST_VERSION: u16 = ACCESS_VERSION;
pub const MAX_FRAME: usize = 1 << 20;
pub const MAX_CHUNK: usize = 64 << 10;
pub const STDOUT_WINDOW: u32 = 960 << 10;
pub const STDERR_WINDOW: u32 = 64 << 10;
pub const STDIN_WINDOW: u32 = 256 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcessId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RequestId(pub u64);

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Payload(pub Vec<u8>);

impl fmt::Debug for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Payload({} bytes)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cleanup {
    Complete,
    Left(u32),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pipe {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToHost {
    Spawn { process: ProcessId, launch: Launch },
    Stdin { process: ProcessId, bytes: Payload },
    CloseStdin { process: ProcessId },
    Credit { process: ProcessId, pipe: Pipe, bytes: u32 },
    Kill { process: ProcessId, grace_ms: u32 },
    Request { id: RequestId, request: Request },
    Upload { id: RequestId, offset: u64, bytes: Payload },
    Cancel { id: RequestId },
    Ping { nonce: u64 },
    Goodbye { grace_ms: u32 },
    Probe { process: ProcessId, launch: Launch },
}

impl ToHost {
    pub(crate) fn spawning(&self) -> Option<ProcessId> {
        match self {
            Self::Spawn { process, .. } | Self::Probe { process, .. } => Some(*process),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromHost {
    Welcome { facts: TargetFacts },
    Spawned { process: ProcessId, os_pid: u32, executable: String, cwd: String },
    SpawnFailed { process: ProcessId, error: HostError },
    Output { process: ProcessId, pipe: Pipe, bytes: Payload },
    StdinCredit { process: ProcessId, bytes: u32 },
    StdinClosed { process: ProcessId, written: u64 },
    Exited { process: ProcessId, code: Option<i32>, signal: Option<i32>, truncated: bool, cleanup: Cleanup },
    Reply { id: RequestId, result: Result<Reply, HostError> },
    Pong { nonce: u64 },
    Drained { cleanup: Cleanup },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub program: Program,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    Path(String),
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Resolve { launch: Launch },
    Stat { path: String, base: Option<String> },
    Read { path: String, offset: u64, limit: u32 },
    Write { path: String, size: u64, create_new: bool },
    List { path: String, after: Option<String>, limit: u32 },
    Search { root: String, query: String, limit: u32 },
    GitStatus { path: String, limit: u32 },
    GitDiff { path: String, file: Option<String>, limit: u32 },
    FileSuggestions { root: String, query: String, refresh: bool },
    GitChanges { paths: Vec<(String, Option<u64>)>, include_untracked: bool },
    Utility { cwd: String, operation: syntra_core::command::Utility },
    ReadGit { cwd: String, query: syntra_core::git::GitQuery },
    ReviewEdit { cwd: String, edit: Box<syntra_core::git::AgentEdit>, action: syntra_core::git::EditAction },
    ReadImage { root: String, path: String, live: Option<(syntra_core::event::ProviderKind, Option<String>)>, at_ms: i64, offset: u64, expected: Option<ImageStamp> },
    Maintenance { launch: Launch, provider: syntra_core::event::ProviderKind, install: Option<Box<syntra_core::maintenance::Ticket>> },
    ProcessUsage,
    Install { provider: syntra_core::event::ProviderKind, installer: syntra_core::maintenance::Installer },
    InspectInstall(syntra_core::event::ProviderKind),
    ReviewedInstall { provider: syntra_core::event::ProviderKind, installer: syntra_core::maintenance::Installer, preview: String },
    ReadProfileImage { root: String, path: String, live: (syntra_core::event::ProviderKind, Option<String>), login: u64, at_ms: i64, offset: u64, expected: Option<ImageStamp> },
    NpmDownload { launch: Launch, ticket: Box<syntra_core::maintenance::Ticket> },
    PrepareZCodeLogin(Launch),
    ZCodeHistory { launcher: Option<String>, query: ZCodeHistory },
    AntigravityProbe { launch: Launch, executable: String, asked_ms: i64 },
    AntigravityHistory { launcher: Option<String>, query: AntigravityHistory },
    AntigravityIdentity { launch: Launch, executable: String },
    CliVersion { launch: Launch, provider: syntra_core::event::ProviderKind },
    QwenHistory(QwenHistory),
    LocalModels { port: u16, task: syntra_core::opencode::Task },
    ProviderAccess { launch: Launch, provider: syntra_core::event::ProviderKind },
    ProviderHome { provider: syntra_core::event::ProviderKind },
    ProviderLogout { launch: Launch, provider: syntra_core::event::ProviderKind },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QwenHistory {
    Workspaces { launcher: Option<String> },
    Page { scope: QwenWorkspace, query: QwenPage },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QwenWorkspace {
    pub generation: String,
    pub workspace: String,
    pub cwd: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QwenPage {
    Sessions { cursor: Option<String>, archived: bool },
    Transcript { id: String, cursor: Option<String> },
    Turns { id: String, snapshot: Option<String>, start: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AntigravityHistory {
    List { cursor: Option<String> },
    Load { id: String, cwd: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZCodeHistory {
    List { id: Option<String> },
    Messages { id: String, after: Option<String>, limit: u16 },
}

impl Launch {
    pub(crate) fn opencode_native(&self) -> bool {
        matches!(&self.program, Program::Named(name) if name == "opencode" || name == "opencode.exe") && self.args == ["serve", "--hostname", "127.0.0.1", "--port", "0"]
    }

    pub(crate) fn antigravity(&self) -> bool {
        matches!(&self.program, Program::Named(name) if name == "agy" || name == "agy.exe")
    }

    pub(crate) fn kimi(&self) -> bool {
        matches!(&self.program, Program::Named(name) if name == "kimi" || name == "kimi.exe")
    }

    pub(crate) fn kimi_login(&self) -> bool {
        let args = match self.args.as_slice() {
            [script, rest @ ..] if script.ends_with(".mjs") => rest,
            args => args,
        };
        let login = match args {
            [command] => command == "login",
            [command, option, _] => command == "login" && option == "--region",
            _ => false,
        };
        login && self.kimi()
    }

    pub(crate) fn zcode(&self) -> bool {
        matches!(&self.program, Program::Named(name) if name == "zcode" || name == "zcode.exe")
    }
}

impl Request {
    pub(crate) fn needs_antigravity(&self) -> bool {
        use syntra_core::event::ProviderKind::Antigravity;
        match self {
            Self::AntigravityProbe { .. }
            | Self::AntigravityIdentity { .. }
            | Self::AntigravityHistory { .. }
            | Self::Install { provider: Antigravity, .. }
            | Self::ReviewedInstall { provider: Antigravity, .. }
            | Self::Maintenance { provider: Antigravity, .. }
            | Self::InspectInstall(Antigravity) => true,
            Self::Resolve { launch } => launch.antigravity(),
            _ => false,
        }
    }

    pub(crate) fn needs_zcode(&self) -> bool {
        use syntra_core::event::ProviderKind::ZCode;
        match self {
            Self::ZCodeHistory { .. }
            | Self::PrepareZCodeLogin(_)
            | Self::Install { provider: ZCode, .. }
            | Self::ReviewedInstall { provider: ZCode, .. }
            | Self::Maintenance { provider: ZCode, .. }
            | Self::InspectInstall(ZCode)
            | Self::ReadImage { live: Some((ZCode, _)), .. }
            | Self::ReadProfileImage { live: (ZCode, _), .. }
            | Self::Utility { operation: syntra_core::command::Utility::Report { provider: ZCode, .. } | syntra_core::command::Utility::Logout(ZCode), .. } => true,
            Self::Resolve { launch } => launch.zcode(),
            Self::NpmDownload { ticket, .. } => ticket.provider == ZCode,
            _ => false,
        }
    }

    pub(crate) fn needs_copies(&self) -> bool {
        use syntra_core::{command::Utility, git::GitQuery};
        matches!(self, Self::ReadGit { query: GitQuery::Copies, .. } | Self::Utility { operation: Utility::WorktreeBranch(_), .. })
    }

    pub fn requires_npm_protection(&self) -> bool {
        matches!(self, Self::NpmDownload { .. }) || matches!(self, Self::Maintenance { install: Some(ticket), .. } if ticket.method == syntra_core::maintenance::Method::Npm)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Resolved { executable: String, version: Option<String> },
    Stat(FileStat),
    Bytes { bytes: Payload, total: u64 },
    Written { path: String },
    Entries { entries: Vec<DirEntry>, truncated: bool },
    GitStatus(GitStatus),
    Text { text: Arc<str>, truncated: bool },
    FileSuggestions { paths: Vec<String>, truncated: bool },
    GitChanges { index: u32, revision: u64, stats: Option<syntra_core::git::GitStats> },
    GitIdle,
    GitData(syntra_core::git::GitData),
    ImageBytes { bytes: Payload, stamp: ImageStamp },
    Maintenance(Box<syntra_core::maintenance::Report>),
    ProcessUsage(crate::usage::Snapshot),
    Inventory(syntra_core::maintenance::Inventory),
    InstallFailed(syntra_core::maintenance::InstallError),
    InstallProgress(syntra_core::maintenance::InstallProgress),
    NpmDownloaded { prefix: String },
    ZCodeLogin { launcher: String, executable: String, launch: Launch },
    AntigravityProbe(Box<syntra_core::maintenance::AntigravityProbe>),
    AntigravityIdentity(Option<u64>),
    LocalModels(syntra_core::opencode::Report),
    ProviderAccess(syntra_core::maintenance::ProviderAccess),
    ProviderHome(Option<String>),
}

impl FromHost {
    pub(crate) fn for_version(mut self, version: u16) -> Self {
        use syntra_core::git::{GitCoverage, GitData, GitFileKind};
        use syntra_core::maintenance::{Issue, Method};
        if version < 11 {
            if let Self::Reply { result, .. } = &mut self {
                let stats = match result {
                    Ok(Reply::GitChanges { stats: Some(stats), .. }) => stats,
                    Ok(Reply::GitData(GitData::Files(stats))) => stats.as_mut(),
                    Ok(Reply::Maintenance(report)) => {
                        if report.method == Method::Npm && report.ticket.take().is_some() {
                            report.issue = Some(Issue::Manual);
                        }
                        return self;
                    }
                    Ok(Reply::GitData(GitData::Notice(_))) => {
                        *result = Err(HostError::new(HostErrorKind::Unsupported, "invalid or changed Git selection"));
                        return self;
                    }
                    _ => return self,
                };
                if stats.coverage == GitCoverage::IncompleteCounts {
                    stats.coverage = GitCoverage::IncompleteList;
                }
                for file in &mut stats.files {
                    if file.kind != GitFileKind::Text {
                        file.kind = GitFileKind::Binary;
                    }
                }
            }
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageStamp {
    pub id: [u64; 2],
    pub size: u64,
    pub modified_ns: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub path: String,
    pub directory: bool,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub directory: bool,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub root: String,
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changed: Vec<GitChange>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitChange {
    pub path: String,
    pub code: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostError {
    pub kind: HostErrorKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostErrorKind {
    NotFound,
    PermissionDenied,
    AlreadyExists,
    ForeignExecutable,
    TargetMismatch,
    TooLarge,
    Cancelled,
    OutcomeUnknown,
    Unsupported,
    Io,
    CliMissing(syntra_core::maintenance::InstallTools),
    CliForeign(syntra_core::maintenance::InstallTools),
}
