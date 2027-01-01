use super::*;
use crossbeam_channel::{never, Select};
use lines::Lines;
use syntra_core::git::GitQuery;

const PERIOD: Duration = Duration::from_secs(5);

struct Heartbeat {
    last: Instant,
    next: Instant,
    nonce: u64,
    waiting: Option<u64>,
    missed: u8,
}

impl Heartbeat {
    fn new(now: Instant) -> Self {
        Self { last: now, next: now + PERIOD, nonce: 0, waiting: None, missed: 0 }
    }
    fn tick(&mut self, now: Instant, shared: &Shared) -> Result<Option<ToHost>, HostError> {
        if now.duration_since(self.last) > PERIOD * 2 {
            self.missed = 0;
            self.waiting = None;
            shared.suspended.store(true, Ordering::Release);
            self.next = now;
        }
        self.last = now;
        if now < self.next {
            return Ok(None);
        }
        self.next = now + PERIOD;
        if self.waiting.is_some() {
            self.missed += 1;
        }
        if self.missed >= 3 {
            return Err(HostError::new(HostErrorKind::Io, "host heartbeat timed out"));
        }
        self.nonce = self.nonce.wrapping_add(1);
        self.waiting = Some(self.nonce);
        Ok(Some(ToHost::Ping { nonce: self.nonce }))
    }
    fn pong(&mut self, nonce: u64, shared: &Shared) {
        if self.waiting == Some(nonce) {
            self.waiting = None;
            self.missed = 0;
            shared.suspended.store(false, Ordering::Release);
        }
    }
}

#[derive(Default)]
struct Input {
    lines: VecDeque<Line>,
    close: bool,
    killed: bool,
    returned: [u32; 2],
}

impl Line {
    fn chunk(&mut self) -> Option<Payload> {
        let available = self.bytes.get(self.sent..)?;
        let size = available.len().min(MAX_CHUNK).min(STDIN_WINDOW as usize - (self.sent - self.written));
        if size == 0 {
            return None;
        }
        let bytes = if size == self.bytes.len() { std::mem::take(&mut self.bytes) } else { available[..size].to_vec() };
        self.sent += size;
        if self.sent == self.bytes.len() {
            self.bytes = Vec::new();
        }
        Some(Payload(bytes))
    }
}

struct Upload {
    id: RequestId,
    bytes: Vec<u8>,
    offset: usize,
}

struct Session {
    shared: Arc<Shared>,
    inputs: HashMap<ProcessId, Input>,
    rotation: VecDeque<ProcessId>,
    lines: Lines,
    pending: VecDeque<ToHost>,
    uploads: VecDeque<Upload>,
    heartbeat: Heartbeat,
    closing: bool,
}

fn lost() -> HostError {
    HostError::new(HostErrorKind::Io, "host disconnected")
}

pub(super) fn run(shared: Arc<Shared>, transport: Transport, commands: Receiver<Action>, stop: Receiver<Option<Instant>>, verify: impl FnOnce(&mut TargetFacts) -> Result<(), HostError>) {
    let mut session = Session { shared: shared.clone(), inputs: HashMap::new(), rotation: VecDeque::new(), lines: Lines::default(), pending: VecDeque::new(), uploads: VecDeque::new(), heartbeat: Heartbeat::new(Instant::now()), closing: false };
    let handshake = crossbeam_channel::select! {
        recv(transport.rx)->msg=>match msg{
            Ok(FromHost::Welcome{mut facts})=>verify(&mut facts).map(|_|Some(facts)),
            _=>Err(transport.errors.try_recv().unwrap_or_else(|_|lost())),
        },
        recv(stop)->signal=>match signal {
            Ok(Some(_))=>Ok(None),
            _=>Err(HostError::cancelled()),
        },
        default(Duration::from_secs(15))=>Err(HostError::new(HostErrorKind::Io,"host handshake timed out")),
    };
    let event = match handshake {
        Ok(None) => HostEvent::Drained { cleanup: Cleanup::Complete },
        Ok(Some(facts)) => {
            shared.emit(HostEvent::Ready(facts));
            match session.drive(&transport, commands, stop) {
                Ok(cleanup) => HostEvent::Drained { cleanup },
                Err(reason) => HostEvent::Lost { reason: transport.errors.try_recv().unwrap_or(reason) },
            }
        }
        Err(reason) => HostEvent::Refused(reason),
    };
    let (requests, spawning) = {
        let mut state = shared.lock();
        state.closing = true;
        state.inputs.clear();
        (std::mem::take(&mut state.requests), std::mem::take(&mut state.spawning))
    };
    let unknown = || HostError::new(HostErrorKind::OutcomeUnknown, "connection closed before reply");
    for id in requests {
        shared.emit(HostEvent::Reply { id, result: Err(unknown()) })
    }
    for process in spawning {
        shared.emit(HostEvent::SpawnFailed { process, error: unknown() })
    }
    shared.emit(event);
    shared.generation.store(0, Ordering::Release);
}

