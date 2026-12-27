use super::*;
use scan::Git;
use std::path::Component;
use syntra_core::git::{DiffLine, DiffSnapshot};

const MAX_BYTES: usize = 192 << 10;
const MAX_LINES: usize = 1024;
const MAX_FILE: u64 = 32 << 20;

fn safe_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= MAX_PATH && !path.chars().any(char::is_control) && Path::new(path).components().all(|c| matches!(c, Component::Normal(name) if !name.eq_ignore_ascii_case(".git")))
}

pub(super) fn head(git: &Git<'_>) -> Result<String, HostError> {
    let output = git.complete(&["rev-parse", "--verify", "HEAD"])?;
    let id = std::str::from_utf8(&output).map_err(|_| invalid())?.trim_end();
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    Ok(id.into())
}

enum Change {
    Tracked,
    Moved(String),
    Removed,
    New,
}

fn identify(git: &Git<'_>, base: &str, path: &str) -> Result<Change, HostError> {
    let output = git.complete(&["diff", "--no-ext-diff", "--no-textconv", "--no-relative", "--ignore-submodules=all", "--name-status", "-z", "--find-renames", "-l200", base, "--"])?;
    let mut fields = scan::records(&output);
    while let Some(status) = fields.next() {
        let first = fields.next().ok_or_else(invalid)?;
        match status.first() {
            Some(b'R' | b'C') => {
                if fields.next().ok_or_else(invalid)? == path.as_bytes() {
                    let old = std::str::from_utf8(first).map_err(|_| invalid())?;
                    if !safe_path(old) {
                        return Err(invalid());
                    }
                    return Ok(Change::Moved(old.into()));
                }
            }
            Some(b'D') if first == path.as_bytes() => return Ok(Change::Removed),
            Some(b'M' | b'A') if first == path.as_bytes() => return Ok(Change::Tracked),
            _ => {}
        }
    }
    let untracked = git.complete(&["ls-files", "-z", "--others", "--exclude-standard", "--", path])?;
    if scan::records(&untracked).eq([path.as_bytes()]) {
        return Ok(Change::New);
    }
    Err(invalid())
}

fn contents(root: &Path, path: &str, stop: &AtomicBool) -> Result<(u64, Vec<u8>), HostError> {
    let mut file = scan::open_file(root, path, MAX_FILE).ok_or_else(invalid)?;
    let mut hasher = DefaultHasher::new();
    let mut bytes = Vec::new();
    let mut buf = [0; 32 << 10];
    let mut total = 0;
    loop {
        check(stop)?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_FILE || buf[..n].contains(&0) {
            return Err(invalid());
        }
        hasher.write(&buf[..n]);
        let take = n.min((MAX_BYTES + 1).saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buf[..take]);
    }
    Ok((hasher.finish(), bytes))
}

pub(super) fn range(field: &str, prefix: char) -> Option<(u32, u32)> {
    let field = field.strip_prefix(prefix)?;
    let (start, count) = field.split_once(',').unwrap_or((field, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn consume(range: &mut (u32, u32)) -> Result<u32, HostError> {
    let number = range.0;
    range.0 = number.checked_add(1).ok_or_else(invalid)?;
    range.1 = range.1.checked_sub(1).ok_or_else(invalid)?;
    Ok(number)
}

fn parse(snapshot: &mut DiffSnapshot, patch: &[u8]) -> Result<(), HostError> {
    let text = std::str::from_utf8(patch).map_err(|_| invalid())?;
    let (mut old, mut new) = ((0, 0), (0, 0));
    let mut budget = MAX_BYTES;
    let mut active = false;
    for line in text.lines() {
        if line.starts_with("diff --git ") && active {
            return Err(invalid());
        }
        if let Some(header) = line.strip_prefix("@@ ") {
            if old.1 != 0 || new.1 != 0 {
                return Err(invalid());
            }
            let mut fields = header.split_whitespace();
            old = fields.next().and_then(|v| range(v, '-')).ok_or_else(invalid)?;
            new = fields.next().and_then(|v| range(v, '+')).ok_or_else(invalid)?;
            active = true;
            continue;
        }
        if !active || line.starts_with("\\ ") {
            continue;
        }
        if line.len() > budget || snapshot.lines.len() == MAX_LINES {
            snapshot.partial = true;
            return Ok(());
        }
        budget -= line.len();
        let (before, after) = match line.as_bytes().first() {
            Some(b'-') => (Some(consume(&mut old)?), None),
            Some(b'+') => (None, Some(consume(&mut new)?)),
            Some(b' ') => (Some(consume(&mut old)?), Some(consume(&mut new)?)),
            _ => return Err(invalid()),
        };
        snapshot.lines.push(DiffLine { before, after, text: line[1..].into() });
    }
    if old.1 != 0 || new.1 != 0 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn read(root: &Path, path: String, stop: &AtomicBool) -> Result<DiffSnapshot, HostError> {
    if !safe_path(&path) {
        return Err(invalid());
    }
    let git = Git::new(root, stop)?;
    let base = head(&git)?;
    let change = identify(&git, &base, &path)?;
    let (stamp, bytes) = if matches!(change, Change::Removed) {
        if !root.join(&path).symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Err(invalid());
        }
        (None, Vec::new())
    } else {
        let (stamp, bytes) = contents(root, &path, stop)?;
        (Some(stamp), bytes)
    };
    let mut snapshot = DiffSnapshot { worktree: root.to_str().ok_or_else(invalid)?.into(), path, previous_path: None, head: base, stamp, lines: vec![], partial: false };
    if matches!(change, Change::New) {
        let mut lines = bytes.split_inclusive(|b| *b == b'\n');
        for (i, line) in lines.by_ref().take(MAX_LINES).enumerate() {
            if !line.ends_with(b"\n") && bytes.len() > MAX_BYTES {
                snapshot.partial = true;
                break;
            }
            let text = std::str::from_utf8(line).map_err(|_| invalid())?.trim_end_matches(['\r', '\n']).to_owned();
            snapshot.lines.push(DiffLine { before: None, after: Some(i as u32 + 1), text });
        }
        snapshot.partial |= lines.next().is_some() || bytes.len() > MAX_BYTES;
    } else {
        let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-relative", "--ignore-submodules=all", "--find-renames", "-l200", "--unified=3", &snapshot.head, "--", &snapshot.path];
        if let Change::Moved(old) = change {
            snapshot.previous_path = Some(old);
            args.extend(snapshot.previous_path.as_deref());
        }
        let patch = git.complete(&args)?;
        parse(&mut snapshot, &patch)?;
        if let Some(stamp) = snapshot.stamp {
            if contents(root, &snapshot.path, stop)?.0 != stamp {
                return Err(invalid());
            }
        }
    }
    if head(&git)? != snapshot.head || snapshot.lines.is_empty() || snapshot.lines.iter().any(|line| line.text.chars().any(|c| c != '\t' && c.is_control())) {
        return Err(invalid());
    }
    Ok(snapshot)
}
