use super::*;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Cursor};
use std::net::TcpListener;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

mod events;
mod http;
mod v2;
#[cfg(test)]
mod tests;

use http::{Client, Request};

const STARTUP: Duration = Duration::from_secs(18);
const MAX_LINE: usize = 32 << 20;
const MAX_BODY: usize = 16 << 20;

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Io, "opencode unavailable")
}

fn incompatible() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "opencode protocol")
}

fn authentication() -> HostError {
    HostError::new(HostErrorKind::PermissionDenied, "opencode authentication")
}

fn profile_denied() -> HostError {
    HostError::new(HostErrorKind::PermissionDenied, "opencode profile unavailable")
}

fn variable(launch: &Launch, key: &str) -> Option<PathBuf> {
    launch.env.iter().rev().find(|(k, _)| k == key || cfg!(windows) && k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_ref().map(PathBuf::from)).unwrap_or_else(|| std::env::var_os(key).map(PathBuf::from))
}

fn profile(launch: &Launch, key: &str, fallback: &str) -> Result<PathBuf, HostError> {
    let path = variable(launch, key).unwrap_or_else(|| PathBuf::from(resolve::facts().home).join(fallback));
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(profile_denied());
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))) {
        return Err(profile_denied());
    }
    Ok(path.join("opencode"))
}

fn check_service(state: &Path) -> Result<(), HostError> {
    match state.join("service.json").symlink_metadata() {
        Ok(_) => Err(HostError::new(HostErrorKind::AlreadyExists, "opencode service registered")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(profile_denied()),
    }
}

fn linked(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    meta.is_symlink()
}

fn claim(state: &Path, data: &Path) -> Result<File, HostError> {
    let busy = || HostError::new(HostErrorKind::AlreadyExists, "opencode profile busy");
    check_service(state)?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0);
    }
    builder.create(data).map_err(|_| profile_denied())?;
    let dir = data.symlink_metadata().map_err(|_| profile_denied())?;
    if !dir.is_dir() || linked(&dir) {
        return Err(profile_denied());
    }
    let lock = options.open(data.join("syntra-http.lock")).map_err(|_| profile_denied())?;
    let meta = lock.metadata().map_err(|_| profile_denied())?;
    if !meta.is_file() || linked(&meta) || meta.len() != 0 {
        return Err(profile_denied());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 || dir.uid() != meta.uid() || Some(meta.uid()) != resolve::facts().uid {
            return Err(profile_denied());
        }
    }
    lock.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => busy(),
        TryLockError::Error(_) => profile_denied(),
    })?;
    check_service(state)?;
    Ok(lock)
}

fn port_unavailable() -> HostError {
    HostError::new(HostErrorKind::Io, "opencode port")
}

fn check_banner(banner: &str, origin: &str, port: u16) -> Result<(), HostError> {
    if banner.trim_end() == format!("server listening on {origin}") {
        return Ok(());
    }
    if !banner.is_empty() {
        return Err(incompatible());
    }
    match TcpListener::bind(("127.0.0.1", port)) {
        Err(e) if matches!(e.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied) => Err(port_unavailable()),
        _ => Err(unavailable()),
    }
}

pub(super) struct Managed {
    _lock: File,
    state: PathBuf,
    port: u16,
    _cancel: Sender<()>,
    cancelled: Receiver<()>,
    client: Client,
}

