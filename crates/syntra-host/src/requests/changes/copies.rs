use super::*;
use super::worktrees::{common_path, rows, verify, Row};
use syntra_core::git::{copy_folder, Worktree};

const CHECKOUT: Duration = Duration::from_secs(1800);
const CLEANUP: Duration = Duration::from_secs(100);
const PARTIAL_FILES: usize = 64;
const PARTIAL_BYTES: u64 = 64 << 20;

struct Repository<'a> {
    root: &'a str,
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl Repository<'_> {
    fn git(&self, args: Vec<&str>, env: &[(&str, &str)], limit: usize) -> Result<(Vec<u8>, bool), HostError> {
        git_within(self.root, args, env, limit, self.deadline.saturating_duration_since(Instant::now()), self.stop)
    }

    fn rows(&self) -> Result<Vec<Row>, HostError> {
        rows(&scan::Git::new(Path::new(self.root), self.stop)?)
    }

    fn find(&self, path: &str) -> Result<Option<Row>, HostError> {
        let real = Path::new(path).canonicalize().ok();
        Ok(self.rows()?.into_iter().find(|row| Path::new(&row.tree.path) == Path::new(path) || real.is_some() && Path::new(&row.tree.path).canonicalize().ok() == real))
    }

    fn delete_branch(&self, name: &str) -> Result<(), HostError> {
        let reference = format!("refs/heads/{name}");
        if !self.git(vec!["for-each-ref", "--format=%(refname)", &reference], &[], 8192)?.0.is_empty() {
            self.git(vec!["branch", "-d", "--", name], &[], 8192)?;
        }
        Ok(())
    }

    fn unfinished(&self, tree: &Worktree) -> Result<bool, HostError> {
        if tree.head.bytes().all(|b| b == b'0') {
            return Ok(fs::read_dir(&tree.path)?.all(|entry| entry.is_ok_and(|entry| entry.file_name() == ".git")));
        }
        let folder = std::env::temp_dir().join(format!("syntra-index-{}", syntra_core::ids::NativeId::unique().as_str()));
        fs::create_dir(&folder)?;
        let folder = Folder(folder);
        let index = folder.0.join("index");
        let index = index.to_str().ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "non-Unicode path"))?;
        let common = common_path(&scan::Git::new(Path::new(self.root), self.stop)?)?;
        let env = [("GIT_DIR", common.as_str()), ("GIT_WORK_TREE", tree.path.as_str()), ("GIT_INDEX_FILE", index)];
        let checkout = Repository { root: &tree.path, stop: self.stop, deadline: self.deadline };
        checkout.git(vec!["read-tree", &tree.head], &env, 8192)?;
        let (status, cut) = checkout.git(vec!["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--ignored=matching", "--ignore-submodules=none"], &env, 64 << 20)?;
        let mut partial = 0;
        for line in status.split(|b| *b == 0).filter(|line| !line.is_empty()) {
            match line {
                [b'?' | b'!' | b'U', ..] => return Ok(false),
                [_, b'D' | b' ', b' ', ..] => {}
                [_, b'M', b' ', path @ ..] => {
                    partial += 1;
                    let Ok(path) = std::str::from_utf8(path) else { return Ok(false) };
                    if partial > PARTIAL_FILES || !checkout.prefix(tree, path, &env)? {
                        return Ok(false);
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(!cut)
    }

    fn prefix(&self, tree: &Worktree, path: &str, env: &[(&str, &str)]) -> Result<bool, HostError> {
        let Some(file) = scan::open_file(Path::new(&tree.path), path, PARTIAL_BYTES) else { return Ok(false) };
        let mut written = Vec::new();
        file.take(PARTIAL_BYTES).read_to_end(&mut written)?;
        let (expected, _) = self.git(vec!["cat-file", "--filters", &format!("{}:{path}", tree.head)], env, written.len())?;
        Ok(expected == written)
    }

    fn discard(&self, tree: &Worktree) -> Result<(), HostError> {
        let path = Path::new(&tree.path);
        if path.try_exists()? {
            if !self.unfinished(tree)? {
                return Err(failure("Git worktree has changes"));
            }
            let mut attempts = 0;
            while let Err(error) = fs::remove_dir_all(path) {
                attempts += 1;
                if attempts == 20 {
                    return Err(error.into());
                }
                std::thread::park_timeout(Duration::from_millis(100));
            }
        }
        self.git(vec!["worktree", "unlock", "--", &tree.path], &[], 8192)?;
        self.git(vec!["worktree", "remove", "--", &tree.path], &[], 8192)?;
        Ok(())
    }

    fn retire(&self, tree: &Worktree) -> Result<(), HostError> {
        let checkout = Repository { root: &tree.path, stop: self.stop, deadline: self.deadline };
        if !checkout.git(vec!["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=none"], &[], 8192)?.0.is_empty() {
            return Err(failure("Git worktree has changes"));
        }
        let own = tree.branch.as_ref().map(|branch| format!("--exclude={branch}"));
        let known = ["rev-list", "-n1", "HEAD", "--not", "--remotes"].into_iter().chain(own.as_deref()).chain(["--branches"]).collect();
        if !checkout.git(known, &[], 8192)?.0.is_empty() {
            return Err(failure("Git worktree has unpublished commits"));
        }
        let never = AtomicBool::new(false);
        let last = Repository { root: self.root, stop: &never, deadline: Instant::now() + CHECKOUT };
        let Err(error) = last.git(vec!["-c", "status.showUntrackedFiles=normal", "worktree", "remove", "--", &tree.path], &[], 8192) else { return Ok(()) };
        if last.find(&tree.path)?.is_some() {
            return Err(if error.message == "command timed out" { error } else { failure("Git worktree removal failed") });
        }
        if Path::new(&tree.path).try_exists()? {
            return Err(failure("Git worktree folder remains"));
        }
        Ok(())
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn failure(reason: &'static str) -> HostError {
    HostError::new(HostErrorKind::Unsupported, reason)
}

fn conflicting(root: &str, name: &str, stop: &AtomicBool) -> Result<bool, HostError> {
    let fold = |name: &str| if cfg!(windows) { name.to_lowercase() } else { name.to_owned() };
    let wanted = fold(name);
    let mut patterns = vec!["refs/heads".to_owned()];
    let mut found = false;
    for part in name.split('/') {
        let next = patterns.last().map(|last| format!("{last}/{part}")).unwrap_or_default();
        patterns.push(next);
    }
    let mut args = vec!["for-each-ref", "--format=%(refname:lstrip=2)"];
    if cfg!(windows) {
        args.push("--ignore-case");
    }
    args.extend(patterns[1..].iter().map(String::as_str));
    let (names, _) = git(root, args, 1 << 20, stop)?;
    for existing in String::from_utf8_lossy(&names).lines() {
        let existing = fold(existing);
        let inside = |outer: &str, inner: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        found |= inside(&existing, &wanted) || inside(&wanted, &existing);
    }
    Ok(found)
}

pub(in crate::requests) fn create(cwd: &str, name: &str, branch: bool, stop: &AtomicBool) -> Result<String, HostError> {
    let (root, cut) = git(cwd, vec!["rev-parse", "--show-toplevel"], 8192, stop)?;
    let root = std::str::from_utf8(&root).map_err(|_| failure("non-Unicode path"))?.trim_end_matches(['\n', '\r']);
    if cut || !Path::new(root).is_absolute() || root.contains(['\n', '\r']) {
        return Err(failure("Git worktree unavailable"));
    }
    let base = Path::new(root);
    let stem = base.file_name().and_then(|n| n.to_str()).ok_or_else(|| failure("non-Unicode path"))?;
    let path = base.with_file_name(copy_folder(stem, name));
    if path.try_exists()? || path.symlink_metadata().is_ok() {
        return Err(HostError::new(HostErrorKind::AlreadyExists, "destination exists"));
    }
    if branch && conflicting(root, name, stop)? {
        return Err(HostError::new(HostErrorKind::AlreadyExists, "Git branch exists"));
    }
    let directory = path.to_str().ok_or_else(|| failure("non-Unicode path"))?;
    let kind = if branch { vec!["-b", name] } else { vec!["--detach"] };
    let args = ["worktree", "add"].into_iter().chain(kind).chain(["--", directory, "HEAD"]).collect();
    let directory = if cfg!(windows) { directory.replace('/', "\\") } else { directory.to_owned() };
    let Err(error) = git_within(root, args, &[], 65536, CHECKOUT, stop) else { return Ok(directory) };
    let never = AtomicBool::new(false);
    let repository = Repository { root, stop: &never, deadline: Instant::now() + CLEANUP };
    if error.message == "command timed out" {
        return Err(HostError::new(HostErrorKind::OutcomeUnknown, "Git worktree timed out"));
    }
    if error.kind != HostErrorKind::Cancelled {
        if branch && !path.try_exists()? {
            repository.delete_branch(name)?;
        }
        return Err(error);
    }
    let cleaned = (|| {
        match repository.find(&directory)? {
            Some(row) if row.tree.incomplete => repository.discard(&row.tree)?,
            Some(row) => repository.retire(&row.tree)?,
            None if path.try_exists()? => return Err(failure("Git worktree left behind")),
            None => {}
        }
        if branch {
            repository.delete_branch(name)?;
        }
        Ok(())
    })();
    Err(HostError::new(HostErrorKind::Cancelled, if cleaned.is_ok() { "Git worktree creation cancelled" } else { "Git worktree left behind" }))
}

pub(in crate::requests) fn remove(cwd: &str, tree: &Worktree, stop: &AtomicBool) -> Result<(), HostError> {
    let root = worktree(cwd).ok_or_else(|| failure("Git worktree unavailable"))?;
    let source = scan::Git::new(&root, stop)?;
    let row = rows(&source)?.into_iter().find(|row| row.tree == *tree).ok_or_else(invalid)?;
    if tree.main {
        return Err(failure("Git main worktree"));
    }
    if root.starts_with(&tree.path) {
        return Err(invalid());
    }
    let root = root.to_str().ok_or_else(|| failure("non-Unicode path"))?;
    let repository = Repository { root, stop, deadline: Instant::now() + CHECKOUT };
    if tree.incomplete {
        return repository.discard(tree);
    }
    if row.locked {
        return Err(failure("Git worktree locked"));
    }
    verify(&source, tree, stop)?;
    repository.retire(tree)
}
