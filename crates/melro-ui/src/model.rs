use melro_core::command::{Attachment, PermissionMode};
use melro_core::event::{Capabilities, ModelInfo, ProviderKind};
use melro_core::ids::{NativeId, ProjectId, SessionId, WorkspaceId};
use melro_core::target::{Target, TargetFacts, TargetPath};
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
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: PermissionMode,
    pub pinned: bool,
    pub archived: bool,
    pub created_ms: i64,
    pub active_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub cursor: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TextPosition {
    pub block: BlockId,
    pub leaf: LeafId,
    pub byte: u32,
    pub after: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LeafId(pub u32);

impl LeafId {
    pub const TEXT: Self = Self(0);
    const FIELDS: u32 = 8;

    pub fn operation(index: u32, field: OperationField) -> Self {
        Self(1 + index * Self::FIELDS + field as u32)
    }

    pub fn as_operation(self) -> Option<(u32, u32)> {
        self.0.checked_sub(1).map(|raw| (raw / Self::FIELDS, raw % Self::FIELDS))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq)]
pub enum HostStatus {
    Idle,
    Connecting,
    Ready(TargetFacts),
    Lost { reason: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderSetup {
    Unknown,
    Checking,
    Ready { executable: String, version: Option<String>, models: Vec<ModelInfo>, capabilities: Capabilities },
    SignedOut { executable: String, command: String },
    Missing { searched: String },
    Foreign { found: String },
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: Target,
    pub provider: ProviderKind,
}
