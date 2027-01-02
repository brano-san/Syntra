use super::*;
use syntra_core::phrase;
use syntra_host::proto::{Request, Reply, HostErrorKind};
use syntra_ui::effect::{FilePreview, OpenAction, ResolvedLink, web_link as url};
use syntra_core::command::Attachment;
use syntra_core::git::{AgentEdit, EditAction, EditResult, GitData};
use std::path::Path;

pub(super) const LIMIT: usize = 64 << 20;
const PREVIEW_LIMIT: usize = 1 << 20;

mod git;
mod maintenance;
mod antigravity;
pub(super) use antigravity::Oversized;
pub(super) use maintenance::maintenance_message;
mod capture;
pub(super) use capture::read_source;

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Git,
    TurnStart(SessionId, ConnectionId),
    ReadGit(u64),
    Edit(SessionId, u64),
    Copy,
    History,
    Import(u64, ProviderKind),
    Discover(u64),
    Compare(u64),
    Session(SessionId),
    Export(u64),
    InspectTurn(u64),
    Statistics(u64),
    TurnUsage(u64),
    Spend(SessionId),
    TurnGit(u64),
    LocalModels(u64),
    Access(ProviderKind),
    Utility(u64),
    Maintenance(u64),
    Download(u64),
    Authentication(ConnectionId),
    Antigravity(ConnectionId),
    AntigravityIdentity(ConnectionId),
    Media(SessionId, ConnectionId),
    Skills(SessionId),
    Fonts(u64),
    FileSuggestions(u64),
    Find(SessionId),
    Icon(ProjectId),
    AutoIcon(ProjectId),
    Choices(ProjectId),
    Image(u64),
    CheckImage(u64),
    Capture(SessionId),
    Transcript(SessionId),
    GalleryIndex(u64),
    GalleryPage(u64),
    Attach(SessionId),
    CheckAttachments(u64),
    Preview(u64),
    Link(u64),
    Other(&'static str),
}
impl Key {
    fn of(effect: &Effect) -> Self {
        match effect {
            Effect::WatchGit { .. } => Key::Git,
            Effect::ReadGit { request, .. } => Key::ReadGit(*request),
            Effect::ReviewEdit { request, session, .. } => Key::Edit(*session, *request),
            Effect::CopyRange { .. } => Key::Copy,
            Effect::CheckAttachments { request, .. } => Key::CheckAttachments(*request),
            Effect::Statistics { request, .. } => Key::Statistics(*request),
            Effect::SearchHistory { .. } => Key::History,
            Effect::BrowseImport { request, provider, .. } => Key::Import(*request, *provider),
            Effect::DiscoverHistory { request, .. } => Key::Discover(*request),
            Effect::CompareHistory { request, .. } => Key::Compare(*request),
            Effect::ExportChat { request, .. } => Key::Export(*request),
            Effect::InspectTurn { request, .. } => Key::InspectTurn(*request),
            Effect::LoadTurnUsage { request, .. } => Key::TurnUsage(*request),
            Effect::LoadTurnGit { request, .. } => Key::TurnGit(*request),
            Effect::ImportOne { request, entry, .. } => Key::Import(*request, entry.provider),
            Effect::Maintain { request, .. } => Key::Maintenance(*request),
            Effect::DownloadNpm { request, .. } => Key::Download(*request),
            Effect::LocalModels { request, .. } => Key::LocalModels(*request),
            Effect::InspectAccess { provider, .. } => Key::Access(*provider),
            Effect::ProjectSkills { session, .. } => Key::Skills(*session),
            Effect::Utility { request, .. } => Key::Utility(*request),
            Effect::ListFonts(request) => Key::Fonts(*request),
            Effect::FileSuggestions { request, .. } => Key::FileSuggestions(*request),
            Effect::FindInSession { session, .. } => Key::Find(*session),
            Effect::GalleryIndex { request, .. } => Key::GalleryIndex(*request),
            Effect::GalleryPage { request, .. } => Key::GalleryPage(*request),
            Effect::DecodeImage { key, .. } => Key::Image(*key),
            Effect::CheckImage { key, .. } => Key::CheckImage(*key),
            Effect::LocateImage { .. } => Self::Other(phrase!("Could not restore the image.", "Не удалось восстановить изображение.")),
            Effect::RestoreIcons(_) => Self::Other(phrase!("Could not restore project icons.", "Не удалось восстановить значки проектов.")),
            Effect::SetProjectIcon { project, .. } | Effect::RefreshIcon(project) | Effect::ChooseIcon { project, .. } => Key::Icon(*project),
            Effect::DiscoverIcons { project } => Key::Choices(*project),
            Effect::AttachFiles { session, .. } | Effect::StorePastedImage { session, .. } => Self::Attach(*session),
            Effect::OpenResource { action: OpenAction::Preview(key), .. } => Self::Preview(*key),
            Effect::OpenResource { action, .. } | Effect::EmbeddedImage { action, .. } | Effect::StoredImage { action, .. } => Self::Other(match action {
                OpenAction::Open => phrase!("Could not open the file or folder.", "Не удалось открыть файл или папку."),
                OpenAction::Reveal => phrase!("Could not show the file in its folder.", "Не удалось показать файл в папке."),
                OpenAction::Save => phrase!("Could not save a copy of the file.", "Не удалось сохранить копию файла."),
                OpenAction::CopyImage => phrase!("Could not copy the image.", "Не удалось скопировать изображение."),
                OpenAction::Preview(_) => phrase!("Preview unavailable.", "Предпросмотр недоступен."),
            }),
            Effect::ResolveLink { request, .. } => Self::Link(*request),
            Effect::OpenUrl { .. } => Self::Other(phrase!("Could not open the link.", "Не удалось открыть ссылку.")),
            Effect::LoadIndex { session, .. } | Effect::LoadLeaf { session, .. } | Effect::LoadBlocks { session, .. } => Self::Transcript(*session),
            _ => Self::Other(phrase!("Could not load the requested data.", "Не удалось загрузить запрошенные данные.")),
        }
    }
}

enum Check {
    OpenCode(Box<import::Imported>),
    TurnStart(SessionId, ConnectionId),
    Icon(icons::Task),
    History(Box<import::Check>),
    HistoryLauncher(String),
    Access(Box<syntra_host::proto::Launch>),
    Antigravity(ConnectionId, Box<Request>),
    Media(SessionId, ConnectionId, Vec<Attachment>, Oversized),
    Session(Box<import::Probe>),
    Edit(Box<AgentEdit>),
}

struct DiscoveryJob {
    id: u64,
    request: u64,
    workspaces: Vec<syntra_core::records::Workspace>,
    check: Box<import::Discovery>,
    cancel: Cancellation,
}

struct Job {
    id: u64,
    revisions: Vec<Option<u64>>,
    check: Option<Check>,
    effect: Effect,
    root: Option<TargetPath>,
    targets: Arc<[Target]>,
    cancel: Cancellation,
}

pub(super) struct Completed {
    id: u64,
    result: Result<Output>,
    failed_read: Option<Box<Update>>,
}

pub(super) fn read_failure(effect: &Effect) -> Option<Update> {
    match effect {
        Effect::LoadBlocks { session, stream, blocks } => Some(Update::BlocksFailed { session: *session, stream: stream.clone(), requested: blocks.clone() }),
        Effect::LoadLeaf { session, stream, block, leaf, from, .. } => Some(Update::LeafFailed { session: *session, stream: stream.clone(), block: *block, leaf: *leaf, from: *from }),
        Effect::LoadTurnGit { request, .. } => Some(Update::TurnGit { request: *request, git: None }),
        Effect::InspectAccess { provider, target } => Some(Update::ProviderAccess { provider: *provider, target: target.clone(), access: None }),
        _ => None,
    }
}

#[derive(Default)]
struct Output {
    agy_identity: Option<u64>,
    agy: Option<Box<syntra_core::maintenance::AntigravityProbe>>,
    media: Vec<(TargetPath, Vec<u8>)>,
    edit: Option<(SessionId, ConnectionId, NativeId, String)>,
    archive: Option<Box<import::Imported>>,
    comparison: Option<(Box<import::Check>, syntra_core::history::ComparisonResult)>,
    session: Option<(Box<import::Probe>, import::Finding)>,
    git: Option<Box<Reply>>,
    update: Option<Update>,
    spent: Vec<(NativeId, syntra_core::event::TurnUsage)>,
    skills: Option<syntra_core::records::ProjectSkills>,
    icon: Option<(ProjectId, Box<icons::Outcome>)>,
}

impl Completed {
    pub(super) fn spent(id: u64, spent: Vec<(NativeId, syntra_core::event::TurnUsage)>) -> Self {
        Self { id, result: Ok(Output { spent, ..Output::default() }), failed_read: None }
    }
}

impl From<Update> for Output {
    fn from(update: Update) -> Self {
        Self { update: Some(update), ..Self::default() }
    }
}

pub(super) struct Pool {
    git: git::Monitor,
    turn_heads: Sender<Job>,
    discovery: Option<Sender<DiscoveryJob>>,
    pub(super) spending: HashMap<Target, Sender<spend::Job>>,
    jobs: Sender<Job>,
    utility_jobs: Sender<Job>,
    captures: Sender<capture::Capture>,
    capture_keys: HashMap<u64, (SessionId, NativeId)>,
    image_requests: VecDeque<(u64, Effect)>,
    pub(super) deferred: VecDeque<(Target, Effect, usize)>,
    pub results: Receiver<Completed>,
    pub(super) sender: Sender<Completed>,
    maintenance: HashMap<u64, (QuotaScope, bool)>,
    installs: HashSet<u64>,
    utilities: HashMap<u64, (ProviderKind, Target)>,
    pending: HashMap<u64, (Key, Cancellation, usize)>,
    next: u64,
}

impl Pool {
    pub(super) fn blocks_restart(&self) -> bool {
        self.pending.values().any(|(key, _, _)| {
            matches!(key, Key::Capture(_) | Key::Import(..) | Key::Export(_) | Key::Edit(..) | Key::Utility(_) | Key::LocalModels(_) | Key::Maintenance(_) | Key::Authentication(_) | Key::Icon(_) | Key::Attach(_) | Key::CheckAttachments(_) | Key::Other(_))
        }) || self.deferred.iter().any(|(_, effect, _)| !matches!(effect, Effect::DownloadNpm { .. }))
    }

