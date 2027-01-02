use super::*;
use sha2::{Digest, Sha256};
mod comparison;
mod opencode;
mod kimi;
mod continued;
mod discovery;
pub(super) use discovery::{Discovery, Found, PreviewCache};
mod lineage;
mod antigravity;
mod qwen;
mod zcode;
#[cfg(test)]
mod tests;
pub(super) use comparison::Check;
pub(super) use kimi::usage::Cursor as KimiUsage;
pub(super) use continued::{Finding, Look, Probe};
use std::hash::{Hash, Hasher};
use syntra_core::{
    history::{Archive, Listing, Preview, Record},
    records::{ImportStamp, SessionHistory, Workspace},
};
use syntra_host::proto::{FileStat, HostErrorKind, Reply, Request};
use syntra_providers::history::{capability, Capability, Format, Issue, Parser, LINE_LIMIT};
use syntra_ui::effect::StoredSession;

const MAX_FILES: usize = 8192;
const MAX_LIST_BYTES: usize = 8 << 20;
const PREVIEW_BYTES: usize = 256 << 10;
const CHUNK: u32 = 256 << 10;
const DISCOVERY_CHUNK: u32 = 32 << 10;

enum ReadMode<'a> {
    Full(Option<u64>),
    Preview,
    Discovery(&'a [Workspace]),
}

#[derive(Default)]
struct ScanBudget<'a> {
    total: usize,
    visited: usize,
    directories: usize,
    cache: Option<&'a mut PreviewCache>,
    workspaces: Option<&'a [Workspace]>,
}

impl ScanBudget<'_> {
    fn exhausted(&self) -> bool {
        self.visited >= MAX_FILES || self.total >= MAX_LIST_BYTES || self.directories >= MAX_FILES
    }
}

pub(super) struct Imported {
    pub request: u64,
    pub project: ProjectId,
    pub workspace: Workspace,
    pub archive: kimi::Loaded,
    pub stamp: ImportStamp,
}

struct Parsed {
    parser: Parser,
    complete: bool,
    stat: FileStat,
    digest: [u8; 32],
}

pub(super) struct Roots {
    root: TargetPath,
    project: Option<TargetPath>,
    format: Format,
    launcher: Option<String>,
    profile: u64,
    legacy: Arc<[u64]>,
}

fn normalized(target: &Target, path: &str) -> String {
    if cfg!(windows) && target.is_local() {
        path.replace('\\', "/").to_ascii_lowercase()
    } else {
        path.to_owned()
    }
}

fn profile_id(home: &TargetPath, base: &str) -> u64 {
    let mut hash = Sha256::new();
    hash.update(b"syntra-history-profile-v1\0");
    if let Target::Wsl(wsl) = &home.target {
        hash.update(wsl.registration.as_bytes());
        hash.update([0]);
        hash.update(wsl.user.as_bytes());
        hash.update([0]);
    }
    hash.update(normalized(&home.target, &home.path));
    hash.update([0]);
    hash.update(normalized(&home.target, base));
    let bytes: [u8; 32] = hash.finalize().into();
    u64::from_le_bytes(bytes.first_chunk().copied().unwrap_or_default()) >> 1
}

fn legacy_profile(home: &TargetPath, base: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    home.hash(&mut h);
    base.hash(&mut h);
    h.finish() >> 1
}

fn legacy_profiles(home: &TargetPath, base: &str, canonical: &str, default: &str) -> Arc<[u64]> {
    let mut legacy = vec![legacy_profile(home, canonical)];
    for path in [base, default, canonical] {
        if path_eq(&home.target, path, canonical) {
            legacy.push(legacy_profile(home, path));
            if cfg!(windows) && home.target.is_local() {
                for variant in [path.replace('/', "\\"), path.replace('\\', "/"), normalized(&home.target, path)] {
                    legacy.push(legacy_profile(home, &variant));
                }
            }
        }
    }
    legacy.sort_unstable();
    legacy.dedup();
    legacy.into()
}

fn interrupted(error: &Error) -> bool {
    matches!(error, Error::Cancelled | Error::Closed | Error::TargetMismatch | Error::Service(_)) || matches!(error, Error::Host(e) if matches!(e.kind, HostErrorKind::Cancelled | HostErrorKind::TargetMismatch))
}

