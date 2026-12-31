mod error;
mod schema;
mod model;
mod catalog;
mod queue;
mod blocks;
mod search;
mod service;
mod statistics;
mod trash;
mod images;
pub use images::{ImageData, ImageOrigin, ImagePreview, StoredImage};

pub use syntra_core::records::*;
pub use model::*;
pub use service::{Store, Ticket, Reads, write_stats, Decision, DecisionStep};
pub use schema::{SCHEMA_VERSION, backups, compatible_backup};
use syntra_core::{ids::SessionId, target::TargetMismatch};
use rusqlite::{Connection, OptionalExtension};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::PathBuf, sync::Arc};

pub const PAGE_LIMIT: usize = 4 << 20;
pub const CHUNK_SIZE: usize = 64 << 10;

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
    WalUnavailable,
    BackupNameExhausted,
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
    Layout(syntra_core::layout::LayoutError),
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
