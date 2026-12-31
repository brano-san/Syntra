use super::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::time::Instant;
use syntra_core::git::{GitFile, GitStats};
use syntra_core::git::{GitData, GitQuery};

#[cfg(unix)]
mod linux;
#[cfg(unix)]
use linux::Watch;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Watch;

mod scan;
mod worktrees;
mod copies;
pub(super) use copies::execute as create_copy;
mod diff;
mod targets;
mod edit;
pub(super) use edit::review;
#[cfg(test)]
mod tests;

const MAX_ROOTS: usize = 64;
const MAX_PATH: usize = 8192;
const RESCAN: Duration = Duration::from_secs(90);
const FALLBACK: Duration = Duration::from_secs(6);
const DEBOUNCE: Duration = Duration::from_millis(650);

#[derive(Default)]
pub(super) struct Cache(Mutex<State>);

#[derive(Default)]
struct State {
    trees: HashMap<PathBuf, Entry>,
    locations: HashMap<String, (Option<PathBuf>, Instant)>,
    next: usize,
}

#[derive(Clone, Copy)]
struct Schedule {
    debounce: Duration,
    retry: Duration,
}

impl Schedule {
    fn after(cost: Duration, success: bool, fallback: bool, unchanged: Option<Self>) -> Self {
        let debounce = DEBOUNCE.max(cost.saturating_mul(2));
        let retry = if !success {
            Duration::from_secs(30)
        } else if fallback {
            unchanged.map_or(FALLBACK, |last| last.retry.saturating_mul(2).min(RESCAN))
        } else {
            RESCAN
        };
        Self { debounce, retry: retry.max(debounce) }
    }

    fn due(self, age: Duration, success: bool, dirty: impl FnOnce() -> bool) -> bool {
        age >= self.retry || success && age >= self.debounce && dirty()
    }
}

struct Entry {
    refresh: bool,
    watch: Option<Watch>,
    extra: Option<Watch>,
    checked: Instant,
    schedule: Schedule,
    include_untracked: bool,
    revision: u64,
    stats: Option<GitStats>,
}

impl Entry {
    fn stale(&mut self, include_untracked: bool) -> bool {
        self.include_untracked != include_untracked || self.schedule.due(self.checked.elapsed(), self.stats.is_some(), || self.dirty() || self.refresh)
    }

    fn dirty(&mut self) -> bool {
        let mut dirty = false;
        for handle in [&mut self.watch, &mut self.extra] {
            if let Some(watch) = handle {
                match watch.changed() {
                    Some(changed) => dirty |= changed,
                    None => {
                        *handle = None;
                        dirty = true;
                    }
                }
            }
        }
        dirty
    }
}

fn worktree(root: &str) -> Option<PathBuf> {
    let path = Path::new(root);
    if root.len() > MAX_PATH || !path.is_absolute() || root.replace('\\', "/").starts_with("//") || root.chars().any(char::is_control) || !path.is_dir() {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    #[cfg(windows)]
    let canonical = {
        let stripped = canonical.to_str()?.strip_prefix(r"\\?\")?;
        if stripped.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        PathBuf::from(stripped)
    };
    canonical.ancestors().find(|dir| dir.join(".git").exists()).map(Path::to_owned)
}

pub fn unfinished_copy(folder: &str) -> bool {
    worktree(folder).is_some_and(|root| worktrees::unwritten(&root))
}

fn linked_git_dir(root: &Path) -> Option<PathBuf> {
    let marker = root.join(".git");
    let meta = marker.symlink_metadata().ok()?;
    if !meta.is_file() || files::linked(&meta) || meta.len() > MAX_PATH as u64 {
        return None;
    }
    let mut line = String::new();
    File::open(marker).ok()?.take(MAX_PATH as u64).read_to_string(&mut line).ok()?;
    let dir = line.trim_end().strip_prefix("gitdir: ")?;
    (!dir.replace('\\', "/").starts_with("//")).then(|| root.join(dir))
}

fn invalid() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "invalid or changed Git selection")
}

