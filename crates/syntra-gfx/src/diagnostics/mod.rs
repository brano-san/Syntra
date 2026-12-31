mod scroll;
mod writer;
mod journal;
static FAILED: AtomicBool = AtomicBool::new(false);
pub use scroll::Scroll;

use serde::Serialize;
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
    mpsc::{sync_channel, SyncSender},
};
use std::time::{Duration, Instant};
use std::thread::JoinHandle;

static LOG: OnceLock<Log> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static FRAME: AtomicU64 = AtomicU64::new(0);
static INPUT: AtomicU64 = AtomicU64::new(0);
static STATE: AtomicU8 = AtomicU8::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static FOLDER_FAILED: AtomicBool = AtomicBool::new(false);
static WAKER: OnceLock<std::sync::Arc<dyn crate::shell::Waker>> = OnceLock::new();
pub fn wake_with(waker: std::sync::Arc<dyn crate::shell::Waker>) {
    if LOG.get().is_some() {
        let _ = WAKER.set(waker);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Start,
    Stop,
    Incident,
    Export,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Saving,
    Saved,
    Error,
}

struct Log {
    start: Instant,
    hash: RandomState,
    writer: OnceLock<Option<Writer>>,
    folder: PathBuf,
}

#[derive(Serialize, Clone, Copy)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Kind {
    Input {
        source: &'static str,
        backlog: usize,
    },
    Frame {
        scale: f32,
        hz: f64,
        renderer: &'static str,
    },
    Span {
        stage: &'static str,
        elapsed_us: u64,
    },
    Transcript {
        view: u64,
        session: u64,
        #[serde(flatten)]
        stats: Transcript,
    },
    Submit,
    Display {
        present: u32,
        refresh: u32,
        sync: u32,
        qpc: i64,
    },
    Scroll {
        view: u64,
        session: u64,
        #[serde(flatten)]
        data: Scroll,
    },
    Worker {
        stage: &'static str,
        provider: &'static str,
        host: u64,
        session: u64,
        parent_turn: Option<u64>,
        child: u64,
        revision: u64,
    },
    Warning {
        code: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
    Incident,
}

#[derive(Serialize, Clone, Copy)]
struct Entry {
    us: u64,
    frame: u64,
    seq: u64,
    #[serde(flatten)]
    event: Kind,
}

enum Work {
    #[cfg(windows)]
    WindowFailed(i32),
    #[cfg(windows)]
    SessionEnding(SyncSender<()>),
    Entry(Entry),
    Log(journal::Line),
    Control(Command),
    Quit,
}

struct Writer {
    tx: SyncSender<Work>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Writer {
    fn start(folder: PathBuf) -> std::io::Result<Self> {
        let (tx, rx) = sync_channel(2048);
        let worker = std::thread::Builder::new().name("diagnostics".into()).spawn(move || writer::run(folder, rx))?;
        Ok(Self { tx, worker: Mutex::new(Some(worker)) })
    }
}

pub struct Recorder(());

impl Recorder {
    pub fn start(folder: PathBuf) -> std::io::Result<Self> {
        let log = Log { start: Instant::now(), hash: RandomState::new(), writer: OnceLock::new(), folder };
        LOG.set(log).map_err(|_| std::io::ErrorKind::AlreadyExists)?;
        event("app.start", 0);
        Ok(Self(()))
    }
    pub fn finish(self) {
        drop(self)
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(log) = LOG.get() {
            ACTIVE.store(false, Ordering::Relaxed);
            if let Some(writer) = log.writer.get_or_init(|| None) {
                let _ = writer.tx.send(Work::Quit);
                if let Some(worker) = writer.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = worker.join();
                }
            }
        }
    }
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}
pub fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}
pub fn journal_failed() -> bool {
    FAILED.load(Ordering::Acquire)
}
pub fn status() -> Status {
    match STATE.load(Ordering::Acquire) {
        1 => Status::Saving,
        2 => Status::Saved,
        3 => Status::Error,
        _ => Status::Idle,
    }
}
pub fn take_folder() -> Option<&'static std::path::Path> {
    OPEN.swap(false, Ordering::AcqRel).then(|| LOG.get().map(|log| log.folder.as_path())).flatten()
}
pub fn folder_opened(success: bool) {
    FOLDER_FAILED.store(!success, Ordering::Release)
}
pub fn folder_failed() -> bool {
    FOLDER_FAILED.load(Ordering::Acquire)
}
fn push(log: &Log, work: Work) -> bool {
    let writer = log.writer.get_or_init(|| match Writer::start(log.folder.clone()) {
        Ok(writer) => Some(writer),
        Err(error) => {
            eprintln!("Syntra: could not start diagnostics: {error}");
            FAILED.store(true, Ordering::Release);
            STATE.store(3, Ordering::Release);
            None
        }
    });
    if writer.as_ref().is_none_or(|writer| writer.tx.try_send(work).is_err()) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    true
}
impl Log {
    fn identifier(&self, id: u64) -> Option<u64> {
        (id != 0).then(|| self.hash.hash_one(id))
    }
    fn emit(&self, event: Kind) {
        push(self, Work::Entry(Entry { us: self.start.elapsed().as_micros() as u64, frame: FRAME.load(Ordering::Relaxed), seq: INPUT.load(Ordering::Relaxed), event }));
    }
}
pub fn command(cmd: Command) -> bool {
    let Some(log) = LOG.get() else { return false };
    if cmd == Command::Incident && !active() {
        return false;
    }
    if matches!(cmd, Command::Export | Command::Incident) {
        STATE.store(1, Ordering::Release)
    }
    if !push(log, Work::Control(cmd)) {
        if cmd == Command::Folder {
            folder_opened(false);
        } else {
            STATE.store(3, Ordering::Release);
        }
        return false;
    }
    if matches!(cmd, Command::Start | Command::Stop) {
        ACTIVE.store(cmd == Command::Start, Ordering::Relaxed)
    }
    true
}
pub fn slow(code: &'static str, id: u64, elapsed: std::time::Duration, threshold: u64, size: usize) {
    let elapsed = elapsed.as_millis() as u64;
    if let Some(log) = LOG.get().filter(|_| elapsed >= threshold) {
        push(log, Work::Log(journal::Line { code, warning: threshold > 0, id: log.identifier(id), elapsed, threshold, size, ..Default::default() }));
    }
}
pub fn event(code: &'static str, id: u64) {
    event_on_host(code, id, 0)
}
pub fn event_on_host(code: &'static str, id: u64, host: u64) {
    if let Some(log) = LOG.get() {
        push(log, Work::Log(journal::Line { code, id: log.identifier(id), host: log.identifier(host), ..Default::default() }));
    }
}
pub fn count(code: &'static str, id: u64, amount: usize) {
    if let Some(log) = LOG.get() {
        push(log, Work::Log(journal::Line { code, id: log.identifier(id), size: amount, ..Default::default() }));
    }
}
pub fn warn(code: &'static str) {
    warn_about(code, 0)
}
pub fn warn_about(code: &'static str, id: u64) {
    if let Some(log) = LOG.get() {
        log.emit(Kind::Warning { code, id: log.identifier(id) })
    }
}
#[cfg(windows)]
pub fn session_ending(until: Instant) {
    use std::sync::mpsc::TrySendError;
    let Some(writer) = LOG.get().and_then(|log| log.writer.get()).and_then(Option::as_ref) else { return };
    let (tx, rx) = sync_channel(1);
    let mut work = Work::SessionEnding(tx);
    loop {
        match writer.tx.try_send(work) {
            Ok(()) => {
                let _ = rx.recv_timeout(until.saturating_duration_since(Instant::now()));
                return;
            }
            Err(TrySendError::Full(pending)) if Instant::now() < until => {
                work = pending;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return,
        }
    }
}
#[cfg(windows)]
pub fn window_failed(hresult: i32) {
    if let Some(writer) = LOG.get().and_then(|log| log.writer.get()).and_then(Option::as_ref) {
        let _ = writer.tx.send(Work::WindowFailed(hresult));
    }
}
#[cfg(windows)]
pub fn take_interrupted() -> bool {
    INTERRUPTED.swap(false, Ordering::AcqRel)
}
fn record(event: Kind) {
    if let Some(log) = LOG.get() {
        log.emit(event)
    }
}

pub fn input(event: &crate::input::Event, backlog: usize) {
    if !active() {
        return;
    }
    use crate::input::Event::*;
    let source = match event {
        MouseMove { .. } => "move",
        MouseDown { .. } => "down",
        MouseUp { .. } => "up",
        Wheel { precise: true, .. } => "precision",
        Wheel { .. } => "wheel",
        Key { .. } => "key",
        Resized { .. } => "resize",
        ScaleChanged(_) => "scale",
        CaptureLost => "capture_lost",
        _ => return,
    };
    INPUT.fetch_add(1, Ordering::Relaxed);
    record(Kind::Input { source, backlog });
}
pub fn frame(scale: f32, hz: f64, renderer: &'static str) {
    if active() {
        FRAME.fetch_add(1, Ordering::Relaxed);
        record(Kind::Frame { scale, hz, renderer })
    }
}
pub fn submit() {
    if active() {
        record(Kind::Submit)
    }
}
pub fn display(present: u32, refresh: u32, sync: u32, qpc: i64) {
    if active() {
        record(Kind::Display { present, refresh, sync, qpc })
    }
}
pub fn worker(stage: &'static str, provider: &'static str, host: impl std::hash::Hash, session: u64, parent_turn: Option<&str>, child: &str, revision: u64) {
    if active() {
        if let Some(log) = LOG.get() {
            log.emit(Kind::Worker { stage, provider, host: log.hash.hash_one((2u8, host)), session: log.hash.hash_one((1u8, session)), parent_turn: parent_turn.map(|turn| log.hash.hash_one((3u8, turn))), child: log.hash.hash_one((4u8, child)), revision });
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Transcript {
    pub visible_messages: usize,
    pub visible_text: usize,
    pub missing_text: usize,
    pub layout_hits: usize,
    pub layout_misses: usize,
    pub layout_bytes: usize,
    pub glyph_misses: usize,
    pub pending_jobs: usize,
    pub movement_px: f64,
    pub prep_us: u64,
    pub invalidation: &'static str,
}

pub fn transcript(view: u64, session: u64, stats: Transcript) {
    if let Some(log) = LOG.get() {
        log.emit(Kind::Transcript { view: log.hash.hash_one((0u8, view)), session: log.hash.hash_one((1u8, session)), stats });
    }
}
pub fn scroll(view: u64, session: u64, data: impl FnOnce() -> Scroll) {
    if active() {
        if let Some(log) = LOG.get() {
            log.emit(Kind::Scroll { view: log.hash.hash_one((0u8, view)), session: log.hash.hash_one((1u8, session)), data: data() });
        }
    }
}
#[must_use]
pub struct Span(&'static str, Option<Instant>, usize);
pub fn span(stage: &'static str) -> Span {
    workload(stage, 0)
}
pub fn workload(stage: &'static str, size: usize) -> Span {
    Span(stage, (active() || LOG.get().is_some() && matches!(stage, "prepare" | "gpu_upload" | "storage" | "image_decode" | "history.scan" | "history.load" | "startup" | "provider.probe" | "wsl.connect")).then(Instant::now), size)
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            let elapsed = start.elapsed();
            if active() {
                record(Kind::Span { stage: self.0, elapsed_us: elapsed.as_micros() as u64 });
            }
            let threshold = match self.0 {
                "prepare" | "gpu_upload" => 32,
                "provider.probe" | "wsl.connect" => 1000,
                _ => 100,
            };
            slow(self.0, 0, elapsed, threshold, self.2);
        }
    }
}

#[cfg(test)]
mod tests;
