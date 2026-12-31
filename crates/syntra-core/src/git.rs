use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_PATCH_BYTES: usize = 64 << 10;
pub const MAX_PATCHES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentEdit {
    pub worktree: String,
    pub head: String,
    pub dirty: Vec<String>,
    pub path: String,
    pub other_paths: Vec<Arc<str>>,
    pub patches: Vec<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditVersion {
    pub path: String,
    pub head: String,
    pub blob: String,
    pub identity: [u64; 2],
    pub modified_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditDecision {
    Accept,
    Reject,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditAction {
    Preview,
    Decide(EditDecision, Box<EditVersion>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditResult {
    Preview { version: EditVersion, lines: Vec<String> },
    Decided(EditDecision),
    Conflict,
    Unavailable,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GitStats {
    pub additions: u64,
    pub deletions: u64,
    pub changed: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub branch: String,
    pub worktree: String,
    pub baseline: Option<String>,
    pub files: Vec<GitFile>,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GitFile {
    pub path: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub before: Option<u32>,
    pub after: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSnapshot {
    pub worktree: String,
    pub path: String,
    pub previous_path: Option<String>,
    pub head: String,
    pub stamp: Option<u64>,
    pub lines: Vec<DiffLine>,
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitQuery {
    Worktrees,
    VerifyWorktree(Worktree),
    Files { include_untracked: bool },
    Diff { worktree: String, path: String },
    ReviewTargets,
    ReviewBase,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewTargets {
    pub branches: Vec<String>,
    pub commits: Vec<ReviewCommit>,
    pub partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCommit {
    pub sha: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewBase {
    pub commit: String,
    pub against: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitData {
    Worktrees(Vec<Worktree>),
    Verified(Worktree),
    Files(Box<GitStats>),
    Diff(Box<DiffSnapshot>),
    Edit(Box<EditResult>),
    ReviewTargets(Box<ReviewTargets>),
    ReviewBase(ReviewBase),
}

impl GitData {
    pub fn weight(&self) -> usize {
        let size = |tree: &Worktree| tree.path.capacity() + tree.head.capacity() + tree.branch.as_ref().map_or(0, String::capacity) + size_of::<Worktree>();
        match self {
            Self::Worktrees(trees) => trees.iter().map(size).sum(),
            Self::Verified(tree) => size(tree),
            Self::ReviewTargets(targets) => targets.branches.iter().map(|name| name.capacity() + size_of::<String>()).sum::<usize>() + targets.commits.iter().map(|commit| commit.sha.capacity() + commit.title.capacity() + size_of::<ReviewCommit>()).sum::<usize>(),
            Self::ReviewBase(base) => base.commit.capacity() + base.against.capacity() + size_of::<ReviewBase>(),
            Self::Edit(edit) => match &**edit {
                EditResult::Preview { version, lines } => lines.iter().map(|line| line.capacity() + size_of::<String>()).sum::<usize>() + version.path.capacity() + 256,
                _ => size_of::<EditResult>(),
            },
            Self::Files(stats) => stats.files.iter().map(|file| file.path.capacity() + 96).sum::<usize>() + stats.worktree.capacity() + stats.branch.capacity() + 128,
            Self::Diff(diff) => diff.lines.iter().map(|line| line.text.capacity() + size_of::<DiffLine>()).sum::<usize>() + diff.worktree.capacity() + diff.path.capacity() + diff.previous_path.as_ref().map_or(0, String::capacity) + 128,
        }
    }
}