    pub(super) fn depths(&self) -> [usize; 4] {
        [self.jobs.len() + self.turn_heads.len() + self.utility_jobs.len(), self.deferred.len(), self.pending.values().map(|(_, _, b)| b).sum(), self.deferred.iter().map(|(_, _, b)| b).sum()]
    }
    pub fn new(port: Arc<dyn WorkPort>) -> std::io::Result<Self> {
        let (jobs, rx) = bounded::<Job>(64);
        let (utility_jobs, utilities_rx) = bounded::<Job>(8);
        let (captures, images) = bounded::<capture::Capture>(32);
        let (tx, results) = bounded(8);
        for (i, rx) in [rx.clone(), rx, utilities_rx.clone(), utilities_rx].into_iter().enumerate() {
            let images = if i < 2 { images.clone() } else { crossbeam_channel::never() };
            let tx = tx.clone();
            let port = port.clone();
            thread::Builder::new().name(format!("work-{i}")).spawn(move || loop {
                let completed = crossbeam_channel::select_biased! {
                    recv(images) -> capture => match capture {
                        Ok(capture) => capture.execute(port.as_ref()),
                        Err(_) => break,
                    },
                    recv(rx) -> job => {
                        let Ok(job) = job else { break };
                        job.complete(port.as_ref())
                    },
                };
                if tx.send(completed).is_err() {
                    break;
                }
            })?;
        }
        let (turn_heads, heads) = bounded::<Job>(8);
        let completed = tx.clone();
        thread::Builder::new().name("git-head".into()).spawn(move || {
            for job in heads {
                if completed.send(job.complete(port.as_ref())).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self {
            sender: tx,
            discovery: None,
            spending: HashMap::new(),
            maintenance: HashMap::new(),
            installs: HashSet::new(),
            utilities: HashMap::new(),
            git: git::Monitor::default(),
            turn_heads,
            jobs,
            utility_jobs,
            captures,
            capture_keys: HashMap::new(),
            image_requests: VecDeque::new(),
            results,
            deferred: VecDeque::new(),
            pending: HashMap::new(),
            next: 0,
        })
    }

    pub(super) fn track_spend(&mut self, session: SessionId, cancel: &Cancellation) -> u64 {
        self.next += 1;
        self.pending.insert(self.next, (Key::Spend(session), cancel.clone(), 0));
        self.next
    }

    pub(super) fn cancel_spend(&self, session: SessionId) {
        self.cancel(Key::Spend(session));
    }

    pub(super) fn forget_spend(&mut self, id: u64) {
        self.pending.remove(&id);
    }

    pub(super) fn cancel_login(&self, connection: ConnectionId) {
        self.cancel(Key::Authentication(connection));
    }

    pub(super) fn login_worker(&mut self, connection: ConnectionId, work: impl FnOnce(&Cancellation) -> Result<()> + Send + 'static) -> Result<()> {
        self.next += 1;
        let id = self.next;
        let sender = self.sender.clone();
        let cancel = Cancellation::default();
        let guard = cancel.clone();
        thread::Builder::new().name("provider-login".into()).spawn(move || {
            let result = work(&guard).map(|_| Output::default());
            let _ = sender.send(Completed { id, result, failed_read: None });
        })?;
        self.pending.insert(id, (Key::Authentication(connection), cancel, 0));
        Ok(())
    }

    fn cancel(&self, key: Key) {
        for (k, c, _) in self.pending.values() {
            if *k == key {
                c.cancel();
            }
        }
    }
    pub fn supersede(&self, effect: &Effect) {
        match effect {
            Effect::CopyRange { .. } => self.cancel(Key::Copy),
            Effect::FindInSession { session, .. } => self.cancel(Key::Find(*session)),
            _ => {}
        }
    }
    pub(super) fn cancel_gallery(&mut self, key: u64, close: bool) {
        self.cancel_image(key);
        for (kind, cancel, _) in self.pending.values() {
            if matches!(kind, Key::GalleryPage(_)) || close && matches!(kind, Key::GalleryIndex(_)) {
                cancel.cancel()
            }
        }
        self.deferred.retain(|(_, effect, _)| !matches!(effect, Effect::DecodeImage { key: image, .. } if *image == key));
    }

    pub fn cancel_image(&mut self, key: u64) {
        self.image_requests.retain(|(_, e)| !matches!(e, Effect::DecodeImage { key: image, .. } if *image == key));
        self.cancel(Key::Image(key));
    }
    pub(super) fn cancel_export(&self, request: u64) {
        self.cancel(Key::Export(request));
    }

    pub(super) fn cancel_download(&mut self, request: u64) {
        self.deferred.retain(|(_, e, _)| !matches!(e, Effect::DownloadNpm { request: id, .. } if *id == request));
        self.cancel(Key::Download(request));
    }

    pub(super) fn cancel_import(&mut self, request: Option<u64>) {
        let matches = |key| matches!(key, Key::Import(r, _) | Key::Compare(r) if request.is_none_or(|id| id == r));
        self.deferred.retain(|(_, e, _)| !matches(Key::of(e)));
        for (key, c, _) in self.pending.values() {
            if matches(*key) {
                c.cancel();
            }
        }
    }

    pub(super) fn cancel_discovery(&mut self) {
        self.deferred.retain(|(_, e, _)| !matches!(e, Effect::DiscoverHistory { .. }));
        for (key, cancel, _) in self.pending.values() {
            if matches!(key, Key::Discover(_)) {
                cancel.cancel();
            }
        }
    }

    pub(super) fn forget_discovery(&mut self) {
        self.cancel_discovery();
        self.discovery = None;
    }

    fn discover(&mut self, port: Arc<dyn WorkPort>, request: u64, workspaces: Vec<syntra_core::records::Workspace>, check: Box<import::Discovery>) -> Result<()> {
        if self.discovery.is_none() {
            let (tx, rx) = bounded::<DiscoveryJob>(1);
            let results = self.sender.clone();
            thread::Builder::new().name("cli-history".into()).spawn(move || {
                let mut cache = import::PreviewCache::default();
                let mut next = Instant::now();
                while let Ok(job) = rx.recv() {
                    if let Some(wait) = next.checked_duration_since(Instant::now()) {
                        thread::sleep(wait);
                    }
                    let result = job.cancel.check().and_then(|_| {
                        next = Instant::now() + Duration::from_secs(1);
                        let import::Found { groups, cut } = job.check.scan(port.as_ref(), &job.cancel, &job.workspaces, &mut cache)?;
                        Ok(Update::DiscoveredHistory { request: job.request, groups, cut }.into())
                    });
                    if results.send(Completed { id: job.id, result, failed_read: None }).is_err() {
                        break;
                    }
                }
            })?;
            self.discovery = Some(tx);
        }
        let cancel = Cancellation::default();
        self.next += 1;
        let job = DiscoveryJob { id: self.next, request, workspaces, check, cancel: cancel.clone() };
        self.discovery.as_ref().ok_or(Error::Closed)?.try_send(job).map_err(|_| Error::Busy)?;
        self.pending.insert(self.next, (Key::Discover(request), cancel, 0));
        Ok(())
    }

    pub fn cancel_all(&self) {
        for (key, c, _) in self.pending.values() {
            if !matches!(key, Key::Capture(_)) {
                c.cancel();
            }
        }
    }

    fn queue(&mut self, effect: Effect, root: Option<TargetPath>, targets: &[Target]) -> Result<()> {
        self.queue_with_check(effect, root, targets, None)
    }

    pub(super) fn queue_opencode(&mut self, imported: import::Imported) -> Result<()> {
        let effect = Effect::ImportOne { request: imported.request, entry: Arc::new(imported.archive.preview.clone()), project: imported.project, workspace: imported.workspace.clone() };
        self.queue_with_check(effect, None, &[], Some(Check::OpenCode(Box::new(imported))))
    }
    fn queue_with_check(&mut self, effect: Effect, root: Option<TargetPath>, targets: &[Target], check: Option<Check>) -> Result<()> {
        let key = match (&effect, &check) {
            (_, Some(Check::TurnStart(id, connection))) => Key::TurnStart(*id, *connection),
            (_, Some(Check::Antigravity(conn, request))) if matches!(**request, Request::AntigravityIdentity { .. }) => Key::AntigravityIdentity(*conn),
            (_, Some(Check::Antigravity(conn, ..))) => Key::Antigravity(*conn),
            (_, Some(Check::Media(id, conn, ..))) => Key::Media(*id, *conn),
            (Effect::RefreshIcon(project), Some(Check::Icon(task))) if task.automatic => Key::AutoIcon(*project),
            (_, Some(Check::Session(probe))) => Key::Session(probe.session),
            _ => Key::of(&effect),
        };
        if !matches!(key, Key::Other(_) | Key::Attach(_) | Key::Transcript(_) | Key::Access(_)) {
            self.cancel(key);
        }
        let bytes = match &effect {
            Effect::ImportOne { entry, .. } if entry.provider.is_opencode() => 16 << 20,
            Effect::CheckAttachments { .. } if matches!(key, Key::Media(..)) => 30 << 20,
            Effect::ReviewEdit { .. } => 160 << 10,
            Effect::StorePastedImage { png, .. } => png.len(),
            Effect::EmbeddedImage { bytes, .. } | Effect::DecodeImage { source: ImageSource::Encoded { bytes, .. }, .. } => bytes.len(),
            _ => 0,
        };
        if bytes + self.pending.values().map(|(_, _, b)| b).sum::<usize>() > LIMIT {
            return Err(Error::Service(
                phrase!("Files waiting for processing exceed 64 MiB. Wait for the current tasks to finish or select a smaller file.", "Суммарный размер данных в обработке превысит 64 МиБ. Дождитесь завершения текущих задач или выберите файл поменьше.").into(),
            ));
        }
        self.next += 1;
        let cancel = Cancellation::default();
        let id = self.next;
        let revisions = match &effect {
            Effect::WatchGit { roots, .. } => roots.iter().map(|root| if self.git.refresh.remove(root) { None } else { self.git.known.get(root).copied() }).collect(),
            _ => Vec::new(),
        };
        let utility = match &effect {
            Effect::LocalModels { target, task, .. } if task.exclusive() => Some((ProviderKind::Acp(AcpAgent::OpenCode), target.clone())),
            Effect::Utility { provider, root, .. } => Some((*provider, root.target.clone())),
            _ => None,
        };
        let job = Job { id, effect, root, targets: targets.into(), cancel: cancel.clone(), revisions, check };
        let queue = match key {
            Key::TurnStart(..) => &self.turn_heads,
            Key::Antigravity(_) | Key::AntigravityIdentity(_) => &self.utility_jobs,
            _ if utility.is_some() => &self.utility_jobs,
            _ => &self.jobs,
        };
        queue.try_send(job).map_err(|_| Error::Busy)?;
        if let Some(scope) = utility {
            self.utilities.insert(id, scope);
        }
        self.pending.insert(id, (key, cancel, bytes));
        Ok(())
    }
}

impl Engine {
    pub(super) fn forget_icon(&mut self, id: ProjectId) {
        self.icons.remove(id);
        self.pool.deferred.retain(|(_, effect, _)| Key::of(effect) != Key::Icon(id));
        for key in [Key::Icon(id), Key::AutoIcon(id), Key::Choices(id)] {
            self.pool.cancel(key);
        }
    }
    pub(super) fn icon_deadline(&self) -> Option<Instant> {
        if self.window && self.pool.jobs.is_empty() && !self.pool.pending.values().any(|(key, _, _)| matches!(key, Key::AutoIcon(_) | Key::Icon(_))) {
            self.icons.deadline()
        } else {
            None
        }
    }
    pub(super) fn poll_icons(&mut self) {
        if self.icon_deadline().is_none_or(|d| d > self.now) {
            return;
        }
        let Some(id) = self.icons.next(self.now) else { return };
        let task = self.icons.task(id, true, false);
        if self.pool.queue_with_check(Effect::RefreshIcon(id), None, &[], Some(Check::Icon(task))).is_err() {
            self.icons.failed(id, self.now);
        }
    }
    fn work_failed(&mut self, key: Key, error: Error) {
        if let Key::AutoIcon(id) = key {
            self.icons.failed(id, self.now);
            return;
        }
        if let Key::Icon(id) = key {
            self.icons.failed(id, self.now);
        }
        if let Key::Choices(project) = key {
            self.emit(Update::IconChoices { project, choices: Vec::new() });
        }
        match key {
            Key::ReadGit(request) | Key::Edit(_, request) => {
                let reason = match (key, error) {
                    (Key::Edit(..), Error::InvalidData) => {
                        phrase!("Cannot confirm the edit for the current turn. Wait for the chat to finish and reopen the preview.", "Не удалось подтвердить правку в текущем ходе. Дождитесь ответа и заново откройте предпросмотр.").into()
                    }
                    (_, Error::InvalidData) => phrase!("The Git service returned an unexpected response. Refresh changes.", "Служба Git вернула неожиданный ответ. Обновите список изменений.").into(),
                    (_, e) => e.to_string(),
                };
                self.emit(Update::GitData { request, data: Err(reason) });
                return;
            }
            Key::Export(request) => {
                use syntra_ui::effect::ExportResult;
                let result = match error {
                    Error::Cancelled => ExportResult::Cancelled,
                    Error::Busy => ExportResult::Busy,
                    _ => ExportResult::Failed,
                };
                self.emit(Update::Exported { request, result });
                return;
            }
            Key::InspectTurn(request) => self.emit(Update::TurnDetails { request, preview: None }),
            Key::Statistics(request) => self.emit(Update::Statistics { request, report: None }),
            Key::TurnUsage(request) => self.emit(Update::TurnUsage { request, usage: None }),
            Key::TurnGit(request) => self.emit(Update::TurnGit { request, git: None }),
            Key::Compare(request) => {
                use syntra_core::history::ComparisonIssue;
                let issue = if matches!(error, Error::Closed) { ComparisonIssue::Offline } else { ComparisonIssue::Unreadable };
                self.emit(Update::Compared { request, result: Err(issue) });
                return;
            }
            Key::Import(request, provider) => {
                let reason = match error {
                    Error::TooLarge => phrase!("The archive exceeds the import limit. Select a smaller conversation.", "Архив превышает лимит импорта. Выберите чат меньшего размера.").into(),
                    Error::InvalidData => phrase!("The archive is damaged or has changed. Refresh the list and select the chat again.", "Архив повреждён или изменился. Обновите список и выберите чат заново.").into(),
                    Error::Unsupported => phrase!("Local history import is unavailable. Check that the provider is enabled.", "Импорт локальной истории недоступен. Проверьте, включён ли провайдер.").into(),
                    Error::Closed => phrase!("The history folder is offline. Reconnect to its environment.", "Папка истории недоступна. Восстановите подключение к её среде.").into(),
                    _ => error.to_string(),
                };
                let message = format!("{} · {reason}", provider.label());
                self.emit(Update::ImportFailed { request, message });
                return;
            }
            Key::Maintenance(request) | Key::Download(request) => {
                self.maintenance_error(request, error);
                return;
            }
            Key::LocalModels(request) => {
                use syntra_core::opencode::Failure;
                let failure = match error {
                    Error::Cancelled | Error::Closed => Failure::Unknown,
                    Error::Busy => Failure::Busy,
                    _ => Failure::Unavailable,
                };
                self.emit(Update::LocalModels { request, result: Err(failure) });
            }
            Key::Utility(request) => {
                self.emit(Update::Utility { request, result: Err(error.to_string()), logout: None });
                return;
            }
            Key::Fonts(request) => {
                self.emit(Update::Fonts { request, families: Vec::new() });
                return;
            }
            Key::FileSuggestions(request) => {
                self.emit(Update::FileSuggestions { request, paths: None, truncated: false });
                return;
            }
            Key::Attach(session) => self.emit(Update::Attached { session, attachments: Vec::new() }),
            Key::CheckAttachments(request) => {
                self.emit(Update::AttachmentsChecked { request, available: false });
                return;
            }
            Key::Skills(_) => return,
            Key::Link(request) => {
                let reason = error.context(phrase!("Could not resolve the link.", "Не удалось определить, куда ведёт ссылка.")).to_string();
                self.emit(Update::Link { request, link: ResolvedLink::Blocked { reason } });
                return;
            }
            Key::Preview(key) => {
                self.emit(Update::Preview { key, preview: FilePreview::Failed(error.to_string()) });
                return;
            }
            Key::GalleryIndex(request) => self.emit(Update::GalleryIndex { request, entries: None }),
            Key::GalleryPage(request) => self.emit(Update::GalleryPage { request, pictures: Vec::new() }),
            Key::Image(key) => self.emit(Update::Image { key, image: Err(error.to_string()) }),
            _ => {}
        }
        let action = match key {
            Key::Attach(_) => phrase!("Could not attach the file.", "Не удалось добавить вложение."),
            Key::Icon(_) => phrase!("Could not read the project icon.", "Не удалось прочитать значок проекта."),
            Key::Copy => phrase!("Could not copy the selection.", "Не удалось скопировать выделенный текст."),
            Key::Image(_) => phrase!("Could not load the image.", "Не удалось загрузить изображение."),
            Key::GalleryIndex(_) | Key::GalleryPage(_) => phrase!("Could not load images from this chat.", "Не удалось загрузить изображения чата."),
            Key::History => phrase!("Could not search chat history.", "Не удалось выполнить поиск по истории чатов."),
            Key::Discover(_) => phrase!("Could not check for new CLI chats.", "Не удалось проверить новые чаты CLI."),
            Key::Find(_) => phrase!("Could not search this chat.", "Не удалось выполнить поиск в чате."),
            Key::InspectTurn(_) | Key::TurnGit(_) => phrase!("Could not load turn details.", "Не удалось загрузить подробности хода."),
            Key::Statistics(_) => phrase!("Cannot load statistics.", "Не удалось загрузить статистику."),
            Key::TurnUsage(_) => phrase!("Could not load token usage for this turn.", "Не удалось загрузить расход токенов за этот ход."),
            Key::Transcript(_) => phrase!("Could not load the conversation.", "Не удалось загрузить историю чата."),
            Key::Other(action) => action,
            _ => return self.failure(None, error),
        };
        let reason = match (key, &error) {
            (Key::Icon(_), Error::TooLarge) => phrase!("The file exceeds 64 MiB. Compress the image or select a smaller file.", "Файл больше 64 МиБ. Сожмите изображение или выберите файл поменьше."),
            (Key::Icon(_), Error::Host(e)) if e.kind == HostErrorKind::NotFound => phrase!("The file was moved or deleted. Select an existing image.", "Файл перемещён или удалён. Выберите существующее изображение."),
            (Key::Icon(_), Error::Host(e)) if e.kind == HostErrorKind::PermissionDenied => phrase!("Read access denied. Check permissions or choose another image.", "Нет прав на чтение файла. Проверьте права или выберите другое изображение."),
            (Key::Copy, Error::TooLarge) => phrase!("The selection exceeds 64 MiB. Copy the text in smaller parts.", "Выделено больше 64 МиБ. Скопируйте текст по частям."),
            (Key::Copy, Error::InvalidData) => phrase!("The selected messages have changed. Select the text again.", "Выбранные сообщения изменились. Выделите текст заново."),
            (Key::Attach(_), Error::TooLarge) => phrase!("Each attachment must be 64 MiB or smaller. Select a smaller file.", "Размер каждого вложения ограничен 64 МиБ. Выберите файл поменьше."),
            (_, Error::Closed) => phrase!("The connection was lost. Reconnect to the selected environment.", "Соединение прервалось. Подключитесь к выбранной среде заново."),
            _ => return self.failure(None, error.context(action)),
        };
        self.failure(None, format!("{action} {reason}"));
    }
    pub(super) fn job(&mut self, effect: Effect) {
        let key = Key::of(&effect);
        if let Effect::DiscoverHistory { request, workspaces } = effect {
            if self.settings.discover_cli_history && self.closing.is_none() && !workspaces.is_empty() {
                if self.pool.pending.values().any(|(pending, cancel, _)| *pending == key && cancel.check().is_ok()) {
                    return;
                }
                self.pool.cancel_discovery();
                if workspaces.iter().any(|w| w.root.target.is_local()) && !self.hosts.get(&Target::Local).is_some_and(|host| host.ready) {
                    if self.pool.deferred.len() < 64 {
                        self.pool.deferred.push_back((Target::Local, Effect::DiscoverHistory { request, workspaces }, 0));
                        self.connect(Target::Local);
                    }
                    return;
                }
                let check = self.discovery(&workspaces);
                if let Err(error) = self.pool.discover(self.ports.work.clone(), request, workspaces, check) {
                    self.work_failed(key, error);
                }
            }
            return;
        }
        if let Effect::Maintain { request, target, provider, install: Some(syntra_core::maintenance::Operation::Cancel) } = &effect {
            self.cancel_install(*request, target, *provider);
            return;
        }
        if let Effect::CheckImage { key, file } = &effect {
            if self.closing.is_none()
                && self.window
                && (file.target.is_local() || self.hosts.get(&file.target).is_some_and(|host| host.ready))
                && self.pool.jobs.len() < 8
                && !self.pool.pending.values().any(|(running, _, _)| matches!(running, Key::Image(k) | Key::CheckImage(k) if k == key))
            {
                if let Err(error) = self.pool.queue(effect, None, &self.targets) {
                    if !matches!(error, Error::Busy) {
                        self.failure(None, error);
                    }
                }
            }
            return;
        }
        if let Key::Image(k) = key {
            self.pool.cancel(Key::CheckImage(k));
        }
        if matches!(effect, Effect::DecodeImage { max_side: ..=640, .. })
            && (self.pool.pending.values().any(|(running, cancel, _)| *running == key && cancel.check().is_ok()) || self.pool.image_requests.iter().any(|(_, queued)| Key::of(queued) == key) || self.pool.deferred.iter().any(|(_, queued, _)| Key::of(queued) == key))
        {
            return;
        }
        if matches!(effect, Effect::Statistics { task: syntra_core::statistics::Task::Load, .. }) {
            for (kind, cancel, _) in self.pool.pending.values() {
                if matches!(kind, Key::Statistics(_)) {
                    cancel.cancel();
                }
            }
        }
        if self.closing.is_some() {
            return;
        }
        if let Key::Icon(id) | Key::Choices(id) = key {
            let choices = matches!(key, Key::Choices(_));
            if !choices {
                self.pool.cancel(Key::AutoIcon(id));
                self.pool.cancel(key);
                self.pool.deferred.retain(|(_, pending, _)| Key::of(pending) != key);
            }
            let task = self.icons.task(id, false, choices);
            if let Effect::SetProjectIcon { source: Some(path), .. } = &effect {
                let source = path.to_str().and_then(|path| picked(&self.targets, Target::Local, path).ok());
                if let Some(target) = source.map(|p| p.target).filter(|target| !target.is_local() && !self.hosts.get(target).is_some_and(|host| host.ready)) {
                    if self.pool.deferred.len() >= 64 {
                        self.work_failed(key, Error::Busy);
                        return;
                    }
                    self.pool.deferred.push_back((target.clone(), effect, 0));
                    self.connect(target);
                    return;
                }
            }
            if let Err(e) = self.pool.queue_with_check(effect, None, &self.targets, Some(Check::Icon(task))) {
                self.work_failed(key, e);
            }
            return;
        }
        if let Some(id) = self.pool.capture_for(&effect) {
            if self.pool.image_requests.len() >= 64 {
                self.work_failed(key, Error::Busy);
            } else {
                self.pool.image_requests.push_back((id, effect));
            }
            return;
        }
        if let Effect::ReviewEdit { session, connection, turn, path, action, .. } = &effect {
            let checked = self.sessions.get_mut(session).and_then(|s| {
                if s.failed || s.pending.is_some() || s.waiting.is_some() || s.meta.archived || self.pool.pending.values().any(|(key, _, _)| matches!(key, Key::Edit(id, _) if id == session)) {
                    return None;
                }
                let edit = s.state.agent_edit(*connection, turn, path)?;
                let previous = s.edit_preview.take();
                if let EditAction::Decide(_, version) = action {
                    if !previous.is_some_and(|(c, t, p, v)| c == *connection && t == *turn && p == *path && v == **version) {
                        return None;
                    }
                }
                Some((s.meta.root.clone(), Check::Edit(Box::new(edit))))
            });
            let Some((root, check)) = checked else {
                self.work_failed(key, Error::InvalidData);
                return;
            };
            if let Err(e) = self.pool.queue_with_check(effect, Some(root), &[], Some(check)) {
                self.work_failed(key, e);
            }
            return;
        }
        if let Effect::CompareHistory { request, session, profile } = effect {
            self.pool.cancel_import(None);
            let meta = self.sessions.get(&session).map(|s| &s.meta).or_else(|| self.saved.get(&session).map(|s| &s.0));
            if meta.is_some_and(|m| m.root.target.is_local() && m.history.source.is_some() && self.settings.enabled(m.provider)) && !self.hosts.get(&Target::Local).is_some_and(|h| h.ready) {
                if self.pool.deferred.len() >= 64 {
                    self.work_failed(key, Error::Busy);
                    return;
                }
                self.pool.deferred.push_back((Target::Local, effect, 0));
                self.connect(Target::Local);
                return;
            }
            match self.history_check(request, session, profile) {
                Ok(check) => {
                    if let Err(e) = self.pool.queue_with_check(effect, None, &[], Some(Check::History(check))) {
                        self.work_failed(key, e);
                    }
                }
                Err(reason) => self.emit(Update::Compared { request, result: Err(reason) }),
            }
            return;
        }
        if let Effect::LocalModels { target, request, task, port } = &effect {
            let provider = ProviderKind::Acp(AcpAgent::OpenCode);
            if !self.settings.enabled(provider) || self.settings.opencode.endpoint(target).port != *port || self.closing.is_some() || self.updating(provider, target) || task.exclusive() && self.opencode_active(target) {
                self.emit(Update::LocalModels { request: *request, result: Err(syntra_core::opencode::Failure::Busy) });
                return;
            }
        }
        if let Effect::Utility { root, provider, profile, operation, .. } = &effect {
            let scope = QuotaScope { login: None, provider: *provider, target: root.target.clone() };
            let logout = matches!(operation, syntra_core::command::Utility::Logout(_));
            let blocked = if self.updating(*provider, &root.target) {
                Some(maintenance_message())
            } else if !self.settings.enabled(*provider) {
                Some(phrase!("Enable the provider in Settings and try again.", "Включите провайдер в настройках и повторите попытку."))
            } else if operation.account_bound() && *profile != self.quota.profile(&scope) {
                Some(phrase!("The account changed. Check the active account and reopen the command.", "Учётная запись изменилась. Проверьте активный аккаунт и откройте команду заново."))
            } else if logout
                && self
                    .sessions
                    .values()
                    .any(|s| s.meta.provider == *provider && s.meta.root.target == root.target && (s.state.status().turn.is_some() || provider.device_login() && (s.pending.is_some() || s.waiting.is_some() || s.state.workers().active() != Default::default())))
            {
                Some(phrase!("A chat is still running. Wait for it to finish or stop it before signing out.", "В одном из чатов идёт работа. Дождитесь завершения или остановите её перед выходом из аккаунта."))
            } else {
                None
            };
            if let Some(message) = blocked {
                self.work_failed(key, Error::Service(format!("{} · {message}", provider.label())));
                return;
            }
            if logout && provider.device_login() {
                let connections: Vec<_> = self.processes.iter().filter_map(|(id, p)| (p.scope == scope).then_some(*id)).collect();
                for connection in connections {
                    self.stop(connection, DisconnectReason::Requested, String::new());
                }
            }
        }
        if matches!(effect, Effect::FileSuggestions { refresh: true, .. }) {
            self.pool.deferred.retain(|(_, waiting, _)| !matches!(waiting, Effect::FileSuggestions { .. }));
            for (key, cancel, _) in self.pool.pending.values() {
                if matches!(key, Key::FileSuggestions(_)) {
                    cancel.cancel();
                }
            }
        }
        if matches!(&effect,Effect::AttachFiles{paths,..} if paths.len()>64) {
            self.work_failed(key, too_many_files());
            return;
        }
        if let Key::Import(_, provider) = key {
            self.pool.cancel_discovery();
            if !self.settings.enabled(provider) {
                self.work_failed(key, Error::Unsupported);
                return;
            }
            self.pool.cancel_import(None);
        }
        let root = match &effect {
            Effect::BrowseImport { target, .. } => self.facts.get(target).map(|facts| TargetPath { target: target.clone(), path: facts.home.as_str().into() }),
            Effect::ImportOne { entry, .. } => self.facts.get(&entry.file.target).map(|facts| TargetPath { target: entry.file.target.clone(), path: facts.home.as_str().into() }),
            Effect::LocateImage { session, .. } | Effect::StorePastedImage { session, .. } | Effect::AttachFiles { session, .. } => self.sessions.get(session).map(|s| s.meta.root.clone()).or_else(|| self.saved.get(session).map(|(m, _)| m.root.clone())),
            _ => None,
        };
        let needs_host = match &effect {
            Effect::LocalModels { target, .. } | Effect::InspectAccess { target, .. } | Effect::Maintain { target, .. } | Effect::DownloadNpm { target, .. } | Effect::CheckAttachments { target, .. } => Some(target),
            Effect::BrowseImport { target, .. } => Some(target),
            Effect::ImportOne { entry, .. } => Some(&entry.file.target),
            Effect::Utility { root, .. } | Effect::FileSuggestions { root, .. } | Effect::ReadGit { root, .. } => Some(&root.target),
            Effect::LocateImage { .. } | Effect::StorePastedImage { .. } | Effect::AttachFiles { .. } => root.as_ref().map(|root| &root.target),
            Effect::OpenResource { target, .. } | Effect::ResolveLink { target, .. } => Some(target),
            Effect::DecodeImage { target, source: ImageSource::Path(_), .. } => Some(target),
            _ => None,
        };
        let offline = |target: &Target| (!target.is_local() || matches!(key, Key::Import(..) | Key::Maintenance(_) | Key::Download(_))) && !self.hosts.get(target).is_some_and(|h| h.ready);
        let source = match &effect {
            Effect::AttachFiles { paths, .. } => paths.iter().filter_map(|path| picked(&self.targets, Target::Local, path.to_str()?).ok()).map(|p| p.target).find(offline),
            _ => None,
        };
        if let Some(target) = needs_host.filter(|t| offline(t)).cloned().or(source) {
            let size = match &effect {
                Effect::StorePastedImage { png, .. } => png.len(),
                _ => 0,
            };
            if self.pool.deferred.len() >= 64 || self.pool.deferred.iter().map(|(_, _, bytes)| bytes).sum::<usize>().saturating_add(size) > LIMIT {
                if let Some(update) = read_failure(&effect) {
                    self.emit(update);
                }
                self.work_failed(key, Error::Busy);
                return;
            }
            self.pool.deferred.push_back((target.clone(), effect, size));
            self.connect(target);
            return;
        }
        if matches!(key, Key::Maintenance(_) | Key::Download(_)) {
            if let Err(error) = self.maintain(effect) {
                self.work_failed(key, error);
            }
            return;
        }
        if let Key::Import(request, provider) = key {
            self.cancel_opencode_import(None);
            if provider.is_opencode() {
                if let Some(home) = root {
                    self.start_opencode_import(request, effect, home.target);
                } else {
                    self.work_failed(key, Error::Closed);
                }
                return;
            }
        }
        let read = read_failure(&effect);
        let access = match &effect {
            Effect::InspectAccess { provider, target } => self.access_launch(*provider, target),
            Effect::Utility { root, operation: syntra_core::command::Utility::Logout(provider), .. } if provider.device_login() => self.access_launch(*provider, &root.target),
            _ => None,
        };
        let launcher = match (&root, key) {
            _ if access.is_some() => access.map(|launch| Check::Access(Box::new(launch))),
            (Some(root), Key::Import(_, provider @ (ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Qwen))) => self.settings.provider_path(provider, &root.target).map(|path| Check::HistoryLauncher(path.to_owned())),
            _ => None,
        };
        if let Err(e) = self.pool.queue_with_check(effect, root, &self.targets, launcher) {
            if let Some(update) = read {
                self.emit(update);
            }
            self.work_failed(key, e);
        }
    }

    pub(super) fn probe_session(&mut self, probe: import::Probe) -> Result<()> {
        let effect = Effect::CompareHistory { request: 0, session: probe.session, profile: Default::default() };
        self.pool.queue_with_check(effect, None, &[], Some(Check::Session(Box::new(probe))))
    }

    pub(super) fn forget_history(&mut self, session: SessionId) {
        self.pool.cancel(Key::Transcript(session));
        self.pool.cancel(Key::Find(session));
        self.pool.cancel(Key::Capture(session));
        self.pool.deferred.retain(|(_, effect, _)| !matches!(effect,Effect::LocateImage{session:id,..} if session==*id));
    }

    pub(super) fn forget_jobs(&mut self, session: SessionId) {
        self.forget_history(session);
        self.pool.deferred.retain(|(_, effect, _)| !matches!(effect,Effect::AttachFiles{session:id,..}|Effect::StorePastedImage{session:id,..} if session==*id));
    }

    pub(super) fn resume_work(&mut self, target: &Target, ready: bool) {
        for _ in 0..self.pool.deferred.len() {
            let Some((pending, effect, size)) = self.pool.deferred.pop_front() else { break };
            if pending != *target {
                self.pool.deferred.push_back((pending, effect, size));
            } else if ready {
                self.job(effect);
            } else {
                if let Some(update) = read_failure(&effect) {
                    self.emit(update);
                }
                self.work_failed(Key::of(&effect), Error::Closed);
            }
        }
    }

    pub(super) fn cancel_utility(&mut self, request: u64) {
        let key = Key::Utility(request);
        let waiting = self.pool.deferred.len();
        self.pool.deferred.retain(|(_, effect, _)| Key::of(effect) != key);
        if self.pool.deferred.len() < waiting {
            self.work_failed(key, Error::Service(syntra_core::git::COPY_CANCELLED.into()));
        } else {
            self.pool.cancel(key);
        }
    }

    pub(super) fn completed(&mut self, job: Completed) {
        if let Ok(Output { update: Some(Update::Installing { request, event }), .. }) = &job.result {
            if matches!(self.pool.pending.get(&job.id), Some((Key::Maintenance(id), cancel, _)) if id == request && cancel.check().is_ok()) {
                self.emit(Update::Installing { request: *request, event: *event });
            }
            return;
        }
        let Some((key, cancel, _)) = self.pool.pending.remove(&job.id) else { return };
        if let Key::AntigravityIdentity(conn) = key {
            if cancel.check().is_ok() {
                self.agy_identity(conn, job.result.map(|out| out.agy_identity));
            }
            return;
        }
        if let Key::Antigravity(conn) = key {
            if cancel.check().is_ok() && self.processes.get(&conn).is_some_and(|p| p.agy_job == Some(job.id)) {
                self.antigravity_result(conn, job.result.ok().and_then(|output| output.agy));
            }
            return;
        }
        if let Key::Media(id, conn) = key {
            let Some(pending) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)).and_then(|s| s.pending.as_mut()) else { return };
            if !matches!(pending.media, MediaPreparation::Reading(job_id) if job.id == job_id) {
                return;
            }
            match job.result {
                Ok(output) if cancel.check().is_ok() => {
                    pending.media = MediaPreparation::Ready(output.media);
                    self.dispatch(id);
                }
                Err(Error::TooLarge) if self.sessions.get(&id).is_some_and(|s| s.meta.provider == ProviderKind::Qwen) => {
                    self.cancel_unwritten_because(id, phrase!("Reduce Qwen Code media attachments to 6 MiB per message.", "Уменьшите суммарный размер медиавложений Qwen Code до 6 МиБ на сообщение."))
                }
                Err(Error::TooLarge) => self.cancel_unwritten_because(id, phrase!("Antigravity accepts 20 MiB per media file and 30 MiB per message.", "Antigravity принимает до 20 МиБ на медиафайл и до 30 МиБ на сообщение.")),
                _ => self.cancel_unwritten_because(id, phrase!("Cannot read this attachment or verify its type. Check the original file.", "Не удалось прочитать вложение или проверить его тип. Проверьте исходный файл.")),
            }
            return;
        }
        if let Key::Spend(id) = key {
            if let Ok(output) = job.result {
                self.spent(id, output.spent);
            }
            return;
        }
        if let Key::Skills(id) = key {
            if let Ok(Output { skills: Some(found), .. }) = job.result {
                self.warn_about_skills(id, found);
            }
            return;
        }
        if let Key::Authentication(connection) = key {
            self.auth_worker_finished(connection, job.result.is_ok() && cancel.check().is_ok());
            return;
        }
        self.pool.utilities.remove(&job.id);
        self.pool.installs.remove(&job.id);
        if let Some((scope, install)) = self.pool.maintenance.remove(&job.id) {
            if cancel.check().is_ok() || matches!(key, Key::Maintenance(_)) {
                self.finish_maintenance(key, scope, install, job.result);
            }
            return;
        }
        if self.pool.capture_keys.remove(&job.id).is_some() {
            let mut i = 0;
            while let Some((id, _)) = self.pool.image_requests.get(i) {
                if *id == job.id {
                    if let Some((_, effect)) = self.pool.image_requests.remove(i).filter(|_| cancel.check().is_ok()) {
                        self.job(effect);
                    }
                } else {
                    i += 1;
                }
            }
        }
        if cancel.check().is_err() && !matches!(key, Key::Export(_) | Key::Utility(_)) {
            return;
        }
        if cancel.check().is_err() && matches!((&key, &job.result), (Key::Utility(_), Err(Error::Cancelled))) {
            self.work_failed(key, Error::Service(syntra_core::git::COPY_CANCELLED.into()));
            return;
        }
        if let Some(update) = job.failed_read {
            self.emit(*update);
        }
        if key == Key::Git {
            self.git_reply(job.result.ok().and_then(|output| output.git).map(|reply| *reply));
            return;
        }
        if let Key::TurnStart(id, connection) = key {
            let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection)) else { return };
            let Some(pending) = s.pending.as_mut() else { return };
            let GitPreparation::Reading { job: expected, deadline } = pending.git else { return };
            if expected != job.id {
                return;
            }
            let base = match job.result.ok().and_then(|out| out.update) {
                Some(Update::GitData { data: Ok(GitData::Files(stats)), .. }) if self.now < deadline && self.settings.git_turns => Some(Arc::from(stats)),
                _ => None,
            };
            pending.git = GitPreparation::Done(base);
            self.dispatch(id);
            return;
        }
        match job.result {
            Ok(Output { update, icon, archive, comparison, session, edit, .. }) => {
                if let (Some((id, connection, turn, path)), Some(Update::GitData { data: Ok(GitData::Edit(result)), .. })) = (edit, &update) {
                    if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection) && s.state.status().last_finished_turn.as_ref() == Some(&turn)) {
                        match &**result {
                            EditResult::Preview { version, .. } => s.edit_preview = Some((connection, turn, path, version.clone())),
                            EditResult::Decided(choice) => {
                                s.state.reviewed(connection, &turn, &path, *choice);
                                self.publish_one(id);
                            }
                            _ => {}
                        }
                    }
                }
                if let Some((check, result)) = comparison {
                    self.finish_comparison(*check, result);
                }
                if let Some((probe, finding)) = session {
                    self.session_checked(&probe, finding);
                }
                if let Some(archive) = archive {
                    self.import_archive(*archive);
                }
                if let Some((project, result)) = icon {
                    let (write, source) = self.icons.finish(project, *result, self.now);
                    if let Some(write) = write {
                        self.write(write);
                    }
                    if let Some(update) = source {
                        self.emit(update);
                    }
                }
                if let Some(update) = update {
                    if let Update::ImageStored { session, error: Some(message), .. } = &update {
                        if !matches!(key, Key::Capture(_)) {
                            self.failure(Some(*session), message);
                        }
                    }
                    if let Update::Utility { logout: Some(scope), .. } = &update {
                        let ids = self.processes.iter().filter_map(|(id, p)| (&p.scope == scope).then_some(*id)).collect::<Vec<_>>();
                        for id in ids {
                            self.sign_out(id);
                            self.stop(id, DisconnectReason::SignedOut, String::new())
                        }
                        self.setup_providers(scope.target.clone(), false);
                    }
                    if matches!(&update,Update::Attached{session,..} if !self.sessions.contains_key(session)&&!self.saved.contains_key(session)) {
                        return;
                    }
                    self.emit(update);
                }
            }
            Err(Error::Cancelled) if !matches!(key, Key::Export(_) | Key::Edit(..) | Key::FileSuggestions(_) | Key::Utility(_) | Key::LocalModels(_) | Key::ReadGit(_)) => {}
            Err(e) => self.work_failed(key, e),
        }
    }
}