impl Session {
    fn drive(&mut self, transport: &Transport, mut commands: Receiver<Action>, mut stop: Receiver<Option<Instant>>) -> Result<Cleanup, HostError> {
        let mut deadline = None;
        loop {
            if self.shared.generation.load(Ordering::Acquire) == 0 {
                return Err(lost());
            }
            if deadline.is_some_and(|end| Instant::now() >= end) {
                return Err(lost());
            }
            let active = !self.inputs.is_empty() && !self.closing;
            if active {
                if let Some(ping) = self.heartbeat.tick(Instant::now(), &self.shared)? {
                    self.pending.push_front(ping);
                }
            }
            if self.pending.is_empty() && !self.closing {
                if let Some(msg) = self.next() {
                    self.pending.push_back(msg)
                }
            }
            let mut select = Select::new();
            let cancel = select.recv(&stop);
            let receive = (self.pending.len() < 128).then(|| select.recv(&transport.rx));
            let command = (!self.closing && self.pending.len() < 64).then(|| select.recv(&commands));
            let suspended = self.shared.suspended.load(Ordering::Acquire);
            let position = self.pending.iter().position(|msg| !suspended || matches!(msg, ToHost::Ping { .. } | ToHost::Goodbye { .. } | ToHost::Cancel { .. } | ToHost::Kill { .. }));
            let sending = position.map(|_| select.send(&transport.tx));
            let until = if active { Some(self.heartbeat.next) } else { deadline };
            let op = if let Some(time) = until {
                match select.select_deadline(time) {
                    Ok(op) => op,
                    Err(_) if active => continue,
                    Err(_) => return Err(lost()),
                }
            } else {
                select.select()
            };
            let index = op.index();
            if index == cancel {
                match op.recv(&stop) {
                    Ok(None) => return Err(lost()),
                    Ok(Some(end)) => {
                        let now = Instant::now();
                        deadline = Some(end.max(now + Duration::from_secs(1)));
                        self.closing = true;
                        self.pending.clear();
                        self.pending.push_front(ToHost::Goodbye { grace_ms: end.saturating_duration_since(now).as_millis() as u32 });
                    }
                    Err(_) => stop = never(),
                }
            } else if Some(index) == receive {
                let msg = op.recv(&transport.rx).map_err(|_| lost())?;
                if let FromHost::Drained { cleanup } = msg {
                    return Ok(cleanup);
                }
                self.message(msg.for_version(transport.version.load(Ordering::Acquire)))?;
            } else if Some(index) == command {
                match op.recv(&commands) {
                    Ok(Action::Frame(ToHost::Spawn { process, ref launch } | ToHost::Probe { process, ref launch })) if launch.args.first().is_some_and(|arg| arg == "--syntra-qwen-http") && transport.version.load(Ordering::Acquire) < QWEN_VERSION => {
                        self.message(FromHost::SpawnFailed { process, error: HostError::new(HostErrorKind::Unsupported, "incompatible host protocol") })?;
                    }
                    Ok(Action::Frame(ToHost::Spawn { process, ref launch } | ToHost::Probe { process, ref launch })) if launch.opencode_native() && transport.version.load(Ordering::Acquire) < OPENCODE_VERSION => {
                        self.message(FromHost::SpawnFailed { process, error: HostError::new(HostErrorKind::Unsupported, "incompatible host protocol") })?;
                    }
                    Ok(Action::Frame(ToHost::Spawn { process, ref launch } | ToHost::Probe { process, ref launch })) if launch.kimi_login() && transport.version.load(Ordering::Acquire) < ACCESS_VERSION => {
                        self.message(FromHost::SpawnFailed { process, error: HostError::new(HostErrorKind::Unsupported, "incompatible host protocol") })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ProviderAccess { .. } | Request::ProviderHome { .. } | Request::ProviderLogout { .. } })) if transport.version.load(Ordering::Acquire) < ACCESS_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::LocalModels { .. } })) if transport.version.load(Ordering::Acquire) < LOCAL_MODELS_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::QwenHistory(_) })) if transport.version.load(Ordering::Acquire) < QWEN_HISTORY_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::CliVersion { .. } })) if transport.version.load(Ordering::Acquire) < CLI_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Spawn { process, ref launch } | ToHost::Probe { process, ref launch })) if launch.antigravity() && transport.version.load(Ordering::Acquire) < ANTIGRAVITY_VERSION => {
                        self.message(FromHost::SpawnFailed { process, error: HostError::new(HostErrorKind::Unsupported, "incompatible host protocol") })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, ref request })) if request.needs_antigravity() && transport.version.load(Ordering::Acquire) < ANTIGRAVITY_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Spawn { process, ref launch } | ToHost::Probe { process, ref launch })) if launch.zcode() && transport.version.load(Ordering::Acquire) < ZCODE_VERSION => {
                        self.message(FromHost::SpawnFailed { process, error: HostError::new(HostErrorKind::Unsupported, "incompatible host protocol") })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, ref request })) if request.needs_zcode() && transport.version.load(Ordering::Acquire) < ZCODE_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReadProfileImage { .. } })) if transport.version.load(Ordering::Acquire) < 11 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Profile images require host protocol 11")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request })) if request.needs_copies() && transport.version.load(Ordering::Acquire) < COPIES_VERSION => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "working copies require a newer host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReadGit { query: syntra_core::git::GitQuery::Since { .. } | syntra_core::git::GitQuery::Untracked { .. } | syntra_core::git::GitQuery::TurnStart, .. } }))
                        if transport.version.load(Ordering::Acquire) < 11 =>
                    {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Probe { process, launch })) if transport.version.load(Ordering::Acquire) < 11 => {
                        self.action(Action::Frame(ToHost::Spawn { process, launch }));
                    }
                    Ok(Action::Frame(ToHost::Request { id, ref request })) if transport.version.load(Ordering::Acquire) < 11 && request.requires_npm_protection() => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::InspectInstall(_) | Request::ReviewedInstall { .. } })) if transport.version.load(Ordering::Acquire) < 10 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Reviewed installation requires host protocol 10")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::Install { .. } })) if transport.version.load(Ordering::Acquire) < 9 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "CLI installation requires host protocol 9")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ProcessUsage })) if transport.version.load(Ordering::Acquire) < 8 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Process usage requires host protocol 8")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::Maintenance { .. } })) if transport.version.load(Ordering::Acquire) < 7 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "CLI maintenance requires host protocol 7")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReadImage { .. } })) if transport.version.load(Ordering::Acquire) < 6 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Image capture requires host protocol 6")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReviewEdit { .. } })) if transport.version.load(Ordering::Acquire) < 5 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "File review requires host protocol 5")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReadGit { query: GitQuery::ReviewTargets | GitQuery::ReviewBase, .. } })) if transport.version.load(Ordering::Acquire) < 11 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Review targets require host protocol 11")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::ReadGit { .. } })) if transport.version.load(Ordering::Acquire) < 4 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Git inspection requires host protocol 4")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::Utility { .. } })) if transport.version.load(Ordering::Acquire) < 3 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Commands require host protocol 3")) })?;
                    }
                    Ok(Action::Frame(ToHost::Request { id, request: Request::GitChanges { .. } })) if transport.version.load(Ordering::Acquire) < 2 => {
                        self.message(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "Git counters require host protocol 2")) })?;
                    }
                    Ok(action) => self.action(action),
                    Err(_) => commands = never(),
                }
            } else if Some(index) == sending {
                let frame = position.and_then(|i| self.pending.remove(i)).ok_or_else(lost)?;
                op.send(&transport.tx, frame).map_err(|_| lost())?;
            }
        }
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Frame(ToHost::CloseStdin { process }) => {
                if let Some(slot) = self.shared.lock().inputs.get_mut(&process) {
                    slot.closed = true;
                }
                if let Some(input) = self.inputs.get_mut(&process) {
                    input.close = true;
                } else {
                    self.pending.push_back(ToHost::CloseStdin { process });
                }
            }
            Action::Frame(frame) => {
                if let ToHost::Kill { process, .. } = frame {
                    if let Some(index) = self.pending.iter().position(|msg| msg.spawning() == Some(process)) {
                        self.pending.remove(index);
                        self.shared.lock().spawning.remove(&process);
                        self.shared.emit(HostEvent::SpawnFailed { process, error: HostError::cancelled() });
                        return;
                    }
                    if let Some(input) = self.inputs.get_mut(&process) {
                        input.killed = true;
                        self.pending.retain(|msg| !matches!(msg, ToHost::Stdin { process: id, .. } if *id == process));
                    }
                }
                if let ToHost::Cancel { id } = frame {
                    self.remove_upload(id);
                    self.pending.retain(|msg| !matches!(msg, ToHost::Upload { id: pending, .. } if *pending == id));
                    if let Some(index) = self.pending.iter().position(|msg| matches!(msg, ToHost::Request { id: pending, .. } if *pending == id)) {
                        self.pending.remove(index);
                        if self.shared.lock().requests.remove(&id) {
                            self.shared.emit(HostEvent::Reply { id, result: Err(HostError::cancelled()) });
                        }
                        return;
                    }
                }
                self.pending.push_back(frame);
            }
            Action::Line { process, line } => {
                if let Some(input) = self.inputs.get_mut(&process) {
                    if line.urgent && input.lines.front().is_some_and(|p| p.sent == 0) {
                        input.lines.push_front(line)
                    } else {
                        input.lines.push_back(line)
                    }
                }
            }
            Action::Upload { id, frame, bytes } => {
                self.pending.push_back(frame);
                if !bytes.is_empty() {
                    self.uploads.push_back(Upload { id, bytes, offset: 0 });
                }
            }
            Action::Resume => {}
        }
    }

    fn remove_upload(&mut self, id: RequestId) {
        if let Some(index) = self.uploads.iter().position(|u| u.id == id) {
            if let Some(u) = self.uploads.remove(index) {
                self.shared.lock().upload_bytes -= u.bytes.len();
            }
        }
    }

    fn next(&mut self) -> Option<ToHost> {
        if self.shared.suspended.load(Ordering::Acquire) {
            return None;
        }
        let paused = self.shared.paused.load(Ordering::Acquire);
        for _ in 0..self.rotation.len() {
            let process = self.rotation.pop_front()?;
            self.rotation.push_back(process);
            let input = self.inputs.get_mut(&process)?;
            if let Some(bytes) = input.lines.front_mut().filter(|_| !input.killed).and_then(Line::chunk) {
                return Some(ToHost::Stdin { process, bytes });
            }
            if !paused {
                for (i, pipe) in [Pipe::Stdout, Pipe::Stderr].into_iter().enumerate() {
                    let bytes = std::mem::take(&mut input.returned[i]);
                    if bytes != 0 {
                        return Some(ToHost::Credit { process, pipe, bytes });
                    }
                }
            }
            if !input.killed && input.lines.is_empty() && std::mem::take(&mut input.close) {
                return Some(ToHost::CloseStdin { process });
            }
        }
        let upload = self.uploads.front_mut()?;
        let offset = upload.offset;
        let end = (offset + MAX_CHUNK).min(upload.bytes.len());
        let id = upload.id;
        let bytes = Payload(upload.bytes[offset..end].to_vec());
        upload.offset = end;
        if end == upload.bytes.len() {
            self.remove_upload(id)
        }
        Some(ToHost::Upload { id, offset: offset as u64, bytes })
    }

    fn message(&mut self, msg: FromHost) -> Result<(), HostError> {
        let shared = &self.shared;
        match msg {
            FromHost::Welcome { .. } | FromHost::Drained { .. } => return Err(lost()),
            FromHost::Spawned { process, os_pid, executable, cwd } => {
                {
                    let mut state = shared.lock();
                    if !state.spawning.remove(&process) {
                        return Err(lost());
                    }
                    state.inputs.insert(process, Slots::default());
                }
                if self.inputs.is_empty() {
                    let now = Instant::now();
                    self.heartbeat.last = now;
                    self.heartbeat.next = now + PERIOD;
                }
                self.inputs.insert(process, Input::default());
                self.rotation.push_back(process);
                self.lines.open(process);
                shared.emit(HostEvent::Spawned { process, os_pid, executable, cwd });
            }
            FromHost::SpawnFailed { process, error } => {
                shared.lock().spawning.remove(&process);
                shared.emit(HostEvent::SpawnFailed { process, error });
            }
            FromHost::Output { process, pipe, bytes } => {
                if bytes.0.len() > MAX_CHUNK {
                    return Err(lost());
                }
                let input = self.inputs.get_mut(&process).ok_or_else(lost)?;
                let credit = &mut input.returned[usize::from(pipe == Pipe::Stderr)];
                *credit = credit.saturating_add(bytes.0.len() as u32);
                self.lines.output(process, pipe, &bytes.0, |event| {
                    if let HostEvent::LineTooLong { process, .. } = event {
                        if let Some(slot) = shared.lock().inputs.get_mut(&process) {
                            slot.closed = true;
                        }
                        if let Some(input) = self.inputs.get_mut(&process) {
                            input.killed = true;
                        }
                        self.pending.push_front(ToHost::Kill { process, grace_ms: 0 });
                    }
                    shared.emit(event)
                });
            }
            FromHost::StdinCredit { process, bytes } => {
                let Some(input) = self.inputs.get_mut(&process) else { return Ok(()) };
                if let Some(line) = input.lines.front_mut() {
                    if bytes as usize > line.sent - line.written {
                        return Err(lost());
                    }
                    line.written += bytes as usize;
                    if line.written == line.sent && line.bytes.is_empty() {
                        if let Some(line) = input.lines.pop_front() {
                            if let Some(slot) = shared.lock().inputs.get_mut(&process) {
                                slot.busy[line.urgent as usize] = false;
                            }
                            if let Some(tag) = line.tag {
                                shared.emit(HostEvent::Written { process, tag })
                            }
                        }
                    }
                }
            }
            FromHost::StdinClosed { process, .. } => {
                let unconfirmed = shared.lock().inputs.get_mut(&process).is_some_and(|slot| {
                    slot.closed = true;
                    slot.busy.contains(&true)
                });
                if let Some(input) = self.inputs.get_mut(&process) {
                    if unconfirmed && !input.killed && !self.closing {
                        input.killed = true;
                        self.pending.push_front(ToHost::Kill { process, grace_ms: 0 });
                    }
                    input.lines.clear();
                }
            }
            FromHost::Exited { process, code, signal, truncated, cleanup } => {
                shared.lock().inputs.remove(&process);
                let killed = self.inputs.remove(&process).is_some_and(|input| input.killed);
                let cut = truncated || killed || self.closing || signal.is_some();
                self.rotation.retain(|p| *p != process);
                if self.inputs.is_empty() {
                    self.heartbeat.waiting = None;
                    self.heartbeat.missed = 0;
                    shared.suspended.store(false, Ordering::Release);
                }
                let stderr_tail = self.lines.finish(process, cut, |event| shared.emit(event));
                shared.emit(HostEvent::Exited { process, code, signal, stderr_tail, truncated, cleanup });
            }
            FromHost::Pong { nonce } => self.heartbeat.pong(nonce, shared),
            FromHost::Reply { id, result } => {
                let pending = if matches!(result, Ok(Reply::InstallProgress(_))) {
                    self.shared.lock().requests.contains(&id)
                } else {
                    self.remove_upload(id);
                    self.shared.lock().requests.remove(&id)
                };
                if pending {
                    self.shared.emit(HostEvent::Reply { id, result });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
