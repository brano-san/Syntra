#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
mod queue;
mod lifecycle;
mod claude_slash;
mod login;
mod owner;
mod profiles;
mod usage;
mod limits;
mod preparation;
mod side;
mod providers;
mod fork;
mod review;
mod export;
mod history;
mod git;
mod zcode;
use syntra_core::ids::{ApprovalId, WorkspaceId};
use syntra_core::transcript::{Body, Delivery, Block};
use syntra_core::command::{Answers, ProviderSettings};
use syntra_providers::{LaunchPlan, Sharing};
use syntra_host::proto::{Cleanup, Reply, Request};
use syntra_ui::effect::{DecodedImage, OpenAction};
use syntra_ui::model::{Language, TextPosition};
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct Log {
    host: Mutex<Vec<HostCommand>>,
    store: Mutex<Vec<(u64, Write)>>,
    ui: Mutex<Vec<Update>>,
    commands: Mutex<Vec<(SessionId, AgentCommand)>>,
    wakes: AtomicUsize,
    refresh: AtomicUsize,
    refresh_connections: Mutex<Vec<ConnectionId>>,
    turn_probes: Mutex<Vec<(SessionId, NativeId)>>,
    hold_refresh: AtomicBool,
    limit_account: AtomicUsize,
    pages: AtomicUsize,
    reads: AtomicUsize,
    utility: Mutex<Option<(Sender<()>, Receiver<()>)>>,
    git: AtomicUsize,
    git_reads: Mutex<Option<git::GitReads>>,
    history_file: Mutex<Option<Result<Vec<u8>>>>,
    history_reads: AtomicUsize,
    history_bytes: AtomicUsize,
    history_modified: AtomicUsize,
    history_worker: AtomicBool,
    history_blocks: Mutex<Vec<Arc<Block>>>,
    history_growing: AtomicBool,
    session_file: Mutex<Option<String>>,
    session_copies: AtomicUsize,
    session_modified: AtomicUsize,
}

impl HostPort for Arc<Log> {
    fn send(&mut self, cmd: HostCommand) -> Result<()> {
        self.host.lock().unwrap().push(cmd);
        Ok(())
    }
}

impl StorePort for Arc<Log> {
    fn send(&mut self, ticket: u64, write: Write) -> Result<()> {
        self.store.lock().unwrap().push((ticket, write));
        Ok(())
    }
}

impl UiSink for Arc<Log> {
    fn push(&mut self, update: Update) {
        self.ui.lock().unwrap().push(update);
    }
    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::Relaxed);
    }
}

impl WorkPort for Log {
    fn request(&self, target: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        if matches!(target, Target::Wsl(wsl) if wsl.registration.as_ref() == "fixture-history") {
            if matches!(request, Request::Read { .. }) {
                self.history_worker.store(thread::current().name() == Some("cli-history"), Ordering::Relaxed);
                self.history_reads.fetch_add(1, Ordering::Relaxed);
            }
            let mut reply = history::reply(request, self.history_file.lock().unwrap().as_ref(), self.history_growing.load(Ordering::Relaxed))?;
            if let Reply::Bytes { bytes, .. } = &reply {
                self.history_bytes.fetch_add(bytes.0.len(), Ordering::Relaxed);
            }
            if let Reply::Stat(stat) = &mut reply {
                stat.modified_ms = self.history_modified.load(Ordering::Relaxed) as i64;
            }
            return Ok(reply);
        }
        if let Some(text) = self.session_file.lock().unwrap().as_ref().filter(|_| matches!(&request, Request::List { .. }) || matches!(&request, Request::Stat { path, .. } | Request::Read { path, .. } if path.contains("/projects") || path.contains("/sessions/"))) {
            return Ok(limits::session_file(request, text.as_bytes(), self.session_copies.load(Ordering::Acquire), self.session_modified.load(Ordering::Acquire) as i64));
        }
        match request {
            Request::LocalModels { task: syntra_core::opencode::Task::Load(name, _), .. } if name == "timeout:latest" => Err(Error::Cancelled),
            Request::ReadGit { query, .. } => {
                let reads = self.git_reads.lock().unwrap().clone().ok_or(Error::Unsupported)?;
                reads.read(query)
            }
            Request::Utility { .. } => {
                let (started, release) = self.utility.lock().unwrap().clone().ok_or(Error::Unsupported)?;
                started.send(()).map_err(|_| Error::Closed)?;
                release.recv_timeout(Duration::from_secs(10)).map_err(|_| Error::Closed)?;
                Ok(Reply::Text { text: "done".into(), truncated: false })
            }
            Request::GitChanges { paths, .. } if target.is_local() => {
                self.git.fetch_add(1, Ordering::Relaxed);
                if paths.len() == 1 && paths[0].1.is_none() {
                    let stats = syntra_core::git::GitStats { worktree: paths[0].0.clone(), baseline: Some("a".repeat(40)), ..Default::default() };
                    Ok(Reply::GitChanges { index: 0, revision: 1, stats: Some(stats) })
                } else {
                    Ok(Reply::GitIdle)
                }
            }
            Request::Stat { path, .. } if path == "alias.png" => Ok(Reply::Stat(syntra_host::proto::FileStat { path: "C:/Work/flower.png".into(), directory: false, size: 12, modified_ms: 0 })),
            Request::Stat { path, base: None } => Ok(Reply::Stat(syntra_host::proto::FileStat { path: if path == "C:/Linked" { "C:/Work".into() } else { path }, directory: true, size: 0, modified_ms: 0 })),
            Request::Read { path, .. } if path == "C:/Work/flower.png" => {
                self.reads.fetch_add(1, Ordering::Relaxed);
                Err(Error::Unsupported)
            }
            Request::ReadImage { root, path, .. } if root == "C:/Work" && path == "alias.png" => {
                self.reads.fetch_add(1, Ordering::Relaxed);
                Err(Error::Unsupported)
            }
            Request::ReadImage { root, path, live: None, offset: 0, expected: None, .. } if !target.is_local() && path == "/icon.gif" && root == path => {
                Ok(Reply::ImageBytes { bytes: syntra_host::proto::Payload(GIF.to_vec()), stamp: syntra_host::proto::ImageStamp { id: [1, 2], size: GIF.len() as u64, modified_ns: 1 } })
            }
            _ => Err(Error::Unsupported),
        }
    }
    fn upload(&self, _: &TargetPath, _: &str, _: Vec<u8>, _: &Cancellation) -> Result<TargetPath> {
        Err(Error::Unsupported)
    }
    fn read(&self, effect: Effect, _: &Cancellation) -> Result<Update> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        match effect {
            Effect::LoadIndex { session, stream } => Ok(Update::Index { session, stream, through: 1, metas: Vec::new() }),
            Effect::LoadBlocks { session, stream, blocks } => {
                let history = self.history_blocks.lock().unwrap();
                if history.is_empty() {
                    return Err(Error::Busy);
                }
                let page = history.iter().filter(|b| blocks.contains(&b.id.0)).cloned().collect();
                Ok(Update::Blocks { session, stream, requested: blocks, blocks: page })
            }
            _ => Err(Error::Unsupported),
        }
    }
    fn page(&self, _: SessionId, _: &Scope, range: Range<u32>, _: &Cancellation) -> Result<Vec<Arc<Block>>> {
        self.pages.fetch_add(1, Ordering::Relaxed);
        let history = self.history_blocks.lock().unwrap();
        if !history.is_empty() {
            return Ok(history.iter().filter(|b| range.contains(&b.id.0)).cloned().collect());
        }
        Ok(vec![Arc::new(Block { id: syntra_core::transcript::BlockId(range.start), revision: 0, at_ms: 0, body: Body::Boundary { compacted: false, automatic: false } })])
    }
    fn copy_text(&self) -> CopyText {
        |blocks, _, _, out, russian, root, _| {
            for b in blocks {
                out.push_str(&format!("{root}/{}/{}\n", if russian { "ru" } else { "en" }, b.id.0));
            }
        }
    }
    fn resource(&self, _: TargetPath, _: OpenAction, _: Option<u32>, _: Option<DecodedImage>, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn open_url(&self, _: &str, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
}

struct Fake {
    log: Arc<Log>,
    login: Option<u64>,
    id: ConnectionId,
    provider: ProviderKind,
    prompt_suggestions: bool,
}

impl AdapterFactory for Arc<Log> {
    fn create(&self, id: ConnectionId, scope: &QuotaScope, _: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>> {
        Ok(Box::new(Fake { log: self.clone(), login: scope.login, id, provider: scope.provider, prompt_suggestions: false }))
    }
}

impl Adapter for Fake {
    fn set_prompt_suggestions(&mut self, enabled: bool) {
        self.prompt_suggestions = enabled;
    }
    fn prompt_suggestions_enabled(&self) -> bool {
        self.prompt_suggestions
    }
    fn history() -> syntra_providers::history::Capability {
        syntra_providers::history::Capability::Unsupported { reason: "In-memory test adapter" }
    }
    fn provider(&self) -> ProviderKind {
        self.provider
    }
    fn sharing(&self) -> Sharing {
        if self.provider == ProviderKind::Codex {
            Sharing::PerTarget
        } else {
            Sharing::PerSession
        }
    }
    fn connection(&self) -> ConnectionId {
        self.id
    }
    fn launch(&self) -> LaunchPlan {
        LaunchPlan { program: "fake".into(), args: vec![], env: vec![], cwd: "/".into() }
    }
    fn continuation_account(&self) -> Option<u64> {
        self.account_tag().map(|tag| self.login.unwrap_or(tag))
    }
    fn account_tag(&self) -> Option<u64> {
        let n = self.log.limit_account.load(Ordering::Acquire);
        (n > 0).then_some(n as u64)
    }
    fn started(&mut self, _: i64, _: &mut Outbox) {}
    fn attach(&mut self, id: SessionId, spec: SessionSpec, out: &mut Outbox) {
        let external_id = match spec.open {
            Open::Resume(key) => key,
            Open::New { wanted } if self.provider == ProviderKind::Claude => wanted,
            _ => format!("thread-{}", id.0).into(),
        };
        out.emit(
            id,
            Scope::Foreground,
            AgentEvent::Ready(SessionReady {
                external_id,
                settings: spec.settings,
                cwd: "/".into(),
                executable: None,
                provider_version: None,
                capabilities: Capabilities { steer: true, interrupt: true, fork: true, resume: self.account_tag().is_some(), ..Default::default() },
            }),
        );
    }
    fn detach(&mut self, _: SessionId, _: &mut Outbox) {}
    fn command(&mut self, _: i64, id: SessionId, cmd: AgentCommand, out: &mut Outbox) {
        self.log.commands.lock().unwrap().push((id, cmd.clone()));
        match cmd {
            AgentCommand::Send { message, .. } => out.write_message(id, message, None, b"send".to_vec()),
            AgentCommand::Steer { message, turn, .. } => out.write_message(id, message, Some(turn), b"steer".to_vec()),
            AgentCommand::Interrupt { turn } => out.write_urgent(id, Some(turn), b"stop".to_vec()),
            _ => {}
        }
    }
    fn probe_turn(&mut self, session: SessionId, turn: &NativeId, _: &mut Outbox) {
        self.log.turn_probes.lock().unwrap().push((session, turn.clone()));
    }
    fn refresh_account(&mut self, now: i64, out: &mut Outbox) {
        self.log.refresh_connections.lock().unwrap().push(self.id);
        self.log.refresh.fetch_add(1, Ordering::Relaxed);
        if self.log.hold_refresh.load(Ordering::Acquire) {
            return;
        }
        out.account.push(AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: Vec::new(), coverage: QuotaCoverage::Full { asked_ms: now }, blocked: None }));
    }
    fn line(&mut self, _: i64, _: &[u8], _: &mut Outbox) {}
    fn exited(&mut self, _: Option<i32>, _: &str, _: &mut Outbox) {}
    fn is_idle(&self) -> bool {
        true
    }
}

fn ports(log: &Arc<Log>) -> Ports {
    Ports { host: Box::new(log.clone()), store: Box::new(log.clone()), ui: Box::new(log.clone()), adapters: Box::new(log.clone()), work: log.clone() }
}

fn engine() -> (Engine, Arc<Log>) {
    let log = Arc::new(Log::default());
    let pool = work::Pool::new(log.clone()).unwrap();
    (Engine::new(Startup::default(), ports(&log), pool, Arc::default()), log)
}

