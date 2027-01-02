pub mod ports;
pub mod metrics;
mod storage;
mod recovery;
mod lifecycle;
mod review;
mod fork;
mod import;
mod queue;
mod side;
mod authentication;
mod phone;
mod power;
mod connections;
mod files;
mod routing;
mod usage;
mod spend;
mod skills;
mod continuation;
mod work;
mod image;
mod icons;
#[cfg(test)]
pub(crate) mod tests;

use crossbeam_channel::{bounded, Receiver, Sender};
use syntra_gfx::shell::SHUTDOWN_GRACE as GRACE;
use syntra_core::command::{AgentCommand, CommandEnvelope, Open, RejectReason, SessionSpec};
use syntra_core::event::*;
use syntra_core::ids::{self, ConnectionId, SessionId, ProjectId, NativeId};
use syntra_core::quota::{QuotaCache, QuotaScope};
use syntra_core::session::{SessionState, Batch, Resume, Link};
use syntra_core::target::{Target, TargetFacts, TargetPath};
use syntra_providers::{Adapter, Outbox, Line};
use syntra_ui::effect::{QueueAction, QueuePause, QueueView, Effect, Update, Snapshot, Submission};
use syntra_ui::model::{SessionEdit, SessionMeta, Settings, HostStatus, ProviderSetup};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Instant, Duration, SystemTime, UNIX_EPOCH};
use std::thread::{self, JoinHandle};
use ports::*;
use connections::{Process, Host};
use storage::Storage;
use work::maintenance_message;
pub use work::Cancellation;
pub(crate) use work::valid_path;
pub use image::decode as decode_image;
pub(crate) use image::{encode_png, icon as decode_icon};

pub(crate) fn projectless_root(workspace: ids::WorkspaceId) -> Option<TargetPath> {
    create_chat_folder(&crate::data_folder()?, workspace)
}

fn create_chat_folder(base: &std::path::Path, workspace: ids::WorkspaceId) -> Option<TargetPath> {
    if !base.is_absolute() || workspace.0 == 0 {
        return None;
    }
    let chats = base.join("chats");
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    if let Err(e) = builder.create(&chats) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return None;
        }
    }
    let metadata = chats.symlink_metadata().ok()?;
    if !metadata.is_dir() || metadata.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    let path = chats.join(workspace.0.to_string());
    let root = TargetPath { target: Target::Local, path: path.to_str()?.into() };
    builder.create(path).ok()?;
    Some(root)
}

const FRAME: Duration = Duration::from_millis(8);
const BACKGROUND_TEXT_FRAME: Duration = Duration::from_millis(64);
const FLUSH: Duration = Duration::from_millis(250);
const FLUSH_RESERVE: Duration = Duration::from_millis(100);
const DRAIN_RESERVE: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub struct Input {
    pub host: Sender<HostEvent>,
    pub store: Sender<Ack>,
}

enum Action {
    Effect(Box<Effect>),
    Visible(bool, HashSet<SessionId>, HashSet<SessionId>),
    CancelImage(u64),
    Publish(Box<Update>),
}

pub struct Runtime {
    track_drafts: bool,
    actions: Sender<Action>,
    finish: Sender<(Instant, VecDeque<Effect>)>,
    wake: Arc<AtomicBool>,
    stopping: AtomicBool,
    worker: JoinHandle<ShutdownReport>,
}

#[derive(Debug, Default)]
pub struct ShutdownReport {
    pub left_running: Option<u32>,
    pub store_flushed: bool,
    pub workspace_saved: bool,
    pub truncated: bool,
}

impl Runtime {
    pub fn spawn(startup: Startup, connect: impl FnOnce(Input) -> Ports) -> std::io::Result<Self> {
        Self::try_spawn(startup, |input| Ok(connect(input)))
    }

    pub(crate) fn try_spawn(startup: Startup, connect: impl FnOnce(Input) -> std::io::Result<Ports>) -> std::io::Result<Self> {
        ids::allocate_above(startup.highest_id);
        let (actions, ui) = bounded(256);
        let (finish, closing) = bounded(1);
        let (host, events) = bounded(256);
        let (store, acks) = bounded(256);
        let ports = connect(Input { host, store })?;
        let wake = Arc::new(AtomicBool::new(false));
        let pool = work::Pool::new(ports.work.clone())?;
        let pending = wake.clone();
        let wakeups = std::env::var("SYNTRA_EXPERIMENTAL_CLAUDE_WAKEUPS").as_deref() == Ok("1");
        let claude_idle_limit = std::env::var("SYNTRA_EXPERIMENTAL_CLAUDE_IDLE_LIMIT").ok().and_then(|n| n.parse().ok()).filter(|n| wakeups && (1..=64).contains(n));
        let worker = thread::Builder::new().name("runtime".into()).spawn(move || {
            let mut engine = Engine::new(startup, ports, pool, pending);
            engine.wakeups = wakeups;
            engine.claude_idle_limit = claude_idle_limit;
            engine.run(ui, events, acks, closing)
        })?;
        Ok(Self { actions, finish, wake, worker, stopping: AtomicBool::new(false), track_drafts: claude_idle_limit.is_some() })
    }

