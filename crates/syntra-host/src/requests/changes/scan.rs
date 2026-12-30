use super::*;
use std::collections::HashSet;
use std::path::Component;

const MAX_FILES: usize = 128;
const MAX_NAMES: usize = 64 << 10;
const MAX_OUTPUT: usize = 4 << 20;
const UNTRACKED_BYTES: u64 = 32 << 20;

pub(super) struct Git<'a> {
    exe: String,
    launch: Launch,
    unfiltered: usize,
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl<'a> Git<'a> {
    pub(super) fn new(root: &Path, stop: &'a AtomicBool) -> Result<Self, HostError> {
        let cwd = root.to_str().ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "non-Unicode path"))?;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::env::split_paths(&path).filter(|dir| dir.is_absolute());
        let path = std::env::join_paths(dirs).map_err(|_| HostError::new(HostErrorKind::Io, "invalid PATH"))?;
        let mut launch = Launch {
            program: Program::Named(if cfg!(windows) { "git.exe" } else { "git" }.into()),
            cwd: cwd.into(),
            args: ["--no-pager", "--literal-pathspecs", "--no-replace-objects", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "maintenance.auto=false", "-c", "submodule.recurse=false"].map(str::to_owned).into(),
            env: [
                "GIT_DIR",
                "GIT_WORK_TREE",
                "GIT_COMMON_DIR",
                "GIT_INDEX_FILE",
                "GIT_OBJECT_DIRECTORY",
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                "GIT_CONFIG",
                "GIT_CONFIG_PARAMETERS",
                "GIT_CONFIG_COUNT",
                "GIT_EXTERNAL_DIFF",
                "GIT_TRACE",
                "GIT_TRACE2",
                "GIT_TRACE2_EVENT",
                "GIT_TRACE2_PERF",
            ]
            .map(|name| (name.into(), None))
            .into(),
        };
        launch.env.extend([("PATH", path.to_string_lossy().as_ref()), ("GIT_OPTIONAL_LOCKS", "0"), ("GIT_ALLOW_PROTOCOL", ""), ("GIT_NO_LAZY_FETCH", "1"), ("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C")].map(|(key, value)| (key.into(), Some(value.into()))));
        let exe = resolve::prepare(&mut launch)?;
        let mut git = Self { exe, unfiltered: launch.args.len(), launch, stop, deadline: Instant::now() + Duration::from_secs(10) };
        let (keys, truncated) = git.run(&["config", "--name-only", "--list", "-z"])?;
        let mut filters = HashSet::new();
        for key in keys.split(|b| *b == 0).filter(|key| key.starts_with(b"filter.")) {
            let key = std::str::from_utf8(key).map_err(|_| HostError::new(HostErrorKind::Unsupported, "invalid Git filter"))?;
            if let Some((filter, "clean" | "process")) = key.rsplit_once('.') {
                if truncated || filter.len() > 128 || filter.chars().any(|c| c.is_control() || c == '=') || filters.len() > 32 {
                    return Err(HostError::new(HostErrorKind::Unsupported, "invalid Git filters"));
                }
                if filters.insert(filter) {
                    for setting in ["clean=", "process=", "required=false"] {
                        git.launch.args.extend(["-c".into(), format!("{filter}.{setting}")]);
                    }
                }
            }
        }
        if truncated {
            return Err(HostError::new(HostErrorKind::TooLarge, "too many Git settings"));
        }
        Ok(git)
    }

    pub(super) fn until(mut self, deadline: Instant) -> Self {
        self.deadline = deadline;
        self
    }

    pub(super) fn with_filters(mut self) -> Self {
        self.launch.args.truncate(self.unfiltered);
        self
    }

    pub(super) fn set(&mut self, name: &str, value: &str) {
        self.launch.env.push((name.into(), Some(value.into())));
    }

    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    fn launch(&self, args: &[&str]) -> Launch {
        let mut launch = self.launch.clone();
        launch.args.extend(args.iter().map(|arg| (*arg).into()));
        launch
    }

    pub(super) fn run(&self, args: &[&str]) -> Result<(Vec<u8>, bool), HostError> {
        self.limited(args, MAX_OUTPUT)
    }

    pub(super) fn limited(&self, args: &[&str], limit: usize) -> Result<(Vec<u8>, bool), HostError> {
        process::capture(&self.exe, &self.launch(args), limit, self.deadline.saturating_duration_since(Instant::now()), self.stop)
    }

    pub(super) fn stream(&self, args: &[&str], input: Vec<u8>) -> Result<Stream<'a>, HostError> {
        let mut tree = process::Tree::start(&self.exe, &self.launch(args), true, false)?;
        let mut stdin = tree.child.stdin.take().ok_or_else(|| io::Error::other("no stdin"))?;
        let mut stdout = tree.child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
        std::thread::Builder::new().spawn(move || stdin.write_all(&input))?;
        let (tx, output) = bounded(4);
        std::thread::Builder::new().spawn(move || loop {
            let mut chunk = vec![0; 64 << 10];
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => chunk.truncate(n),
            }
            if tx.send(chunk).is_err() {
                break;
            }
        })?;
        Ok(Stream { tree, output, chunk: Vec::new(), at: 0, stop: self.stop, deadline: self.deadline })
    }

    pub(super) fn complete(&self, args: &[&str]) -> Result<Vec<u8>, HostError> {
        let (bytes, cut) = self.run(args)?;
        if cut {
            return Err(HostError::new(HostErrorKind::TooLarge, "Git output too large"));
        }
        Ok(bytes)
    }
}

