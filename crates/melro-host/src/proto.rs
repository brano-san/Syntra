use melro_core::target::TargetFacts;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_FRAME: usize = 1 << 20;
pub const MAX_CHUNK: usize = 64 << 10;
pub const PROCESS_WINDOW: u32 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcessId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToHost {
    Hello { version: u16, client: String },
    Spawn { process: ProcessId, launch: Launch },
    Stdin { process: ProcessId, bytes: Vec<u8> },
    CloseStdin { process: ProcessId },
    Credit { process: ProcessId, bytes: u32 },
    Kill { process: ProcessId, grace_ms: u32 },
    Request { id: RequestId, request: Request },
    Cancel { id: RequestId },
    Ping { nonce: u64 },
    Goodbye,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromHost {
    Welcome { version: u16, facts: TargetFacts },
    Refused { version: u16, reason: String },
    Spawned { process: ProcessId, os_pid: u32, executable: String },
    SpawnFailed { process: ProcessId, error: HostError },
    Stdout { process: ProcessId, bytes: Vec<u8> },
    Stderr { process: ProcessId, bytes: Vec<u8> },
    Exited { process: ProcessId, code: Option<i32>, signal: Option<i32> },
    Reply { id: RequestId, result: Result<Reply, HostError> },
    Pong { nonce: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub program: Program,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    Path(String),
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Resolve { program: String },
    Stat { path: String, base: Option<String> },
    Read { path: String, offset: u64, limit: u32 },
    Write { path: String, bytes: Vec<u8>, create_new: bool },
    List { path: String, limit: u32 },
    Search { root: String, query: String, limit: u32 },
    GitStatus { path: String },
    GitDiff { path: String, file: Option<String>, limit: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Resolved { path: String, native: bool, version: Option<String> },
    Stat(FileStat),
    Bytes { bytes: Vec<u8>, total: u64 },
    Written,
    Entries { entries: Vec<DirEntry>, truncated: bool },
    GitStatus(GitStatus),
    Text { text: Arc<str>, truncated: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub path: String,
    pub directory: bool,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub directory: bool,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub root: String,
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changed: Vec<GitChange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitChange {
    pub path: String,
    pub code: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostError {
    pub kind: HostErrorKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostErrorKind {
    NotFound,
    PermissionDenied,
    ForeignExecutable,
    TooLarge,
    Cancelled,
    Unsupported,
    Io,
}
