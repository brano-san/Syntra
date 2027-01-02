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

pub fn image_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ["png", "jpg", "jpeg", "ico", "gif", "webp"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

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

#[derive(Clone, Debug)]
pub struct DetachedHistory(pub(crate) Arc<syntra_core::document::Document>);

impl PartialEq for DetachedHistory {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthMethod {
    Browser,
    Device,
    Terminal,
    Agent(String),
    OpenCode(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthResult {
    Recheck,
    Cancelled,
    Offline,
    Denied,
    Expired,
    Unsupported,
    BrowserFailed,
    TimedOut,
    Busy,
    Changed,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CliHistory {
    pub workspace: syntra_core::records::Workspace,
    pub provider: ProviderKind,
    pub listing: syntra_core::history::Listing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    LocalModels { request: u64, target: Target, port: u16, task: syntra_core::opencode::Task },
    OpenCodeControl { request: u64, target: Target, expected: Option<ConnectionId>, action: syntra_core::opencode::Control },
    InspectAccess { provider: ProviderKind, target: Target },
    ProjectSkills { session: SessionId, root: TargetPath },
    Authenticate { request: u64, scope: syntra_core::quota::QuotaScope, method: AuthMethod, executable: String },
    CancelAuthentication { request: u64 },
    PrepareChat { session: SessionId, workspace: WorkspaceId },
    Statistics { request: u64, query: Box<syntra_core::statistics::Query>, task: syntra_core::statistics::Task },
    ExportChat { request: u64, chat: ExportChat, path: PathBuf },
    CancelExport(u64),
    CancelUtility(u64),
    Phone(PhoneRequest),
    SuggestPrompt { session: SessionId, connection: ConnectionId, turn: NativeId },
    Update(syntra_core::update::Request),
    Utility { request: u64, root: TargetPath, provider: ProviderKind, profile: syntra_core::quota::QuotaProfile, operation: syntra_core::command::Utility },
    LoadTurnUsage { session: SessionId, block: BlockId, request: u64 },
    LoadTurnGit { session: SessionId, block: BlockId, request: u64 },
    InspectTurn { session: SessionId, block: BlockId, request: u64, native: bool, russian: bool, rewind: bool, latest: bool },
    ForkSession(Box<ForkRequest>),
    ReviewSession { parent: SessionId, connection: ConnectionId, request: u64, source: NativeId, profile: syntra_core::quota::QuotaProfile, args: String },
    SandboxClaude { session: SessionId, connection: ConnectionId, enforce: bool },
    CancelWakeupWait { session: SessionId, connection: ConnectionId, at_ms: i64 },
    RestartClaude { session: SessionId, connection: ConnectionId },
    SideAsk { codex: Option<NativeId>, session: SessionId, parent: ConnectionId, request: u64, prompt: Arc<str>, profile: syntra_core::quota::QuotaProfile },
    SideCancel { session: SessionId, request: u64 },
    BrowseImport { request: u64, provider: ProviderKind, target: Target },
    DiscoverHistory { request: u64, workspaces: Vec<syntra_core::records::Workspace> },
    CompareHistory { request: u64, session: SessionId, profile: syntra_core::quota::QuotaProfile },
    ImportOne { request: u64, entry: Arc<syntra_core::history::Preview>, project: ProjectId, workspace: syntra_core::records::Workspace },
    ContinueImport { session: SessionId, original: bool },
    CancelImport { request: u64 },
    WatchGit { roots: Vec<TargetPath>, include_untracked: bool },
    ReadGit { request: u64, root: TargetPath, query: syntra_core::git::GitQuery },
    ReviewEdit { request: u64, session: SessionId, connection: ConnectionId, turn: NativeId, path: String, action: syntra_core::git::EditAction },
    OpenSession { meta: SessionMeta, open: Open },
    Submit(Submission),
    ConfirmedSlash { connection: ConnectionId, revision: u64, submission: Submission },
    CheckAttachments { request: u64, target: Target, files: Vec<TargetPath> },
    Enqueue { session: SessionId, item: Arc<syntra_core::records::QueueItem>, during: Option<(ConnectionId, NativeId)>, settings: ProviderSettings },
    Queue { session: SessionId, message: NativeId, action: QueueAction, settings: ProviderSettings },
    Agent(CommandEnvelope),
    StopDeliveryWait { session: SessionId, connection: ConnectionId, message: NativeId },
    EndUnconfirmed { session: SessionId, connection: ConnectionId, turn: NativeId },
    RefreshContext { session: SessionId, connection: ConnectionId },
    Reconnect { session: SessionId },
    Recover { session: SessionId, restart: bool },
    ReleaseSession { session: SessionId },
    ConnectTarget { target: Target },
    PrepareCodex { target: Target },
    ReleasePreparedCodex { target: Target },
    CheckProfile(syntra_core::quota::QuotaScope),
    Maintain { request: u64, target: Target, provider: ProviderKind, install: Option<syntra_core::maintenance::Operation> },
    DownloadNpm { request: u64, target: Target, ticket: Box<syntra_core::maintenance::Ticket> },
    CancelNpmDownload(u64),
    RefreshSetup { target: Target },
    RecheckProvider { target: Target, provider: ProviderKind },
    LimitChoice { session: SessionId, generation: NativeId, choice: syntra_core::quota::LimitChoice },
    RefreshQuota { login: Option<u64>, provider: ProviderKind, target: Target, profile: syntra_core::quota::QuotaProfile, request: u64 },
    LoadIndex { session: SessionId, stream: Scope },
    LoadBlocks { session: SessionId, stream: Scope, blocks: Range<u32> },
    LoadLeaf { session: SessionId, stream: Scope, block: BlockId, leaf: Leaf, from: u64, limit: u32 },
    CopyRange { request: u64, session: SessionId, stream: Scope, from: TextPosition, to: TextPosition, russian: bool, root: Arc<str>, activity: Option<Arc<crate::transcript::copy::ActivityView>> },
    SearchHistory { query: String },
    ListFonts(u64),
    FileSuggestions { request: u64, root: TargetPath, query: String, refresh: bool },
    FindInSession { session: SessionId, query: String },
    EditSession { session: SessionId, edit: SessionEdit },
    ClearSession { session: SessionId, connection: Option<ConnectionId>, turn: Option<NativeId>, revision: u64 },
    ReleaseHistory(DetachedHistory),
    DeleteSession { session: SessionId },
    SaveProject(Project),
    OrderProjects(Vec<ProjectId>),
    PlaceChat(syntra_core::records::ChatPlacement),
    DeleteProject { project: ProjectId },
    AddWorkspace { project: Option<ProjectId>, target: Target, path: String },
    RestoreIcons(Vec<(ProjectId, u64)>),
    SetProjectIcon { project: ProjectId, source: Option<PathBuf> },
    DiscoverIcons { project: ProjectId },
    ChooseIcon { project: ProjectId, path: String },
    RefreshIcon(ProjectId),
    SaveDraft { session: SessionId, draft: Draft },
    SavePendingDraft { session: SessionId, operation: DraftOperation, stored: Draft, fallback: Draft },
    SaveView { session: SessionId, at_revision: u64, view: ViewState },
    SaveLayout(Layout),
    SaveSettings(Box<Settings>),
    GalleryIndex { session: SessionId, request: u64, stream: Scope, codex: bool, blocks: u32 },
    GalleryPage { session: SessionId, request: u64, stream: Scope, codex: bool, root: TargetPath, locations: Vec<ImageLocation>, prefetch: bool },
    CancelGallery { key: u64, close: bool },
    EmbeddedImage { bytes: Arc<[u8]>, action: OpenAction },
    StoredImage { session: SessionId, key: NativeId, action: OpenAction },
    LocateImage { session: SessionId, key: NativeId, path: PathBuf },
    DecodeImage { key: u64, target: Target, base: String, source: ImageSource, max_side: u32 },
    CheckImage { key: u64, file: Arc<ImageFile> },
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
    pub answers: Option<Arc<syntra_core::records::QuestionReply>>,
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

const TEXTS: &[&str] = &["txt", "md", "log", "csv", "tsv", "json", "toml", "yaml", "yml", "xml", "html", "htm", "ini", "diff", "patch", "rs", "c", "cc", "cpp", "h", "hpp", "cs", "go", "java", "kt", "swift", "sql", "css", "scss"];
const IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "avif", "heic", "tif", "tiff"];
const MEDIA: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"];
const DOCUMENTS: &[&str] = &["pdf", "docx", "xlsx", "pptx", "zip", "7z", "rar", "tar", "gz", "tgz"];

fn listed(path: &str, kinds: &[&[&str]]) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, extension)| !stem.is_empty() && kinds.iter().copied().flatten().any(|known| known.eq_ignore_ascii_case(extension)))
}

pub fn opens_as_text(path: &str) -> bool {
    listed(path, &[TEXTS])
}

pub fn opens_directly(path: &str) -> bool {
    listed(path, &[TEXTS, IMAGES, MEDIA, DOCUMENTS])
}

#[derive(Clone, Debug)]
pub enum FilePreview {
    Text { text: Arc<str>, truncated: bool },
    Empty,
    Binary,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaintenanceFailure {
    Install(syntra_core::maintenance::InstallError),
    InUse,
    Busy,
    Environment,
    Missing,
    Permission,
    Unsupported,
    Interrupted,
    Cancelled,
    Installer,
    Verification,
    AlreadyInstalled,
}

#[derive(Clone, Debug)]
pub enum Update {
    LocalModels { request: u64, result: syntra_core::opencode::Report },
    OpenCodeControl { request: u64, result: Option<(ConnectionId, syntra_core::opencode::Server)> },
    HistoryBackups(Vec<syntra_core::records::HistoryBackup>),
    IconSaved { project: ProjectId, revision: u32, has_icon: bool },
    Authentication { request: u64, result: AuthResult },
    AccountRequired { scope: syntra_core::quota::QuotaScope, required: bool },
    CodexDeprecation { scope: syntra_core::quota::QuotaScope, summary: String, detail: Option<String> },
    AntigravityHealth { scope: syntra_core::quota::QuotaScope, health: syntra_core::maintenance::AntigravityHealth },
    OpenCodeAgents { scope: syntra_core::quota::QuotaScope, agents: Vec<String> },
    OpenCodeInventory { scope: syntra_core::quota::QuotaScope, tools: Option<Vec<String>>, skills: Option<Vec<String>>, mcp: Option<Vec<(String, String)>> },
    QwenInventory { scope: syntra_core::quota::QuotaScope, inventory: syntra_core::records::QwenInventory },
    AuthMethods { scope: syntra_core::quota::QuotaScope, executable: String, methods: Vec<(String, String)> },
    Inventory { request: u64, inventory: syntra_core::maintenance::Inventory },
    Installing { request: u64, event: syntra_core::maintenance::InstallProgress },
    ChatRoot { session: SessionId, workspace: WorkspaceId, root: Option<TargetPath> },
    Maintenance { request: u64, result: Result<Box<syntra_core::maintenance::Report>, MaintenanceFailure> },
    NpmDownloaded { request: u64, prefix: String },
    Statistics { request: u64, report: Option<Arc<syntra_core::statistics::Report>> },
    Exported { request: u64, result: ExportResult },
    Phone(PhoneStatus),
    SuggestedTitle { session: SessionId, connection: ConnectionId, title: String },
    PromptSuggestion { session: SessionId, connection: ConnectionId, turn: NativeId, text: String },
    RestartChecked(Result<(), syntra_core::update::Failure>),
    Utility { request: u64, result: Result<Arc<str>, String>, logout: Option<syntra_core::quota::QuotaScope> },
    TurnUsage { request: u64, usage: Option<syntra_core::event::TurnUsage> },
    TurnGit { request: u64, git: Option<syntra_core::git::TurnGit> },
    TurnDetails { request: u64, preview: Option<Box<syntra_core::records::TurnPreview>> },
    Forked { parent: SessionId, revision: u64, created: Option<Box<StoredSession>>, background: bool, prompt: Option<Box<Submission>> },
    SideReply { session: SessionId, request: u64, text: String, done: bool, failed: bool },
    ImportListing { request: u64, listing: syntra_core::history::Listing },
    DiscoveredHistory { request: u64, groups: Vec<CliHistory>, cut: Vec<(ProviderKind, Target)> },
    ProjectSkills(syntra_core::records::ProjectSkills),
    DraftSkills { session: SessionId, found: syntra_core::records::ProjectSkills },
    Compared { request: u64, result: syntra_core::history::ComparisonResult },
    ImportFailed { request: u64, message: String },
    Imported { request: u64, session: Option<Box<StoredSession>>, warnings: u32 },
    Git { root: TargetPath, stats: Option<Arc<syntra_core::git::GitStats>> },
    GitData { request: u64, data: Result<syntra_core::git::GitData, String> },
    Queue { session: SessionId, state: QueueView },
    QueueEditStarted { session: SessionId, item: Arc<syntra_core::records::QueueItem> },
    QueueEditFinished { session: SessionId, message: NativeId, success: bool },
    QueueRemoved { session: SessionId, item: Arc<syntra_core::records::QueueItem>, index: usize, origin: QueueOrigin },
    ApprovalNotSent { session: SessionId, id: syntra_core::ids::ApprovalId },
    SubmissionResult { session: SessionId, message: NativeId, stored: bool },
    AttachmentsChecked { request: u64, available: bool },
    ClearResult { session: SessionId, revision: Option<u64>, released: bool },
    DeleteResult { session: SessionId, deleted: bool },
    Taken { session: SessionId, draft: Draft },
    Loaded(Box<Snapshot>),
    Session(Batch),
    CommandResult { session: SessionId, connection: ConnectionId, request: u64, rows: Option<Vec<String>> },
    ReviewCreated { parent: SessionId, connection: ConnectionId, request: u64, meta: Box<SessionMeta> },
    ProviderCommands { session: SessionId, connection: ConnectionId, revision: u64, names: Vec<String>, help: Vec<syntra_core::command::CommandHelp> },
    SignInCode { request: u64, url: String, code: String },
    ProviderAccess { provider: ProviderKind, target: Target, access: Option<syntra_core::maintenance::ProviderAccess> },
    HistoryFailed(SessionId),
    HistoryReloaded { stored: Box<StoredSession>, streams: Vec<(NativeId, u32)>, failure: Option<syntra_core::failure::FailureKind> },
    SessionMeta(SessionMeta),
    TuningRejected { session: SessionId, connection: ConnectionId, requested: ProviderSettings, accepted: ProviderSettings },
    SettingsSaved { session: SessionId, settled: Option<ProviderSettings>, success: bool },
    Index { session: SessionId, stream: Scope, through: u64, metas: Vec<BlockMeta> },
    Blocks { session: SessionId, stream: Scope, requested: Range<u32>, blocks: Vec<Arc<Block>> },
    BlocksFailed { session: SessionId, stream: Scope, requested: Range<u32> },
    LeafFailed { session: SessionId, stream: Scope, block: BlockId, leaf: Leaf, from: u64 },
    Leaf { session: SessionId, stream: Scope, block: BlockId, leaf: Leaf, revision: u32, from: u64, text: Arc<str>, total: u64 },
    Copied { request: u64, text: Arc<str> },
    HistoryHits { query: String, hits: Vec<HistoryHit>, complete: bool },
    Fonts { request: u64, families: Vec<String> },
    FileSuggestions { request: u64, paths: Option<Vec<String>>, truncated: bool },
    SessionHits { session: SessionId, query: String, blocks: Vec<BlockId>, complete: bool },
    Project(Project),
    ProjectDeleted(ProjectId),
    PlacementFailed(ProjectId),
    ChatPlaced(syntra_core::records::ChatPlacement),
    ProjectOrderSaved { order: Vec<ProjectId>, success: bool },
    WorkspaceAdded { project: ProjectId, workspace: WorkspaceId },
    RestoredIcons(Vec<(ProjectId, u64, IconState)>),
    ProjectIcon { project: ProjectId, icon: IconState },
    IconChoices { project: ProjectId, choices: Vec<IconChoice> },
    IconSource { project: ProjectId, info: Option<IconInfo> },
    Host { target: Target, status: HostStatus },
    Targets(Vec<Target>),
    Setup { login: Option<u64>, provider: ProviderKind, target: Target, setup: ProviderSetup },
    Quota(QuotaCache),
    QuotaPolling { scope: syntra_core::quota::QuotaScope, request: u64 },
    QuotaCooldown { scope: syntra_core::quota::QuotaScope, until: std::time::Instant },
    QuotaChecked { request: u64, success: bool },
    GalleryIndex { request: u64, entries: Option<Vec<ImageLocation>> },
    GalleryPage { request: u64, pictures: Vec<GalleryImage> },
    Image { key: u64, image: Result<DecodedImage, String> },
    FileImage { key: u64, file: Arc<ImageFile>, image: DecodedImage },
    AttachmentPreview { key: u64, bytes: usize, image: Result<DecodedImage, String> },
    ImageStored { session: SessionId, key: NativeId, error: Option<String> },
    Link { request: u64, link: ResolvedLink },
    Preview { key: u64, preview: FilePreview },
    Attached { session: SessionId, attachments: Vec<Attachment> },
    Failure { session: Option<SessionId>, message: String },
    ShutdownComplete { left_running: Option<u32> },
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub failures: std::collections::BTreeMap<SessionId, syntra_core::failure::FailureKind>,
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
pub struct ImageFile {
    pub target: Target,
    pub base: String,
    pub path: String,
    pub identity: [u64; 2],
    pub bytes: u64,
    pub modified_ns: u64,
    pub max_side: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub original: (u32, u32),
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IconChoice {
    pub info: IconInfo,
    pub preview: DecodedImage,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IconInfo {
    pub manual: bool,
    pub path: String,
    pub format: String,
    pub original: (u32, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconState {
    None,
    Ready(DecodedImage),
    Scaled(Vec<DecodedImage>),
    Missing,
    Corrupt(String),
}

pub fn web_link(link: &str) -> bool {
    let Some((scheme, rest)) = link.split_once("://") else { return false };
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) && !rest.is_empty() && !rest.starts_with(['/', '?', '#']) && !link.contains(['\\', '"']) && !link.chars().any(|c| c.is_control() || c.is_whitespace())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedLink {
    Pending { request: u64 },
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

#[derive(Clone, Debug, PartialEq)]
pub enum QueueAction {
    Up,
    Down,
    Reorder(NativeId),
    Restore(Arc<syntra_core::records::QueueItem>, usize, QueueOrigin),
    Edit,
    SaveDraft(Arc<str>, usize),
    Finish(Option<(Arc<str>, usize)>),
    Steer(ConnectionId, NativeId),
    Now(ConnectionId, NativeId),
    Remove,
    Take(u64),
    Continue,
    Stop,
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
    Unanswered,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QueueOrigin {
    Turn(ConnectionId, NativeId),
    Paused(QueuePause),
}

#[derive(Clone, Debug, Default)]
pub struct QueueView {
    pub items: Vec<Arc<syntra_core::records::QueueItem>>,
    pub pause: Option<QueuePause>,
    pub waiting: bool,
    pub busy: bool,
}
