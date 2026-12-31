use crossbeam_channel::{Receiver, Sender, bounded};
use sha2::{Digest, Sha256};
use std::fs::Permissions;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use syntra_gfx::shell::Waker;

const ANSWER_WITHIN: Duration = Duration::from_millis(800);
const TOKEN_LIMIT: u64 = 4096;
const ACCEPTED: u8 = 1;

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;

pub struct Activation {
    pub token: Option<String>,
    answer: Sender<()>,
}

pub struct Outbox {
    requests: Sender<Activation>,
    address: Arc<OnceLock<PathBuf>>,
}

pub struct Inbox {
    pub requests: Receiver<Activation>,
    address: Arc<OnceLock<PathBuf>>,
}

pub fn channel() -> (Outbox, Inbox) {
    let (sender, requests) = bounded(1);
    let address = Arc::new(OnceLock::new());
    (Outbox { requests: sender, address: address.clone() }, Inbox { requests, address })
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Some(address) = self.address.get() {
            let _ = std::fs::remove_file(address);
        }
    }
}

impl Activation {
    pub fn accept(self) {
        let _ = self.answer.try_send(());
    }
}

fn address(runtime: &Path, database: &Path) -> Option<PathBuf> {
    let folder = database.parent()?.canonicalize().ok()?;
    let digest = Sha256::digest(folder.join(database.file_name()?).as_os_str().as_bytes());
    let name: String = digest[..8].iter().map(|byte| format!("{byte:02x}")).collect();
    Some(runtime.join(format!("syntra-{name}.sock")))
}

fn runtime_folder() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|folder| folder.is_absolute())
}

pub(super) fn activate(database: &Path) -> bool {
    let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty())).unwrap_or_default();
    runtime_folder().and_then(|runtime| address(&runtime, database)).is_some_and(|address| ask(&address, &token))
}

fn ask(address: &Path, token: &str) -> bool {
    let Ok(mut stream) = UnixStream::connect(address) else { return false };
    let mut answer = [0];
    let request = format!("{}\n", token.replace('\n', ""));
    stream.set_read_timeout(Some(ANSWER_WITHIN)).and_then(|()| stream.set_write_timeout(Some(ANSWER_WITHIN))).and_then(|()| stream.write_all(request.as_bytes())).and_then(|()| stream.read_exact(&mut answer)).is_ok() && answer == [ACCEPTED]
}

pub(super) fn listen(outbox: &Outbox, waker: Arc<dyn Waker>) {
    let Some(address) = runtime_folder().zip(super::data_folder()).and_then(|(runtime, data)| address(&runtime, &data.join("syntra.db"))) else { return };
    if listen_at(outbox, address, waker).is_err() {
        syntra_gfx::diagnostics::warn("instance.listen_failed");
    }
}

fn listen_at(outbox: &Outbox, address: PathBuf, waker: Arc<dyn Waker>) -> std::io::Result<()> {
    let listener = open(&address)?;
    let _ = outbox.address.set(address.clone());
    if Arc::strong_count(&outbox.address) == 1 {
        return std::fs::remove_file(address);
    }
    let requests = outbox.requests.clone();
    std::thread::Builder::new().name("syntra-instance".into()).spawn(move || serve(&listener, &requests, waker.as_ref()))?;
    Ok(())
}

fn open(address: &Path) -> std::io::Result<UnixListener> {
    if address.symlink_metadata().is_ok_and(|entry| entry.file_type().is_socket()) {
        std::fs::remove_file(address)?;
    }
    let listener = UnixListener::bind(address)?;
    std::fs::set_permissions(address, Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn serve(listener: &UnixListener, requests: &Sender<Activation>, waker: &dyn Waker) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            std::thread::sleep(ANSWER_WITHIN);
            continue;
        };
        let Some(token) = read_token(&stream) else { continue };
        let (answer, answered): (_, Receiver<()>) = bounded(1);
        if requests.send_timeout(Activation { token, answer }, ANSWER_WITHIN).is_err_and(|error| error.is_disconnected()) {
            return;
        }
        waker.wake();
        if answered.recv_timeout(ANSWER_WITHIN).is_ok() {
            let _ = stream.write_all(&[ACCEPTED]);
        }
    }
}

fn read_token(stream: &UnixStream) -> Option<Option<String>> {
    stream.set_read_timeout(Some(ANSWER_WITHIN)).ok()?;
    stream.set_write_timeout(Some(ANSWER_WITHIN)).ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(TOKEN_LIMIT)).read_line(&mut line).ok()?;
    let token = line.strip_suffix('\n')?;
    Some((!token.is_empty() && !token.contains('\0')).then(|| token.to_owned()))
}
