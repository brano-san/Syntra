use super::QuotaScope;
use crate::command::ProviderSettings;
use crate::event::UsageLimit;
use crate::ids::{NativeId, SessionId, WorkspaceId};
use crate::records::SessionMeta;
use crate::target::{TargetFacts, TargetPath};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_INTERRUPTED: usize = 1024;
pub const CONTINUE_INSTRUCTION: &str = "Continue the interrupted task from the last confirmed step in this conversation. Preserve completed work. Do not repeat actions. If the outcome of an operation is uncertain, stop and ask for review.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitPolicy {
    #[default]
    Ask,
    Automatic,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitChoice {
    Schedule,
    Cancel,
    Refresh,
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitPhase {
    Question,
    Automatic,
    Consented,
    Paused,
    Review,
    Dispatching,
    Running,
}

impl LimitPhase {
    pub fn scheduled(self) -> bool {
        matches!(self, Self::Automatic | Self::Consented)
    }
    pub fn reconcile(self, policy: LimitPolicy) -> Self {
        match (self, policy) {
            (Self::Automatic, LimitPolicy::Ask | LimitPolicy::Nothing) | (Self::Question | Self::Consented, LimitPolicy::Nothing) => Self::Paused,
            _ => self,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMark {
    pub relative: String,
    pub size: u64,
    pub tail: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionWatch {
    #[default]
    Unknown,
    Marked(SessionMark),
    Allowed {
        at_ms: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interruption {
    pub session: SessionId,
    pub generation: NativeId,
    pub limit: UsageLimit,
    pub phase: LimitPhase,
    pub scope: QuotaScope,
    pub account: Option<u64>,
    pub external: NativeId,
    pub workspace: WorkspaceId,
    pub root: TargetPath,
    pub facts: Option<Arc<TargetFacts>>,
    pub settings: ProviderSettings,
    pub applied: ProviderSettings,
    pub model: Option<String>,
    pub version: Option<String>,
    pub executable: Option<String>,
    pub interrupted_ms: i64,
    pub blocks: u32,
    #[serde(default)]
    pub watch: SessionWatch,
}

impl Interruption {
    pub fn withdraw(&mut self) {
        if matches!(self.watch, SessionWatch::Allowed { .. }) {
            self.watch = SessionWatch::Unknown;
        }
    }

    pub fn matches(&self, meta: &SessionMeta) -> bool {
        self.session == meta.id
            && !meta.archived
            && meta.history.issue.is_none()
            && self.scope.provider == meta.provider
            && self.scope.login == meta.history.login
            && self.scope.target == meta.root.target
            && self.workspace == meta.workspace
            && self.root == meta.root
            && self.facts == meta.facts
            && self.settings == meta.settings
            && meta.external_id.as_ref() == Some(&self.external)
    }

    pub fn new_phase(policy: LimitPolicy, safe: bool, measurable: bool) -> LimitPhase {
        if !safe {
            return LimitPhase::Review;
        }
        match policy {
            LimitPolicy::Ask => LimitPhase::Question,
            LimitPolicy::Automatic if measurable => LimitPhase::Automatic,
            _ => LimitPhase::Paused,
        }
    }
}
