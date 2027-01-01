use crate::desktop::{Ask, Desktop};
use crate::hosts::Hosts;
use crate::library::{Library, Shelf, WINDOW};
use crate::runtime::ports::{AdapterFactory, Error, Ports, Result, Startup, UiSink};
use crate::runtime::Runtime;
use crossbeam_channel::{Sender, bounded};
use syntra_core::command::{Open, ProviderSettings, SessionSpec};
use syntra_core::event::ProviderKind;
use syntra_core::ids::{ConnectionId, NativeId, SessionId};
use syntra_core::phrase;
use syntra_core::quota::QuotaScope;
use syntra_core::session::SessionState;
use syntra_core::target::{Target, TargetPath};
use syntra_gfx::shell::Waker;
use syntra_providers::Adapter;
use syntra_providers::claude::ClaudeAdapter;
use syntra_providers::codex::CodexAdapter;
use syntra_store::Store;
use syntra_ui::effect::{Snapshot, StoredSession, Update};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const DATA_VARIABLE: &str = "SYNTRA_DATA";
const RELEASES: &str = "https://github.com/brano-san/syntra/releases";
const HANDOVER: Duration = Duration::from_secs(12);
const HANDOVER_STEP: Duration = Duration::from_millis(25);

#[cfg(windows)]
mod instance;

pub enum Boot {
    #[cfg(windows)]
    Activated,
    Running(Runtime, Hosts),
    Failed(String),
}

pub struct Outlets {
    pub russian_system: bool,
    pub updates: Sender<Update>,
    pub finished: Sender<Option<u32>>,
    pub asks: Sender<Ask>,
    pub boot: Sender<Boot>,
    pub waker: Arc<dyn Waker>,
}

struct Window {
    finished: Sender<Option<u32>>,
    updates: Sender<Update>,
    waker: Arc<dyn Waker>,
}

impl UiSink for Window {
    fn push(&mut self, update: Update) {
        if let Update::ShutdownComplete { left_running } = update {
            let _ = self.finished.try_send(left_running);
            self.waker.wake();
        } else {
            let _ = self.updates.send(update);
        }
    }

    fn wake(&self) {
        self.waker.wake();
    }
}

pub(crate) struct Adapters;

impl AdapterFactory for Adapters {
    fn create(&self, connection: ConnectionId, scope: &QuotaScope, session: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>> {
        Ok(match scope.provider {
            provider if provider.is_opencode() => Box::new(syntra_providers::opencode::OpenCode::new(connection, scope.target.clone())),
            ProviderKind::Antigravity => Box::new(match session {
                Some((id, spec)) => syntra_providers::antigravity::AntigravityAdapter::new(connection, id, spec),
                None => syntra_providers::antigravity::AntigravityAdapter::probe(connection, SessionId::fresh(), probe(&scope.target)),
            }),
            ProviderKind::Qwen => Box::new(match session {
                Some((id, spec)) => syntra_providers::qwen::QwenAdapter::new(connection, id, spec),
                None => syntra_providers::qwen::QwenAdapter::probe(connection, SessionId::fresh(), probe(&scope.target)),
            }),
            ProviderKind::Kimi => Box::new(syntra_providers::kimi::KimiAdapter::new(connection, scope.target.clone(), session.is_none())),
            ProviderKind::Acp(agent) => Box::new(match session {
                Some((id, spec)) => syntra_providers::acp::AcpAdapter::new(agent, connection, id, spec),
                None => syntra_providers::acp::AcpAdapter::probe(agent, connection, SessionId::fresh(), probe(&scope.target)),
            }),
            ProviderKind::ZCode => Box::new(match session {
                Some((id, spec)) => syntra_providers::zcode::ZCode::session(connection, id, spec),
                None => syntra_providers::zcode::ZCode::new(connection),
            }),
            ProviderKind::Codex => Box::new(CodexAdapter::new(connection, scope.target.clone())),
            ProviderKind::Claude => Box::new(match session {
                Some((session, spec)) => ClaudeAdapter::new(connection, session, spec),
                None => ClaudeAdapter::account_only(connection, SessionId::fresh(), probe(&scope.target)),
            }),
        })
    }
}

fn probe(target: &Target) -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: target.clone(), path: "".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: NativeId::unique() } }
}

