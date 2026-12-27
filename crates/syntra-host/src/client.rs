use crate::proto::*;
use syntra_core::{ids::NativeId, target::TargetFacts};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use std::{path::Path, process::Command, thread};

mod lines;
mod transport;
mod session;
pub(crate) use transport::Transport;
#[cfg(test)]
mod tests;

pub type Sink = Box<dyn Fn(HostEvent) + Send + Sync>;
pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(PartialEq)]
pub enum HostEvent {
    Ready(TargetFacts),
    Refused(HostError),
    Spawned { process: ProcessId, os_pid: u32, executable: String, cwd: String },
    SpawnFailed { process: ProcessId, error: HostError },
    Line { process: ProcessId, bytes: Vec<u8> },
    LineTooLong { process: ProcessId, shared: bool },
    Written { process: ProcessId, tag: NativeId },
    Exited { process: ProcessId, code: Option<i32>, signal: Option<i32>, stderr_tail: Vec<u8>, truncated: bool, cleanup: Cleanup },
    Reply { id: RequestId, result: Result<Reply, HostError> },
    Lost { reason: HostError },
    Drained { cleanup: Cleanup },
}

#[derive(Default, Clone)]
pub struct Generations(Arc<AtomicU64>);

impl Generations {
    pub fn next(&self, sink: Sink) -> Sink {
        let generation = self.0.fetch_add(1, Ordering::AcqRel) + 1;
        let current = self.0.clone();
        Box::new(move |event| {
            if current.load(Ordering::Acquire) == generation {
                sink(event)
            }
        })
    }
}

enum Action {
    Frame(ToHost),
    Line { process: ProcessId, line: Line },
    Upload { id: RequestId, frame: ToHost, bytes: Vec<u8> },
    Resume,
}

struct Line {
    bytes: Vec<u8>,
    sent: usize,
    written: usize,
    urgent: bool,
    tag: Option<NativeId>,
}

#[derive(Default)]
struct Slots {
    busy: [bool; 2],
    closed: bool,
}
#[derive(Default)]
struct Waiting {
    inputs: HashMap<ProcessId, Slots>,
    requests: HashSet<RequestId>,
    spawning: HashSet<ProcessId>,
    upload_bytes: usize,
    waker: Option<Waker>,
    closing: bool,
}

struct Shared {
    generation: AtomicU64,
    sink: Sink,
    waiting: Mutex<Waiting>,
    suspended: AtomicBool,
    paused: AtomicBool,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn emit(&self, event: HostEvent) {
        if self.generation.load(Ordering::Acquire) != 0 {
            (self.sink)(event);
            self.wake();
        }
    }
    fn wake(&self) {
        let waker = self.lock().waker.clone();
        if let Some(wake) = waker {
            wake()
        }
    }
}

struct Link {
    tx: Sender<Action>,
    abort: Sender<Option<Instant>>,
    shared: Arc<Shared>,
}
impl Drop for Link {
    fn drop(&mut self) {
        if !self.shared.lock().closing {
            self.shared.generation.store(0, Ordering::Release);
            let _ = self.abort.try_send(None);
        }
    }
}

#[derive(Clone)]
pub struct HostHandle(Arc<Link>);

static NEXT_PROCESS: AtomicU32 = AtomicU32::new(1);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn fits_frame(frame: &ToHost) -> bool {
    postcard::experimental::serialized_size(frame).is_ok_and(|size| size <= MAX_FRAME)
}