pub(super) fn picked(targets: &[Target], target: Target, path: &str) -> Result<TargetPath> {
    syntra_ui::effect::picked_path(targets, target, path).map_err(|e| {
        use syntra_ui::effect::PickError;
        Error::Service(
            match e {
                PickError::UnknownDistro(_) => phrase!("The WSL distribution is not connected. Add it in Settings or choose a local path.", "Дистрибутив WSL не подключён. Добавьте его в настройках или выберите локальный путь."),
                PickError::Invalid => phrase!("This path cannot be resolved safely. Choose a local path or a path in one connected WSL distribution.", "Не удалось однозначно определить путь. Выберите локальный путь или путь в подключённом дистрибутиве WSL."),
            }
            .into(),
        )
    })
}

fn stat(port: &dyn WorkPort, target: &Target, path: String, base: Option<String>, cancel: &Cancellation) -> Result<syntra_host::proto::FileStat> {
    let Reply::Stat(stat) = port.request(target, Request::Stat { path, base }, cancel)? else { return Err(Error::InvalidData) };
    Ok(stat)
}

fn beginning(port: &dyn WorkPort, source: &TargetPath, cancel: &Cancellation) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    loop {
        cancel.check()?;
        let limit = (PREVIEW_LIMIT - data.len()).min(512 << 10) as u32;
        let req = Request::Read { path: source.path.to_string(), offset: data.len() as u64, limit };
        let Reply::Bytes { bytes, total } = port.request(&source.target, req, cancel)? else { return Err(Error::InvalidData) };
        if bytes.0.len() > limit as usize {
            return Err(Error::InvalidData);
        }
        data.extend_from_slice(&bytes.0);
        let truncated = total > data.len() as u64;
        if !truncated || bytes.0.is_empty() || data.len() >= PREVIEW_LIMIT {
            return Ok((data, truncated));
        }
    }
}