    fn send(&self, action: Action) -> Result<()> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        self.actions.try_send(action).map_err(|e| if e.is_full() { Error::Busy } else { Error::Closed })?;
        Ok(())
    }

    pub fn effect(&self, effect: Effect) -> Result<()> {
        if matches!(effect, Effect::Shutdown) {
            return self.finish(VecDeque::new());
        }
        self.send(Action::Effect(Box::new(effect)))
    }

    pub fn offer(&self, effect: Effect) -> Option<Effect> {
        if self.stopping.load(Ordering::Acquire) {
            return Some(effect);
        }
        if matches!(effect, Effect::Shutdown) {
            return self.finish(VecDeque::new()).err().map(|_| effect);
        }
        match self.actions.try_send(Action::Effect(Box::new(effect))) {
            Err(err) => match err.into_inner() {
                Action::Effect(effect) => Some(*effect),
                _ => None,
            },
            Ok(()) => None,
        }
    }

    pub(crate) fn finish(&self, remaining: VecDeque<Effect>) -> Result<()> {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        self.finish.try_send((Instant::now() + GRACE - DRAIN_RESERVE, remaining)).map_err(|_| Error::Closed)
    }

    pub(crate) fn ended(&self) -> bool {
        self.worker.is_finished()
    }

    pub fn visible(&self, window: bool, sessions: HashSet<SessionId>) -> Result<()> {
        self.visible_with_drafts(window, sessions, std::iter::empty())
    }

    pub(crate) fn visible_with_drafts(&self, window: bool, sessions: HashSet<SessionId>, drafts: impl Iterator<Item = SessionId>) -> Result<()> {
        let drafts = if self.track_drafts { drafts.collect() } else { HashSet::new() };
        self.send(Action::Visible(window, sessions, drafts))
    }

    pub fn cancel_image(&self, key: u64) -> Result<()> {
        self.send(Action::CancelImage(key))
    }

    pub fn publisher(&self) -> impl Fn(Update) + Send + Clone + 'static {
        let actions = self.actions.clone();
        move |update| {
            let _ = actions.send(Action::Publish(Box::new(update)));
        }
    }

    pub fn begin_drain(&self) {
        self.wake.store(false, Ordering::Release);
    }

    pub fn join(self) -> thread::Result<ShutdownReport> {
        if !self.stopping.load(Ordering::Acquire) {
            let _ = self.finish(VecDeque::new());
        }
        self.worker.join()
    }
}

enum GitPreparation {
    Initial,
    Reading { job: u64, deadline: Instant },
    WaitingForTurn,
    Done(Option<Arc<syntra_core::git::GitStats>>),
}

#[derive(Default)]
enum MediaPreparation {
    #[default]
    Initial,
    Reading(u64),
    Ready(Vec<(TargetPath, Vec<u8>)>),
}

struct Pending {
    media: MediaPreparation,
    git: GitPreparation,
    submission: Submission,
    confirmed_slash: Option<(ConnectionId, u64)>,
    through: u64,
    submitted: bool,
    acknowledged: bool,
}

struct Session {
    turn_git: Option<(ConnectionId, NativeId, Arc<syntra_core::git::GitStats>)>,
    wakeup_due: Option<Instant>,
    restarting: Option<(ConnectionId, Instant)>,
    stop: Option<lifecycle::Stop>,
    refresh_context: bool,
    last_review: u64,
    edit_preview: Option<(ConnectionId, NativeId, String, syntra_core::git::EditVersion)>,
    suggested_turn: Option<(ConnectionId, u32)>,
    enforce_sandbox: bool,
    meta: SessionMeta,
    open: Open,
    state: SessionState,
    pending: Option<Pending>,
    resuming: Option<Submission>,
    replacing: bool,
    waiting: Option<NativeId>,
    stops: VecDeque<(ConnectionId, NativeId)>,
    stopped_turn: Option<(ConnectionId, NativeId)>,
    unconfirmed: Option<queue::Unconfirmed>,
    permitted: Option<NativeId>,
    continuation_key: Option<NativeId>,
    next_frame: Instant,
    text_only: bool,
    streams: HashMap<NativeId, u32>,
    messages: VecDeque<NativeId>,
    published: u64,
    meter: Option<spend::Attached>,
    skills: Option<ConnectionId>,
    bound: bool,
    binding: Option<NativeId>,
    failed: bool,
}

