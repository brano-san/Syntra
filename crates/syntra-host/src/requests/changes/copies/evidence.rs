use super::*;
use scan::Stream;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const PARTIAL_FILES: usize = 64;
const PARTIAL_BYTES: u64 = 64 << 20;
const TREE_BYTES: usize = 256 << 20;
const ATTEMPTS: usize = 20;

pub(super) struct Evidence<'a> {
    pub path: &'a Path,
    pub own: [u64; 2],
    pub admin: PathBuf,
    pub common: &'a Path,
    pub head: &'a str,
    pub branch: Option<&'a str>,
    pub known: Option<&'a str>,
    pub partial: bool,
    pub git: Git<'a>,
    pub cache: &'a Cache,
    pub stop: &'a AtomicBool,
}

#[derive(PartialEq)]
pub(super) enum Mark {
    File { size: u64, sum: [u64; 2] },
    Link(PathBuf),
}

pub(super) struct Contents {
    pub files: Vec<(PathBuf, Mark)>,
    pub folders: Vec<PathBuf>,
}

struct Sum {
    size: u64,
    hashers: [DefaultHasher; 2],
}

impl Sum {
    fn new() -> Self {
        let mut hashers = [DefaultHasher::new(), DefaultHasher::new()];
        hashers[1].write_u64(u64::MAX);
        Self { size: 0, hashers }
    }

    fn add(&mut self, bytes: &[u8]) {
        self.size += bytes.len() as u64;
        self.hashers.iter_mut().for_each(|hasher| hasher.write(bytes));
    }

    fn mark(self) -> Mark {
        Mark::File { size: self.size, sum: self.hashers.map(|hasher| hasher.finish()) }
    }
}

struct Wanted {
    id: String,
    link: bool,
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("index"));
        let _ = fs::remove_file(self.0.join("index.lock"));
        let _ = fs::remove_dir(&self.0);
    }
}

pub(super) fn admin(path: &Path, common: &Path) -> Option<PathBuf> {
    let admin = linked_git_dir(path)?.canonicalize().ok()?;
    if admin.parent()? != common.join("worktrees").canonicalize().ok()? {
        return None;
    }
    let back = fs::read_to_string(admin.join("gitdir")).ok()?;
    let back = admin.join(back.trim_end_matches(['\r', '\n'])).canonicalize().ok()?;
    (back == path.join(".git").canonicalize().ok()?).then_some(admin)
}