pub(super) struct Stream<'a> {
    tree: process::Tree,
    output: Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    at: usize,
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl Stream<'_> {
    fn available(&mut self) -> Result<&[u8], HostError> {
        while self.at == self.chunk.len() {
            check(self.stop)?;
            if Instant::now() >= self.deadline {
                return Err(HostError::new(HostErrorKind::Io, "command timed out"));
            }
            match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(chunk) => (self.chunk, self.at) = (chunk, 0),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(&[]),
            }
        }
        Ok(&self.chunk[self.at..])
    }

    pub(super) fn matches(&mut self, mut expected: &[u8]) -> Result<bool, HostError> {
        while !expected.is_empty() {
            let available = self.available()?;
            let size = available.len().min(expected.len());
            if size == 0 || available[..size] != expected[..size] {
                return Ok(false);
            }
            self.at += size;
            expected = &expected[size..];
        }
        Ok(true)
    }

    pub(super) fn ended(&mut self) -> Result<bool, HostError> {
        Ok(self.available()?.is_empty())
    }
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        self.tree.stop(true);
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    added: u64,
    deleted: u64,
    binary: bool,
}

impl Counts {
    fn apply(self, stats: &mut GitStats, path: &str) {
        stats.additions += self.added;
        stats.deletions += self.deleted;
        if let Some(file) = stats.files.iter_mut().find(|file| file.path == path) {
            file.additions += self.added;
            file.deletions += self.deleted;
            file.binary |= self.binary;
        }
    }
}

pub(super) fn open_file(root: &Path, path: &str, limit: u64) -> Option<File> {
    let mut full = root.to_owned();
    for part in Path::new(path).components() {
        let Component::Normal(name) = part else { return None };
        if cfg!(windows) && name.to_string_lossy().contains(':') {
            return None;
        }
        full.push(name);
        let meta = full.symlink_metadata().ok()?;
        if files::linked(&meta) {
            return None;
        }
    }
    let meta = full.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(::windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    let file = options.open(full).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || files::linked(&meta) || meta.len() > limit {
        return None;
    }
    Some(file)
}

fn one_side(root: &Path, path: &str, budget: &mut u64, stop: &AtomicBool) -> Option<Counts> {
    let mut file = open_file(root, path, *budget)?;
    let mut buf = [0; 32 << 10];
    let mut lines = 0;
    let mut last = None;
    loop {
        check(stop).ok()?;
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            return Some(Counts { added: lines + u64::from(last.is_some_and(|c| c != b'\n')), ..Counts::default() });
        }
        *budget = budget.checked_sub(n as u64)?;
        if memchr::memchr(0, &buf[..n]).is_some() {
            return Some(Counts { binary: true, ..Counts::default() });
        }
        lines += memchr::memchr_iter(b'\n', &buf[..n]).count() as u64;
        last = Some(buf[n - 1]);
    }
}

pub(super) fn records(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split_inclusive(|b| *b == 0).filter_map(|s| s.strip_suffix(&[0]))
}

