use super::*;
use crate::process::Tree;
use std::io::BufRead;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

mod transport;
#[cfg(test)]
mod tests;

pub(super) fn run(endpoint: Endpoint, route: WorkspaceRoute, commands: Receiver<Vec<u8>>, output: Sender<Vec<u8>>, stop: Receiver<()>, registered: Sender<(String, String)>) -> Result<(), ()> {
    transport::run(endpoint, route, commands, output, stop, registered)
}

const STARTUP: Duration = Duration::from_secs(30);
const MAX_DAEMONS: usize = 4;
const MAX_SESSIONS: usize = 16;

pub(super) fn managed(launch: &mut Launch) -> Result<bool, HostError> {
    if !matches!(&launch.program, Program::Named(name) if name == "qwen") || launch.args.first().is_none_or(|arg| arg != "--syntra-qwen-http") {
        return Ok(false);
    }
    if launch.args.len() > 2 || !matches!(launch.args.get(1).map(String::as_str), None | Some("auto" | "managed" | "existing")) {
        return Err(HostError::new(HostErrorKind::Unsupported, "qwen external daemon unverified"));
    }
    launch.args.clear();
    Ok(true)
}

fn startup_error() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "qwen daemon startup failed")
}

fn capacity_error() -> HostError {
    HostError::new(HostErrorKind::TooLarge, "qwen daemon capacity")
}

fn random_id() -> Result<String, HostError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| startup_error())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn workspace(cwd: &str) -> Result<String, HostError> {
    let path = std::fs::canonicalize(cwd).map_err(|_| HostError::new(HostErrorKind::NotFound, "working folder unavailable"))?;
    let path = path.to_str().ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "non-Unicode path"))?;
    #[cfg(windows)]
    let path = path.strip_prefix(r"\\?\").filter(|p| p.as_bytes().get(1) == Some(&b':')).unwrap_or(path);
    if !std::path::Path::new(path).is_dir() || path.chars().any(char::is_control) {
        return Err(HostError::new(HostErrorKind::NotFound, "working folder unavailable"));
    }
    Ok(path.to_owned())
}

fn announced_port(stdout: impl BufRead) -> Option<u16> {
    let mut reader = stdout.take(64 * 1024);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).ok()? != 0 {
        if let Some(address) = line.strip_prefix(b"qwen serve listening on http://127.0.0.1:") {
            let (port, details) = std::str::from_utf8(address).ok()?.split_once(' ')?;
            if details.starts_with("(mode=http-bridge, workspace=") && line.ends_with(b"\n") && port.bytes().all(|c| c.is_ascii_digit()) {
                return port.parse().ok().filter(|n| *n != 0);
            }
            return None;
        }
        line.clear();
    }
    None
}

#[derive(Clone)]
pub(super) struct Endpoint {
    pub(super) port: u16,
    pub(super) token: String,
    pub(super) generation: String,
}

#[derive(PartialEq, Eq)]
struct Principal {
    executable: String,
    prefix: Vec<String>,
    env: Vec<(String, Option<String>)>,
}

struct Registration {
    turn: (Sender<()>, Receiver<()>),
    outcome: OnceLock<Result<String, &'static str>>,
}

struct Turn<'a>(&'a Sender<()>);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

#[derive(Clone)]
pub(super) struct WorkspaceRoute {
    cwd: String,
    primary: bool,
    registration: Arc<Registration>,
}

impl From<&str> for WorkspaceRoute {
    fn from(cwd: &str) -> Self {
        let turn = bounded(1);
        drop(Turn(&turn.0));
        Self { cwd: cwd.to_owned(), primary: false, registration: Arc::new(Registration { turn, outcome: OnceLock::new() }) }
    }
}

impl WorkspaceRoute {
    fn primary(cwd: &str) -> Self {
        Self { primary: true, ..Self::from(cwd) }
    }

    fn confirmed(&self) -> Option<&str> {
        self.registration.outcome.get()?.as_deref().ok()
    }

    fn failed(&self) -> bool {
        self.registration.outcome.get().is_some_and(Result::is_err)
    }