fn file_preview(data: &[u8], truncated: bool) -> FilePreview {
    if data.is_empty() {
        return if truncated {
            FilePreview::Failed(phrase!("The file changed while being read. Open the preview again.", "Файл изменился во время чтения. Откройте предпросмотр заново.").into())
        } else {
            FilePreview::Empty
        };
    }
    if data.contains(&0) {
        return FilePreview::Binary;
    }
    let end = if truncated { data.iter().rposition(|b| *b == b'\n').map_or(data.len(), |end| end + 1) } else { data.len() };
    FilePreview::Text { text: String::from_utf8_lossy(&data[..end]).as_ref().into(), truncated }
}

fn import_error(error: Error) -> Error {
    match error {
        Error::Busy => Error::Service(phrase!("The conversation file changed while being read. Wait for the session to finish, then refresh the list.", "Файл чата изменился во время чтения. Дождитесь завершения сеанса и обновите список.").into()),
        _ => error,
    }
}

fn read(port: &dyn WorkPort, source: &TargetPath, limit: usize, cancel: &Cancellation) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut size = None;
    loop {
        cancel.check()?;
        let req = Request::Read { path: source.path.to_string(), offset: data.len() as u64, limit: 512 << 10 };
        let Reply::Bytes { bytes, total } = port.request(&source.target, req, cancel)? else { return Err(Error::InvalidData) };
        if total > limit as u64 {
            return Err(Error::TooLarge);
        }
        if total == 0 && data.is_empty() && bytes.0.is_empty() {
            return Ok(data);
        }
        if bytes.0.is_empty() || data.len() + bytes.0.len() > total as usize {
            return Err(Error::InvalidData);
        }
        if data.is_empty() {
            data.reserve_exact(total as usize);
        } else if Some(total) != size {
            return Err(Error::InvalidData);
        }
        size = Some(total);
        data.extend_from_slice(&bytes.0);
        if data.len() as u64 == total {
            return Ok(data);
        }
    }
}

