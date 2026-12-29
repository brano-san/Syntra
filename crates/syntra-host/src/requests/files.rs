use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

mod ignore;
#[cfg(test)]
mod tests;

const MAX_PATH: usize = 4096;
const MAX_RESULTS: usize = 64;
const MAX_FILES: usize = 30_000;
const MAX_BYTES: usize = 2 << 20;

#[derive(Default)]
pub(super) struct Cache {
    folders: Mutex<VecDeque<(String, Arc<Index>)>>,
    serial: AtomicU64,
}

#[derive(Default)]
struct Index {
    serial: u64,
    files: Vec<(String, String)>,
    truncated: bool,
}

impl Cache {
    pub(super) fn search(&self, root: String, query: String, refresh: bool, stop: &AtomicBool) -> Result<Reply, HostError> {
        if query.len() > 512 || root.len() > 32768 || !Path::new(&root).is_absolute() || root.replace('\\', "/").starts_with("//") {
            return Err(HostError::new(HostErrorKind::Unsupported, "invalid file search"));
        }
        let folders = || self.folders.lock().map_err(|_| HostError::new(HostErrorKind::Io, "file index unavailable"));
        if !refresh {
            let cached = folders()?.iter().find(|(path, _)| path == &root).map(|(_, index)| index.clone());
            if let Some(index) = cached {
                return index.matches(&query, stop);
            }
        }
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        if refresh {
            folders()?.retain(|(path, index)| path != &root || index.serial > serial);
        }
        let index = Arc::new(Index::scan(Path::new(&root), serial, stop)?);
        let reply = index.matches(&query, stop)?;
        let mut folders = folders()?;
        if !folders.iter().any(|(path, old)| path == &root && old.serial > serial) {
            folders.retain(|(path, _)| path != &root);
            folders.push_front((root, index));
            folders.truncate(4);
        }
        Ok(reply)
    }
}

pub(super) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

impl Index {
    fn scan(root: &Path, serial: u64, stop: &AtomicBool) -> Result<Self, HostError> {
        let mut rules = ignore::Rules::default();
        rules.enter(root, 0)?;
        let mut stack = vec![(fs::read_dir(root)?, String::new(), 0)];
        let mut index = Self { serial, ..Self::default() };
        let mut bytes = 0;
        let mut visited = 0;
        while let Some((dir, prefix, previous)) = stack.last_mut() {
            check(stop)?;
            let Some(entry) = dir.next() else {
                rules.leave(*previous);
                stack.pop();
                continue;
            };
            visited += 1;
            if visited > 100_000 {
                index.truncated = true;
                break;
            }
            let Ok(entry) = entry else {
                index.truncated = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                index.truncated = true;
                continue;
            };
            if [".git", "node_modules", "target"].iter().any(|s| name.eq_ignore_ascii_case(s)) {
                continue;
            }
            if prefix.len() + name.len() > MAX_PATH || name.chars().any(char::is_control) {
                index.truncated = true;
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                index.truncated = true;
                continue;
            };
            let path = format!("{prefix}{name}");
            if linked(&meta) {
                continue;
            }
            let candidate = if cfg!(windows) { std::borrow::Cow::Owned(path.to_ascii_lowercase()) } else { std::borrow::Cow::Borrowed(path.as_str()) };
            if rules.ignored(&candidate, &candidate[prefix.len()..], meta.is_dir())? {
                continue;
            }
            if meta.is_dir() {
                if stack.len() >= 64 {
                    index.truncated = true;
                } else if let Ok(dir) = fs::read_dir(entry.path()) {
                    let previous = rules.enter(&entry.path(), path.len() + 1)?;
                    stack.push((dir, format!("{path}/"), previous));
                } else {
                    index.truncated = true;
                }
            } else if meta.is_file() {
                bytes += path.len();
                if index.files.len() >= MAX_FILES || bytes > MAX_BYTES {
                    index.truncated = true;
                    break;
                }
                index.files.push((path.to_lowercase(), path));
            }
        }
        index.truncated |= rules.truncated;
        index.files.sort_unstable();
        Ok(index)
    }

    fn matches(&self, query: &str, stop: &AtomicBool) -> Result<Reply, HostError> {
        let query = query.to_lowercase();
        let mut results = Vec::new();
        for (lower, path) in &self.files {
            check(stop)?;
            if let Some(rank) = score(lower, &query) {
                results.push((rank, path));
            }
        }
        let truncated = self.truncated || results.len() > MAX_RESULTS;
        results.sort_by_key(|r| r.0);
        let paths = results.into_iter().take(MAX_RESULTS).map(|(_, path)| path.clone()).collect();
        Ok(Reply::FileSuggestions { paths, truncated })
    }
}

fn score(path: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let file = path.rsplit('/').next()?;
    if file == query {
        return Some(0);
    }
    if file.starts_with(query) {
        return Some(1);
    }
    if file.contains(query) {
        return Some(2);
    }
    if path.contains(query) {
        return Some(3);
    }
    let mut rest = path;
    let mut cost = 4;
    for ch in query.chars() {
        let gap = rest.find(ch)?;
        cost += gap + usize::from(gap != 0) * 8;
        rest = &rest[gap + ch.len_utf8()..];
    }
    Some(cost)
}
