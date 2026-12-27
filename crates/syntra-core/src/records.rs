use crate::command::{Attachment, ProviderSettings};
use crate::event::ProviderKind;
pub use crate::providers::{DefaultAccess, DefaultModel, ProviderDefaults};
use crate::ids::{NativeId, ProjectId, SessionId, WorkspaceId};
use crate::target::{Target, TargetFacts, TargetPath};
use crate::transcript::BlockId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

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
    #[serde(default)]
    pub history: Arc<SessionHistory>,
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
    Queue(QueueEdit),
}

pub const MAX_QUEUE_ITEMS: usize = 32;
pub const MAX_QUEUE_TEXT: usize = 1 << 20;
pub type MessageId = NativeId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub message: MessageId,
    pub draft: Draft,
}

#[derive(Clone, Debug, PartialEq)]
pub enum QueueEdit {
    Add(Arc<QueueItem>),
    Remove(MessageId),
    Move { message: MessageId, up: bool },
    Take { message: MessageId, revision: u64 },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    #[serde(skip)]
    pub queued: Vec<Arc<QueueItem>>,
    pub revision: u64,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub cursor: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub stream: Option<NativeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<Box<ViewState>>,
    pub expanded: Vec<Expanded>,
    pub bookmarks: Arc<std::collections::BTreeSet<(Option<NativeId>, BlockId)>>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectModel {
    pub project: ProjectId,
    pub target: Target,
    pub provider: ProviderKind,
    pub model: String,
    pub effort: Option<String>,
}

impl ProjectModel {
    pub fn applies_to(&self, meta: &SessionMeta) -> bool {
        self.project == meta.project && self.target == meta.root.target && self.provider == meta.provider
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub language: Language,
    pub enter_sends: bool,
    pub prompt_suggestions: bool,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub text_scale: f32,
    pub claude: bool,
    pub codex: bool,
    pub codex_ui: CodexUi,
    pub preferred: ProviderKind,
    pub provider_defaults: std::collections::BTreeMap<ProviderKind, ProviderDefaults>,
    pub project_models: Vec<ProjectModel>,
    pub default_access: DefaultAccess,
    pub reduce_motion: bool,
    pub window_attention: bool,
    pub notifications: Notifications,
    pub appearance: Appearance,
    pub git_stats: bool,
    pub git_untracked: bool,
    pub working: bool,
    pub working_open: bool,
    pub show_limits: bool,
    pub reset_times: bool,
    pub auto_refresh: bool,
    pub auto_updates: bool,
    pub refresh_minutes: u8,
    pub project_icons: bool,
    pub always_close: bool,
    pub restore_workspace: bool,
    pub shortcuts: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexUi {
    pub pet: String,
    pub statusline: String,
    pub title: String,
    pub vim: bool,
    pub presets: std::collections::BTreeMap<String, String>,
}

impl Default for CodexUi {
    fn default() -> Self {
        Self { pet: String::new(), statusline: "auto".into(), title: String::new(), vim: false, presets: Default::default() }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            language: Language::System,
            enter_sends: true,
            prompt_suggestions: true,
            sidebar_open: true,
            sidebar_width: 276.0,
            text_scale: 1.0,
            claude: true,
            codex: true,
            codex_ui: CodexUi::default(),
            preferred: ProviderKind::Claude,
            provider_defaults: Default::default(),
            project_models: Vec::new(),
            default_access: DefaultAccess::Ask,
            reduce_motion: false,
            window_attention: true,
            notifications: Notifications::default(),
            appearance: Appearance::default(),
            git_stats: true,
            git_untracked: true,
            working: true,
            working_open: true,
            show_limits: true,
            reset_times: true,
            auto_refresh: true,
            auto_updates: true,
            refresh_minutes: 15,
            project_icons: true,
            always_close: false,
            restore_workspace: true,
            shortcuts: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub replies: bool,
    pub errors: bool,
    pub approvals: bool,
    pub agents: bool,
    pub tasks: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self { replies: true, errors: true, approvals: true, agents: false, tasks: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub transparent: bool,
    pub background: u8,
    pub sidebar: u8,
    pub conversation: u8,
    pub accent: u8,
    pub shimmer: bool,
    pub compact: bool,
    pub reading_font: u8,
    pub line_height: u8,
}
impl Default for Appearance {
    fn default() -> Self {
        Self { transparent: false, background: 90, sidebar: 88, conversation: 92, accent: 0, shimmer: true, compact: false, reading_font: 0, line_height: 0 }
    }
}

impl Settings {
    pub const REFRESH_INTERVALS: [u8; 4] = [5, 15, 30, 60];

    pub fn refresh_interval(&self) -> u8 {
        if Self::REFRESH_INTERVALS.contains(&self.refresh_minutes) {
            self.refresh_minutes
        } else {
            15
        }
    }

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionHistory {
    pub review: Option<ReviewOrigin>,
    pub forked_from: Option<NativeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchPoint>,
    pub account: Option<u64>,
    pub issue: Option<crate::event::DisconnectReason>,
    pub previous: Vec<(NativeId, Option<u64>)>,
    pub source: Option<HistorySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_stamp: Option<ImportStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPoint {
    pub parent: SessionId,
    pub turn: NativeId,
    pub through: u32,
    pub messages: u32,
    pub native: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnPreview {
    pub point: BranchPoint,
    pub ordinal: u32,
    pub label: String,
    pub context: String,
    pub included: u32,
    pub completed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportStamp {
    pub relative: String,
    pub size: u64,
    pub modified_ms: i64,
    pub digest: [u8; 32],
    pub records: usize,
    pub account: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewOrigin {
    pub parent: SessionId,
    pub thread: NativeId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistorySource {
    pub session: NativeId,
    pub directory: String,
    pub profile: u64,
    pub agent: Option<String>,
}
