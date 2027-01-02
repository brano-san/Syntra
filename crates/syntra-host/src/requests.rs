use crate::proto::*;
use crate::{process, resolve};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, UNIX_EPOCH};

mod utility;
mod kimi;
mod ollama;
pub(crate) mod antigravity;
mod antigravity_history;
mod zcode;
#[cfg(test)]
mod tests;
mod maintenance;
pub(crate) use maintenance::parse_version;

const RESPONSE: usize = MAX_FRAME - 4096;
const MAX_ENTRIES: usize = 8192;
const PROTECTED_NAMES: [&str; 12] = [".git", ".ssh", ".aws", ".gnupg", ".netrc", ".npmrc", ".pypirc", ".codex", ".claude", ".zcode", ".gemini", "auth.json"];

mod files;
mod image;
pub(crate) mod regular;
mod changes;
pub use changes::unfinished_copy;

struct Task {
    id: RequestId,
    request: Request,
    stop: Arc<AtomicBool>,
    chunks: Receiver<(u64, Payload)>,
}
struct Pending {
    installing: bool,
    stop: Arc<AtomicBool>,
    chunks: Option<Sender<(u64, Payload)>>,
}

pub(crate) struct Pool {
    pub usage: crate::usage::Registry,
    pub qwen: crate::server::qwen::Registry,
    tasks: Sender<Task>,
    uploads: Sender<Task>,
    utilities: Sender<Task>,
    pending: HashMap<RequestId, Pending>,
    pub results: Receiver<(RequestId, Result<Reply, HostError>)>,
}

impl Pool {
    pub fn new() -> io::Result<Self> {
        let (tx, results) = bounded(8);
        let (tasks, rx) = bounded::<Task>(32);
        let (utilities, utility_rx) = bounded::<Task>(8);
        let (uploads, uploads_rx) = bounded::<Task>(2);
        let files = Arc::new(files::Cache::default());
        let changes = Arc::new(changes::Cache::default());
        let usage = crate::usage::Registry::default();
        let qwen = crate::server::qwen::Registry::default();
        for rx in [rx.clone(), rx, uploads_rx.clone(), uploads_rx, utility_rx.clone(), utility_rx] {
            let usage = usage.clone();
            let qwen = qwen.clone();
            let files = files.clone();
            let changes = changes.clone();
            let tx = tx.clone();
            std::thread::Builder::new().name("host-request".into()).spawn(move || {
                for task in rx {
                    let mut progress = |event| {
                        let _ = tx.send((task.id, Ok(Reply::InstallProgress(event))));
                    };
                    let result = run(task.request, &task.stop, task.chunks, &files, &changes, (&usage, &qwen), &mut progress);
                    if tx.send((task.id, result)).is_err() {
                        break;
                    }
                }
            })?;
        }
        Ok(Self { usage, qwen, tasks, uploads, utilities, pending: HashMap::new(), results })
    }
    pub fn submit(&mut self, id: RequestId, request: Request) -> Result<(), HostError> {
        let write = matches!(request, Request::Write { .. });
        let installing = matches!(request, Request::ReviewedInstall { .. } | Request::Install { .. } | Request::Maintenance { install: Some(_), .. });
        if installing && self.pending.values().any(|p| p.installing) {
            return Err(HostError::new(HostErrorKind::TooLarge, "CLI installation still active"));
        }
        if self.pending.contains_key(&id) || (write && self.pending.values().filter(|p| p.chunks.is_some()).count() >= 2) {
            return Err(HostError::new(HostErrorKind::TooLarge, "request already active or upload capacity exhausted"));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, chunks) = bounded(if write { (64 << 20) / MAX_CHUNK } else { 0 });
        let queue = if write {
            &self.uploads
        } else if matches!(
            request,
            Request::LocalModels { .. }
                | Request::ProviderAccess { .. }
                | Request::ProviderLogout { .. }
                | Request::Utility { .. }
                | Request::ZCodeHistory { .. }
                | Request::QwenHistory(_)
                | Request::PrepareZCodeLogin(_)
                | Request::AntigravityProbe { .. }
                | Request::AntigravityIdentity { .. }
                | Request::AntigravityHistory { .. }
        ) {
            &self.utilities
        } else {
            &self.tasks
        };
        queue.try_send(Task { id, request, stop: stop.clone(), chunks }).map_err(|_| HostError::new(HostErrorKind::TooLarge, "request queue full"))?;
        self.pending.insert(id, Pending { installing, stop, chunks: write.then_some(tx) });
        Ok(())
    }
    pub fn upload(&mut self, id: RequestId, offset: u64, bytes: Payload) {
        if let Some(p) = self.pending.get_mut(&id) {
            if let Some(tx) = &p.chunks {
                if bytes.0.is_empty() || bytes.0.len() > MAX_CHUNK || tx.try_send((offset, bytes)).is_err() {
                    p.chunks = None;
                }
            }
        }
    }
    pub fn cancel(&mut self, id: RequestId) {
        if let Some(p) = self.pending.get_mut(&id) {
            p.stop.store(true, Ordering::Release);
            p.chunks = None;
        }
    }
    pub fn complete(&mut self, id: RequestId) {
        self.pending.remove(&id);
    }
    pub fn stop(&mut self) {
        for p in self.pending.values_mut() {
            p.stop.store(true, Ordering::Release);
            p.chunks = None;
        }
    }
    pub fn idle(&self) -> bool {
        self.pending.is_empty()
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.stop();
    }
}

