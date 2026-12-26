mod schema;
mod model;
mod catalog;
mod queue;
mod blocks;
mod search;
mod service;

pub use melro_core::records::*;
pub use model::*;
pub use service::{Store, Ticket, Reads, write_stats};
pub use schema::SCHEMA_VERSION;
use melro_core::{ids::SessionId, target::TargetMismatch};
use rusqlite::{Connection, OptionalExtension};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::PathBuf, sync::Arc, fmt};

pub const PAGE_LIMIT: usize = 4 << 20;
pub const CHUNK_SIZE: usize = 64 << 10;
pub const TRASH_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub enum Error {
    Busy,
    Closed,
    Cancelled,
    Locked,
    NewerSchema(i64),
    Damaged(PathBuf),
    InvalidSchema,
    InvalidData,
    UnsupportedBody(u8),
    Missing,
    Trashed,
    TargetMismatch(TargetMismatch),
    AlreadyBound,
    DuplicateMessage,
    TooLarge,
    InvalidPatch,
    Revision { session: SessionId, expected: u64, from: u64 },
    Database(Arc<rusqlite::Error>),
    Io(Arc<std::io::Error>),
    Codec(postcard::Error),
    Record(Arc<serde_json::Error>),
    Layout(melro_core::layout::LayoutError),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(Arc::new(e))
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(Arc::new(e))
    }
}
impl From<postcard::Error> for Error {
    fn from(e: postcard::Error) -> Self {
        Self::Codec(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Record(Arc::new(e))
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use melro_core::phrase;
        f.write_str(match self {
            Self::Busy => phrase!("The history queue is full", "Очередь записи истории заполнена"),
            Self::Closed => phrase!("History storage is closed", "Хранилище истории закрыто"),
            Self::Cancelled => phrase!("Request cancelled", "Запрос отменён"),
            Self::Locked => phrase!("Melro is already running. Switch to its window.", "Melro уже запущен. Переключитесь на его окно."),
            Self::NewerSchema(_) => phrase!("Open this history with a newer version of Melro", "Откройте эту историю в более новой версии Melro"),
            Self::Damaged(_) => phrase!("The history database is damaged", "База истории повреждена"),
            Self::Missing => phrase!("Record not found", "Запись не найдена"),
            Self::Trashed => phrase!("Session deleted", "Сессия удалена"),
            Self::AlreadyBound | Self::TargetMismatch(_) => phrase!("The original target or session does not match", "Исходная цель или сессия не совпадает"),
            Self::TooLarge => phrase!("Record exceeds the size limit", "Превышен размер записи"),
            Self::DuplicateMessage => phrase!("Message already recorded. It was not sent again.", "Сообщение уже записано. Повторной отправки не было."),
            Self::Revision { .. } | Self::InvalidPatch => phrase!("History changes are out of sequence", "Нарушена последовательность изменений истории"),
            Self::Database(error) => return write!(f, "{} ({})", phrase!("History database error", "Ошибка базы истории"), error),
            Self::Io(error) => return write!(f, "{} ({})", phrase!("History file error", "Ошибка файла истории"), error),
            _ => phrase!("Invalid history data", "Неверные данные истории"),
        })
    }
}
impl std::error::Error for Error {}

fn encode<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    Ok(postcard::to_stdvec(v)?)
}
fn to_record<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(v)?)
}
fn from_record<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    Ok(serde_json::from_slice(bytes)?)
}
fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (value, rest) = postcard::take_from_bytes(bytes)?;
    if !rest.is_empty() {
        return Err(Error::InvalidData);
    }
    Ok(value)
}
fn revision(db: &Connection, s: SessionId) -> Result<u64> {
    let (rev, deleted): (u64, bool) = db.prepare_cached("SELECT revision,deleted_ms IS NOT NULL FROM sessions WHERE id=?")?.query_row([s.0], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or(Error::Missing)?;
    if deleted {
        Err(Error::Trashed)
    } else {
        Ok(rev)
    }
}
fn high(db: &Connection, id: u64) -> Result<()> {
    db.prepare_cached("UPDATE schema_version SET highest=max(highest,?)")?.execute([id])?;
    Ok(())
}
