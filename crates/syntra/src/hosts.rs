use crate::runtime::Cancellation;
use crate::runtime::ports::{Error, HostCommand, HostEvent, HostPort, Result};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use syntra_core::ids::{ConnectionId, NativeId};
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::InstallProgress;
use syntra_core::target::Target;
use syntra_host::client::{HostEvent as Event, HostHandle, Sink};
use syntra_host::local;
use syntra_host::proto::{Cleanup, HostError, Launch, ProcessId, Program, Reply, Request, RequestId, ToHost};
use syntra_providers::LaunchPlan;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const REPLY_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
const COPY_WAIT: Duration = Duration::from_secs(2160);
const STOP_WAIT: Duration = Duration::from_secs(120);
fn wire_tag(tag: Option<NativeId>) -> NativeId {
    tag.map_or_else(|| NativeId::from(""), |tag| format!("+{}", tag.as_str()).into())
}

fn message_tag(tag: NativeId) -> Option<NativeId> {
    tag.as_str().strip_prefix('+').map(NativeId::from)
}

type Outcome = std::result::Result<Reply, HostError>;

#[derive(Default)]
struct Replies {
    waiting: HashMap<RequestId, Sender<Outcome>>,
    early: HashMap<RequestId, Outcome>,
    progress: HashMap<RequestId, Vec<InstallProgress>>,
    closed: bool,
}

#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Replies>>);

impl Requests {
    fn complete(&self, id: RequestId, outcome: Outcome) {
        let mut replies = held(&self.0);
        if replies.closed {
            return;
        }
        if let Ok(Reply::InstallProgress(event)) = outcome {
            if let Some(waiting) = replies.waiting.get(&id) {
                if waiting.capacity().is_some_and(|capacity| waiting.len() + 1 < capacity) {
                    let _ = waiting.try_send(Ok(Reply::InstallProgress(event)));
                }
            } else {
                let progress = replies.progress.entry(id).or_default();
                if progress.len() < InstallProgress::LIMIT {
                    progress.push(event);
                }
            }
            return;
        }
        match replies.waiting.remove(&id) {
            Some(sender) => drop(sender.try_send(outcome)),
            None => drop(replies.early.insert(id, outcome)),
        }
    }

    fn expect(&self, id: RequestId) -> Receiver<Outcome> {
        self.register(id, false)
    }

    fn register(&self, id: RequestId, installer: bool) -> Receiver<Outcome> {
        let (sender, receiver) = bounded(if installer { InstallProgress::LIMIT + 1 } else { 1 });
        let mut replies = held(&self.0);
        if let Some(events) = replies.progress.remove(&id).filter(|_| installer) {
            for event in events {
                let _ = sender.try_send(Ok(Reply::InstallProgress(event)));
            }
        }
        match replies.early.remove(&id) {
            Some(outcome) => drop(sender.try_send(outcome)),
            None if replies.closed => drop(sender.try_send(Err(unknown()))),
            None => drop(replies.waiting.insert(id, sender)),
        }
        receiver
    }

    fn close(&self) {
        let mut replies = held(&self.0);
        replies.closed = true;
        for (_, waiting) in replies.waiting.drain() {
            let _ = waiting.try_send(Err(unknown()));
        }
    }
}

fn unknown() -> HostError {
    HostError { kind: syntra_host::proto::HostErrorKind::OutcomeUnknown, message: syntra_core::phrase!("Connection lost before confirmation", "Связь потеряна до подтверждения").into() }
}

struct Link {
    active: bool,
    cancelled: Arc<AtomicBool>,
    target: Target,
    handle: Option<HostHandle>,
    home: String,
    requests: Requests,
    processes: HashMap<ConnectionId, (ProcessId, ProviderKind)>,
}

impl Link {
    fn connection(&self, process: ProcessId) -> Option<ConnectionId> {
        self.processes.iter().find(|(_, known)| known.0 == process).map(|(connection, _)| *connection)
    }
}