impl HostHandle {
    pub fn generation(&self) -> u64 {
        self.0.shared.generation.load(Ordering::Acquire)
    }
    pub fn disconnect(&self) {
        let _ = self.0.abort.try_send(None);
    }
    pub fn invalidate(&self) {
        self.0.shared.generation.store(0, Ordering::Release);
        let _ = self.0.abort.try_send(None);
    }
    pub fn set_waker(&self, wake: Waker) {
        self.0.shared.lock().waker = Some(wake)
    }
    pub fn pause_output(&self, paused: bool) -> bool {
        self.0.shared.paused.store(paused, Ordering::Release);
        paused || self.0.tx.try_send(Action::Resume).is_ok()
    }
    pub fn send(&self, msg: ToHost) -> bool {
        if !fits_frame(&msg) {
            return false;
        }
        let mut state = self.0.shared.lock();
        if state.closing || self.generation() == 0 {
            return false;
        }
        let request = if let ToHost::Request { id, .. } = &msg { Some(*id) } else { None };
        let spawn = if let ToHost::Spawn { process, .. } = &msg { Some(*process) } else { None };
        if request.is_some_and(|id| state.requests.contains(&id) || state.requests.len() >= 64) || spawn.is_some_and(|id| state.spawning.contains(&id) || state.inputs.contains_key(&id) || state.spawning.len() >= 64) {
            return false;
        }
        if let ToHost::Goodbye { grace_ms } = msg {
            let end = Instant::now() + Duration::from_millis(u64::from(grace_ms.min(2000)));
            state.closing = self.0.abort.try_send(Some(end)).is_ok();
            return state.closing;
        }
        let close = match &msg {
            ToHost::CloseStdin { process } | ToHost::Kill { process, .. } => Some(*process),
            _ => None,
        };
        if self.0.tx.try_send(Action::Frame(msg)).is_err() {
            return false;
        }
        if let Some(id) = request {
            state.requests.insert(id);
        }
        if let Some(id) = spawn {
            state.spawning.insert(id);
        }
        if let Some(slot) = close.and_then(|id| state.inputs.get_mut(&id)) {
            slot.closed = true;
        }
        true
    }
    pub fn spawn(&self, launch: Launch) -> ProcessId {
        let process = ProcessId(NEXT_PROCESS.fetch_add(1, Ordering::Relaxed));
        if !self.send(ToHost::Spawn { process, launch }) {
            self.0.shared.emit(HostEvent::SpawnFailed { process, error: busy() });
        }
        process
    }
    pub fn ready_for(&self, process: ProcessId) -> bool {
        self.ready_for_line(process, false)
    }
    pub fn ready_for_line(&self, process: ProcessId, urgent: bool) -> bool {
        let state = self.0.shared.lock();
        !state.closing && self.generation() != 0 && !self.0.shared.suspended.load(Ordering::Acquire) && state.inputs.get(&process).is_some_and(|s| !s.closed && !s.busy[urgent as usize])
    }
    pub fn write_line(&self, process: ProcessId, mut bytes: Vec<u8>, urgent: bool, tag: Option<NativeId>) -> bool {
        if bytes.len() > lines::LINE_LIMIT || self.0.shared.suspended.load(Ordering::Acquire) {
            return false;
        }
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        let mut state = self.0.shared.lock();
        if state.closing || self.generation() == 0 {
            return false;
        }
        let Some(slot) = state.inputs.get_mut(&process) else { return false };
        if slot.closed || slot.busy[urgent as usize] {
            return false;
        }
        let line = Line { bytes, sent: 0, written: 0, urgent, tag };
        if self.0.tx.try_send(Action::Line { process, line }).is_err() {
            return false;
        }
        slot.busy[urgent as usize] = true;
        true
    }
    pub fn request(&self, request: Request) -> RequestId {
        let id = RequestId(NEXT_REQUEST.fetch_add(1, Ordering::Relaxed));
        if !self.send(ToHost::Request { id, request }) {
            self.0.shared.emit(HostEvent::Reply { id, result: Err(busy()) });
        }
        id
    }
    pub fn upload(&self, path: impl Into<String>, bytes: Vec<u8>, create_new: bool) -> RequestId {
        let id = RequestId(NEXT_REQUEST.fetch_add(1, Ordering::Relaxed));
        let size = bytes.len();
        let frame = ToHost::Request { id, request: Request::Write { path: path.into(), size: size as u64, create_new } };
        let mut state = self.0.shared.lock();
        if !state.closing && self.generation() != 0 && state.upload_bytes.saturating_add(size) <= 64 << 20 && state.requests.len() < 64 && fits_frame(&frame) && self.0.tx.try_send(Action::Upload { id, frame, bytes }).is_ok() {
            state.requests.insert(id);
            state.upload_bytes += size;
        } else {
            drop(state);
            self.0.shared.emit(HostEvent::Reply { id, result: Err(busy()) });
        }
        id
    }
    pub fn shutdown(&self, grace: Duration) -> bool {
        self.send(ToHost::Goodbye { grace_ms: grace.as_millis().min(u32::MAX as u128) as u32 })
    }
}

fn busy() -> HostError {
    HostError::new(HostErrorKind::TooLarge, "host closed or queue full")
}

pub fn spawned(helper_path: impl AsRef<Path>, sink: Sink) -> Result<HostHandle, HostError> {
    let mut command = Command::new(helper_path.as_ref());
    command.arg("serve");
    connect(Transport::spawn(command)?, sink, |_| Ok(()))
}

pub(crate) fn connect(transport: Transport, sink: Sink, verify: impl FnOnce(&mut TargetFacts) -> Result<(), HostError> + Send + 'static) -> Result<HostHandle, HostError> {
    let (tx, rx) = bounded(128);
    let (abort, stop) = bounded(1);
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    let shared = Arc::new(Shared { generation: AtomicU64::new(generation), waiting: Mutex::default(), sink, suspended: AtomicBool::new(false), paused: AtomicBool::new(false) });
    let handle = HostHandle(Arc::new(Link { tx, abort, shared: shared.clone() }));
    thread::Builder::new().name("host-events".into()).spawn(move || {
        session::run(shared, transport, rx, stop, verify);
    })?;
    Ok(handle)
}