impl Managed {
    pub(super) fn prepare(launch: &mut Launch) -> Result<Self, HostError> {
        if variable(launch, "OPENCODE_DB").is_some() {
            return Err(HostError::new(HostErrorKind::Unsupported, "opencode custom database"));
        }
        let state = profile(launch, "XDG_STATE_HOME", ".local/state")?;
        let data = profile(launch, "XDG_DATA_HOME", ".local/share")?;
        let lock = claim(&state, &data)?;
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| unavailable())?;
        let password = URL_SAFE_NO_PAD.encode(bytes);
        let auth = format!("Basic {}", STANDARD.encode(format!("opencode:{password}")));
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|socket| socket.local_addr()).map_err(|_| port_unavailable())?.port();
        *launch.args.last_mut().ok_or_else(incompatible)? = port.to_string();
        for (key, path) in [("XDG_STATE_HOME", &state), ("XDG_DATA_HOME", &data)] {
            let parent = path.parent().and_then(Path::to_str).ok_or_else(profile_denied)?;
            launch.env.push((key.into(), Some(parent.into())));
        }
        launch.env.extend([("OPENCODE_SERVER_USERNAME".into(), Some("opencode".into())), ("OPENCODE_SERVER_PASSWORD".into(), Some(password)), ("OPENCODE_PASSWORD".into(), None), ("OPENCODE_DISABLE_AUTOUPDATE".into(), Some("1".into()))]);
        let (_cancel, cancelled) = bounded(0);
        Ok(Self { _lock: lock, state, port, _cancel, cancelled, client: Client::new(port, auth)? })
    }

    pub(super) fn connect(&self, mut stdout: impl Read + Send + 'static, pid: u32, shared: Arc<Shared>, kill: &Receiver<()>) -> Result<Pipes, HostError> {
        let (ready, result) = bounded(0);
        let (frames, input) = bounded(0);
        let output = Output { frames, cancelled: self.cancelled.clone() };
        let stream = output.clone();
        let client = self.client.clone();
        let state = self.state.clone();
        let port = self.port;
        thread::Builder::new().name("opencode-events".into()).spawn(move || {
            let start = || {
                let mut banner = String::new();
                BufReader::new(&mut stdout).take(4096).read_line(&mut banner).map_err(|_| unavailable())?;
                check_banner(&banner, &client.origin, port)?;
                thread::Builder::new().name("opencode-drain".into()).spawn(move || {
                    let _ = io::copy(&mut stdout, &mut io::sink());
                })?;
                client.verify(pid)?;
                check_service(&state)?;
                client.subscribe()
            };
            match start() {
                Ok(reader) => {
                    if ready.send(Ok(())).is_ok() {
                        events::listen(reader, &client, &stream, &shared);
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        })?;
        select_biased! {
            recv(kill) -> _ => return Err(HostError::cancelled()),
            recv(result) -> response => response.map_err(|_| unavailable())??,
            default(STARTUP) => return Err(HostError::new(HostErrorKind::Io,"opencode startup timeout")),
        }
        let busy = Arc::new(AtomicBool::new(false));
        let stdin = Commands { buffer: Vec::new(), send: self.worker(output.clone(), None)?, long: self.worker(output.clone(), Some(busy.clone()))?, busy, output };
        let stdout = Frames { input, current: Cursor::default(), cancelled: self.cancelled.clone() };
        Ok(Pipes { stdin: Box::new(stdin), stdout: Box::new(stdout), stderr: Box::new(io::empty()) })
    }

    fn worker(&self, output: Output, long: Option<Arc<AtomicBool>>) -> io::Result<Sender<Request>> {
        let (send, input) = bounded::<Request>(usize::from(long.is_some()));
        let client = self.client.clone();
        thread::Builder::new().name("opencode-http".into()).spawn(move || loop {
            let request = select_biased! {
                recv(output.cancelled) -> _ => break,
                recv(input) -> request => match request { Ok(value) => value, Err(_) => break },
            };
            let response = client.execute(request, long.is_some());
            if let Some(busy) = &long {
                busy.store(false, Ordering::Release);
            }
            if !output.send(response) {
                break;
            }
        })?;
        Ok(send)
    }
}

struct Commands {
    buffer: Vec<u8>,
    send: Sender<Request>,
    long: Sender<Request>,
    busy: Arc<AtomicBool>,
    output: Output,
}

impl Write for Commands {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        for bytes in data.split_inclusive(|b| *b == b'\n') {
            if self.buffer.len() + bytes.len() > MAX_LINE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.buffer.extend_from_slice(bytes);
            if bytes.last() == Some(&b'\n') {
                let request: Request = serde_json::from_slice(&std::mem::take(&mut self.buffer))?;
                let tx = if request.long_running() {
                    if self.busy.swap(true, Ordering::AcqRel) {
                        if !self.output.send(json!({"id":request.id, "status":409})) {
                            return Err(io::ErrorKind::BrokenPipe.into());
                        }
                        continue;
                    }
                    &self.long
                } else {
                    &self.send
                };
                select_biased! {
                    recv(self.output.cancelled) -> _ => return Err(io::ErrorKind::BrokenPipe.into()),
                    send(tx, request) -> sent => sent.map_err(|_| io::ErrorKind::BrokenPipe)?,
                }
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct Output {
    frames: Sender<Vec<u8>>,
    cancelled: Receiver<()>,
}

impl Output {
    fn send(&self, value: Value) -> bool {
        let Ok(mut bytes) = serde_json::to_vec(&value) else { return false };
        if bytes.len() > MAX_LINE {
            return false;
        }
        bytes.push(b'\n');
        select_biased! {
            recv(self.cancelled) -> _ => false,
            send(self.frames, bytes) -> result => result.is_ok(),
        }
    }
}

struct Frames {
    input: Receiver<Vec<u8>>,
    current: Cursor<Vec<u8>>,
    cancelled: Receiver<()>,
}

impl Read for Frames {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.current.position() as usize == self.current.get_ref().len() {
            self.current = select_biased! {
                recv(self.cancelled) -> _ => return Ok(0),
                recv(self.input) -> bytes => match bytes { Ok(bytes) => Cursor::new(bytes), Err(_) => return Ok(0) },
            };
        }
        self.current.read(data)
    }
}