struct Files {
    handle: HostHandle,
    requests: Requests,
}

struct Shared {
    links: Mutex<HashMap<ConnectionId, Link>>,
    files: Mutex<Option<Files>>,
    events: Sender<HostEvent>,
    paused: AtomicBool,
    next: AtomicU32,
}

#[derive(Clone)]
pub struct Hosts(Arc<Shared>);

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start(target: &Target, sink: Sink, _cancelled: &AtomicBool) -> std::result::Result<HostHandle, HostError> {
    match target {
        Target::Local => local::start(sink),
        #[cfg(windows)]
        Target::Wsl(wsl) => {
            let path = syntra_host::wsl::install_cancellable(wsl, crate::helper::bytes()?, &crate::helper::sha256()?, _cancelled)?;
            syntra_host::wsl::start(wsl, &path, sink)
        }
        #[cfg(not(windows))]
        Target::Wsl(_) => Err(HostError { kind: syntra_host::proto::HostErrorKind::Unsupported, message: "WSL targets exist only on Windows".into() }),
    }
}

impl Shared {
    fn emit(&self, event: HostEvent) {
        let _ = self.events.send(event);
    }

    fn forget(&self, generation: ConnectionId) -> Option<Link> {
        let link = held(&self.links).remove(&generation)?;
        link.cancelled.store(true, Ordering::Release);
        link.requests.close();
        Some(link)
    }

    fn connection(&self, generation: ConnectionId, process: ProcessId, finished: bool) -> Option<ConnectionId> {
        let mut links = held(&self.links);
        let link = links.get_mut(&generation)?;
        let connection = link.connection(process)?;
        if finished {
            link.processes.remove(&connection);
        }
        Some(connection)
    }

    fn receive(&self, generation: ConnectionId, requests: &Requests, event: Event) {
        let connection = |process, finished| self.connection(generation, process, finished);
        let translated = match event {
            Event::Ready(facts) => {
                let mut links = held(&self.links);
                let Some(link) = links.get_mut(&generation) else { return };
                let Some(handle) = &link.handle else { return };
                handle.pause_output(self.paused.load(Ordering::Acquire));
                link.home.clone_from(&facts.home);
                drop(links);
                Some(HostEvent::Ready { generation, facts })
            }
            Event::Refused(error) => self.forget(generation).map(|_| HostEvent::Refused { generation, error }),
            Event::Lost { reason } => self.forget(generation).map(|_| HostEvent::Lost { generation, reason: reason.to_string() }),
            Event::Drained { cleanup } => self.forget(generation).map(|_| HostEvent::Drained { generation, cleanup }),
            Event::Reply { id, result } => {
                requests.complete(id, result);
                None
            }
            Event::Spawned { process, executable, .. } => connection(process, false).map(|connection| HostEvent::Spawned { connection, executable }),
            Event::SpawnFailed { process, error } => connection(process, true).map(|connection| HostEvent::SpawnFailed { connection, error }),
            Event::Line { process, bytes } => connection(process, false).map(|connection| HostEvent::Line { connection, bytes }),
            Event::LineTooLong { process, shared } => connection(process, false).map(|connection| HostEvent::LineTooLong { connection, shared }),
            Event::Written { process, tag } => connection(process, false).map(|connection| HostEvent::Written { connection, tag: message_tag(tag) }),
            Event::Exited { process, code, signal, stderr_tail, truncated, cleanup } => connection(process, true).map(|connection| HostEvent::Exited { connection, code, signal, stderr_tail: String::from_utf8_lossy(&stderr_tail).into_owned(), truncated, cleanup }),
        };
        if let Some(event) = translated {
            self.emit(event);
        }
    }
}

impl Hosts {
    pub fn new(events: Sender<HostEvent>) -> Self {
        Self(Arc::new(Shared { links: Mutex::default(), files: Mutex::default(), events, paused: AtomicBool::new(false), next: AtomicU32::new(1) }))
    }

