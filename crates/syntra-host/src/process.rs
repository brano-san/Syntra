use crate::proto::*;
use syntra_core::maintenance::{InstallError, InstallCause, InstallProgress};
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Tree;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::Tree;
#[cfg(unix)]
pub use unix::reap;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub cleanup: Cleanup,
}

fn command(exe: &str, launch: &Launch, isolated: bool) -> Command {
    let mut cmd = Command::new(exe);
    if isolated {
        cmd.env_clear();
        for key in ["HOME", "USER", "TMPDIR", "TMP", "TEMP", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "SystemRoot", "ProgramFiles", "PATHEXT", "ComSpec"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    cmd.args(&launch.args).current_dir(&launch.cwd);
    for (name, value) in &launch.env {
        if let Some(value) = value {
            cmd.env(name, value);
        } else {
            cmd.env_remove(name);
        }
    }
    cmd
}

fn piped(cmd: &mut Command, quiet: bool) {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(if quiet { Stdio::null() } else { Stdio::piped() });
}

pub(crate) fn capture(exe: &str, launch: &Launch, limit: usize, timeout: Duration, cancel: &AtomicBool) -> Result<(Vec<u8>, bool), HostError> {
    capture_with_input(exe, launch, limit, timeout, cancel, None)
}

pub(crate) fn capture_with_input(exe: &str, launch: &Launch, limit: usize, timeout: Duration, cancel: &AtomicBool, input: Option<Vec<u8>>) -> Result<(Vec<u8>, bool), HostError> {
    capture_command(exe, launch, limit, timeout, cancel, input, false)
}

pub(crate) fn isolated(exe: &str, launch: &Launch, limit: usize, timeout: Duration, cancel: &AtomicBool) -> Result<Vec<u8>, HostError> {
    match capture_command(exe, launch, limit, timeout, cancel, None, true)? {
        (bytes, false) => Ok(bytes),
        (_, true) => Err(HostError::new(HostErrorKind::TooLarge, "command output too large")),
    }
}

fn installer_line(text: &str) -> Option<InstallProgress> {
    use InstallProgress::*;
    let contains = |parts: &[&str]| parts.iter().any(|part| text.contains(part));
    Some(if contains(&["permission denied", "elevation", "access denied", "administrator", "eacces", "requires admin", "отказано в доступе", "прав администратора"]) {
        Diagnostic(InstallCause::Elevation)
    } else if contains(&[
        "could not resolve",
        "network error",
        "network failure",
        "network request",
        "timed out",
        "enotfound",
        "econn",
        "etimedout",
        "ssl error",
        "certificate",
        "proxy error",
        "dns error",
        "failed to download",
        "connection refused",
        "remote name",
        "503 service",
        "curl: (",
        "ошибка сети",
    ]) {
        Diagnostic(InstallCause::Network)
    } else if contains(&["cancelled", "canceled", "отменено"]) {
        Diagnostic(InstallCause::Cancelled)
    } else if contains(&["command not found", "is not recognized", "not installed", "missing prerequisite"]) {
        Diagnostic(InstallCause::Tool)
    } else if contains(&["successfully installed", "installation complete", "added 1 package", "успешно установ"]) {
        Installed
    } else if contains(&["verifying", "verified installer hash", "проверка хэш", "хэш установщика"]) {
        CheckingPackage
    } else if contains(&["extracting", "unpacking", "распаков", "извлечение"]) {
        Extracting
    } else if contains(&["installing", "starting package install", "установка пакета", "начинается установка"]) {
        Applying
    } else if contains(&["downloading", "fetching", "загрузка", "скачивание"]) {
        Downloading
    } else {
        return None;
    })
}

pub(crate) fn installer_output(mut pipe: impl Read, mut emit: impl FnMut(InstallProgress)) {
    let mut buffer = [0; 8192];
    let mut tail = Vec::new();
    let mut seen = Vec::new();
    while let Ok(n) = pipe.read(&mut buffer) {
        if n == 0 {
            break;
        }
        for part in buffer[..n].split_inclusive(|c| matches!(*c, b'\r' | b'\n')) {
            tail.extend_from_slice(part);
            if let Some(event) = installer_line(&String::from_utf8_lossy(&tail).to_lowercase()) {
                if !seen.contains(&event) && seen.len() < InstallProgress::LIMIT - 2 {
                    emit(event);
                    seen.push(event);
                }
            }
            if matches!(part.last(), Some(b'\r' | b'\n')) {
                tail.clear();
            } else if tail.len() > 96 {
                tail.drain(..tail.len() - 96);
            }
        }
    }
}

pub(crate) fn installer(exe: &str, launch: &Launch, timeout: Duration, cancel: &AtomicBool, progress: &mut dyn FnMut(InstallProgress)) -> Result<(), InstallError> {
    let failed = |e: io::Error| InstallError::Launch(e.raw_os_error());
    if cancel.load(Ordering::Acquire) {
        return Err(InstallError::Failed { code: None, cause: InstallCause::Cancelled });
    }
    let mut tree = Tree::start(exe, launch, false, true).map_err(failed)?;
    progress(InstallProgress::Started);
    drop(tree.child.stdin.take());
    let out = tree.child.stdout.take().ok_or(InstallError::Launch(None))?;
    let err = tree.child.stderr.take().ok_or(InstallError::Launch(None))?;
    let (tx, rx) = crossbeam_channel::bounded(2 * InstallProgress::LIMIT);
    for stream in [Box::new(out) as Box<dyn Read + Send>, Box::new(err)] {
        let tx = tx.clone();
        std::thread::Builder::new()
            .name("installer-log".into())
            .spawn(move || {
                installer_output(stream, |event| {
                    let _ = tx.send(event);
                });
            })
            .map_err(failed)?;
    }
    drop(tx);
    let mut seen = Vec::new();
    let mut cause = InstallCause::Unknown;
    let mut record = |event| {
        if !seen.contains(&event) && seen.len() < InstallProgress::LIMIT - 2 {
            if let InstallProgress::Diagnostic(reason) = event {
                cause = reason;
            }
            seen.push(event);
            progress(event);
        }
    };
    let deadline = Instant::now() + timeout;
    let exit = loop {
        for event in rx.try_iter() {
            record(event);
        }
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            tree.stop(true);
            return Err(if cancel.load(Ordering::Acquire) { InstallError::Failed { code: None, cause: InstallCause::Cancelled } } else { InstallError::TimedOut });
        }
        if let Some(exit) = tree.poll().map_err(failed)? {
            break exit;
        }
        std::thread::park_timeout(Duration::from_millis(40));
    };
    let drain = deadline.min(Instant::now() + Duration::from_secs(3));
    while let Ok(event) = rx.recv_deadline(drain) {
        record(event);
    }
    progress(InstallProgress::Exit(exit.code));
    match exit.code {
        Some(0) => return Ok(()),
        Some(740 | 5) => cause = InstallCause::Elevation,
        Some(1223) => cause = InstallCause::Cancelled,
        _ => {}
    }
    Err(InstallError::Failed { code: exit.code, cause })
}

fn capture_command(exe: &str, launch: &Launch, limit: usize, timeout: Duration, cancel: &AtomicBool, input: Option<Vec<u8>>, isolated: bool) -> Result<(Vec<u8>, bool), HostError> {
    if cancel.load(Ordering::Acquire) {
        return Err(HostError::cancelled());
    }
    let mut tree = Tree::start(exe, launch, true, isolated)?;
    let mut stdin = tree.child.stdin.take().ok_or_else(|| io::Error::other("no stdin"))?;
    let writer = if let Some(input) = input {
        Some(std::thread::Builder::new().name("host-upload".into()).spawn(move || std::io::Write::write_all(&mut stdin, &input))?)
    } else {
        drop(stdin);
        None
    };
    let mut stdout = tree.child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.by_ref().take(limit as u64 + 1).read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    })?;
    let deadline = Instant::now() + timeout;
    let mut output = None;
    let mut status = None;
    loop {
        let stop = cancel.load(Ordering::Acquire);
        if stop || Instant::now() >= deadline {
            tree.stop(true);
            return Err(if stop { HostError::cancelled() } else { HostError::new(HostErrorKind::Io, "command timed out") });
        }
        if output.is_none() {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(bytes) => {
                    let mut bytes = bytes?;
                    if bytes.len() > limit {
                        tree.stop(true);
                        bytes.truncate(limit);
                        return Ok((bytes, true));
                    }
                    output = Some(bytes);
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Err(io::Error::other("reader disconnected").into()),
                Err(_) => {}
            }
        } else {
            std::thread::park_timeout(Duration::from_millis(10));
        }
        if status.is_none() {
            status = tree.poll()?;
        }
        if let (Some(exit), Some(_)) = (&status, &output) {
            if exit.code != Some(0) {
                let reason = match &launch.program {
                    Program::Named(name) if matches!(name.as_str(), "git" | "git.exe") => match launch.args.get(2).map(String::as_str) {
                        Some("worktree") => "Git worktree creation failed",
                        Some("rev-parse") => "Git worktree unavailable",
                        _ => "Git command failed",
                    },
                    Program::Named(name) if matches!(name.as_str(), "codex" | "claude") => match launch.args.first().map(String::as_str) {
                        Some("exec") => "cloud run failed",
                        Some("app-server") => "daemon command failed",
                        Some("logout" | "auth") => "logout failed",
                        _ => "command failed",
                    },
                    _ => "command failed",
                };
                return Err(HostError::new(HostErrorKind::Io, reason));
            }
            if let Some(writer) = writer {
                writer.join().map_err(|_| io::Error::other("installer stopped"))??;
            }
            return Ok((output.unwrap_or_default(), false));
        }
    }
}
