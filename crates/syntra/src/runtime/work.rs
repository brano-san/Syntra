use super::*;
use syntra_host::proto::{Request, Reply, HostErrorKind};
use syntra_ui::effect::{IconState, OpenAction, ResolvedLink};
use syntra_core::command::Attachment;
use syntra_core::git::{AgentEdit, EditAction, EditResult, GitData};
use std::path::Path;

const LIMIT: usize = 64 << 20;
const PREVIEW_LIMIT: usize = 1 << 20;

mod git;

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Git,
    ReadGit(u64),
    Edit(SessionId, u64),
    Copy,
    History,
    Import(u64, ProviderKind),
    Compare(u64),
    Export(u64),
    InspectTurn(u64),
    TurnUsage(u64),
    Utility(u64),
    FileSuggestions(u64),
    Find(SessionId),
    Icon(ProjectId),
    Image(u64),
    GalleryIndex(u64),
    GalleryPage(u64),
    Attach(SessionId),
    CheckAttachments(u64),
    Preview(u64),
    Other,
}
impl Key {
    fn of(effect: &Effect) -> Self {
        match effect {
            Effect::WatchGit { .. } => Key::Git,
            Effect::ReadGit { request, .. } => Key::ReadGit(*request),
            Effect::ReviewEdit { request, session, .. } => Key::Edit(*session, *request),
            Effect::CopyRange { .. } => Key::Copy,
            Effect::CheckAttachments { request, .. } => Key::CheckAttachments(*request),
            Effect::SearchHistory { .. } => Key::History,
            Effect::BrowseImport { request, provider, .. } => Key::Import(*request, *provider),
            Effect::CompareHistory { request, .. } => Key::Compare(*request),
            Effect::ExportChat { request, .. } => Key::Export(*request),
            Effect::InspectTurn { request, .. } => Key::InspectTurn(*request),
            Effect::LoadTurnUsage { request, .. } => Key::TurnUsage(*request),
            Effect::ImportOne { request, entry, .. } => Key::Import(*request, entry.provider),
            Effect::Utility { request, .. } => Key::Utility(*request),
            Effect::FileSuggestions { request, .. } => Key::FileSuggestions(*request),
            Effect::FindInSession { session, .. } => Key::Find(*session),
            Effect::GalleryIndex { request, .. } => Key::GalleryIndex(*request),
            Effect::GalleryPage { request, .. } => Key::GalleryPage(*request),
            Effect::DecodeImage { key, .. } => Key::Image(*key),
            Effect::SetProjectIcon { project, .. } => Key::Icon(*project),
            Effect::AttachFiles { session, .. } | Effect::StorePastedImage { session, .. } => Self::Attach(*session),
            Effect::OpenResource { action: OpenAction::Preview(key), .. } => Self::Preview(*key),
            _ => Self::Other,
        }
    }
}

enum Check {
    History(Box<import::Check>),
    Edit(Box<AgentEdit>),
}

struct Job {
    id: u64,
    revisions: Vec<Option<u64>>,
    check: Option<Check>,
    effect: Effect,
    root: Option<TargetPath>,
    targets: Arc<[Target]>,
    cancel: Cancellation,
}

pub(super) struct Completed {
    id: u64,
    result: Result<Output>,
}

#[derive(Default)]
struct Output {
    edit: Option<(SessionId, ConnectionId, NativeId, String)>,
    archive: Option<Box<import::Imported>>,
    comparison: Option<(Box<import::Check>, syntra_core::history::ComparisonResult)>,
    git: Option<Box<Reply>>,
    update: Option<Update>,
    icon: Option<(ProjectId, Option<Vec<u8>>)>,
}

impl From<Update> for Output {
    fn from(update: Update) -> Self {
        Self { update: Some(update), ..Self::default() }
    }
}

pub(super) struct Pool {
    git: git::Monitor,
    jobs: Sender<Job>,
    deferred: VecDeque<(Target, Effect, usize)>,
    pub results: Receiver<Completed>,
    pending: HashMap<u64, (Key, Cancellation, usize)>,
    next: u64,
}

impl Pool {
    pub(super) fn blocks_restart(&self) -> bool {
        self.pending.values().any(|(key, _, _)| matches!(key, Key::Import(..) | Key::Export(_) | Key::Edit(..) | Key::Utility(_) | Key::Icon(_) | Key::Attach(_) | Key::CheckAttachments(_) | Key::Other)) || !self.deferred.is_empty()
    }

    pub(super) fn depths(&self) -> [usize; 4] {
        [self.jobs.len(), self.deferred.len(), self.pending.values().map(|(_, _, b)| b).sum(), self.deferred.iter().map(|(_, _, b)| b).sum()]
    }
    pub fn new(port: Arc<dyn WorkPort>) -> std::io::Result<Self> {
        let (jobs, rx) = bounded::<Job>(64);
        let (tx, results) = bounded(8);
        for i in 0..2 {
            let rx = rx.clone();
            let tx = tx.clone();
            let port = port.clone();
            thread::Builder::new().name(format!("work-{i}")).spawn(move || {
                for job in rx {
                    let id = job.id;
                    let result = job.cancel.check().and_then(|_| job.execute(port.as_ref()));
                    if tx.send(Completed { id, result }).is_err() {
                        break;
                    }
                }
            })?;
        }
        Ok(Self { git: git::Monitor::default(), jobs, results, deferred: VecDeque::new(), pending: HashMap::new(), next: 0 })
    }