pub fn data_folder() -> Option<PathBuf> {
    if let Some(folder) = std::env::var_os(DATA_VARIABLE).filter(|folder| !folder.is_empty()) {
        return Some(folder.into());
    }
    #[cfg(windows)]
    return Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Syntra"));
    #[cfg(not(windows))]
    return std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|folder| folder.is_absolute()).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"))).map(|folder| folder.join("syntra"));
}

pub fn prepare_data_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(folder)?;
    #[cfg(unix)]
    if std::env::var_os(DATA_VARIABLE).is_none_or(|value| value.is_empty()) && data_folder().as_deref() == Some(folder) {
        restrict_profile(folder, |path, mode| std::fs::set_permissions(path, mode))?;
    }
    Ok(())
}

#[cfg(unix)]
fn restrict_profile(folder: &Path, set: impl FnOnce(&Path, std::fs::Permissions) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = folder.symlink_metadata()?;
    let mode = metadata.permissions().mode();
    if metadata.is_dir() && mode & 0o077 != 0 {
        if let Err(error) = set(folder, std::fs::Permissions::from_mode(mode & 0o700)) {
            eprintln!("Syntra: could not restrict profile permissions: {error}");
        }
    }
    Ok(())
}

fn open_store(path: &Path) -> Result<(Store, syntra_store::Snapshot, Option<String>)> {
    let deadline = Instant::now() + HANDOVER;
    loop {
        match Store::open_catalog(path) {
            Err(error @ syntra_store::Error::Damaged(_)) => {
                let (store, snapshot) = Store::open_catalog(path)?;
                return Ok((store, snapshot, Some(error.to_string())));
            }
            #[cfg(windows)]
            Err(syntra_store::Error::Locked) if instance::activate(path) || path.canonicalize().is_ok_and(|resolved| instance::activate(&resolved)) => return Err(Error::Activated),
            Err(syntra_store::Error::Locked) if Instant::now() < deadline => thread::sleep(HANDOVER_STEP),
            Err(syntra_store::Error::NewerSchema(version)) => return Err(newer_profile(path, version)),
            other => {
                let (store, snapshot) = other?;
                return Ok((store, snapshot, None));
            }
        }
    }
}

fn newer_profile(database: &Path, version: i64) -> Error {
    let mut message = format!(
        "{} {version}. {}\n{} {RELEASES}",
        phrase!("A newer version of Syntra upgraded this chat history to format", "Более новая версия Syntra перевела историю чатов в формат"),
        phrase!("Nothing was deleted.", "Данные не удалены."),
        phrase!("To keep all messages, install the latest version:", "Чтобы сохранить все сообщения, установите последнюю версию:")
    );
    if let (Some(folder), Some(copy)) = (database.parent(), syntra_store::compatible_backup(database).as_deref().and_then(Path::file_name)) {
        message.push_str(&format!(
            "\n{} {}\n{} syntra.db, syntra.db-wal, syntra.db-shm\n{} {} {} syntra.db\n{}",
            phrase!("To go back to the copy made before the upgrade, close Syntra and open the folder", "Чтобы вернуться к копии, созданной до перехода, закройте Syntra и откройте папку"),
            folder.display(),
            phrase!("Move these files to another folder, if present:", "Перенесите в другую папку файлы, если они есть:"),
            phrase!("Then rename", "Затем переименуйте"),
            copy.to_string_lossy(),
            phrase!("to", "в"),
            phrase!("Messages added after the upgrade remain only in the moved files.", "Сообщения, добавленные после перехода, останутся только в перенесённых файлах.")
        ));
    }
    Error::Service(message)
}

