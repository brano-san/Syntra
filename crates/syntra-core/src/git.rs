use crate::phrase;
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
    pub incomplete: bool,
    pub main: bool,
}

pub const COPY_CANCELLED: &str = phrase!("Creation cancelled. Nothing was left on disk.", "Создание отменено. На диске ничего не осталось.");
pub const COPY_LEFT: &str = phrase!("Creation stopped, but Syntra could not safely clean up. Check Git worktrees in the project menu.", "Создание остановлено, но безопасно убрать созданное не удалось. Проверьте «Рабочие копии Git» в меню проекта.");
pub const COPY_TIMED_OUT: &str = phrase!(
    "Git did not finish the worktree in 30 minutes. The incomplete copy is still on disk. Remove it from Git worktrees in the project menu.",
    "Git не закончил рабочую копию за 30 минут. Незавершённая копия осталась на диске. Удалите её в «Рабочих копиях Git» в меню проекта."
);
pub const BRANCH_EXISTS: &str = phrase!("A branch with this or a conflicting name already exists. Choose another name.", "Ветка с таким или конфликтующим именем уже есть. Выберите другое имя.");

pub fn settled(message: &str) -> bool {
    [COPY_CANCELLED, COPY_LEFT, COPY_TIMED_OUT, BRANCH_EXISTS].contains(&message)
}

pub fn valid_branch(name: &str) -> bool {
    name.len() <= 128
        && name != "HEAD"
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        && name.split('/').all(|part| !part.is_empty() && !part.starts_with(['.', '-']) && !part.ends_with('.') && !part.ends_with(".lock") && !part.contains(".."))
}

pub fn copy_folder(repository: &str, name: &str) -> String {
    format!("{repository}-{}", name.replace('/', "-"))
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitData {
    Worktrees(Vec<Worktree>),
    Verified(Worktree),
    Files(Box<GitStats>),
    Diff(Box<DiffSnapshot>),
    Edit(Box<EditResult>),
}

impl GitData {
    pub fn weight(&self) -> usize {
        let size = |tree: &Worktree| tree.path.capacity() + tree.head.capacity() + tree.branch.as_ref().map_or(0, String::capacity) + size_of::<Worktree>();
        match self {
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
