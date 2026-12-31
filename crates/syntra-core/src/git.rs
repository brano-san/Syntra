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
pub struct WorkingCopy {
    pub tree: Worktree,
    pub incomplete: bool,
    pub main: bool,
    pub locked: bool,
}

pub const COPY_CANCELLED: &str = phrase!("Creation cancelled. No folder or branch was created.", "Создание отменено. Папка и ветка не созданы.");
pub const COPY_UNFINISHED: &str = phrase!("Git did not write all files. An unfinished copy remains on disk.", "Git записал не все файлы. На диске осталась незавершённая копия.");
pub const COPY_CONFLICT: &str =
    phrase!("A file already existed where Git was going to write its own. The existing file was kept. An unfinished copy remains on disk.", "На месте файла, который записывал Git, уже был другой. Он сохранён без изменений. На диске осталась незавершённая копия.");
pub const COPY_TIMED_OUT: &str = phrase!("Git did not finish in 30 minutes and was stopped. An unfinished copy remains on disk.", "Git не закончил за 30 минут и остановлен. На диске осталась незавершённая копия.");
pub const COPY_FAILED: &str = phrase!("Git wrote all files but did not finish the last step, possibly a hook. The copy remains on disk.", "Git записал все файлы, но не завершил последний шаг, возможно хук. Копия осталась на диске.");
pub const COPY_BRANCH_ONLY: &str = phrase!("Git did not create the folder, but the repository now has the branch.", "Git не создал папку, но ветка уже есть в репозитории.");
pub const BRANCH_EXISTS: &str = phrase!("A branch with this or a conflicting name already exists. Choose another name.", "Ветка с таким или конфликтующим именем уже есть. Выберите другое имя.");

pub fn settled(message: &str) -> bool {
    [COPY_CANCELLED, COPY_BRANCH_ONLY, BRANCH_EXISTS].contains(&message) || leaves_folder(message)
}

pub fn leaves_folder(message: &str) -> bool {
    message == COPY_FAILED || leaves_unfinished(message)
}

pub fn leaves_unfinished(message: &str) -> bool {
    [COPY_UNFINISHED, COPY_CONFLICT, COPY_TIMED_OUT].contains(&message)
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
    ReviewTargets,
    ReviewBase,
    Copies,
    Untracked { worktree: String, path: String },
    Since { worktree: String, head: String, path: Option<String> },
    TurnStart,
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
    Copies { root: String, copies: Vec<WorkingCopy> },
    Notice(DiffNotice),
}

impl GitData {
    pub fn weight(&self) -> usize {
        let size = |tree: &Worktree| tree.path.capacity() + tree.head.capacity() + tree.branch.as_ref().map_or(0, String::capacity) + size_of::<Worktree>();
        match self {
            Self::Notice(_) => size_of::<DiffNotice>(),
            Self::Worktrees(trees) => trees.iter().map(size).sum(),
            Self::Copies { root, copies } => root.capacity() + copies.iter().map(|copy| size(&copy.tree) + size_of::<WorkingCopy>()).sum::<usize>(),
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