pub(super) fn inspect(cwd: &str, query: GitQuery, stop: &AtomicBool) -> Result<GitData, HostError> {
    let root = worktree(cwd).ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "Git worktree unavailable"))?;
    let untracked = matches!(query, GitQuery::Untracked { .. });
    match query {
        GitQuery::Worktrees => Ok(GitData::Worktrees(worktrees::list(&scan::Git::new(&root, stop)?)?)),
        GitQuery::Copies => {
            let copies = worktrees::copies(&scan::Git::new(&root, stop)?)?;
            Ok(GitData::Copies { root: root.to_str().ok_or_else(invalid)?.to_owned(), copies })
        }
        GitQuery::VerifyWorktree(tree) => {
            worktrees::verify(&scan::Git::new(&root, stop)?, &tree, stop)?;
            Ok(GitData::Verified(tree))
        }
        GitQuery::ReviewTargets => Ok(GitData::ReviewTargets(Box::new(targets::list(&scan::Git::new(&root, stop)?)?))),
        GitQuery::ReviewBase => Ok(GitData::ReviewBase(targets::base(&scan::Git::new(&root, stop)?)?)),
        GitQuery::Files { include_untracked } => Ok(GitData::Files(Box::new(scan::read(&root, include_untracked, stop)?))),
        GitQuery::TurnStart => Ok(GitData::Files(Box::new(scan::turn_start(&root, stop)?))),
        GitQuery::Since { worktree, head, path } => {
            if root != Path::new(&worktree) || !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            match path {
                Some(path) => diff::read(&root, path, Some(head), false, stop),
                None => Ok(GitData::Files(Box::new(scan::since(&root, head, stop)?))),
            }
        }
        GitQuery::Diff { worktree, path } | GitQuery::Untracked { worktree, path } => {
            if root != Path::new(&worktree) {
                return Err(invalid());
            }
            diff::read(&root, path, None, untracked, stop)
        }
    }
}

impl Cache {
    pub(super) fn poll(&self, paths: Vec<(String, Option<u64>)>, include_untracked: bool, stop: &AtomicBool) -> Result<Reply, HostError> {
        if paths.len() > MAX_ROOTS || paths.iter().any(|(path, _)| path.len() > MAX_PATH) {
            return Err(HostError::new(HostErrorKind::TooLarge, "too many workspaces"));
        }
        let mut state = self.0.lock().map_err(|_| HostError::new(HostErrorKind::Io, "Git cache unavailable"))?;
        let State { trees: entries, locations, next } = &mut *state;
        locations.retain(|path, _| paths.iter().any(|(other, _)| path == other));
        let mut roots = Vec::with_capacity(paths.len());
        for (path, known) in &paths {
            check(stop)?;
            let location = locations.entry(path.clone()).or_insert_with(|| (None, Instant::now()));
            if known.is_none() || Instant::now() >= location.1 {
                location.0 = worktree(path);
                location.1 = Instant::now() + FALLBACK;
            }
            if known.is_none() {
                if let Some(entry) = location.0.as_ref().and_then(|root| entries.get_mut(root)) {
                    entry.refresh = true;
                }
            }
            roots.push(location.0.clone());
        }
        entries.retain(|root, _| roots.iter().flatten().any(|other| other == root));
        let start = *next;
        for offset in 0..paths.len() {
            let index = (start + offset) % paths.len();
            let known = paths[index].1;
            check(stop)?;
            let Some(root) = roots[index].as_ref() else {
                if known != Some(0) {
                    *next = index + 1;
                    return Ok(Reply::GitChanges { index: index as u32, revision: 0, stats: None });
                }
                continue;
            };
            if entries.get_mut(root).is_none_or(|entry| entry.stale(include_untracked)) {
                let started = Instant::now();
                let mut old = entries.remove(root);
                let previous = old.as_ref().filter(|entry| !entry.refresh).map(|entry| (entry.revision, entry.schedule));
                old = old.filter(|entry| entry.checked.elapsed() < RESCAN);
                let watch = old.as_mut().and_then(|entry| entry.watch.take()).or_else(|| Watch::new(root));
                let extra = old.and_then(|entry| entry.extra).or_else(|| linked_git_dir(root).and_then(|dir| Watch::new(&dir)));
                let stats = scan::read(root, include_untracked, stop).ok();
                check(stop)?;
                let fallback = watch.is_none() || cfg!(unix) && root.starts_with("/mnt");
                let mut state = DefaultHasher::new();
                stats.hash(&mut state);
                let revision = state.finish().max(1);
                let unchanged = previous.filter(|(id, _)| *id == revision).map(|(_, schedule)| schedule);
                let schedule = Schedule::after(started.elapsed(), stats.is_some(), fallback, unchanged);
                entries.insert(root.clone(), Entry { watch, extra, checked: Instant::now(), schedule, include_untracked, revision, stats, refresh: false });
            }
            if let Some(entry) = entries.get(root).filter(|entry| Some(entry.revision) != known) {
                *next = index + 1;
                return Ok(Reply::GitChanges { index: index as u32, revision: entry.revision, stats: entry.stats.clone() });
            }
        }
        Ok(Reply::GitIdle)
    }
}
