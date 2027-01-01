use super::*;
use syntra_core::command::Utility;
use syntra_core::git::{copy_folder, valid_branch};

const CHECKOUT: Duration = Duration::from_secs(1800);
const CONFLICT: &str = "Git worktree has existing files";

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

fn mend(path: &Path) {
    let Some(file) = linked_git_dir(path).filter(|dir| dir.parent().is_some_and(|parent| parent.ends_with("worktrees"))).map(|dir| dir.join("commondir")) else { return };
    if file.symlink_metadata().is_ok_and(|meta| meta.is_file() && meta.len() == 0) {
        let _ = fs::write(file, "../..\n");
    }
}

pub(super) fn left_behind(root: &str, path: &Path, branch: Option<&str>, filled: bool, error: HostError) -> HostError {
    mend(path);
    if filled {
        return failure("Git worktree created with errors");
    }
    if path.symlink_metadata().is_ok() {
        return failure(match error.message.as_str() {
            "command timed out" => "Git worktree timed out",
            CONFLICT => CONFLICT,
            _ => "Git worktree unfinished",
        });
    }
    if branch.is_some_and(|name| conflicting(root, name, &AtomicBool::new(false)).unwrap_or(true)) {
        return failure("Git branch without worktree");
    }
    error
}

struct Step<'a> {
    deadline: Instant,
    stop: &'a AtomicBool,
}

impl Step<'_> {
    fn run(&self, cwd: &str, args: Vec<&str>, env: &[(&str, &str)], limit: usize) -> Result<(Vec<u8>, bool), HostError> {
        git_within(cwd, args, env, limit, self.deadline.saturating_duration_since(Instant::now()), self.stop)
    }

    fn fill(&self, path: &Path, directory: &str) -> Result<(), HostError> {
        let admin = linked_git_dir(path).ok_or_else(invalid)?;
        let lock = admin.join("index.lock");
        OpenOptions::new().write(true).create_new(true).open(&lock)?;
        let held = Temporary(lock);
        let index = [("GIT_INDEX_FILE", held.0.to_str().ok_or_else(invalid)?)];
        self.run(directory, vec!["read-tree", "HEAD"], &index, MAX_CHUNK)?;
        if self.run(directory, vec!["config", "--type=bool", "--default=false", "--get", "core.sparseCheckout"], &[], MAX_CHUNK)?.0.starts_with(b"true") {
            self.exclude(&admin, index[0])?;
        }
        let written = self.run(directory, vec!["checkout-index", "--all", "--index"], &index, MAX_CHUNK);
        if let Err(error) = written {
            let stopped = error.message == "command timed out" || error.kind == HostErrorKind::Cancelled;
            let complete = !stopped && self.run(directory, vec!["ls-files", "--deleted", "-z"], &index, 1).is_ok_and(|(missing, _)| missing.is_empty());
            return Err(if complete { failure(CONFLICT) } else { error });
        }
        let ready = admin.join("index");
        if ready.symlink_metadata().is_ok() {
            return Err(failure(CONFLICT));
        }
        fs::rename(&held.0, ready)?;
        std::mem::forget(held);
        Ok(())
    }

    fn exclude(&self, admin: &Path, index: (&str, &str)) -> Result<(), HostError> {
        let empty = admin.join("syntra-empty");
        fs::create_dir(&empty)?;
        let folder = empty.to_str().ok_or_else(invalid)?;
        let result = self.run(folder, vec!["read-tree", "-m", "-u", "HEAD"], &[index, ("GIT_DIR", admin.to_str().ok_or_else(invalid)?), ("GIT_WORK_TREE", folder)], MAX_CHUNK);
        let _ = fs::remove_dir(&empty);
        result.map(drop)
    }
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
    let step = Step { deadline: Instant::now() + CHECKOUT, stop };
    let mut args = vec!["worktree", "add", "--no-checkout"];
    args.extend(if branch { vec!["--no-track", "-b", name] } else { vec!["--detach"] });
    args.extend(["--", directory, start]);
    let none = "0".repeat(start.len());
    let mut filled = false;
    let result = step.run(root, args, &[], MAX_CHUNK).and_then(|_| step.fill(&path, directory)).and_then(|()| {
        filled = true;
        step.run(directory, vec!["hook", "run", "--ignore-missing", "post-checkout", "--", &none, start, "1"], &[], MAX_CHUNK)
    });
    match result {
        Ok(_) => Ok(directory.to_owned()),
        Err(error) => Err(left_behind(root, &path, branch.then_some(name), filled, error)),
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