fn numstat(stats: &mut GitStats, data: &[u8]) {
    let mut fields = records(data);
    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, |b| *b == b'\t');
        let (Some(a), Some(d), Some(mut path)) = (parts.next(), parts.next(), parts.next()) else {
            stats.partial = true;
            continue;
        };
        if path.is_empty() {
            let Some(name) = fields.nth(1) else {
                stats.partial = true;
                break;
            };
            path = name;
        }
        let number = |bytes| std::str::from_utf8(bytes).ok()?.parse::<u64>().ok();
        let counts = if a == b"-" && d == b"-" {
            Counts { binary: true, ..Counts::default() }
        } else if let (Some(added), Some(deleted)) = (number(a), number(d)) {
            Counts { added, deleted, binary: false }
        } else {
            stats.partial = true;
            continue;
        };
        counts.apply(stats, &String::from_utf8_lossy(path));
    }
}

pub(super) fn read(root: &Path, include_untracked: bool, stop: &AtomicBool) -> Result<GitStats, HostError> {
    let git = Git::new(root, stop)?;
    let untracked = if include_untracked { "--untracked-files=all" } else { "--untracked-files=no" };
    let (data, partial) = git.run(&["status", "--porcelain=v2", "-z", "--branch", "--no-ahead-behind", "--find-renames", "--ignore-submodules=all", untracked])?;
    let mut stats = GitStats { worktree: git.launch.cwd.clone(), partial, ..GitStats::default() };
    let mut entries = records(&data);
    let mut baseline = None;
    let mut budget = UNTRACKED_BYTES;
    let mut names = MAX_NAMES;
    let mut visited = 0;
    while let Some(record) = entries.next() {
        check(stop)?;
        if let Some(oid) = record.strip_prefix(b"# branch.oid ") {
            if matches!(oid.len(), 40 | 64) && oid.iter().all(u8::is_ascii_hexdigit) {
                baseline = std::str::from_utf8(oid).ok();
                stats.baseline = baseline.map(str::to_owned);
            }
            continue;
        }
        if let Some(name) = record.strip_prefix(b"# branch.head ") {
            stats.branch = String::from_utf8_lossy(&name[..name.len().min(1024)]).into_owned();
            if stats.branch == "(detached)" {
                stats.branch = "HEAD".into();
            }
            continue;
        }
        let parts = match record.first() {
            Some(b'?') => 2,
            Some(b'1') => 9,
            Some(b'2') => {
                entries.next();
                10
            }
            Some(b'u') => 11,
            _ => continue,
        };
        let Some(path) = record.splitn(parts, |b| *b == b' ').nth(parts - 1) else {
            stats.partial = true;
            continue;
        };
        if path.ends_with(b"/") {
            continue;
        }
        let untracked = parts == 2;
        let code = if untracked { "??".to_owned() } else { String::from_utf8_lossy(&record[2..4]).replace('.', " ") };
        if untracked {
            stats.untracked += 1;
        } else {
            stats.staged += u32::from(!code.starts_with(' '));
            stats.unstaged += u32::from(!code.ends_with(' '));
        }
        stats.changed += 1;
        if stats.files.len() < MAX_FILES && path.len() <= names {
            let name = String::from_utf8_lossy(path).into_owned();
            names = names.saturating_sub(name.len());
            stats.files.push(GitFile { path: name, status: code.clone(), ..GitFile::default() });
        }
        if (untracked || baseline.is_none()) && !code.ends_with('D') {
            visited += 1;
            if visited > MAX_ENTRIES || Instant::now() > git.deadline {
                stats.partial = true;
                continue;
            }
            let Some(name) = std::str::from_utf8(path).ok() else {
                stats.partial = true;
                continue;
            };
            match one_side(root, name, &mut budget, stop) {
                Some(counts) => counts.apply(&mut stats, name),
                None => stats.partial = true,
            }
        }
    }
    if let Some(oid) = baseline.filter(|_| stats.staged > 0 || stats.unstaged > 0) {
        let (diff, truncated) = git.run(&["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-relative", "--ignore-submodules=all", "--numstat", "-z", "--find-renames", "-l200", oid, "--"])?;
        stats.partial |= truncated;
        numstat(&mut stats, &diff);
    }
    Ok(stats)
}