fn device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end_matches(' ');
    ["CON", "NUL", "AUX", "PRN", "CONIN$", "CONOUT$"].iter().any(|name| stem.eq_ignore_ascii_case(name))
        || stem.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("COM") || p.eq_ignore_ascii_case("LPT")) && matches!(&stem[3..], "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
}

fn image_path<'a>(target: &Target, path: &'a str) -> Result<std::borrow::Cow<'a, str>> {
    let invalid = || Error::Service(phrase!("The image path is incomplete or invalid. Use a local path or file URL.", "Путь к изображению неполный или некорректный. Укажите локальный путь или ссылку на файл.").into());
    if path.len() > 32768 || path.is_empty() {
        return Err(invalid());
    }
    if path.starts_with("sandbox:") {
        return Err(Error::Service(phrase!("This image belongs to a remote sandbox. Save a local copy.", "Изображение находится в удалённой среде. Сохраните локальную копию.").into()));
    }
    if path.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        return file_uri(target, path).map(std::borrow::Cow::Owned).ok_or_else(invalid);
    }
    if !target.is_local() && (path.starts_with("\\\\") || path.starts_with("//")) {
        let local = picked(std::slice::from_ref(target), target.clone(), path)?;
        if local.target != *target {
            return Err(Error::TargetMismatch);
        }
        return Ok(local.path.to_string().into());
    }
    if cfg!(windows) && target.is_local() && path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        return Ok((&path[1..]).into());
    }
    if cfg!(windows) && target.is_local() && Path::new(path).has_root() && !Path::new(path).is_absolute() {
        return Err(invalid());
    }
    Ok(path.into())
}