fn meta(id: SessionId, provider: ProviderKind) -> SessionMeta {
    SessionMeta {
        history: Default::default(),
        id,
        provider,
        root: TargetPath { target: Target::Local, path: "/".into() },
        project: ProjectId(1),
        workspace: WorkspaceId(1),
        facts: None,
        external_id: None,
        title: "".into(),
        titled_by_user: false,
        settings: ProviderSettings::default(),
        pinned: false,
        archived: false,
        created_ms: 0,
        active_ms: 0,
    }
}

fn open(e: &mut Engine, id: SessionId, provider: ProviderKind) {
    e.effect(Effect::OpenSession { meta: meta(id, provider), open: Open::New { wanted: format!("wanted-{}", id.0).into() } });
}

fn submit(id: SessionId) -> Submission {
    Submission { answers: None, session: id, message: "msg".into(), draft_revision: 5, text: "hello".into(), attachments: Vec::new(), settings: Default::default(), steer: None }
}

fn facts() -> TargetFacts {
    TargetFacts { os: "linux".into(), user: "user".into(), uid: Some(1), home: "/home".into(), distro: None, registration: None, helper_version: "1".into() }
}

fn ack(e: &mut Engine, ticket: u64) {
    e.ack(Ack { ticket, result: Ok(Vec::new()) });
    limits::renew(e);
}

impl Log {
    fn ticket(&self, which: impl Fn(&Write) -> bool) -> u64 {
        self.store.lock().unwrap().iter().rev().find(|(_, w)| which(w)).unwrap().0
    }

    fn lines(&self) -> Vec<(ConnectionId, Vec<u8>)> {
        self.host
            .lock()
            .unwrap()
            .iter()
            .filter_map(|cmd| match cmd {
                HostCommand::Write { connection, bytes, .. } => Some((*connection, bytes.clone())),
                _ => None,
            })
            .collect()
    }

    fn requests(&self) -> Vec<serde_json::Value> {
        let writes = self.lines();
        writes.iter().flat_map(|(_, data)| data.split_inclusive(|b| *b == b'\n')).map(|line| serde_json::from_slice(line).unwrap()).collect()
    }
}

const A: SessionId = SessionId(1);
const B: SessionId = SessionId(2);

fn ready(e: &mut Engine) {
    let generation = e.hosts[&Target::Local].generation;
    e.host_event(HostEvent::Ready { generation, facts: facts() });
}

fn start(e: &mut Engine, log: &Log, id: SessionId, provider: ProviderKind) -> ConnectionId {
    if !e.settings.enabled(provider) {
        e.settings.toggle_provider(provider);
    }
    let first = e.hosts.is_empty();
    open(e, id, provider);
    e.effect(Effect::Reconnect { session: id });
    let connection = e.sessions[&id].connection().unwrap();
    if first {
        ready(e);
    }
    let bind = || log.ticket(|w| matches!(w,Write::BindExternal{session,..} if *session==id));
    if provider == ProviderKind::Claude {
        ack(e, bind());
    }
    if e.processes[&connection].executable.is_none() {
        e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    }
    if provider == ProviderKind::Antigravity {
        e.agy_identity(connection, Ok(Some(17)));
    }
    if matches!(provider, ProviderKind::Codex | ProviderKind::ZCode) {
        ack(e, bind());
    }
    connection
}

#[test]
fn adapter_process_exit_during_syntra_shutdown_is_not_a_terminal_failure() {
    for provider in ProviderKind::ALL {
        for closing in [false, true] {
            let (mut e, log) = engine();
            start(&mut e, &log, A, provider);
            if closing {
                e.shutdown();
            }
            event(&mut e, A, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: "CLI exited".into(), resumable: true });
            let status = e.sessions[&A].state.status();
            assert_eq!(status.failure.is_none(), closing);
            assert_eq!(status.link == Link::Idle, closing);
        }
    }
}

fn exit(e: &mut Engine, connection: ConnectionId) {
    e.host_event(HostEvent::Exited { connection, code: Some(1), signal: None, stderr_tail: "failure".into(), truncated: false, cleanup: Cleanup::Complete });
}

fn event(e: &mut Engine, id: SessionId, event: AgentEvent) {
    let mut out = Outbox::default();
    out.emit(id, Scope::Foreground, event);
    e.route(e.sessions[&id].connection().unwrap(), out);
}

fn advance(e: &mut Engine, ms: u64) {
    e.now += Duration::from_millis(ms);
    e.ms += ms as i64;
    e.tick();
    limits::renew(e);
}

fn sent(e: &Engine, id: SessionId) -> Delivery {
    e.sessions[&id].state.transcript().live().find_map(|b| if let Body::User { delivery, .. } = b.body { Some(delivery) } else { None }).unwrap()
}

#[test]
fn sending_recommended_effort_does_not_pin_the_recommendation_or_override_permissions() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Codex);
    for settings in [ProviderSettings { fast: true, ..Default::default() }, ProviderSettings { permissions: syntra_core::command::PermissionMode::Full, ..Default::default() }] {
        e.effect(Effect::Submit(Submission { settings, ..submit(A) }));
        assert!(log.host.lock().unwrap().is_empty());
    }
    let recommended = ProviderSettings { model: Some("reported".into()), effort: Some("high".into()), ..Default::default() };
    e.effect(Effect::Submit(Submission { settings: recommended.clone(), ..submit(A) }));
    let s = &e.sessions[&A];
    assert_eq!(s.meta.settings, ProviderSettings::default());
    assert_eq!(s.pending.as_ref().unwrap().submission.settings, recommended);
}

#[test]
fn codex_resolves_automatic_effort_after_opening_the_actual_model() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let preview = ProviderSettings { effort: Some("high".into()), ..Default::default() };
    e.effect(Effect::Submit(Submission { settings: preview, ..submit(A) }));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert!(matches!(&log.commands.lock().unwrap()[0].1, AgentCommand::Send { settings, .. } if settings.effort.is_none()));
}

#[test]
fn durable_submit_and_external_binding_gate_both_orders() {
    for submit_first in [true, false] {
        let (mut e, log) = engine();
        open(&mut e, A, ProviderKind::Codex);
        assert!(log.host.lock().unwrap().is_empty());
        e.effect(Effect::Submit(submit(A)));
        let connection = e.sessions[&A].connection().unwrap();
        ready(&mut e);
        e.host_event(HostEvent::Spawned { connection, executable: "exe".into() });
        let submit = log.ticket(|w| matches!(w, Write::Submit { draft_revision: 5, .. }));
        let bind = log.ticket(|w| matches!(w,Write::BindExternal{external,..} if external.as_str()=="thread-1"));
        let (first, second) = if submit_first { (submit, bind) } else { (bind, submit) };
        ack(&mut e, first);
        assert!(log.lines().is_empty());
        ack(&mut e, second);
        ack(&mut e, second);
        assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
        assert_eq!(sent(&e, A), Delivery::Queued);
        e.host_event(HostEvent::Written { connection, tag: Some("msg".into()) });
        assert_eq!(sent(&e, A), Delivery::Sent);
        let store = log.store.lock().unwrap();
        let Write::Submit { batch, .. } = &store.iter().find(|(t, _)| *t == submit).unwrap().1 else { panic!() };
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::Session(b) if Arc::ptr_eq(&b.changes,&batch.changes))));
    }
}

#[test]
fn claude_binds_before_spawn_and_never_resends() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Claude);
    e.effect(Effect::Submit(submit(A)));
    ready(&mut e);
    assert!(!log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Spawn { .. })));
    ack(&mut e, log.ticket(|w| matches!(w,Write::BindExternal{external,..} if external.as_str()=="wanted-1")));
    let conn = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: conn, executable: "exe".into() });
    exit(&mut e, conn);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.effect(Effect::Reconnect { session: A });
    let next = e.sessions[&A].connection().unwrap();
    assert_ne!(conn, next);
    e.host_event(HostEvent::Spawned { connection: next, executable: "exe".into() });
    assert_eq!(sent(&e, A), Delivery::Rejected);
    assert!(log.lines().is_empty());
}

#[test]
fn stalled_claude_is_independent_and_crashes_are_scoped() {
    let (mut e, log) = engine();
    e.settings.language = Language::English;
    let a = start(&mut e, &log, A, ProviderKind::Claude);
    let b = start(&mut e, &log, B, ProviderKind::Claude);
    for id in [A, B] {
        e.effect(Effect::Submit(submit(id)));
        ack(&mut e, log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id)));
    }
    assert_eq!(log.lines().len(), 2);
    e.written(b, Some("msg".into()));
    assert_eq!(sent(&e, B), Delivery::Sent);
    exit(&mut e, a);
    assert!(matches!(&e.sessions[&A].state.status().link,Link::Lost{reason: DisconnectReason::ProcessExited, detail,..} if detail.contains("exited with code 1") && !detail.contains("failure")));
    assert_eq!(e.sessions[&B].connection(), Some(b));
}

#[test]
fn codex_exit_disconnects_all_members() {
    let (mut e, log) = engine();
    let a = start(&mut e, &log, A, ProviderKind::Codex);
    assert_eq!(a, start(&mut e, &log, B, ProviderKind::Codex));
    exit(&mut e, a);
    assert!(e.sessions.values().all(|s| matches!(s.state.status().link, Link::Lost { reason: DisconnectReason::ProcessExited, .. })));
}

#[test]
fn duplicate_resume_refused() {
    let (mut e, log) = engine();
    for id in [A, B] {
        e.open(meta(id, ProviderKind::Codex), Open::Resume("thread".into()));
    }
    assert_eq!(e.sessions.len(), 1);
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::Failure { session: Some(B), .. })));
}

fn question(connection: ConnectionId) -> ApprovalRequest {
    ApprovalRequest { id: ApprovalId { connection, serial: 1 }, operation: None, blocking: true, subject: ApprovalSubject::Questions(Vec::new()), reason: None, options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }] }
}

#[test]
fn old_unknown_and_answered_approval_never_reach_adapter() {
    let (mut e, log) = engine();
    let old = start(&mut e, &log, A, ProviderKind::Claude);
    event(&mut e, A, AgentEvent::ApprovalRequested(question(old)));
    exit(&mut e, old);
    e.reconnect(A);
    let new = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: new, executable: "cli".into() });
    let answer = |connection, id| CommandEnvelope { connection, session: A, command: AgentCommand::ResolveApproval { id, option: "allow".into(), answers: Answers::default(), note: None } };
    event(&mut e, A, AgentEvent::ApprovalRequested(question(new)));
    e.command(answer(old, question(old).id));
    e.command(answer(new, question(old).id));
    e.command(answer(new, ApprovalId { connection: new, serial: 4 }));
    assert!(log.commands.lock().unwrap().is_empty());
    e.command(answer(new, question(new).id));
    e.command(answer(new, question(new).id));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
    event(&mut e, A, AgentEvent::ApprovalReplyFailed { id: question(new).id, retryable: true });
    e.command(answer(new, question(new).id));
    assert_eq!(log.commands.lock().unwrap().len(), 2);
}

#[test]
fn stale_interrupt_rechecked_between_whole_lines() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Unknown });
    let mut out = Outbox::default();
    out.write(Some(A), b"first".to_vec());
    out.write(Some(A), b"second".to_vec());
    e.route(connection, out);
    let stop = CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "old".into() } };
    e.command(stop.clone());
    event(&mut e, A, AgentEvent::TurnEnded { turn: "old".into(), outcome: TurnOutcome::Completed });
    event(&mut e, A, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown });
    e.command(stop);
    assert_eq!(log.commands.lock().unwrap().len(), 1);
    let mut out = Outbox::default();
    out.write_urgent(A, None, b"urgent".to_vec());
    e.route(connection, out);
    assert_eq!(log.lines().len(), 1);
    e.written(connection, None);
    e.written(connection, None);
    assert_eq!(log.lines(), vec![(connection, b"first".to_vec()), (connection, b"urgent".to_vec()), (connection, b"second".to_vec())]);
    assert_eq!(e.sessions[&A].state.transcript().live().filter(|b| matches!(b.body, Body::Notice { .. })).count(), 2);
}

#[test]
fn steering_waits_for_draft_commit() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "t".into(), origin: TurnOrigin::Unknown });
    let mut sub = submit(A);
    sub.steer = Some((conn, "t".into()));
    e.submit(sub);
    assert!(log.lines().is_empty());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines()[0].1, b"steer");
}

