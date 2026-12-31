use super::*;
use syntra_core::quota::{Interruption, SessionMark};
use syntra_providers::history::EntryKind;

const RECENT: u64 = 256 << 10;
const READS: usize = 8;
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 250 });
const FIRST_READ: Duration = Duration::from_secs(5);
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
        let mark = wait.mark.clone()?;
        Some(Self::new(wait, home, started, Task::Compare { token, mark }))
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
        let found = Roots::for_login(self.home.clone(), &self.scope, port, cancel).and_then(|roots| match &self.task {
            Task::Mark { stopped_ms } => roots.mark(port, cancel, &self.external, *stopped_ms, self.started).map(Finding::Marked),
            Task::Compare { mark, .. } => roots.since(port, cancel, &self.external, mark),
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
    fn for_login(home: TargetPath, scope: &QuotaScope, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Self> {
        let Some(directory) = scope.config_dir() else { return Self::new(home, scope.provider, port, cancel) };
        let Capability::Local { format, .. } = capability(scope.provider) else { return Err(Error::Unsupported) };
        let base = format!("{}/{directory}", home.path.trim_end_matches(['/', '\\']));
        Self::at(home, format, &base, port, cancel)
    }

    fn slice(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, range: std::ops::Range<u64>, size: u64) -> Result<Vec<u8>> {
        let file = self.file(relative);
        let mut data = Vec::new();
        while range.start + (data.len() as u64) < range.end {
            cancel.check()?;
            let offset = range.start + data.len() as u64;
            let Reply::Bytes { bytes, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit: CHUNK }, cancel)? else { return Err(Error::InvalidData) };
            if total != size {
                return Err(Error::Busy);
            }
            if bytes.0.is_empty() {
                return Err(Error::InvalidData);
            }
            data.extend_from_slice(&bytes.0);
        }
        data.truncate((range.end - range.start) as usize);
        Ok(data)
    }

    fn only_file(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId) -> Result<String> {
        let suffix = self.format.suffix(session.as_str());
        let mut folders: Vec<String> = self.format.location().2.iter().map(|s| s.to_string()).collect();
        let mut found = None;
        let mut visited = 0;
        while let Some(folder) = folders.pop() {
            match self.verify(port, cancel, &folder, true) {
                Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => continue,
                checked => checked?,
            };
            let mut after = None;
            loop {
                cancel.check()?;
                let request = Request::List { path: self.file(&folder).path.to_string(), after: after.clone(), limit: 256 };
                let Reply::Entries { entries, truncated } = port.request(&self.root.target, request, cancel)? else { return Err(Error::InvalidData) };
                if truncated && entries.last().is_none_or(|entry| Some(&entry.name) <= after.as_ref()) {
                    return Err(Error::InvalidData);
                }
                visited += entries.len();
                if visited > MAX_FILES {
                    return Err(Error::TooLarge);
                }
                after = entries.last().map(|entry| entry.name.clone());
                for entry in entries {
                    let relative = format!("{folder}/{}", entry.name);
                    if !self.format.discover(&relative, entry.directory) {
                        continue;
                    }
                    if entry.directory {
                        folders.push(relative);
                    } else if relative.ends_with(&suffix) && found.replace(relative).is_some() {
                        return Err(Error::InvalidData);
                    }
                }
                if !truncated {
                    break;
                }
            }
        }
        found.ok_or(Error::InvalidData)
    }

    pub(super) fn mark(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId, stopped_ms: i64, started: Instant) -> Result<SessionMark> {
        let relative = self.only_file(port, cancel, session)?;
        let mut first = None;
        let mut last = None;
        for read in 0..READS {
            if read > 0 {
                std::thread::sleep(PAUSE);
            }
            cancel.check()?;
            let size = self.verify(port, cancel, &relative, false)?.size;
            let start = size.saturating_sub(RECENT);
            let recent = match self.slice(port, cancel, &relative, start..size, size) {
                Err(Error::Busy) => Vec::new(),
                recent => recent?,
            };
            if first.is_none() && started.elapsed() > FIRST_READ {
                return Err(Error::Busy);
            }
            let first = *first.get_or_insert(size);
            let current = (size, fingerprint(&recent));
            if !recent.ends_with(b"\n") || last.replace(current) != Some(current) {
                continue;
            }
            let stat = self.verify(port, cancel, &relative, false)?;
            let file = self.parse_file(port, cancel, &relative, stat, ReadMode::Preview)?;
            let preview = file.parser.finish_preview(file.complete).map_err(parse_error)?;
            if &preview.source.session != session || !self.settled(&recent, start, first, stopped_ms)? {
                return Err(Error::InvalidData);
            }
            return Ok(SessionMark { relative, size, tail: current.1 });
        }
        Err(Error::Busy)
    }

    fn settled(&self, recent: &[u8], start: u64, first: u64, stopped_ms: i64) -> Result<bool> {
        let mut end = start + recent.len() as u64;
        for line in recent.split_inclusive(|byte| *byte == b'\n').rev() {
            let begin = end - line.len() as u64;
            if begin == start && start > 0 {
                break;
            }
            if !line.trim_ascii().is_empty() {
                let entry = self.format.entry(line).map_err(parse_error)?;
                let late = end > first;
                match (entry.kind, entry.at_ms) {
                    (EntryKind::Prompt, None) => return Ok(false),
                    (EntryKind::Prompt, _) if late => return Ok(false),
                    (EntryKind::Prompt | EntryKind::Other, Some(at)) if at > stopped_ms => return Ok(false),
                    (_, Some(at)) if at <= stopped_ms && !late => return Ok(true),
                    _ => {}
                }
            }
            end = begin;
        }
        Ok(false)
    }

    pub(super) fn since(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId, mark: &SessionMark) -> Result<Finding> {
        if self.only_file(port, cancel, session)? != mark.relative {
            return Err(Error::InvalidData);
        }
        let size = self.verify(port, cancel, &mark.relative, false)?.size;
        if size < mark.size || size - mark.size > APPENDED_LIMIT {
            return Err(Error::InvalidData);
        }
        let start = mark.size.saturating_sub(RECENT);
        let data = self.slice(port, cancel, &mark.relative, start..size, size)?;
        let (known, appended) = data.split_at((mark.size - start) as usize);
        if fingerprint(known) != mark.tail || !data.ends_with(b"\n") {
            return Err(Error::InvalidData);
        }
        let mut finding = Finding::Unchanged;
        for line in appended.split_inclusive(|byte| *byte == b'\n').filter(|line| !line.trim_ascii().is_empty()) {
            match self.format.entry(line).map_err(parse_error)?.kind {
                EntryKind::Prompt => return Ok(Finding::Continued),
                EntryKind::Service => {}
                EntryKind::Answer | EntryKind::Other => finding = Finding::Uncertain,
            }
        }
        Ok(finding)
    }
}
