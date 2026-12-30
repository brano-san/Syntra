use super::*;
use std::collections::HashSet;
use std::path::Component;
use syntra_core::git::{GitCoverage, GitFileKind};

const MAX_FILES: usize = 128;
const MAX_NAMES: usize = 64 << 10;
const MAX_OUTPUT: usize = 4 << 20;
const UNTRACKED_BYTES: u64 = 32 << 20;

pub(super) struct Git<'a> {
    exe: String,
    launch: Launch,
    stop: &'a AtomicBool,
    deadline: Instant,
    filters: HashSet<String>,
}

impl<'a> Git<'a> {
    fn command(root: &Path, stop: &'a AtomicBool, timeout: Duration) -> Result<Self, HostError> {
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
        Ok(Self { exe, launch, stop, deadline: Instant::now() + timeout, filters: HashSet::new() })
    }

    pub(super) fn new(root: &Path, stop: &'a AtomicBool) -> Result<Self, HostError> {
        let mut git = Self::command(root, stop, Duration::from_secs(10))?;
        let (keys, truncated) = git.run(&["config", "--name-only", "--list", "-z"])?;
        for key in keys.split(|b| *b == 0).filter(|key| key.starts_with(b"filter.")) {
            let key = std::str::from_utf8(key).map_err(|_| HostError::new(HostErrorKind::Unsupported, "invalid Git filter"))?;
            if let Some((filter, "clean" | "process")) = key.rsplit_once('.') {
                if truncated || filter.len() > 128 || filter.chars().any(|c| c.is_control() || c == '=') || git.filters.len() > 32 {
                    return Err(HostError::new(HostErrorKind::Unsupported, "invalid Git filters"));
                }
                if git.filters.insert(filter.strip_prefix("filter.").ok_or_else(invalid)?.to_owned()) {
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

    pub(super) fn run(&self, args: &[&str]) -> Result<(Vec<u8>, bool), HostError> {
        let mut launch = self.launch.clone();
        launch.args.extend(args.iter().map(|arg| (*arg).into()));
        process::capture(&self.exe, &launch, MAX_OUTPUT, self.deadline.saturating_duration_since(Instant::now()), self.stop)
    }

    pub(super) fn complete(&self, args: &[&str]) -> Result<Vec<u8>, HostError> {
        let (bytes, cut) = self.run(args)?;
        if cut {
            return Err(HostError::new(HostErrorKind::TooLarge, "Git output too large"));
        }
        Ok(bytes)
    }

    pub(super) fn filtered<'p>(&self, paths: impl IntoIterator<Item = &'p [u8]>) -> Result<HashSet<&'p [u8]>, HostError> {
        let mut filtered = HashSet::new();
        if self.filters.is_empty() {
            return Ok(filtered);
        }
        let paths: Vec<_> = paths.into_iter().collect();
        if paths.is_empty() {
            return Ok(filtered);
        }
        let mut input = Vec::new();
        for path in &paths {
            input.extend_from_slice(path);
            input.push(0);
        }
        let mut launch = self.launch.clone();
        launch.args.extend(["check-attr", "-z", "--stdin", "filter"].map(str::to_owned));
        let (output, cut) = process::capture_with_input(&self.exe, &launch, MAX_OUTPUT, self.deadline.saturating_duration_since(Instant::now()), self.stop, Some(input))?;
        if cut {
            return Err(HostError::new(HostErrorKind::TooLarge, "Git output too large"));
        }
        let mut fields = records(&output);
        for path in paths {
            if fields.next() != Some(path) || fields.next() != Some(b"filter") {
                return Err(invalid());
            }
            let value = fields.next().ok_or_else(invalid)?;
            if std::str::from_utf8(value).is_ok_and(|v| self.filters.contains(v)) {
                filtered.insert(path);
            }
        }
        Ok(filtered)
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    added: u64,
    deleted: u64,
    kind: GitFileKind,
}

impl Counts {
    const UNCOUNTED: Self = Self { added: 0, deleted: 0, kind: GitFileKind::Uncounted };

    fn apply(self, stats: &mut GitStats, index: Option<usize>) {
        if matches!(self.kind, GitFileKind::Uncounted | GitFileKind::Unreadable) {
            incomplete_counts(stats);
        }
        stats.additions += self.added;
        stats.deletions += self.deleted;
        if let Some(file) = index.and_then(|i| stats.files.get_mut(i)) {
            file.additions += self.added;
            file.deletions += self.deleted;
            if self.kind != GitFileKind::Text && file.kind != GitFileKind::Unreadable {
                file.kind = self.kind;
            }
        }
    }
}

fn file_path(root: &Path, path: &str) -> Option<PathBuf> {
    let mut full = root.to_owned();
    let mut parts = Path::new(path).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else { return None };
        if cfg!(windows) && name.to_string_lossy().contains(':') {
            return None;
        }
        full.push(name);
        if parts.peek().is_some() && files::linked(&full.symlink_metadata().ok()?) {
            return None;
        }
    }
    Some(full)
}

pub(super) fn open_file(root: &Path, path: &str, limit: u64) -> Option<File> {
    open_regular(file_path(root, path)?, limit)
}

fn open_regular(full: PathBuf, limit: u64) -> Option<File> {
    let meta = full.symlink_metadata().ok()?;
    if files::linked(&meta) || !meta.is_file() || meta.len() > limit {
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
    let full = file_path(root, path)?;
    let meta = full.symlink_metadata().ok()?;
    if meta.is_symlink() {
        return Some(Counts { added: 1, deleted: 0, kind: GitFileKind::Link });
    }
    if meta.len() > *budget && meta.len() <= UNTRACKED_BYTES {
        return Some(Counts::UNCOUNTED);
    }
    let mut file = open_regular(full, UNTRACKED_BYTES)?;
    let mut buf = [0; 32 << 10];
    let mut lines = 0;
    let mut last = None;
    loop {
        check(stop).ok()?;
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            return Some(Counts { added: lines + u64::from(last.is_some_and(|c| c != b'\n')), ..Counts::default() });
        }
        let Some(left) = budget.checked_sub(n as u64) else {
            *budget = 0;
            return Some(Counts::UNCOUNTED);
        };
        *budget = left;
        if memchr::memchr(0, &buf[..n]).is_some() {
            return Some(Counts { kind: GitFileKind::Binary, ..Counts::default() });
        }
        lines += memchr::memchr_iter(b'\n', &buf[..n]).count() as u64;
        last = Some(buf[n - 1]);
    }
}

pub(super) fn records(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split_inclusive(|b| *b == 0).filter_map(|s| s.strip_suffix(&[0]))
}

fn incomplete_counts(stats: &mut GitStats) {
    if stats.coverage == GitCoverage::Complete {
        stats.coverage = GitCoverage::IncompleteCounts;
    }
}

fn add_file(stats: &mut GitStats, names: &mut usize, path: &[u8], status: String) -> Option<usize> {
    stats.changed += 1;
    if stats.files.len() >= MAX_FILES || path.len() > *names {
        stats.coverage = GitCoverage::IncompleteList;
        return None;
    }
    let kind = if std::str::from_utf8(path).is_ok() { GitFileKind::Text } else { GitFileKind::Unreadable };
    let path = String::from_utf8_lossy(path).into_owned();
    *names = names.saturating_sub(path.len());
    let index = stats.files.len();
    stats.files.push(GitFile { path, status, kind, ..GitFile::default() });
    Some(index)
}

fn numstat(data: &[u8]) -> impl Iterator<Item = Option<(&[u8], Counts)>> {
    let mut fields = records(data);
    std::iter::from_fn(move || {
        let record = fields.next()?;
        let mut parse = || {
            let mut parts = record.splitn(3, |b| *b == b'\t');
            let (a, d, mut path) = (parts.next()?, parts.next()?, parts.next()?);
            if path.is_empty() {
                path = fields.nth(1)?;
            }
            let number = |bytes| std::str::from_utf8(bytes).ok()?.parse::<u64>().ok();
            let counts = if a == b"-" && d == b"-" { Counts { kind: GitFileKind::Binary, ..Counts::default() } } else { Counts { added: number(a)?, deleted: number(d)?, ..Counts::default() } };
            Some((path, counts))
        };
        Some(parse())
    })
}

fn diff_counts(git: &Git<'_>, oid: &str) -> Result<(Vec<u8>, bool), HostError> {
    git.run(&["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-relative", "--ignore-submodules=dirty", "--submodule=short", "--numstat", "-z", "--find-renames", "-l200", oid, "--"])
}

pub(super) fn since(root: &Path, oid: String, stop: &AtomicBool) -> Result<GitStats, HostError> {
    let git = Git::new(root, stop)?;
    let (data, cut) = diff_counts(&git, &oid)?;
    let filtered = git.filtered(numstat(&data).flatten().map(|(path, _)| path).take(MAX_ENTRIES))?;
    let mut stats = GitStats { worktree: git.launch.cwd.clone(), baseline: Some(oid), ..GitStats::default() };
    let mut names = MAX_NAMES;
    for (i, record) in numstat(&data).enumerate() {
        check(stop)?;
        let Some((path, counts)) = record else {
            stats.coverage = GitCoverage::IncompleteList;
            continue;
        };
        let index = add_file(&mut stats, &mut names, path, String::new());
        if filtered.contains(path) {
            incomplete_counts(&mut stats);
            Counts { kind: GitFileKind::Filtered, ..Counts::default() }.apply(&mut stats, index);
        } else if i < MAX_ENTRIES || git.filters.is_empty() {
            counts.apply(&mut stats, index);
        } else {
            incomplete_counts(&mut stats);
        }
    }
    if cut {
        stats.coverage = GitCoverage::IncompleteList;
    }
    Ok(stats)
}

pub(super) fn turn_start(root: &Path, stop: &AtomicBool) -> Result<GitStats, HostError> {
    let git = Git::command(root, stop, Duration::from_secs(1))?;
    let head = diff::head(&git)?;
    Ok(GitStats { baseline: Some(head), worktree: git.launch.cwd, coverage: GitCoverage::IncompleteList, ..GitStats::default() })
}

pub(super) fn read(root: &Path, include_untracked: bool, stop: &AtomicBool) -> Result<GitStats, HostError> {
    let git = Git::new(root, stop)?;
    let untracked = if include_untracked { "--untracked-files=all" } else { "--untracked-files=no" };
    let (data, cut) = git.run(&["status", "--porcelain=v2", "-z", "--branch", "--no-ahead-behind", "--find-renames", "--ignore-submodules=dirty", untracked])?;
    let mut stats = GitStats { worktree: git.launch.cwd.clone(), ..GitStats::default() };
    if cut {
        stats.coverage = GitCoverage::IncompleteList;
    }
    let mut entries = records(&data);
    let mut baseline = None;
    let mut names = MAX_NAMES;
    let mut tracked = HashMap::new();
    let mut pending = Vec::new();
    let mut paths = Vec::new();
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
                if entries.next().is_none() {
                    stats.coverage = GitCoverage::IncompleteList;
                    break;
                }
                10
            }
            Some(b'u') => 11,
            _ => continue,
        };
        let Some(path) = record.splitn(parts, |b| *b == b' ').nth(parts - 1) else {
            stats.coverage = GitCoverage::IncompleteList;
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
        let one_sided = (untracked || baseline.is_none()) && !code.ends_with('D');
        let index = add_file(&mut stats, &mut names, path, code);
        if !git.filters.is_empty() && paths.len() < MAX_ENTRIES {
            paths.push(path);
        }
        if one_sided {
            if pending.len() < MAX_ENTRIES {
                pending.push((path, index));
            } else {
                Counts::UNCOUNTED.apply(&mut stats, index);
            }
        } else if let Some(index) = index {
            tracked.insert(path, index);
        }
    }
    let filtered = git.filtered(paths.iter().copied())?;
    let checked = (paths.len() == MAX_ENTRIES).then(|| paths.into_iter().collect::<HashSet<_>>());
    let unchecked = |path: &[u8]| checked.as_ref().is_some_and(|known| !known.contains(path));
    for path in &filtered {
        incomplete_counts(&mut stats);
        if let Some(&index) = tracked.get(path) {
            stats.files[index].kind = GitFileKind::Filtered;
        }
    }
    let mut budget = UNTRACKED_BYTES;
    for (path, index) in pending {
        check(stop)?;
        let counts = if filtered.contains(path) {
            Some(Counts { kind: GitFileKind::Filtered, ..Counts::default() })
        } else if unchecked(path) || Instant::now() > git.deadline {
            Some(Counts::UNCOUNTED)
        } else {
            std::str::from_utf8(path).ok().and_then(|name| one_side(root, name, &mut budget, stop))
        };
        let counts = counts.unwrap_or(Counts { kind: GitFileKind::Unreadable, ..Counts::default() });
        counts.apply(&mut stats, index);
    }
    if let Some(oid) = baseline.filter(|_| stats.staged > 0 || stats.unstaged > 0) {
        if Instant::now() >= git.deadline {
            check(stop)?;
            incomplete_counts(&mut stats);
            for index in tracked.values().copied() {
                if stats.files[index].kind == GitFileKind::Text {
                    stats.files[index].kind = GitFileKind::Uncounted;
                }
            }
            return Ok(stats);
        }
        let (diff, truncated) = diff_counts(&git, oid)?;
        if truncated {
            incomplete_counts(&mut stats);
        }
        for record in numstat(&diff) {
            match record {
                Some((path, counts)) if !filtered.contains(path) && !unchecked(path) => counts.apply(&mut stats, tracked.get(path).copied()),
                _ => incomplete_counts(&mut stats),
            }
        }
    }
    Ok(stats)
}