fn profile_path(target: &Target, path: &str) -> bool {
    work::valid_path(target, path) && if cfg!(windows) && target.is_local() { std::path::Path::new(path).is_absolute() } else { path.starts_with('/') }
}

fn path_eq(target: &Target, left: &str, right: &str) -> bool {
    if cfg!(windows) && target.is_local() {
        left.replace('\\', "/").eq_ignore_ascii_case(&right.replace('\\', "/"))
    } else {
        left == right
    }
}

fn parse_error(issue: Issue) -> Error {
    match issue {
        Issue::Limit => Error::TooLarge,
        Issue::Invalid => Error::InvalidData,
        Issue::Newer => Error::Service(syntra_providers::history::kimi::newer().into()),
    }
}

fn observe_tail(port: &dyn WorkPort, cancel: &Cancellation, file: &TargetPath, size: u64, from: u64, parser: &mut Parser) -> Result<()> {
    let mut end = size;
    let mut pending = Vec::new();
    while end > from && size - end < LINE_LIMIT as u64 {
        let start = from.max(end.saturating_sub(u64::from(CHUNK)));
        let mut bytes = Vec::with_capacity((end - start) as usize);
        let mut offset = start;
        while offset < end {
            cancel.check()?;
            let limit = (end - offset) as u32;
            let Reply::Bytes { bytes: chunk, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit }, cancel)? else { return Err(Error::InvalidData) };
            if total != size {
                return Err(Error::Busy);
            }
            if chunk.0.is_empty() || chunk.0.len() > limit as usize {
                return Err(Error::InvalidData);
            }
            offset += chunk.0.len() as u64;
            bytes.extend_from_slice(&chunk.0);
        }
        bytes.append(&mut pending);
        let first = if start == from { 0 } else { bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| i + 1) };
        let mut found = false;
        for line in bytes[first..].split(|b| *b == b'\n') {
            cancel.check()?;
            if !line.is_empty() {
                found |= parser.observe_tail(line);
            }
        }
        if found || first > LINE_LIMIT {
            break;
        }
        bytes.truncate(first);
        pending = bytes;
        end = start;
    }
    Ok(())
}