fn inline_image_error(error: Error) -> Error {
    let message = match &error {
        Error::Host(host) if host.kind == HostErrorKind::NotFound => phrase!("Image not found. Check the path or restore the file and retry.", "Изображение не найдено. Проверьте путь или восстановите файл и повторите попытку."),
        Error::Host(host) if host.kind == HostErrorKind::PermissionDenied => phrase!("Access denied. Check the file permissions.", "Нет доступа к изображению. Проверьте права доступа к файлу."),
        Error::TargetMismatch => phrase!("The image belongs to a different environment.", "Файл изображения находится в другой среде."),
        Error::TooLarge => phrase!("The image exceeds 64 MiB. Compress the file to preview it.", "Изображение больше 64 МиБ. Сожмите файл для предпросмотра."),
        Error::Service(_) => return error,
        _ => return error.context(phrase!("Could not read the image.", "Не удалось прочитать изображение.")),
    };
    Error::Service(message.into())
}

#[cfg(windows)]
fn same_windows_image(path: &str, resolved: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    let path = path.replace('/', "\\");
    let resolved = resolved.replace('/', "\\");
    if path.eq_ignore_ascii_case(&resolved) {
        return true;
    }
    if !path.contains('~') || !Path::new(&path).is_absolute() || path.split('\\').any(|part| part == "..") {
        return false;
    }
    let short: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut expanded = vec![0u16; 32768];
    // SAFETY: The input is NUL-terminated and the output slice is writable for its entire length.
    let len = unsafe { GetLongPathNameW(PCWSTR(short.as_ptr()), Some(&mut expanded)) } as usize;
    len > 0 && len < expanded.len() && String::from_utf16(&expanded[..len]).is_ok_and(|long| long.eq_ignore_ascii_case(&resolved))
}

fn normalized_image_path(target: &Target, base: &str, path: &str) -> Result<String> {
    let absolute = path.starts_with('/') || Path::new(path).is_absolute();
    let joined = if absolute { path.to_owned() } else { format!("{base}/{path}") };
    let mut parts = Vec::new();
    for part in joined.split(slash(target)) {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop().ok_or(Error::InvalidData)?;
            }
            name => parts.push(name),
        }
    }
    let prefix = if joined.starts_with('/') { "/" } else { "" };
    Ok(format!("{prefix}{}", parts.join("/")))
}

fn image_file(port: &dyn WorkPort, target: &Target, base: &str, path: &str, limit: usize, cancel: &Cancellation) -> Result<(TargetPath, String, u64)> {
    let name = image_path(target, path)?;
    let path = name.as_ref();
    let invalid = || Error::Service(phrase!("Invalid image path. Check the file location.", "Недопустимый путь к изображению. Проверьте расположение файла.").into());
    if !valid_path(target, path) || !valid_path(target, base) {
        return Err(invalid());
    }
    let info = stat(port, target, path.into(), Some(base.to_owned()), cancel)?;
    if !valid_path(target, &info.path) {
        return Err(invalid());
    }
    if info.directory {
        return Err(Error::Service(phrase!("The image path points to a folder. Specify an image file.", "Путь к изображению указывает на папку. Укажите файл изображения.").into()));
    }
    if info.size > limit as u64 {
        return Err(Error::TooLarge);
    }
    let file = |root: String, name| (TargetPath { target: target.clone(), path: root.into() }, name, info.size);
    if path == base {
        return Ok(file(info.path.clone(), info.path));
    }
    let absolute = normalized_image_path(target, base, path)?;
    #[cfg(windows)]
    let direct = if target.is_local() { same_windows_image(&absolute, &info.path) } else { absolute == info.path };
    #[cfg(not(windows))]
    let direct = absolute == info.path;
    if let Some(name) = below(target, base, &info.path).filter(|_| direct) {
        return Ok(file(base.to_owned(), name));
    }
    let root = match stat(port, target, base.to_owned(), None, cancel) {
        Ok(root) if valid_path(target, &root.path) => Some(root.path),
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        _ => None,
    };
    let Some(root) = root.filter(|dir| within(target, dir, &info.path)) else {
        if direct && syntra_ui::effect::image_path(&info.path) {
            return Ok(file(info.path.clone(), info.path));
        }
        return Err(invalid());
    };
    let name = match [base, root.as_str()].into_iter().find_map(|dir| below(target, dir, &absolute)) {
        Some(name) => name,
        None => aliased(port, target, &root, &absolute, cancel)?.ok_or_else(invalid)?,
    };
    Ok(file(root, name))
}

fn image_bytes(port: &dyn WorkPort, target: &Target, base: &str, path: &str, limit: usize, cancel: &Cancellation) -> Result<(Vec<u8>, syntra_host::proto::ImageStamp)> {
    let (root, name, _) = image_file(port, target, base, path, limit, cancel)?;
    capture::read_stamped(port, &root, &name, None, i64::MAX, limit, cancel)
}

fn decode_file(port: &dyn WorkPort, key: u64, target: Target, base: String, path: String, max_side: u32, c: &Cancellation) -> Result<Update> {
    let (bytes, info) = image_bytes(port, &target, &base, &path, LIMIT, c)?;
    let image = image::for_display(&bytes, max_side).map_err(|e| e.to_string());
    Ok(match image {
        Ok(image) if max_side <= 640 => {
            let file = Arc::new(syntra_ui::effect::ImageFile { target, base, path, identity: info.id, modified_ns: info.modified_ns, bytes: info.size, max_side });
            Update::FileImage { key, file, image }
        }
        image if path == base && max_side == 480 => Update::AttachmentPreview { key, bytes: bytes.len(), image },
        image => Update::Image { key, image },
    })
}

fn image_changed(port: &dyn WorkPort, file: &syntra_ui::effect::ImageFile, cancel: &Cancellation) -> Result<bool> {
    let (root, path, size) = image_file(port, &file.target, &file.base, &file.path, LIMIT, cancel)?;
    if size != file.bytes {
        return Ok(true);
    }
    let request = Request::ReadImage { root: root.path.to_string(), path, live: None, at_ms: i64::MAX, offset: size, expected: None };
    let Reply::ImageBytes { stamp, .. } = port.request(&file.target, request, cancel)? else { return Err(Error::InvalidData) };
    Ok(stamp.id != file.identity || stamp.size != file.bytes || stamp.modified_ns != file.modified_ns)
}

fn inside(port: &dyn WorkPort, target: &Target, base: &str, path: &str, cancel: &Cancellation) -> Result<bool> {
    if within(target, base, path) {
        return Ok(true);
    }
    match stat(port, target, base.to_owned(), None, cancel) {
        Ok(root) => Ok(within(target, &root.path, path)),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Ok(false),
    }
}

fn slash(target: &Target) -> impl Fn(char) -> bool {
    let windows = cfg!(windows) && target.is_local();
    move |c| c == '/' || windows && c == '\\'
}

fn below(target: &Target, root: &str, path: &str) -> Option<String> {
    let windows = cfg!(windows) && target.is_local();
    if path.starts_with('/') != root.starts_with('/') {
        return None;
    }
    let parts = |path: &str| path.split(slash(target)).filter(|part| !matches!(*part, "" | ".")).map(str::to_owned).collect::<Vec<_>>();
    let (root, path) = (parts(root), parts(path));
    let same = |(one, other): (&String, &String)| one == other || windows && one.to_lowercase() == other.to_lowercase();
    if path.len() <= root.len() || !root.iter().zip(&path).all(same) {
        return None;
    }
    Some(path[root.len()..].join("/"))
}

fn aliased(port: &dyn WorkPort, target: &Target, root: &str, path: &str, cancel: &Cancellation) -> Result<Option<String>> {
    for (at, _) in path.match_indices(slash(target)).skip(1).take(64) {
        match stat(port, target, path[..at].to_owned(), None, cancel) {
            Ok(found) if found.directory && within(target, root, &found.path) => return Ok(if within(target, &found.path, root) { below(target, &path[..at], path) } else { None }),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            _ => {}
        }
    }
    Ok(None)
}

pub(super) fn within(target: &Target, root: &str, path: &str) -> bool {
    if cfg!(windows) && target.is_local() {
        return Path::new(root).is_absolute() && Path::new(path).starts_with(root);
    }
    let base = root.trim_end_matches('/');
    root.starts_with('/') && (path == base || path.strip_prefix(base).is_some_and(|tail| tail.starts_with('/')))
}

pub(crate) fn valid_path(target: &Target, path: &str) -> bool {
    if path.is_empty() || path.chars().any(char::is_control) || ["\\\\", "//", "/\\", "\\/"].iter().any(|p| path.starts_with(p)) {
        return false;
    }
    if cfg!(windows) && target.is_local() {
        let bytes = path.as_bytes();
        let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\');
        let tail = if drive { &path[3..] } else { path };
        !tail.contains([':', '"', '*', '?', '<', '>', '|']) && tail.split(['\\', '/']).all(|part| matches!(part, "." | "..") || !device(part) && !part.ends_with(['.', ' ']))
    } else {
        !path.contains([':', '\\'])
    }
}

