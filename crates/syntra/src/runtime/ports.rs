use super::*;
use syntra_core::phrase;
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
    CommitFailures(HashMap<SessionId, String>),
    Service(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host(error) => write!(f, "{error}"),
            Self::CommitFailures(errors) => f.write_str(errors.values().next().map_or(phrase!("History write failed.", "Не удалось записать историю."), String::as_str)),
            Self::Service(message) => f.write_str(message),
            Self::Busy => f.write_str(phrase!("Syntra’s task queue is full. Wait for a task to finish and try again.", "Очередь задач Syntra заполнена. Дождитесь завершения одной из задач и повторите попытку.")),
            Self::Closed => f.write_str(phrase!("The connection to the background service closed. Check the connection before continuing.", "Связь с фоновой службой прервалась. Проверьте подключение перед продолжением.")),
            Self::Cancelled => f.write_str(phrase!("The request was cancelled before it finished.", "Запрос отменён до завершения.")),
            Self::TooLarge => f.write_str(phrase!("Syntra cannot process this much data at once. Select a smaller item or split the request.", "Объём данных превышает лимит Syntra. Выберите меньший файл или разделите запрос на части.")),
            Self::InvalidData => f.write_str(phrase!("Syntra could not validate the data. Reopen the item to load the latest version.", "Не удалось проверить данные. Откройте элемент заново, чтобы загрузить актуальную версию.")),
            Self::Unsupported => f.write_str(phrase!("This action is unavailable in the selected environment. Check the environment and provider version.", "Это действие недоступно в выбранной среде. Проверьте среду и версию провайдера.")),
            #[cfg(windows)]
            Self::Activated => f.write_str(syntra_core::phrase!("Switched to Syntra", "Открыто окно Syntra")),
            Self::TargetMismatch => f.write_str(phrase!("The environment, account or home folder no longer matches. Reconnect using the original profile.", "Изменилась среда, учётная запись или домашняя папка. Подключитесь с исходным профилем.")),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn context(self, action: &str) -> Self {
        if matches!(self, Self::Cancelled) {
            return self;
        }
        Self::Service(format!("{action} {self}"))
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        let message = match error.kind() {
            NotFound => phrase!("The file or folder was not found. Check that it still exists.", "Файл или папка не найдены. Проверьте, не переместили ли их."),
            AlreadyExists => phrase!("That name is already in use. Choose a different name.", "Это имя уже занято. Выберите другое имя."),
            PermissionDenied | ReadOnlyFilesystem => phrase!("Access denied. Check permissions and whether the file is in use.", "Нет доступа. Проверьте права и не занят ли файл другой программой."),
            StorageFull | QuotaExceeded => phrase!("Not enough free space. Free up disk space or check your storage quota.", "Недостаточно места. Освободите место на диске или проверьте квоту."),
            IsADirectory => phrase!("A folder was selected. Choose a file.", "Выбрана папка. Укажите файл."),
            NotADirectory => phrase!("Part of the path points to a file. Choose an existing folder.", "Часть пути указывает на файл. Выберите существующую папку."),
            InvalidFilename => phrase!("The file name is invalid or too long. Use a shorter name without special characters.", "Недопустимое или слишком длинное имя файла. Укажите короткое имя без специальных символов."),
            TimedOut => phrase!("The system did not respond in time. Check the connection.", "Система не ответила вовремя. Проверьте подключение."),
            BrokenPipe | ConnectionReset | ConnectionAborted | NotConnected => return Self::Closed,
            UnexpectedEof | InvalidData => phrase!("The data is incomplete or unreadable. Check the source file.", "Данные неполные или повреждены. Проверьте исходный файл."),
            OutOfMemory => phrase!("Not enough memory. Close unused apps and try again.", "Недостаточно памяти. Закройте лишние приложения и повторите попытку."),
            _ => phrase!("The operating system could not complete the request.", "Операционная система не смогла выполнить запрос."),
        };
        match error.raw_os_error() {
            Some(code) => Self::Service(format!("{message} ({} {code})", phrase!("OS error", "Код ОС"))),
            None => Self::Service(message.into()),
        }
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
    Spawn { generation: ConnectionId, connection: ConnectionId, provider: ProviderKind, launch: LaunchPlan, refresh_path: bool },
    RefreshPath { generation: ConnectionId, launch: LaunchPlan },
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
    LineTooLong { connection: ConnectionId, shared: bool },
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
    Reload(SessionId),
    Import { request: u64, session: Box<syntra_ui::effect::StoredSession>, batches: Vec<Batch>, warnings: u32 },
    History { meta: Box<SessionMeta>, expected: Option<NativeId>, boundary: Option<Batch> },
    Submit { batch: Batch, draft_revision: u64 },
    BindExternal { session: SessionId, external: NativeId, facts: TargetFacts },
    Facts { target: Target, facts: TargetFacts },
    Create(SessionMeta),
    Save(Effect),
    Icon { project: ProjectId, original: Option<Vec<u8>>, source: Option<Vec<u8>>, icon: syntra_ui::effect::IconState, info: Option<syntra_ui::effect::IconInfo> },
    Quota(QuotaCache),
    Limits(QuotaCache),
    Reserve(SessionId, NativeId, QuotaCache),
    Checkpoint,
    Flush,
}

pub struct Ack {
    pub ticket: u64,
    pub result: Result<Vec<Update>>,
}

pub type CopyText = fn(&[Arc<Block>], TextPosition, TextPosition, &mut String, bool, &str, Option<&syntra_ui::transcript::copy::ActivityView>);

pub trait WorkPort: Send + Sync {
    fn image_store(&self) -> Result<Arc<syntra_store::Store>> {
        Err(Error::Unsupported)
    }
    fn save_original(&self, _: Vec<u8>, _: &'static str) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply>;
    fn request_progress(&self, target: &Target, request: Request, cancel: &Cancellation, _: &mut dyn FnMut(syntra_core::maintenance::InstallProgress)) -> Result<Reply> {
        self.request(target, request, cancel)
    }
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
