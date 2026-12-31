use super::*;
use syntra_core::quota::{Interruption, SessionMark, SessionWatch};

const TAIL: u64 = 4096;
const RECENT: u64 = 256 << 10;
const APPENDED_LIMIT: u64 = 16 << 20;

pub(crate) struct Probe {
    pub session: SessionId,
    pub generation: NativeId,
    pub started: Instant,
    home: TargetPath,
    scope: QuotaScope,
    external: NativeId,
    task: Task,
}

enum Task {
    Mark { stopped_ms: i64 },
    Compare { token: NativeId, mark: SessionMark },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Finding {
    Marked(SessionMark),
    Unchanged,
    Continued,
    Uncertain,
}

impl Probe {
    pub(crate) fn mark(wait: &Interruption, home: &str, stopped_ms: i64, started: Instant) -> Self {
        Self::new(wait, home, started, Task::Mark { stopped_ms })
    }

    pub(crate) fn compare(wait: &Interruption, home: &str, token: NativeId, started: Instant) -> Option<Self> {
        let SessionWatch::Marked(mark) = &wait.watch else { return None };
        Some(Self::new(wait, home, started, Task::Compare { token, mark: mark.clone() }))
    }

    fn new(wait: &Interruption, home: &str, started: Instant, task: Task) -> Self {
        let home = TargetPath { target: wait.scope.target.clone(), path: home.into() };
        Self { session: wait.session, generation: wait.generation.clone(), started, home, scope: wait.scope.clone(), external: wait.external.clone(), task }
    }

    pub(crate) fn token(&self) -> Option<&NativeId> {
        match &self.task {
            Task::Mark { .. } => None,
            Task::Compare { token, .. } => Some(token),
        }
    }

    pub(crate) fn run(&self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Finding> {
        let found = Roots::for_login(self.home.clone(), &self.scope).and_then(|roots| match &self.task {
            Task::Mark { stopped_ms } => roots.mark(port, cancel, &self.external, *stopped_ms).map(Finding::Marked),
            Task::Compare { mark, .. } => roots.since(port, cancel, mark),
        });
        match found {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(_) => Ok(Finding::Uncertain),
            found => found,
        }
    }
}

fn fingerprint(tail: &[u8]) -> u64 {
    Sha256::digest(tail).iter().take(8).fold(0, |hash, byte| hash << 8 | u64::from(*byte))
}

impl Roots {
    fn for_login(home: TargetPath, scope: &QuotaScope) -> Result<Self> {
        let mut roots = Self::new(home.clone(), scope.provider)?;
        if let Some(directory) = scope.config_dir() {
            roots.root.path = format!("{}/{directory}", home.path.trim_end_matches(['/', '\\'])).into();
        }
        Ok(roots)
    }

    fn slice(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, range: std::ops::Range<u64>, size: u64) -> Result<Vec<u8>> {
        let file = self.file(relative);
        let mut data = Vec::new();
        while range.start + (data.len() as u64) < range.end {
            cancel.check()?;
            let offset = range.start + data.len() as u64;
            let Reply::Bytes { bytes, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit: CHUNK }, cancel)? else { return Err(Error::InvalidData) };
            if bytes.0.is_empty() || total != size {
                return Err(Error::InvalidData);
            }
            data.extend_from_slice(&bytes.0);
        }
        data.truncate((range.end - range.start) as usize);
        Ok(data)
    }

    fn mark(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId, stopped_ms: i64) -> Result<SessionMark> {
        let listing = self.scan_matching(port, cancel, Some(&self.format.suffix(session.as_str())))?;
        let [row] = listing.rows.as_slice() else { return Err(Error::InvalidData) };
        let relative = row.file.path.strip_prefix(self.root.path.as_ref()).and_then(|path| path.strip_prefix('/')).ok_or(Error::InvalidData)?;
        let size = self.verify(port, cancel, relative, false)?.size;
        let start = size.saturating_sub(RECENT);
        let recent = self.slice(port, cancel, relative, start..size, size)?;
        if !recent.ends_with(b"\n") || !self.settled(&recent, start == 0, stopped_ms)? {
            return Err(Error::InvalidData);
        }
        let tail = fingerprint(&recent[recent.len().saturating_sub(TAIL as usize)..]);
        Ok(SessionMark { relative: relative.to_owned(), size, tail })
    }

    fn settled(&self, recent: &[u8], whole: bool, stopped_ms: i64) -> Result<bool> {
        let mut lines: Vec<_> = recent.split_inclusive(|byte| *byte == b'\n').collect();
        if !whole {
            lines.remove(0);
        }
        for line in lines.into_iter().rev().filter(|line| !line.trim_ascii().is_empty()) {
            let entry = self.format.entry(line).map_err(parse_error)?;
            if entry.at_ms.is_some_and(|at| at <= stopped_ms) {
                return Ok(true);
            }
            if entry.prompt {
                return Ok(false);
            }
        }
        Ok(whole)
    }

    fn since(&self, port: &dyn WorkPort, cancel: &Cancellation, mark: &SessionMark) -> Result<Finding> {
        if !self.format.discover(&mark.relative, false) {
            return Err(Error::InvalidData);
        }
        let size = self.verify(port, cancel, &mark.relative, false)?.size;
        if size < mark.size || size - mark.size > APPENDED_LIMIT {
            return Err(Error::InvalidData);
        }
        let start = mark.size.saturating_sub(TAIL);
        let data = self.slice(port, cancel, &mark.relative, start..size, size)?;
        let (known, appended) = data.split_at((mark.size - start) as usize);
        if fingerprint(known) != mark.tail || !data.ends_with(b"\n") {
            return Err(Error::InvalidData);
        }
        for line in appended.split_inclusive(|byte| *byte == b'\n').filter(|line| !line.trim_ascii().is_empty()) {
            if self.format.entry(line).map_err(parse_error)?.prompt {
                return Ok(Finding::Continued);
            }
        }
        Ok(Finding::Unchanged)
    }
}