fn empty(folder: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if identity(&path).is_err() || !empty(&path)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn only(folder: &Path, name: &str) -> io::Result<bool> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_name() != name || !entry.file_type()?.is_file() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same(one: &Path, other: &Path) -> bool {
    matches!((fs::read(one), fs::read(other)), (Ok(one), Ok(other)) if one == other)
}

impl Evidence<'_> {
    pub(super) fn gather(&self) -> Result<Contents, HostError> {
        self.vet()?;
        self.history()?;
        self.staged()?;
        let contents = self.contents()?;
        self.idle(&contents)?;
        self.vet()?;
        Ok(contents)
    }

    pub(super) fn vet(&self) -> Result<(), HostError> {
        if identity(self.path).ok() != Some(self.own) || admin(self.path, self.common).as_ref() != Some(&self.admin) {
            return Err(kept(Kept::Foreign));
        }
        let mut locked = false;
        for entry in fs::read_dir(&self.admin)? {
            let entry = entry?;
            let path = entry.path();
            let meta = path.symlink_metadata()?;
            if files::linked(&meta) {
                return Err(kept(Kept::Operation));
            }
            let name = entry.file_name();
            let known = match (name.to_str().unwrap_or_default(), meta.is_file()) {
                ("HEAD" | "commondir" | "gitdir" | "index" | "ORIG_HEAD" | "FETCH_HEAD" | "COMMIT_EDITMSG" | RECORD, true) => true,
                ("locked", true) => {
                    if !self.partial || fs::read_to_string(&path)?.trim() != UNFINISHED {
                        return Err(kept(Kept::Locked));
                    }
                    locked = true;
                    true
                }
                ("index.lock", true) if self.partial && !self.admin.join("index").try_exists()? => true,
                (name, true) if name.ends_with(".lock") => return Err(kept(Kept::Busy)),
                ("config.worktree", true) => same(&path, &self.common.join("config.worktree")),
                ("info", false) => only(&path, "sparse-checkout")? && same(&path.join("sparse-checkout"), &self.common.join("info/sparse-checkout")),
                ("logs", false) => only(&path, "HEAD")?,
                ("refs", false) => empty(&path)?,
                _ => false,
            };
            if !known {
                return Err(kept(Kept::Operation));
            }
        }
        if locked != self.partial {
            return Err(kept(Kept::Changed));
        }
        Ok(())
    }

    fn unborn(&self) -> bool {
        self.head.bytes().all(|b| b == b'0')
    }

    fn note(&self, name: &str) -> Result<Option<String>, HostError> {
        match fs::read(self.admin.join(name)) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn history(&self) -> Result<(), HostError> {
        let mut tips = BTreeSet::new();
        let log = self.note("logs/HEAD")?;
        if log.is_none() && self.known.is_none() {
            return Err(kept(Kept::Commits));
        }
        for line in log.iter().flat_map(|log| log.lines()) {
            tips.extend(line.split(' ').take(2).map(str::to_owned));
        }
        for name in ["ORIG_HEAD", "FETCH_HEAD"] {
            tips.extend(self.note(name)?.iter().flat_map(|text| text.lines()).filter_map(|line| line.split_whitespace().next()).map(str::to_owned));
        }
        if tips.iter().any(|id| id.len() != self.head.len() || !id.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(kept(Kept::Operation));
        }
        tips.retain(|id| id.bytes().any(|b| b != b'0'));
        if !self.unborn() {
            if self.git.complete(&["rev-parse", "--verify", "HEAD"])?.trim_ascii_end() != self.head.as_bytes() {
                return Err(kept(Kept::Commits));
            }
            let own = self.branch.map(|name| format!("--exclude={name}"));
            let args = ["rev-list", "-n1", self.head, "--not", "--remotes"].into_iter().chain(own.as_deref()).chain(["--branches"]).chain(self.known).collect::<Vec<_>>();
            if !self.git.complete(&args)?.is_empty() {
                return Err(kept(Kept::Commits));
            }
        } else if !tips.is_empty() {
            return Err(kept(Kept::Commits));
        }
        let mut message = self.note("COMMIT_EDITMSG")?.map(|text| text.lines().filter(|line| !line.starts_with('#')).map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_owned());
        for tips in tips.iter().map(String::as_str).collect::<Vec<_>>().chunks(100) {
            let args = ["rev-list", "-n1", "--ignore-missing"].into_iter().chain(tips.iter().copied()).chain(["--not", "--branches", "--remotes"]).chain(self.known).collect::<Vec<_>>();
            if !self.git.complete(&args)?.is_empty() {
                return Err(kept(Kept::Commits));
            }
            if let Some(written) = &message {
                let args = ["log", "--no-walk", "--ignore-missing", "--format=%B%x00"].into_iter().chain(tips.iter().copied()).collect::<Vec<_>>();
                let known = self.git.complete(&args)?;
                if String::from_utf8_lossy(&known).split('\0').any(|known| known.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim() == written) {
                    message = None;
                }
            }
        }
        if message.is_some_and(|text| !text.is_empty()) {
            return Err(kept(Kept::Operation));
        }
        Ok(())
    }

    pub(super) fn staged(&self) -> Result<(), HostError> {
        if !self.admin.join("index").try_exists()? {
            return if self.partial { Ok(()) } else { Err(kept(Kept::Changed)) };
        }
        let (changes, _) = self.git.run(&["diff-index", "--cached", "--raw", "-z", "--no-renames", "--ignore-submodules=none", self.head, "--"])?;
        if changes.is_empty() {
            Ok(())
        } else {
            Err(kept(Kept::Staged))
        }
    }

    fn expected(&self) -> Result<(BTreeMap<String, Wanted>, HashSet<String>), HostError> {
        let mut files = BTreeMap::new();
        let mut modules = HashSet::new();
        if self.unborn() {
            return Ok((files, modules));
        }
        let (data, cut) = self.git.limited(&["ls-tree", "-r", "-z", "--full-tree", self.head], TREE_BYTES)?;
        if cut {
            return Err(kept(Kept::Failed));
        }
        for record in scan::records(&data) {
            let record = std::str::from_utf8(record).map_err(|_| kept(Kept::Failed))?;
            let (meta, path) = record.split_once('\t').ok_or_else(|| kept(Kept::Failed))?;
            let mut meta = meta.split(' ');
            let (Some(mode), Some(_), Some(id)) = (meta.next(), meta.next(), meta.next()) else { return Err(kept(Kept::Failed)) };
            match mode {
                "160000" => {
                    modules.insert(path.to_owned());
                }
                "100644" | "100755" | "120000" => {
                    files.insert(path.to_owned(), Wanted { id: id.to_owned(), link: mode == "120000" });
                }
                _ => return Err(kept(Kept::Failed)),
            }
        }
        Ok((files, modules))
    }

    fn contents(&self) -> Result<Contents, HostError> {
        let (wanted, modules) = self.expected()?;
        let parents = wanted.keys().chain(&modules).flat_map(|path| path.match_indices('/').map(|(at, _)| &path[..at])).collect::<HashSet<_>>();
        let mut found = BTreeMap::new();
        let mut folders = vec![self.path.to_owned()];
        let mut stack = vec![(self.path.to_owned(), String::new())];
        while let Some((folder, prefix)) = stack.pop() {
            check(self.stop)?;
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_str().filter(|name| !name.contains('\n')).ok_or_else(|| kept(Kept::Files))?;
                let relative = format!("{prefix}{name}");
                if relative == ".git" {
                    continue;
                }
                let path = entry.path();
                let meta = path.symlink_metadata()?;
                if files::linked(&meta) || !meta.is_dir() {
                    let expected = wanted.get(&relative).is_some_and(|wanted| if files::linked(&meta) { wanted.link && meta.is_symlink() } else { meta.is_file() });
                    if !expected {
                        return Err(kept(Kept::Files));
                    }
                    found.insert(relative, (path, meta.is_symlink()));
                } else if modules.contains(&relative) {
                    if fs::read_dir(&path)?.next().is_some() {
                        return Err(kept(Kept::Files));
                    }
                    folders.push(path);
                } else if parents.contains(relative.as_str()) {
                    folders.push(path.clone());
                    stack.push((path, format!("{relative}/")));
                } else {
                    return Err(kept(Kept::Files));
                }
            }
        }
        if !self.partial && found.len() != wanted.len() {
            return Err(kept(Kept::Files));
        }
        let files = found.iter().filter_map(|(name, (path, link))| Some((name.as_str(), wanted.get(name)?.id.as_str(), path.as_path(), *link))).collect::<Vec<_>>();
        Ok(Contents { files: self.compare(&files)?, folders })
    }

    fn compare(&self, files: &[(&str, &str, &Path, bool)]) -> Result<Vec<(PathBuf, Mark)>, HostError> {
        let mut marks = Vec::with_capacity(files.len());
        if files.is_empty() {
            return Ok(marks);
        }
        let folder = std::env::temp_dir().join(format!("syntra-index-{}", syntra_core::ids::NativeId::unique().as_str()));
        fs::create_dir(&folder)?;
        let folder = Temporary(folder);
        let index = folder.0.join("index");
        let mut git = Git::new(self.path, self.stop)?.with_filters().until(self.git.deadline());
        git.set("GIT_INDEX_FILE", index.to_str().ok_or_else(|| kept(Kept::Failed))?);
        git.run(&["read-tree", self.head])?;
        let mut incomplete = 0;
        while marks.len() < files.len() {
            let input = files[marks.len()..].iter().map(|(name, id, ..)| format!("{id} {name}\n")).collect::<String>();
            let mut stream = git.stream(&["cat-file", "--batch=%(objectname)", "--buffer", "--filters"], input.into())?;
            while let Some((name, id, path, link)) = files.get(marks.len()) {
                let mark = if stream.matches(format!("{id}\n").as_bytes())? { self.identical(path, *link, &mut stream)? } else { None };
                if let Some(mark) = mark {
                    marks.push((path.to_path_buf(), mark));
                    continue;
                }
                incomplete += 1;
                if !self.partial || *link || incomplete > PARTIAL_FILES {
                    return Err(kept(Kept::Files));
                }
                marks.push((path.to_path_buf(), self.beginning(&git, name, id, path)?));
                break;
            }
            if marks.len() == files.len() && !self.partial && !stream.ended()? {
                return Err(kept(Kept::Files));
            }
        }
        Ok(marks)
    }

    fn identical(&self, path: &Path, link: bool, stream: &mut Stream<'_>) -> Result<Option<Mark>, HostError> {
        let mark = if link {
            let target = fs::read_link(path)?;
            let text = target.to_str().ok_or_else(|| kept(Kept::Files))?;
            let text = if cfg!(windows) { text.replace('\\', "/") } else { text.to_owned() };
            if !stream.matches(text.as_bytes())? {
                return Ok(None);
            }
            Mark::Link(target)
        } else {
            let mut file = self.open(path, true)?;
            let mut buffer = vec![0; 64 << 10];
            let mut sum = Sum::new();
            loop {
                let size = file.read(&mut buffer)?;
                if size == 0 {
                    break;
                }
                if !stream.matches(&buffer[..size])? {
                    return Ok(None);
                }
                sum.add(&buffer[..size]);
            }
            sum.mark()
        };
        Ok(stream.matches(b"\n")?.then_some(mark))
    }

    fn beginning(&self, git: &Git<'_>, name: &str, id: &str, path: &Path) -> Result<Mark, HostError> {
        let mut written = Vec::new();
        self.open(path, true)?.take(PARTIAL_BYTES + 1).read_to_end(&mut written)?;
        if written.len() as u64 > PARTIAL_BYTES {
            return Err(kept(Kept::Files));
        }
        let (expected, _) = git.limited(&["cat-file", "--filters", &format!("--path={name}"), id], written.len())?;
        if expected != written {
            return Err(kept(Kept::Files));
        }
        let mut sum = Sum::new();
        sum.add(&written);
        Ok(sum.mark())
    }

    pub(super) fn mark(&self, path: &Path) -> Result<Mark, HostError> {
        if path.symlink_metadata()?.is_symlink() {
            return Ok(Mark::Link(fs::read_link(path)?));
        }
        let mut file = self.open(path, false)?;
        let mut buffer = vec![0; 64 << 10];
        let mut sum = Sum::new();
        loop {
            let size = file.read(&mut buffer)?;
            if size == 0 {
                return Ok(sum.mark());
            }
            sum.add(&buffer[..size]);
        }
    }

    pub(super) fn patient<T>(&self, mut action: impl FnMut() -> io::Result<T>) -> Result<T, HostError> {
        for _ in 1..ATTEMPTS {
            match action() {
                Ok(value) => return Ok(value),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(kept(Kept::Changed)),
                Err(_) if cfg!(windows) => {
                    self.cache.forget(self.path);
                    std::thread::park_timeout(Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
        action().map_err(|_| kept(Kept::Busy))
    }

    fn open(&self, path: &Path, shared: bool) -> Result<File, HostError> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = shared;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
            options.share_mode(if shared { FILE_SHARE_READ.0 } else { 0 }).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        }
        let file = self.patient(|| options.open(path))?;
        let meta = file.metadata()?;
        if !meta.is_file() || files::linked(&meta) {
            return Err(kept(Kept::Files));
        }
        Ok(file)
    }

    #[cfg(windows)]
    fn idle(&self, contents: &Contents) -> Result<(), HostError> {
        use std::os::windows::fs::OpenOptionsExt;
        use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT};
        for (path, mark) in &contents.files {
            check(self.stop)?;
            if matches!(mark, Mark::File { .. }) {
                self.open(path, false)?;
            }
        }
        for folder in &contents.folders {
            check(self.stop)?;
            self.patient(|| OpenOptions::new().read(true).share_mode(0).custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0).open(folder))?;
        }
        Ok(())
    }

    #[cfg(unix)]
    fn idle(&self, _: &Contents) -> Result<(), HostError> {
        self.cache.forget(self.path);
        let path = self.path.canonicalize()?;
        let uses = |link: &Path| fs::read_link(link).is_ok_and(|target| target.starts_with(&path));
        for process in fs::read_dir("/proc")?.flatten() {
            check(self.stop)?;
            if !process.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let process = process.path();
            let open = fs::read_dir(process.join("fd")).is_ok_and(|links| links.flatten().any(|link| uses(&link.path())));
            if open || uses(&process.join("cwd")) {
                return Err(kept(Kept::Busy));
            }
        }
        Ok(())
    }
}