fn catalog_notice(stored: &syntra_store::Snapshot) -> Option<String> {
    let mut notices = Vec::new();
    if !stored.unreadable_sessions.is_empty() {
        notices.push(format!(
            "{} {}. {}",
            phrase!("Some chats could not be opened. Skipped", "Часть чатов не удалось открыть. Пропущено"),
            stored.unreadable_sessions.len(),
            phrase!("The original records are still in the database. Check your backup.", "Исходные записи остались в базе. Проверьте резервную копию.")
        ));
    }
    if stored.unreadable_entries > 0 {
        notices.push(format!(
            "{} {}. {}",
            phrase!("Unreadable catalog entries", "Нечитаемых записей каталога"),
            stored.unreadable_entries,
            phrase!("Before replacing a damaged entry, Syntra saves the original in a separate syntra.db.catalog.N file.", "Перед заменой повреждённой записи Syntra сохранит оригинал в отдельном файле syntra.db.catalog.N.")
        ));
    }
    if stored.recovered_settings {
        notices.push(phrase!("Some settings could not be read. Syntra will save the original data in syntra.db.settings.N before replacing it.", "Часть настроек не удалось прочитать. Перед заменой Syntra сохранит исходные данные в файле syntra.db.settings.N.").into());
    }
    (!notices.is_empty()).then(|| notices.join(" "))
}

fn mark_interrupted(store: &Store, stored: &mut syntra_store::Snapshot) -> Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64);
    let mut batches = Vec::new();
    let mut views = Vec::new();
    for session in stored.sessions.iter_mut().filter(|session| session.interrupted) {
        session.view.interrupted = true;
        views.push((session.meta.id, session.revision, session.view.clone()));
        let mut state = SessionState::new(session.meta.id, session.resume());
        state.note(now, phrase!("Interrupted when Syntra closed. Nothing was sent again.", "Прервано закрытием Syntra. Повторной отправки не было."));
        session.revision = state.revision();
        session.blocks += 1;
        batches.extend(state.take_batch());
    }
    if !views.is_empty() {
        store.save_interrupted(views, batches)?.wait()?;
    }
    Ok(())
}

fn local_snapshot(stored: syntra_store::Snapshot) -> Startup {
    let facts = stored.targets.iter().cloned().collect();
    let mut startup = Startup { facts, ..Default::default() };
    let mut targets = vec![Target::Local];
    targets.extend(stored.targets.into_iter().map(|(target, _)| target).filter(|target| !target.is_local()));
    let mut sessions = Vec::with_capacity(stored.sessions.len());
    let mut failures = std::collections::BTreeMap::new();
    for session in stored.sessions {
        if let Some(failure) = session.failure {
            failures.insert(session.meta.id, failure);
        }
        startup.streams.insert(session.meta.id, session.streams);
        sessions.push(StoredSession { meta: session.meta, revision: session.revision, blocks: session.blocks, workers: session.workers, draft: session.draft, view: session.view });
    }
    let layout = stored.layouts.into_iter().find(|(window, _)| *window == WINDOW).map(|(_, layout)| layout);
    startup.snapshot = Snapshot { failures, projects: stored.projects, sessions, layout, settings: stored.settings, quota: stored.quota, targets };
    startup
}

struct Catalog {
    folder: PathBuf,
    store: Arc<Store>,
    notice: Option<String>,
    startup: Startup,
}

fn load_catalog() -> Result<Catalog> {
    let folder = data_folder().ok_or_else(|| Error::Service(phrase!("Syntra could not locate its data folder. Set SYNTRA_DATA to a writable folder.", "Syntra не нашла папку данных. Укажите доступную для записи папку в SYNTRA_DATA.").into()))?;
    prepare_data_folder(&folder).map_err(|e| Error::from(e).context(phrase!("Could not create the Syntra data folder.", "Не удалось создать папку данных Syntra.")))?;
    let database = folder.join("syntra.db");
    let (store, mut stored, notice) = open_store(&database)?;
    let notice = notice.or_else(|| catalog_notice(&stored));
    let store = Arc::new(store);
    mark_interrupted(&store, &mut stored)?;
    let mut startup = local_snapshot(stored);
    startup.highest_id = store.highest_id;
    Ok(Catalog { folder, store, notice, startup })
}

