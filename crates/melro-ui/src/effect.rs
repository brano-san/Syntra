use melro_core::command::{Attachment, CommandEnvelope, Open};
use melro_core::document::BlockMeta;
use melro_core::event::{ImageSource, ProviderKind, Scope};
use melro_core::ids::{NativeId, ProjectId, SessionId, WorkspaceId};
use melro_core::layout::Layout;
use melro_core::quota::QuotaCache;
use melro_core::target::{Target, TargetPath};
use melro_core::session::Change;
use melro_core::transcript::{Block, BlockId};
use melro_core::workers::Workers;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use crate::model::{Draft, HostStatus, Project, ProviderSetup, SessionMeta, Settings, ViewState};

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    OpenSession { meta: SessionMeta, open: Open },
    Agent(CommandEnvelope),
    Reconnect { session: SessionId },
    ReleaseSession { session: SessionId },
    ConnectTarget { target: Target },
    RefreshSetup { target: Target },
    RefreshQuota { provider: ProviderKind, target: Target },
    LoadIndex { session: SessionId, stream: Scope },
    LoadBlocks { session: SessionId, stream: Scope, blocks: Range<u32> },
    LoadOutput { session: SessionId, stream: Scope, operation: NativeId, from: u64 },
    CopyRange { request: u64, session: SessionId, stream: Scope, blocks: Range<u32> },
    SearchHistory { query: String },
    FindInSession { session: SessionId, query: String },
    SaveSession(SessionMeta),
    DeleteSession { session: SessionId },
    SaveProject(Project),
    DeleteProject { project: ProjectId },
    AddWorkspace { project: Option<ProjectId>, root: TargetPath },
    PickWorkspace { project: Option<ProjectId>, target: Target },
    PickProjectIcon { project: ProjectId },
    SetProjectIcon { project: ProjectId, source: Option<PathBuf> },
    SaveDraft { session: SessionId, draft: Draft },
    SaveView { session: SessionId, view: ViewState },
    SaveLayout(Layout),
    SaveSettings(Settings),
    DecodeImage { key: u64, target: Target, base: String, source: ImageSource, max_side: u32 },
    ResolveLink { request: u64, target: Target, base: String, link: String },
    OpenResource { target: Target, path: String, line: Option<u32>, action: OpenAction },
    OpenUrl { url: String },
    PickAttachments { session: SessionId },
    StorePastedImage { session: SessionId, png: Vec<u8> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    Open,
    Reveal,
    Save,
    CopyImage,
}

#[derive(Clone, Debug)]
pub enum Update {
    Loaded(Box<Snapshot>),
    Session { session: SessionId, changes: Vec<Change> },
    SessionSaved(SessionMeta),
    Index { session: SessionId, stream: Scope, metas: Vec<BlockMeta> },
    Blocks { session: SessionId, stream: Scope, blocks: Vec<Arc<Block>> },
    Output { session: SessionId, stream: Scope, operation: NativeId, from: u64, text: Arc<str>, total: u64 },
    CopyBlocks { request: u64, blocks: Vec<Arc<Block>>, last: bool },
    HistoryHits { query: String, hits: Vec<HistoryHit>, complete: bool },
    SessionHits { session: SessionId, query: String, blocks: Vec<BlockId>, complete: bool },
    Project(Project),
    WorkspaceAdded { project: ProjectId, workspace: WorkspaceId },
    ProjectIcon { project: ProjectId, icon: IconState },
    Host { target: Target, status: HostStatus },
    Targets(Vec<Target>),
    Setup { provider: ProviderKind, target: Target, setup: ProviderSetup },
    Quota(QuotaCache),
    Image { key: u64, image: Result<DecodedImage, String> },
    Link { request: u64, link: ResolvedLink },
    Attached { session: SessionId, attachments: Vec<Attachment> },
    Failure { session: Option<SessionId>, message: String },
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
    pub blocks: u32,
    pub workers: Workers,
    pub draft: Draft,
    pub view: ViewState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryHit {
    pub session: SessionId,
    pub block: BlockId,
    pub excerpt: String,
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
