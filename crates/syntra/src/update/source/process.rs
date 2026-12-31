use super::*;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::{Command, Stdio};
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

fn clean(file: &Path) -> Result<Command, Failure> {
    let mut cmd = Command::new(file);
    cmd.env_clear().stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let dir = system()?;
        cmd.creation_flags(0x0800_0000).env("SystemRoot", dir.parent().ok_or(Failure::Verifier)?).env("PATH", &dir).current_dir(dir);
    }
    #[cfg(target_os = "linux")]
    cmd.current_dir("/");
    Ok(cmd)
}

pub(super) fn version(path: &Path, cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let mut child = clean(path)?.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|error| {
        let cause = crate::update::install::io(error);
        if cause == Failure::Busy {
            Failure::Busy
        } else {
            Failure::Invalid
        }
    })?;
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) || start.elapsed() >= Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::Invalid);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return bounded(child.stdout.take().ok_or(Failure::Invalid)?, 256, cancel, Failure::Invalid, &mut |_| {}),
            Ok(Some(_)) => return Err(Failure::Invalid),
            Ok(None) => thread::sleep(Duration::from_millis(32)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Io);
            }
        }
    }
}
