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
}

struct Entry {
    watch: Option<Watch>,
    extra: Option<Watch>,
    checked: Instant,
    retry: Duration,
    include_untracked: bool,
    revision: u64,
    stats: Option<GitStats>,
}

impl Entry {
    fn stale(&mut self, include_untracked: bool) -> bool {
        let age = self.checked.elapsed();
        if self.include_untracked != include_untracked || age >= self.retry {
            return true;
        }
        if age < DEBOUNCE {
            return false;
        }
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
        GitQuery::Diff { worktree, path } => {
            if root != Path::new(&worktree) {
                return Err(invalid());
            }
            Ok(GitData::Diff(Box::new(diff::read(&root, path, stop)?)))
        }
    }
}

impl Cache {
    pub(super) fn poll(&self, paths: Vec<(String, Option<u64>)>, include_untracked: bool, stop: &AtomicBool) -> Result<Reply, HostError> {
        if paths.len() > MAX_ROOTS || paths.iter().any(|(path, _)| path.len() > MAX_PATH) {
            return Err(HostError::new(HostErrorKind::TooLarge, "too many workspaces"));
        }
        let mut state = self.0.lock().map_err(|_| HostError::new(HostErrorKind::Io, "Git cache unavailable"))?;
        let State { trees: entries, locations } = &mut *state;
        locations.retain(|path, _| paths.iter().any(|(other, _)| path == other));
        let mut roots = Vec::with_capacity(paths.len());
        for (path, known) in &paths {
            check(stop)?;
            let location = locations.entry(path.clone()).or_insert_with(|| (None, Instant::now()));
            if known.is_none() || Instant::now() >= location.1 {
                location.0 = worktree(path);
                location.1 = Instant::now() + FALLBACK;
            }
            roots.push(location.0.clone());
        }
        entries.retain(|root, _| roots.iter().flatten().any(|other| other == root));
        for (index, ((_, known), root)) in paths.into_iter().zip(roots).enumerate() {
            check(stop)?;
            let Some(root) = root else {
                if known != Some(0) {
                    return Ok(Reply::GitChanges { index: index as u32, revision: 0, stats: None });
                }
                continue;
            };
            if entries.get_mut(&root).is_none_or(|entry| entry.stale(include_untracked)) {
                let mut old = entries.remove(&root).filter(|entry| entry.checked.elapsed() < RESCAN);
                let watch = old.as_mut().and_then(|entry| entry.watch.take()).or_else(|| Watch::new(&root));
                let extra = old.and_then(|entry| entry.extra).or_else(|| linked_git_dir(&root).and_then(|dir| Watch::new(&dir)));
                let stats = scan::read(&root, include_untracked, stop).ok();
                check(stop)?;
                let retry = if stats.is_none() {
                    Duration::from_secs(30)
                } else if watch.is_none() || cfg!(unix) && root.starts_with("/mnt") {
                    FALLBACK
                } else {
                    RESCAN
                };
                let mut state = DefaultHasher::new();
                stats.hash(&mut state);
                let revision = state.finish().max(1);
                entries.insert(root.clone(), Entry { watch, extra, checked: Instant::now(), retry, include_untracked, revision, stats });
            }
            if let Some(entry) = entries.get(&root).filter(|entry| Some(entry.revision) != known) {
                return Ok(Reply::GitChanges { index: index as u32, revision: entry.revision, stats: entry.stats.clone() });
            }
        }
        Ok(Reply::GitIdle)
    }
}