fn suffix(path: &str) -> (&str, Option<u32>) {
    if let Some((path, n)) = path.rsplit_once(':') {
        if let Some(value) = n.parse::<u32>().ok().filter(|v| *v > 0) {
            return (path, Some(value));
        }
    }
    (path, None)
}

fn file_uri(target: &Target, link: &str) -> Option<String> {
    let tail = link.get(5..)?;
    let path = if let Some(rest) = tail.strip_prefix("//") {
        let (host, path) = rest.split_once('/')?;
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        format!("/{path}")
    } else {
        tail.to_owned()
    };
    if !path.starts_with('/') || path.contains(['?', '#']) {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(b) = input.next() {
        if b == b'%' {
            let hi = char::from(input.next()?).to_digit(16)?;
            let lo = char::from(input.next()?).to_digit(16)?;
            bytes.push((16 * hi + lo) as u8);
        } else {
            bytes.push(b)
        }
    }
    let mut path = String::from_utf8(bytes).ok()?;
    if cfg!(windows) && target.is_local() {
        if path.as_bytes().get(2) != Some(&b':') {
            return None;
        }
        path.remove(0);
    }
    Some(path)
}
fn resolve(port: &dyn WorkPort, target: &Target, base: String, link: String, cancel: &Cancellation) -> Result<ResolvedLink> {
    if url(&link) {
        return Ok(ResolvedLink::Url(link));
    }
    let link = if link.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        file_uri(target, &link).ok_or_else(|| Error::Service(phrase!("Invalid file link. Check the file address and the selected environment.", "Некорректная ссылка на файл. Проверьте адрес файла и выбранную среду.").into()))?
    } else {
        link
    };
    let (path, last) = suffix(&link);
    let (path, first) = suffix(path);
    let (line, column) = if first.is_some() { (first, last) } else { (last, None) };
    let unc;
    let path = if !target.is_local() && (path.starts_with("\\\\") || path.starts_with("//")) {
        let Ok(found) = picked(std::slice::from_ref(target), target.clone(), path) else { return Ok(ResolvedLink::Blocked { reason: Error::TargetMismatch.to_string() }) };
        unc = found.path;
        unc.as_ref()
    } else {
        path
    };
    let external = cfg!(windows) && target.is_local() && base.is_empty() && Path::new(path).is_absolute();
    if !valid_path(target, path) || !external && !valid_path(target, &base) {
        return Ok(ResolvedLink::Blocked {
            reason: phrase!("This link contains an invalid path. Check the file name and the project folder.", "В ссылке указан недопустимый путь. Проверьте имя файла и папку проекта.").into()
        });
    }
    match stat(port, target, path.into(), (!external).then(|| base.clone()), cancel) {
        Ok(info) => {
            if !valid_path(target, &info.path) {
                return Ok(ResolvedLink::Blocked {
                    reason: phrase!("The link resolves to a path that Syntra cannot open. Select the file directly.", "Ссылка ведёт по пути, который Syntra не может открыть. Выберите файл напрямую.").into()
                });
            }
            let outside = external || !inside(port, target, &base, &info.path, cancel)?;
            Ok(ResolvedLink::File { path: info.path, line, column, directory: info.directory, outside })
        }
        Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => Ok(ResolvedLink::Missing { path: path.into() }),
        Err(e) => Err(e),
    }
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| Error::Service(phrase!("The file path is not valid Unicode. Rename the file or move it to another folder.", "В пути есть символы, которые нельзя прочитать. Переименуйте файл или переместите его в другую папку.").into()))
}

fn no_attachment_target() -> Error {
    Error::Service(phrase!("The chat has no available project folder. Choose a project before attaching files.", "Папка проекта недоступна. Выберите проект, прежде чем прикреплять файлы.").into())
}

fn too_many_files() -> Error {
    Error::Service(phrase!("Select up to 64 files at a time.", "Выберите не более 64 файлов за один раз.").into())
}

fn attachment(source: TargetPath) -> Attachment {
    let extension = Path::new(source.path.as_ref()).extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let media_type = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mpeg" | "mpg" => "video/mpeg",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    };
    Attachment { source, media_type: media_type.into(), image: media_type.starts_with("image/") }
}

impl Job {
    fn complete(self, port: &dyn WorkPort) -> Completed {
        let id = self.id;
        let read = read_failure(&self.effect);
        let result = self.cancel.check().and_then(|_| self.execute(port));
        let failed_read = if result.is_err() { read.map(Box::new) } else { None };
        Completed { id, result, failed_read }
    }

