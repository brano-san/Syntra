use super::*;
use syntra_core::quota::{Interruption, SessionMark};
use syntra_providers::history::{Activity, EntryKind, Turn};

const RECENT: u64 = 256 << 10;
const READS: usize = 8;
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 250 });
const FIRST_READ: Duration = Duration::from_secs(2);
const APPENDED_LIMIT: u64 = if cfg!(test) { 64 << 10 } else { 16 << 20 };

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
    Look { token: NativeId, mark: Option<SessionMark>, project: TargetPath, stopped_ms: i64 },
}

#[derive(Default)]
pub(crate) struct Look {
    pub checked: bool,
    pub read: bool,
    pub missing: bool,
    pub torn: bool,
    pub prompts: u32,
    pub steps: u32,
    pub turn: Option<Turn>,
    pub stamp: u64,
    pub modified_ms: i64,
    pub records: Vec<(i64, Record)>,
}

pub(crate) enum Finding {
    Marked(SessionMark),
    Looked(Look),
    Unmarked,
}

struct Tail {
    start: u64,
    data: Vec<u8>,
    known: bool,
    moved: bool,
    stat: FileStat,
}

impl Probe {
    pub(crate) fn mark(wait: &Interruption, home: &str, started: Instant) -> Self {
        Self::new(wait, home, started, Task::Mark { stopped_ms: wait.interrupted_ms })
    }

    pub(crate) fn look(wait: &Interruption, home: &str, token: NativeId, started: Instant) -> Self {
        Self::new(wait, home, started, Task::Look { token, mark: wait.mark.clone(), project: wait.root.clone(), stopped_ms: wait.interrupted_ms })
    }

    fn new(wait: &Interruption, home: &str, started: Instant, task: Task) -> Self {
        let home = TargetPath { target: wait.scope.target.clone(), path: home.into() };
        Self { session: wait.session, generation: wait.generation.clone(), started, home, scope: wait.scope.clone(), external: wait.external.clone(), task }
    }

    pub(crate) fn token(&self) -> Option<&NativeId> {
        match &self.task {
            Task::Mark { .. } => None,
            Task::Look { token, .. } => Some(token),
        }
    }

