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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingCopy {
    pub tree: Worktree,
    pub incomplete: bool,
    pub main: bool,
    pub created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Foreign,
    Unproven,
    Locked,
    Staged,
    Commits,
    Files,
    Operation,
    Busy,
    Changed,
    Failed,
    Branch,
    Record,
}

impl Kept {
    pub const ALL: [Self; 12] = [Self::Foreign, Self::Unproven, Self::Locked, Self::Staged, Self::Commits, Self::Files, Self::Operation, Self::Busy, Self::Changed, Self::Failed, Self::Branch, Self::Record];

    pub fn reason(self) -> &'static str {
        match self {
            Self::Foreign => "Git worktree kept: foreign",
            Self::Unproven => "Git worktree kept: unproven",
            Self::Locked => "Git worktree kept: locked",
            Self::Staged => "Git worktree kept: staged",
            Self::Commits => "Git worktree kept: commits",
            Self::Files => "Git worktree kept: files",
            Self::Operation => "Git worktree kept: operation",
            Self::Busy => "Git worktree kept: busy",
            Self::Changed => "Git worktree kept: changed",
            Self::Failed => "Git worktree kept: failed",
            Self::Branch => "Git worktree kept: branch",
            Self::Record => "Git worktree kept: record",
        }
    }

    pub fn phrase(self) -> &'static str {
        match self {
            Self::Foreign => phrase!("Folder kept: it is not the one Syntra created, or it holds another repository.", "Папка сохранена: это не та папка, которую создала Syntra, или в ней другой репозиторий."),
            Self::Unproven => phrase!("Folder kept: Syntra has no record of creating it. Remove it with git worktree remove.", "Папка сохранена: нет записи о том, что её создала Syntra. Удалите её командой git worktree remove."),
            Self::Locked => phrase!("Folder kept: it is locked with git worktree lock.", "Папка сохранена: она заблокирована командой git worktree lock."),
            Self::Staged => phrase!("Folder kept: it has staged changes.", "Папка сохранена: в ней есть подготовленные к коммиту изменения."),
            Self::Commits => phrase!("Folder kept: it has commits that are not in a remote or another branch.", "Папка сохранена: в ней есть коммиты, которых нет ни на сервере, ни в другой ветке."),
            Self::Files => phrase!("Folder kept: it has changed, new or ignored files, or links.", "Папка сохранена: в ней есть изменённые, новые или игнорируемые файлы либо ссылки."),
            Self::Operation => phrase!("Folder kept: Git holds its own data for this copy, such as an unfinished operation or a submodule.", "Папка сохранена: Git хранит для этой копии отдельные данные, например незавершённую операцию или подмодуль."),
            Self::Busy => phrase!("Folder kept: a chat or another program is using it. Close them and try again.", "Папка сохранена: её использует чат или другая программа. Закройте их и повторите."),
            Self::Changed => phrase!(
                "Removal stopped: the folder changed or is in use. Your files are kept. Files identical to the commit may be gone, git restore . returns them.",
                "Удаление остановлено: папка изменилась или используется. Ваши файлы сохранены. Файлы, совпадающие с коммитом, могли быть удалены, их вернёт git restore ."
            ),
            Self::Failed => phrase!("Folder kept: Syntra could not check its contents.", "Папка сохранена: не удалось проверить её содержимое."),
            Self::Branch => phrase!("The folder is removed. The new branch is kept because it changed or is in use.", "Папка удалена. Новая ветка сохранена: она изменилась или используется."),
            Self::Record => phrase!("The folder is removed, but Git still lists it. Run git worktree prune.", "Папка удалена, но Git ещё показывает её в списке. Выполните git worktree prune."),
        }
    }
}

pub const COPY_CANCELLED: &str = phrase!("Creation cancelled. Nothing was left on disk.", "Создание отменено. На диске ничего не осталось.");
pub const COPY_TIMED_OUT: &str = phrase!("Git did not finish the copy in 30 minutes. The incomplete folder is kept.", "Git не закончил копию за 30 минут. Незавершённая папка сохранена.");
pub const COPY_FAILED: &str = phrase!("Git created the copy but reported an error, possibly from a hook. The folder is kept.", "Git создал копию, но сообщил об ошибке, возможно в хуке. Папка сохранена.");
pub const BRANCH_EXISTS: &str = phrase!("A branch with this or a conflicting name already exists. Choose another name.", "Ветка с таким или конфликтующим именем уже есть. Выберите другое имя.");

pub fn settled(message: &str) -> bool {
    [COPY_CANCELLED, BRANCH_EXISTS].contains(&message) || leaves_folder(message)
}

pub fn leaves_folder(message: &str) -> bool {
    [COPY_TIMED_OUT, COPY_FAILED].contains(&message) || Kept::ALL.iter().any(|kept| kept.phrase() == message)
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
    Copies,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitData {
    Worktrees(Vec<Worktree>),
    Verified(Worktree),
    Files(Box<GitStats>),
    Diff(Box<DiffSnapshot>),
    Edit(Box<EditResult>),
    Copies { root: String, copies: Vec<WorkingCopy> },
}

impl GitData {
    pub fn weight(&self) -> usize {
        let size = |tree: &Worktree| tree.path.capacity() + tree.head.capacity() + tree.branch.as_ref().map_or(0, String::capacity) + size_of::<Worktree>();
        match self {
            Self::Worktrees(trees) => trees.iter().map(size).sum(),
            Self::Copies { root, copies } => root.capacity() + copies.iter().map(|copy| size(&copy.tree) + size_of::<WorkingCopy>()).sum::<usize>(),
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