    fn connect(&self, target: Target, generation: ConnectionId) -> Result<()> {
        let requests = Requests::default();
        let cancelled = Arc::<AtomicBool>::default();
        let link = Link { active: false, cancelled: cancelled.clone(), target: target.clone(), handle: None, home: String::new(), requests: requests.clone(), processes: HashMap::new() };
        held(&self.0.links).insert(generation, link);
        let shared = self.0.clone();
        let spawned = thread::Builder::new().name("host-connect".into()).spawn(move || {
            let started = Arc::new(Mutex::new(()));
            let slot = held(&started);
            let receiver = Arc::downgrade(&shared);
            let known = started.clone();
            let sink: Sink = Box::new(move |event| {
                drop(held(&known));
                if let Some(receiver) = receiver.upgrade() {
                    receiver.receive(generation, &requests, event);
                }
            });
            let result = start(&target, sink, &cancelled);
            if let Ok(handle) = &result {
                if let Some(link) = held(&shared.links).get_mut(&generation) {
                    link.handle = Some(handle.clone());
                } else {
                    handle.invalidate();
                }
            }
            drop(slot);
            match result {
                Ok(_) => {}
                Err(error) => {
                    if shared.forget(generation).is_some() {
                        shared.emit(HostEvent::Refused { generation, error });
                    }
                }
            }
        });
        if let Err(error) = spawned {
            self.0.forget(generation);
            return Err(Error::from(error));
        }
        Ok(())
    }

    fn launch(&self, generation: ConnectionId, connection: ConnectionId, provider: ProviderKind, plan: LaunchPlan, refresh_path: bool) -> Result<()> {
        syntra_gfx::diagnostics::event_on_host("provider.launch", connection.0, generation.0);
        let mut links = held(&self.0.links);
        let link = links.get_mut(&generation).ok_or(Error::Closed)?;
        let handle = link.handle.as_ref().ok_or(Error::Closed)?;
        let process = ProcessId(self.0.next.fetch_add(1, Ordering::Relaxed));
        let cwd = if plan.cwd.is_empty() { link.home.clone() } else { plan.cwd };
        let launch = Launch { program: Program::Named(plan.program), args: plan.args, cwd, env: plan.env };
        let frame = if refresh_path { ToHost::Probe { process, launch } } else { ToHost::Spawn { process, launch } };
        if !handle.send(frame) {
            return Err(Error::Busy);
        }
        link.processes.insert(connection, (process, provider));
        Ok(())
    }

    fn with_process<T>(&self, connection: ConnectionId, act: impl FnOnce(&HostHandle, ProcessId) -> T) -> Option<T> {
        let links = held(&self.0.links);
        links.values().find_map(|link| Some((link.handle.as_ref()?, link.processes.get(&connection)?.0))).map(|(handle, process)| act(handle, process))
    }

    fn files(&self) -> Result<(HostHandle, Requests)> {
        let mut files = held(&self.0.files);
        if let Some(open) = files.as_ref().filter(|open| open.handle.generation() != 0) {
            return Ok((open.handle.clone(), open.requests.clone()));
        }
        let requests = Requests::default();
        let replies = requests.clone();
        let sink: Sink = Box::new(move |event| match event {
            Event::Reply { id, result } => replies.complete(id, result),
            Event::Lost { .. } | Event::Refused(_) | Event::Drained { .. } => replies.close(),
            _ => {}
        });
        let handle = start(&Target::Local, sink, &AtomicBool::new(false)).map_err(Error::Host)?;
        *files = Some(Files { handle: handle.clone(), requests: requests.clone() });
        Ok((handle, requests))
    }

