use super::*;
use scan::Git;
use std::path::Component;
use syntra_core::git::{AgentEdit, EditAction, EditDecision, EditResult, EditVersion};

mod guard;
mod patch;
#[cfg(test)]
mod tests;

const MAX_FILE: usize = 1 << 20;

fn displayable(text: &str) -> bool {
    !text.chars().any(|c| c != '\t' && c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{1e}'))
}

fn safe_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    displayable(name)
        && !name.is_empty()
        && !name.contains(['\\', ':', '\t'])
        && !name.ends_with(['.', ' '])
        && !matches!(lower.as_str(), ".git" | ".ssh" | ".aws" | ".gnupg" | ".codex" | ".claude" | ".zcode" | ".netrc" | ".npmrc" | ".pypirc" | ".git-credentials" | "auth.json" | "id_rsa" | "id_ed25519")
        && !lower.starts_with(".env")
        && !lower.contains("credential")
        && !lower.ends_with(".pem")
        && !lower.ends_with(".key")
        && !matches!(stem, "con" | "prn" | "aux" | "nul")
        && !(stem.len() == 4 && (stem.starts_with("lpt") || stem.starts_with("com")) && stem.ends_with(|c: char| c.is_ascii_digit()))
}

fn verified_directory_prefix<'a>(root: &'a Path, dir: &'a Path) -> Option<&'a Path> {
    if dir.starts_with(root) {
        return Some(root);
    }
    #[cfg(windows)]
    {
        let prefix = dir.ancestors().find(|p| p.components().count() == root.components().count())?;
        for part in prefix.ancestors() {
            if files::linked(&part.symlink_metadata().ok()?) {
                return None;
            }
        }
        let resolved = prefix.canonicalize().ok()?;
        if Path::new(resolved.to_str()?.strip_prefix(r"\\?\")?) == root {
            return Some(prefix);
        }
    }
    None
}

fn relative(root: &Path, dir: &Path, name: &str) -> Option<String> {
    if name.is_empty() || name.len() > 4096 || name.replace('\\', "/").starts_with("//") {
        return None;
    }
    let path = Path::new(name);
    if !dir.starts_with(root) || path.components().any(|part| matches!(part, Component::ParentDir)) {
        return None;
    }
    let target = if path.is_absolute() { path.strip_prefix(dir).ok()? } else { path };
    if target.components().any(|part| matches!(part, Component::Prefix(_) | Component::RootDir)) {
        return None;
    }
    let full = dir.join(target);
    let mut parts = Vec::new();
    for part in full.strip_prefix(root).ok()?.components() {
        let Component::Normal(name) = part else { return None };
        let name = name.to_str()?;
        if !safe_component(name) {
            return None;
        }
        parts.push(name);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn blob(git: &Git<'_>, head: &str, path: &str) -> Option<String> {
    if diff::head(git).ok()? != head {
        return None;
    }
    let tree = git.complete(&["ls-tree", "-z", head, "--", path]).ok()?;
    let (meta, file) = std::str::from_utf8(&tree).ok()?.strip_suffix('\0')?.split_once('\t')?;
    let (mode, id) = meta.split_once(" blob ")?;
    if file != path || !matches!(mode, "100644" | "100755") || id.len() != head.len() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let index = git.complete(&["ls-files", "-z", "-v", "--stage", "--", path]).ok()?;
    (index == format!("H {mode} {id} 0\t{path}\0").as_bytes()).then(|| id.to_owned())
}

fn check_edit(cwd: &str, edit: AgentEdit, action: EditAction, stop: &AtomicBool) -> Option<EditResult> {
    let root = worktree(cwd)?;
    if root != Path::new(&edit.worktree) || edit.other_paths.len() > 128 {
        return None;
    }
    let dir = Path::new(cwd);
    let prefix = verified_directory_prefix(&root, dir)?;
    let path = relative(prefix, dir, &edit.path)?;
    if edit.dirty.iter().any(|p| p.eq_ignore_ascii_case(&path)) || edit.other_paths.iter().filter_map(|p| relative(prefix, dir, p)).any(|p| p.eq_ignore_ascii_case(&path)) {
        return Some(EditResult::Conflict);
    }
    let git = Git::new(&root, stop).ok()?;
    if !git.filtered([path.as_bytes()]).ok()?.is_empty() {
        return None;
    }
    let Some(id) = blob(&git, &edit.head, &path) else { return Some(EditResult::Conflict) };
    let mut before = String::from_utf8(git.complete(&["cat-file", "blob", &id]).ok()?).ok()?;
    let Some((mut after, lines)) = patch::replay(&before, &edit) else { return Some(EditResult::Conflict) };
    if after.is_empty() && before.contains('\n') && !before.contains('\r') {
        return Some(EditResult::Conflict);
    }
    let write = matches!(action, EditAction::Decide(EditDecision::Reject, _));
    let target = root.join(&path);
    let mut snapshot = guard::Guard::acquire(target.clone(), false)?;
    let verified = snapshot.verify(after.as_bytes()).or_else(|| {
        if before.contains('\r') || !after.contains('\n') {
            return None;
        }
        before = before.replace('\n', "\r\n");
        after = after.replace('\n', "\r\n");
        if before.len() > MAX_FILE || after.len() > MAX_FILE {
            return None;
        }
        snapshot.verify(after.as_bytes())
    });
    let Some((identity, modified_ns)) = verified else { return Some(EditResult::Conflict) };
    drop(snapshot);
    let version = EditVersion { path, head: edit.head, blob: id, identity, modified_ns };
    if blob(&git, &version.head, &version.path).as_ref() != Some(&version.blob) || stop.load(Ordering::Acquire) {
        return Some(EditResult::Conflict);
    }
    let mut decision_guard = guard::Guard::acquire(target, write)?;
    if decision_guard.verify(after.as_bytes()) != Some((identity, modified_ns)) || stop.load(Ordering::Acquire) {
        return Some(EditResult::Conflict);
    }
    Some(match action {
        EditAction::Preview => EditResult::Preview { version, lines },
        EditAction::Decide(_, expected) if version != *expected => EditResult::Conflict,
        EditAction::Decide(EditDecision::Accept, _) => EditResult::Decided(EditDecision::Accept),
        EditAction::Decide(EditDecision::Reject, _) => decision_guard.reject(before.as_bytes(), after.as_bytes()),
    })
}

pub(in crate::requests) fn review(cwd: &str, edit: AgentEdit, action: EditAction, stop: &AtomicBool) -> GitData {
    GitData::Edit(Box::new(check_edit(cwd, edit, action, stop).unwrap_or(EditResult::Unavailable)))
}
