use super::*;
use super::worktrees::{common_dir, rows, verify};
use scan::Git;
use syntra_core::command::Utility;
use syntra_core::git::{copy_folder, valid_branch, Kept, Worktree};

mod erase;
mod evidence;
use evidence::{admin, Evidence};

const CHECKOUT: Duration = Duration::from_secs(1800);
const CLEANUP: Duration = Duration::from_secs(280);
const RECORD: &str = "syntra-copy";
const UNFINISHED: &str = "initializing";

fn failure(reason: &'static str) -> HostError {
    HostError::new(HostErrorKind::Unsupported, reason)
}

fn kept(kept: Kept) -> HostError {
    failure(kept.reason())
}

fn doubt(error: HostError) -> HostError {
    if error.kind == HostErrorKind::Cancelled || Kept::ALL.iter().any(|kept| kept.reason() == error.message) {
        return error;
    }
    kept(Kept::Failed)
}

fn identity(path: &Path) -> io::Result<[u64; 2]> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() || files::linked(&meta) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok([meta.dev(), meta.ino()])
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};
        let folder = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0).open(path)?;
        crate::requests::regular::identity(&folder)
    }
}

fn recorded(admin: &Path) -> Option<[u64; 2]> {
    let text = fs::read_to_string(admin.join(RECORD)).ok()?;
    let (volume, file) = text.trim().split_once(' ')?;
    Some([volume.parse().ok()?, file.parse().ok()?])
}

fn record(path: &Path, common: &Path, own: [u64; 2]) -> Option<()> {
    if identity(path).ok()? != own {
        return None;
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(admin(path, common)?.join(RECORD)).ok()?;
    file.write_all(format!("{} {}\n", own[0], own[1]).as_bytes()).ok()
}

pub(super) fn created(path: &Path, common: &Path) -> bool {
    let recorded = admin(path, common).and_then(|admin| recorded(&admin));
    recorded.is_some() && recorded == identity(path).ok()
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

struct Attempt<'a> {
    source: Git<'a>,
    common: PathBuf,
    path: &'a Path,
    own: [u64; 2],
    start: &'a str,
    branch: Option<&'a str>,
    cache: &'a Cache,
    stop: &'a AtomicBool,
}

impl Attempt<'_> {
    fn undo(&self) -> Result<(), HostError> {
        match self.path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => self.discard()?,
        }
        self.forget_branch()
    }

    fn discard(&self) -> Result<(), HostError> {
        if identity(self.path).ok() != Some(self.own) {
            return Err(kept(Kept::Foreign));
        }
        let Some(admin) = admin(self.path, &self.common) else {
            fs::remove_dir(self.path).map_err(|_| kept(Kept::Foreign))?;
            let row = rows(&self.source)?.into_iter().find(|row| Path::new(&row.tree.path) == self.path);
            return row.map_or(Ok(()), |row| release(&self.source, self.path, row.incomplete));
        };
        let partial = admin.join("locked").try_exists()?;
        let evidence =
            Evidence { path: self.path, own: self.own, admin, common: &self.common, head: self.start, branch: self.branch, known: Some(self.start), partial, git: Git::new(self.path, self.stop)?.until(self.source.deadline()), cache: self.cache, stop: self.stop };
        evidence.erase(evidence.gather()?)?;
        release(&self.source, self.path, partial)
    }

    fn forget_branch(&self) -> Result<(), HostError> {
        let Some(name) = self.branch else { return Ok(()) };
        let reference = format!("refs/heads/{name}");
        if self.source.complete(&["for-each-ref", "--format=%(refname)", &reference])?.is_empty() {
            return Ok(());
        }
        let used = rows(&self.source)?.iter().any(|row| row.tree.branch.as_deref() == Some(name));
        if used || self.source.run(&["update-ref", "-d", &reference, self.start]).is_err() {
            return Err(kept(Kept::Branch));
        }
        Ok(())
    }
}

fn release(source: &Git<'_>, path: &Path, partial: bool) -> Result<(), HostError> {
    let path = path.to_str().ok_or_else(|| kept(Kept::Record))?;
    if partial {
        source.run(&["worktree", "unlock", "--", path]).map_err(|_| kept(Kept::Record))?;
    }
    source.run(&["worktree", "remove", "--", path]).map_err(|_| kept(Kept::Record))?;
    Ok(())
}

fn line(bytes: &[u8]) -> Result<&str, HostError> {
    let text = std::str::from_utf8(bytes).map_err(|_| failure("non-Unicode path"))?;
    Ok(text.trim_end_matches(['\n', '\r']))
}