    fn reach(&self, target: &Target) -> Result<(HostHandle, Requests)> {
        let connected = held(&self.0.links).values().filter(|link| link.active && link.target == *target).find_map(|link| Some((link.handle.clone()?, link.requests.clone())));
        match connected {
            Some(found) => Ok(found),
            None if target.is_local() => self.files(),
            None => Err(Error::Service(syntra_core::phrase!("This WSL target is not connected", "Эта цель WSL не подключена").into())),
        }
    }

    fn settle(handle: &HostHandle, id: RequestId, reply: &Receiver<Outcome>, cancel: &Cancellation, timeout: Duration) -> Result<Reply> {
        let mut deadline = Instant::now() + timeout;
        let mut cancelled = false;
        loop {
            match reply.recv_timeout(POLL) {
                Ok(Err(error)) if cancelled && error == HostError::cancelled() => return Err(Error::Cancelled),
                Ok(outcome) => return outcome.map_err(Error::Host),
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    if !cancelled {
                        handle.send(ToHost::Cancel { id });
                    }
                    return Err(Error::Host(unknown()));
                }
                Err(RecvTimeoutError::Timeout) if handle.generation() == 0 => return Err(Error::Closed),
                Err(RecvTimeoutError::Timeout) => {
                    if !cancelled && cancel.check().is_err() {
                        cancelled = true;
                        deadline = Instant::now() + STOP_WAIT;
                        if !handle.send(ToHost::Cancel { id }) {
                            return Err(Error::Host(unknown()));
                        }
                    }
                }
            }
        }
    }

    fn wait(handle: &HostHandle, id: RequestId, reply: &Receiver<Outcome>, cancel: &Cancellation, timeout: Duration, progress: &mut dyn FnMut(InstallProgress)) -> Result<Reply> {
        let deadline = Instant::now() + timeout;
        loop {
            match reply.recv_timeout(POLL) {
                Ok(Ok(Reply::InstallProgress(event))) => progress(event),
                Ok(outcome) => return outcome.map_err(Error::Host),
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
                Err(RecvTimeoutError::Timeout) => {
                    let stopped = cancel.check();
                    if stopped.is_err() || Instant::now() >= deadline {
                        handle.send(ToHost::Cancel { id });
                        return Err(stopped.err().unwrap_or(Error::Cancelled));
                    }
                    if handle.generation() == 0 {
                        return Err(Error::Closed);
                    }
                }
            }
        }
    }

    pub fn home(&self, target: &Target) -> Result<String> {
        held(&self.0.links).values().find(|link| link.active && link.target == *target).map(|link| link.home.clone()).ok_or(Error::Closed)
    }

    pub fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply> {
        self.request_progress(target, request, cancel, &mut |_| {})
    }

    pub fn request_progress(&self, target: &Target, request: Request, cancel: &Cancellation, progress: &mut dyn FnMut(InstallProgress)) -> Result<Reply> {
        cancel.check()?;
        let installer = matches!(request, Request::ReviewedInstall { .. });
        let (handle, requests) = self.reach(target)?;
        let timeout = Self::request_timeout(&request);
        let copies = matches!(&request, Request::Utility { operation, .. } if operation.creates_copy());
        let id = handle.request(request);
        if copies {
            return Self::settle(&handle, id, &requests.expect(id), cancel, COPY_WAIT);
        }
        Self::wait(&handle, id, &requests.register(id, installer), cancel, timeout, progress)
    }

    fn request_timeout(request: &Request) -> Duration {
        match request {
            Request::LocalModels { task, .. } => task.operation_timeout() + REPLY_WAIT,
            Request::Utility { operation: syntra_core::command::Utility::Cloud { .. }, .. } => Duration::from_secs(610),
            request if request.requires_npm_protection() || matches!(request, Request::ReviewedInstall { installer: syntra_core::maintenance::Installer::Npm, .. }) => syntra_core::maintenance::NPM_STAGE_TIMEOUT + Duration::from_secs(120),
            Request::ReviewedInstall { installer, provider, .. } => installer.limit(*provider) + Duration::from_secs(60),
            Request::Maintenance { provider, install: Some(_), .. } => provider.update_limit() + Duration::from_secs(120),
            Request::Maintenance { .. } | Request::Install { .. } => Duration::from_secs(240),
            _ => REPLY_WAIT,
        }
    }

    pub fn upload(&self, target: &Target, path: String, bytes: Vec<u8>, create_new: bool, cancel: &Cancellation) -> Result<Reply> {
        cancel.check()?;
        let (handle, requests) = self.reach(target)?;
        let id = handle.upload(path, bytes, create_new);
        Self::wait(&handle, id, &requests.expect(id), cancel, REPLY_WAIT, &mut |_| {})
    }
}