    fn cancel(&self, key: Key) {
        for (k, c, _) in self.pending.values() {
            if *k == key {
                c.cancel();
            }
        }
    }
    pub fn supersede(&self, effect: &Effect) {
        match effect {
            Effect::CopyRange { .. } => self.cancel(Key::Copy),
            Effect::FindInSession { session, .. } => self.cancel(Key::Find(*session)),
            _ => {}
        }
    }
    pub(super) fn cancel_gallery(&mut self, key: u64, close: bool) {
        self.cancel_image(key);
        for (kind, cancel, _) in self.pending.values() {
            if matches!(kind, Key::GalleryPage(_)) || close && matches!(kind, Key::GalleryIndex(_)) {
                cancel.cancel()
            }
        }
        self.deferred.retain(|(_, effect, _)| !matches!(effect, Effect::DecodeImage { key: image, .. } if *image == key));
    }

    pub fn cancel_image(&self, key: u64) {
        self.cancel(Key::Image(key));
    }
    pub(super) fn cancel_export(&self, request: u64) {
        self.cancel(Key::Export(request));
    }

    pub(super) fn cancel_import(&mut self, request: Option<u64>) {
        let matches = |key| matches!(key, Key::Import(r, _) | Key::Compare(r) if request.is_none_or(|id| id == r));
        self.deferred.retain(|(_, e, _)| !matches(Key::of(e)));
        for (key, c, _) in self.pending.values() {
            if matches(*key) {
                c.cancel();
            }
        }
    }

    pub fn cancel_all(&self) {
        for (_, c, _) in self.pending.values() {
            c.cancel();
        }
    }

    fn queue(&mut self, effect: Effect, root: Option<TargetPath>, targets: &[Target]) -> Result<()> {
        self.queue_with_check(effect, root, targets, None)
    }

    fn queue_with_check(&mut self, effect: Effect, root: Option<TargetPath>, targets: &[Target], check: Option<Check>) -> Result<()> {
        let key = Key::of(&effect);
        if !matches!(key, Key::Other | Key::Attach(_)) {
            self.cancel(key);
        }
        let bytes = match &effect {
            Effect::ReviewEdit { .. } => 160 << 10,
            Effect::StorePastedImage { png, .. } => png.len(),
            Effect::EmbeddedImage { bytes, .. } | Effect::DecodeImage { source: ImageSource::Encoded { bytes, .. }, .. } => bytes.len(),
            _ => 0,
        };
        if bytes + self.pending.values().map(|(_, _, b)| b).sum::<usize>() > LIMIT {
            return Err(Error::TooLarge);
        }
        self.next += 1;
        let cancel = Cancellation::default();
        let id = self.next;
        let revisions = match &effect {
            Effect::WatchGit { roots, .. } => roots.iter().map(|root| self.git.known.get(root).copied()).collect(),
            _ => Vec::new(),
        };
        let job = Job { id, effect, root, targets: targets.into(), cancel: cancel.clone(), revisions, check };
        self.jobs.try_send(job).map_err(|_| Error::Busy)?;
        self.pending.insert(id, (key, cancel, bytes));
        Ok(())
    }
}

