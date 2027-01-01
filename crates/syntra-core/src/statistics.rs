use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use crate::{event::ProviderKind, transcript::TurnSummary};

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Range {
    Today,
    Yesterday,
    Hours,
    Week,
    Month,
    Seven,
    #[default]
    Thirty,
    Ninety,
    Year,
    All,
    Custom(String, String),
}
#[derive(Clone, Debug, PartialEq, Default, Serialize)]
pub struct Query {
    pub range: Range,
    pub shift: i32,
    pub filters: BTreeMap<Dimension, BTreeSet<String>>,
    pub group: Dimension,
    pub interval: Interval,
    pub search: String,
    pub page: usize,
    pub page_size: usize,
    pub history_chat: Option<u64>,
    pub calendar_shift: i32,
    pub split_models: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interval {
    #[default]
    Auto,
    Hour,
    Day,
    Week,
    Month,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Dimension {
    Origin,
    #[default]
    Provider,
    Model,
    Project,
    Conversation,
    Environment,
    Effort,
    Fast,
    Status,
    Account,
}
impl Dimension {
    pub const ALL: [Self; 10] = [Self::Origin, Self::Provider, Self::Model, Self::Project, Self::Conversation, Self::Environment, Self::Effort, Self::Fast, Self::Status, Self::Account];
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
    #[default]
    Tokens,
    Input,
    Output,
    Cached,
    Turns,
    Completed,
    Time,
    Commands,
    Files,
    Added,
    Removed,
    Errors,
    Hit,
    Duration,
    Tools,
    Waiting,
    Written,
    Reasoning,
    Agents,
    Prompts,
    FirstText,
}
impl Metric {
    pub const ALL: [Self; 21] = [
        Self::Prompts,
        Self::FirstText,
        Self::Tokens,
        Self::Input,
        Self::Output,
        Self::Cached,
        Self::Turns,
        Self::Completed,
        Self::Time,
        Self::Commands,
        Self::Files,
        Self::Added,
        Self::Removed,
        Self::Errors,
        Self::Hit,
        Self::Duration,
        Self::Tools,
        Self::Waiting,
        Self::Written,
        Self::Reasoning,
        Self::Agents,
    ];
    pub fn additive(self) -> bool {
        !matches!(self, Self::Errors | Self::Hit | Self::Duration | Self::FirstText)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub prompts: Option<u64>,
    pub first_ms: u64,
    pub first_n: u64,
    pub turns: u64,
    pub completed: u64,
    pub failures: u64,
    pub outcomes: u64,
    pub timed: u64,
    pub measured: u64,
    pub partial: u64,
    pub tokens: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached: Option<u64>,
    pub cache_base: Option<u64>,
    pub written: Option<u64>,
    pub reasoning: Option<u64>,
    pub milliseconds: u64,
    pub commands: Option<u64>,
    pub files: Option<u64>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
    pub agents: Option<u64>,
    pub tool_ms: Option<u64>,
    pub wait_ms: Option<u64>,
    pub fast: u64,
    pub fast_known: u64,
}
impl Totals {
    pub fn value(&self, metric: Metric) -> Option<f64> {
        use Metric::*;
        if self.turns == 0 {
            return None;
        }
        let ratio = |v: u64, n: u64| if n == 0 { None } else { Some(100. * v as f64 / n as f64) };
        Some(match metric {
            FirstText => return if self.first_n == 0 { None } else { Some(self.first_ms as f64 / self.first_n as f64) },
            Prompts => self.prompts?,
            Tokens => self.tokens?,
            Input => self.input?,
            Output => self.output?,
            Cached => self.cached?,
            Written => self.written?,
            Reasoning => self.reasoning?,
            Turns => self.turns,
            Completed => self.completed,
            Time => (self.timed > 0).then_some(self.milliseconds)?,
            Commands => self.commands?,
            Files => self.files?,
            Added => self.added?,
            Removed => self.removed?,
            Agents => self.agents?,
            Tools => self.tool_ms?,
            Waiting => self.wait_ms?,
            Hit => return ratio(self.cached?, self.cache_base?).map(|v| v.clamp(0., 100.)),
            Errors => return ratio(self.failures, self.outcomes),
            Duration => return if self.timed == 0 { None } else { Some(self.milliseconds as f64 / self.timed as f64) },
        } as f64)
    }
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Group {
    pub label: String,
    pub provider: String,
    pub totals: Totals,
    pub p50_ms: Option<u64>,
    pub p95_ms: Option<u64>,
    pub conversations: usize,
    pub dominant: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry<U = crate::event::TurnUsage> {
    #[serde(default)]
    pub prompt: Option<bool>,
    pub session: u64,
    pub project: u64,
    pub block: u32,
    pub provider: ProviderKind,
    pub environment: String,
    pub account: Option<u64>,
    pub status: String,
    pub date: String,
    pub at: i64,
    pub summary: TurnSummary<U>,
    pub activity_known: bool,
}
impl Entry {
    pub fn key(&self, dim: Dimension) -> String {
        match dim {
            Dimension::Origin => self.prompt.map(|p| if p { "user" } else { "worker" }.to_owned()).unwrap_or_default(),
            Dimension::Provider => self.provider.label().into(),
            Dimension::Model => self.summary.model.clone().unwrap_or_default(),
            Dimension::Effort => self.summary.effort.clone().unwrap_or_default(),
            Dimension::Project => self.project.to_string(),
            Dimension::Conversation => self.session.to_string(),
            Dimension::Environment => self.environment.clone(),
            Dimension::Fast => self.summary.fast.map(|f| f.to_string()).unwrap_or_default(),
            Dimension::Status => self.status.clone(),
            Dimension::Account => self.account.map(|a| a.to_string()).unwrap_or_default(),
        }
    }
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct ChatUsage {
    pub session: u64,
    pub date: String,
    pub turns: usize,
    pub tokens: Option<u64>,
    pub measured: usize,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Bucket {
    pub tracked: bool,
    pub timestamp: String,
    pub label: String,
    pub totals: Totals,
    pub series: BTreeMap<String, Totals>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub weekday: usize,
    pub from: String,
    pub to: String,
    pub zone: String,
    pub interval: Interval,
    pub indexing: bool,
    pub wall_ms: u64,
    pub sessions: usize,
    pub total: Totals,
    pub previous: Totals,
    pub first: String,
    pub incomplete: bool,
    pub unreadable: usize,
    pub distribution: BTreeMap<String, Group>,
    pub providers: BTreeMap<String, Group>,
    pub models: BTreeMap<String, Group>,
    pub projects: BTreeMap<String, Group>,
    pub choices: BTreeMap<Dimension, BTreeSet<String>>,
    pub chart: Vec<Bucket>,
    pub days: BTreeMap<String, Totals>,
    pub history: Vec<Entry>,
    pub chats: Vec<ChatUsage>,
    pub history_count: usize,
    pub today: String,
    pub midnight_ms: u64,
}
pub const PAGE: usize = 64;
impl Query {
    pub fn limit(&self) -> usize {
        match self.page_size {
            8 | 16 | 32 | PAGE => self.page_size,
            _ => 16,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Load,
    Clear,
    Export(std::path::PathBuf, Dataset),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Dataset {
    Summary,
    Models,
    Projects,
    Turns,
}
