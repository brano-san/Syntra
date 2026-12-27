use super::*;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicU64;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
fn system() -> Result<PathBuf, Failure> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = [0; 512];
    // SAFETY: The buffer is writable for the supplied slice length and lives through the call.
    let used = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if used == 0 || used >= buffer.len() {
        return Err(Failure::Verifier);
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..used]).into())
}

#[cfg(windows)]
fn trusted(tool: &str) -> Result<PathBuf, Failure> {
    let dir = system()?;
    let file = match tool {
        "gh" => dir.ancestors().nth(2).ok_or(Failure::Verifier)?.join(r"Program Files\GitHub CLI\gh.exe"),
        "tar" | "curl" => dir.join(format!("{tool}.exe")),
        _ => return Err(Failure::Verifier),
    };
    if !file.is_file() || file.is_symlink() {
        return Err(Failure::Verifier);
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn trusted(tool: &str) -> Result<PathBuf, Failure> {
    use std::os::unix::fs::MetadataExt;
    if !matches!(tool, "gh" | "tar" | "curl") {
        return Err(Failure::Verifier);
    }
    for dir in ["/usr/bin", "/usr/local/bin"] {
        let path = Path::new(dir).join(tool);
        if path.is_file() && path.ancestors().all(|p| p.symlink_metadata().is_ok_and(|m| !m.is_symlink() && m.uid() == 0 && m.mode() & 0o022 == 0)) {
            return Ok(path);
        }
    }
    Err(Failure::Verifier)
}

pub(super) fn clean(file: &Path) -> Result<Command, Failure> {
    let mut cmd = Command::new(file);
    cmd.env_clear().stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let dir = system()?;
        cmd.creation_flags(0x0800_0000).env("SystemRoot", dir.parent().ok_or(Failure::Verifier)?).env("PATH", &dir).current_dir(dir);
    }
    #[cfg(target_os = "linux")]
    cmd.env("PATH", "/usr/bin:/bin").current_dir("/");
    Ok(cmd)
}

pub(super) fn tool(name: &str) -> Result<Command, Failure> {
    clean(&trusted(name)?)
}

fn read_output(mut pipe: impl Read, limit: u64, count: &AtomicU64) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    let mut buf = [0; 32768];
    loop {
        let len = pipe.read(&mut buf).map_err(|_| Failure::Io)?;
        if len == 0 {
            return Ok(bytes);
        }
        let total = bytes.len() + len;
        count.store(total as u64, Ordering::Relaxed);
        if total as u64 > limit {
            return Err(Failure::Invalid);
        }
        bytes.try_reserve(len).map_err(|_| Failure::Io)?;
        bytes.extend_from_slice(&buf[..len]);
    }
}

pub(super) fn run(cmd: &mut Command, input: &[u8], limit: u64, cancel: &AtomicBool, failure: Failure, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, Failure> {
    cancelled(cancel)?;
    let start = Instant::now();
    let count = AtomicU64::new(0);
    let mut child = cmd.stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).spawn().map_err(|_| Failure::Verifier)?;
    thread::scope(|scope| {
        let result = (|| {
            let stdout = child.stdout.take().ok_or(Failure::Io)?;
            let reader = thread::Builder::new().spawn_scoped(scope, || read_output(stdout, limit, &count)).map_err(|_| Failure::Io)?;
            let writer = child.stdin.take().map(|mut pipe| thread::Builder::new().spawn_scoped(scope, move || pipe.write_all(input))).transpose().map_err(|_| Failure::Io)?;
            let mut last = 0;
            let status = loop {
                cancelled(cancel)?;
                if start.elapsed() >= Duration::from_secs(90) {
                    return Err(Failure::Network);
                }
                let received = count.load(Ordering::Relaxed);
                if received > limit {
                    return Err(Failure::Invalid);
                }
                if received != last {
                    progress(received);
                    last = received;
                }
                if let Some(status) = child.try_wait().map_err(|_| Failure::Io)? {
                    break status;
                }
                thread::sleep(Duration::from_millis(32));
            };
            let output = reader.join().map_err(|_| Failure::Io)??;
            if !status.success() {
                return Err(failure);
            }
            if let Some(writer) = writer {
                writer.join().map_err(|_| Failure::Io)?.map_err(|_| Failure::Io)?;
            }
            if last != output.len() as u64 {
                progress(output.len() as u64);
            }
            cancelled(cancel)?;
            Ok(output)
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    })
}