impl Session {
    fn new(meta: SessionMeta, open: Open, resume: Resume, now: Instant) -> Self {
        let through = resume.through;
        let bound = meta.external_id.is_some() && meta.facts.is_some();
        Self {
            turn_git: None,
            wakeup_due: None,
            restarting: None,
            stop: None,
            refresh_context: false,
            last_review: 0,
            edit_preview: None,
            suggested_turn: None,
            enforce_sandbox: false,
            messages: VecDeque::new(),
            streams: resume.streams.iter().cloned().collect(),
            state: SessionState::new(meta.id, resume),
            meta,
            open,
            pending: None,
            resuming: None,
            replacing: false,
            waiting: None,
            stops: VecDeque::new(),
            stopped_turn: None,
            unconfirmed: None,
            permitted: None,
            continuation_key: None,
            next_frame: now,
            text_only: false,
            published: through,
            meter: None,
            skills: None,
            bound,
            binding: None,
            failed: false,
        }
    }
    fn spec(&self) -> SessionSpec {
        SessionSpec { cwd: self.meta.root.clone(), settings: self.meta.settings.clone(), open: self.open.clone() }
    }
    fn scope(&self) -> QuotaScope {
        QuotaScope { login: self.meta.history.login, target: self.meta.root.target.clone(), provider: self.meta.provider }
    }
    fn connection(&self) -> Option<ConnectionId> {
        self.state.status().connection
    }
    fn answering(&self, message: &NativeId) -> bool {
        self.state.status().turn.as_ref().is_some_and(|t| matches!(&t.origin, TurnOrigin::User { message: key } if key == message))
    }

    fn remember_stop(&mut self, connection: ConnectionId, message: NativeId) {
        self.stops.retain(|(source, known)| *source == connection && *known != message);
        if self.stops.len() == syntra_core::transcript::LATE_PROMPT_LIMIT {
            self.stops.pop_front();
        }
        self.stops.push_back((connection, message));
    }

    fn stops_message(&self, connection: ConnectionId, message: &NativeId) -> bool {
        self.stops.iter().any(|(source, known)| *source == connection && known == message)
    }

    fn stops_turn(&self, connection: ConnectionId, origin: &TurnOrigin) -> bool {
        match (origin, &self.waiting) {
            (TurnOrigin::User { message }, _) | (TurnOrigin::Unknown, Some(message)) => self.stops_message(connection, message),
            (TurnOrigin::Unknown, None) => self.stops.iter().any(|(source, _)| *source == connection),
            (TurnOrigin::Worker { .. }, _) => false,
        }
    }

    fn was_stopped(&self, connection: ConnectionId, turn: &NativeId) -> bool {
        self.stopped_turn.as_ref().is_some_and(|(source, stopped)| *source == connection && stopped == turn) || self.state.status().turn.as_ref().is_some_and(|t| t.id == *turn && (t.interrupting || self.stops_turn(connection, &t.origin)))
    }

    fn during(&self, turn: &NativeId) -> bool {
        self.state.status().turn.as_ref().is_some_and(|t| t.id == *turn)
    }
}

struct SessionSummary<'a> {
    meta: &'a SessionMeta,
    activity: syntra_core::session::Activity,
    failure: Option<syntra_core::failure::FailureKind>,
    last_outcome: Option<&'a TurnOutcome>,
}

struct Engine {
    ports: Ports,
    wake: Arc<AtomicBool>,
    now: Instant,
    ms: i64,
    visible: HashSet<SessionId>,
    parked: HashSet<SessionId>,
    wakeups: bool,
    claude_idle_limit: Option<usize>,
    drafts: HashSet<SessionId>,
    window: bool,
    queues: HashMap<SessionId, queue::Queue>,
    sessions: HashMap<SessionId, Session>,
    saved: HashMap<SessionId, (SessionMeta, Resume)>,
    targets: Vec<Target>,
    facts: HashMap<Target, TargetFacts>,
    hosts: HashMap<Target, Host>,
    auth: HashMap<ConnectionId, authentication::Login>,
    sides: HashMap<ConnectionId, side::Call>,
    reviews: HashMap<SessionId, review::Review>,
    phone: Option<phone::Panel>,
    opencode_restart: Option<(Instant, u64, Target)>,
    processes: HashMap<ConnectionId, Process>,
    continuation: continuation::Scheduler,
    quota: QuotaCache,
    refresh: HashMap<QuotaScope, usage::Refresh>,
    checks: HashMap<QuotaScope, (u64, Instant)>,
    settings: Settings,
    russian_system: bool,
    storage: Storage,
    run_id: NativeId,
    icons: icons::Monitor,
    pool: work::Pool,
    closing: Option<Instant>,
    capture_until: Option<Instant>,
    report: ShutdownReport,
}