impl HostPort for Hosts {
    fn activate(&mut self, generation: ConnectionId) {
        if let Some(link) = held(&self.0.links).get_mut(&generation) {
            link.active = true;
        }
    }
    fn abort(&mut self, generation: ConnectionId) {
        if let Some(handle) = self.0.forget(generation).and_then(|link| link.handle) {
            handle.invalidate();
        }
    }
    fn send(&mut self, command: HostCommand) -> Result<()> {
        match command {
            HostCommand::Connect { target, generation } => self.connect(target, generation),
            HostCommand::Spawn { generation, connection, provider, launch, refresh_path } => self.launch(generation, connection, provider, launch, refresh_path),
            HostCommand::RefreshPath { generation, launch } => {
                let links = held(&self.0.links);
                let link = links.get(&generation).filter(|link| link.active).ok_or(Error::Closed)?;
                let handle = link.handle.as_ref().ok_or(Error::Closed)?;
                let launch = Launch { program: Program::Named(launch.program), args: Vec::new(), cwd: link.home.clone(), env: launch.env };
                let id = handle.request(Request::Resolve { launch });
                drop(link.requests.expect(id));
                Ok(())
            }
            HostCommand::Write { connection, bytes, urgent, tag } => {
                let tag = Some(wire_tag(tag));
                self.with_process(connection, |handle, process| handle.write_line(process, bytes, urgent, tag)).filter(|sent| *sent).map(|_| ()).ok_or(Error::Busy)
            }
            HostCommand::StdoutCredit(open) => {
                self.0.paused.store(!open, Ordering::Release);
                for handle in held(&self.0.links).values().filter_map(|link| link.handle.as_ref()) {
                    handle.pause_output(!open);
                }
                Ok(())
            }
            HostCommand::Kill { connection, grace } => {
                if self.with_process(connection, |handle, process| {
                    let sent = handle.send(ToHost::Kill { process, grace_ms: grace.as_millis() as u32 });
                    if !sent {
                        handle.disconnect();
                    }
                    sent
                }) == Some(false)
                {
                    return Err(Error::Busy);
                }
                Ok(())
            }
            HostCommand::Shutdown { generation, deadline } => {
                let handle = {
                    let mut links = held(&self.0.links);
                    let link = links.get_mut(&generation).ok_or(Error::Closed)?;
                    let was_active = link.active;
                    link.active = false;
                    link.cancelled.store(true, Ordering::Release);
                    if !was_active {
                        let link = links.remove(&generation).ok_or(Error::Closed)?;
                        link.requests.close();
                        if let Some(handle) = link.handle {
                            handle.invalidate();
                        }
                        None
                    } else {
                        link.handle.clone()
                    }
                };
                match handle {
                    Some(handle) if handle.shutdown(deadline.saturating_duration_since(Instant::now())) => Ok(()),
                    Some(handle) => {
                        handle.invalidate();
                        self.0.forget(generation);
                        Err(Error::Closed)
                    }
                    None => {
                        self.0.forget(generation);
                        self.0.events.try_send(HostEvent::Drained { generation, cleanup: Cleanup::Complete }).map_err(|_| Error::Busy)
                    }
                }
            }
        }
    }
}

pub(crate) mod monitor;
#[cfg(test)]
mod tests;
