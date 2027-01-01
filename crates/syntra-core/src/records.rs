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

#[derive(Clone, Debug)]
pub struct HistoryBackup {
    pub path: String,
    pub number: u16,
    pub damaged: bool,
    pub size: u64,
    pub modified_ms: i64,
}

impl SessionMeta {
    pub fn bind_external(&mut self, external: NativeId) {
        if self.provider == ProviderKind::Qwen && self.external_id.is_none() && self.history.source.is_none() {
            Arc::make_mut(&mut self.history).qwen_native = true;
        }
        if self.external_id.is_none() && matches!(self.provider, ProviderKind::Claude | ProviderKind::ZCode) && self.history.source.is_none() && (self.history.forked_from.is_none() || self.history.branch.as_ref().is_some_and(|point| !point.native)) {
            Arc::make_mut(&mut self.history).deferred_creation = true;
        }
        self.external_id = Some(external);
    }

    pub fn clear_context(&mut self) {
        if !self.titled_by_user {
            self.title.clear();
        }
        self.settings.resume_window = None;
        self.external_id = None;
        self.history = Arc::new(SessionHistory { login: self.history.login, account: self.history.account, ..Default::default() });
    }

    pub fn projectless(&self) -> bool {
        self.project.0 == 0 && self.workspace.0 != 0 || self.isolated_root() && self.project.0 == self.workspace.0
    }

