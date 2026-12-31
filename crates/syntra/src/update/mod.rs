mod install;
mod source;

use crate::runtime::{Runtime, ShutdownReport};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use install::Installation;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use syntra_core::update::{Failure, Obstacle, Phase, Request, Status, Step};
use syntra_gfx::diagnostics::event;
use syntra_gfx::shell::Waker;

const STARTUP_DELAY: Duration = Duration::from_secs(3);
const DAILY: u64 = 86400;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Automatic,
    Manual,
}

#[derive(Default, Serialize, Deserialize)]
struct Schedule {
    checked: Option<u64>,
    failures: u8,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Schedule {
    fn read(path: &Path) -> Self {
        fs::File::open(path).ok().and_then(|f| serde_json::from_reader::<_, Self>(f.take(512)).ok()).filter(|s| s.checked.is_none_or(|t| t <= now())).unwrap_or_default()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        let result = (|| {
            serde_json::to_writer(&mut file, self)?;
            file.flush()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }

    fn delay(&self, at: u64) -> Duration {
        let interval = match self.failures {
            0 => DAILY,
            n => (900u64 << (n - 1).min(7)).min(DAILY),
        };
        Duration::from_secs(self.checked.map_or(0, |t| interval.saturating_sub(at.saturating_sub(t))))
    }

    fn startup_delay(&self, at: u64) -> Duration {
        if self.failures == 0 {
            STARTUP_DELAY
        } else {
            self.delay(at).max(STARTUP_DELAY)
        }
    }

    fn record(&mut self, at: u64, ok: bool) {
        self.checked = Some(at);
        self.failures = if ok { 0 } else { self.failures.saturating_add(1) };
    }
}

#[derive(Default)]
struct Control {
    automatic: AtomicBool,
    active: Mutex<Option<(Mode, Arc<AtomicBool>)>>,
    stopped: AtomicBool,
}

impl Control {
    fn begin(&self, mode: Mode) -> Option<Arc<AtomicBool>> {
        let mut active = self.active.lock().ok()?;
        if active.is_some() || self.stopped.load(SeqCst) || mode == Mode::Automatic && !self.automatic.load(SeqCst) {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *active = Some((mode, cancel.clone()));
        Some(cancel)
    }

    fn finish(&self) {
        if let Ok(mut active) = self.active.lock() {
            *active = None;
        }
    }

    fn cancel(&self, automatic_only: bool) {
        if let Ok(active) = self.active.lock() {
            if let Some((mode, cancel)) = active.as_ref() {
                if !automatic_only || *mode == Mode::Automatic {
                    cancel.store(true, SeqCst);
                }
            }
        }
    }

    fn configure(&self, on: bool) {
        self.automatic.store(on, SeqCst);
        if !on {
            self.cancel(true);
        }
    }
}

enum Task {
    Connect(Arc<dyn Waker>),
    Configure,
    Run(Request, Arc<AtomicBool>, Option<String>),
}

fn staged_phase(cache: Option<&source::Cache>, request: Request) -> Phase {
    let scheduled = match request {
        Request::WhenSafe | Request::Install => true,
        Request::CancelPlan => false,
        _ => return Phase::Ready,
    };
    if !cache.is_some_and(|c| c.schedule(scheduled).is_ok()) {
        Phase::Failed(Failure::Save)
    } else if scheduled {
        Phase::Scheduled
    } else {
        Phase::Ready
    }
}

struct Candidate(PathBuf);

impl Drop for Candidate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct Updater {
    control: Arc<Control>,
    worker: JoinHandle<Option<(Installation, Candidate)>>,
    exit: Receiver<Runtime>,
}

pub struct Port {
    control: Arc<Control>,
    requests: Sender<Task>,
    events: Receiver<Status>,
    exit: Sender<Runtime>,
    pub(crate) status: Status,
    checking_exit: bool,
    interrupted: bool,
    pub(crate) restarting: bool,
    enabled: Option<bool>,
}

impl Port {
    pub(crate) fn configure(&mut self, on: bool, waker: &Arc<dyn Waker>) {
        if self.enabled == Some(on) {
            return;
        }
        self.control.configure(on);
        let task = if self.enabled.replace(on).is_none() { Task::Connect(waker.clone()) } else { Task::Configure };
        let _ = self.requests.try_send(task);
    }

    pub(crate) fn receive(&mut self) -> bool {
        let Ok(next) = self.events.try_recv() else { return false };
        self.status = next;
        true
    }

    pub(crate) fn request(&mut self, request: Request) {
        if self.checking_exit || self.restarting {
            return;
        }
        match request {
            Request::Cancel => self.control.cancel(false),
            Request::Restart | Request::KeepRunning | Request::StopAndUpdate | Request::ConfirmStop => {}
            _ => {
                let Some(cancel) = self.control.begin(Mode::Manual) else { return };
                let version = self.status.release.as_ref().map(|r| r.version.clone());
                if self.requests.try_send(Task::Run(request, cancel, version)).is_err() {
                    self.control.finish();
                    self.status.phase = Phase::Failed(Failure::Busy);
                }
            }
        }
    }

    pub(crate) fn prepare_restart(&mut self, busy: bool) -> bool {
        if self.checking_exit || self.restarting || !matches!(self.status.phase, Phase::Ready | Phase::RolledBack | Phase::Deferred | Phase::Scheduled | Phase::Failed(Failure::Save)) {
            return false;
        }
        if busy {
            event("update.blocked", 0);
            if self.status.phase != Phase::Scheduled {
                self.status.phase = Phase::Deferred;
            }
            return false;
        }
        event("update.checkpoint", 0);
        self.interrupted = false;
        self.checking_exit = true;
        true
    }

    pub(crate) fn interrupt_restart(&mut self) {
        if self.checking_exit {
            self.interrupted = true;
        }
        if self.restarting {
            self.restarting = false;
            self.status.phase = Phase::Deferred;
        }
    }

    pub(crate) fn checked(&mut self, result: Result<(), Failure>, busy: bool) {
        if !std::mem::take(&mut self.checking_exit) {
            return;
        }
        match result {
            Err(Failure::Busy) => {
                event("update.runtime_busy", 0);
                if self.status.phase != Phase::Scheduled {
                    self.status.phase = Phase::Deferred;
                }
            }
            Err(error) => self.status.phase = Phase::Failed(error),
            Ok(()) if busy || self.interrupted => {
                if self.status.phase != Phase::Scheduled {
                    self.status.phase = Phase::Deferred;
                }
            }
            Ok(()) => {
                event("update.eligible", 0);
                self.restarting = true;
            }
        }
    }

    pub(crate) fn shutdown(&self, runtime: Runtime) {
        let _ = self.exit.try_send(runtime);
    }
}

impl Updater {
    pub fn start(before_relaunch: impl FnOnce()) -> Result<(Self, Port), Failure> {
        let install = Installation::open(before_relaunch)?;
        let control = Arc::new(Control::default());
        let (requests, rx) = bounded(4);
        let (tx, events) = bounded(1);
        let (exit, finished) = bounded(1);
        let worker = Worker { control: control.clone(), rx, tx, stale: events.clone() };
        let worker = thread::Builder::new().name("syntra-updates".into()).spawn(move || worker.run(install)).map_err(|_| Failure::Io)?;
        let port = Port { control: control.clone(), requests, events, exit, status: Status::default(), checking_exit: false, interrupted: false, restarting: false, enabled: None };
        Ok((Self { worker, control, exit: finished }, port))
    }

    pub fn finish(self, window_ok: bool) -> Result<(), Failure> {
        self.control.stopped.store(true, SeqCst);
        self.control.cancel(false);
        let staged = self.worker.join().map_err(|_| Failure::Io)?;
        let Ok(runtime) = self.exit.try_recv() else { return Ok(()) };
        let closed = runtime.join().map_err(|_| Failure::Save).and_then(|report| closed_cleanly(window_ok, &report));
        let (installation, file) = staged.ok_or(Failure::Invalid)?;
        event("update.handoff", 0);
        hand_over(&installation, file, closed)
    }
}

fn closed_cleanly(window_ok: bool, report: &ShutdownReport) -> Result<(), Failure> {
    if !window_ok || !report.workspace_saved || !report.store_flushed {
        Err(Failure::Save)
    } else if report.truncated {
        Err(Failure::Output)
    } else if report.left_running != Some(0) {
        Err(Failure::Processes)
    } else {
        Ok(())
    }
}

fn hand_over(installation: &Installation, file: Candidate, closed: Result<(), Failure>) -> Result<(), Failure> {
    let Err(reason) = closed else { return installation.restart(&file.0) };
    drop(file);
    installation.reopen(reason)?;
    Err(reason)
}

struct Worker {
    control: Arc<Control>,
    rx: Receiver<Task>,
    tx: Sender<Status>,
    stale: Receiver<Status>,
}

impl Worker {
    fn notify(&self, status: &Status, waker: &dyn Waker) {
        let _ = self.stale.try_recv();
        if self.tx.try_send(status.clone()).is_ok() {
            waker.wake();
        }
    }

    fn run(self, mut install: Installation) -> Option<(Installation, Candidate)> {
        let Ok(Task::Connect(waker)) = self.rx.recv() else { return None };
        let mut status = Status::default();
        install.confirm();
        status.managed = install.managed();
        status.obstacle = install.obstacle();
        install.sweep();
        let path = crate::data_folder().map(|dir| dir.join("update-check.json"));
        let mut schedule = path.as_deref().map(Schedule::read).unwrap_or_default();
        status.checked = schedule.checked;
        let failed = install::failed();
        if let Some(reason) = failed {
            status.phase = Phase::Failed(reason);
        }
        let mut next = Instant::now() + schedule.startup_delay(now());
        let mut offer = None;
        let mut staged = None;
        let open_cache = || crate::data_folder().ok_or(Failure::Io).and_then(|folder| source::Cache::open(&folder));
        let mut cache = open_cache();
        if !status.managed && status.obstacle.is_none() {
            if let Ok(cache) = &cache {
                match cache.recover() {
                    Ok(Some((found, scheduled))) => {
                        event("update.recover", 0);
                        status.release = Some(found.release.clone());
                        let cancel = AtomicBool::new(false);
                        status.phase = match cache.stage(&install, &found, true, &cancel, &mut |_| {}) {
                            Ok(file) => {
                                staged = Some(file);
                                if failed.is_some() && cache.schedule(false).is_err() {
                                    syntra_gfx::diagnostics::warn("update_plan_reset");
                                }
                                match failed {
                                    Some(reason @ (Failure::Save | Failure::Processes | Failure::Output)) => Phase::Failed(reason),
                                    Some(_) => Phase::RolledBack,
                                    None if scheduled => Phase::Scheduled,
                                    None => Phase::Ready,
                                }
                            }
                            Err((Step::Download, Failure::Network)) => Phase::Available,
                            Err((step, error)) => Phase::Retry(step, error),
                        };
                        offer = Some(found);
                    }
                    Ok(None) => {}
                    Err(error) => status.phase = Phase::Failed(error),
                }
            }
        }
        self.notify(&status, waker.as_ref());
        while !self.control.stopped.load(SeqCst) {
            let auto = self.control.automatic.load(SeqCst) && !status.managed && status.obstacle.is_none() && staged.is_none() && !matches!(status.phase, Phase::Retry(..));
            let task = if auto { self.rx.recv_timeout(next.saturating_duration_since(Instant::now())) } else { self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            let (request, cancel) = match task {
                Ok(Task::Run(request, cancel, version)) => {
                    if matches!(request, Request::Install | Request::Download | Request::WhenSafe) && version.as_ref() != status.release.as_ref().map(|r| &r.version) {
                        self.control.finish();
                        self.notify(&status, waker.as_ref());
                        continue;
                    }
                    (request, cancel)
                }
                Ok(_) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let Some(cancel) = self.control.begin(Mode::Automatic) else { continue };
                    (Request::Check, cancel)
                }
            };
            if matches!(status.obstacle, Some(Obstacle::Replaced(_))) {
                if request == Request::Settle {
                    status.phase = match install.settle() {
                        Ok(()) => {
                            status.obstacle = None;
                            Phase::Idle
                        }
                        Err(error) => Phase::Failed(error),
                    };
                }
            } else if request == Request::Check && staged.is_none() {
                let previous = status.phase;
                status.phase = Phase::Checking;
                self.notify(&status, waker.as_ref());
                event("update.manifest", 0);
                let result = source::check(env!("CARGO_PKG_VERSION"), &cancel);
                if cancel.load(SeqCst) {
                    status.phase = previous;
                    next = Instant::now() + STARTUP_DELAY;
                } else {
                    schedule.record(now(), result.is_ok());
                    if let Some(path) = &path {
                        if schedule.save(path).is_err() {
                            syntra_gfx::diagnostics::warn("update_schedule_write");
                        }
                    }
                    status.checked = schedule.checked;
                    next = Instant::now() + schedule.delay(now());
                    status.phase = match result {
                        Ok(Some(found)) => {
                            status.release = Some(found.release.clone());
                            offer = Some(found);
                            Phase::Available
                        }
                        Ok(None) => {
                            offer = None;
                            status.release = None;
                            Phase::Current
                        }
                        Err(error) => {
                            offer = None;
                            status.release = None;
                            Phase::Failed(error)
                        }
                    };
                }
            } else if request == Request::Check {
                status.phase = Phase::Ready;
            } else if matches!(request, Request::Download | Request::Install) && !status.managed && staged.is_none() {
                if let Some(found) = &offer {
                    if cache.is_err() {
                        cache = open_cache();
                    }
                    let mut last = None;
                    let result = cache.as_ref().map_err(|&err| (Step::Download, err)).and_then(|cache| {
                        cache.stage(&install, found, false, &cancel, &mut |phase| {
                            if !matches!(phase, Phase::Downloading { .. }) || last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(80)) {
                                last = Some(Instant::now());
                                status.phase = phase;
                                self.notify(&status, waker.as_ref());
                            }
                        })
                    });
                    status.phase = if cancel.load(SeqCst) {
                        Phase::Available
                    } else {
                        match result {
                            Ok(file) => {
                                staged = Some(file);
                                staged_phase(cache.as_ref().ok(), request)
                            }
                            Err((step, error)) => Phase::Retry(step, error),
                        }
                    };
                }
            } else if matches!(request, Request::WhenSafe | Request::CancelPlan) && staged.is_some() {
                status.phase = staged_phase(cache.as_ref().ok(), request);
            }
            self.control.finish();
            self.notify(&status, waker.as_ref());
        }
        staged.map(|file| (install, file))
    }
}

#[cfg(test)]
mod tests;