fn check(stop: &AtomicBool) -> Result<(), HostError> {
    if stop.load(Ordering::Acquire) {
        Err(HostError::cancelled())
    } else {
        Ok(())
    }
}

fn run(
    request: Request,
    stop: &AtomicBool,
    chunks: Receiver<(u64, Payload)>,
    files: &files::Cache,
    changes: &changes::Cache,
    (usage, qwen): (&crate::usage::Registry, &crate::server::qwen::Registry),
    progress: &mut dyn FnMut(syntra_core::maintenance::InstallProgress),
) -> Result<Reply, HostError> {
    check(stop)?;
    let result = match request {
        Request::ProviderAccess { launch, provider } => Reply::ProviderAccess(kimi::access(launch, provider, stop)?),
        Request::ProviderHome { provider } => Reply::ProviderHome(kimi::home(provider)?),
        Request::ProviderLogout { launch, provider } => kimi::logout(launch, provider, stop)?,
        Request::LocalModels { port, task } => Reply::LocalModels(ollama::handle(port, task, stop)),
        Request::ProcessUsage => Reply::ProcessUsage(usage.snapshot(stop)),
        Request::QwenHistory(query) => qwen.history(query, stop)?,
        Request::AntigravityIdentity { launch, executable } => antigravity::identity(launch, &executable, stop)?,
        Request::AntigravityProbe { launch, executable, asked_ms } => antigravity::probe(launch, &executable, asked_ms, stop)?,
        Request::AntigravityHistory { launcher, query } => antigravity_history::history(launcher, query, stop)?,
        Request::PrepareZCodeLogin(mut launch) => {
            if !launch.zcode() || launch.args != ["login"] {
                return Err(HostError::new(HostErrorKind::Unsupported, "unsupported command or response"));
            }
            let executable = resolve::prepare_default(&mut launch, true)?;
            resolve::prepare_profile(&launch)?;
            Reply::ZCodeLogin { launcher: resolve::launcher(&launch, &executable).to_owned(), executable, launch }
        }
        Request::ZCodeHistory { launcher, query } => zcode::history(launcher, query, stop)?,
        Request::Resolve { mut launch } => {
            let executable = resolve::prepare_default(&mut launch, true)?;
            Reply::Resolved { executable: resolve::launcher(&launch, &executable).to_owned(), version: None }
        }
        Request::InspectInstall(provider) => Reply::Inventory(maintenance::inventory(provider, stop)?),
        Request::CliVersion { launch, provider } => maintenance::local_version(launch, provider, stop)?,
        Request::ReviewedInstall { provider, installer, preview } => maintenance::install(provider, installer, Some(&preview), stop, progress)?,
        Request::Install { provider, installer } => maintenance::install(provider, installer, None, stop, &mut |_| {})?,
        Request::Maintenance { launch, provider, install } => maintenance::run(launch, provider, install.as_deref(), false, stop)?,
        Request::NpmDownload { launch, ticket } => maintenance::run(launch, ticket.provider, Some(&ticket), true, stop)?,
        Request::ReadImage { root, path, live, at_ms, offset, expected } => image::read(&root, &path, live, None, at_ms, offset, expected)?,
        Request::ReadProfileImage { root, path, live, login, at_ms, offset, expected } => image::read(&root, &path, Some(live), Some(login), at_ms, offset, expected)?,
        Request::Stat { path, base } => {
            let path = PathBuf::from(base.unwrap_or_default()).join(path).canonicalize()?;
            let meta = path.metadata()?;
            let modified_ms = meta.modified()?.duration_since(UNIX_EPOCH).map_or_else(|e| -(e.duration().as_millis() as i64), |d| d.as_millis() as i64);
            let path = path.into_os_string().into_string().map_err(|_| HostError::new(HostErrorKind::Unsupported, "non-Unicode path"))?;
            #[cfg(windows)]
            let path = match path.strip_prefix(r"\\?\") {
                Some(plain) if plain.as_bytes().get(1) == Some(&b':') => plain.to_owned(),
                _ => path,
            };
            Reply::Stat(FileStat { path, directory: meta.is_dir(), size: meta.len(), modified_ms })
        }
        Request::Read { path, offset, limit } => {
            if !fs::metadata(&path)?.is_file() {
                return Err(HostError::new(HostErrorKind::Unsupported, "not a regular file"));
            }
            let mut file = File::open(path)?;
            let total = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = Vec::new();
            file.take((limit as usize).min(RESPONSE) as u64).read_to_end(&mut bytes)?;
            Reply::Bytes { bytes: Payload(bytes), total }
        }
        Request::Write { path, size, create_new } => return publish(path, size, create_new, stop, chunks),
        Request::List { path, after, limit } => list(&path, after, limit, stop)?,
        Request::Search { root, query, limit } => search(&root, &query, limit, stop)?,
        Request::FileSuggestions { root, query, refresh } => files.search(root, query, refresh, stop)?,
        Request::Utility { cwd, operation } if operation.creates_copy() => return changes::create_copy(&cwd, operation, stop),
        Request::Utility { cwd, operation } => utility::execute(&cwd, operation, stop)?,
        Request::GitStatus { path, limit } => git_status(path, limit, stop)?,
        Request::GitChanges { paths, include_untracked } => changes.poll(paths, include_untracked, stop)?,
        Request::ReadGit { cwd, query } => Reply::GitData(changes::inspect(&cwd, query, stop)?),
        Request::ReviewEdit { cwd, edit, action } => return Ok(Reply::GitData(changes::review(&cwd, *edit, action, stop))),
        Request::GitDiff { path, file, limit } => {
            let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--"];
            if let Some(f) = &file {
                args.push(f)
            }
            let (bytes, mut truncated) = git(&path, args, (limit as usize).min(RESPONSE), stop)?;
            let text = String::from_utf8_lossy(&bytes);
            let len = text.floor_char_boundary((limit as usize).min(RESPONSE));
            truncated |= len < text.len();
            Reply::Text { text: text[..len].into(), truncated }
        }
    };
    check(stop)?;
    Ok(result)
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn publish(path: String, size: u64, create_new: bool, stop: &AtomicBool, chunks: Receiver<(u64, Payload)>) -> Result<Reply, HostError> {
    if size > 64 << 20 {
        return Err(HostError::new(HostErrorKind::TooLarge, "upload exceeds 64 MiB"));
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = Path::new(&path).with_file_name(format!(".syntra-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&temp)?;
    let temp = Temporary(temp);
    let mut file = file;
    let mut written = 0;
    while written < size {
        let part = chunks.recv();
        check(stop)?;
        let (offset, bytes) = part.map_err(|_| HostError::new(HostErrorKind::TooLarge, "upload interrupted or queue full"))?;
        if offset != written || bytes.0.len() as u64 > size - written {
            return Err(HostError::new(HostErrorKind::Io, "invalid upload offset or size"));
        }
        file.write_all(&bytes.0)?;
        written += bytes.0.len() as u64;
    }
    file.sync_all()?;
    drop(file);
    check(stop)?;
    if create_new {
        fs::hard_link(&temp.0, &path)?
    } else {
        fs::rename(&temp.0, &path)?
    }
    Ok(Reply::Written { path })
}

fn list(path: &str, after: Option<String>, limit: u32, stop: &AtomicBool) -> Result<Reply, HostError> {
    let mut page = BTreeMap::new();
    let mut truncated = false;
    let mut size = 0;
    for item in fs::read_dir(path)? {
        check(stop)?;
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        if after.as_ref().is_some_and(|s| &name <= s) {
            continue;
        }
        let meta = item.metadata()?;
        size += name.len() + 24;
        page.insert(name, (meta.is_dir(), meta.len()));
        while page.len() > (limit as usize).min(MAX_ENTRIES) || size > RESPONSE {
            let Some((name, _)) = page.pop_last() else { break };
            size -= name.len() + 24;
            truncated = true;
        }
    }
    Ok(Reply::Entries { entries: page.into_iter().map(|(name, (directory, size))| DirEntry { name, directory, size }).collect(), truncated })
}

fn search(root: &str, query: &str, limit: u32, stop: &AtomicBool) -> Result<Reply, HostError> {
    let mut stack = vec![fs::read_dir(root)?];
    let query = query.to_lowercase();
    let mut entries = Vec::new();
    let mut size = 0;
    let mut visited = 0;
    let mut truncated = false;
    while let Some(dir) = stack.last_mut() {
        check(stop)?;
        let Some(item) = dir.next() else {
            stack.pop();
            continue;
        };
        visited += 1;
        if visited > 100_000 {
            truncated = true;
            break;
        }
        let item = item?;
        let path = item.path();
        if matches!(item.file_name().to_str(), Some(".git" | "node_modules" | "target")) {
            continue;
        }
        let directory = item.file_type()?.is_dir();
        if directory {
            if stack.len() >= 64 {
                truncated = true;
            } else if let Ok(dir) = fs::read_dir(&path) {
                stack.push(dir)
            } else {
                truncated = true
            }
        }
        let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
        if name.to_lowercase().contains(&query) {
            size += name.len() + 24;
            if entries.len() >= (limit as usize).min(MAX_ENTRIES) || size > RESPONSE {
                truncated = true;
                break;
            }
            entries.push(DirEntry { name: name.into_owned(), directory, size: item.metadata()?.len() });
        }
    }
    Ok(Reply::Entries { entries, truncated })
}

fn git(path: &str, args: Vec<&str>, limit: usize, stop: &AtomicBool) -> Result<(Vec<u8>, bool), HostError> {
    git_within(path, args, &[], limit, Duration::from_secs(30), stop)
}

fn git_within(path: &str, args: Vec<&str>, env: &[(&str, &str)], limit: usize, timeout: Duration, stop: &AtomicBool) -> Result<(Vec<u8>, bool), HostError> {
    check(stop)?;
    let mut launch = Launch {
        program: Program::Named("git".into()),
        cwd: path.into(),
        args: ["--no-pager", "--literal-pathspecs"].into_iter().chain(args).map(str::to_owned).collect(),
        env: [("GIT_OPTIONAL_LOCKS", "0"), ("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C")].iter().chain(env).map(|(k, v)| ((*k).into(), Some((*v).into()))).collect(),
    };
    let exe = resolve::prepare(&mut launch)?;
    process::capture(&exe, &launch, limit, timeout, stop)
}

fn git_status(path: String, limit: u32, stop: &AtomicBool) -> Result<Reply, HostError> {
    let (root, _) = git(&path, vec!["rev-parse", "--show-toplevel"], MAX_CHUNK, stop)?;
    let root = String::from_utf8_lossy(&root).trim_end_matches(['\r', '\n']).to_owned();
    let (data, truncated) = git(&root, vec!["status", "--porcelain=v1", "-z", "--branch"], RESPONSE, stop)?;
    Ok(Reply::GitStatus(parse_status(root, &data, limit, truncated)))
}

fn parse_status(root: String, data: &[u8], limit: u32, mut truncated: bool) -> GitStatus {
    let mut fields = data.split_inclusive(|&b| b == 0).filter_map(|s| s.strip_suffix(&[0]));
    let header = String::from_utf8_lossy(fields.next().unwrap_or_default());
    let header = header.strip_prefix("## ").unwrap_or_default();
    let (branch, tracking) = header.split_once("...").unwrap_or((header, ""));
    let branch = branch.strip_prefix("No commits yet on ").or_else(|| branch.strip_prefix("Initial commit on ")).unwrap_or(branch);
    let branch = (!branch.is_empty() && !branch.starts_with("HEAD (")).then(|| branch.to_owned());
    let (mut ahead, mut behind) = (0, 0);
    if let Some((_, counts)) = tracking.strip_suffix(']').and_then(|s| s.rsplit_once(" [")) {
        for field in counts.split(", ") {
            if let Some(n) = field.strip_prefix("ahead ") {
                ahead = n.parse().unwrap_or_default()
            }
            if let Some(n) = field.strip_prefix("behind ") {
                behind = n.parse().unwrap_or_default()
            }
        }
    }
    let mut changed = Vec::new();
    let mut size = root.len() + branch.as_ref().map_or(0, String::len);
    while let Some(entry) = fields.next() {
        if entry.len() < 4 {
            continue;
        }
        if entry[..2].iter().any(|b| matches!(b, b'R' | b'C')) {
            fields.next();
        }
        let path = String::from_utf8_lossy(&entry[3..]);
        size += path.len() + 32;
        if changed.len() >= (limit as usize).min(MAX_ENTRIES) || size > RESPONSE {
            truncated = true;
            break;
        }
        changed.push(GitChange { path: path.into_owned(), code: String::from_utf8_lossy(&entry[..2]).into_owned(), added: None, removed: None });
    }
    GitStatus { root, branch, ahead, behind, changed, truncated }
}