impl Roots {
    pub(super) fn new(home: TargetPath, provider: ProviderKind, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Self> {
        let Capability::Local { format, .. } = capability(provider) else { return Err(Error::Unsupported) };
        if format == Format::OpenCode {
            return Err(Error::Unsupported);
        }
        if format == Format::Antigravity {
            if !profile_path(&home.target, &home.path) {
                return Err(Error::InvalidData);
            }
            let profile = profile_id(&home, "antigravity");
            return Ok(Self { root: home, project: None, format, profile, legacy: Arc::default(), launcher: None });
        }
        let (variable, directory, _) = format.location();
        let configured = |name| std::env::var(name).ok().filter(|s| !s.is_empty());
        let override_dir = home.target.is_local().then(|| (format == Format::Qwen).then(|| configured("QWEN_RUNTIME_DIR")).flatten().or_else(|| configured(variable))).flatten();
        let default = format!("{}/{directory}", home.path.trim_end_matches(['/', '\\']));
        let base = match (format, override_dir) {
            (Format::ZCode, Some(dir)) => format!("{}/{directory}", dir.trim_end_matches(['/', '\\'])),
            (Format::Kimi, None) => Self::kimi_base(&home, port, cancel)?.unwrap_or(default),
            (_, dir) => dir.unwrap_or(default),
        };
        Self::at(home, format, &base, port, cancel)
    }

    fn at(home: TargetPath, format: Format, base: &str, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Self> {
        let default = format!("{}/{}", home.path.trim_end_matches(['/', '\\']), format.location().1);
        let base = base.trim_end_matches(['/', '\\']);
        if !profile_path(&home.target, base) {
            return Err(Error::InvalidData);
        }
        let Reply::Stat(stat) = port.request(&home.target, Request::Stat { path: base.into(), base: None }, cancel)? else { return Err(Error::InvalidData) };
        if !stat.directory || !profile_path(&home.target, &stat.path) {
            return Err(Error::InvalidData);
        }
        let profile = profile_id(&home, &stat.path);
        let legacy = legacy_profiles(&home, base, &stat.path, &default);
        Ok(Self { root: TargetPath { target: home.target, path: stat.path.into() }, project: None, format, profile, legacy, launcher: None })
    }

    pub(super) fn with_launcher(mut self, launcher: Option<String>) -> Self {
        if self.format == Format::Antigravity {
            self.profile = profile_id(&self.root, launcher.as_deref().unwrap_or("antigravity"));
        }
        self.launcher = launcher;
        self
    }

    pub(super) fn browse(home: TargetPath, provider: ProviderKind, launcher: Option<String>, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Listing> {
        match Self::new(home, provider, port, cancel) {
            Ok(roots) => {
                let roots = roots.with_launcher(launcher);
                let mut listing = roots.scan(port, cancel)?;
                if roots.format == Format::Qwen {
                    roots.merge_qwen(port, cancel, &mut listing)?;
                }
                Ok(listing)
            }
            Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => Ok(Listing::default()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn for_project(mut self, root: Option<&TargetPath>) -> Self {
        self.project = root.filter(|p| p.target == self.root.target && work::valid_path(&p.target, &p.path)).cloned();
        self
    }

    fn attachment(&self, port: &dyn WorkPort, cancel: &Cancellation, directory: &str, file: &TargetPath) -> Result<Option<String>> {
        let Some(root) = &self.project else { return Ok(None) };
        let target = &root.target;
        if target != &file.target || !work::valid_path(target, &file.path) || file.path.split(['/', '\\']).any(|part| part == "..") {
            return Ok(None);
        }
        let path = if file.path.starts_with(['/', '\\']) || file.path.contains(':') {
            file.path.to_string()
        } else if path_eq(target, &root.path, directory) {
            format!("{}/{}", root.path.trim_end_matches(['/', '\\']), file.path)
        } else {
            return Ok(None);
        };
        if !work::within(target, &root.path, &path) {
            return Ok(None);
        }
        match port.request(target, Request::Stat { path, base: None }, cancel) {
            Ok(Reply::Stat(stat)) if !stat.directory && stat.size <= work::LIMIT as u64 && work::valid_path(target, &stat.path) && work::within(target, &root.path, &stat.path) => Ok(Some(stat.path)),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            _ => Ok(None),
        }
    }

    fn filter_attachments(&self, port: &dyn WorkPort, cancel: &Cancellation, archive: &mut Archive, references: &mut usize) -> Result<()> {
        archive.warnings += self.filter_records(port, cancel, &archive.preview.source.directory, &mut archive.records, references)?;
        Ok(())
    }

    fn filter_records(&self, port: &dyn WorkPort, cancel: &Cancellation, directory: &str, records: &mut [(i64, Record)], references: &mut usize) -> Result<u32> {
        let mut warnings = 0;
        for (_, record) in records {
            let Record::User { attachments, text, .. } = record else { continue };
            let count = attachments.len();
            for mut a in std::mem::take(attachments) {
                cancel.check()?;
                *references += 1;
                if *references > 128 {
                    continue;
                }
                if let Some(path) = self.attachment(port, cancel, directory, &a.source)? {
                    a.source.path = path.into();
                    attachments.push(a);
                }
            }
            if count > attachments.len() {
                warnings += (count - attachments.len()) as u32;
                let note = syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]");
                *text = if text.is_empty() { note.into() } else { format!("{text}\n{note}").into() };
            }
        }
        Ok(warnings)
    }

    fn file(&self, relative: &str) -> TargetPath {
        TargetPath { target: self.root.target.clone(), path: format!("{}/{relative}", self.root.path).into() }
    }

    fn verify(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, directory: bool) -> Result<FileStat> {
        let file = self.file(relative);
        let Reply::Stat(stat) = port.request(&self.root.target, Request::Stat { path: file.path.to_string(), base: None }, cancel)? else { return Err(Error::InvalidData) };
        if stat.directory != directory || !path_eq(&self.root.target, &stat.path, &file.path) {
            return Err(Error::InvalidData);
        }
        Ok(stat)
    }

    pub(super) fn scan(&self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Listing> {
        let _span = syntra_gfx::diagnostics::span("history.scan");
        self.scan_matching(port, cancel, None, &mut ScanBudget::default())
    }

    fn scan_matching(&self, port: &dyn WorkPort, cancel: &Cancellation, suffix: Option<&str>, budget: &mut ScanBudget<'_>) -> Result<Listing> {
        if matches!(self.format, Format::Antigravity | Format::ZCode) {
            let listing = match budget.cache.as_deref_mut() {
                Some(cache) => cache.recent_listing(self, port, cancel)?,
                None if self.format == Format::Antigravity => return self.antigravity_listing(port, cancel, budget),
                None => self.zcode_listing(port, cancel, None)?,
            };
            budget.visited += listing.rows.len();
            budget.total += listing.rows.iter().map(|row| discovery::weight(row)).sum::<usize>();
            return Ok(listing);
        }
        let mut paths: Vec<String> = self.format.location().2.iter().map(|s| s.to_string()).collect();
        let mut listing = Listing::default();
        'scan: while let Some(path) = paths.pop() {
            cancel.check()?;
            budget.directories += 1;
            if budget.directories > MAX_FILES {
                listing.truncated = true;
                break;
            }
            match self.verify(port, cancel, &path, true) {
                Ok(_) => {}
                Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => continue,
                Err(error) if interrupted(&error) => return Err(error),
                Err(_) => {
                    listing.unreadable += 1;
                    listing.unavailable += 1;
                    continue;
                }
            }
            let mut after = None;
            loop {
                let request = Request::List { path: self.file(&path).path.to_string(), after: after.clone(), limit: 256 };
                let (entries, truncated) = match port.request(&self.root.target, request, cancel) {
                    Ok(Reply::Entries { entries, truncated }) => (entries, truncated),
                    Ok(_) => return Err(Error::InvalidData),
                    Err(error @ Error::Host(_)) if !interrupted(&error) => {
                        listing.unreadable += 1;
                        continue 'scan;
                    }
                    Err(error) => return Err(error),
                };
                if truncated && entries.last().is_none_or(|entry| Some(&entry.name) <= after.as_ref()) {
                    return Err(Error::InvalidData);
                }
                after = entries.last().map(|e| e.name.clone());
                for entry in entries {
                    cancel.check()?;
                    let folder = format!("{path}/{}", entry.name);
                    if !self.format.discover(&folder, entry.directory) {
                        continue;
                    }
                    let journal = if entry.directory { self.format.journal(&folder) } else { None };
                    let fixed = journal.is_some();
                    let relative = journal.unwrap_or(folder);
                    if entry.directory && !fixed {
                        if paths.len() < MAX_FILES {
                            paths.push(relative);
                        } else {
                            listing.truncated = true;
                        }
                        continue;
                    }
                    budget.visited += 1;
                    if budget.visited > MAX_FILES || budget.total >= MAX_LIST_BYTES {
                        listing.truncated = true;
                        break 'scan;
                    }
                    if suffix.is_some_and(|s| !relative.ends_with(s)) {
                        continue;
                    }
                    match self.preview(port, cancel, &relative, budget.cache.as_deref_mut(), budget.workspaces) {
                        Ok(row) if self.format == Format::Kimi && row.count == Some(0) => listing.unreadable += u32::from(row.damaged),
                        Ok(row) => {
                            budget.total += discovery::weight(&row);
                            listing.rows.push(row);
                        }
                        Err(error) if interrupted(&error) => return Err(error),
                        Err(Error::Host(e)) if fixed && e.kind == HostErrorKind::NotFound => {}
                        Err(error) if suffix.is_some() => return Err(error),
                        Err(error) => {
                            listing.unreadable += 1;
                            match error {
                                Error::TooLarge => listing.oversized += 1,
                                Error::InvalidData => {}
                                _ => listing.unavailable += 1,
                            }
                        }
                    }
                }
                if !truncated {
                    break;
                }
            }
        }
        if self.format == Format::Codex {
            lineage::group(&mut listing);
        }
        listing.rows.sort_by_key(|row| std::cmp::Reverse(row.last_activity_ms));
        Ok(listing)
    }

    fn parse(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, prefix: Option<u64>) -> Result<Parsed> {
        if !self.format.discover(relative, false) {
            return Err(Error::InvalidData);
        }
        let stat = self.verify(port, cancel, relative, false)?;
        self.parse_file(port, cancel, relative, stat, ReadMode::Full(prefix))
    }

    fn parse_file(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, stat: FileStat, mode: ReadMode<'_>) -> Result<Parsed> {
        let size = stat.size;
        let preview = !matches!(mode, ReadMode::Full(_));
        let mut projects = match mode {
            ReadMode::Discovery(workspaces) => Some(workspaces),
            _ => None,
        };
        let limit = if projects.is_some() { DISCOVERY_CHUNK } else { CHUNK };
        let mut digest = Sha256::new();
        let file = self.file(relative);
        let mut parser = self.format.preview(file.clone(), self.profile, size);
        self.kimi_describe(port, cancel, relative, &mut parser)?;
        let elsewhere = |workspaces: &[Workspace], cwd: &str| !workspaces.iter().any(|w| w.root.target == file.target && path_eq(&file.target, &w.root.path, cwd));
        if let (Some(workspaces), Some(cwd)) = (projects.filter(|_| self.format == Format::Kimi), parser.preview_directory()) {
            if elsewhere(workspaces, cwd) {
                return Ok(Parsed { parser, complete: false, stat, digest: [0; 32] });
            }
        }
        let mut offset = 0;
        let mut line = Vec::new();
        let mut oversized = false;
        while offset < size {
            cancel.check()?;
            let Reply::Bytes { bytes, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit }, cancel)? else { return Err(Error::InvalidData) };
            if total != size {
                return Err(Error::Busy);
            }
            if bytes.0.is_empty() || bytes.0.len() > limit as usize || offset + bytes.0.len() as u64 > size {
                return Err(Error::InvalidData);
            }
            if let ReadMode::Full(prefix) = mode {
                let n = prefix.unwrap_or(size).saturating_sub(offset).min(bytes.0.len() as u64);
                digest.update(&bytes.0[..n as usize]);
            }
            offset += bytes.0.len() as u64;
            for part in bytes.0.split_inclusive(|c| *c == b'\n') {
                cancel.check()?;
                if line.len() + part.len() > LINE_LIMIT || oversized {
                    if self.format != Format::Kimi {
                        return Err(Error::TooLarge);
                    }
                    oversized = !part.ends_with(b"\n");
                    line = Vec::new();
                    if !oversized {
                        parser.skip_line();
                    }
                    continue;
                }
                line.extend_from_slice(part);
                if line.ends_with(b"\n") {
                    match parser.line(&line) {
                        Err(Issue::Newer) if preview => return Ok(Parsed { parser, complete: false, stat, digest: [0; 32] }),
                        read => read.map_err(parse_error)?,
                    }
                    line.clear();
                    if let (Some(workspaces), Some(cwd)) = (projects, parser.preview_directory()) {
                        if elsewhere(workspaces, cwd) {
                            return Ok(Parsed { parser, complete: false, stat, digest: [0; 32] });
                        }
                        projects = None;
                    }
                }
            }
            if preview && offset >= PREVIEW_BYTES as u64 && offset < size && (self.format != Format::Codex || parser.has_title() || offset >= 2 << 20) {
                observe_tail(port, cancel, &file, size, offset - line.len() as u64, &mut parser)?;
                return Ok(Parsed { parser, complete: false, stat, digest: [0; 32] });
            }
        }
        if oversized {
            parser.skip_line();
        }
        if !line.is_empty() {
            parser.line(&line).map_err(parse_error)?;
        }
        if !preview && self.verify(port, cancel, relative, false)? != stat {
            return Err(Error::Busy);
        }
        Ok(Parsed { parser, complete: true, stat, digest: digest.finalize().into() })
    }

    pub(super) fn load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(kimi::Loaded, ImportStamp)> {
        let _span = syntra_gfx::diagnostics::span("history.load");
        if self.format == Format::Kimi {
            return self.kimi_load(port, cancel, row);
        }
        self.load_other(port, cancel, row).map(|(archive, stamp)| (archive.into(), stamp))
    }

    fn load_other(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        if self.format == Format::Antigravity {
            return self.antigravity_load(port, cancel, row);
        }
        if self.format == Format::ZCode {
            return self.zcode_load(port, cancel, row);
        }
        if self.format == Format::Qwen && self.relative(&row.file)?.starts_with("@qwen/") {
            return self.qwen_load(port, cancel, row);
        }
        self.load_group(port, cancel, row)
    }
}

impl Engine {
    pub(super) fn local_record(&self, record: &mut Record) {
        match record {
            Record::User { text, .. } if text.contains('\u{1e}') => *text = self.local(text).into(),
            Record::Assistant { text, .. } if text.contains('\u{1e}') => *text = self.local(text),
            Record::Tool { operation, .. } if operation.input.as_ref().is_some_and(|s| s.contains('\u{1e}')) => operation.input = operation.input.take().map(|s| self.local(&s).into()),
            Record::Result { result, .. } if result.output.as_ref().is_some_and(|s| s.contains('\u{1e}')) => result.output = result.output.take().map(|s| self.local(&s).into()),
            _ => {}
        }
    }

    pub(super) fn import_archive(&mut self, imported: Imported) {
        let Imported { request, project, workspace, mut stamp, archive } = imported;
        let id = SessionId::fresh();
        let mut state = SessionState::new(id, Resume::default());
        let (Archive { preview, records, warnings, agents }, mut replay) = kimi::Replay::split(archive, id, &mut state, !stamp.recovered);
        let target = &preview.file.target;
        let provider = preview.provider;
        if !self.settings.enabled(provider) || &workspace.root.target != target || !self.hosts.get(target).is_some_and(|h| h.ready) {
            self.emit(Update::ImportFailed { request, message: Error::TargetMismatch.to_string() });
            return;
        }
        let same_archive = |meta: &SessionMeta| &meta.root.target == target && meta.provider == provider && meta.history.source.as_ref().is_some_and(|s| s.session == preview.source.session && preview.profiles().any(|id| id == s.profile));
        let same_source = |meta: &SessionMeta| {
            same_archive(meta) && (!stamp.recovered || meta.history.import_stamp.as_ref().is_some_and(|s| s.recovered))
                || &meta.root.target == target && meta.provider == provider && (meta.external_id.as_ref() == Some(&preview.source.session) || meta.history.previous.iter().any(|(key, _)| key == &preview.source.session))
        };
        let mut known = self.saved.values().map(|(m, _)| m).chain(self.sessions.values().map(|s| &s.meta));
        if stamp.recovered && !known.clone().any(same_archive) || known.any(same_source) {
            self.emit(Update::Imported { request, session: None, warnings: 0 });
            return;
        }
        if self.storage.pending_imports().any(same_archive) {
            self.emit(Update::ImportFailed {
                request, message: syntra_core::phrase!("This conversation is still being saved. Wait for it to finish before retrying.", "Этот чат ещё сохраняется. Дождитесь окончания записи и повторите попытку.").into()
            });
            return;
        }
        if (project.0 == 0) != workspace.root.path.is_empty() || workspace.id.0 == 0 {
            self.emit(Update::ImportFailed { request, message: Error::TargetMismatch.to_string() });
            return;
        }
        if provider == ProviderKind::Antigravity || provider.is_opencode() {
            let launcher = self.settings.provider_path(provider, target).unwrap_or(if provider.is_opencode() { "opencode" } else { "antigravity" });
            let valid = self.facts.get(target).is_some_and(|facts| {
                let home = TargetPath { target: target.clone(), path: facts.home.as_str().into() };
                profile_id(&home, launcher) == preview.source.profile
            });
            if !valid || self.auth.values().any(|op| op.scope.provider == provider && &op.scope.target == target) {
                self.emit(Update::ImportFailed { request, message: Error::TargetMismatch.to_string() });
                return;
            }
        } else {
            stamp.account = self.history_account(&QuotaScope { login: None, provider, target: target.clone() });
        }
        let title = if stamp.recovered { format!("{} · {}", self.local(syntra_core::phrase!("Recovered copy", "Восстановленная копия")), preview.title) } else { preview.title };
        let root_id = preview.source.session.clone();
        let mut meta = SessionMeta {
            id,
            project,
            workspace: workspace.id,
            root: workspace.root,
            facts: self.facts.get(target).cloned().map(Arc::new),
            history: Arc::new(SessionHistory {
                opencode_parent: if provider.is_opencode() { preview.lineage.parent.clone() } else { None },
                qwen_parent: if provider == ProviderKind::Qwen { preview.lineage.parent.or(preview.lineage.forked_from) } else { None },
                source: Some(preview.source),
                import_stamp: Some(stamp),
                ..Default::default()
            }),
            provider,
            external_id: None,
            title,
            titled_by_user: true,
            settings: syntra_core::command::ProviderSettings { model: preview.model, permissions: syntra_core::command::PermissionMode::Ask, ..Default::default() },
            pinned: false,
            archived: false,
            created_ms: preview.at_ms,
            active_ms: preview.last_activity_ms,
        };
        let mut batches = vec![];
        let agent_id = |id: &NativeId| NativeId::from(format!("archive/agent/{}", id.as_str()));
        let mut children = HashMap::<Option<NativeId>, Vec<Worker>>::new();
        for agent in &agents {
            let p = &agent.preview;
            let mut worker = Worker {
                id: agent_id(&p.source.session),
                run: 1,
                kind: WorkerKind::Agent,
                status: p.lineage.outcome.unwrap_or(WorkerStatus::Idle),
                parent: p.lineage.parent.as_ref().filter(|id| **id != root_id).map(agent_id),
                title: p.source.agent.clone().unwrap_or_else(|| p.title.clone()),
                role: None,
                started_ms: (p.at_ms > 0).then_some(p.at_ms),
                ended_ms: agent.records.iter().map(|(at, _)| *at).filter(|at| *at > 0).max(),
                summary: None,
                operation: None,
                output_path: None,
                can_stop: false,
                can_message: false,
            };
            replay.worker(&p.source.session, &mut worker);
            children.entry(worker.parent.clone()).or_default().push(worker);
        }
        let streams = std::iter::once((Scope::Foreground, records)).chain(agents.into_iter().map(|a| (Scope::Worker(agent_id(&a.preview.source.session)), a.records)));
        let mut count = 0usize;
        for (scope, records) in streams {
            let owner = match &scope {
                Scope::Foreground => None,
                Scope::Worker(id) => Some(id.clone()),
            };
            let mut workers = children.remove(&owner).unwrap_or_default();
            workers.sort_by_key(|w| std::cmp::Reverse(w.started_ms.unwrap_or(i64::MAX)));
            let (foreground, end) = (owner.is_none(), records.len());
            for (index, (at, mut record)) in records.into_iter().enumerate() {
                if foreground {
                    replay.until(index, &mut state, |text| self.local(text));
                }
                if !matches!(record, Record::User { .. }) {
                    while workers.last().and_then(|w| w.started_ms).is_some_and(|start| start <= at) {
                        if let Some(worker) = workers.pop() {
                            state.import_agent(worker);
                        }
                    }
                }
                meta.active_ms = meta.active_ms.max(at);
                self.local_record(&mut record);
                state.import_record_in(scope.clone(), at, record);
                count += 1;
                if count.is_multiple_of(256) {
                    batches.extend(state.take_batch());
                }
            }
            if foreground {
                replay.until(end, &mut state, |text| self.local(text));
            }
            for worker in workers.into_iter().rev() {
                state.import_agent(worker);
            }
        }
        state.finish_import();
        let note = if provider == ProviderKind::Kimi {
            kimi::NOTE
        } else {
            syntra_core::phrase!("Local copy · New messages start a clean thread. Earlier messages are not shared.", "Локальная копия · Новая ветка начнётся без предыдущих сообщений.")
        };
        state.note(meta.active_ms, note);
        batches.extend(state.take_batch());
        kimi::stored(&mut batches);
        let session = Box::new(StoredSession { meta, revision: state.revision(), blocks: state.transcript().len() as u32, workers: state.workers().clone(), draft: Default::default(), view: Default::default() });
        self.write(Write::Import { request, session, batches, warnings });
    }
}