    pub fn isolated_root(&self) -> bool {
        self.workspace.0 != 0 && self.root.target.is_local() && std::path::Path::new(self.root.path.as_ref()).ends_with(std::path::Path::new("chats").join(self.workspace.0.to_string()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatPlacement {
    pub session: SessionId,
    pub project: ProjectId,
    pub anchor: Option<(SessionId, bool)>,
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
    pub answers: Option<Arc<QuestionReply>>,
}

impl QueueItem {
    pub fn edit_text(&mut self, text: &str, cursor: usize) {
        if self.draft.text != text {
            self.answers = None;
            self.draft.text = text.to_string();
        }
        self.draft.cursor = cursor;
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionReply {
    pub session: SessionId,
    pub pairs: Vec<QuestionPair>,
    pub delivery: crate::transcript::Delivery,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionPair {
    pub request: NativeId,
    pub source: BlockId,
    pub question: String,
    pub order: usize,
    pub text: String,
    pub answer: String,
}

impl QuestionPair {
    pub fn surrounding_text<'a>(&self, text: &'a str) -> &'a str {
        let trimmed = text.trim_end();
        let Some((prefix, suffix)) = trimmed.rsplit_once(&self.text) else { return text };
        if !prefix.lines().next_back().is_none_or(|line| line.trim().is_empty()) && !prefix.ends_with('\n') {
            return text;
        }
        if suffix.is_empty() || crate::session::asks_for_choice(trimmed) && suffix.lines().filter(|s| !s.trim().is_empty()).all(|s| ["- ", "* ", "• ", "+ "].iter().any(|marker| s.trim().starts_with(marker))) {
            prefix.trim_end()
        } else {
            text
        }
    }
}

pub fn sensitive(text: &str) -> bool {
    text.lines().any(|line| {
        let lower = line.to_lowercase();
        ["authorization:", "api_key", "api-key", "sk-", "password", "secret", "token=", "token:", "private key", "ghp_", "bearer ", "пароль", "cookie:"].iter().any(|key| lower.contains(key))
    })
}

impl std::fmt::Debug for QuestionReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionReply").field("count", &self.pairs.len()).field("delivery", &self.delivery).finish_non_exhaustive()
    }
}

impl QuestionReply {
    pub fn from_request(session: SessionId, source: BlockId, request: &crate::event::ApprovalRequest, answers: &crate::command::Answers) -> Option<Arc<Self>> {
        let crate::event::ApprovalSubject::Questions(items) = &request.subject else { return None };
        if items.is_empty() || items.len() > 16 || items.iter().any(|q| q.secret || sensitive(&q.text)) {
            return None;
        }
        let mut pairs = Vec::with_capacity(items.len());
        let mut budget = 256 * 1024usize;
        for (order, q) in items.iter().enumerate() {
            let values = answers.0.get(&q.id)?;
            if values.is_empty() || values.iter().any(|v| sensitive(v)) {
                return None;
            }
            let answer = values.join(", ");
            budget = budget.checked_sub(q.text.len() + answer.len() + q.id.len())?;
            pairs.push(QuestionPair { request: request.question_key(), source, question: q.id.clone(), order, text: q.text.clone(), answer });
        }
        Some(Arc::new(Self { session, pairs, delivery: crate::transcript::Delivery::Queued }))
    }

    pub fn copy_text(&self) -> String {
        self.pairs.iter().flat_map(|q| [q.text.as_str(), q.answer.as_str()]).collect::<Vec<_>>().join("\n")
    }

    pub fn follow_up(&self) -> String {
        self.pairs.iter().map(|q| format!("• {} — {}", q.text, q.answer)).collect::<Vec<_>>().join("\n")
    }

    pub(crate) fn weight(&self) -> usize {
        size_of::<Self>() + self.pairs.iter().map(|p| size_of::<QuestionPair>() + p.request.as_str().len() + p.question.len() + p.text.len() + p.answer.len()).sum::<usize>()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum QueueEdit {
    Add(Arc<QueueItem>),
    Restore { item: Arc<QueueItem>, index: usize },
    Remove(MessageId),
    Move { message: MessageId, up: bool },
    Reorder { message: MessageId, target: MessageId },
    Draft(QueueDraft),
    Finish { message: MessageId, replacement: Option<(Arc<str>, usize)> },
    Take { message: MessageId, revision: u64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueDraft {
    pub message: MessageId,
    pub text: Arc<str>,
    pub cursor: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    #[serde(skip)]
    pub requires_fresh_context: bool,
    #[serde(skip)]
    pub automatic_model: Option<bool>,
    #[serde(skip)]
    pub queued: Vec<Arc<QueueItem>>,
    #[serde(skip)]
    pub queued_edit: Option<QueueDraft>,
    pub revision: u64,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub cursor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadResult {
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkResult {
    Done,
    Stopped,
    Failed,
    Dismissed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuestionStack {
    #[serde(default)]
    pub dismissed: Vec<BlockId>,
    pub current: usize,
    pub groups: Vec<QuestionGroup>,
    pub closed: Vec<NativeId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionGroup {
    #[serde(default)]
    pub page: usize,
    #[serde(default)]
    pub form: bool,
    pub key: NativeId,
    pub block: BlockId,
    pub structured: bool,
    pub uncertain: bool,
    pub items: Arc<[crate::event::Question]>,
    pub replies: Vec<QuestionInput>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuestionInput {
    #[serde(default)]
    pub other: Option<bool>,
    #[serde(default)]
    pub choices: Vec<usize>,
    pub choice: Option<usize>,
    pub text: String,
    pub cursor: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub questions: Option<Arc<QuestionStack>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_result: Option<WorkResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_duration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_result: Option<UnreadResult>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_turn: Option<(NativeId, u32)>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<u32>,
}

impl Expanded {
    pub fn new(block: BlockId, operation: Option<u32>) -> Self {
        Self { block, operation, section: None }
    }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityDetail {
    Compact,
    #[default]
    Standard,
    Detailed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarPreferences {
    pub pinned_open: bool,
    pub projects_open: bool,
    pub unassigned_open: bool,
    pub recent_open: bool,
    pub recent: bool,
    pub pins: Vec<SessionId>,
    pub history: Vec<SessionId>,
}

impl Default for SidebarPreferences {
    fn default() -> Self {
        Self { pinned_open: true, projects_open: true, unassigned_open: true, recent_open: true, recent: true, pins: Vec::new(), history: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value", into = "serde_json::Value")]
pub enum WorkingLimit {
    Count(u8),
    All,
}

impl WorkingLimit {
    pub const OPTIONS: [Self; 10] = [Self::Count(1), Self::Count(2), Self::Count(3), Self::Count(4), Self::Count(5), Self::Count(6), Self::Count(8), Self::Count(10), Self::Count(12), Self::All];

    pub fn maximum(self) -> Option<usize> {
        match self {
            Self::Count(n) => Some(usize::from(n)),
            Self::All => None,
        }
    }
}

impl Default for WorkingLimit {
    fn default() -> Self {
        Self::Count(6)
    }
}

impl From<serde_json::Value> for WorkingLimit {
    fn from(value: serde_json::Value) -> Self {
        Self::OPTIONS
            .into_iter()
            .find(|&v| match v {
                Self::Count(n) => value.as_u64() == Some(u64::from(n)),
                Self::All => value.as_str() == Some("all"),
            })
            .unwrap_or_default()
    }
}

impl From<WorkingLimit> for serde_json::Value {
    fn from(value: WorkingLimit) -> Self {
        match value {
            WorkingLimit::Count(n) => Self::from(n),
            WorkingLimit::All => Self::from("all"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub monitor: [i32; 2],
    pub dpi: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QwenDaemonMode {
    #[default]
    Auto,
    Managed,
    Existing,
}

impl QwenDaemonMode {
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Managed => "managed",
            Self::Existing => "existing",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QwenInventory {
    pub browser: bool,
    pub tools: Option<Vec<String>>,
    pub skills: Option<Vec<String>>,
    pub mcp: Option<Vec<String>>,
    pub agents: Option<Vec<String>>,
    pub extensions: Option<Vec<String>>,
    pub hooks: Option<usize>,
    pub instruction_files: Option<usize>,
}

impl QwenInventory {
    pub fn verification_url(url: &str) -> bool {
        let Some(query) = url.strip_prefix("https://chat.qwen.ai/authorize?").filter(|query| query.len() <= 1024) else {
            return false;
        };
        let mut code = false;
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                return false;
            };
            if value.is_empty() || value.len() > 128 || !value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
                return false;
            }
            match key {
                "user_code" if !code => code = true,
                "client" | "entry" | "paywallScene" => {}
                _ => return false,
            }
        }
        code
    }

    pub fn valid_name(name: &str) -> bool {
        !name.is_empty() && name.len() <= 96 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ')) && !crate::command::credential_marker(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &Vec<String>> {
        [&self.tools, &self.skills, &self.mcp, &self.agents, &self.extensions].into_iter().flatten()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenCodeServer {
    #[default]
    Auto,
    Managed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    pub logins: Vec<crate::quota::SavedLogin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_logins: Vec<crate::quota::QuotaScope>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub npm_repairs: Vec<crate::maintenance::NpmRepair>,
    pub limit_policy: crate::quota::LimitPolicy,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quota_pins: Vec<crate::quota::QuotaPin>,
    pub table_zoom: i16,
    pub statistics_straight: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statistics_chart: Option<u8>,
    pub statistics_metric: crate::statistics::Metric,
    pub statistics_group: crate::statistics::Dimension,
    pub statistics_interval: crate::statistics::Interval,
    pub statistics_range: crate::statistics::Range,
    pub sidebar: SidebarPreferences,
    pub activity_detail: ActivityDetail,
    pub reading_width: u16,
    pub theme: ThemeChoice,
    #[serde(deserialize_with = "Language::read_setting")]
    pub language: Language,
    pub enter_sends: bool,
    pub model_titles: bool,
    pub claude_model_titles: bool,
    pub discover_cli_history: bool,
    pub prompt_suggestions: bool,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub text_scale: f32,
    pub claude: bool,
    pub acp: std::collections::BTreeSet<crate::event::AcpAgent>,
    pub opencode_server: OpenCodeServer,
    pub opencode: crate::opencode::Preferences,
    pub qwen_daemon: QwenDaemonMode,
    pub codex: bool,
    pub zcode: bool,
    pub antigravity: bool,
    pub codex_ui: CodexUi,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_import_provider: Option<ProviderKind>,
    pub preferred: ProviderKind,
    pub provider_defaults: std::collections::BTreeMap<ProviderKind, ProviderDefaults>,
    pub project_models: Vec<ProjectModel>,
    pub default_access: DefaultAccess,
    pub reduce_motion: bool,
    pub window_attention: bool,
    #[serde(default = "Notifications::legacy")]
    pub notifications: Notifications,
    pub muted_projects: std::collections::BTreeMap<ProjectId, i64>,
    pub muted_chats: std::collections::BTreeMap<SessionId, i64>,
    pub appearance: Appearance,
    pub footer: ComposerFooter,
    pub git_stats: bool,
    pub git_turns: bool,
    pub git_untracked: bool,
    pub chat_copies: bool,
    pub working: bool,
    pub working_open: bool,
    pub working_limit: WorkingLimit,
    pub show_limits: bool,
    pub show_process_usage: bool,
    pub keep_awake: bool,
    pub reset_times: bool,
    pub auto_refresh: bool,
    pub auto_updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_updates: Option<bool>,
    pub refresh_minutes: u8,
    pub project_icons: bool,
    pub always_close: bool,
    pub restore_workspace: bool,
    pub continue_in_background: bool,
    pub background_notice_shown: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_skills: Vec<ProjectSkills>,
    #[serde(default)]
    pub provider_paths: Vec<(ProviderKind, crate::target::Target, String)>,
    pub shortcuts: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectSkills {
    pub root: TargetPath,
    pub names: Vec<String>,
}

impl ProjectSkills {
    pub const NAMES: usize = 64;
    pub const PROJECTS: usize = 64;
    pub const FOLDERS: [&str; 2] = [".kimi-code/skills", ".agents/skills"];
    const SHOWN: usize = 5;

    pub fn warning(names: &[String], provider: &str, sent: bool, russian: bool) -> String {
        let mut list = names[..names.len().min(Self::SHOWN)].join(", ");
        if names.len() > Self::SHOWN {
            let more = names.len() - Self::SHOWN;
            list.push_str(&if russian { format!(" и ещё {more}") } else { format!(" and {more} more") });
        }
        let advice = match (sent, russian) {
            (false, false) => "If you do not trust this folder, check them before sending a message.",
            (false, true) => "Если не доверяете этой папке, проверьте их перед отправкой сообщения.",
            (true, false) => "Check them if you do not trust this folder.",
            (true, true) => "Проверьте их, если не доверяете этой папке.",
        };
        if russian {
            format!("В проекте есть собственные навыки: {list}. {provider} подключает их без подтверждения. {advice}")
        } else {
            format!("This project adds its own skills: {list}. {provider} loads them without asking. {advice}")
        }
    }

    pub fn places(&self) -> String {
        Self::FOLDERS.map(|folder| format!("{}/{folder}", self.root.path)).join("\n")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposerFooter {
    pub project: bool,
    pub target: bool,
    pub workers: bool,
    pub model: bool,
    pub effort: bool,
    pub context: bool,
    pub permissions: bool,
    pub status: bool,
    pub pet: bool,
}

impl Default for ComposerFooter {
    fn default() -> Self {
        Self { project: true, target: true, workers: true, model: true, effort: true, context: true, permissions: true, status: true, pet: true }
    }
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
            window: None,
            logins: Vec::new(),
            hidden_logins: Vec::new(),
            npm_repairs: Vec::new(),
            limit_policy: Default::default(),
            quota_pins: Vec::new(),
            table_zoom: 100,
            statistics_straight: false,
            statistics_chart: None,
            statistics_metric: Default::default(),
            statistics_group: Default::default(),
            statistics_interval: Default::default(),
            statistics_range: Default::default(),
            sidebar: SidebarPreferences::default(),
            activity_detail: ActivityDetail::Standard,
            reading_width: 760,
            theme: ThemeChoice::System,
            language: Language::English,
            enter_sends: true,
            model_titles: true,
            claude_model_titles: true,
            discover_cli_history: false,
            prompt_suggestions: true,
            sidebar_open: true,
            sidebar_width: 276.0,
            text_scale: 1.0,
            claude: true,
            acp: Default::default(),
            opencode_server: OpenCodeServer::Auto,
            opencode: Default::default(),
            qwen_daemon: QwenDaemonMode::Auto,
            codex: true,
            zcode: false,
            antigravity: false,
            codex_ui: CodexUi::default(),
            last_import_provider: None,
            preferred: ProviderKind::Claude,
            provider_defaults: Default::default(),
            provider_paths: Vec::new(),
            project_models: Vec::new(),
            default_access: DefaultAccess::Ask,
            reduce_motion: false,
            window_attention: true,
            notifications: Notifications::default(),
            muted_projects: Default::default(),
            muted_chats: Default::default(),
            appearance: Appearance::default(),
            footer: ComposerFooter::default(),
            git_stats: true,
            git_turns: false,
            git_untracked: true,
            chat_copies: false,
            working: true,
            working_open: true,
            working_limit: WorkingLimit::default(),
            show_limits: true,
            show_process_usage: true,
            keep_awake: false,
            reset_times: true,
            auto_refresh: true,
            auto_updates: true,
            provider_updates: None,
            refresh_minutes: 15,
            project_icons: true,
            always_close: false,
            restore_workspace: true,
            background_notice_shown: false,
            project_skills: Vec::new(),
            continue_in_background: cfg!(any(windows, target_os = "linux")),
            shortcuts: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub desktop: bool,
    pub questions: bool,
    pub sounds: bool,
    #[serde(default)]
    pub titles: Option<bool>,
    pub previews: bool,
    pub background_only: bool,
    pub other_chats: bool,
    pub quiet: bool,
    pub replies: bool,
    pub errors: bool,
    pub approvals: bool,
    pub agents: bool,
    pub tasks: bool,
}

impl Notifications {
    fn legacy() -> Self {
        Self { titles: None, ..Self::default() }
    }

    pub fn show_titles(self) -> bool {
        self.titles.unwrap_or(self.previews)
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self { desktop: true, questions: true, sounds: true, titles: Some(true), previews: false, background_only: false, other_chats: true, quiet: true, replies: true, errors: true, approvals: true, agents: false, tasks: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub transparent: bool,
    pub blur: bool,
    pub blur_strengths: Option<[u8; 3]>,
    pub background: u8,
    pub sidebar: u8,
    pub conversation: u8,
    pub accent: u8,
    pub shimmer: bool,
    pub compact: bool,
    pub reading_font: u8,
    pub ui_family: String,
    pub reading_family: String,
    pub code_family: String,
    pub line_height: u8,
    pub collapse_prompts: bool,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            transparent: false,
            blur: false,
            blur_strengths: None,
            background: 90,
            sidebar: 88,
            conversation: 92,
            accent: 0,
            shimmer: true,
            compact: false,
            reading_font: 0,
            ui_family: String::new(),
            reading_family: String::new(),
            code_family: String::new(),
            line_height: 0,
            collapse_prompts: true,
        }
    }
}

impl Appearance {
    pub fn blur_levels(&self) -> [u8; 3] {
        self.blur_strengths.unwrap_or([if self.blur { 50 } else { 0 }; 3]).map(|level| level.min(100))
    }
}

impl Settings {
    pub fn provider_path(&self, provider: ProviderKind, target: &crate::target::Target) -> Option<&str> {
        self.provider_paths.iter().find(|(p, t, _)| *p == provider && t == target).map(|(_, _, path)| path.as_str())
    }

    pub const REFRESH_INTERVALS: [u8; 4] = [5, 15, 30, 60];

    pub fn refresh_interval(&self) -> u8 {
        if Self::REFRESH_INTERVALS.contains(&self.refresh_minutes) {
            self.refresh_minutes
        } else {
            15
        }
    }

    pub fn unknown_skills(&self, found: &ProjectSkills) -> Vec<String> {
        let known = self.project_skills.iter().find(|known| known.root == found.root);
        found.names.iter().filter(|name| known.is_none_or(|known| !known.names.contains(name))).cloned().collect()
    }

    pub fn remember_skills(&mut self, found: ProjectSkills) {
        self.project_skills.retain(|known| known.root != found.root);
        let excess = (self.project_skills.len() + 1).saturating_sub(ProjectSkills::PROJECTS);
        self.project_skills.drain(..excess);
        self.project_skills.push(found);
    }

    pub fn enabled(&self, provider: ProviderKind) -> bool {
        match provider {
            ProviderKind::Claude => self.claude,
            ProviderKind::Codex => self.codex,
            ProviderKind::ZCode => self.zcode,
            ProviderKind::Antigravity => self.antigravity,
            ProviderKind::Acp(agent) => self.acp.contains(&agent),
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

impl Language {
    pub const OPTIONS: [Self; 3] = [Self::System, Self::English, Self::Russian];

    pub fn russian(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::English => false,
            Self::Russian => true,
        }
    }

    fn read_setting<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        if !source.is_human_readable() {
            return Self::deserialize(source);
        }
        let value = std::borrow::Cow::<'de, str>::deserialize(source)?;
        let text = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&value);
        Ok(Self::deserialize(text).unwrap_or(Self::English))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedContext {
    pub external: NativeId,
    pub model: Option<String>,
    pub effective_model: Option<String>,
    pub usage: crate::event::ContextUsage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenCodeRecovery {
    pub external: NativeId,
    pub message: NativeId,
    pub replies: Vec<OpenCodeReply>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenCodeReply {
    pub key: NativeId,
    pub block: BlockId,
    pub revision: u32,
    pub at_ms: i64,
    pub complete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionHistory {
    #[serde(skip)]
    pub qwen_cursor: Option<Arc<crate::session::QwenCursor>>,
    #[serde(skip)]
    pub qwen_legacy: Option<Arc<[String; 2]>>,
    #[serde(skip)]
    pub opencode_recovery: Option<Arc<OpenCodeRecovery>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode_parent: Option<NativeId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub qwen_native: bool,
    #[serde(rename = "claude_unwritten", skip_serializing_if = "std::ops::Not::not")]
    pub deferred_creation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zcode_turn: Option<NativeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<u64>,
    pub review: Option<ReviewOrigin>,
    pub forked_from: Option<NativeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchPoint>,
    pub account: Option<u64>,
    pub issue: Option<crate::event::DisconnectReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<SavedContext>,
    pub previous: Vec<(NativeId, Option<u64>)>,
    pub source: Option<HistorySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_stamp: Option<ImportStamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qwen_parent: Option<NativeId>,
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
    #[serde(default)]
    pub record_digest: Option<[u8; 32]>,
    #[serde(default)]
    pub recovered: bool,
    #[serde(default)]
    pub grouped: bool,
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