#[test]
fn idle_deadline_only_when_needed_and_wakes_coalesce() {
    let (mut e, log) = engine();
    assert!(e.deadline().is_none());
    start(&mut e, &log, A, ProviderKind::Codex);
    e.tick();
    advance(&mut e, 250);
    assert_eq!(log.wakes.load(Ordering::Relaxed), 1);
    assert!(e.deadline().is_none());
    assert_eq!(log.refresh.load(Ordering::Relaxed), 1);
    e.effect(Effect::RefreshQuota { login: None, provider: ProviderKind::Codex, target: Target::Local, profile: e.quota.profile(&e.sessions[&A].scope()), request: 42 });
    assert_eq!(log.refresh.load(Ordering::Relaxed), 2);
    assert!(e.checks.is_empty());
    e.window = true;
    advance(&mut e, 930000);
    assert_eq!(log.refresh.load(Ordering::Relaxed), 3);
    e.window = false;
    assert!(e.deadline().is_none());
    let conn = start(&mut e, &log, B, ProviderKind::Claude);
    e.tick();
    advance(&mut e, 599999);
    assert!(e.processes.contains_key(&conn));
    advance(&mut e, 1);
    assert!(!e.processes.contains_key(&conn));
}

#[test]
fn failed_transcript_reads_report_the_original_stream_and_range() {
    use syntra_core::transcript::BlockId;
    use syntra_ui::model::Leaf;
    let (mut e, log) = engine();
    let stream = Scope::Worker("child".into());
    let load = || Effect::LoadBlocks { session: A, stream: stream.clone(), blocks: 40..41 };
    e.effect(load());
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::BlocksFailed { session: A, stream: s, requested } if *s == stream && requested == &(40..41))));
    log.history_blocks.lock().unwrap().push(Arc::new(Block { id: BlockId(40), revision: 1, at_ms: 0, body: Body::Boundary { compacted: false, automatic: false } }));
    e.effect(load());
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::Blocks { session: A, stream: s, blocks, .. }) if *s == stream && blocks[0].id == BlockId(40)));
    e.effect(Effect::LoadLeaf { session: B, stream: Scope::Foreground, block: BlockId(3), leaf: Leaf::Text, from: 65536, limit: 65536 });
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::LeafFailed { session: B, stream: Scope::Foreground, block: BlockId(3), leaf: Leaf::Text, from: 65536 })));
}

#[test]
fn visible_sessions_first_and_reads_wait_for_commit() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.visible.insert(B);
    e.tick();
    event(&mut e, A, AgentEvent::TextDelta { key: "delta".into(), text: "x".into() });
    advance(&mut e, 7);
    let batches = || {
        log.ui
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                Update::Session(b) => Some(b.session),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(batches(), [B, A]);
    advance(&mut e, 1);
    assert_eq!(batches(), [B, A, A]);
    e.effect(Effect::LoadIndex { session: A, stream: Scope::Foreground });
    assert_eq!(log.reads.load(Ordering::Relaxed), 0);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Commit(_))));
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::Index { .. })));
}

#[test]
fn git_watches_coalesce_cancel_and_never_start_offline_wsl() {
    let (mut e, log) = engine();
    let local = TargetPath { target: Target::Local, path: "/test".into() };
    let remote = TargetPath { target: Target::wsl("r", "offline", "user"), path: "/test".into() };
    let effect = Effect::WatchGit { roots: vec![local.clone(), local.clone(), remote], include_untracked: true };
    e.effect(effect.clone());
    advance(&mut e, 100);
    e.effect(effect.clone());
    assert_eq!(log.git.load(Ordering::Relaxed), 0);
    advance(&mut e, 50);
    let result = e.pool.results.recv_timeout(GRACE).unwrap();
    e.effect(Effect::WatchGit { roots: vec![], include_untracked: true });
    e.completed(result);
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Git { .. })));
    e.effect(effect);
    advance(&mut e, 150);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::Git { root, stats:Some(_) }) if *root == local));
    advance(&mut e, 20);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(log.git.load(Ordering::Relaxed), 3);
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Git { .. })).count(), 1);
    e.effect(Effect::WatchGit { roots: vec![], include_untracked: false });
    advance(&mut e, 150);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(e.git_deadline(), None);
    assert!(log.host.lock().unwrap().is_empty());
}

#[test]
fn update_checkpoint_is_ordered_after_saved_work_and_does_not_close_the_store() {
    let (mut e, log) = engine();
    e.effect(Effect::SaveSettings(Box::new(e.settings.clone())));
    e.effect(Effect::Update(syntra_core::update::Request::Restart));
    let settings = log.ticket(|w| matches!(w, Write::Save(Effect::SaveSettings(_))));
    let checkpoint = log.ticket(|w| matches!(w, Write::Checkpoint));
    assert!(settings < checkpoint);
    ack(&mut e, settings);
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::RestartChecked(_))));
    ack(&mut e, checkpoint);
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::RestartChecked(Ok(())))));
    assert!(!e.storage.done && e.closing.is_none());
}

#[test]
fn update_checkpoint_defers_commands_and_rejects_unsaved_work() {
    for busy in [true, false] {
        let (mut e, log) = engine();
        if busy {
            start(&mut e, &log, A, ProviderKind::Claude);
            e.effect(Effect::Submit(submit(A)));
        } else {
            e.effect(Effect::SaveLayout(Default::default()));
            let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::SaveLayout(_))));
            e.ack(Ack { ticket, result: Err(Error::Closed) });
        }
        e.effect(Effect::Update(syntra_core::update::Request::Restart));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Checkpoint)));
        let failure = if busy { syntra_core::update::Failure::Busy } else { syntra_core::update::Failure::Save };
        assert!(matches!(log.ui.lock().unwrap().last(),Some(Update::RestartChecked(Err(found))) if *found==failure));
        assert!(!e.storage.done && e.closing.is_none());
    }
}

#[test]
fn saturated_capture_queue_keeps_embedded_bytes_for_the_block_writer() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let mut retained = 0;
    for i in 0..48 {
        let payload = ImageSource::Encoded { media_type: "image/gif".into(), bytes: GIF.to_vec().into() };
        let mut event = AgentEvent::ImageViewed { key: format!("image/{i}").into(), image: payload.clone(), alt: String::new(), operation: None };
        e.capture_image(A, &mut event);
        if let AgentEvent::ImageViewed { image: ImageSource::Encoded { bytes, .. }, .. } = event {
            assert_eq!(bytes.as_ref(), GIF);
            retained += 1;
        }
    }
    assert!(retained > 0 && retained < 48);
    while e.pool.capturing() {
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    }
}

#[test]
fn shutdown_keeps_image_reads_connected_but_reserves_time_to_stop_hosts() {
    for finish in [false, true] {
        let (mut e, log) = engine();
        start(&mut e, &log, A, ProviderKind::Codex);
        let mut event = AgentEvent::ImageViewed { key: "image".into(), image: syntra_core::event::ImageSource::Path("photo.png".into()), alt: String::new(), operation: None };
        e.capture_image(A, &mut event);
        assert!(e.pool.capturing());
        e.shutdown();
        let shutdowns = || log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Shutdown { .. })).count();
        assert_eq!(shutdowns(), 0);
        assert!(e.deadline().unwrap() < e.now + Duration::from_secs(1));
        if finish {
            e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        } else {
            advance(&mut e, 900);
        }
        e.tick();
        assert_eq!(shutdowns(), 1);
        assert!(!e.storage.flushing);
    }
}

#[test]
fn shutdown_ignoring_host_is_bounded_and_stops_work() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    let start = e.now;
    e.shutdown();
    e.effect(Effect::Submit(submit(A)));
    advance(&mut e, 1900);
    let flush = log.ticket(|w| matches!(w, Write::Flush));
    ack(&mut e, flush);
    assert_eq!(e.report.left_running, None);
    assert!(e.report.store_flushed);
    assert!(e.now - start <= GRACE);
    assert!(log.lines().is_empty());
}

#[test]
fn shutdown_collects_survivors() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let generation = e.hosts[&Target::Local].generation;
    e.shutdown();
    e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Left(3) });
    e.tick();
    ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
    assert_eq!(e.report.left_running, Some(3));
}

#[test]
fn an_earlier_disconnect_does_not_block_a_clean_restart() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    e.host_event(HostEvent::Exited { connection: conn, code: Some(1), signal: None, stderr_tail: String::new(), truncated: true, cleanup: Cleanup::Left(2) });
    let lost = e.hosts[&Target::Local].generation;
    e.host_event(HostEvent::Lost { generation: lost, reason: "lost".into() });
    assert_eq!(e.report.left_running, Some(0));
    e.effect(Effect::ConnectTarget { target: Target::Local });
    ready(&mut e);
    e.effect(Effect::Update(syntra_core::update::Request::Restart));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Checkpoint)));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::RestartChecked(Ok(())))));
    let generation = e.hosts[&Target::Local].generation;
    assert_ne!(generation, lost);
    e.shutdown();
    e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Complete });
    e.tick();
    ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
    assert_eq!(e.report.left_running, Some(0));
    assert!(!e.report.truncated && e.report.store_flushed && e.report.workspace_saved);
}

#[test]
fn a_process_left_earlier_on_the_same_host_does_not_block_a_clean_restart() {
    for cleanup in [Cleanup::Left(2), Cleanup::Unknown] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Claude);
        e.host_event(HostEvent::Exited { connection, code: Some(1), signal: None, stderr_tail: String::new(), truncated: true, cleanup });
        let generation = e.hosts[&Target::Local].generation;
        e.shutdown();
        e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Complete });
        e.tick();
        ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
        assert_eq!(e.report.left_running, Some(0));
        assert!(!e.report.truncated);
    }
}

fn exited(connection: ConnectionId, cleanup: Cleanup) -> HostEvent {
    HostEvent::Exited { connection, code: Some(0), signal: None, stderr_tail: String::new(), truncated: false, cleanup }
}

#[test]
fn an_exit_during_closing_is_counted_once_on_either_side_of_goodbye() {
    use Cleanup::{Complete, Left, Unknown};
    for (exits, drained, left) in [
        ([Complete, Complete], Complete, Some(0)),
        ([Left(2), Complete], Complete, Some(2)),
        ([Left(2), Left(3)], Complete, Some(5)),
        ([Unknown, Complete], Complete, None),
        ([Left(1), Complete], Unknown, None),
        ([Left(2), Left(3)], Left(5), Some(5)),
        ([Left(2), Left(3)], Left(3), Some(5)),
        ([Unknown, Left(1)], Left(1), None),
        ([Unknown, Complete], Unknown, None),
    ] {
        let (mut e, log) = engine();
        let connections = [start(&mut e, &log, A, ProviderKind::Claude), start(&mut e, &log, B, ProviderKind::Claude)];
        let generation = e.hosts[&Target::Local].generation;
        e.shutdown();
        for (connection, cleanup) in connections.into_iter().zip(exits) {
            e.host_event(exited(connection, cleanup));
        }
        e.host_event(HostEvent::Drained { generation, cleanup: drained });
        e.tick();
        ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
        assert_eq!(e.report.left_running, left, "{exits:?} {drained:?}");
    }
}

#[test]
fn a_closed_chat_still_stopping_is_counted_during_closing() {
    for (cleanup, left) in [(Cleanup::Left(2), Some(2)), (Cleanup::Unknown, None)] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Claude);
        let generation = e.hosts[&Target::Local].generation;
        e.release(A);
        assert!(!e.processes.contains_key(&connection));
        e.shutdown();
        e.host_event(exited(connection, cleanup));
        e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Complete });
        assert_eq!(e.report.left_running, left);
    }
}

#[test]
fn copy_pages_only_latest_result_published() {
    let (mut e, log) = engine();
    let pos = |n| TextPosition { block: syntra_core::transcript::BlockId(n), leaf: Default::default(), byte: 0, after: false };
    for request in [1, 2] {
        e.effect(Effect::CopyRange { session: A, request, stream: Scope::Foreground, from: pos(3), to: pos(1), russian: request == 2, root: format!("/project-{request}").into(), activity: None });
    }
    for _ in 0..2 {
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    }
    assert!(log.pages.load(Ordering::Relaxed) >= 3);
    let ui = log.ui.lock().unwrap();
    assert_eq!(ui.iter().filter(|u| matches!(u, Update::Copied { .. })).count(), 1);
    assert!(matches!(ui.last(),Some(Update::Copied{request:2,text}) if text.as_ref()=="/project-2/ru/1\n/project-2/ru/2\n/project-2/ru/3\n"));
}