    fn execute(self, port: &dyn WorkPort) -> Result<Output> {
        let c = &self.cancel;
        let effect = match self.effect {
            Effect::CheckImage { key, file } => match image_changed(port, &file, c) {
                Ok(false) | Err(Error::Busy) => return Ok(Output::default()),
                Ok(true) => Effect::DecodeImage { key, target: file.target.clone(), base: file.base.clone(), source: ImageSource::Path(file.path.clone()), max_side: file.max_side },
                Err(error) => return Ok(Update::Image { key, image: Err(inline_image_error(error).to_string()) }.into()),
            },
            effect => effect,
        };
        let update = match effect {
            Effect::RefreshQuota { target, provider: ProviderKind::Antigravity, .. } => {
                let Some(Check::Antigravity(_, request)) = self.check else { return Err(Error::InvalidData) };
                let identity = matches!(*request, Request::AntigravityIdentity { .. });
                return match port.request(&target, *request, c)? {
                    Reply::AntigravityIdentity(agy_identity) if identity => Ok(Output { agy_identity, ..Output::default() }),
                    Reply::AntigravityProbe(probe) if !identity => Ok(Output { agy: Some(probe), ..Output::default() }),
                    _ => Err(Error::InvalidData),
                };
            }
            Effect::CompareHistory { .. } => {
                if let Some(Check::Session(probe)) = self.check {
                    let finding = probe.run(port, c)?;
                    return Ok(Output { session: Some((probe, finding)), ..Output::default() });
                }
                let Some(Check::History(check)) = self.check else { return Err(Error::InvalidData) };
                let result = check.compare(port, c);
                return Ok(Output { comparison: Some((check, result)), ..Output::default() });
            }
            Effect::BrowseImport { request, provider, .. } => {
                let launcher = if let Some(Check::HistoryLauncher(path)) = self.check { Some(path) } else { None };
                let listing = import::Roots::browse(self.root.ok_or(Error::InvalidData)?, provider, launcher, port, c).map_err(import_error)?;
                Update::ImportListing { request, listing }
            }
            Effect::ImportOne { request, entry, project, workspace } => {
                if let Some(Check::OpenCode(mut imported)) = self.check {
                    imported.verify_opencode(port, c)?;
                    return Ok(Output { archive: Some(imported), ..Output::default() });
                }
                let launcher = if let Some(Check::HistoryLauncher(path)) = self.check { Some(path) } else { None };
                let (mut archive, stamp) = import::Roots::new(self.root.ok_or(Error::InvalidData)?, entry.provider, port, c)?.with_launcher(launcher).for_project(Some(&workspace.root)).load(port, c, &entry).map_err(import_error)?;
                if archive.preview.title.is_empty() {
                    archive.preview.title.clone_from(&entry.title);
                }
                return Ok(Output { archive: Some(Box::new(import::Imported { request, project, workspace, archive, stamp })), ..Output::default() });
            }
            Effect::WatchGit { roots, include_untracked } => {
                let target = self.targets.first().ok_or(Error::InvalidData)?;
                let paths = roots.into_iter().map(|root| root.path.to_string()).zip(self.revisions).collect();
                let reply = port.request(target, Request::GitChanges { paths, include_untracked }, c)?;
                return Ok(Output { git: Some(Box::new(reply)), ..Output::default() });
            }
            Effect::CopyRange { session, request, stream, mut from, mut to, russian, root, activity } => {
                if to < from {
                    std::mem::swap(&mut from, &mut to);
                }
                let mut text = String::new();
                let mut next = from.block.0;
                let end = to.block.0.checked_add(1).ok_or(Error::TooLarge)?;
                while next < end {
                    c.check()?;
                    let blocks = port.page(session, &stream, next..end.min(next.saturating_add(128)), c)?;
                    if blocks.is_empty() {
                        return Err(Error::InvalidData);
                    }
                    for block in &blocks {
                        if block.id.0 != next || next >= end {
                            return Err(Error::InvalidData);
                        }
                        next += 1;
                    }
                    port.copy_text()(&blocks, from, to, &mut text, russian, &root, activity.as_deref());
                    if text.len() > LIMIT {
                        return Err(Error::TooLarge);
                    }
                }
                Update::Copied { request, text: text.into() }
            }
            Effect::ResolveLink { request, target, base, link } => Update::Link { request, link: resolve(port, &target, base, link, c)? },
            Effect::ReadGit { request, root, query } => {
                let Reply::GitData(data) = port.request(&root.target, Request::ReadGit { cwd: root.path.to_string(), query }, c)? else { return Err(Error::InvalidData) };
                Update::GitData { request, data: Ok(data) }
            }
            Effect::ReviewEdit { request, session, connection, turn, path, action } => {
                let root = self.root.ok_or(Error::InvalidData)?;
                let Some(Check::Edit(edit)) = self.check else { return Err(Error::InvalidData) };
                let reply = port.request(&root.target, Request::ReviewEdit { cwd: root.path.to_string(), edit, action: action.clone() }, c)?;
                let Reply::GitData(GitData::Edit(result)) = reply else { return Err(Error::InvalidData) };
                let valid = match (&action, &*result) {
                    (EditAction::Preview, EditResult::Preview { lines, .. }) => !lines.is_empty() && lines.len() <= 1024,
                    (EditAction::Decide(choice, _), EditResult::Decided(actual)) => choice == actual,
                    (_, EditResult::Conflict | EditResult::Unavailable | EditResult::Unknown) => true,
                    _ => false,
                };
                if !valid {
                    return Err(Error::InvalidData);
                }
                let update = Update::GitData { request, data: Ok(GitData::Edit(result)) };
                return Ok(Output { update: Some(update), edit: Some((session, connection, turn, path)), ..Output::default() });
            }
            Effect::LocalModels { target, request, task, port: number } => {
                let Reply::LocalModels(result) = port.request(&target, Request::LocalModels { port: number, task }, c)? else { return Err(Error::Busy) };
                Update::LocalModels { request, result }
            }
            Effect::ProjectSkills { root, .. } => return Ok(Output { skills: skills::find(port, &root, c)?, ..Output::default() }),
            Effect::InspectAccess { provider, target } => {
                let access = match self.check {
                    Some(Check::Access(launch)) => match port.request(&target, Request::ProviderAccess { launch: *launch, provider }, c) {
                        Ok(Reply::ProviderAccess(access)) => Some(access),
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        _ => None,
                    },
                    _ => None,
                };
                Update::ProviderAccess { provider, target, access }
            }
            Effect::Utility { request, root, operation, .. } => {
                let logout = if let syntra_core::command::Utility::Logout(provider) = &operation { Some(QuotaScope { login: None, provider: *provider, target: root.target.clone() }) } else { None };
                let request_body = match (self.check, &logout) {
                    (Some(Check::Access(launch)), Some(scope)) => Request::ProviderLogout { launch: *launch, provider: scope.provider },
                    _ => Request::Utility { cwd: root.path.to_string(), operation },
                };
                let Reply::Text { text, truncated } = port.request(&root.target, request_body, c)? else {
                    return Err(Error::Service(phrase!("The service returned an unexpected response instead of command output.", "Служба вернула неожиданный ответ вместо результата команды.").into()));
                };
                if truncated || text.len() > 65536 {
                    return Err(Error::Service(phrase!("The command output is incomplete or exceeds the 64 KiB limit.", "Результат команды получен не полностью или превышает лимит в 64 КиБ.").into()));
                }
                Update::Utility { request, result: Ok(text), logout }
            }
            Effect::ListFonts(request) => {
                #[cfg(windows)]
                let mut families = syntra_windows::installed_families().map_err(|_| Error::Unsupported)?;
                #[cfg(target_os = "linux")]
                let mut families = syntra_linux::installed_families();
                families.retain(|name| !name.is_empty() && name.len() <= 512 && !name.chars().any(char::is_control));
                families.sort_by_cached_key(|name| name.to_lowercase());
                families.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
                families.truncate(16_384);
                Update::Fonts { request, families }
            }
            Effect::FileSuggestions { request, root, query, refresh } => files::suggest(request, root, query, refresh, |target, search| port.request(target, search, c))?,
            Effect::OpenUrl { url: link } => {
                if !url(&link) {
                    return Err(Error::Service(phrase!("Use a complete http:// or https:// address without spaces.", "Укажите полный адрес с http:// или https:// без пробелов.").into()));
                }
                port.open_url(&link, c)?;
                return Ok(Output::default());
            }
            Effect::OpenResource { target, path, line, action } => {
                let source = picked(&self.targets, target.clone(), &path)?;
                if source.target != target {
                    return Err(Error::TargetMismatch);
                }
                if !valid_path(&target, &source.path) || (target.is_local() && !Path::new(source.path.as_ref()).is_absolute()) {
                    return Err(Error::Service(phrase!("The path is invalid for this environment. Choose a file using its full path.", "Путь недопустим для этой среды. Выберите файл по полному пути.").into()));
                }
                let info = stat(port, &target, source.path.to_string(), None, c)?;
                if !valid_path(&target, &info.path) {
                    return Err(Error::InvalidData);
                }
                if info.directory && !matches!(action, OpenAction::Open | OpenAction::Reveal) {
                    return Err(Error::Service(phrase!("A folder was selected. Choose a file.", "Выбрана папка. Укажите файл.").into()));
                }
                let source = TargetPath { target, path: info.path.into() };
                if let OpenAction::Preview(key) = action {
                    let (data, truncated) = beginning(port, &source, c)?;
                    return Ok(Update::Preview { key, preview: file_preview(&data, truncated) }.into());
                }
                let image = if action == OpenAction::CopyImage { Some(image::for_display(&read(port, &source, LIMIT, c)?, u32::MAX)?) } else { None };
                c.check()?;
                port.resource(source, action, line, image, c)?;
                return Ok(Output::default());
            }
            Effect::GalleryIndex { session, request, stream, codex, blocks } => {
                let mut entries = Vec::new();
                let mut next = 0u32;
                const ENTRY_LIMIT: usize = 1 << 18;
                while next < blocks {
                    c.check()?;
                    let page = port.page(session, &stream, next..blocks.min(next.saturating_add(128)), c)?;
                    if page.is_empty() {
                        return Err(Error::InvalidData);
                    }
                    for block in page {
                        c.check()?;
                        if block.id.0 != next || next >= blocks {
                            return Err(Error::InvalidData);
                        }
                        next += 1;
                        syntra_ui::transcript::pictures::visit(&block, codex, |location, _| {
                            if entries.len() <= ENTRY_LIMIT {
                                entries.push(location)
                            }
                        });
                        if entries.len() > ENTRY_LIMIT {
                            return Err(Error::TooLarge);
                        }
                    }
                }
                Update::GalleryIndex { request, entries: Some(entries) }
            }
            Effect::GalleryPage { session, request, stream, codex, root, locations, prefetch } => {
                let mut pictures = Vec::new();
                for location in locations.into_iter().take(if prefetch { 2 } else { 1 }) {
                    c.check()?;
                    let id = location.block.0;
                    let blocks = port.page(session, &stream, id..id.saturating_add(1), c)?;
                    let Some(block) = blocks.first().filter(|b| b.id == location.block) else { continue };
                    if let Some(mut pic) = syntra_ui::transcript::pictures::get(block, codex, &root, location) {
                        if prefetch {
                            let budget = syntra_ui::effect::GalleryImage::NEIGHBOR_LIMIT;
                            if pic.bytes() > budget {
                                continue;
                            }
                            if let ImageSource::Path(path) = &pic.source {
                                match image_bytes(port, &pic.root.target, &pic.root.path, path, budget - pic.bytes(), c) {
                                    Ok((bytes, _)) => pic.prefetched = Some(bytes.into()),
                                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                                    Err(_) => {}
                                }
                            }
                        }
                        pictures.push(pic)
                    }
                }
                Update::GalleryPage { request, pictures }
            }
            Effect::EmbeddedImage { bytes, action } => {
                c.check()?;
                port.embedded(image::for_display(&bytes, u32::MAX)?, action, c)?;
                return Ok(Output::default());
            }
            Effect::StoredImage { session, key, action } => {
                capture::action(port, session, &key, action, c)?;
                return Ok(Output::default());
            }
            Effect::LocateImage { session, key, path } => {
                let error = capture::locate(port, session, &key, &self.targets, &path, c).err().map(|error| error.to_string());
                Update::ImageStored { session, key, error }
            }
            Effect::DecodeImage { key, target, base, source, max_side } => {
                let image = match source {
                    ImageSource::Stored { session, key, .. } => capture::decode(port, session, &key, max_side, c),
                    ImageSource::Encoded { bytes, .. } => image::for_display(&bytes, max_side),
                    ImageSource::Remote(_) => Err(Error::Service(phrase!("Syntra does not download remote images. Open the link in your browser.", "Syntra не загружает изображения по внешним ссылкам. Откройте ссылку в браузере.").into())),
                    ImageSource::Path(path) => {
                        let read = decode_file(port, key, target, base, path, max_side, c);
                        return Ok(read.unwrap_or_else(|e| Update::Image { key, image: Err(inline_image_error(e).to_string()) }).into());
                    }
                };
                Update::Image { key, image: image.map_err(|e| e.to_string()) }
            }
            Effect::DiscoverIcons { project } => {
                let Some(Check::Icon(task)) = self.check else { return Err(Error::InvalidData) };
                Update::IconChoices { project, choices: task.choices(c) }
            }
            effect @ (Effect::SetProjectIcon { project, .. } | Effect::ChooseIcon { project, .. } | Effect::RefreshIcon(project)) => {
                let Some(Check::Icon(task)) = self.check else { return Err(Error::InvalidData) };
                let output = task.run(project, effect, &self.targets, port, c).map_err(|e| match e {
                    Error::Unsupported => Error::Service(phrase!("Unrecognized project icon format. Choose PNG, SVG, JPEG, GIF, WebP, ICO or Android XML.", "Формат значка проекта не распознан. Выберите PNG, SVG, JPEG, GIF, WebP, ICO или Android XML.").into()),
                    Error::InvalidData => Error::Service(phrase!("The icon is invalid or a referenced resource is missing.", "Значок повреждён или один из его ресурсов недоступен.").into()),
                    other => other,
                })?;
                return Ok(Output { icon: Some((project, Box::new(output))), ..Default::default() });
            }
            Effect::StorePastedImage { session, png } => {
                let root = self.root.ok_or_else(no_attachment_target)?;
                if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Err(Error::Service(phrase!("The clipboard did not provide a PNG image. Copy the image again or attach the original file.", "В буфере обмена нет изображения PNG. Скопируйте изображение заново или прикрепите исходный файл.").into()));
                }
                image::for_display(&png, 1)?;
                c.check()?;
                let source = port.upload(&root, "paste.png", png, c)?;
                if source.target != root.target {
                    return Err(Error::TargetMismatch);
                }
                Update::Attached { session, attachments: vec![attachment(source)] }
            }
            Effect::AttachFiles { session, paths } => {
                let root = self.root.ok_or_else(no_attachment_target)?;
                if paths.len() > 64 {
                    return Err(too_many_files());
                }
                let mut attachments = Vec::new();
                for path in paths {
                    c.check()?;
                    let mut source = picked(&self.targets, Target::Local, path_text(&path)?)?;
                    if source.target != root.target {
                        let bytes = read(port, &source, LIMIT, c)?;
                        let name = source.path.rsplit(['\\', '/']).next().unwrap_or_default();
                        if matches!(name, "" | "." | "..") {
                            return Err(Error::Service(phrase!("The attachment has no file name. Choose a named file.", "У вложения нет имени. Выберите файл с именем.").into()));
                        }
                        source = port.upload(&root, name, bytes, c)?;
                        if source.target != root.target {
                            return Err(Error::TargetMismatch);
                        }
                    } else {
                        let info = stat(port, &source.target, source.path.to_string(), None, c)?;
                        if info.directory {
                            return Err(Error::Service(phrase!("Folders cannot be attached. Choose files inside the folder.", "Папку нельзя прикрепить. Выберите файлы внутри неё.").into()));
                        }
                        if info.size > LIMIT as u64 {
                            return Err(Error::TooLarge);
                        }
                    }
                    attachments.push(attachment(source));
                }
                Update::Attached { session, attachments }
            }
            Effect::CheckAttachments { request, target, files } => {
                if let Some(Check::Media(_, _, attachments, oversized)) = self.check {
                    return Ok(Output { media: antigravity::read_media(port, c, &target, attachments, oversized)?, ..Output::default() });
                }
                if files.len() > 64 {
                    return Err(Error::TooLarge);
                }
                for file in files {
                    c.check()?;
                    if file.target != target || !valid_path(&target, &file.path) {
                        return Err(Error::InvalidData);
                    }
                    let info = stat(port, &target, file.path.to_string(), None, c)?;
                    if info.directory || info.size > LIMIT as u64 {
                        return Err(Error::InvalidData);
                    }
                }
                Update::AttachmentsChecked { request, available: true }
            }
            effect => port.read(effect, c)?,
        };
        Ok(update.into())
    }
}

#[cfg(test)]
mod tests;
