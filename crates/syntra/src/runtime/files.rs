use super::*;
use syntra_host::proto::{Request, Reply};

#[cfg(test)]
mod tests;

pub(super) fn suggest(request: u64, root: TargetPath, query: String, refresh: bool, send: impl FnOnce(&Target, Request) -> Result<Reply>) -> Result<Update> {
    if root.path.is_empty() || root.path.replace('\\', "/").starts_with("//") || !root.target.is_local() && !root.path.starts_with('/') {
        return Err(Error::InvalidData);
    }
    let search = Request::FileSuggestions { root: root.path.to_string(), query, refresh };
    let Reply::FileSuggestions { paths, truncated } = send(&root.target, search)? else { return Err(Error::InvalidData) };
    if paths.len() > 64 || paths.iter().any(|path| path.len() > 4096 || path.chars().any(char::is_control) || path.split('/').any(|part| matches!(part, "" | "." | "..")) || path.starts_with('\\') || path.as_bytes().get(1) == Some(&b':')) {
        return Err(Error::InvalidData);
    }
    Ok(Update::FileSuggestions { request, paths: Some(paths), truncated })
}