const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

#[test]
fn unc_paths_use_actual_registration_and_icon_is_saved_as_png() {
    let (mut e, log) = engine();
    let target = Target::wsl("guid", "Ubuntu", "me");
    e.targets.push(target.clone());
    for unc in [r"\\wsl$\Ubuntu\home\me", r"\\wsl.localhost\ubuntu\home\me"] {
        assert_eq!(work::picked(&e.targets, Target::Local, unc).unwrap(), TargetPath { target: target.clone(), path: "/home/me".into() });
    }
    assert!(work::picked(&e.targets, Target::Local, r"\\wsl$\Other\dir").is_err());
    e.effect(Effect::SetProjectIcon { project: ProjectId(2), source: Some(r"\\wsl$\Ubuntu\icon.gif".into()) });
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "me".into(), ..facts() } });
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    let writes = log.store.lock().unwrap();
    let bytes = writes
        .iter()
        .find_map(|(_, w)| match w {
            Write::Icon { project: ProjectId(2), original: Some(bytes), .. } => Some(bytes),
            _ => None,
        })
        .unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let saved = image::icon(bytes).unwrap();
    assert_eq!((saved.width, saved.height), (1, 1));
    assert_eq!(saved.rgba, [255, 0, 0, 255]);
}

#[test]
fn first_frame_and_oversize() {
    let decoded = image::decode(GIF, 32).unwrap();
    assert_eq!(decoded.rgba, [255, 0, 0, 255]);
    assert!(image::decode(GIF, 0).is_err());
    assert!(image::decode(&GIF[..8], 32).is_err());
}

#[test]
fn png_jpeg_and_ico_scale_proportionally() {
    let png = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 127, 168, 125, 99, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0, 0, 0, 4, 103, 65, 77, 65, 0, 0, 177, 143, 11, 252, 97, 5, 0, 0, 0, 9, 112, 72, 89, 115,
        0, 0, 14, 195, 0, 0, 14, 195, 1, 199, 111, 168, 100, 0, 0, 0, 16, 73, 68, 65, 84, 24, 87, 99, 248, 207, 192, 240, 159, 1, 31, 0, 0, 62, 227, 1, 255, 110, 48, 249, 238, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let jpeg = [
        255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 1, 0, 96, 0, 96, 0, 0, 255, 219, 0, 67, 0, 3, 2, 2, 3, 2, 2, 3, 3, 3, 3, 4, 3, 3, 4, 5, 8, 5, 5, 4, 4, 5, 10, 7, 7, 6, 8, 12, 10, 12, 12, 11, 10, 11, 11, 13, 14, 18, 16, 13, 14, 17, 14, 11, 11, 16, 22, 16, 17,
        19, 20, 21, 21, 21, 12, 15, 23, 24, 22, 20, 24, 18, 20, 21, 20, 255, 219, 0, 67, 1, 3, 4, 4, 5, 4, 5, 9, 5, 5, 9, 20, 13, 11, 13, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
        20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 255, 192, 0, 17, 8, 0, 2, 0, 4, 3, 1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 16,
        0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18, 33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36, 51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42, 52, 53, 54,
        55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164,
        165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 241, 242, 243, 244, 245, 246, 247, 248, 249,
        250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49, 6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8,
        20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21, 98, 114, 209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106,
        115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198, 199, 200, 201,
        202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228, 229, 230, 231, 232, 233, 234, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 252, 173, 158, 121, 46, 102, 146, 105, 164, 105, 101, 145, 139, 188,
        142, 196, 179, 49, 57, 36, 147, 212, 154, 40, 162, 179, 167, 240, 47, 67, 175, 23, 254, 241, 83, 252, 79, 243, 63, 255, 217,
    ];
    let mut ico = b"\0\0\x01\0\x01\0\x04\x02\0\0\x01\0\x20\0".to_vec();
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&png);
    for bytes in [png.as_slice(), jpeg.as_slice(), &ico] {
        let decoded = image::decode(bytes, 2).unwrap();
        assert_eq!(decoded.original, (4, 2));
        assert_eq!((decoded.width, decoded.height, decoded.rgba.len()), (2, 1, 8));
    }
}

#[test]
fn webp_first_frame() {
    let webp = [82, 73, 70, 70, 34, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 32, 22, 0, 0, 0, 48, 1, 0, 157, 1, 42, 1, 0, 1, 0, 14, 192, 254, 37, 164, 0, 3, 112, 0, 0, 0, 0];
    let result = image::decode(&webp, 1);
    assert_eq!(result.unwrap().original, (1, 1));
    assert!(image::decode(&webp[..8], 1).is_err());
}

#[test]
fn failed_submit_is_never_delivered() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    e.submit(submit(A));
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
    ack(&mut e, ticket);
    assert!(log.lines().is_empty());
    assert_eq!(sent(&e, A), Delivery::Rejected);
    assert!(e.sessions[&A].failed);
}

#[test]
fn outstanding_credit_pauses_and_resumes() {
    use syntra_core::session::Change;
    use syntra_core::transcript::{BlockId, Patch};
    let (mut e, log) = engine();
    let text: Arc<str> = "x".repeat(1 << 20).into();
    let changes = (0..33).map(|n| Change::Block { stream: Scope::Foreground, patch: Patch::AppendText { block: BlockId(0), text: text.clone(), revision: n, at: u64::from(n) << 20, lines: 0 } }).collect();
    e.write(Write::Commit(vec![Batch { session: A, from: 0, through: 33, changes: Arc::new(changes) }]));
    let credit = || log.host.lock().unwrap().iter().filter_map(|cmd| if let HostCommand::StdoutCredit(on) = cmd { Some(*on) } else { None }).collect::<Vec<_>>();
    assert_eq!(credit(), [false]);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Commit(_))));
    assert_eq!(credit(), [false, true]);
}

#[test]
fn bad_target_and_old_generation_cannot_spawn() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Claude);
    m.facts = Some(Arc::new(TargetFacts { home: "/other".into(), ..facts() }));
    e.open(m, Open::Resume("stored".into()));
    e.submit(submit(A));
    e.host_event(HostEvent::Ready { generation: ConnectionId(0), facts: facts() });
    assert_eq!(e.sessions[&A].state.status().link, Link::Connecting);
    ready(&mut e);
    assert!(matches!(e.sessions[&A].state.status().link, Link::Lost { reason: DisconnectReason::TargetMismatch, .. }));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    assert!(!log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Spawn { .. })));
}

#[test]
fn refused_launch_does_not_replace_a_foreign_executable() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Codex);
    e.reconnect(A);
    ready(&mut e);
    let connection = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::SpawnFailed { connection, error: syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::ForeignExecutable, message: "cli.exe".into() } });
    advance(&mut e, 600000);
    assert_eq!(log.host.lock().unwrap().iter().filter(|c| matches!(c, HostCommand::Spawn { .. })).count(), 1);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Setup { setup: ProviderSetup::Foreign { .. }, .. })));
}

#[test]
fn real_runtime_thread_has_one_shared_timeout() {
    struct Writer(Sender<Ack>);
    impl StorePort for Writer {
        fn send(&mut self, ticket: u64, _: Write) -> Result<()> {
            self.0.try_send(Ack { ticket, result: Ok(Vec::new()) }).map_err(|_| Error::Busy)
        }
    }
    let log = Arc::new(Log::default());
    let mut host = None;
    let runtime = Runtime::spawn(Startup::default(), |input| {
        host = Some(input.host);
        Ports { store: Box::new(Writer(input.store)), ..ports(&log) }
    })
    .unwrap();
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "me")] {
        runtime.effect(Effect::ConnectTarget { target }).unwrap();
    }
    let now = Instant::now();
    runtime.effect(Effect::Shutdown).unwrap();
    assert!(matches!(runtime.effect(Effect::Submit(submit(A))), Err(Error::Closed)));
    let report = runtime.join().unwrap();
    assert!(now.elapsed() <= GRACE);
    assert!(report.store_flushed);
    assert_eq!(report.left_running, None);
    let deadlines: Vec<_> = log.host.lock().unwrap().iter().filter_map(|cmd| if let HostCommand::Shutdown { deadline, .. } = cmd { Some(*deadline) } else { None }).collect();
    assert_eq!(deadlines.len(), 2);
    assert_eq!(deadlines[0], deadlines[1]);
    assert!(matches!(log.ui.lock().unwrap().last(), Some(Update::ShutdownComplete { left_running: None })));
    drop(host);
}

#[test]
fn qwen_auth_failure_marks_setup_signed_out_and_stops_pending_submission() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Qwen);
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session: A, .. })));
    e.submit(submit(A));
    event(&mut e, A, AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, detail: "auth".into(), resumable: true });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert!(log.lines().is_empty());
    assert!(!e.processes.contains_key(&conn));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Setup { provider: ProviderKind::Qwen, setup: ProviderSetup::SignedOut { .. }, .. })));
}

#[test]
fn signed_out_clears_quota_and_stops_pending_submission() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    e.submit(submit(A));
    event(&mut e, A, AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, detail: "auth".into(), resumable: true });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert!(log.lines().is_empty());
    assert!(!e.processes.contains_key(&conn));
    assert_eq!(e.quota.entries()[0].availability, QuotaAvailability::SignedOut);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Setup { setup: ProviderSetup::SignedOut { .. }, .. })));
}

#[test]
fn releasing_one_codex_session_keeps_shared_process() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.effect(Effect::ReleaseSession { session: A });
    assert_eq!(e.processes[&conn].members, HashSet::from([B]));
    e.effect(Effect::ReleaseSession { session: B });
    assert!(e.processes.is_empty());
    assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Kill { .. })).count(), 1);
}

#[test]
fn wsl_submission_waits_for_matching_identity() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.root.target = Target::wsl("guid", "distro", "user");
    let target = m.root.target.clone();
    e.open(m, Open::New { wanted: "ignored".into() });
    e.submit(submit(A));
    let generation = e.hosts[&target].generation;
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(_), .. }))));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), ..facts() } });
    assert_eq!(sent(&e, A), Delivery::Queued);
    assert!(log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    assert!(log.lines().is_empty());
}

#[test]
fn no_quota_overlap_across_two_claude_processes() {
    let (mut e, log) = engine();
    let c = start(&mut e, &log, A, ProviderKind::Claude);
    start(&mut e, &log, B, ProviderKind::Claude);
    let scope = e.sessions[&A].scope();
    assert_eq!(log.refresh.load(Ordering::Relaxed), 1);
    e.window = true;
    log.hold_refresh.store(true, Ordering::Release);
    advance(&mut e, 60001);
    e.refresh_scope(scope.clone());
    advance(&mut e, 300001);
    e.refresh_scope(scope);
    assert_eq!(log.refresh.load(Ordering::Relaxed), 2);
    let generation = e.hosts[&Target::Local].generation;
    e.host_event(HostEvent::Lost { generation, reason: "lost".into() });
    advance(&mut e, 300001);
    assert_eq!(log.refresh.load(Ordering::Relaxed), 2);
    assert!(!e.processes.contains_key(&c));
    assert!(e.sessions.values().all(|s| matches!(s.state.status().link, Link::Lost { reason: DisconnectReason::TargetLost, .. })));
}