fn create(cwd: &str, name: &str, branch: bool, cache: &Cache, stop: &AtomicBool) -> Result<String, HostError> {
    let (root, cut) = git(cwd, vec!["rev-parse", "--show-toplevel"], 8192, stop)?;
    let root = line(&root)?;
    if cut || !Path::new(root).is_absolute() || root.contains(['\n', '\r']) {
        return Err(failure("Git worktree unavailable"));
    }
    let base = Path::new(root);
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
    let start = start.map_err(|error| if error.kind == HostErrorKind::Cancelled { error } else { HostError::new(HostErrorKind::Io, "Git worktree creation failed") })?;
    let start = line(&start.0)?;
    let common = common_dir(&Git::new(base, stop)?)?;
    fs::create_dir(&path)?;
    let own = identity(&path)?;
    if branch {
        if let Err(error) = git(root, vec!["branch", "--no-track", "--", name, start], 8192, stop) {
            let _ = fs::remove_dir(&path);
            let never = AtomicBool::new(false);
            let made = error.kind == HostErrorKind::Cancelled && conflicting(root, name, &never)?;
            return Err(if made { kept(Kept::Branch) } else { error });
        }
    }
    let args = if branch { vec!["worktree", "add", "--", directory, name] } else { vec!["worktree", "add", "--detach", "--", directory, start] };
    let result = git_within(root, args, 65536, CHECKOUT, stop);
    let shown = if cfg!(windows) { directory.replace('/', "\\") } else { directory.to_owned() };
    let Err(error) = result else {
        record(&path, &common, own);
        return Ok(shown);
    };
    if error.message == "command timed out" {
        record(&path, &common, own);
        return Err(HostError::new(HostErrorKind::OutcomeUnknown, "Git worktree timed out"));
    }
    let cancelled = error.kind == HostErrorKind::Cancelled;
    if !cancelled && admin(&path, &common).is_some_and(|admin| !admin.join("locked").exists()) {
        record(&path, &common, own);
        return Err(failure("Git worktree created with errors"));
    }
    let never = AtomicBool::new(false);
    let source = Git::new(base, &never)?.until(Instant::now() + CLEANUP);
    let attempt = Attempt { source, common, path: &path, own, start, branch: branch.then_some(name), cache, stop: &never };
    if let Err(reason) = attempt.undo() {
        record(&path, &attempt.common, own);
        return Err(doubt(reason));
    }
    Err(if cancelled { HostError::new(HostErrorKind::Cancelled, "Git worktree creation cancelled") } else { error })
}

fn remove(cwd: &str, tree: &Worktree, cache: &Cache, stop: &AtomicBool) -> Result<(), HostError> {
    let root = worktree(cwd).ok_or_else(|| failure("Git worktree unavailable"))?;
    let source = Git::new(&root, stop)?.until(Instant::now() + CHECKOUT);
    let row = rows(&source)?.into_iter().find(|row| row.tree == *tree).ok_or_else(invalid)?;
    if row.main {
        return Err(failure("Git main worktree"));
    }
    let path = Path::new(&tree.path);
    if root.starts_with(path) {
        return Err(invalid());
    }
    let common = common_dir(&source)?;
    let own = identity(path).map_err(|_| kept(Kept::Foreign))?;
    let admin = admin(path, &common).ok_or_else(|| kept(Kept::Foreign))?;
    let recorded = recorded(&admin).ok_or_else(|| kept(Kept::Unproven))?;
    if recorded != own {
        return Err(kept(Kept::Foreign));
    }
    if !row.incomplete {
        verify(&source, tree, stop)?;
    }
    let git = Git::new(path, stop).map_err(doubt)?.until(Instant::now() + CHECKOUT);
    let evidence = Evidence { path, own, admin, common: &common, head: &tree.head, branch: tree.branch.as_deref(), known: None, partial: row.incomplete, git, cache, stop };
    evidence.erase(evidence.gather().map_err(doubt)?)?;
    release(&source, path, row.incomplete)
}

pub(in crate::requests) fn execute(cwd: &str, operation: Utility, cache: &Cache, stop: &AtomicBool) -> Result<Reply, HostError> {
    if !Path::new(cwd).is_absolute() {
        return Err(failure("invalid home folder"));
    }
    let text = match operation {
        Utility::Worktree(name) if utility::safe_name(&name) => create(cwd, &name, false, cache, stop)?,
        Utility::Worktree(_) => return Err(failure("invalid utility name")),
        Utility::WorktreeBranch(name) if valid_branch(&name) => create(cwd, &name, true, cache, stop)?,
        Utility::WorktreeBranch(_) => return Err(failure("invalid branch name")),
        Utility::RemoveWorktree(tree) => {
            remove(cwd, &tree, cache, stop)?;
            String::new()
        }
        _ => return Err(failure("unsupported command or response")),
    };
    Ok(Reply::Text { text: text.into(), truncated: false })
}