    pub(crate) fn run(&self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Finding> {
        let found = Roots::for_login(self.home.clone(), &self.scope, port, cancel).and_then(|roots| match &self.task {
            Task::Mark { stopped_ms } => roots.mark(port, cancel, &self.external, self.started, *stopped_ms).map(Finding::Marked),
            Task::Look { mark, project, stopped_ms, .. } => roots.for_project(Some(project)).look(port, cancel, &self.external, mark.as_ref(), *stopped_ms, &self.generation).map(Finding::Looked),
        });
        match (found, &self.task) {
            (Err(Error::Cancelled), _) => Err(Error::Cancelled),
            (Err(_), Task::Mark { .. }) => Ok(Finding::Unmarked),
            (Err(_), Task::Look { .. }) => Ok(Finding::Looked(Look::default())),
            (found, _) => found,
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

    pub(super) fn slice(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, range: std::ops::Range<u64>, size: u64) -> Result<Vec<u8>> {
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

    pub(super) fn session_files(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId) -> Result<(Vec<String>, bool)> {
        let suffix = self.format.suffix(session.as_str());
        let mut folders: Vec<String> = self.format.location().2.iter().map(|s| s.to_string()).collect();
        let mut found = Vec::new();
        let mut complete = true;
        let mut visited = 0;
        while let Some(folder) = folders.pop() {
            match self.verify(port, cancel, &folder, true) {
                Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => continue,
                Err(error) if interrupted(&error) => return Err(error),
                Err(_) => {
                    complete = false;
                    continue;
                }
                Ok(_) => {}
            }
            let mut after = None;
            loop {
                cancel.check()?;
                let request = Request::List { path: self.file(&folder).path.to_string(), after: after.clone(), limit: 256 };
                let (entries, truncated) = match port.request(&self.root.target, request, cancel) {
                    Ok(Reply::Entries { entries, truncated }) => (entries, truncated),
                    Err(error) if interrupted(&error) => return Err(error),
                    _ => {
                        complete = false;
                        break;
                    }
                };
                visited += entries.len();
                if visited > MAX_FILES || truncated && entries.last().is_none_or(|entry| Some(&entry.name) <= after.as_ref()) {
                    return Ok((found, false));
                }
                after = entries.last().map(|entry| entry.name.clone());
                for entry in entries {
                    let relative = format!("{folder}/{}", entry.name);
                    if !self.format.discover(&relative, entry.directory) {
                        continue;
                    }
                    if self.format == Format::Kimi && entry.directory {
                        let journal = format!("{relative}/{suffix}");
                        match self.verify(port, cancel, &journal, false) {
                            Ok(_) => found.push(journal),
                            Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => {}
                            Err(error) if interrupted(&error) => return Err(error),
                            Err(_) => complete = false,
                        }
                    } else if entry.directory {
                        folders.push(relative);
                    } else if relative.ends_with(&suffix) {
                        found.push(relative);
                    }
                }
                if !truncated {
                    break;
                }
            }
        }
        Ok((found, complete))
    }

    pub(super) fn mark(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId, started: Instant, stopped_ms: i64) -> Result<SessionMark> {
        let (mut files, complete) = self.session_files(port, cancel, session)?;
        let relative = files.pop().filter(|_| complete && files.is_empty()).ok_or(Error::InvalidData)?;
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
            if first < start {
                return Err(Error::InvalidData);
            }
            let known = (first.min(size) - start) as usize;
            let mut cut = start > 0;
            let mut begin = 0;
            let mut at = None;
            for line in recent.split_inclusive(|byte| *byte == b'\n') {
                let late = begin >= known;
                let partial = start > 0 && begin == 0 && !late;
                begin += line.len();
                if partial || line.trim_ascii().is_empty() {
                    continue;
                }
                let entry = self.format.entry(line).map_err(parse_error)?;
                at = entry.at_ms.or(at);
                let after = at.is_some_and(|at| at > stopped_ms);
                let missed = cut && after;
                cut &= at.is_none();
                if missed || (late || after) && matches!(entry.kind, EntryKind::Prompt | EntryKind::Command | EntryKind::Started) {
                    return Err(Error::InvalidData);
                }
            }
            if cut {
                return Err(Error::InvalidData);
            }
            return Ok(SessionMark { relative, size, tail: current.1 });
        }
        Err(Error::Busy)
    }

    fn tail(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, mark: Option<&SessionMark>) -> Result<Tail> {
        let stat = self.verify(port, cancel, relative, false)?;
        let size = stat.size;
        let read = |range| self.slice(port, cancel, relative, range, size);
        let result = (|| {
            let known = match mark.filter(|mark| mark.relative == relative && mark.size <= size) {
                Some(mark) => fingerprint(&read(mark.size.saturating_sub(RECENT)..mark.size)?) == mark.tail,
                None => false,
            };
            let start = size.saturating_sub(APPENDED_LIMIT).max(mark.filter(|_| known).map_or(0, |mark| mark.size));
            Ok((known, start, read(start..size)?))
        })();
        let (known, start, data) = match result {
            Err(Error::Busy) => return Ok(Tail { start: size, data: Vec::new(), known: false, moved: true, stat }),
            result => result?,
        };
        let moved = self.verify(port, cancel, relative, false)? != stat;
        Ok(Tail { start, data, known, moved, stat })
    }

    pub(super) fn look(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId, mark: Option<&SessionMark>, stopped_ms: i64, generation: &NativeId) -> Result<Look> {
        let (files, complete) = self.session_files(port, cancel, session)?;
        let mut look = Look { checked: complete && files.len() == 1, read: complete && !files.is_empty(), missing: complete && files.is_empty(), ..Look::default() };
        let mut stamp = Sha256::new();
        for relative in &files {
            let tail = match self.tail(port, cancel, relative, mark) {
                Ok(tail) => tail,
                Err(error) if interrupted(&error) => return Err(error),
                Err(_) => {
                    look.checked = false;
                    look.read = false;
                    continue;
                }
            };
            stamp.update(relative);
            stamp.update(tail.stat.size.to_le_bytes());
            stamp.update(tail.stat.modified_ms.to_le_bytes());
            look.modified_ms = look.modified_ms.max(tail.stat.modified_ms);
            look.checked &= tail.known && !tail.moved;
            look.read &= !tail.moved;
            look.torn |= tail.moved || !tail.data.is_empty() && !tail.data.ends_with(b"\n");
            let begin = mark.filter(|_| tail.known).map_or(0, |mark| mark.size);
            let cut = tail.start > begin;
            let mut overflow = cut && tail.known;
            let mut activity = Activity::default();
            let mut appended = Vec::new();
            let mut at = None;
            for line in tail.data.split_inclusive(|byte| *byte == b'\n').skip(usize::from(cut)).filter(|line| !line.trim_ascii().is_empty()) {
                cancel.check()?;
                let Ok(entry) = self.format.entry(line) else {
                    look.checked &= !line.ends_with(b"\n");
                    continue;
                };
                overflow |= cut && at.is_none() && entry.at_ms.is_some_and(|at| at > stopped_ms);
                at = entry.at_ms.or(at);
                if tail.known || at.is_some_and(|at| at > stopped_ms) {
                    activity.observe(entry);
                    if activity.steps > 0 {
                        appended.push(line);
                    }
                }
            }
            if overflow || cut && at.is_none() {
                activity.prompts += 1;
                activity.steps += 1;
                look.records.clear();
            } else if activity.prompts > 0 && activity.steps > look.steps {
                look.records = self.appended(port, cancel, relative, &tail.stat, &appended, generation)?;
            }
            look.prompts += activity.prompts;
            look.steps += activity.steps;
            look.turn = look.turn.max(activity.turn);
        }
        look.stamp = stamp.finalize().iter().take(8).fold(0, |hash, byte| hash << 8 | u64::from(*byte));
        Ok(look)
    }

    fn appended(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, stat: &FileStat, lines: &[&[u8]], generation: &NativeId) -> Result<Vec<(i64, Record)>> {
        let mut parser = self.format.preview(self.file(relative), self.profile, stat.size);
        let parsed = lines.iter().try_for_each(|line| parser.line(line)).and_then(|()| parser.segment());
        let Ok(mut archive) = parsed else { return Ok(Vec::new()) };
        self.filter_attachments(port, cancel, &mut archive, &mut 0)?;
        let rename = |key: &mut NativeId| *key = format!("{}/{}", key.as_str(), generation.as_str()).into();
        for (_, record) in &mut archive.records {
            match record {
                Record::User { key, .. } | Record::Assistant { key, .. } | Record::Tool { key, .. } | Record::Result { key, .. } => rename(key),
                Record::Image { key, operation, .. } => {
                    rename(key);
                    if let Some(operation) = operation {
                        rename(operation);
                    }
                }
                Record::Notice(_) => {}
            }
        }
        Ok(archive.records)
    }
}
