use super::*;
use crate::account;
use crate::process::{Exit, Tree};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};
mod opencode;
mod qwen_bridge;
#[cfg(test)]
mod tests;

const SETTLING_TIME: Duration = Duration::from_secs(10);

struct Window {
    remaining: AtomicU32,
    limit: u32,
    wake: Sender<()>,
    ready: Receiver<()>,
}

impl Window {
    fn new(limit: u32) -> Self {
        let (wake, ready) = bounded(1);
        Self { remaining: AtomicU32::new(limit), limit, wake, ready }
    }
    fn add(&self, n: u32) {
        let mut seen = self.remaining.load(Ordering::Acquire);
        while let Err(actual) = self.remaining.compare_exchange_weak(seen, seen.saturating_add(n).min(self.limit), Ordering::AcqRel, Ordering::Acquire) {
            seen = actual;
        }
        let _ = self.wake.try_send(());
    }
}

#[derive(Default)]
struct Input {
    bytes: Vec<u8>,
    injected: Vec<u8>,
    outstanding: usize,
    closed: bool,
    stop: Option<Instant>,
}

struct Shared {
    stdout: Window,
    stderr: Window,
    input: Mutex<Input>,
    wake: Sender<()>,
    stop: Sender<()>,
}

impl Shared {
    fn window(&self, pipe: Pipe) -> &Window {
        match pipe {
            Pipe::Stdout => &self.stdout,
            Pipe::Stderr => &self.stderr,
        }
    }
    fn state(&self) -> std::sync::MutexGuard<'_, Input> {
        self.input.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(super) struct Running(Arc<Shared>);

impl Running {
    pub fn start(process: ProcessId, launch: Launch, refresh_path: bool, out: Outbox, done: Sender<(ProcessId, bool)>) -> io::Result<Self> {
        let (wake, rx) = bounded(1);
        let (stop, kill) = bounded(1);
        let shared = Arc::new(Shared { stdout: Window::new(STDOUT_WINDOW), stderr: Window::new(STDERR_WINDOW), input: Mutex::default(), wake, stop });
        let worker = shared.clone();
        thread::Builder::new().name("host-process".into()).spawn(move || {
            let mut settled = true;
            if let Err(error) = supervise(process, (launch, refresh_path), &out, worker, rx, kill, &mut settled) {
                let _ = out.notify(FromHost::SpawnFailed { process, error });
            }
            let _ = done.send((process, settled));
        })?;
        Ok(Self(shared))
    }
    pub fn input(&self, bytes: Vec<u8>) {
        let mut state = self.0.state();
        if state.closed {
            return;
        }
        if bytes.len() > MAX_CHUNK || state.outstanding + bytes.len() > STDIN_WINDOW as usize {
            state.closed = true;
        } else {
            state.outstanding += bytes.len();
            if state.bytes.is_empty() {
                state.bytes = bytes;
            } else {
                state.bytes.extend(bytes);
            }
        }
        let _ = self.0.wake.try_send(());
    }
    pub fn close(&self) {
        self.0.state().closed = true;
        let _ = self.0.wake.try_send(());
    }
    pub fn stop(&self, deadline: Instant) {
        let mut state = self.0.state();
        state.closed = true;
        state.bytes.clear();
        state.stop = Some(state.stop.map_or(deadline, |old| old.min(deadline)));
        let _ = self.0.wake.try_send(());
        let _ = self.0.stop.try_send(());
    }
    pub fn credit(&self, pipe: Pipe, n: u32) {
        self.0.window(pipe).add(n)
    }
}

fn pump(process: ProcessId, mut input: impl Write, shared: &Shared, (wake, settling): (Receiver<()>, Receiver<()>), out: &Outbox) {
    let mut written = 0;
    let greeting = std::mem::take(&mut shared.state().injected);
    if !greeting.is_empty() && input.write_all(&greeting).is_ok() {
        let _ = settling.recv_timeout(SETTLING_TIME);
    }
    let mut boundary = true;
    'outer: loop {
        let (injected, bytes, closed) = {
            let mut state = shared.state();
            let injected = if boundary { std::mem::take(&mut state.injected) } else { Vec::new() };
            (injected, std::mem::take(&mut state.bytes), state.closed)
        };
        if !injected.is_empty() && input.write_all(&injected).is_err() {
            break;
        }
        drop(injected);
        if let Some(last) = bytes.last() {
            boundary = *last == b'\n';
        }
        let mut part = bytes.as_slice();
        while !part.is_empty() {
            if shared.state().stop.is_some() {
                break 'outer;
            }
            match input.write(part) {
                Ok(0) => break 'outer,
                Ok(n) => {
                    written += n as u64;
                    shared.state().outstanding -= n;
                    if out.notify(FromHost::StdinCredit { process, bytes: n as u32 }).is_err() {
                        break 'outer;
                    }
                    part = &part[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break 'outer,
            }
        }
        drop(bytes);
        let waiting = boundary && !shared.state().injected.is_empty();
        if closed || !waiting && wake.recv().is_err() {
            break;
        }
    }
    drop(input);
    shared.state().closed = true;
    let _ = out.notify(FromHost::StdinClosed { process, written });
}

fn read_pipe(mut stream: impl Read, process: ProcessId, pipe: Pipe, window: &Window, tx: &Sender<FromHost>, abort: &Receiver<()>) -> bool {
    let mut buf = [0; MAX_CHUNK];
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        };
        let mut part = &buf[..n];
        while !part.is_empty() {
            let size = part.len().min(window.remaining.load(Ordering::Acquire) as usize);
            if size == 0 {
                select! {recv(abort)->_=>return false,recv(window.ready)->_=>continue}
            }
            window.remaining.fetch_sub(size as u32, Ordering::AcqRel);
            let msg = FromHost::Output { process, pipe, bytes: Payload(part[..size].to_vec()) };
            select_biased! {recv(abort)->_=>return false,send(tx,msg)->r=>if r.is_err(){return false}}
            part = &part[size..];
        }
    }
}