impl Engine {
    fn work_failed(&mut self, key: Key, error: Error) {
        match key {
            Key::ReadGit(request) | Key::Edit(_, request) => {
                self.emit(Update::GitData { request, data: None });
                return;
            }
            Key::Export(request) => {
                use syntra_ui::effect::ExportResult;
                let result = if matches!(error, Error::Cancelled) { ExportResult::Cancelled } else { ExportResult::Failed };
                self.emit(Update::Exported { request, result });
                return;
            }
            Key::InspectTurn(request) => self.emit(Update::TurnDetails { request, preview: None }),
            Key::TurnUsage(request) => self.emit(Update::TurnUsage { request, usage: None }),
            Key::Compare(request) => {
                use syntra_core::history::ComparisonIssue;
                let issue = if matches!(error, Error::Closed) { ComparisonIssue::Offline } else { ComparisonIssue::Unreadable };
                self.emit(Update::Compared { request, result: Err(issue) });
                return;
            }
            Key::Import(request, _) => {
                let message = match error {
                    Error::TooLarge => syntra_core::phrase!("Archive exceeds safety limit", "Архив превышает лимит размера"),
                    Error::InvalidData => syntra_core::phrase!("Invalid or changed archive", "Архив повреждён или изменился"),
                    _ => syntra_core::phrase!("Cannot read this location. Check the target and permissions.", "Нет доступа к истории. Проверьте среду и права."),
                };
                self.emit(Update::ImportFailed { request, message: message.into() });
                return;
            }
            Key::Utility(request) => {
                self.emit(Update::Utility { request, result: None, logout: None });
                return;
            }
            Key::FileSuggestions(request) => {
                self.emit(Update::FileSuggestions { request, paths: None, truncated: false });
                return;
            }
            Key::Attach(session) => self.emit(Update::Attached { session, attachments: Vec::new() }),
            Key::CheckAttachments(request) => {
                self.emit(Update::AttachmentsChecked { request, available: false });
                return;
            }
            Key::Preview(key) => self.emit(Update::Preview { key, text: "".into(), truncated: false }),
            Key::GalleryIndex(request) => self.emit(Update::GalleryIndex { request, entries: None }),
            Key::GalleryPage(request) => self.emit(Update::GalleryPage { request, pictures: Vec::new() }),
            Key::Image(key) => self.emit(Update::Image { key, image: Err(error.to_string()) }),
            _ => {}
        }
        self.failure(None, error);
    }
    pub(super) fn job(&mut self, effect: Effect) {
        let key = Key::of(&effect);
        if self.closing.is_some() {
            return;
        }
        if let Effect::ReviewEdit { session, connection, turn, path, action, .. } = &effect {
            let checked = self.sessions.get_mut(session).and_then(|s| {
                if s.failed || s.pending.is_some() || s.waiting.is_some() || s.meta.archived || self.pool.pending.values().any(|(key, _, _)| matches!(key, Key::Edit(id, _) if id == session)) {
                    return None;
                }
                let edit = s.state.agent_edit(*connection, turn, path)?;
                let previous = s.edit_preview.take();
                if let EditAction::Decide(_, version) = action {
                    if !previous.is_some_and(|(c, t, p, v)| c == *connection && t == *turn && p == *path && v == **version) {
                        return None;
                    }
                }
                Some((s.meta.root.clone(), Check::Edit(Box::new(edit))))
            });
            let Some((root, check)) = checked else {
                self.work_failed(key, Error::InvalidData);
                return;
            };
            if let Err(e) = self.pool.queue_with_check(effect, Some(root), &[], Some(check)) {
                self.work_failed(key, e);
            }
            return;
        }
        if let Effect::CompareHistory { request, session, profile } = effect {
            self.pool.cancel_import(None);
            let meta = self.sessions.get(&session).map(|s| &s.meta).or_else(|| self.saved.get(&session).map(|s| &s.0));
            if meta.is_some_and(|m| m.root.target.is_local() && m.history.source.is_some() && self.settings.enabled(m.provider)) && !self.hosts.get(&Target::Local).is_some_and(|h| h.ready) {
                if self.pool.deferred.len() >= 64 {
                    self.work_failed(key, Error::Busy);
                    return;
                }
                self.pool.deferred.push_back((Target::Local, effect, 0));
                self.connect(Target::Local);
                return;
            }
            match self.history_check(request, session, profile) {
                Ok(check) => {
                    if let Err(e) = self.pool.queue_with_check(effect, None, &[], Some(Check::History(check))) {
                        self.work_failed(key, e);
                    }
                }
                Err(reason) => self.emit(Update::Compared { request, result: Err(reason) }),
            }
            return;
        }
        if let Effect::Utility { root, provider, profile, operation, .. } = &effect {
            let scope = QuotaScope { provider: *provider, target: root.target.clone() };
            let logout = matches!(operation, syntra_core::command::Utility::Logout(_));
            if !self.settings.enabled(*provider) || operation.account_bound() && *profile != self.quota.profile(&scope) || logout && self.sessions.values().any(|s| s.meta.provider == *provider && s.meta.root.target == root.target && s.state.status().turn.is_some()) {
                self.work_failed(key, Error::Busy);
                return;
            }
        }
        if matches!(effect, Effect::FileSuggestions { refresh: true, .. }) {
            self.pool.deferred.retain(|(_, waiting, _)| !matches!(waiting, Effect::FileSuggestions { .. }));
            for (key, cancel, _) in self.pool.pending.values() {
                if matches!(key, Key::FileSuggestions(_)) {
                    cancel.cancel();
                }
            }
        }
        if matches!(&effect,Effect::AttachFiles{paths,..} if paths.len()>64) {
            self.work_failed(key, Error::TooLarge);
            return;
        }
        if let Key::Import(_, provider) = key {
            if !self.settings.enabled(provider) {
                self.work_failed(key, Error::Unsupported);
                return;
            }
            self.pool.cancel_import(None);
        }
        let root = match &effect {
            Effect::BrowseImport { target, .. } => self.facts.get(target).map(|facts| TargetPath { target: target.clone(), path: facts.home.as_str().into() }),
            Effect::ImportOne { entry, .. } => self.facts.get(&entry.file.target).map(|facts| TargetPath { target: entry.file.target.clone(), path: facts.home.as_str().into() }),
            Effect::StorePastedImage { session, .. } | Effect::AttachFiles { session, .. } => self.sessions.get(session).map(|s| s.meta.root.clone()).or_else(|| self.saved.get(session).map(|(m, _)| m.root.clone())),
            _ => None,
        };
        let needs_host = match &effect {
            Effect::CheckAttachments { target, .. } => Some(target),
            Effect::BrowseImport { target, .. } => Some(target),
            Effect::ImportOne { entry, .. } => Some(&entry.file.target),
            Effect::Utility { root, .. } | Effect::FileSuggestions { root, .. } | Effect::ReadGit { root, .. } => Some(&root.target),
            Effect::StorePastedImage { .. } | Effect::AttachFiles { .. } => root.as_ref().map(|root| &root.target),
            Effect::OpenResource { target, .. } | Effect::ResolveLink { target, .. } => Some(target),
            Effect::DecodeImage { target, source: ImageSource::Path(_), .. } => Some(target),
            _ => None,
        };
        let offline = |target: &Target| (!target.is_local() || matches!(key, Key::Import(..))) && !self.hosts.get(target).is_some_and(|h| h.ready);
        let source = match &effect {
            Effect::AttachFiles { paths, .. } => paths.iter().filter_map(|path| picked(&self.targets, Target::Local, path.to_str()?).ok()).map(|p| p.target).find(offline),
            _ => None,
        };
        if let Some(target) = needs_host.filter(|t| offline(t)).cloned().or(source) {
            let size = match &effect {
                Effect::StorePastedImage { png, .. } => png.len(),
                _ => 0,
            };
            if self.pool.deferred.len() >= 64 || self.pool.deferred.iter().map(|(_, _, bytes)| bytes).sum::<usize>().saturating_add(size) > LIMIT {
                self.work_failed(key, Error::Busy);
                return;
            }
            self.pool.deferred.push_back((target.clone(), effect, size));
            self.connect(target);
            return;
        }
        if let Err(e) = self.pool.queue(effect, root, &self.targets) {
            self.work_failed(key, e);
        }
    }

