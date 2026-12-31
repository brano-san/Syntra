use super::*;
use scan::Git;
use syntra_core::git::{ReviewBase, ReviewCommit, ReviewTargets};

const MAX_BRANCHES: usize = 64;
const MAX_NAME: usize = 255;
const MAX_TITLE: usize = 160;

fn missing(error: HostError) -> Result<Option<String>, HostError> {
    if error.message == "Git command failed" {
        Ok(None)
    } else {
        Err(error)
    }
}

fn line(git: &Git<'_>, args: &[&str]) -> Result<Option<String>, HostError> {
    match git.complete(args) {
        Ok(data) => Ok(std::str::from_utf8(&data).ok().map(|text| text.trim_end_matches(['\r', '\n'])).filter(|text| usable(text)).map(str::to_owned)),
        Err(error) => missing(error),
    }
}

fn usable(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && !name.starts_with('-') && !name.contains(|c: char| c.is_control() || c.is_whitespace())
}

fn object(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn list(git: &Git<'_>) -> Result<ReviewTargets, HostError> {
    let count = format!("--count={}", MAX_BRANCHES + 1);
    let names = git.complete(&["for-each-ref", "--sort=-committerdate", &count, "--format=%(refname:lstrip=2)", "refs/heads"])?;
    let names = String::from_utf8_lossy(&names);
    let mut branches: Vec<String> = names.lines().filter(|name| usable(name) && !name.contains(char::REPLACEMENT_CHARACTER)).map(str::to_owned).collect();
    let partial = names.lines().count() > MAX_BRANCHES;
    branches.truncate(MAX_BRANCHES);
    let log = match git.complete(&["log", "-20", "-z", "--no-show-signature", "--format=%H %s"]) {
        Ok(log) => log,
        Err(error) => missing(error).map(|_| Vec::new())?,
    };
    let commits = scan::records(&log).chain(log.rsplit(|b| *b == 0).next().filter(|last| !last.is_empty())).filter_map(|record| {
        let record = String::from_utf8_lossy(record);
        let (sha, title) = record.trim_end().split_once(' ').unwrap_or((record.trim_end(), ""));
        object(sha).then(|| ReviewCommit { sha: sha.to_owned(), title: title.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect() })
    });
    Ok(ReviewTargets { branches, commits: commits.collect(), partial })
}

fn default_branch(git: &Git<'_>) -> Result<Option<String>, HostError> {
    if let Some(name) = line(git, &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"])? {
        if line(git, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])?.is_some() {
            return Ok(Some(name));
        }
    }
    for folder in ["refs/remotes/origin", "refs/heads"] {
        let mut found = Vec::new();
        for name in ["main", "master"] {
            let name = format!("{folder}/{name}");
            if line(git, &["show-ref", "--verify", "--hash", &name])?.is_some() {
                found.push(name);
            }
        }
        if found.len() > 1 {
            return Ok(None);
        }
        if let Some(name) = found.pop() {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

pub(super) fn base(git: &Git<'_>) -> Result<ReviewBase, HostError> {
    let unknown = || HostError::new(HostErrorKind::NotFound, "review base unavailable");
    let name = default_branch(git)?.ok_or_else(unknown)?;
    let commit = line(git, &["merge-base", "--all", "HEAD", &name])?.filter(|sha| object(sha)).ok_or_else(unknown)?;
    let against = name.strip_prefix("refs/remotes/").or_else(|| name.strip_prefix("refs/heads/")).unwrap_or(&name).to_owned();
    Ok(ReviewBase { commit, against })
}
