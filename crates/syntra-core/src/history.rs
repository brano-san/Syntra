use crate::command::Attachment;
use crate::event::{ImageSource, Operation, OperationResult, ProviderKind};
use crate::ids::NativeId;
use crate::records::HistorySource;
use crate::target::TargetPath;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub lineage: Lineage,
    pub provider: ProviderKind,
    pub file: TargetPath,
    pub source: HistorySource,
    pub title: String,
    pub model: Option<String>,
    pub date: Option<String>,
    pub at_ms: i64,
    pub last_activity_ms: i64,
    pub count: Option<u32>,
    pub size: u64,
    pub damaged: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lineage {
    pub legacy_profiles: Arc<[u64]>,
    pub parent: Option<NativeId>,
    pub forked_from: Option<NativeId>,
    pub segments: Vec<(TargetPath, u64)>,
    pub agents: Vec<Preview>,
    pub recovered: bool,
    pub outcome: Option<crate::event::WorkerStatus>,
    pub archived: bool,
    pub client: Option<String>,
}

impl Preview {
    pub fn profiles(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.source.profile).chain(self.lineage.legacy_profiles.iter().copied())
    }
}

pub const PAGE: usize = 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub rows: Vec<Arc<Preview>>,
    pub unreadable: u32,
    pub unavailable: u32,
    pub oversized: u32,
    pub truncated: bool,
}

pub enum Record {
    User { key: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Assistant { key: NativeId, text: String },
    Tool { key: NativeId, operation: Operation },
    Result { key: NativeId, result: OperationResult },
    Image { key: NativeId, image: ImageSource, alt: String, operation: Option<NativeId> },
    Notice(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ComparisonIssue {
    Offline,
    AccountChanged,
    ProfileChanged,
    SignedOut,
    UnverifiedAccount,
    Missing,
    Denied,
    IdentityChanged,
    ChangedWhileReading,
    Incomplete,
    TooLarge,
    Unreadable,
    Disabled,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Difference {
    Identical,
    Appended,
    MessagesOnly,
    Diverged,
    Unverified,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub difference: Difference,
    pub size: u64,
    pub modified_ms: i64,
    pub account_verified: bool,
    pub messages: Vec<ComparedMessage>,
    pub truncated: bool,
    pub warnings: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComparedMessage {
    pub user: bool,
    pub text: String,
}

pub type ComparisonResult = Result<Comparison, ComparisonIssue>;

pub struct Archive {
    pub preview: Preview,
    pub records: Vec<(i64, Record)>,
    pub warnings: u32,
    pub agents: Vec<Archive>,
}