    pub(super) fn forget_jobs(&mut self, session: SessionId) {
        self.pool.deferred.retain(|(_, effect, _)| !matches!(effect,Effect::AttachFiles{session:id,..}|Effect::StorePastedImage{session:id,..} if session==*id));
    }

    pub(super) fn resume_work(&mut self, target: &Target, ready: bool) {
        for _ in 0..self.pool.deferred.len() {
            let Some((pending, effect, size)) = self.pool.deferred.pop_front() else { break };
            if pending != *target {
                self.pool.deferred.push_back((pending, effect, size));
            } else if ready {
                self.job(effect);
            } else {
                self.work_failed(Key::of(&effect), Error::Closed);
            }
        }
    }

    pub(super) fn completed(&mut self, job: Completed) {
        let Some((key, cancel, _)) = self.pool.pending.remove(&job.id) else { return };
        if cancel.check().is_err() && !matches!(key, Key::Export(_)) {
            return;
        }
        if key == Key::Git {
            self.git_reply(job.result.ok().and_then(|output| output.git).map(|reply| *reply));
            return;
        }
        match job.result {
            Ok(Output { update, icon, archive, comparison, edit, .. }) => {
                if let (Some((id, connection, turn, path)), Some(Update::GitData { data: Some(GitData::Edit(result)), .. })) = (edit, &update) {
                    if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection) && s.state.status().last_finished_turn.as_ref() == Some(&turn)) {
                        match &**result {
                            EditResult::Preview { version, .. } => s.edit_preview = Some((connection, turn, path, version.clone())),
                            EditResult::Decided(choice) => {
                                s.state.reviewed(connection, &turn, &path, *choice);
                                self.publish_one(id);
                            }
                            _ => {}
                        }
                    }
                }
                if let Some((check, result)) = comparison {
                    self.finish_comparison(*check, result);
                }
                if let Some(archive) = archive {
                    self.import_archive(*archive);
                }
                if let Some((project, original)) = icon {
                    self.write(Write::Icon { project, original });
                }
                if let Some(update) = update {
                    if let Update::Utility { logout: Some(scope), .. } = &update {
                        let ids = self.processes.iter().filter_map(|(id, p)| (&p.scope == scope).then_some(*id)).collect::<Vec<_>>();
                        for id in ids {
                            self.sign_out(id);
                            self.stop(id, DisconnectReason::SignedOut, String::new())
                        }
                        self.setup(scope.target.clone());
                    }
                    if matches!(&update,Update::Attached{session,..} if !self.sessions.contains_key(session)&&!self.saved.contains_key(session)) {
                        return;
                    }
                    self.emit(update);
                }
            }
            Err(Error::Cancelled) if !matches!(key, Key::Export(_) | Key::Edit(..) | Key::FileSuggestions(_) | Key::Utility(_) | Key::ReadGit(_)) => {}
            Err(e) => self.work_failed(key, e),
        }
    }
}

