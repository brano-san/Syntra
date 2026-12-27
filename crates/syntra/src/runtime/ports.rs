use super::*;
use syntra_core::transcript::Block;
use syntra_host::proto::{Cleanup, HostError, Reply, Request};
use syntra_providers::LaunchPlan;
use syntra_ui::effect::{DecodedImage, OpenAction};
use syntra_ui::model::TextPosition;
use std::ops::Range;

#[derive(Debug, Clone)]
pub enum Error {
    Busy,
    Closed,
    Cancelled,
    TooLarge,
    InvalidData,
    Unsupported,
    TargetMismatch,
    #[cfg(windows)]
    Activated,
    Host(HostError),
    Service(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host(error) => write!(f, "{error}"),
            Self::Service(message) => f.write_str(message),
            Self::Busy => f.write_str(syntra_core::phrase!("The queue is full. Try again later.", "Очередь заполнена. Повторите позже.")),
            Self::Closed => f.write_str(syntra_core::phrase!("Connection closed", "Соединение закрыто")),
            Self::Cancelled => f.write_str(syntra_core::phrase!("Operation cancelled", "Операция отменена")),
            Self::TooLarge => f.write_str(syntra_core::phrase!("Size limit exceeded", "Превышено ограничение размера")),
            Self::InvalidData => f.write_str(syntra_core::phrase!("Invalid data or path", "Неверные данные или путь")),
            Self::Unsupported => f.write_str(syntra_core::phrase!("Operation not supported", "Операция не поддерживается")),
            #[cfg(windows)]
            Self::Activated => f.write_str(syntra_core::phrase!("Switched to Syntra", "Открыто окно Syntra")),
            Self::TargetMismatch => f.write_str(syntra_core::phrase!("Target, account or home directory changed", "Изменилась цель, учётная запись или домашняя папка")),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Service(format!("{} ({error})", syntra_core::phrase!("System operation failed", "Ошибка системной операции")))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Default)]
pub struct Startup {
    pub russian_system: bool,
    pub snapshot: Snapshot,
    pub highest_id: u64,
    pub streams: HashMap<SessionId, Vec<(NativeId, u32)>>,
    pub facts: HashMap<Target, TargetFacts>,
}

pub struct Ports {
    pub host: Box<dyn HostPort>,
    pub store: Box<dyn StorePort>,
    pub adapters: Box<dyn AdapterFactory>,
    pub work: Arc<dyn WorkPort>,
    pub ui: Box<dyn UiSink>,
}

pub trait UiSink: Send {
    fn push(&mut self, update: Update);
    fn wake(&self);
}

pub trait AdapterFactory: Send {
    fn create(&self, connection: ConnectionId, scope: &QuotaScope, session: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>>;
}

pub trait HostPort: Send {
    fn activate(&mut self, _generation: ConnectionId) {}
    fn abort(&mut self, _generation: ConnectionId) {}
    fn send(&mut self, command: HostCommand) -> Result<()>;
}

pub enum HostCommand {
    Connect { target: Target, generation: ConnectionId },
    Spawn { generation: ConnectionId, connection: ConnectionId, launch: LaunchPlan },
    Write { connection: ConnectionId, bytes: Vec<u8>, urgent: bool, tag: Option<NativeId> },
    StdoutCredit(bool),
    Kill { connection: ConnectionId, grace: Duration },
    Shutdown { generation: ConnectionId, deadline: Instant },
}

pub enum HostEvent {
    Ready { generation: ConnectionId, facts: TargetFacts },
    Refused { generation: ConnectionId, error: HostError },
    Lost { generation: ConnectionId, reason: String },
    Spawned { connection: ConnectionId, executable: String },
    SpawnFailed { connection: ConnectionId, error: HostError },
    Line { connection: ConnectionId, bytes: Vec<u8> },
    LineTooLong { connection: ConnectionId },
    Written { connection: ConnectionId, tag: Option<NativeId> },
    Exited { connection: ConnectionId, code: Option<i32>, signal: Option<i32>, stderr_tail: String, truncated: bool, cleanup: Cleanup },
    Drained { generation: ConnectionId, cleanup: Cleanup },
}

pub trait StorePort: Send {
    fn send(&mut self, ticket: u64, write: Write) -> Result<()>;
}

pub enum Write {
    Decision(syntra_store::Decision),
    Fork { parent: SessionId, connection: Option<ConnectionId>, revision: u64, background: bool, session: Box<syntra_ui::effect::StoredSession> },
    Commit(Vec<Batch>),
    Import { request: u64, session: Box<syntra_ui::effect::StoredSession>, batches: Vec<Batch>, warnings: u32 },
    History { meta: Box<SessionMeta>, expected: Option<NativeId>, boundary: Option<Batch> },
    Submit { batch: Batch, draft_revision: u64 },
    BindExternal { session: SessionId, external: NativeId, facts: TargetFacts },
    Facts { target: Target, facts: TargetFacts },
    Create(SessionMeta),
    Save(Effect),
    Icon { project: ProjectId, original: Option<Vec<u8>> },
    Quota(QuotaCache),
    Checkpoint,
    Flush,
}

pub struct Ack {
    pub ticket: u64,
    pub result: Result<Vec<Update>>,
}

pub type CopyText = fn(&[Arc<Block>], TextPosition, TextPosition, &mut String, bool, &str);

pub trait WorkPort: Send + Sync {
    fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply>;
    fn upload(&self, root: &TargetPath, name: &str, bytes: Vec<u8>, cancel: &Cancellation) -> Result<TargetPath>;
    fn read(&self, effect: Effect, cancel: &Cancellation) -> Result<Update>;
    fn page(&self, session: SessionId, stream: &Scope, range: Range<u32>, cancel: &Cancellation) -> Result<Vec<Arc<Block>>>;
    fn copy_text(&self) -> CopyText;
    fn embedded(&self, _: DecodedImage, _: OpenAction, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn resource(&self, source: TargetPath, action: OpenAction, line: Option<u32>, image: Option<DecodedImage>, cancel: &Cancellation) -> Result<()>;
    fn open_url(&self, url: &str, cancel: &Cancellation) -> Result<()>;
}
