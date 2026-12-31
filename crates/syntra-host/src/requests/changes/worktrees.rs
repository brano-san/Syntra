use super::*;
use scan::Git;
use syntra_core::git::{WorkingCopy, Worktree};

fn entry(fields: &[&str], main: bool) -> Option<WorkingCopy> {
    if fields.iter().any(|s| *s == "bare" || s.starts_with("prunable") || s.chars().any(char::is_control)) {
        return None;
    }
    let path = fields.first()?.strip_prefix("worktree ")?;
    let head = fields.iter().find_map(|s| s.strip_prefix("HEAD "))?;
    if path.len() > MAX_PATH || !Path::new(path).is_absolute() || path.replace('\\', "/").starts_with("//") || !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let branch = fields.iter().find_map(|s| s.strip_prefix("branch refs/heads/")).map(str::to_owned);
    let path = if cfg!(windows) { path.replace('/', "\\") } else { path.to_owned() };
    let incomplete = !main && (fields.contains(&"locked initializing") || unwritten(Path::new(&path)));
    let locked = fields.iter().any(|s| *s == "locked" || s.starts_with("locked "));
    Some(WorkingCopy { tree: Worktree { path, head: head.to_owned(), branch }, incomplete, main, locked })
}

pub(super) fn unwritten(path: &Path) -> bool {
    linked_git_dir(path).is_some_and(|dir| dir.is_dir() && dir.parent().is_some_and(|parent| parent.ends_with("worktrees")) && !dir.join("index").exists())
}

pub(super) fn list(git: &Git<'_>) -> Result<Vec<Worktree>, HostError> {
    Ok(copies(git)?.into_iter().map(|row| row.tree).collect())
}

pub(super) fn copies(git: &Git<'_>) -> Result<Vec<WorkingCopy>, HostError> {
    let data = git.complete(&["worktree", "list", "--porcelain", "-z"])?;
    let data = std::str::from_utf8(&data).map_err(|_| invalid())?;
    let mut result = Vec::new();
    let mut budget = 128 << 10;
    for (i, row) in data.split("\0\0").filter(|row| !row.is_empty()).enumerate() {
        let fields: Vec<_> = row.split('\0').take(16).collect();
        if let Some(tree) = entry(&fields, i == 0) {
            if result.len() >= 128 || row.len() > budget {
                return Err(HostError::new(HostErrorKind::TooLarge, "too many worktrees"));
            }
            budget -= row.len();
            result.push(tree);
        }
    }
    Ok(result)
}

fn common_dir(git: &Git<'_>) -> Result<PathBuf, HostError> {
    let data = git.complete(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let path = std::str::from_utf8(&data).map_err(|_| invalid())?.trim_end_matches(['\r', '\n']);
    if !Path::new(path).is_absolute() || path.chars().any(char::is_control) || path.replace('\\', "/").starts_with("//") {
        return Err(invalid());
    }
    Ok(Path::new(path).canonicalize()?)
}

pub(super) fn verify(source: &Git<'_>, tree: &Worktree, stop: &AtomicBool) -> Result<(), HostError> {
    let row = copies(source)?.into_iter().find(|row| row.tree == *tree).ok_or_else(invalid)?;
    if row.incomplete {
        return Err(HostError::new(HostErrorKind::Unsupported, "Git worktree incomplete"));
    }
    let root = worktree(&tree.path).filter(|root| root == Path::new(&tree.path)).ok_or_else(invalid)?;
    let checkout = Git::new(&root, stop)?;
    if common_dir(source)? != common_dir(&checkout)? {
        return Err(invalid());
    }
    Ok(())
}
