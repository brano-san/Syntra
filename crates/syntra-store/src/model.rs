use syntra_core::document::BlockMeta;
use syntra_core::event::Scope;
use syntra_core::ids::{NativeId, SessionId, WindowId};
use syntra_core::layout::Layout;
use syntra_core::quota::QuotaCache;
use syntra_core::records::{Draft, Leaf, Project, SessionMeta, Settings, ViewState};
use syntra_core::session::Resume;
use syntra_core::target::{Target, TargetFacts};
use syntra_core::transcript::{Block, BlockId};
use syntra_core::workers::Workers;
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct Snapshot {
    pub unreadable_sessions: Vec<SessionId>,
    pub unreadable_entries: usize,
    pub recovered_settings: bool,
    pub projects: Vec<Project>,
    pub sessions: Vec<StoredSession>,
    pub targets: Vec<(Target, TargetFacts)>,
    pub layouts: Vec<(WindowId, Layout)>,
    pub quota: QuotaCache,
    pub settings: Settings,
}

#[derive(Debug)]
pub struct StoredSession {
    pub failure: Option<syntra_core::failure::FailureKind>,
    pub meta: SessionMeta,
    pub revision: u64,
    pub blocks: u32,
    pub streams: Vec<(NativeId, u32)>,
    pub workers: Workers,
    pub draft: Draft,
    pub view: ViewState,
    pub interrupted: bool,
}

impl StoredSession {
    pub fn resume(&self) -> Resume {
        Resume { failure: self.failure, last_outcome: None, through: self.revision, next_block: self.blocks, streams: self.streams.clone(), workers: self.workers.clone() }
    }
}

#[derive(Debug)]
pub struct Index {
    pub through: u64,
    pub metas: Vec<BlockMeta>,
}
#[derive(Debug)]
pub struct Blocks {
    pub through: u64,
    pub blocks: Vec<Arc<Block>>,
    pub previews: Vec<Preview>,
    pub incomplete: Vec<BlockId>,
}
#[derive(Debug)]
pub struct Preview {
    pub block: BlockId,
    pub leaf: Leaf,
    pub prefix: Arc<str>,
    pub total: u64,
}
#[derive(Debug)]
pub struct LeafPage {
    pub through: u64,
    pub revision: u32,
    pub from: u64,
    pub text: Arc<str>,
    pub total: u64,
}
#[derive(Debug)]
pub struct HistoryHit {
    pub session: SessionId,
    pub stream: Scope,
    pub block: Option<BlockId>,
    pub excerpt: String,
}
#[derive(Debug)]
pub struct Icon {
    pub revision: u32,
    pub original: Vec<u8>,
}
