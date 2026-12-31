use super::*;
use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: u64 = 10_000_000;
const KEEP: usize = 5;
const BURST: u32 = 64;
const WARNING_RESERVE: u32 = 64;
const RETRY: Duration = Duration::from_secs(60);

fn now() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
}

#[derive(Clone, Copy, Default)]
pub(super) struct Line {
    pub(super) code: &'static str,
    pub(super) warning: bool,
    pub(super) id: Option<u64>,
    pub(super) host: Option<u64>,
    pub(super) elapsed: u64,
    pub(super) threshold: u64,
    pub(super) size: usize,
}

pub(super) struct Journal {
    path: PathBuf,
    file: File,
    lease: File,
    bytes: u64,
    burst: (Instant, u32),
    suppressed: u64,
    rotated: bool,
}

pub(super) struct Recovering {
    folder: PathBuf,
    journal: Option<Journal>,
    retry: Option<Instant>,
    suppressed: u64,
    closed: bool,
}

impl Recovering {
    pub(super) fn open(folder: PathBuf) -> Self {
        let journal = Journal::open(&folder).ok();
        let retry = journal.is_none().then(|| Instant::now() + RETRY);
        Self { folder, journal, retry, suppressed: 0, closed: false }
    }

    pub(super) fn failed(&self) -> bool {
        self.retry.is_some()
    }

    #[cfg(windows)]
    pub(super) fn close(&mut self) {
        self.closed = true;
        self.journal = None;
    }

    pub(super) fn record(&mut self, line: Line, now: Instant) -> bool {
        self.attempt(now, |journal| journal.event(line, now))
    }

    #[cfg(windows)]
    pub(super) fn window_failed(&mut self, hresult: i32, now: Instant) {
        self.attempt(now, |journal| journal.window_failed(hresult).map(|()| true));
    }

    fn attempt(&mut self, now: Instant, write: impl Fn(&mut Journal) -> io::Result<bool>) -> bool {
        if self.closed || self.retry.is_some_and(|at| now < at) {
            return false;
        }
        let mut result = self.journal.as_mut().and_then(|journal| write(journal).ok());
        let rotated = self.journal.as_ref().is_some_and(|journal| journal.rotated);
        if result.is_none() && !rotated && (self.retry.is_some() || self.journal.is_none()) {
            self.suppressed += self.journal.take().map_or(0, |journal| journal.suppressed);
            if let Ok(mut journal) = Journal::open(&self.folder) {
                journal.suppressed = std::mem::take(&mut self.suppressed);
                self.journal = Some(journal);
            }
            result = self.journal.as_mut().and_then(|journal| write(journal).ok());
        }
        self.retry = result.is_none().then(|| now + RETRY);
        result.unwrap_or(false)
    }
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
        self.rotated = false;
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
            let Ok(lease) = guard(&key) else { continue };
            if lease.try_lock().is_err() || fs::remove_file(path).is_err() {
                continue;
            }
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
            return Self::begin(path, file, ts);
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn begin(path: PathBuf, file: File, ts: u128) -> io::Result<Self> {
        let log = path.clone();
        let key = path.with_extension("lease");
        let opened = guard(&key).and_then(move |lease| {
            lease.try_lock()?;
            let mut journal = Self { path, file, lease, bytes: 0, burst: (Instant::now(), 0), suppressed: 0, rotated: false };
            let build = if cfg!(debug_assertions) { "debug" } else { "release" };
            journal.write(&format!("{ts} INFO app app.build version={} platform={} arch={} build={build}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH))?;
            Ok(journal)
        });
        if opened.is_err() {
            let _ = fs::remove_file(log);
            let _ = fs::remove_file(key);
        }
        opened
    }

    fn append(&mut self, line: &str) -> io::Result<()> {
        if self.bytes + line.len() as u64 > LIMIT {
            self.file.flush()?;
            let folder = self.path.parent().ok_or(io::ErrorKind::NotFound)?;
            let _ = self.lease.unlock();
            self.rotated = true;
            match Self::open(folder) {
                Ok(next) => *self = Self { burst: self.burst, suppressed: self.suppressed, rotated: true, ..next },
                Err(error) => {
                    let _ = self.lease.try_lock();
                    return Err(error);
                }
            }
        }
        self.write(line)
    }

    fn write(&mut self, line: &str) -> io::Result<()> {
        if let Err(error) = self.file.write_all(line.as_bytes()) {
            let _ = self.file.set_len(self.bytes);
            let _ = self.file.seek(SeekFrom::Start(self.bytes));
            return Err(error);
        }
        self.bytes += line.len() as u64;
        Ok(())
    }

    pub(super) fn event(&mut self, line: Line, at: Instant) -> io::Result<bool> {
        let Line { code, warning, id, host, elapsed, threshold, size } = line;
        self.rotated = false;
        if at.saturating_duration_since(self.burst.0) >= Duration::from_secs(1) || code == "app.shutdown" {
            if self.suppressed > 0 {
                self.append(&format!("{} WARN journal journal.suppressed suppressed={}\n", now(), self.suppressed))?;
                self.suppressed = 0;
            }
            self.burst = (at, 0);
        }
        if self.burst.1 >= if warning { BURST + WARNING_RESERVE } else { BURST } {
            self.suppressed += 1;
            return Ok(false);
        }
        self.burst.1 += 1;
        let level = if warning { "WARN" } else { "INFO" };
        let stage = if code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b"._".contains(&b)) { code } else { "redacted" };
        let group = stage.split(['.', '_']).next().unwrap_or("app");
        let timestamp = now();
        let correlation: String = [("id", id), ("host", host)].into_iter().filter_map(|(name, value)| Some(format!(" {name}={:016x}", value?))).collect();
        let size = size.checked_next_power_of_two().unwrap_or(usize::MAX);
        self.append(&format!("{timestamp} {level} {group} {stage}{correlation} elapsed_ms={elapsed} threshold_ms={threshold} units_le={size}\n"))?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests;
