use super::*;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: u64 = 10_000_000;
const KEEP: usize = 5;

fn now() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
}

pub(super) struct Journal {
    path: PathBuf,
    file: File,
    lease: File,
    bytes: u64,
    burst: (Instant, u32),
}

fn guard(path: &Path) -> io::Result<File> {
    File::options().create(true).truncate(false).write(true).read(true).open(path)
}

fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for f in fs::read_dir(folder)? {
        let f = f?;
        if f.file_type()?.is_file()
            && f.file_name().to_str().is_some_and(|s| s.strip_prefix("syntra-").and_then(|s| s.strip_suffix(".log")).is_some_and(|s| s.len() == 39 && s.split('-').map(str::len).eq([16, 10, 11]) && s.bytes().all(|c| c == b'-' || c.is_ascii_digit())))
        {
            files.push(f.path());
        }
    }
    files.sort_unstable();
    Ok(files)
}

impl Journal {
    #[cfg(windows)]
    pub(super) fn interrupted(folder: &Path) -> bool {
        use std::io::{Read, Seek, SeekFrom};
        let Some(path) = files(folder).ok().and_then(|mut paths| paths.pop()) else { return false };
        let Ok(lease) = File::options().read(true).write(true).open(path.with_extension("lease")) else { return false };
        if lease.try_lock().is_err() {
            return false;
        }
        let Ok(mut file) = File::open(path) else { return false };
        let Ok(size) = file.metadata().map(|m| m.len()) else { return false };
        let mut tail = [0; 512];
        let len = size.min(tail.len() as u64) as usize;
        if file.seek(SeekFrom::Start(size - len as u64)).is_err() || file.read_exact(&mut tail[..len]).is_err() {
            return false;
        }
        let last = tail[..len].split(|b| *b == b'\n').rfind(|row| !row.is_empty()).unwrap_or_default();
        !last.windows(b" app.shutdown ".len()).any(|part| part == b" app.shutdown ")
    }

    #[cfg(windows)]
    pub(super) fn window_failed(&mut self, hresult: i32) -> io::Result<()> {
        self.append(&format!("{} WARN window window_failed hresult=0x{:08X}\n", now(), hresult as u32))
    }

    pub(super) fn open(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let lock = guard(&folder.join(".rotation"))?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(1) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => return Err(e.into()),
            }
        }
        let paths = files(folder)?;
        let mut count = paths.len();
        for path in paths {
            if count < KEEP {
                break;
            }
            let key = path.with_extension("lease");
            let lease = guard(&key)?;
            if lease.try_lock().is_err() {
                continue;
            }
            fs::remove_file(path)?;
            count -= 1;
            drop(lease);
            let _ = fs::remove_file(key);
        }
        if count >= KEEP {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        let ts = now();
        for i in 0..64 {
            let path = folder.join(format!("syntra-{ts:016}-{:010}-{i:011}.log", std::process::id()));
            let file = match File::create_new(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let lease = guard(&path.with_extension("lease"))?;
            lease.try_lock()?;
            return Ok(Self { path, file, lease, bytes: 0, burst: (Instant::now(), 0) });
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn append(&mut self, line: &str) -> io::Result<()> {
        if self.bytes + line.len() as u64 > LIMIT {
            self.file.flush()?;
            self.lease.unlock()?;
            *self = Self::open(self.path.parent().ok_or(io::ErrorKind::NotFound)?)?;
        }
        self.file.write_all(line.as_bytes())?;
        self.bytes += line.len() as u64;
        Ok(())
    }

    pub(super) fn event(&mut self, code: &'static str, warning: bool, correlation: u64, elapsed: u64, threshold: u64, size: usize) -> io::Result<()> {
        if self.burst.0.elapsed() >= Duration::from_secs(1) {
            self.burst = (Instant::now(), 0);
        }
        if self.burst.1 >= 64 && code != "app.shutdown" {
            return Ok(());
        }
        self.burst.1 += 1;
        let level = if warning { "WARN" } else { "INFO" };
        let stage = if code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b"._".contains(&b)) { code } else { "redacted" };
        let group = stage.split(['.', '_']).next().unwrap_or("app");
        let timestamp = now();
        let size = size.checked_next_power_of_two().unwrap_or(usize::MAX);
        self.append(&format!("{timestamp} {level} {group} {stage} id={correlation:016x} elapsed_ms={elapsed} threshold_ms={threshold} units_le={size}\n"))
    }
}
#[cfg(test)]
mod tests;