pub(super) fn picked(targets: &[Target], target: Target, path: &str) -> Result<TargetPath> {
    syntra_ui::effect::picked_path(targets, target, path).map_err(|_| Error::InvalidData)
}

fn stat(port: &dyn WorkPort, target: &Target, path: String, base: Option<String>, cancel: &Cancellation) -> Result<syntra_host::proto::FileStat> {
    let Reply::Stat(stat) = port.request(target, Request::Stat { path, base }, cancel)? else { return Err(Error::InvalidData) };
    Ok(stat)
}

fn beginning(port: &dyn WorkPort, source: &TargetPath, cancel: &Cancellation) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    loop {
        cancel.check()?;
        let limit = (PREVIEW_LIMIT - data.len()).min(512 << 10) as u32;
        let req = Request::Read { path: source.path.to_string(), offset: data.len() as u64, limit };
        let Reply::Bytes { bytes, total } = port.request(&source.target, req, cancel)? else { return Err(Error::InvalidData) };
        if bytes.0.len() > limit as usize {
            return Err(Error::InvalidData);
        }
        data.extend_from_slice(&bytes.0);
        let truncated = total > data.len() as u64;
        if !truncated || bytes.0.is_empty() || data.len() >= PREVIEW_LIMIT {
            return Ok((data, truncated));
        }
    }
}

fn read(port: &dyn WorkPort, source: &TargetPath, limit: usize, cancel: &Cancellation) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut size = None;
    loop {
        cancel.check()?;
        let req = Request::Read { path: source.path.to_string(), offset: data.len() as u64, limit: 512 << 10 };
        let Reply::Bytes { bytes, total } = port.request(&source.target, req, cancel)? else { return Err(Error::InvalidData) };
        if total > limit as u64 {
            return Err(Error::TooLarge);
        }
        if total == 0 && data.is_empty() && bytes.0.is_empty() {
            return Ok(data);
        }
        if bytes.0.is_empty() || data.len() + bytes.0.len() > total as usize {
            return Err(Error::InvalidData);
        }
        if data.is_empty() {
            data.reserve_exact(total as usize);
        } else if Some(total) != size {
            return Err(Error::InvalidData);
        }
        size = Some(total);
        data.extend_from_slice(&bytes.0);
        if data.len() as u64 == total {
            return Ok(data);
        }
    }
}

fn url(link: &str) -> bool {
    let Some((scheme, rest)) = link.split_once("://") else { return false };
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) && !rest.is_empty() && !rest.starts_with(['/', '?', '#']) && !link.contains(['\\', '"']) && !link.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end_matches(' ');
    ["CON", "NUL", "AUX", "PRN", "CONIN$", "CONOUT$"].iter().any(|name| stem.eq_ignore_ascii_case(name))
        || stem.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("COM") || p.eq_ignore_ascii_case("LPT")) && matches!(&stem[3..], "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
}

fn image_bytes(port: &dyn WorkPort, target: &Target, base: &str, path: String, limit: usize, cancel: &Cancellation) -> Result<Vec<u8>> {
    if !valid_path(target, &path) || !valid_path(target, base) {
        return Err(Error::InvalidData);
    }
    let info = stat(port, target, path, Some(base.to_owned()), cancel)?;
    if !valid_path(target, &info.path) || !inside(port, target, base, &info.path, cancel)? {
        return Err(Error::InvalidData);
    }
    if info.directory || info.size > limit as u64 {
        return Err(Error::TooLarge);
    }
    read(port, &TargetPath { target: target.clone(), path: info.path.into() }, limit, cancel)
}

fn inside(port: &dyn WorkPort, target: &Target, base: &str, path: &str, cancel: &Cancellation) -> Result<bool> {
    if within(target, base, path) {
        return Ok(true);
    }
    match stat(port, target, base.to_owned(), None, cancel) {
        Ok(root) => Ok(within(target, &root.path, path)),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Ok(false),
    }
}

fn within(target: &Target, root: &str, path: &str) -> bool {
    if cfg!(windows) && target.is_local() {
        return Path::new(root).is_absolute() && Path::new(path).starts_with(root);
    }
    let base = root.trim_end_matches('/');
    root.starts_with('/') && (path == base || path.strip_prefix(base).is_some_and(|tail| tail.starts_with('/')))
}

pub(crate) fn valid_path(target: &Target, path: &str) -> bool {
    if path.is_empty() || path.chars().any(char::is_control) || ["\\\\", "//", "/\\", "\\/"].iter().any(|p| path.starts_with(p)) {
        return false;
    }
    if cfg!(windows) && target.is_local() {
        let bytes = path.as_bytes();
        let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\');
        let tail = if drive { &path[3..] } else { path };
        !tail.contains([':', '"', '*', '?', '<', '>', '|']) && tail.split(['\\', '/']).all(|part| matches!(part, "." | "..") || !device(part) && !part.ends_with(['.', ' ']))
    } else {
        !path.contains([':', '\\'])
    }
}