#[test]
fn submit_preserves_its_revision_order_without_flushing_other_chats_or_views() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.publish(true);
    let due = e.storage.due.unwrap();
    for session in [A, B] {
        e.save_view(session, e.sessions[&session].published, Default::default());
        event(&mut e, session, AgentEvent::Notice { text: "ready".into(), detail: None, severity: Severity::Info });
    }
    advance(&mut e, 8);
    log.store.lock().unwrap().clear();
    e.effect(Effect::Submit(submit(A)));
    let (commit, submission) = {
        let store = log.store.lock().unwrap();
        let [(_, Write::Save(Effect::SaveDraft { session: A, .. })), (commit, Write::Commit(batches)), (submission, Write::Submit { batch, .. })] = &store[..] else { panic!("unexpected write order") };
        assert_eq!(batches.len(), 2);
        assert!(batches.iter().all(|b| b.session == A));
        assert_eq!(batches[0].through, batches[1].from);
        assert_eq!(batches[1].through, batch.from);
        (*commit, *submission)
    };
    assert_eq!(e.storage.due, Some(due));
    let [buffered, count, _, _, views, _] = e.storage.depths();
    assert_eq!((count, views), (2, 2));
    ack(&mut e, commit);
    assert!(log.lines().is_empty());
    ack(&mut e, submission);
    assert_eq!(log.lines(), [(conn, b"send".to_vec())]);
    advance(&mut e, 242);
    let store = log.store.lock().unwrap();
    let [(_, Write::Commit(batches)), (_, Write::Save(Effect::SaveView { .. })), (_, Write::Save(Effect::SaveView { .. }))] = &store[3..] else { panic!("missing deferred writes") };
    assert!(batches.iter().all(|b| b.session == B));
    assert_eq!(buffered, batches.iter().map(Batch::weight).sum::<usize>());
    assert_eq!(e.storage.due, None);
}

#[test]
fn unrelated_commit_cannot_acknowledge_a_submit() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    e.submit(submit(A));
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    event(&mut e, A, AgentEvent::TextDelta { key: "delta".into(), text: "x".into() });
    advance(&mut e, 8);
    advance(&mut e, 250);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Commit(_))));
    assert!(log.lines().is_empty());
    ack(&mut e, ticket);
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn ready_and_disconnect_in_one_reply_do_not_send() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let ready = e.sessions[&A].state.status().ready.clone().unwrap();
    e.sessions.get_mut(&A).unwrap().state.connecting(conn);
    e.submit(submit(A));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    let mut out = Outbox::default();
    out.emit(A, Scope::Foreground, AgentEvent::Ready(ready));
    out.emit(A, Scope::Foreground, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail: "closed".into(), resumable: false });
    e.route(conn, out);
    assert!(matches!(e.sessions[&A].state.status().link, Link::Lost { resumable: false, .. }));
    assert!(log.lines().is_empty());
}

#[test]
fn rejects_extreme_dimensions_before_allocating_pixels() {
    assert!(matches!(image::dimensions((u32::MAX, u32::MAX), 1), Err(Error::TooLarge)));
    assert!(matches!(image::dimensions((4097, 4096), 64), Err(Error::TooLarge)));
    assert_eq!(image::dimensions((4096, 4096), 64).unwrap(), (64, 64));
    assert_eq!(image::dimensions((2, 1), 512).unwrap(), (2, 1));
}

#[test]
fn failed_layout_does_not_invalidate_history_flush() {
    let (mut e, log) = engine();
    e.effect(Effect::SaveLayout(Default::default()));
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Save(_))), result: Err(Error::InvalidData) });
    e.shutdown();
    e.tick();
    ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
    assert!(e.report.store_flushed);
    assert!(!e.report.workspace_saved);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { .. })));
}

#[test]
fn probe_has_no_session_and_cannot_outlive_deadline() {
    let (mut e, log) = engine();
    e.setup(Target::Local);
    ready(&mut e);
    assert!(e.sessions.is_empty());
    let probes: Vec<_> = e.processes.keys().copied().collect();
    assert!(!probes.is_empty());
    for connection in probes {
        e.host_event(HostEvent::Spawned { connection, executable: "probe".into() });
    }
    advance(&mut e, 31000);
    assert!(e.processes.is_empty());
    assert!(log.lines().is_empty());
}

#[test]
fn deletion_while_submit_is_pending_never_writes_to_provider() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.submit(submit(A));
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.effect(Effect::DeleteSession { session: A });
    ack(&mut e, ticket);
    e.host_event(HostEvent::Written { connection: conn, tag: Some("msg".into()) });
    assert!(log.lines().is_empty());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::DeleteSession { session: A }))));
    assert!(!e.sessions.contains_key(&A) && !e.saved.contains_key(&A));
    assert_eq!(e.sessions[&B].connection(), Some(conn));
    assert!(log.lines().is_empty());
}

#[test]
fn provider_lines_require_a_single_durable_submit() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    let inject = |e: &mut Engine| {
        let mut out = Outbox::default();
        out.write_message(A, "msg".into(), None, b"duplicate".to_vec());
        e.route(conn, out);
    };
    e.submit(submit(A));
    inject(&mut e);
    assert!(log.lines().is_empty());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(conn, Some("msg".into()));
    inject(&mut e);
    assert_eq!(log.lines(), vec![(conn, b"send".to_vec())]);
}

#[test]
fn detached_codex_sends_cleanup_without_stale_commands() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.effect(Effect::DeleteSession { session: A });
    let mut out = Outbox::default();
    let unsubscribe = br#"{"id":7,"method":"thread/unsubscribe"}"#.to_vec();
    out.write(Some(A), br#"{"id":6,"method":"thread/start"}"#.to_vec());
    out.write(Some(A), unsubscribe.clone());
    e.route(conn, out);
    assert_eq!(log.lines(), vec![(conn, unsubscribe)]);
}

#[test]
fn shutdown_bypasses_a_full_ui_queue_and_preserves_pending_writes() {
    struct Sink(Sender<Update>);
    impl UiSink for Sink {
        fn push(&mut self, u: Update) {
            let _ = self.0.send(u);
        }
        fn wake(&self) {}
    }
    struct Writer(Sender<Ack>, Arc<Log>);
    impl StorePort for Writer {
        fn send(&mut self, ticket: u64, write: Write) -> Result<()> {
            self.1.store.lock().unwrap().push((ticket, write));
            self.0.try_send(Ack { ticket, result: Ok(vec![]) }).map_err(|_| Error::Busy)
        }
    }
    let log = Arc::new(Log::default());
    let (tx, rx) = bounded(0);
    let runtime = Runtime::spawn(Startup::default(), |input| Ports { store: Box::new(Writer(input.store, log.clone())), ui: Box::new(Sink(tx)), ..ports(&log) }).unwrap();
    for _ in 0..256 {
        runtime.visible(false, HashSet::new()).unwrap();
    }
    let effect = runtime.offer(Effect::SaveSettings(Box::default())).unwrap();
    let now = Instant::now();
    runtime.finish(VecDeque::from([effect])).unwrap();
    runtime.finish(VecDeque::new()).unwrap();
    assert!(runtime.offer(Effect::Submit(submit(A))).is_some());
    drop(rx);
    assert!(runtime.join().unwrap().store_flushed);
    assert!(now.elapsed() < GRACE);
    let writes = log.store.lock().unwrap();
    assert_eq!(writes.len(), 2);
    assert!(matches!(writes[0].1, Write::Save(Effect::SaveSettings(_))));
    assert!(matches!(writes[1].1, Write::Flush));
}

#[test]
fn refused_connect_ends_waiting_file_operation_and_ignores_old_ready() {
    let (mut e, log) = engine();
    let target = Target::wsl("guid", "test", "user");
    let mut session = meta(A, ProviderKind::Claude);
    session.root.target = target.clone();
    e.open(session, Open::New { wanted: "one".into() });
    e.job(Effect::StorePastedImage { session: A, png: vec![0] });
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Refused { generation, error: syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::Unsupported, message: "missing helper".into() } });
    e.connect(target.clone());
    e.host_event(HostEvent::Ready { generation, facts: facts() });
    assert!(!e.hosts[&target].ready);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { .. })));
}

#[test]
fn closing_with_a_busy_writer_has_a_hard_deadline() {
    struct Busy(Sender<Ack>);
    impl StorePort for Busy {
        fn send(&mut self, _ticket: u64, _write: Write) -> Result<()> {
            assert!(self.0.is_empty());
            Ok(())
        }
    }
    let log = Arc::new(Log::default());
    let runtime = Runtime::spawn(Startup::default(), |input| Ports { store: Box::new(Busy(input.store)), ..ports(&log) }).unwrap();
    let now = Instant::now();
    runtime.effect(Effect::Shutdown).unwrap();
    assert!(!runtime.join().unwrap().store_flushed);
    assert!(now.elapsed() <= GRACE);
}

#[test]
fn missing_wsl_helper_restores_unqueued_submission() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Claude);
    m.root.target = Target::wsl("guid", "Ubuntu", "me");
    let target = m.root.target.clone();
    e.open(m, Open::New { wanted: "one".into() });
    e.submit(submit(A));
    let generation = e.hosts[&target].generation;
    e.host_event(HostEvent::Refused { generation, error: syntra_host::proto::HostError { kind: syntra_host::proto::HostErrorKind::Unsupported, message: "missing helper".into() } });
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { session: Some(A), .. })));
    assert!(log.lines().is_empty());
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
}

#[test]
fn real_probes_only_initialize_without_opening_a_chat() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    e.setup(Target::Local);
    ready(&mut e);
    let mut connections = Vec::new();
    for cmd in log.host.lock().unwrap().iter() {
        if let HostCommand::Spawn { connection, launch, .. } = cmd {
            connections.push(*connection);
            assert!(launch.cwd.is_empty());
            match launch.program.as_str() {
                "claude" => {
                    assert!(launch.args.iter().any(|a| a == "--no-session-persistence"));
                    assert!(!launch.args.iter().any(|a| a == "--session-id" || a == "--resume"));
                }
                "codex" => assert_eq!(launch.args, ["app-server"]),
                _ => panic!(),
            }
        }
    }
    assert_eq!(connections.len(), 2);
    for connection in connections {
        e.host_event(HostEvent::Spawned { connection, executable: "probe".into() });
    }
    let lines = log.lines();
    assert_eq!(lines.len(), 2);
    for (_, bytes) in lines {
        let rpc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(rpc["method"] == "initialize" || rpc["request"]["subtype"] == "initialize");
    }
    assert!(e.sessions.is_empty());
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. } | Write::Create(_) | Write::BindExternal { .. })));
}

#[test]
fn system_language_applies_to_provider_errors() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.settings.language = Language::System;
    e.russian_system = true;
    event(&mut e, A, AgentEvent::Notice { severity: Severity::Error, text: syntra_core::phrase!("Failure", "Ошибка").into(), detail: None });
    assert!(e.sessions[&A].state.transcript().live().any(|b| matches!(&b.body,Body::Notice{text,..} if text=="Ошибка")));
}

#[test]
fn failed_startup_never_starts_runtime() {
    let result = Runtime::try_spawn(Startup::default(), |_| Err(std::io::Error::other("writer failed")));
    assert!(result.is_err());
}

#[test]
fn a_late_binding_keeps_the_title_suggested_meanwhile() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Claude);
    e.effect(Effect::Submit(submit(A)));
    ready(&mut e);
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::SuggestedTitle("hello".into()) });
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
    let titles: Vec<_> = log.ui.lock().unwrap().iter().filter_map(|u| if let Update::SessionMeta(meta) = u { Some(meta.title.clone()) } else { None }).collect();
    assert_eq!(titles, ["hello"]);
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Title("mine".into()) });
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::SuggestedTitle("late".into()) });
    assert_eq!(e.sessions[&A].meta.title, "mine");
}

#[test]
fn review_detached_codex_cannot_send_grants_or_answers() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.release(A);
    let mut out = Outbox::default();
    out.write_urgent(A, None, br#"{"id":2,"result":{"permissions":{"network":{"enabled":true}},"scope":"session"}}"#.to_vec());
    out.write_urgent(A, None, br#"{"id":3,"result":{"answers":{}}}"#.to_vec());
    e.route(conn, out);
    assert!(log.lines().is_empty());
}

#[test]
fn review_same_message_key_on_shared_process_has_independent_delivery() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    for id in [A, B] {
        e.submit(submit(id));
        e.publish_one(id);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    }
    assert_eq!(log.lines().len(), 1);
    exit(&mut e, conn);
    assert_eq!(sent(&e, A), Delivery::Unconfirmed);
    assert_eq!(sent(&e, B), Delivery::Rejected);
}

fn shared_codex() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    install_codex(&mut e, conn);
    (e, log, conn)
}

