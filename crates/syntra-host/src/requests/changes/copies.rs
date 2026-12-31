use super::*;
use super::worktrees::copies;
use scan::Git;
use syntra_core::command::Utility;
use syntra_core::git::{copy_folder, valid_branch};

const CHECKOUT: Duration = Duration::from_secs(1800);

fn failure(reason: &'static str) -> HostError {
    HostError::new(HostErrorKind::Unsupported, reason)
}

fn conflicting(root: &str, name: &str, stop: &AtomicBool) -> Result<bool, HostError> {
    let fold = |name: &str| if cfg!(windows) { name.to_lowercase() } else { name.to_owned() };
    let wanted = fold(name);
    let mut patterns = Vec::new();
    let mut pattern = "refs/heads".to_owned();
    for part in name.split('/') {
        pattern = format!("{pattern}/{part}");
        patterns.push(pattern.clone());
    }
    let mut args = vec!["for-each-ref", "--format=%(refname:lstrip=2)"];
    if cfg!(windows) {
        args.push("--ignore-case");
    }
    args.extend(patterns.iter().map(String::as_str));
    let (names, _) = git(root, args, 1 << 20, stop)?;
    let inside = |outer: &str, inner: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    Ok(String::from_utf8_lossy(&names).lines().map(fold).any(|existing| inside(&existing, &wanted) || inside(&wanted, &existing)))
}

fn left_behind(base: &Path, root: &str, path: &Path, branch: Option<&str>, error: HostError) -> HostError {
    let never = AtomicBool::new(false);
    let timed_out = error.message == "command timed out";
    let stopped = timed_out || error.kind == HostErrorKind::Cancelled;
    let listed = Git::new(base, &never).and_then(|git| copies(&git)).unwrap_or_default().into_iter().find(|row| Path::new(&row.tree.path) == path);
    if listed.as_ref().is_some_and(|row| !row.incomplete) {
        return failure("Git worktree created with errors");
    }
    if path.symlink_metadata().is_ok() && (stopped || listed.is_some()) {
        return failure(if timed_out { "Git worktree timed out" } else { "Git worktree unfinished" });
    }
    if branch.is_some_and(|name| conflicting(root, name, &never).unwrap_or(true)) {
        return failure("Git branch without worktree");
    }
    error
}

fn create(cwd: &str, name: &str, branch: bool, stop: &AtomicBool) -> Result<String, HostError> {
    let base = worktree(cwd).ok_or_else(|| failure("Git worktree unavailable"))?;
    let root = base.to_str().ok_or_else(|| failure("non-Unicode path"))?;
    let stem = base.file_name().and_then(|n| n.to_str()).ok_or_else(|| failure("non-Unicode path"))?;
    let path = base.with_file_name(copy_folder(stem, name));
    let directory = path.to_str().ok_or_else(|| failure("non-Unicode path"))?;
    if path.symlink_metadata().is_ok() {
        return Err(HostError::new(HostErrorKind::AlreadyExists, "destination exists"));
    }
    if branch && conflicting(root, name, stop)? {
        return Err(HostError::new(HostErrorKind::AlreadyExists, "Git branch exists"));
    }
    let start = git(root, vec!["rev-parse", "--verify", "HEAD^{commit}"], 8192, stop);
    let (start, _) = start.map_err(|error| if error.kind == HostErrorKind::Cancelled { error } else { HostError::new(HostErrorKind::Io, "Git worktree creation failed") })?;
    let start = std::str::from_utf8(&start).map_err(|_| invalid())?.trim_end();
    let args = if branch { vec!["worktree", "add", "--no-track", "-b", name, "--", directory, start] } else { vec!["worktree", "add", "--detach", "--", directory, start] };
    match git_within(root, args, 65536, CHECKOUT, stop) {
        Ok(_) => Ok(directory.to_owned()),
        Err(error) => Err(left_behind(&base, root, &path, branch.then_some(name), error)),
    }
}

pub(in crate::requests) fn execute(cwd: &str, operation: Utility, stop: &AtomicBool) -> Result<Reply, HostError> {
    let text = match operation {
        Utility::Worktree(name) if utility::safe_name(&name) => create(cwd, &name, false, stop)?,
        Utility::Worktree(_) => return Err(failure("invalid utility name")),
        Utility::WorktreeBranch(name) if valid_branch(&name) => create(cwd, &name, true, stop)?,
        Utility::WorktreeBranch(_) => return Err(failure("invalid branch name")),
        _ => return Err(failure("unsupported command or response")),
    };
    Ok(Reply::Text { text: text.into(), truncated: false })
}