fn unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Engine {
    fn session_summaries(&self) -> impl Iterator<Item = SessionSummary<'_>> {
        let open = self.sessions.values().map(|session| {
            let status = session.state.status();
            SessionSummary { meta: &session.meta, activity: status.activity_with(session.state.workers()), failure: status.failure, last_outcome: status.last_outcome.as_ref() }
        });
        let parked = self.parked.iter().filter_map(|id| {
            let (meta, resume) = self.saved.get(id)?;
            Some(SessionSummary { meta, activity: syntra_core::session::Activity::Quiet, failure: resume.failure, last_outcome: resume.last_outcome.as_ref() })
        });
        open.chain(parked)
    }

    fn new(mut startup: Startup, ports: Ports, pool: work::Pool, wake: Arc<AtomicBool>) -> Self {
        let mut snapshot = startup.snapshot;
        snapshot.quota.settle(unix_ms(), 0);
        let mut queues = HashMap::new();
        for session in &mut snapshot.sessions {
            if !session.draft.queued.is_empty() {
                let mut queue = queue::Queue::restored(std::mem::take(&mut session.draft.queued));
                queue.hold = session.draft.queued_edit.as_ref().map(|d| d.message.clone());
                queues.insert(session.meta.id, queue);
            }
        }
        let saved = snapshot
            .sessions
            .iter()
            .map(|s| {
                let id = s.meta.id;
                let resume = Resume { failure: snapshot.failures.get(&id).copied(), last_outcome: None, through: s.revision, next_block: s.blocks, workers: s.workers.clone(), streams: startup.streams.remove(&id).unwrap_or_default() };
                (id, (s.meta.clone(), resume))
            })
            .collect();
        let mut engine = Self {
            ports,
            wake,
            now: Instant::now(),
            ms: unix_ms(),
            visible: HashSet::new(),
            parked: HashSet::new(),
            wakeups: false,
            claude_idle_limit: None,
            drafts: HashSet::new(),
            window: false,
            queues,
            sessions: HashMap::new(),
            saved,
            targets: snapshot.targets.clone(),
            facts: startup.facts,
            hosts: HashMap::new(),
            auth: HashMap::new(),
            sides: HashMap::new(),
            reviews: HashMap::new(),
            phone: None,
            opencode_restart: None,
            processes: HashMap::new(),
            continuation: Default::default(),
            quota: snapshot.quota.clone(),
            refresh: HashMap::new(),
            checks: HashMap::new(),
            settings: snapshot.settings.clone(),
            russian_system: startup.russian_system,
            storage: Storage::default(),
            run_id: NativeId::unique(),
            icons: icons::Monitor::new(&snapshot.projects, Instant::now()),
            pool,
            closing: None,
            capture_until: None,
            report: ShutdownReport { left_running: Some(0), ..Default::default() },
        };
        engine.restore_limits();
        snapshot.quota = engine.quota.clone();
        engine.emit(Update::Loaded(Box::new(snapshot)));
        for id in engine.queues.keys().copied().collect::<Vec<_>>() {
            engine.show_queue(id);
        }
        engine
    }

    fn emit(&mut self, update: Update) {
        self.ports.ui.push(update);
        if !self.wake.swap(true, Ordering::AcqRel) {
            self.ports.ui.wake();
        }
    }

    fn local(&self, text: &str) -> String {
        let russian = self.settings.language.russian(self.russian_system);
        syntra_core::phrase::pick(text, russian).into_owned()
    }

    fn failure(&mut self, session: Option<SessionId>, error: impl ToString) {
        syntra_gfx::diagnostics::warn("runtime.failure");
        self.emit(Update::Failure { session, message: error.to_string() });
    }

    fn run(mut self, mut ui: Receiver<Action>, mut host: Receiver<HostEvent>, mut store: Receiver<Ack>, mut closing: Receiver<(Instant, VecDeque<Effect>)>) -> ShutdownReport {
        let mut jobs = self.pool.results.clone();
        let mut power = power::Inhibitor::default();
        let mut stopping = false;
        loop {
            self.clock();
            self.tick();
            power.update(self.keep_awake(), self.settings.language.russian(self.russian_system));
            if metrics::enabled() {
                metrics::observe([ui.len(), host.len(), store.len(), jobs.len()], &self.storage, &self.pool);
            }
            if let Some(deadline) = self.closing {
                if !stopping {
                    ui = crossbeam_channel::never();
                    closing = crossbeam_channel::never();
                    stopping = true;
                }
                if self.storage.done || self.now >= deadline {
                    if !self.report.store_flushed {
                        self.failure(
                            None,
                            self.local(syntra_core::phrase!(
                                "History storage did not confirm the last changes. Check the most recent messages after reopening Syntra.",
                                "Хранилище истории не подтвердило запись последних изменений. После запуска Syntra проверьте последние сообщения."
                            )),
                        );
                    }
                    self.emit(Update::ShutdownComplete { left_running: self.report.left_running });
                    return self.report;
                }
            }
            let timer = self.deadline().map_or_else(crossbeam_channel::never, crossbeam_channel::at);
            crossbeam_channel::select! {
                recv(closing)->msg=>{
                    closing=crossbeam_channel::never();
                    if let Ok((deadline,remaining))=msg{
                        self.clock();
                        for action in ui.try_iter().take(256){
                            if let Action::Effect(effect)=action {self.effect(*effect);}
                        }
                        for effect in remaining{self.effect(effect);}
                        self.shutdown_by(deadline);
                    }
                },
                recv(ui)->msg=>{
                    self.clock();
                    match msg{
                        Ok(Action::Visible(window,sessions,drafts))=>{self.window=window;self.visible=sessions;self.drafts=drafts;}
                        Ok(Action::CancelImage(key))=>self.pool.cancel_image(key),
                        Ok(Action::Effect(effect))=>self.effect(*effect),
                        Ok(Action::Publish(update))=>{
                            if let Update::Targets(targets)=&*update{self.targets.clone_from(targets);}
                            if !matches!(&*update, Update::ProjectIcon {project,..} if !self.icons.restored(*project)) {
                                self.emit(*update);
                            }
                        }
                        Err(_)=>self.shutdown(),
                    }
                },
                recv(store)->msg=>{self.clock();match msg{
                    Ok(ack)=>self.ack(ack),
                    Err(_)=>{store=crossbeam_channel::never();self.store_lost();}
                }},
                recv(jobs)->msg=>{self.clock();match msg{
                    Ok(job)=>self.completed(job),
                    Err(_)=>jobs=crossbeam_channel::never(),
                }},
                recv(host)->msg=>{self.clock();match msg{
                    Ok(event)=>self.host_event(event),
                    Err(_)=>{host=crossbeam_channel::never();self.lost_all();}
                }},
                recv(timer)->_=>{},
            }
        }
    }

    fn clock(&mut self) {
        self.now = Instant::now();
        self.ms = unix_ms();
    }

    fn frame_deadline(&self, id: SessionId, slot: &Session) -> Instant {
        if slot.text_only && !self.visible.contains(&id) && slot.state.status().turn.is_some() {
            slot.next_frame + (BACKGROUND_TEXT_FRAME - FRAME)
        } else {
            slot.next_frame
        }
    }

    fn deadline(&self) -> Option<Instant> {
        if self.capture_until.is_some() {
            return self.capture_until;
        }
        if let Some(end) = self.closing {
            return Some(if self.storage.flushing { end } else { end - FLUSH_RESERVE });
        }
        let frames = self.sessions.iter().filter(|(_, s)| s.state.has_changes()).map(|(&id, s)| self.frame_deadline(id, s));
        frames
            .chain(self.opencode_restart.as_ref().map(|r| r.0))
            .chain(self.phone.as_ref().map(|p| p.next))
            .chain(self.reviews.values().filter_map(|r| r.deadline))
            .chain(self.sides.values().map(|s| s.deadline))
            .chain(self.auth.values().map(|a| a.deadline))
            .chain(self.storage.due)
            .chain(self.lifecycle_deadline())
            .chain(self.idle_deadline())
            .chain(self.quota_deadline())
            .chain(self.continuation_deadline())
            .chain(self.reply_deadline())
            .chain(self.git_deadline())
            .chain(self.icon_deadline())
            .min()
    }

    fn tick(&mut self) {
        if self.opencode_restart.as_ref().is_some_and(|r| r.0 <= self.now) {
            if let Some((_, request, target)) = self.opencode_restart.take() {
                self.opencode_control(request, target, None, syntra_core::opencode::Control::Inspect)
            }
        }
        self.expire_authentication();
        self.expire_sides();
        self.expire_reviews();
        if let Some(end) = self.closing {
            if self.capture_until.is_some_and(|until| self.now >= until || !self.pool.capturing()) {
                self.shutdown_hosts(end);
            }
            if !self.storage.flushing && (self.hosts.is_empty() && !self.pool.capturing() || self.now >= end - FLUSH_RESERVE) {
                if !self.hosts.is_empty() {
                    self.report.left_running = None;
                }
                self.lost_all();
                self.publish(true);
                self.commit();
                self.storage.flushing = true;
                self.write(Write::Flush);
            }
            return;
        }
        self.expire_replies();
        self.tick_lifecycle();
        self.publish(false);
        self.tick_phone();
        if self.storage.due.is_some_and(|due| due <= self.now) {
            self.commit();
        }
        self.idle();
        self.park_hidden();
        self.quotas();
        self.resume_due();
        if self.settings.git_turns {
            self.expire_turn_git();
        }
        self.poll_git();
        self.poll_icons();
    }

    fn shutdown(&mut self) {
        self.shutdown_by(self.now + GRACE);
    }

    fn shutdown_by(&mut self, deadline: Instant) {
        if self.closing.is_some() {
            return;
        }
        self.closing = Some(deadline);
        self.report.truncated = false;
        self.phone = None;
        self.pool.cancel_all();
        let _ = self.ports.host.send(HostCommand::StdoutCredit(true));
        self.publish(true);
        self.commit();
        let until = deadline - FLUSH_RESERVE - DRAIN_RESERVE - Duration::from_secs(1);
        if self.pool.capturing() && !self.hosts.is_empty() && self.now < until {
            self.capture_until = Some(until);
        } else {
            self.shutdown_hosts(deadline);
        }
    }

    fn shutdown_hosts(&mut self, deadline: Instant) {
        self.capture_until = None;
        let generations: Vec<_> = self.hosts.values().map(|h| h.generation).collect();
        for generation in generations {
            if let Err(e) = self.ports.host.send(HostCommand::Shutdown { generation, deadline: deadline - FLUSH_RESERVE - DRAIN_RESERVE }) {
                self.report.left_running = None;
                self.lost(generation, DisconnectReason::TargetLost, e.to_string());
            }
        }
    }

    fn effect(&mut self, effect: Effect) {
        if self.closing.is_some() {
            return;
        }
        match &effect {
            Effect::Submit(Submission { session, .. }) | Effect::Reconnect { session } | Effect::Recover { session, .. } | Effect::Enqueue { session, .. } | Effect::Queue { session, .. } => self.unpark(*session),
            _ => {}
        }
        self.limit_effect(&effect);
        match effect {
            Effect::LimitChoice { session, generation, choice } => self.choose_limit(session, generation, choice),
            Effect::Phone(request) => self.phone(request),
            Effect::ExportChat { .. } => self.job(effect),
            Effect::CancelExport(request) => self.pool.cancel_export(request),
            Effect::CancelUtility(request) => self.cancel_utility(request),
            Effect::SuggestPrompt { session, connection, turn } => self.suggest_prompt(session, connection, turn),
            Effect::SideAsk { session, parent, request, prompt, profile, codex } => self.ask_side(session, parent, request, &prompt, profile, codex),
            Effect::SideCancel { session, request } => self.cancel_side(session, request),
            Effect::Update(syntra_core::update::Request::Restart) => {
                self.publish(true);
                self.commit();
                self.write(Write::Checkpoint);
            }
            Effect::Update(_) => self.failure(None, syntra_core::phrase!("The update service is unavailable. Restart Syntra to check for updates.", "Служба обновлений недоступна. Перезапустите Syntra для проверки обновлений.")),
            Effect::Shutdown => self.shutdown(),
            Effect::BrowseImport { .. } | Effect::ImportOne { .. } | Effect::CompareHistory { .. } | Effect::DiscoverHistory { .. } => self.job(effect),
            Effect::ContinueImport { session, original } => self.continue_import(session, original),
            Effect::CancelImport { request } => {
                self.pool.cancel_import(Some(request));
                self.cancel_opencode_import(Some(request));
            }
            Effect::WatchGit { roots, include_untracked } => self.watch_git(roots, include_untracked),
            Effect::ReadGit { .. } | Effect::ReviewEdit { .. } => self.job(effect),
            Effect::ClearSession { session, connection, turn, revision } => self.clear_session(session, connection, turn, revision),
            Effect::ReleaseHistory(history) => drop(history),
            Effect::OpenSession { ref meta, .. } if self.storage.deleting(meta.id) => {}
            Effect::SaveDraft { session, .. } if self.storage.clearing(session) => self.write(Write::Save(effect)),
            Effect::DeleteSession { session } | Effect::Queue { session, .. } | Effect::EditSession { session, .. } | Effect::SaveDraft { session, .. } | Effect::SavePendingDraft { session, .. } if self.storage.deleting(session) => {}
            Effect::OpenSession { meta, open } => self.open(meta, open),
            Effect::ForkSession(request) => self.fork_session(*request),
            Effect::ReviewSession { parent, connection, request, source, profile, args } => self.separate_review((parent, connection, request), source, profile, args),
            Effect::SandboxClaude { session, connection, enforce } => self.restart_claude(session, connection, Some(enforce)),
            Effect::CancelWakeupWait { session, connection, at_ms } => {
                if let Some(s) = self.sessions.get_mut(&session).filter(|s| s.connection() == Some(connection) && s.state.status().wakeup_ms == Some(at_ms)) {
                    s.wakeup_due = None;
                    s.state.wakeup(None);
                }
            }
            Effect::RestartClaude { session, connection } => self.restart_claude(session, connection, None),
            Effect::Reconnect { session } => self.reconnect(session),
            Effect::Recover { session, restart } => self.recover(session, restart),
            Effect::ReleaseSession { session } => self.release(session),
            Effect::DeleteSession { session } => {
                self.release(session);
                self.write(Write::Save(effect));
            }
            Effect::ConnectTarget { target } => self.connect(target),
            Effect::PrepareChat { session, workspace } => {
                self.emit(Update::ChatRoot { session, workspace, root: projectless_root(workspace) });
            }
            Effect::PrepareCodex { target } => self.prepare_codex(target),
            Effect::ReleasePreparedCodex { target } => self.release_prepared_codex(&target),
            Effect::RefreshSetup { target } => self.setup(target),
            Effect::RecheckProvider { provider, target } => self.recheck_provider(QuotaScope { provider, target, login: None }),
            Effect::Authenticate { request, scope, method, executable } => self.authenticate(request, scope, method, executable),
            Effect::CancelAuthentication { request } => self.cancel_authentication(request),
            Effect::LocalModels { .. } | Effect::InspectAccess { .. } | Effect::ProjectSkills { .. } => self.job(effect),
            Effect::OpenCodeControl { request, target, expected, action } => self.opencode_control(request, target, expected, action),
            Effect::CheckProfile(scope) => self.check_profile(scope),
            Effect::RefreshQuota { login, target, provider, profile, request } => self.check_usage(QuotaScope { login, provider, target }, profile, request),
            Effect::Submit(sub) => self.direct_submit(sub, None),
            Effect::ConfirmedSlash { connection, revision, submission } => self.direct_submit(submission, Some((connection, revision))),
            Effect::Enqueue { session, item, during, settings } => self.enqueue(session, item, during, &settings),
            Effect::Queue { session, action: QueueAction::Continue | QueueAction::Steer(..) | QueueAction::Now(..), settings, .. } if self.sessions.get(&session).is_some_and(|s| routing::settings_changed(&s.meta.settings, &settings)) => {
                self.failure(Some(session), routing::SETTINGS_CHANGED);
            }
            Effect::Queue { session, message, action, .. } => self.queue_action(session, message, action),
            Effect::EditSession { session, edit: SessionEdit::Queue(_) } => {
                self.failure(Some(session), syntra_core::phrase!("The message queue cannot be changed here. Open the chat and use its queue controls.", "Очередь сообщений нельзя изменить здесь. Откройте очередь в самом чате."))
            }
            Effect::Agent(cmd) => self.command(cmd),
            Effect::Maintain { .. } | Effect::DownloadNpm { .. } | Effect::Utility { .. } | Effect::CheckAttachments { .. } | Effect::FileSuggestions { .. } | Effect::ListFonts(_) => self.job(effect),
            Effect::CancelNpmDownload(request) => self.pool.cancel_download(request),
            Effect::StopDeliveryWait { session, connection, message } => {
                let Some(s) = self.sessions.get_mut(&session) else { return };
                if s.connection() != Some(connection) || s.meta.provider != ProviderKind::Claude {
                    return;
                }
                if s.answering(&message) {
                    let Some(turn) = s.state.status().turn.as_ref().filter(|t| !t.interrupting).map(|t| t.id.clone()) else { return };
                    self.command(CommandEnvelope { session, connection, command: AgentCommand::Interrupt { turn } });
                    return;
                }
                if s.waiting.as_ref() != Some(&message) || !s.state.transcript().is_sent_prompt(&message) {
                    return;
                }
                s.remember_stop(connection, message.clone());
                let running = s.state.status().turn.is_some();
                self.pause_queue(session, QueuePause::Stop);
                if running {
                    return;
                }
                for _ in 0..5 {
                    if self.sessions.get(&session).is_none_or(|s| s.connection() != Some(connection) || s.waiting.as_ref() != Some(&message)) {
                        return;
                    }
                    let Some(deadline) = self.processes.get(&connection).and_then(|p| p.adapter.response_deadline()) else { return };
                    self.call(connection, |a, out| a.expire_response(deadline, out));
                }
            }
            Effect::EndUnconfirmed { session, connection, turn } => self.end_unconfirmed(session, connection, turn),
            Effect::RefreshContext { session, connection } => self.refresh_context(session, connection, true),
            Effect::CancelGallery { key, close } => {
                self.pool.cancel_gallery(key, close);
                self.storage.cancel_gallery(close);
            }
            Effect::EmbeddedImage { .. } | Effect::StoredImage { .. } => self.job(effect),
            Effect::GalleryIndex { session, .. }
            | Effect::LocateImage { session, .. }
            | Effect::GalleryPage { session, .. }
            | Effect::LoadTurnUsage { session, .. }
            | Effect::LoadTurnGit { session, .. }
            | Effect::InspectTurn { session, .. }
            | Effect::LoadIndex { session, .. }
            | Effect::LoadBlocks { session, .. }
            | Effect::LoadLeaf { session, .. }
            | Effect::CopyRange { session, .. }
            | Effect::FindInSession { session, .. } => self.after_commit(session, effect),
            Effect::Statistics { .. }
            | Effect::SearchHistory { .. }
            | Effect::DecodeImage { .. }
            | Effect::CheckImage { .. }
            | Effect::ResolveLink { .. }
            | Effect::OpenResource { .. }
            | Effect::OpenUrl { .. }
            | Effect::RestoreIcons(_)
            | Effect::SetProjectIcon { .. }
            | Effect::RefreshIcon(_)
            | Effect::DiscoverIcons { .. }
            | Effect::ChooseIcon { .. }
            | Effect::StorePastedImage { .. }
            | Effect::AttachFiles { .. } => self.job(effect),
            Effect::AddWorkspace { project, target, path } => match work::picked(&self.targets, target, &path) {
                Ok(root) => self.write(Write::Save(Effect::AddWorkspace { project, target: root.target, path: root.path.to_string() })),
                Err(e) => self.failure(None, e.context(syntra_core::phrase!("Could not add the project folder.", "Не удалось добавить папку проекта."))),
            },
            Effect::SaveSettings(ref settings) => {
                let disabled = self.settings.enabled_providers().any(|p| !settings.enabled(p));
                self.settings = settings.as_ref().clone();
                if disabled || !settings.discover_cli_history {
                    self.pool.forget_discovery();
                }
                self.reconcile_limits();
                if disabled {
                    self.disable_usage();
                    self.pool.cancel_import(None);
                    self.stop_disabled();
                }
                if !self.settings.git_turns {
                    self.expire_turn_git();
                }
                self.write(Write::Save(effect));
            }
            Effect::SaveView { session, at_revision, view } => self.save_view(session, at_revision, view),
            Effect::EditSession { session, ref edit } => {
                if matches!(edit, SessionEdit::Archived(true)) {
                    self.pause_queue(session, QueuePause::Archive);
                } else if matches!(edit, SessionEdit::Settings(_)) {
                    self.pause_queue(session, QueuePause::Settings);
                }
                if let Some(meta) = self.sessions.get_mut(&session).map(|s| &mut s.meta).or_else(|| self.saved.get_mut(&session).map(|(m, _)| m)) {
                    match edit {
                        SessionEdit::Title(title) => {
                            meta.title.clone_from(title);
                            meta.titled_by_user = true;
                        }
                        SessionEdit::SuggestedTitle(title) if !meta.titled_by_user => meta.title.clone_from(title),
                        SessionEdit::SuggestedTitle(_) | SessionEdit::Queue(_) => {}
                        SessionEdit::Archived(archived) => meta.archived = *archived,
                        SessionEdit::Pinned(pinned) => meta.pinned = *pinned,
                        SessionEdit::Settings(_) => {}
                    }
                }
                self.write(Write::Save(effect));
            }
            _ => self.write(Write::Save(effect)),
        }
    }
}