    fn verify(&self, stop: &Receiver<()>, check: impl FnOnce(bool) -> Result<String, &'static str>) -> Result<String, &'static str> {
        let Registration { turn: (release, ready), outcome } = &*self.registration;
        crossbeam_channel::select_biased! {
            recv(stop) -> _ => return Err("closed"),
            recv(ready) -> _ => {},
            default(STARTUP) => return Err("init_timeout"),
        }
        let turn = Turn(release);
        let Some(settled) = outcome.get() else {
            let result = check(!self.primary);
            if result != Err("closed") {
                let _ = outcome.set(result.clone());
            }
            return result;
        };
        drop(turn);
        let expected = settled.as_ref().map_err(|code| *code)?;
        let current = check(false)?;
        if current != *expected {
            return Err("workspace_mismatch");
        }
        Ok(current)
    }
}

struct Daemon {
    principal: Principal,
    workspaces: Vec<WorkspaceRoute>,
    tree: Tree,
    clients: Vec<ProcessId>,
    registration: Option<crate::usage::Registration>,
    endpoint: Endpoint,
    ready: Receiver<u16>,
    deadline: Instant,
    exit: Option<Cleanup>,
}

fn configure(launch: &mut Launch, token: &str) {
    launch.args.extend(["serve", "--hostname", "127.0.0.1", "--port", "0", "--require-auth", "--no-web", "--no-token-qr", "--max-total-sessions"].map(String::from));
    launch.args.push(MAX_SESSIONS.to_string());
    launch.args.extend(["--max-pending-prompts-per-session", "2", "--workspace"].map(String::from));
    launch.args.push(launch.cwd.clone());
    launch.env.push(("QWEN_CODE_NO_RELAUNCH".into(), Some("true".into())));
    launch.env.push(("QWEN_SERVER_TOKEN".into(), Some(token.to_owned())));
}

impl Daemon {
    fn start(principal: Principal, mut launch: Launch) -> Result<Self, HostError> {
        let endpoint = Endpoint { port: 0, token: random_id()?, generation: random_id()? };
        configure(&mut launch, &endpoint.token);
        let mut tree = Tree::start(&principal.executable, &launch, true, false)?;
        let stdout = tree.child.stdout.take().ok_or_else(startup_error)?;
        let (send, ready) = bounded(1);
        thread::Builder::new().name("qwen-listener".into()).spawn(move || {
            let mut reader = io::BufReader::new(stdout);
            if let Some(port) = announced_port(&mut reader) {
                let _ = send.send(port);
            }
            drop(send);
            let _ = io::copy(&mut reader, &mut io::sink());
        })?;
        Ok(Self { principal, workspaces: Vec::new(), tree, clients: Vec::new(), registration: None, endpoint, ready, deadline: Instant::now() + STARTUP, exit: None })
    }

    fn alive(&mut self) -> bool {
        if self.exit.is_none() {
            self.exit = match self.tree.poll() {
                Ok(exit) => exit.map(|e| e.cleanup),
                Err(_) => Some(Cleanup::Unknown),
            };
        }
        self.exit.is_none()
    }

    fn endpoint(&mut self) -> Result<Option<Endpoint>, HostError> {
        if !self.alive() {
            return Err(startup_error());
        }
        if self.endpoint.port == 0 {
            self.endpoint.port = match self.ready.try_recv() {
                Ok(port) => port,
                Err(crossbeam_channel::TryRecvError::Empty) if Instant::now() < self.deadline => return Ok(None),
                Err(_) => return Err(startup_error()),
            };
        }
        Ok(Some(self.endpoint.clone()))
    }

