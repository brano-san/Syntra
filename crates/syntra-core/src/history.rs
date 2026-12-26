use crate::command::Attachment;
use crate::event::{Operation, OperationResult, ProviderKind};
use crate::ids::NativeId;
use crate::records::HistorySource;
use crate::target::TargetPath;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub provider: ProviderKind,
    pub file: TargetPath,
    pub source: HistorySource,
    pub title: String,
    pub model: Option<String>,
    pub date: Option<String>,
    pub at_ms: i64,
    pub count: Option<u32>,
    pub size: u64,
    pub damaged: bool,
}

pub const PAGE: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub rows: Vec<Arc<Preview>>,
    pub unreadable: u32,
    pub truncated: bool,
}

pub enum Record {
    User { key: NativeId, text: Arc<str>, attachments: Vec<Attachment> },
    Assistant { key: NativeId, text: String },
    Tool { key: NativeId, operation: Operation },
    Result { key: NativeId, result: OperationResult },
    Notice(String),
}

pub struct Archive {
    pub preview: Preview,
    pub records: Vec<(i64, Record)>,
    pub warnings: u32,
}
