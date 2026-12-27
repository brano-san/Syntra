use syntra_core::command::{Attachment, CommandEnvelope, Open, ProviderSettings};
use syntra_core::document::BlockMeta;
use syntra_core::event::{ImageSource, ProviderKind, Scope};
use syntra_core::ids::{ConnectionId, NativeId, ProjectId, SessionId, WorkspaceId};
use syntra_core::layout::Layout;
use syntra_core::quota::QuotaCache;
use syntra_core::target::{Target, TargetPath};
use syntra_core::session::Batch;
use syntra_core::transcript::{Block, BlockId};
use syntra_core::workers::Workers;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use crate::model::{Draft, HostStatus, Leaf, Project, ProviderSetup, SessionEdit, SessionMeta, Settings, TextPosition, ViewState};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhoneRequest {
    Networks,
    Listen(std::net::Ipv4Addr),
    Confirm(u64),
    Revoke,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum PhoneStatus {
    #[default]
    Off,
    Starting,
    Networks(Vec<std::net::Ipv4Addr>),
    Pairing {
        address: std::net::SocketAddrV4,
        width: usize,
        modules: Arc<[bool]>,
    },
    Verify {
        peer: std::net::Ipv4Addr,
        code: u32,
        request: u64,
    },
    Linked(std::net::Ipv4Addr),
    Expired,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportChat {
    pub session: SessionId,
    pub revision: u64,
    pub blocks: u32,
    pub russian: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportResult {
    Saved(u32),
    Incomplete,
    Exists,
    InvalidPath,
    MissingDirectory,
    Denied,
    DiskFull,
    UnsupportedDestination,
    HistoryRead,
    Busy,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    ExportChat { request: u64, chat: ExportChat, path: PathBuf },
    CancelExport(u64),
    Phone(PhoneRequest),
    OpenDot { connection: ConnectionId, root: TargetPath, rows: u16, cols: u16 },
    DotInput { connection: ConnectionId, input: crate::dot::Input },
    ResizeDot { connection: ConnectionId, rows: u16, cols: u16 },
    CloseDot { connection: ConnectionId },
    SuggestPrompt { session: SessionId, connection: ConnectionId, turn: NativeId },
    Update(syntra_core::update::Request),
    Utility { request: u64, root: TargetPath, provider: ProviderKind, profile: syntra_core::quota::QuotaProfile, operation: syntra_core::command::Utility },
    LoadTurnUsage { session: SessionId, block: BlockId, request: u64 },
    InspectTurn { session: SessionId, block: BlockId, request: u64, native: bool, russian: bool },
    ForkSession(Box<ForkRequest>),
    ReviewSession { parent: SessionId, connection: ConnectionId, request: u64, source: NativeId, profile: syntra_core::quota::QuotaProfile },
    SandboxClaude { session: SessionId, connection: ConnectionId, enforce: bool },
    RestartClaude { session: SessionId, connection: ConnectionId },
    SideAsk { codex: Option<NativeId>, session: SessionId, parent: ConnectionId, request: u64, prompt: Arc<str>, profile: syntra_core::quota::QuotaProfile },
    SideCancel { session: SessionId, request: u64 },
    BrowseImport { request: u64, provider: ProviderKind, target: Target },
    CompareHistory { request: u64, session: SessionId, profile: syntra_core::quota::QuotaProfile },
    ImportOne { request: u64, entry: Arc<syntra_core::history::Preview>, project: ProjectId, workspace: syntra_core::records::Workspace },
    CancelImport { request: u64 },
    WatchGit { roots: Vec<TargetPath>, include_untracked: bool },
    ReadGit { request: u64, root: TargetPath, query: syntra_core::git::GitQuery },
    ReviewEdit { request: u64, session: SessionId, connection: ConnectionId, turn: NativeId, path: String, action: syntra_core::git::EditAction },
    OpenSession { meta: SessionMeta, open: Open },
    Submit(Submission),
    ClaudeSlash { connection: ConnectionId, submission: Submission },
    CheckAttachments { request: u64, target: Target, files: Vec<TargetPath> },
    Enqueue { session: SessionId, item: Arc<syntra_core::records::QueueItem>, during: Option<(ConnectionId, NativeId)> },
    Queue { session: SessionId, message: NativeId, action: QueueAction },
    Agent(CommandEnvelope),
    Reconnect { session: SessionId },
    Recover { session: SessionId, restart: bool },
    ReleaseSession { session: SessionId },
    ConnectTarget { target: Target },
    PrepareCodex { target: Target },
    ReleasePreparedCodex { target: Target },
    RefreshSetup { target: Target },
    RefreshQuota { provider: ProviderKind, target: Target, profile: syntra_core::quota::QuotaProfile, request: u64 },
    LoadIndex { session: SessionId, stream: Scope },
    LoadBlocks { session: SessionId, stream: Scope, blocks: Range<u32> },
    LoadLeaf { session: SessionId, stream: Scope, block: BlockId, leaf: Leaf, from: u64, limit: u32 },
    CopyRange { request: u64, session: SessionId, stream: Scope, from: TextPosition, to: TextPosition, russian: bool, root: Arc<str> },
    SearchHistory { query: String },
    FileSuggestions { request: u64, root: TargetPath, query: String, refresh: bool },
    FindInSession { session: SessionId, query: String },
    EditSession { session: SessionId, edit: SessionEdit },
    DeleteSession { session: SessionId },
    SaveProject(Project),
    DeleteProject { project: ProjectId },
    AddWorkspace { project: Option<ProjectId>, target: Target, path: String },
    RestoreIcons(Vec<(ProjectId, u64)>),
    SetProjectIcon { project: ProjectId, source: Option<PathBuf> },
    SaveDraft { session: SessionId, draft: Draft },
    SavePendingDraft { session: SessionId, operation: DraftOperation, stored: Draft, fallback: Draft },
    SaveView { session: SessionId, at_revision: u64, view: ViewState },
    SaveLayout(Layout),
    SaveSettings(Settings),
    GalleryIndex { session: SessionId, request: u64, stream: Scope, blocks: u32 },
    GalleryPage { session: SessionId, request: u64, stream: Scope, root: TargetPath, locations: Vec<ImageLocation>, prefetch: bool },
    CancelGallery { key: u64, close: bool },
    EmbeddedImage { bytes: Arc<[u8]>, action: OpenAction },
    DecodeImage { key: u64, target: Target, base: String, source: ImageSource, max_side: u32 },
    ResolveLink { request: u64, target: Target, base: String, link: String },
    OpenResource { target: Target, path: String, line: Option<u32>, action: OpenAction },
    OpenUrl { url: String },
    AttachFiles { session: SessionId, paths: Vec<PathBuf> },
    StorePastedImage { session: SessionId, png: Vec<u8> },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ForkRequest {
    pub branch: Option<syntra_core::records::BranchPoint>,
    pub parent: SessionId,
    pub source: NativeId,
    pub connection: Option<ConnectionId>,
    pub revision: u64,
    pub settings: ProviderSettings,
    pub name: String,
    pub prompt: String,
    pub background: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submission {
    pub session: SessionId,
    pub message: NativeId,
    pub draft_revision: u64,
    pub text: Arc<str>,
    pub attachments: Vec<Attachment>,
    pub settings: ProviderSettings,
    pub steer: Option<(ConnectionId, NativeId)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    Open,
    Reveal,
    Save,
    CopyImage,
    Preview(u64),
}

#[derive(Clone, Debug)]
pub enum FilePreview {
    Text { text: Arc<str>, truncated: bool },
    Empty,
    Binary,
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum Update {
    Exported { request: u64, result: ExportResult },
    Phone(PhoneStatus),
    Dot { connection: ConnectionId, state: crate::dot::State },
    PromptSuggestion { session: SessionId, connection: ConnectionId, turn: NativeId, text: String },
    RestartChecked(Result<(), syntra_core::update::Failure>),
    Utility { request: u64, result: Result<Arc<str>, String>, logout: Option<syntra_core::quota::QuotaScope> },
    TurnUsage { request: u64, usage: Option<syntra_core::event::TurnUsage> },
    TurnDetails { request: u64, preview: Option<Box<syntra_core::records::TurnPreview>> },
    Forked { parent: SessionId, revision: u64, created: Option<Box<StoredSession>>, background: bool, prompt: Option<Box<Submission>> },
    SideReply { session: SessionId, request: u64, text: String, done: bool, failed: bool },
    ImportListing { request: u64, listing: syntra_core::history::Listing },
    Compared { request: u64, result: syntra_core::history::ComparisonResult },
    ImportFailed { request: u64, message: String },
    Imported { request: u64, session: Option<Box<StoredSession>>, warnings: u32 },
    Git { root: TargetPath, stats: Option<Arc<syntra_core::git::GitStats>> },
    GitData { request: u64, data: Result<syntra_core::git::GitData, String> },
    Queue { session: SessionId, state: QueueView },
    SubmissionResult { session: SessionId, message: NativeId, stored: bool },
    AttachmentsChecked { request: u64, available: bool },
    DeleteResult { session: SessionId, deleted: bool },
    Taken { session: SessionId, draft: Draft },
    Loaded(Box<Snapshot>),
    Session(Batch),
    CommandResult { session: SessionId, connection: ConnectionId, request: u64, rows: Option<Vec<String>> },
    ReviewCreated { parent: SessionId, connection: ConnectionId, request: u64, meta: Box<SessionMeta> },
    ProviderCommands { session: SessionId, connection: ConnectionId, names: Vec<String> },
    SessionMeta(SessionMeta),
    TuningRejected { session: SessionId, connection: ConnectionId, requested: ProviderSettings, accepted: ProviderSettings },
    SettingsSaved { session: SessionId, settled: Option<ProviderSettings>, success: bool },
    Index { session: SessionId, stream: Scope, through: u64, metas: Vec<BlockMeta> },
    Blocks { session: SessionId, stream: Scope, requested: Range<u32>, blocks: Vec<Arc<Block>> },
    Leaf { session: SessionId, stream: Scope, block: BlockId, leaf: Leaf, revision: u32, from: u64, text: Arc<str>, total: u64 },
    Copied { request: u64, text: Arc<str> },
    HistoryHits { query: String, hits: Vec<HistoryHit>, complete: bool },
    FileSuggestions { request: u64, paths: Option<Vec<String>>, truncated: bool },
    SessionHits { session: SessionId, query: String, blocks: Vec<BlockId>, complete: bool },
    Project(Project),
    ProjectDeleted(ProjectId),
    WorkspaceAdded { project: ProjectId, workspace: WorkspaceId },
    RestoredIcons(Vec<(ProjectId, u64, IconState)>),
    ProjectIcon { project: ProjectId, icon: IconState },
    Host { target: Target, status: HostStatus },
    Targets(Vec<Target>),
    Setup { provider: ProviderKind, target: Target, setup: ProviderSetup },
    Quota(QuotaCache),
    QuotaPolling { scope: syntra_core::quota::QuotaScope, request: u64 },
    QuotaCooldown { scope: syntra_core::quota::QuotaScope, until: std::time::Instant },
    QuotaChecked { request: u64, success: bool },
    GalleryIndex { request: u64, entries: Option<Vec<ImageLocation>> },
    GalleryPage { request: u64, pictures: Vec<GalleryImage> },
    Image { key: u64, image: Result<DecodedImage, String> },
    Link { request: u64, link: ResolvedLink },
    Preview { key: u64, preview: FilePreview },
    Attached { session: SessionId, attachments: Vec<Attachment> },
    Failure { session: Option<SessionId>, message: String },
    ShutdownComplete { left_running: Option<u32> },
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub projects: Vec<Project>,
    pub sessions: Vec<StoredSession>,
    pub layout: Option<Layout>,
    pub settings: Settings,
    pub quota: QuotaCache,
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug)]
pub struct StoredSession {
    pub meta: SessionMeta,
    pub revision: u64,
    pub blocks: u32,
    pub workers: Workers,
    pub draft: Draft,
    pub view: ViewState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryHit {
    pub session: SessionId,
    pub block: Option<BlockId>,
    pub excerpt: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImageLocation {
    pub block: BlockId,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GalleryImage {
    pub location: ImageLocation,
    pub root: TargetPath,
    pub source: ImageSource,
    pub prefetched: Option<Arc<[u8]>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub original: (u32, u32),
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconState {
    None,
    Ready(DecodedImage),
    Missing,
    Corrupt(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedLink {
    Url(String),
    File { path: String, line: Option<u32>, column: Option<u32>, directory: bool, outside: bool },
    Missing { path: String },
    Blocked { reason: String },
}

#[derive(Debug, PartialEq)]
pub enum PickError {
    Invalid,
    UnknownDistro(String),
}

pub fn picked_path(targets: &[Target], target: Target, path: &str) -> Result<TargetPath, PickError> {
    let slash = path.replace('\\', "/");
    let unc = if slash.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("//?/UNC/")) { slash.get(8..) } else { slash.strip_prefix("//") };
    if let Some(unc) = unc {
        let mut parts = unc.split('/');
        let server = parts.next().unwrap_or_default();
        if server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$") {
            let name = parts.next().ok_or(PickError::Invalid)?;
            let mut matching = targets.iter().filter(|t| matches!(t,Target::Wsl(w) if w.distro.eq_ignore_ascii_case(name)));
            let first = matching.next().ok_or_else(|| PickError::UnknownDistro(name.into()))?;
            let found = if matches!(&target,Target::Wsl(w) if w.distro.eq_ignore_ascii_case(name)) && targets.contains(&target) {
                target
            } else if matching.next().is_none() {
                first.clone()
            } else {
                return Err(PickError::Invalid);
            };
            let mut path = String::new();
            for entry in parts.filter(|s| !s.is_empty() && *s != ".") {
                if entry == ".." {
                    return Err(PickError::Invalid);
                }
                path.push('/');
                path.push_str(entry);
            }
            if path.is_empty() {
                path.push('/');
            }
            return Ok(TargetPath { target: found, path: path.into() });
        }
    }
    if unc.is_some() || !target.is_local() && !path.starts_with('/') {
        return Err(PickError::Invalid);
    }
    Ok(TargetPath { target, path: path.into() })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftOperation {
    Submit(NativeId),
    Take(NativeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QueueAction {
    Up,
    Down,
    Remove,
    Take(u64),
    Continue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuePause {
    Restart,
    Stop,
    Error,
    Rejected,
    Connection,
    Settings,
    Archive,
    Approval,
    Storage,
    ChangedTurn,
}

#[derive(Clone, Debug, Default)]
pub struct QueueView {
    pub items: Vec<Arc<syntra_core::records::QueueItem>>,
    pub pause: Option<QueuePause>,
    pub busy: bool,
}