fn suffix(path: &str) -> (&str, Option<u32>) {
    if let Some((path, n)) = path.rsplit_once(':') {
        if let Some(value) = n.parse::<u32>().ok().filter(|v| *v > 0) {
            return (path, Some(value));
        }
    }
    (path, None)
}

fn file_uri(target: &Target, link: &str) -> Option<String> {
    let tail = link.get(5..)?;
    let path = if let Some(rest) = tail.strip_prefix("//") {
        let (host, path) = rest.split_once('/')?;
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        format!("/{path}")
    } else {
        tail.to_owned()
    };
    if !path.starts_with('/') || path.contains(['?', '#']) {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(b) = input.next() {
        if b == b'%' {
            let hi = char::from(input.next()?).to_digit(16)?;
            let lo = char::from(input.next()?).to_digit(16)?;
            bytes.push((16 * hi + lo) as u8);
        } else {
            bytes.push(b)
        }
    }
    let mut path = String::from_utf8(bytes).ok()?;
    if cfg!(windows) && target.is_local() {
        if path.as_bytes().get(2) != Some(&b':') {
            return None;
        }
        path.remove(0);
    }
    Some(path)
}
fn resolve(port: &dyn WorkPort, target: &Target, base: String, link: String, cancel: &Cancellation) -> Result<ResolvedLink> {
    if url(&link) {
        return Ok(ResolvedLink::Url(link));
    }
    let link = if link.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) { file_uri(target, &link).ok_or(Error::InvalidData)? } else { link };
    let (path, last) = suffix(&link);
    let (path, first) = suffix(path);
    let (line, column) = if first.is_some() { (first, last) } else { (last, None) };
    let unc;
    let path = if !target.is_local() && (path.starts_with("\\\\") || path.starts_with("//")) {
        let Ok(found) = picked(std::slice::from_ref(target), target.clone(), path) else { return Ok(ResolvedLink::Blocked { reason: Error::TargetMismatch.to_string() }) };
        unc = found.path;
        unc.as_ref()
    } else {
        path
    };
    if !valid_path(target, path) || !valid_path(target, &base) {
        return Ok(ResolvedLink::Blocked { reason: syntra_core::phrase!("Invalid path", "Недопустимый путь").into() });
    }
    match stat(port, target, path.into(), Some(base.clone()), cancel) {
        Ok(info) => {
            if !valid_path(target, &info.path) {
                return Ok(ResolvedLink::Blocked { reason: syntra_core::phrase!("Invalid path", "Недопустимый путь").into() });
            }
            let outside = !inside(port, target, &base, &info.path, cancel)?;
            Ok(ResolvedLink::File { path: info.path, line, column, directory: info.directory, outside })
        }
        Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => Ok(ResolvedLink::Missing { path: path.into() }),
        Err(e) => Err(e),
    }
}

fn attachment(source: TargetPath) -> Attachment {
    let extension = Path::new(source.path.as_ref()).extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let media_type = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    };
    Attachment { source, media_type: media_type.into(), image: media_type.starts_with("image/") }
}

