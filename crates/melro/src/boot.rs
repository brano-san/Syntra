use crate::desktop::{Ask, Desktop};
use crate::hosts::Hosts;
use crate::library::{Library, Shelf, WINDOW};
use crate::runtime::ports::{AdapterFactory, Error, Ports, Result, Startup, UiSink};
use crate::runtime::{Runtime, decode_image};
use crossbeam_channel::Sender;
use melro_core::command::{Open, ProviderSettings, SessionSpec};
use melro_core::event::ProviderKind;
use melro_core::ids::{ConnectionId, NativeId, SessionId};
use melro_core::phrase;
use melro_core::quota::QuotaScope;
use melro_core::target::{Target, TargetPath};
use melro_gfx::shell::Waker;
use melro_providers::Adapter;
use melro_providers::claude::ClaudeAdapter;
use melro_providers::codex::CodexAdapter;
use melro_store::Store;
use melro_ui::effect::{IconState, Snapshot, StoredSession, Update};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

const DATA_VARIABLE: &str = "MELRO_DATA";
const ICON_SIDE: u32 = 128;

pub enum Boot {
    Running(Runtime, Hosts),
    Failed(String),
}

pub struct Outlets {
    pub updates: Sender<Update>,
    pub asks: Sender<Ask>,
    pub boot: Sender<Boot>,
    pub waker: Arc<dyn Waker>,
}

struct Window {
    updates: Sender<Update>,
    waker: Arc<dyn Waker>,
}

impl UiSink for Window {
    fn push(&mut self, update: Update) {
        let _ = self.updates.send(update);
    }

    fn wake(&self) {
        self.waker.wake();
    }
}

struct Adapters;

impl AdapterFactory for Adapters {
    fn create(&self, connection: ConnectionId, scope: &QuotaScope, session: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>> {
        Ok(match scope.provider {
            ProviderKind::Codex => Box::new(CodexAdapter::new(connection, scope.target.clone())),
            ProviderKind::Claude => {
                let (session, spec) = session.unwrap_or_else(|| (SessionId::fresh(), probe(&scope.target)));
                Box::new(ClaudeAdapter::new(connection, session, spec))
            }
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
    return Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Melro"));
    #[cfg(not(windows))]
    return std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|folder| folder.is_absolute()).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"))).map(|folder| folder.join("melro"));
}

fn open_store(path: &Path) -> Result<(Store, Option<String>)> {
    match Store::open(path) {
        Err(melro_store::Error::Damaged(moved)) => {
            let notice = format!("{} {}", phrase!("The history was damaged and moved to", "История была повреждена и перемещена в"), moved.display());
            Ok((Store::open(path)?, Some(notice)))
        }
        Err(melro_store::Error::Locked) => Err(Error::Service(phrase!("Melro is already running", "Melro уже запущен").into())),
        other => Ok((other?, None)),
    }
}

fn local_snapshot(stored: melro_store::Snapshot) -> Startup {
    let facts = stored.targets.iter().cloned().collect();
    let mut startup = Startup { facts, ..Default::default() };
    let mut targets = vec![Target::Local];
    targets.extend(stored.targets.into_iter().map(|(target, _)| target).filter(|target| !target.is_local()));
    let mut sessions = Vec::with_capacity(stored.sessions.len());
    for session in stored.sessions {
        startup.streams.insert(session.meta.id, session.streams);
        sessions.push(StoredSession { meta: session.meta, revision: session.revision, blocks: session.blocks, workers: session.workers, draft: session.draft, view: session.view });
    }
    let layout = stored.layouts.into_iter().find(|(window, _)| *window == WINDOW).map(|(_, layout)| layout);
    startup.snapshot = Snapshot { projects: stored.projects, sessions, layout, settings: stored.settings, quota: stored.quota, targets };
    startup
}

fn assemble(outlets: &Outlets) -> Result<(Runtime, Hosts, Option<String>)> {
    let service = |error: std::io::Error| Error::Service(error.to_string());
    let folder = data_folder().ok_or(Error::Unsupported)?;
    std::fs::create_dir_all(&folder).map_err(service)?;
    let (store, notice) = open_store(&folder.join("melro.db"))?;
    let store = Arc::new(store);
    let shelf = Shelf::new(&store);
    let mut startup = local_snapshot(store.snapshot()?.wait()?);
    startup.highest_id = store.highest_id;
    let projects = startup.snapshot.projects.clone();
    let targets = startup.snapshot.targets.clone();
    let mut hosts = None;
    let mut failure = None;
    let runtime = Runtime::spawn(startup, |input| {
        let connected = Hosts::new(input.host);
        hosts = Some(connected.clone());
        let library = Library::new(store.clone(), &projects, input.store);
        let work = Desktop { hosts: connected.clone(), shelf: shelf.clone(), asks: outlets.asks.clone(), waker: outlets.waker.clone(), attachments: folder.join("attachments") };
        Ports {
            host: Box::new(connected),
            store: match library {
                Ok(library) => Box::new(library),
                Err(error) => {
                    failure = Some(error);
                    Box::new(NoStore)
                }
            },
            adapters: Box::new(Adapters),
            work: Arc::new(work),
            ui: Box::new(Window { updates: outlets.updates.clone(), waker: outlets.waker.clone() }),
        }
    })
    .map_err(service)?;
    if let Some(error) = failure {
        return Err(service(error));
    }
    let publish = runtime.publisher();
    thread::Builder::new()
        .name("discover".into())
        .spawn(move || {
            for project in projects.iter().filter(|project| project.has_icon) {
                let icon = match shelf.icon(project.id).ok().flatten().map(|bytes| decode_image(&bytes, ICON_SIDE)) {
                    None => IconState::Missing,
                    Some(Ok(image)) => IconState::Ready(image),
                    Some(Err(error)) => IconState::Corrupt(error.to_string()),
                };
                publish(Update::ProjectIcon { project: project.id, icon });
            }
            drop(shelf);
            crate::targets::discover(&folder, targets, |found| publish(Update::Targets(found)));
        })
        .map_err(service)?;
    Ok((runtime, hosts.ok_or(Error::Closed)?, notice))
}

struct NoStore;

impl crate::runtime::ports::StorePort for NoStore {
    fn send(&mut self, _ticket: u64, _write: crate::runtime::ports::Write) -> Result<()> {
        Err(Error::Closed)
    }
}

pub fn begin(outlets: Outlets) -> std::io::Result<()> {
    thread::Builder::new().name("boot".into()).spawn(move || {
        let outcome = match assemble(&outlets) {
            Ok((runtime, hosts, notice)) => {
                if let Some(message) = notice {
                    runtime.publisher()(Update::Failure { session: None, message });
                }
                Boot::Running(runtime, hosts)
            }
            Err(error) => Boot::Failed(error.to_string()),
        };
        let _ = outlets.boot.send(outcome);
        outlets.waker.wake();
    })?;
    Ok(())
}
