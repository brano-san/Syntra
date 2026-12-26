use melro_core::command::{Attachment, ProviderSettings};
use melro_core::event::{ProviderKind};
use melro_core::ids::{NativeId, ProjectId, SessionId, WorkspaceId};
use melro_core::target::{TargetFacts, TargetPath};
use melro_core::transcript::BlockId;
use std::sync::Arc;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub workspaces: Vec<Workspace>,
    pub icon_revision: u32,
    pub has_icon: bool,
    pub collapsed: bool,
    pub archived: bool,
    pub order: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub root: TargetPath,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: SessionId,
    pub project: ProjectId,
    pub workspace: WorkspaceId,
    pub root: TargetPath,
    pub facts: Option<Arc<TargetFacts>>,
    pub provider: ProviderKind,
    pub external_id: Option<NativeId>,
    pub title: String,
    pub titled_by_user: bool,
    pub settings: ProviderSettings,
    pub pinned: bool,
    pub archived: bool,
    pub created_ms: i64,
    pub active_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionEdit {
    Title(String),
    SuggestedTitle(String),
    Pinned(bool),
    Archived(bool),
    Settings(ProviderSettings),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub revision: u64,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub cursor: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub stream: Option<NativeId>,
    pub expanded: Vec<Expanded>,
    pub scroll: Scroll,
    pub selection: Option<(TextPosition, TextPosition)>,
    pub read_until: Option<BlockId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scroll {
    #[default]
    Follow,
    Reading {
        at: TextPosition,
        offset: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expanded {
    pub block: BlockId,
    pub operation: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TextPosition {
    pub block: BlockId,
    pub leaf: Leaf,
    pub byte: u64,
    pub after: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leaf {
    #[default]
    Text,
    Operation {
        index: u32,
        field: OperationField,
        part: u16,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationField {
    Title,
    Input,
    Output,
    Diff,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub language: Language,
    pub enter_sends: bool,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub text_scale: f32,
    pub claude: bool,
    pub codex: bool,
    pub reduce_motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { theme: ThemeChoice::System, language: Language::System, enter_sends: true, sidebar_open: true, sidebar_width: 285.0, text_scale: 1.0, claude: true, codex: true, reduce_motion: false }
    }
}

impl Settings {
    pub fn enabled(&self, provider: ProviderKind) -> bool {
        match provider {
            ProviderKind::Claude => self.claude,
            ProviderKind::Codex => self.codex,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    System,
    English,
    Russian,
}

use melro_core::{target::Target, session::Resume, workers::Workers, event::Scope, layout::Layout, quota::QuotaCache, ids::WindowId, document::BlockMeta, transcript::Block};

#[derive(Debug, Default)]
pub struct Snapshot {
    pub projects: Vec<Project>,
    pub sessions: Vec<StoredSession>,
    pub targets: Vec<(Target, TargetFacts)>,
    pub layouts: Vec<(WindowId, Layout)>,
    pub quota: QuotaCache,
    pub settings: Settings,
}

#[derive(Debug)]
pub struct StoredSession {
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
        Resume { through: self.revision, next_block: self.blocks, streams: self.streams.clone(), workers: self.workers.clone() }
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