fn install_codex(e: &mut Engine, conn: ConnectionId) {
    let mut adapter = syntra_providers::codex::CodexAdapter::new(conn, Target::Local);
    let mut init = Outbox::default();
    adapter.attach(A, e.sessions[&A].spec(), &mut init);
    adapter.started(0, &mut init);
    adapter.line(1, br#"{"id":1,"result":{}}"#, &mut init);
    adapter.line(2, br#"{"id":2,"result":{"data":[]}}"#, &mut init);
    adapter.line(2, br#"{"id":5,"result":{"thread":{"id":"thread-1"}}}"#, &mut init);
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
}

fn approval_request(e: &mut Engine, connection: ConnectionId, provider: ProviderKind) -> ApprovalRequest {
    let line: &[u8] = match provider {
        ProviderKind::ZCode => return zcode::approval(e, connection),
        ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
        ProviderKind::Codex => {
            install_codex(e, connection);
            br#"{"id":"req","method":"item/commandExecution/requestApproval","params":{"threadId":"thread-1","turnId":"turn","itemId":"command","command":"git status"}}"#
        }
        ProviderKind::Claude => {
            let mut adapter = syntra_providers::claude::ClaudeAdapter::new(connection, A, e.sessions[&A].spec());
            adapter.started(0, &mut Outbox::default());
            adapter.line(1, br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{}}}"#, &mut Outbox::default());
            e.processes.get_mut(&connection).unwrap().adapter = Box::new(adapter);
            br#"{"type":"control_request","request_id":"req","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git status"},"tool_use_id":"command"}}"#
        }
    };
    e.call(connection, |a, out| a.line(3, line, out));
    e.sessions[&A].state.status().approvals[0].request.clone()
}

fn receipt_ticket(log: &Log) -> u64 {
    log.ticket(|w| matches!(w, Write::Decision(syntra_store::Decision { step: syntra_store::DecisionStep::Accepted { .. }, .. })))
}

#[test]
fn disk_failure_or_disconnect_before_the_decision_commit_never_writes_or_replays() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode] {
        for disconnect in [true, false] {
            let (mut e, log) = engine();
            let conn = start(&mut e, &log, A, provider);
            let request = approval_request(&mut e, conn, provider);
            let command = |kind| CommandEnvelope { session: A, connection: conn, command: AgentCommand::ResolveApproval { id: request.id, option: request.options.iter().find(|o| o.kind == kind).unwrap().id.clone(), answers: Answers::default(), note: None } };
            e.command(command(ApprovalChoice::AllowOnce));
            e.command(command(ApprovalChoice::Deny));
            assert_eq!(log.store.lock().unwrap().iter().filter(|(_, w)| matches!(w, Write::Decision(_))).count(), 1);
            let ticket = receipt_ticket(&log);
            assert!(log.lines().is_empty());
            if disconnect {
                exit(&mut e, conn);
            } else {
                e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
            }
            ack(&mut e, ticket);
            e.command(command(ApprovalChoice::AllowOnce));
            assert!(log.lines().is_empty());
            assert!(e.storage.awaiting_decisions.is_empty());
            assert_eq!(reply_warnings(&e), 1);
        }
    }
}

fn reply_warnings(e: &Engine) -> usize {
    e.sessions[&A].state.transcript().live().filter(|b| matches!(&b.body, Body::Notice { severity: Severity::Warning, text, .. } if text.contains("Execution was not confirmed") && text.contains("Исполнение не подтверждено"))).count()
}

#[test]
fn approval_delivery_ignores_stale_writes_retries_and_competing_decisions_on_disconnect() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode] {
        let (mut e, log) = engine();
        let mut connection = start(&mut e, &log, A, provider);
        let mut previous = ConnectionId(0);
        let mut warnings = 0;
        for mut order in 0..720 {
            if order > 0 {
                e.reconnect(A);
                previous = connection;
                connection = e.sessions[&A].connection().unwrap();
                e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
            }
            let request = approval_request(&mut e, connection, provider);
            if provider == ProviderKind::ZCode {
                let ticket = log.ticket(|w| matches!(w, Write::History { meta, .. } if meta.history.zcode_turn.is_some()));
                ack(&mut e, ticket);
            }
            let block = e.sessions[&A].state.status().approvals[0].block;
            let response = |id, choice| {
                let option = request.options.iter().find(|o| o.kind == choice).unwrap().id.clone();
                CommandEnvelope { session: A, connection, command: AgentCommand::ResolveApproval { id, option, answers: Answers::default(), note: None } }
            };
            e.command(response(ApprovalId { connection: previous, serial: request.id.serial }, ApprovalChoice::AllowOnce));
            let mut steps = [0, 1, 2, 3, 4, 5];
            for i in 0..6 {
                steps.swap(i, i + order % (6 - i));
                order /= 6 - i;
            }
            let mut accepted = None;
            let mut written = false;
            let mut closed = false;
            let mut tag = None;
            for step in steps {
                match step {
                    0..=2 => {
                        let allow = step != 1;
                        e.command(response(request.id, if allow { ApprovalChoice::AllowOnce } else { ApprovalChoice::Deny }));
                        if !closed && accepted.is_none() {
                            accepted = Some(if allow { ApprovalResolution::Allowed } else { ApprovalResolution::Denied });
                            assert!(e.processes[&connection].writing.is_none());
                            ack(&mut e, receipt_ticket(&log));
                            let (_, key, approval) = e.processes[&connection].writing.clone().unwrap();
                            assert_eq!(approval, Some(request.id));
                            assert!(key.is_some());
                            tag = key;
                        }
                    }
                    3 => {
                        e.written(previous, tag.clone());
                        e.written(connection, Some("unrelated".into()));
                        e.written(connection, None);
                    }
                    4 => {
                        e.written(connection, tag.clone());
                        written = !closed && tag.is_some();
                    }
                    _ => {
                        warnings += usize::from(accepted.is_some() && !written);
                        exit(&mut e, connection);
                        closed = true;
                    }
                }
            }
            let writes = log.host.lock().unwrap().iter().filter(|c| matches!(c, HostCommand::Write { connection: id, .. } if *id == connection)).count();
            assert_eq!(writes, usize::from(accepted.is_some()), "{provider:?} {steps:?}");
            assert_eq!(reply_warnings(&e), warnings, "{provider:?} {steps:?}");
            if let Some(expected) = accepted {
                assert!(matches!(e.sessions[&A].state.transcript().block(block).unwrap().body, Body::Approval { resolution: Some(actual), .. } if actual == expected));
            }
        }
    }
}

#[test]
fn approval_withdrawn_while_another_write_is_in_progress_never_reaches_the_cli() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, provider);
        let request = approval_request(&mut e, connection, provider);
        let block = e.sessions[&A].state.status().approvals[0].block;
        let option = request.options.iter().find(|o| o.kind == ApprovalChoice::AllowOnce).unwrap().id.clone();
        let answer = CommandEnvelope { session: A, connection, command: AgentCommand::ResolveApproval { id: request.id, option, answers: Answers::default(), note: None } };
        e.call(connection, |_, out| out.write(Some(A), b"busy".to_vec()));
        e.command(answer.clone());
        assert_eq!(e.processes[&connection].urgent.len(), 1);
        let unrelated: &[u8] = match provider {
            ProviderKind::ZCode => br#"{"method":"session/event","params":{"sessionId":"thread-1","turnId":"turn","seq":2,"eventId":"other","type":"permission.resolved","payload":{"requestId":"other","toolCallId":"unknown","decision":"deny"}}}"#,
            ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
            ProviderKind::Claude => br#"{"type":"control_cancel_request","request_id":"other"}"#,
            ProviderKind::Codex => br#"{"method":"serverRequest/resolved","params":{"threadId":"thread-1","requestId":"other"}}"#,
        };
        e.call(connection, |a, out| a.line(4, unrelated, out));
        assert_eq!(e.processes[&connection].urgent.len(), 1);
        let cancel: &[u8] = match provider {
            ProviderKind::ZCode => br#"{"method":"session/event","params":{"sessionId":"thread-1","turnId":"turn","seq":3,"eventId":"resolved","type":"permission.resolved","payload":{"requestId":"req","toolCallId":"command","decision":"deny"}}}"#,
            ProviderKind::Antigravity | ProviderKind::Acp(_) => unreachable!(),
            ProviderKind::Claude => br#"{"type":"control_cancel_request","request_id":"req"}"#,
            ProviderKind::Codex => br#"{"method":"serverRequest/resolved","params":{"threadId":"thread-1","requestId":"req"}}"#,
        };
        e.call(connection, |a, out| a.line(5, cancel, out));
        assert!(e.processes[&connection].urgent.is_empty());
        assert_eq!(e.processes[&connection].bytes, 0);
        assert!(e.sessions[&A].state.status().turn.is_some());
        ack(&mut e, receipt_ticket(&log));
        e.written(connection, None);
        e.command(answer);
        assert_eq!(log.lines(), [(connection, b"busy".to_vec())], "{provider:?}");
        assert!(matches!(e.sessions[&A].state.transcript().block(block).unwrap().body, Body::Approval { resolution: Some(ApprovalResolution::Withdrawn), .. }));
        exit(&mut e, connection);
        assert_eq!(reply_warnings(&e), 0);
    }
}

#[test]
fn approval_store_failure_preserves_uncertainty_without_replaying_the_reply_after_restart() {
    for written in [false, true] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Claude);
        let request = approval_request(&mut e, connection, ProviderKind::Claude);
        let option = request.options.iter().find(|o| o.kind == ApprovalChoice::AllowOnce).unwrap().id.clone();
        let answer = CommandEnvelope { session: A, connection, command: AgentCommand::ResolveApproval { id: request.id, option, answers: Answers::default(), note: None } };
        e.command(answer.clone());
        ack(&mut e, receipt_ticket(&log));
        let tag = e.processes[&connection].writing.clone().unwrap().1;
        if written {
            e.written(connection, tag.clone());
        }
        e.publish_one(A);
        e.commit();
        let ticket = log.ticket(|w| matches!(w, Write::Commit(_)));
        e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
        ack(&mut e, ticket);
        e.written(connection, tag.clone());
        e.command(answer.clone());
        assert!(e.sessions[&A].failed);
        assert_eq!(log.lines().len(), 1);
        assert_eq!(reply_warnings(&e), usize::from(!written));
        let (mut restarted, log) = engine();
        restarted.saved.insert(A, (e.sessions[&A].meta.clone(), Resume::default()));
        open(&mut restarted, A, ProviderKind::Claude);
        restarted.reconnect(A);
        let next = restarted.sessions[&A].connection().unwrap();
        ready(&mut restarted);
        restarted.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
        restarted.written(connection, tag);
        restarted.command(answer);
        assert_ne!(next, connection);
        assert!(restarted.sessions[&A].state.status().approvals.is_empty());
        assert!(log.lines().is_empty());
    }
}