    fn shutdown(&mut self) -> Cleanup {
        if self.alive() {
            self.tree.stop(true);
            let deadline = Instant::now() + Duration::from_millis(800);
            while Instant::now() < deadline && self.alive() {
                thread::park_timeout(Duration::from_millis(5));
            }
        }
        self.exit.unwrap_or(Cleanup::Unknown)
    }
}

#[derive(Clone, Default)]
pub(crate) struct Registry(Arc<Mutex<Vec<Daemon>>>);

pub(super) struct Lease {
    registry: Registry,
    usage: crate::usage::Registry,
    process: ProcessId,
    route: Option<WorkspaceRoute>,
    pub(super) pid: u32,
}

fn can_add_workspace(workspaces: &[WorkspaceRoute], cwd: &Path) -> bool {
    workspaces.len() < MAX_SESSIONS && workspaces.iter().all(|other| !Path::new(&other.cwd).starts_with(cwd) && !cwd.starts_with(&other.cwd))
}

fn prune_unconfirmed(workspaces: &mut Vec<WorkspaceRoute>) {
    workspaces.retain_mut(|route| {
        if route.confirmed().is_some() || !route.failed() && Arc::strong_count(&route.registration) > 1 {
            return true;
        }
        if route.primary {
            *route = WorkspaceRoute::primary(&route.cwd);
        }
        route.primary
    });
}

impl Daemon {
    fn confirmed_workspaces(&self) -> Vec<(String, String)> {
        self.workspaces.iter().filter_map(|route| Some((route.cwd.clone(), route.confirmed()?.to_owned()))).collect()
    }
}

impl Registry {
    pub(super) fn acquire_mode(&self, usage: &crate::usage::Registry, process: ProcessId, executable: String, launch: Launch, existing_only: bool) -> Result<Lease, HostError> {
        let principal = Principal { executable, prefix: launch.args.clone(), env: launch.env.clone() };
        let mut daemons = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if daemons.iter().any(|d| d.clients.contains(&process)) {
            return Err(capacity_error());
        }
        for daemon in daemons.iter_mut().filter(|d| d.principal == principal) {
            prune_unconfirmed(&mut daemon.workspaces);
        }
        let cwd = launch.cwd.clone();
        let existing = daemons.iter().position(|d| d.principal == principal && d.workspaces.iter().any(|route| route.cwd == cwd));
        if existing_only && !existing.is_some_and(|index| daemons[index].workspaces.iter().any(|route| route.cwd == cwd && route.confirmed().is_some()) && daemons[index].alive()) {
            return Err(HostError::new(HostErrorKind::Unsupported, "qwen daemon not running"));
        }
        let available = existing.or_else(|| daemons.iter().position(|d| d.principal == principal && can_add_workspace(&d.workspaces, Path::new(&cwd))));
        let daemon = if let Some(index) = available {
            &mut daemons[index]
        } else {
            if daemons.len() >= MAX_DAEMONS {
                return Err(capacity_error());
            }
            daemons.push(Daemon::start(principal, launch)?);
            daemons.last_mut().ok_or_else(startup_error)?
        };
        if daemon.clients.len() >= MAX_SESSIONS {
            return Err(capacity_error());
        }
        let route = if let Some(route) = daemon.workspaces.iter().find(|route| route.cwd == cwd) {
            route.clone()
        } else {
            let route = if daemon.workspaces.is_empty() { WorkspaceRoute::primary(&cwd) } else { WorkspaceRoute::from(cwd.as_str()) };
            daemon.workspaces.push(route.clone());
            route
        };
        if daemon.clients.is_empty() {
            daemon.registration = usage.register(process, &daemon.tree);
        }
        daemon.clients.push(process);
        Ok(Lease { registry: self.clone(), usage: usage.clone(), process, route: Some(route), pid: daemon.tree.pid })
    }

    pub(super) fn detach(&self, process: ProcessId, generation: &str, identity: &Receiver<(String, String)>) -> bool {
        let Ok((session, client)) = identity.try_recv() else { return true };
        let mut daemons = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(daemon) = daemons.iter_mut().find(|d| d.endpoint.generation == generation) else { return true };
        if !daemon.clients.iter().any(|id| *id != process) || !daemon.alive() {
            return true;
        }
        let endpoint = daemon.endpoint.clone();
        drop(daemons);
        transport::detach(&endpoint, &session, &client)
    }
}

impl Lease {
    pub(super) fn route(&self) -> Result<WorkspaceRoute, HostError> {
        self.route.clone().ok_or_else(startup_error)
    }

    fn with_daemon<R>(&self, f: impl FnOnce(&mut Daemon) -> R) -> Option<R> {
        self.route.as_ref()?;
        let mut daemons = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        daemons.iter_mut().find(|d| d.clients.contains(&self.process)).map(f)
    }

    pub(super) fn endpoint(&self) -> Result<Option<Endpoint>, HostError> {
        self.with_daemon(Daemon::endpoint).ok_or_else(startup_error)?
    }

    pub(super) fn alive(&self) -> bool {
        self.with_daemon(Daemon::alive).unwrap_or(false)
    }

    pub(super) fn release(&mut self) -> Cleanup {
        if self.route.take().is_none() {
            return Cleanup::Complete;
        }
        let mut daemons = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(index) = daemons.iter().position(|d| d.clients.contains(&self.process)) else { return Cleanup::Complete };
        let daemon = &mut daemons[index];
        let owner = daemon.clients.first() == Some(&self.process);
        daemon.clients.retain(|p| *p != self.process);
        if let Some(next) = daemon.clients.first() {
            if owner {
                daemon.registration = self.usage.register(*next, &daemon.tree);
            }
            Cleanup::Complete
        } else {
            daemons.swap_remove(index).shutdown()
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.release();
    }
}