impl Job {
    fn execute(self, port: &dyn WorkPort) -> Result<Output> {
        let c = &self.cancel;
        let update = match self.effect {
            Effect::CompareHistory { .. } => {
                let Some(Check::History(check)) = self.check else { return Err(Error::InvalidData) };
                let result = check.compare(port, c);
                return Ok(Output { comparison: Some((check, result)), ..Output::default() });
            }
            Effect::BrowseImport { request, provider, .. } => {
                let listing = import::Roots::new(self.root.ok_or(Error::InvalidData)?, provider)?.scan(port, c)?;
                Update::ImportListing { request, listing }
            }
            Effect::ImportOne { request, entry, project, workspace } => {
                let (archive, stamp) = import::Roots::new(self.root.ok_or(Error::InvalidData)?, entry.provider)?.load(port, c, &entry)?;
                return Ok(Output { archive: Some(Box::new(import::Imported { request, project, workspace, archive, stamp })), ..Output::default() });
            }
            Effect::WatchGit { roots, include_untracked } => {
                let target = self.targets.first().ok_or(Error::InvalidData)?;
                let paths = roots.into_iter().map(|root| root.path.to_string()).zip(self.revisions).collect();
                let reply = port.request(target, Request::GitChanges { paths, include_untracked }, c)?;
                return Ok(Output { git: Some(Box::new(reply)), ..Output::default() });
            }
            Effect::CopyRange { session, request, stream, mut from, mut to, russian, root } => {
                if to < from {
                    std::mem::swap(&mut from, &mut to);
                }
                let mut text = String::new();
                let mut next = from.block.0;
                let end = to.block.0.checked_add(1).ok_or(Error::TooLarge)?;
                while next < end {
                    c.check()?;
                    let blocks = port.page(session, &stream, next..end.min(next.saturating_add(128)), c)?;
                    if blocks.is_empty() {
                        return Err(Error::InvalidData);
                    }
                    for block in &blocks {
                        if block.id.0 != next || next >= end {
                            return Err(Error::InvalidData);
                        }
                        next += 1;
                    }
                    port.copy_text()(&blocks, from, to, &mut text, russian, &root);
                    if text.len() > LIMIT {
                        return Err(Error::TooLarge);
                    }
                }
                Update::Copied { request, text: text.into() }
            }
            Effect::ResolveLink { request, target, base, link } => Update::Link { request, link: resolve(port, &target, base, link, c)? },
            Effect::ReadGit { request, root, query } => {
                let Reply::GitData(data) = port.request(&root.target, Request::ReadGit { cwd: root.path.to_string(), query }, c)? else { return Err(Error::InvalidData) };
                Update::GitData { request, data: Some(data) }
            }
            Effect::ReviewEdit { request, session, connection, turn, path, action } => {
                let root = self.root.ok_or(Error::InvalidData)?;
                let Some(Check::Edit(edit)) = self.check else { return Err(Error::InvalidData) };
                let reply = port.request(&root.target, Request::ReviewEdit { cwd: root.path.to_string(), edit, action: action.clone() }, c)?;
                let Reply::GitData(GitData::Edit(result)) = reply else { return Err(Error::InvalidData) };
                let valid = match (&action, &*result) {
                    (EditAction::Preview, EditResult::Preview { lines, .. }) => !lines.is_empty() && lines.len() <= 1024,
                    (EditAction::Decide(choice, _), EditResult::Decided(actual)) => choice == actual,
                    (_, EditResult::Conflict | EditResult::Unavailable | EditResult::Unknown) => true,
                    _ => false,
                };
                if !valid {
                    return Err(Error::InvalidData);
                }
                let update = Update::GitData { request, data: Some(GitData::Edit(result)) };
                return Ok(Output { update: Some(update), edit: Some((session, connection, turn, path)), ..Output::default() });
            }
            Effect::Utility { request, root, operation, .. } => {
                let logout = if let syntra_core::command::Utility::Logout(provider) = &operation { Some(QuotaScope { provider: *provider, target: root.target.clone() }) } else { None };
                let Reply::Text { text, truncated: false } = port.request(&root.target, Request::Utility { cwd: root.path.to_string(), operation }, c)? else { return Err(Error::InvalidData) };
                if text.len() > 65536 {
                    return Err(Error::TooLarge);
                }
                Update::Utility { request, result: Some(text), logout }
            }
            Effect::FileSuggestions { request, root, query, refresh } => files::suggest(request, root, query, refresh, |target, search| port.request(target, search, c))?,
            Effect::OpenUrl { url: link } => {
                if !url(&link) {
                    return Err(Error::InvalidData);
                }
                port.open_url(&link, c)?;
                return Ok(Output::default());
            }
            Effect::OpenResource { target, path, line, action } => {
                let source = picked(&self.targets, target.clone(), &path)?;
                if source.target != target {
                    return Err(Error::InvalidData);
                }
                if !valid_path(&target, &source.path) || (target.is_local() && !Path::new(source.path.as_ref()).is_absolute()) {
                    return Err(Error::InvalidData);
                }
                let info = stat(port, &target, source.path.to_string(), None, c)?;
                if !valid_path(&target, &info.path) {
                    return Err(Error::InvalidData);
                }
                let source = TargetPath { target, path: info.path.into() };
                if let OpenAction::Preview(key) = action {
                    let (mut data, truncated) = beginning(port, &source, c)?;
                    if truncated {
                        data.truncate(data.iter().rposition(|b| *b == b'\n').map_or(data.len(), |end| end + 1));
                    }
                    let text = String::from_utf8_lossy(&data);
                    let text = if text.contains('\0') { "" } else { text.as_ref() };
                    return Ok(Update::Preview { key, text: text.into(), truncated }.into());
                }
                let image = if action == OpenAction::CopyImage { Some(image::decode(&read(port, &source, LIMIT, c)?, u32::MAX)?) } else { None };
                c.check()?;
                port.resource(source, action, line, image, c)?;
                return Ok(Output::default());
            }
            Effect::GalleryIndex { session, request, stream, blocks } => {
                let mut entries = Vec::new();
                let mut next = 0u32;
                const ENTRY_LIMIT: usize = 1 << 18;
                while next < blocks {
                    c.check()?;
                    let page = port.page(session, &stream, next..blocks.min(next.saturating_add(128)), c)?;
                    if page.is_empty() {
                        return Err(Error::InvalidData);
                    }
                    for block in page {
                        c.check()?;
                        if block.id.0 != next || next >= blocks {
                            return Err(Error::InvalidData);
                        }
                        next += 1;
                        syntra_ui::transcript::pictures::visit(&block, |location, _| {
                            if entries.len() <= ENTRY_LIMIT {
                                entries.push(location)
                            }
                        });
                        if entries.len() > ENTRY_LIMIT {
                            return Err(Error::TooLarge);
                        }
                    }
                }
                Update::GalleryIndex { request, entries: Some(entries) }
            }
            Effect::GalleryPage { session, request, stream, root, locations, prefetch } => {
                let mut pictures = Vec::new();
                for location in locations.into_iter().take(if prefetch { 2 } else { 1 }) {
                    c.check()?;
                    let id = location.block.0;
                    let blocks = port.page(session, &stream, id..id.saturating_add(1), c)?;
                    let Some(block) = blocks.first().filter(|b| b.id == location.block) else { continue };
                    if let Some(mut pic) = syntra_ui::transcript::pictures::get(block, &root, location) {
                        if prefetch {
                            let budget = syntra_ui::effect::GalleryImage::NEIGHBOR_LIMIT;
                            if pic.bytes() > budget {
                                continue;
                            }
                            if let ImageSource::Path(path) = &pic.source {
                                match image_bytes(port, &pic.root.target, &pic.root.path, path.clone(), budget - pic.bytes(), c) {
                                    Ok(bytes) => pic.prefetched = Some(bytes.into()),
                                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                                    Err(_) => {}
                                }
                            }
                        }
                        pictures.push(pic)
                    }
                }
                Update::GalleryPage { request, pictures }
            }
            Effect::EmbeddedImage { bytes, action } => {
                c.check()?;
                port.embedded(image::decode(&bytes, u32::MAX)?, action, c)?;
                return Ok(Output::default());
            }
            Effect::DecodeImage { key, target, base, source, max_side } => {
                let decode = || match source {
                    ImageSource::Encoded { bytes, .. } => image::decode(&bytes, max_side),
                    ImageSource::Remote(_) => Err(Error::Unsupported),
                    ImageSource::Path(path) => {
                        let bytes = image_bytes(port, &target, &base, path, LIMIT, c)?;
                        image::decode(&bytes, max_side)
                    }
                };
                Update::Image { key, image: decode().map_err(|e| e.to_string()) }
            }
            Effect::SetProjectIcon { project, source } => {
                let (icon, original) = if let Some(source) = source {
                    let source = picked(&self.targets, Target::Local, source.to_str().ok_or(Error::InvalidData)?)?;
                    let bytes = read(port, &source, 4 << 20, c)?;
                    let image = match image::decode(&bytes, 128) {
                        Ok(image) => image,
                        Err(e) => return Ok(Update::ProjectIcon { project, icon: IconState::Corrupt(e.to_string()) }.into()),
                    };
                    (IconState::Ready(image), Some(bytes))
                } else {
                    (IconState::None, None)
                };
                return Ok(Output { update: Some(Update::ProjectIcon { project, icon }), icon: Some((project, original)), ..Output::default() });
            }
            Effect::StorePastedImage { session, png } => {
                let root = self.root.ok_or(Error::InvalidData)?;
                if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Err(Error::InvalidData);
                }
                image::decode(&png, 1)?;
                c.check()?;
                let source = port.upload(&root, "paste.png", png, c)?;
                if source.target != root.target {
                    return Err(Error::InvalidData);
                }
                Update::Attached { session, attachments: vec![attachment(source)] }
            }
            Effect::AttachFiles { session, paths } => {
                let root = self.root.ok_or(Error::InvalidData)?;
                if paths.len() > 64 {
                    return Err(Error::TooLarge);
                }
                let mut attachments = Vec::new();
                for path in paths {
                    c.check()?;
                    let mut source = picked(&self.targets, Target::Local, path.to_str().ok_or(Error::InvalidData)?)?;
                    if source.target != root.target {
                        let bytes = read(port, &source, LIMIT, c)?;
                        let name = source.path.rsplit(['\\', '/']).next().ok_or(Error::InvalidData)?;
                        if matches!(name, "" | "." | "..") {
                            return Err(Error::InvalidData);
                        }
                        source = port.upload(&root, name, bytes, c)?;
                        if source.target != root.target {
                            return Err(Error::InvalidData);
                        }
                    } else {
                        let info = stat(port, &source.target, source.path.to_string(), None, c)?;
                        if info.directory {
                            return Err(Error::InvalidData);
                        }
                        if info.size > LIMIT as u64 {
                            return Err(Error::TooLarge);
                        }
                    }
                    attachments.push(attachment(source));
                }
                Update::Attached { session, attachments }
            }
            Effect::CheckAttachments { request, target, files } => {
                if files.len() > 64 {
                    return Err(Error::TooLarge);
                }
                for file in files {
                    c.check()?;
                    if file.target != target || !valid_path(&target, &file.path) {
                        return Err(Error::InvalidData);
                    }
                    let info = stat(port, &target, file.path.to_string(), None, c)?;
                    if info.directory || info.size > LIMIT as u64 {
                        return Err(Error::InvalidData);
                    }
                }
                Update::AttachmentsChecked { request, available: true }
            }
            effect => port.read(effect, c)?,
        };
        Ok(update.into())
    }
}

#[cfg(test)]
mod tests;