#[test]
fn codex_command_approvals_use_the_original_host_and_exact_server_decision_once() {
    use serde_json::{json, Value};
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "user")] {
        let (mut e, log) = engine();
        e.ports.adapters = Box::new(crate::boot::Adapters);
        let mut m = meta(A, ProviderKind::Codex);
        m.root.target = target.clone();
        e.open(m, Open::New { wanted: "one".into() });
        e.reconnect(A);
        let connection = e.sessions[&A].connection().unwrap();
        let generation = e.hosts[&target].generation;
        e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), ..facts() } });
        e.host_event(HostEvent::Spawned { connection, executable: "mock".into() });
        let input = |engine: &mut Engine, value: Value| engine.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
        e.written(connection, None);
        input(&mut e, json!({"id":1,"result":{}}));
        input(&mut e, json!({"id":3,"result":{"account":{"type":"chatgpt","userId":"test"}}}));
        while e.processes[&connection].writing.is_some() {
            e.written(connection, None);
        }
        let open = log.requests().into_iter().find(|v| v["method"] == "thread/start").unwrap();
        input(&mut e, json!({"id":open["id"],"result":{"thread":{"id":"main"}}}));
        ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
        let rule = json!({"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["git","status"]}});
        for (rpc, option, decision) in [(json!(0), "accept", json!("accept")), (json!("1"), "acceptForSession", json!("acceptForSession")), (json!(2), "rule", rule)] {
            let request = json!({"id":rpc,"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"turn","itemId":"command","kind":"command","command":"git status","cwd":"/work","startedAtMs":1,"availableDecisions":[decision,"cancel"]}});
            input(&mut e, request);
            let id = e.sessions[&A].state.status().approvals[0].request.id;
            let response = CommandEnvelope { session: A, connection, command: AgentCommand::ResolveApproval { id, option: option.into(), answers: Answers::default(), note: None } };
            let before = log.lines().len();
            e.effect(Effect::Agent(response.clone()));
            assert_eq!(before, log.lines().len());
            ack(&mut e, receipt_ticket(&log));
            let tag = e.processes[&connection].writing.clone().unwrap().1;
            assert!(tag.is_some());
            e.written(connection, tag);
            e.effect(Effect::Agent(response));
            let lines = log.lines();
            assert_eq!(lines.len(), before + 1);
            let (to, bytes) = &lines[before];
            assert_eq!(*to, connection);
            assert_eq!(serde_json::from_slice::<Value>(bytes).unwrap(), json!({"id":rpc,"result":{"decision":decision}}));
            assert!(e.sessions[&A].state.status().approvals.is_empty());
        }
    }
}

#[test]
fn review_worker_reply_uses_its_own_turn() {
    let (mut e, log, conn) = shared_codex();
    e.call(conn, |a, out| {
        a.line(3, br#"{"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"thread-1"}}}"#, out);
        a.line(4, br#"{"id":"req","method":"item/commandExecution/requestApproval","params":{"threadId":"child","turnId":"work","itemId":"i","command":"date"}}"#, out);
    });
    let approval = &e.sessions[&A].state.status().approvals[0];
    assert!(approval.worker.is_some());
    e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::ResolveApproval { id: approval.request.id, option: "decline".into(), answers: Answers::default(), note: None } });
    ack(&mut e, receipt_ticket(&log));
    assert!(log.lines().iter().any(|(_, bytes)| serde_json::from_slice::<serde_json::Value>(bytes).unwrap()["result"]["decision"] == "decline"));
}

#[test]
fn review_stop_cannot_follow_reused_task_id_while_queued() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let mut adapter = syntra_providers::claude::ClaudeAdapter::new(conn, A, e.sessions[&A].spec());
    adapter.started(0, &mut Outbox::default());
    adapter.line(1, br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{}}}"#, &mut Outbox::default());
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    e.call(conn, |a, out| {
        out.write(Some(A), b"busy".to_vec());
        a.line(2, br#"{"type":"system","subtype":"task_started","task_id":"x","task_type":"local_bash","run_id":"a"}"#, out);
    });
    e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![syntra_core::command::WorkerRun { id: "x".into(), run: 1 }] } });
    assert_eq!(e.processes[&conn].urgent.len(), 1);
    e.call(conn, |a, out| a.line(3, br#"{"type":"system","subtype":"task_started","task_id":"x","task_type":"local_bash","run_id":"b"}"#, out));
    e.written(conn, None);
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn review_explicit_submit_after_host_loss_sends_once_after_new_commit() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let old = start(&mut e, &log, A, provider);
        let generation = e.hosts[&Target::Local].generation;
        e.submit(submit(A));
        let late = log.ticket(|w| matches!(w, Write::Submit { .. }));
        e.host_event(HostEvent::Lost { generation, reason: "lost".into() });
        e.submit(Submission { answers: None, message: "new".into(), ..submit(A) });
        let conn = e.sessions[&A].connection().unwrap();
        assert_ne!(old, conn);
        assert!(e.queues[&A].validating());
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(_), .. }))));
        e.host_event(HostEvent::Ready { generation, facts: facts() });
        ack(&mut e, late);
        ready(&mut e);
        e.publish_one(A);
        let new = log.ticket(|w| matches!(w, Write::Submit { .. }));
        assert_ne!(late, new);
        e.host_event(HostEvent::Spawned { connection: conn, executable: "cli".into() });
        assert!(log.lines().is_empty());
        ack(&mut e, new);
        ack(&mut e, new);
        assert_eq!(log.lines(), vec![(conn, b"send".to_vec())]);
        assert!(matches!(&log.commands.lock().unwrap()[0].1,AgentCommand::Send{message,..} if message.as_str()=="new"));
    }
}

#[test]
fn review_signed_out_initial_read_does_not_block_manual_refresh() {
    let (mut e, log) = engine();
    log.hold_refresh.store(true, Ordering::Release);
    start(&mut e, &log, A, ProviderKind::Codex);
    event(&mut e, A, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None }));
    advance(&mut e, 60001);
    e.refresh_scope(e.sessions[&A].scope());
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
}

#[test]
fn review_uninitialized_claude_has_no_expired_quota_timer() {
    let (mut e, log) = engine();
    let old = start(&mut e, &log, A, ProviderKind::Claude);
    exit(&mut e, old);
    e.window = true;
    advance(&mut e, 300001);
    e.reconnect(A);
    let conn = e.sessions[&A].connection().unwrap();
    e.processes.get_mut(&conn).unwrap().executable = Some("cli".into());
    e.quotas();
    assert!(e.quota_deadline().is_none());
}

#[test]
fn review_detaching_unsent_open_does_not_exhaust_shared_codex() {
    let (mut e, log, conn) = shared_codex();
    e.call(conn, |_, out| out.write(Some(A), b"busy".to_vec()));
    open(&mut e, B, ProviderKind::Codex);
    for _ in 0..1030 {
        e.reconnect(B);
        assert_eq!(e.processes[&conn].normal.len(), 1);
        e.disconnect(B, DisconnectReason::Requested, String::new());
        assert!(e.processes[&conn].normal.is_empty());
    }
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn review_cancelled_interrupt_no_longer_owns_an_rpc() {
    let (mut e, _, conn) = shared_codex();
    e.call(conn, |a, out| {
        out.write(Some(A), b"busy".to_vec());
        a.line(3, br#"{"method":"turn/started","params":{"threadId":"thread-1","turn":{"id":"old","status":"inProgress"}}}"#, out);
    });
    e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::Interrupt { turn: "old".into() } });
    assert_eq!(e.processes[&conn].urgent.len(), 1);
    e.call(conn, |a, out| a.line(4, br#"{"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"old","status":"completed"}}}"#, out));
    e.written(conn, None);
    let before = e.sessions[&A].state.revision();
    e.call(conn, |a, out| a.line(5, br#"{"id":6,"error":{"message":"stale"}}"#, out));
    assert_eq!(e.sessions[&A].state.revision(), before);
}

#[test]
fn scrolling_coalesces_views_after_content_without_postponing_flush() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.tick();
    for (revision, block) in [(2, 1), (2, 2), (1, 3)] {
        let view = syntra_ui::model::ViewState { read_until: Some(syntra_core::transcript::BlockId(block)), ..Default::default() };
        e.effect(Effect::SaveView { session: A, at_revision: revision, view });
        advance(&mut e, 80);
    }
    let views = || {
        log.store
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(_, w)| match w {
                Write::Save(Effect::SaveView { at_revision, view, .. }) => Some((*at_revision, view.read_until.unwrap().0)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(views().is_empty());
    advance(&mut e, 10);
    assert_eq!(views(), [(2, 2)]);
    let writes = log.store.lock().unwrap();
    assert!(matches!(writes.last().unwrap().1, Write::Save(Effect::SaveView { .. })));
    assert!(writes.iter().any(|(_, w)| matches!(w, Write::Commit(_))));
    drop(writes);
    e.effect(Effect::SaveView { session: A, at_revision: 3, view: Default::default() });
    e.shutdown();
    assert!(matches!(log.store.lock().unwrap().last().unwrap().1, Write::Save(Effect::SaveView { at_revision: 3, .. })));
}

#[test]
fn hidden_text_batches_flush_on_visibility_or_control_events() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "one".into(), origin: TurnOrigin::Unknown });
    e.tick();
    let delta = || AgentEvent::TextDelta { key: "answer".into(), text: "x".into() };
    event(&mut e, A, delta());
    advance(&mut e, 63);
    assert!(e.sessions[&A].state.has_changes());
    advance(&mut e, 1);
    assert!(!e.sessions[&A].state.has_changes());
    event(&mut e, A, delta());
    e.visible.insert(A);
    advance(&mut e, 8);
    assert!(!e.sessions[&A].state.has_changes());
    e.visible.clear();
    event(&mut e, A, delta());
    event(&mut e, A, AgentEvent::TurnEnded { turn: "one".into(), outcome: TurnOutcome::Completed });
    advance(&mut e, 8);
    assert!(!e.sessions[&A].state.has_changes());
}

#[test]
fn an_unfinished_copy_is_not_added_as_an_ordinary_folder() {
    let folder = std::env::temp_dir().join(NativeId::unique().as_str());
    let (copy, admin) = (folder.join("copy"), folder.join("worktrees/copy"));
    std::fs::create_dir_all(copy.join("deep")).unwrap();
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(copy.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    let db = Arc::new(syntra_store::Store::open(folder.join("history.db")).unwrap());
    let (send, receive) = bounded(4);
    let mut library = crate::library::Library::new(db, &[], send).unwrap();
    let mut add = |path: &std::path::Path| {
        library.send(1, Write::Save(Effect::AddWorkspace { project: None, target: Target::Local, path: path.to_str().unwrap().into() })).unwrap();
        receive.recv_timeout(GRACE).unwrap().result
    };
    for path in [&copy, &copy.join("deep")] {
        assert!(add(path).unwrap_err().to_string().contains("Git has not finished this working copy"));
    }
    assert!(add(&folder).is_ok());
    std::fs::write(admin.join("index"), "").unwrap();
    let opened = |updates: Vec<Update>| updates.into_iter().find_map(|update| if let Update::WorkspaceAdded { workspace, .. } = update { Some(workspace) } else { None }).unwrap();
    let known = opened(add(&copy).unwrap());
    assert_eq!(opened(add(&copy).unwrap()), known);
    std::fs::remove_file(admin.join("index")).unwrap();
    assert!(add(&copy).unwrap_err().to_string().contains("Git has not finished this working copy"));
    std::fs::write(admin.join("index"), "").unwrap();
    assert_eq!(opened(add(&copy).unwrap()), known);
    std::fs::remove_dir_all(&copy).unwrap();
    assert_eq!(opened(add(&copy).unwrap()), known);
    drop(library);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn cancelling_a_copy_always_reports_one_result() {
    use syntra_core::command::Utility;
    let (mut e, log) = engine();
    let effect = |request, target| Effect::Utility { request, root: TargetPath { target, path: "/project".into() }, provider: ProviderKind::Claude, profile: Default::default(), operation: Utility::Worktree("copy".into()) };
    let results = |log: &Log| log.ui.lock().unwrap().iter().filter_map(|u| if let Update::Utility { request, result: Err(reason), .. } = u { Some((*request, reason.clone())) } else { None }).collect::<Vec<_>>();
    e.job(effect(1, Target::wsl("guid", "Ubuntu", "me")));
    assert!(results(&log).is_empty());
    e.cancel_utility(1);
    e.cancel_utility(1);
    assert_eq!(results(&log), [(1, syntra_core::git::COPY_CANCELLED.to_owned())]);
    e.job(effect(2, Target::Local));
    e.cancel_utility(2);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    let results = results(&log);
    assert_eq!(results.len(), 2);
    assert_eq!(results[1].0, 2);
}

#[test]
fn duplicate_thumbnail_requests_share_the_running_decode_but_allow_a_later_retry() {
    let (mut e, log) = engine();
    let preview = || Effect::DecodeImage { key: 1, target: Target::Local, base: "project".into(), source: ImageSource::Encoded { media_type: "image/gif".into(), bytes: GIF.into() }, max_side: 640 };
    for pass in 1..=2 {
        for _ in 0..50 {
            e.job(preview());
        }
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        assert_eq!(log.ui.lock().unwrap().iter().filter(|update| matches!(update, Update::Image { key: 1, image: Ok(_) })).count(), pass);
    }
}

#[cfg(windows)]
#[test]
fn auto_preview_respects_resolved_root() {
    let (mut e, log) = engine();
    e.job(Effect::DecodeImage { key: 1, target: Target::Local, base: "C:/Other".into(), source: ImageSource::Path("alias.png".into()), max_side: 128 });
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(log.reads.load(Ordering::Relaxed), 0);
}

#[cfg(windows)]
#[test]
fn pictures_of_a_project_opened_through_a_link_are_still_inside_it() {
    let (mut e, log) = engine();
    e.job(Effect::DecodeImage { key: 1, target: Target::Local, base: "C:/Linked".into(), source: ImageSource::Path("alias.png".into()), max_side: 128 });
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(log.reads.load(Ordering::Relaxed), 1);
}

#[cfg(windows)]
#[test]
fn case_is_not_proof_of_containment() {
    let (mut e, log) = engine();
    e.job(Effect::ResolveLink { request: 1, target: Target::Local, base: "C:/work".into(), link: "alias.png".into() });
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Link { link: syntra_ui::effect::ResolvedLink::File { outside: true, .. }, .. })));
}

#[test]
fn same_serial_is_scoped_to_the_chat_and_connection() {
    let (mut e, log) = engine();
    let ca = start(&mut e, &log, A, ProviderKind::Claude);
    let cb = start(&mut e, &log, B, ProviderKind::Claude);
    assert_ne!(ca, cb);
    for (chat, conn) in [(A, ca), (B, cb)] {
        event(&mut e, chat, AgentEvent::ApprovalRequested(question(conn)));
    }
    let answer = |session, connection, original| CommandEnvelope { session, connection, command: AgentCommand::ResolveApproval { id: question(original).id, option: "allow".into(), answers: Answers::default(), note: None } };
    e.command(answer(B, cb, ca));
    e.command(answer(B, ca, ca));
    assert!(log.commands.lock().unwrap().is_empty());
    e.command(answer(B, cb, cb));
    e.command(answer(B, cb, cb));
    e.command(answer(A, ca, ca));
    assert_eq!(log.commands.lock().unwrap().iter().map(|(chat, _)| *chat).collect::<Vec<_>>(), vec![B, A]);
}

#[test]
fn resume_failure_does_not_journal_a_bubble_or_clear_the_draft() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.external_id = Some("gone".into());
    m.facts = Some(Arc::new(facts()));
    e.open(m, Open::Resume("gone".into()));
    e.effect(Effect::Submit(submit(A)));
    ready(&mut e);
    assert_eq!(e.sessions[&A].state.transcript().len(), 0);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. } | Write::Save(Effect::EditSession { edit: SessionEdit::Queue(_), .. }))));
    e.disconnect(A, DisconnectReason::ProtocolError, String::new());
    assert!(log.lines().is_empty());
}