fn assemble(catalog: Catalog, outlets: &Outlets) -> Result<(Runtime, Hosts, impl FnOnce() + 'static)> {
    let Catalog { folder, store, notice, mut startup } = catalog;
    let shelf = Shelf::new(&store);
    startup.russian_system = outlets.russian_system;
    let remind_if_damaged = notice.is_none() && startup.snapshot.sessions.is_empty();
    let projects = startup.snapshot.projects.clone();
    let targets = startup.snapshot.targets.clone();
    let attachments = std::path::absolute(folder.join("attachments"))?;
    let mut hosts = None;
    let runtime = Runtime::try_spawn(startup, |input| {
        let connected = Hosts::new(input.host);
        hosts = Some(connected.clone());
        let library = Library::new(store.clone(), &projects, input.store)?;
        let work = Desktop { hosts: connected.clone(), shelf: shelf.clone(), asks: outlets.asks.clone(), waker: outlets.waker.clone(), attachments, store: Arc::downgrade(&store) };
        Ok(Ports { host: Box::new(connected), store: Box::new(library), adapters: Box::new(Adapters), work: Arc::new(work), ui: Box::new(Window { finished: outlets.finished.clone(), updates: outlets.updates.clone(), waker: outlets.waker.clone() }) })
    })?;
    if let Some(message) = notice {
        runtime.publisher()(Update::Failure { session: None, message });
    }
    let publish = runtime.publisher();
    let discover = move || {
        match syntra_store::backups(&folder.join("syntra.db")) {
            Ok(copies) => {
                if remind_if_damaged {
                    if let Some(copy) = copies.iter().find(|copy| copy.damaged) {
                        let message = syntra_store::Error::Damaged(PathBuf::from(&copy.path)).to_string();
                        publish(Update::Failure { session: None, message });
                    }
                }
                publish(Update::HistoryBackups(copies));
            }
            Err(error) => publish(Update::Failure { session: None, message: format!("{} {error}", phrase!("Could not list history backups.", "Не удалось получить список резервных копий истории.")) }),
        }
        for project in projects.iter().filter(|project| project.has_icon) {
            let icon = shelf.icon(project.id);
            publish(Update::ProjectIcon { project: project.id, icon });
        }
        drop(shelf);
        publish(Update::Targets(crate::targets::discover(&folder, targets)));
    };
    Ok((runtime, hosts.ok_or(Error::Closed)?, discover))
}

#[cfg(windows)]
pub fn activate_running() -> bool {
    data_folder().is_some_and(|folder| instance::activate(&folder.join("syntra.db")))
}

pub fn prepare() -> std::io::Result<Sender<Outlets>> {
    let (sender, receiver) = bounded(1);
    #[cfg(windows)]
    let thread = instance::current_thread();
    thread::Builder::new().name("boot".into()).spawn(move || {
        let catalog = load_catalog();
        let Ok(outlets) = receiver.recv() else { return };
        let outcome = match catalog.and_then(|catalog| assemble(catalog, &outlets)) {
            Ok((runtime, hosts, discover)) => {
                #[cfg(windows)]
                let _ = instance::register(thread);
                if outlets.boot.send(Boot::Running(runtime, hosts)).is_ok() {
                    outlets.waker.wake();
                    drop(outlets);
                    discover();
                }
                return;
            }
            #[cfg(windows)]
            Err(Error::Activated) => Boot::Activated,
            Err(error) => Boot::Failed(error.to_string()),
        };
        let _ = outlets.boot.send(outcome);
        outlets.waker.wake();
    })?;
    Ok(sender)
}

#[cfg(test)]
mod tests;
