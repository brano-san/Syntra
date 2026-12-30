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
    pub coverage: GitCoverage,
}

impl GitStats {
    pub fn untracked_copy(&self, file: &GitFile) -> bool {
        file.status == "??" && self.files.iter().any(|other| other.status != "??" && other.path == file.path)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GitCoverage {
    #[default]
    Complete,
    IncompleteList,
    IncompleteCounts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GitFileKind {
    #[default]
    Text,
    Binary,
    Filtered,
    Unreadable,
    Link,
    Uncounted,
}

impl GitFileKind {
    pub fn can_diff(self) -> bool {
        matches!(self, Self::Text | Self::Uncounted)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GitFile {
    pub path: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    pub kind: GitFileKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnGit {
    pub worktree: String,
    pub head: String,
    pub dirty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffNotice {
    Renamed,
    Permissions,
    Empty,
    TypeChanged,
    Encoding,
    Controls,
    Filtered,
    NoText,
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
    Untracked { worktree: String, path: String },
    Since { worktree: String, head: String, path: Option<String> },
    TurnStart,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitData {
    Worktrees(Vec<Worktree>),
    Verified(Worktree),
    Files(Box<GitStats>),
    Diff(Box<DiffSnapshot>),
    Edit(Box<EditResult>),
    Notice(DiffNotice),
}

impl GitData {
    pub fn weight(&self) -> usize {
        let size = |tree: &Worktree| tree.path.capacity() + tree.head.capacity() + tree.branch.as_ref().map_or(0, String::capacity) + size_of::<Worktree>();
        match self {
            Self::Notice(_) => size_of::<DiffNotice>(),
            Self::Worktrees(trees) => trees.iter().map(size).sum(),
            Self::Verified(tree) => size(tree),
            Self::Edit(edit) => match &**edit {
                EditResult::Preview { version, lines } => lines.iter().map(|line| line.capacity() + size_of::<String>()).sum::<usize>() + version.path.capacity() + 256,
                _ => size_of::<EditResult>(),
            },
            Self::Files(stats) => stats.files.iter().map(|file| file.path.capacity() + 96).sum::<usize>() + stats.worktree.capacity() + stats.branch.capacity() + 128,
            Self::Diff(diff) => diff.lines.iter().map(|line| line.text.capacity() + size_of::<DiffLine>()).sum::<usize>() + diff.worktree.capacity() + diff.path.capacity() + diff.previous_path.as_ref().map_or(0, String::capacity) + 128,
        }
    }
}