#[test]
fn replacing_missing_thread_requires_manual_send_after_durable_ack() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.external_id = Some("gone".into());
    m.facts = Some(Arc::new(facts()));
    Arc::make_mut(&mut m.history).issue = Some(DisconnectReason::MissingHistory);
    e.open(m, Open::Resume("gone".into()));
    e.effect(Effect::Reconnect { session: A });
    assert!(e.sessions[&A].connection().is_none());
    for _ in 0..2 {
        e.effect(Effect::Recover { session: A, restart: true });
    }
    assert_eq!(e.processes.len(), 1);
    let connection = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    assert_eq!(e.sessions[&A].meta.external_id, Some("gone".into()));
    e.effect(Effect::Submit(submit(A)));
    assert!(log.lines().is_empty());
    let ticket = log.ticket(|w| matches!(w, Write::History { boundary: Some(_), .. }));
    let published = || {
        log.ui
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                Update::Session(b) if b.session == A => Some(b.through),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let before = published();
    e.sessions.get_mut(&A).unwrap().state.note(1, "late notification");
    e.publish_one(A);
    assert_eq!(published(), before);
    ack(&mut e, ticket);
    let after = published();
    assert_eq!(after.len(), before.len() + 2);
    assert!(after.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(e.sessions[&A].meta.external_id, Some("thread-1".into()));
    assert!(e.sessions[&A].meta.history.issue.is_none());
    assert!(log.lines().is_empty());
    e.effect(Effect::Submit(submit(A)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
}

#[test]
fn changed_environment_never_classifies_an_unverified_history_as_deleted() {
    let (mut e, _) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.external_id = Some("gone".into());
    m.facts = Some(Arc::new(facts()));
    e.open(m, Open::Resume("gone".into()));
    e.effect(Effect::Submit(submit(A)));
    ready(&mut e);
    e.disconnect(A, DisconnectReason::MissingHistory, String::new());
    assert_eq!(e.sessions[&A].meta.history.issue, Some(DisconnectReason::HistoryUnverified));
    assert_eq!(e.sessions[&A].state.transcript().len(), 0);
    assert!(e.sessions[&A].resuming.is_none());
}

#[test]
fn test_adapter_explicitly_declares_unsupported_history() {
    assert!(matches!(Fake::history(),syntra_providers::history::Capability::Unsupported { reason } if !reason.is_empty()));
}

#[test]
fn manual_icon_supersedes_a_completed_background_result_and_archive_stops_checks() {
    use syntra_core::records::{Project, Workspace};
    let (mut e, log) = engine();
    let id = ProjectId::fresh();
    let dir = std::env::temp_dir().join(format!("syntra-race-{}", id.0));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("manual.gif");
    std::fs::write(&path, GIF).unwrap();
    std::fs::write(dir.join("icon.gif"), GIF).unwrap();
    let mut project =
        Project { id, name: "Test".into(), collapsed: false, archived: false, order: 1, icon_revision: 0, has_icon: false, workspaces: vec![Workspace { id: WorkspaceId::fresh(), root: TargetPath { target: Target::Local, path: dir.to_str().unwrap().into() } }] };
    e.icons.track(&project, e.now);
    e.window = true;
    e.now += Duration::from_secs(1);
    e.poll_icons();
    let automatic = e.pool.results.recv_timeout(GRACE).unwrap();
    e.effect(Effect::SetProjectIcon { project: id, source: Some(path.clone()) });
    e.completed(automatic);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    let writes = log.store.lock().unwrap();
    let [(ticket, Write::Icon { info: Some(info), .. })] = writes.as_slice() else { panic!() };
    assert!(info.manual && info.path == "manual.gif");
    let ticket = *ticket;
    drop(writes);
    e.ack(Ack { ticket, result: Ok(vec![]) });
    for archived in [true, false] {
        project.archived = archived;
        e.effect(Effect::SaveProject(project.clone()));
        let ticket = log.store.lock().unwrap().last().unwrap().0;
        e.ack(Ack { ticket, result: Ok(vec![]) });
        assert_eq!(e.icons.deadline().is_none(), archived);
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(dir.join("icon.gif")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

pub(crate) fn checkpoint_watcher(source: &std::path::Path, stage: impl FnOnce()) {
    use syntra_core::session::Change;
    use syntra_core::update::{Request as UpdateRequest, Failure};
    let (mut e, log) = engine();
    let owner = start(&mut e, &log, A, ProviderKind::Claude);
    let qwen = start(&mut e, &log, B, ProviderKind::Qwen);
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session: B, .. })));
    event(&mut e, B, AgentEvent::TurnStarted { turn: "qwen-update".into(), origin: TurnOrigin::Unknown });
    let watch = |e: &mut Engine| {
        let state = std::fs::read_to_string(source).unwrap();
        let status = match state.as_str() {
            "running" => WorkerStatus::Running,
            "completed" => WorkerStatus::Completed,
            _ => unreachable!(),
        };
        event(
            e,
            A,
            AgentEvent::WorkerUpserted(Worker {
                id: "ci-123".into(),
                run: 1,
                kind: WorkerKind::Task,
                parent: None,
                operation: None,
                title: "Pipeline #123".into(),
                role: None,
                status,
                started_ms: Some(1),
                ended_ms: (status == WorkerStatus::Completed).then_some(2),
                summary: None,
                output_path: None,
                can_stop: false,
                can_message: false,
            }),
        );
        e.publish(true);
    };
    let check = |e: &mut Engine, expected| {
        e.effect(Effect::Update(UpdateRequest::Restart));
        ack(e, log.ticket(|w| matches!(w, Write::Checkpoint)));
        assert!(matches!(log.ui.lock().unwrap().last(),Some(Update::RestartChecked(actual)) if *actual==expected));
        assert_eq!(e.sessions[&A].connection(), Some(owner));
        assert_eq!(e.sessions[&B].connection(), Some(qwen));
        assert_eq!(e.processes.len(), 2);
    };
    std::fs::write(source, "running").unwrap();
    watch(&mut e);
    stage();
    check(&mut e, Err(Failure::Busy));
    watch(&mut e);
    check(&mut e, Err(Failure::Busy));
    std::fs::write(source, "completed").unwrap();
    watch(&mut e);
    check(&mut e, Err(Failure::Busy));
    event(&mut e, B, AgentEvent::TurnEnded { turn: "qwen-update".into(), outcome: TurnOutcome::Completed });
    e.publish(true);
    check(&mut e, Ok(()));
    let events: Vec<_> = log
        .ui
        .lock()
        .unwrap()
        .iter()
        .filter_map(|u| {
            let Update::Session(batch) = u else { return None };
            batch.changes.iter().find_map(|c| {
                let Change::Workers(workers) = c else { return None };
                workers.get(&"ci-123".into()).map(|worker| worker.status)
            })
        })
        .collect();
    assert_eq!(events.iter().filter(|s| **s == WorkerStatus::Completed).count(), 1);
    assert_eq!(events.first(), Some(&WorkerStatus::Running));
    assert_eq!(events.last(), Some(&WorkerStatus::Completed));
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn qwen_vote_dropped_before_sending_can_be_answered_again_and_never_holds_the_turn() {
    const CHAT: &str = "12345678-1000-4000-8000-000000000001";
    const PROMPT: &str = "12345678-1000-4000-8000-000000000002";
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Qwen);
    let mut adapter = syntra_providers::qwen::QwenAdapter::new(conn, A, SessionSpec { open: Open::New { wanted: "local".into() }, ..e.sessions[&A].spec() });
    let cwd = e.sessions[&A].meta.root.path.to_string();
    let feed = |adapter: &mut syntra_providers::qwen::QwenAdapter, value: serde_json::Value| {
        let mut out = Outbox::default();
        adapter.line(1, value.to_string().as_bytes(), &mut out);
        out
    };
    adapter.started(0, &mut Outbox::default());
    feed(
        &mut adapter,
        serde_json::json!({"type":"ready","version":"0.36.0","capabilities":{"features":["non_blocking_prompt","session_events","session_prompt","session_context","caller_prompt_id","session_permission_vote","session_approval_mode_control","session_cancel","session_turn_status","session_status"]},"session":{
            "sessionId":CHAT,"workspaceCwd":cwd,"attached":false,"clientId":"local","models":{"currentModelId":"test","availableModels":[{"modelId":"test","name":"Example"}]},
            "modes":{"currentModeId":"default","availableModes":[{"id":"default"}]}}}),
    );
    let mut sent = Outbox::default();
    adapter.command(1, A, AgentCommand::Send { message: PROMPT.into(), text: "hello".into(), attachments: vec![], settings: ProviderSettings::default() }, &mut sent);
    let prompt: serde_json::Value = serde_json::from_slice(&sent.lines[0].bytes).unwrap();
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    let frame = |e: &mut Engine, value: serde_json::Value| e.call(conn, |a, out| a.line(2, value.to_string().as_bytes(), out));
    let event = |id: &str, name: &str, data: serde_json::Value| serde_json::json!({"type":"event","generation":"one","workspace":"work","id":id,"event":name,"data":{"type":name,"promptId":PROMPT,"data":data}});
    frame(&mut e, serde_json::json!({"type":"response","id":prompt["id"],"status":202,"body":{"promptId":PROMPT}}));
    frame(
        &mut e,
        event(
            "ask",
            "permission_request",
            serde_json::json!({"sessionId":CHAT,"requestId":"run","toolCall":{"toolCallId":"t","title":"ls","kind":"execute","rawInput":{"command":"ls","cwd":cwd}},"options":[{"optionId":"proceed_once","kind":"allow_once"},{"optionId":"cancel","kind":"reject_once"}]}),
        ),
    );
    let id = e.sessions[&A].state.status().approvals[0].request.id;
    let before = log.lines().len();
    e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::ResolveApproval { id, option: "proceed_once".into(), answers: Answers::default(), note: None } });
    assert!(e.sessions[&A].state.status().approvals[0].answered);
    e.settings.toggle_provider(ProviderKind::Qwen);
    ack(&mut e, receipt_ticket(&log));
    assert!(log.lines()[before..].iter().all(|(_, bytes)| !String::from_utf8_lossy(bytes).contains("/permission/")));
    assert!(!e.sessions[&A].state.status().approvals[0].answered);
    frame(&mut e, event("end", "turn_complete", serde_json::json!({"promptId":PROMPT,"sessionId":CHAT,"stopReason":"cancelled"})));
    assert!(e.sessions[&A].state.status().turn.is_none() && e.sessions[&A].state.status().approvals.is_empty());
}