fn provider_default(bytes: &[u8]) -> bool {
    bytes.split(|byte| *byte == b'\n').any(|line| {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else { return false };
        let response = &value["response"];
        value["type"] == "control_response" && response["request_id"] == "window" && response["subtype"] == "success" && response["response"]["autocompactSource"] == "model-default"
    })
}

fn guard_claude_window(executable: &str, launch: &mut Launch) {
    let Some(i) = launch.args.windows(4).position(|args| args[0] == "--autocompact" && args[2] == "--resume") else { return };
    let mut probe = launch.clone();
    probe.args.splice(i..i + 4, ["--no-session-persistence".into()]);
    let input = b"{\"type\":\"control_request\",\"request_id\":\"window\",\"request\":{\"subtype\":\"get_context_usage\"}}\n".to_vec();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    if !matches!(crate::process::capture_with_input(executable, &probe, 1 << 20, Duration::from_secs(5), &cancel, Some(input)), Ok((bytes, false)) if provider_default(&bytes)) {
        launch.args.drain(i..i + 2);
    }
}

fn supervise(process: ProcessId, (mut launch, refresh_path): (Launch, bool), out: &Outbox, shared: Arc<Shared>, wake: Receiver<()>, kill: Receiver<()>, settled: &mut bool) -> Result<(), HostError> {
    let existing_only = launch.args.get(1).is_some_and(|mode| mode == "existing");
    let qwen = qwen::managed(&mut launch)?;
    let native = launch.opencode_native();
    let own_path = resolve::own_path(&launch.env);
    let executable = resolve::prepare_default(&mut launch, refresh_path).map_err(|mut error| {
        let provider = match &launch.program {
            Program::Named(name) => Some(name.strip_suffix(".exe").unwrap_or(name)).filter(|name| matches!(*name, "claude" | "codex" | "zcode" | "agy" | "qwen" | "opencode" | "kimi")),
            Program::Path(_) => None,
        };
        if let Some(name) = provider.filter(|_| out.version >= 11) {
            error.kind = match error.kind {
                HostErrorKind::NotFound
                    if matches!(error.message.as_str(), "codex not found on PATH" | "claude not found on PATH" | "zcode not found on PATH" | "agy not found on PATH" | "qwen not found on PATH" | "opencode not found on PATH" | "kimi not found on PATH") =>
                {
                    HostErrorKind::CliMissing(resolve::install_tools(name, own_path))
                }
                HostErrorKind::ForeignExecutable => HostErrorKind::CliForeign(resolve::install_tools(name, own_path)),
                kind => kind,
            };
        }
        error
    })?;
    resolve::prepare_profile(&launch)?;
    if account::is_login(&launch) {
        account::prepare_login(&mut launch)?;
    }
    #[cfg(not(target_env = "musl"))]
    let bridge = account::Bridge::open(&mut launch).map(Arc::new);
    if matches!(&launch.program, Program::Named(name) if name == "claude") && launch.args.iter().any(|arg| arg == "--allow-dangerously-skip-permissions") {
        let restricted = std::env::var_os("CLAUDE_CODE_RESTRICTED").is_some();
        if restricted || cfg!(unix) && (std::env::var_os("SUDO_UID").is_some() || resolve::facts().uid == Some(0)) {
            launch.args.retain(|arg| arg != "--allow-dangerously-skip-permissions");
        }
    }
    if matches!(&launch.program, Program::Named(name) if name == "claude") {
        guard_claude_window(&executable, &mut launch);
    }
    if shared.state().stop.is_some() {
        return Err(HostError::cancelled());
    }
    if qwen {
        return qwen_bridge::supervise(process, (launch, executable, existing_only), out, shared, wake, kill, settled);
    }
    let managed = native.then(|| opencode::Managed::prepare(&mut launch)).transpose()?;
    let mut tree = Tree::start(&executable, &launch, native, false)?;
    *settled = false;
    let _registration = out.usage.register(process, &tree);
    let missing = || io::Error::other("missing child pipe");
    let stdout = tree.child.stdout.take().ok_or_else(missing)?;
    let pipes = if let Some(server) = &managed {
        server.connect(stdout, tree.pid, shared.clone(), &kill)?
    } else {
        Pipes { stdin: Box::new(tree.child.stdin.take().ok_or_else(missing)?), stdout: Box::new(stdout), stderr: Box::new(tree.child.stderr.take().ok_or_else(missing)?) }
    };
    let Pipes { stdin, stdout, stderr } = pipes;
    let (abort, stopped) = bounded(0);
    let (done, drain) = bounded(3);
    let (start, started) = bounded::<()>(3);
    let (configured, settling) = bounded::<()>(0);
    #[cfg(target_env = "musl")]
    drop(configured);
    #[cfg(not(target_env = "musl"))]
    let stdout = match bridge {
        Some(bridge) => {
            shared.state().injected = bridge.greeting();
            let target = shared.clone();
            let reply = move |bytes: Vec<u8>| {
                target.state().injected.extend(bytes);
                let _ = target.wake.try_send(());
            };
            Box::new(account::Filter::new(stdout, bridge, configured, Arc::new(reply))) as Box<dyn Read + Send>
        }
        None => {
            drop(configured);
            stdout
        }
    };
    let pipes = if launch.kimi_login() { [(Pipe::Stderr, stdout), (Pipe::Stdout, stderr)] } else { [(Pipe::Stdout, stdout), (Pipe::Stderr, stderr)] };
    for (pipe, reader) in pipes {
        let (tx, shared, stopped, done, started) = (out.bulk.clone(), shared.clone(), stopped.clone(), done.clone(), started.clone());
        thread::Builder::new().name("host-output".into()).spawn(move || {
            if started.recv().is_err() {
                return;
            }
            let success = read_pipe(reader, process, pipe, shared.window(pipe), &tx, &stopped);
            let _ = done.send(success);
        })?;
    }
    let control = out.clone();
    let writer = shared.clone();
    thread::Builder::new().name("host-input".into()).spawn(move || {
        if started.recv().is_err() {
            return;
        }
        pump(process, stdin, &writer, (wake, settling), &control);
        let _ = done.send(true);
    })?;
    let executable = resolve::launcher(&launch, &executable).to_owned();
    if out.notify(FromHost::Spawned { process, os_pid: tree.pid, executable, cwd: launch.cwd }).is_err() {
        return Err(HostError::cancelled());
    }
    for _ in 0..3 {
        start.send(()).map_err(|_| HostError::cancelled())?;
    }
    let mut deadline = None;
    let mut forced = None;
    let exit = loop {
        match tree.poll() {
            Ok(Some(exit)) => break exit,
            Err(_) => break Exit { code: None, signal: None, cleanup: Cleanup::Unknown },
            Ok(None) => {}
        }
        let now = Instant::now();
        if forced.is_some_and(|end| now >= end) {
            break Exit { code: None, signal: None, cleanup: Cleanup::Unknown };
        }
        if forced.is_none() && deadline.is_some_and(|end| now >= end) {
            tree.stop(true);
            forced = Some(now + Duration::from_millis(800));
        }
        if kill.recv_timeout(Duration::from_millis(15)).is_ok() {
            deadline = shared.state().stop;
            if deadline.is_some_and(|end| end > Instant::now()) {
                tree.stop(false);
            }
        }
    };
    shared.state().closed = true;
    drop(managed);
    let _ = shared.wake.try_send(());
    let until = Instant::now() + Duration::from_millis(400);
    let mut truncated = false;
    for _ in 0..3 {
        match drain.recv_deadline(until) {
            Ok(true) => {}
            Ok(false) => truncated = true,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    drop(abort);
    *settled = out.notify(FromHost::Exited { process, code: exit.code, signal: exit.signal, truncated, cleanup: exit.cleanup }).is_ok();
    Ok(())
}

struct Pipes {
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    stderr: Box<dyn Read + Send>,
}
