use super::*;
use sha2::{Digest, Sha256};
mod comparison;
pub(super) use comparison::Check;
use std::hash::{Hash, Hasher};
use syntra_core::{
    history::{Archive, Listing, Preview, Record},
    records::{ImportStamp, SessionHistory, Workspace},
};
use syntra_host::proto::{FileStat, HostErrorKind, Reply, Request};
use syntra_providers::history::{capability, Capability, Format, Issue, Parser, LINE_LIMIT};
use syntra_ui::effect::StoredSession;

const MAX_FILES: usize = 8192;
const PREVIEW_BYTES: usize = 256 << 10;
const CHUNK: u32 = 256 << 10;

pub(super) struct Imported {
    pub request: u64,
    pub project: ProjectId,
    pub workspace: Workspace,
    pub archive: Archive,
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
    format: Format,
    profile: u64,
}

fn path_eq(target: &Target, left: &str, right: &str) -> bool {
    if cfg!(windows) && target.is_local() {
        left.replace('\\', "/").eq_ignore_ascii_case(&right.replace('\\', "/"))
    } else {
        left == right
    }
}

fn local_reference(path: &str) -> bool {
    !path.replace('\\', "/").starts_with("//") && !path.split(['\\', '/']).any(|s| s == "..") && !path.chars().any(char::is_control)
}

fn parse_error(issue: Issue) -> Error {
    match issue {
        Issue::Limit => Error::TooLarge,
        Issue::Invalid => Error::InvalidData,
    }
}

impl Roots {
    pub(super) fn new(home: TargetPath, provider: ProviderKind) -> Result<Self> {
        let Capability::Local { format, .. } = capability(provider) else { return Err(Error::Unsupported) };
        let (variable, directory, _) = format.location();
        let base = home.target.is_local().then(|| std::env::var(variable).ok()).flatten().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{}/{directory}", home.path.trim_end_matches(['/', '\\'])));
        let base = base.trim_end_matches(['/', '\\']);
        if base.starts_with("//") || base.starts_with("\\\\") || base.chars().any(char::is_control) || !(base.starts_with('/') || cfg!(windows) && home.target.is_local() && std::path::Path::new(base).is_absolute()) {
            return Err(Error::InvalidData);
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        home.hash(&mut h);
        base.hash(&mut h);
        Ok(Self { root: TargetPath { target: home.target, path: base.into() }, format, profile: h.finish() >> 1 })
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
        self.scan_matching(port, cancel, None)
    }

    fn scan_matching(&self, port: &dyn WorkPort, cancel: &Cancellation, suffix: Option<&str>) -> Result<Listing> {
        let mut paths: Vec<String> = self.format.location().2.iter().map(|s| s.to_string()).collect();
        let mut listing = Listing::default();
        let mut total = 0;
        let mut visited = 0;
        let mut directories = 0;
        'scan: while let Some(path) = paths.pop() {
            cancel.check()?;
            directories += 1;
            if directories > MAX_FILES {
                listing.truncated = true;
                break;
            }
            match self.verify(port, cancel, &path, true) {
                Ok(_) => {}
                Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => continue,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => {
                    listing.unreadable += 1;
                    continue;
                }
            }
            let mut after = None;
            loop {
                let request = Request::List { path: self.file(&path).path.to_string(), after: after.clone(), limit: 256 };
                let Reply::Entries { entries, truncated } = port.request(&self.root.target, request, cancel)? else { return Err(Error::InvalidData) };
                if truncated && entries.last().is_none_or(|entry| Some(&entry.name) <= after.as_ref()) {
                    return Err(Error::InvalidData);
                }
                after = entries.last().map(|e| e.name.clone());
                for entry in entries {
                    cancel.check()?;
                    let relative = format!("{path}/{}", entry.name);
                    if !self.format.discover(&relative, entry.directory) {
                        continue;
                    }
                    if entry.directory {
                        if paths.len() < MAX_FILES {
                            paths.push(relative);
                        } else {
                            listing.truncated = true;
                        }
                        continue;
                    }
                    visited += 1;
                    if visited > MAX_FILES || total >= 8 << 20 {
                        listing.truncated = true;
                        break 'scan;
                    }
                    if suffix.is_some_and(|s| !relative.ends_with(s)) {
                        continue;
                    }
                    match self.parse(port, cancel, &relative, true, None).and_then(|file| file.parser.finish_preview(file.complete).map_err(parse_error)) {
                        Ok(row) => {
                            total += row.title.len() + row.file.path.len() + row.source.directory.len() + 512;
                            listing.rows.push(Arc::new(row));
                        }
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        Err(error) if suffix.is_some() => return Err(error),
                        Err(_) => listing.unreadable += 1,
                    }
                }
                if !truncated {
                    break;
                }
            }
        }
        listing.rows.sort_by_key(|row| std::cmp::Reverse(row.at_ms));
        Ok(listing)
    }

    fn parse(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, preview: bool, prefix: Option<u64>) -> Result<Parsed> {
        if !self.format.discover(relative, false) {
            return Err(Error::InvalidData);
        }
        let stat = self.verify(port, cancel, relative, false)?;
        let size = stat.size;
        let mut digest = Sha256::new();
        let file = self.file(relative);
        let mut parser = self.format.preview(file.clone(), self.profile, size);
        let mut offset = 0;
        let mut line = Vec::new();
        while offset < size {
            cancel.check()?;
            let Reply::Bytes { bytes, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit: CHUNK }, cancel)? else { return Err(Error::InvalidData) };
            if total != size {
                return Err(Error::Busy);
            }
            if bytes.0.is_empty() || bytes.0.len() > CHUNK as usize || offset + bytes.0.len() as u64 > size {
                return Err(Error::InvalidData);
            }
            if !preview {
                let n = prefix.unwrap_or(size).saturating_sub(offset).min(bytes.0.len() as u64);
                digest.update(&bytes.0[..n as usize]);
            }
            offset += bytes.0.len() as u64;
            for part in bytes.0.split_inclusive(|c| *c == b'\n') {
                cancel.check()?;
                if line.len() + part.len() > LINE_LIMIT {
                    return Err(Error::TooLarge);
                }
                line.extend_from_slice(part);
                if line.ends_with(b"\n") {
                    parser.line(&line).map_err(parse_error)?;
                    line.clear();
                }
            }
            if preview && offset >= PREVIEW_BYTES as u64 && offset < size {
                return Ok(Parsed { parser, complete: false, stat, digest: [0; 32] });
            }
        }
        if !line.is_empty() {
            parser.line(&line).map_err(parse_error)?;
        }
        if !preview && self.verify(port, cancel, relative, false)? != stat {
            return Err(Error::Busy);
        }
        Ok(Parsed { parser, complete: true, stat, digest: digest.finalize().into() })
    }

    pub(super) fn load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        let relative = row.file.path.strip_prefix(self.root.path.as_ref()).and_then(|s| s.strip_prefix('/')).ok_or(Error::InvalidData)?;
        if row.source.profile != self.profile || self.root.target != row.file.target {
            return Err(Error::TargetMismatch);
        }
        let Parsed { parser, stat, digest, .. } = self.parse(port, cancel, relative, false, None)?;
        let mut archive = parser.import().map_err(parse_error)?;
        if archive.preview.source.session != row.source.session || archive.preview.size != row.size {
            return Err(Error::InvalidData);
        }
        let mut references = 0;
        for (_, record) in &archive.records {
            let Record::User { attachments, .. } = record else { continue };
            for a in attachments {
                cancel.check()?;
                references += 1;
                if references > 128
                    || !local_reference(&a.source.path)
                    || !local_reference(&row.source.directory)
                    || !matches!(port.request(&a.source.target, Request::Stat { path: a.source.path.to_string(), base: Some(row.source.directory.clone()) }, cancel),Ok(Reply::Stat(s)) if !s.directory)
                {
                    archive.warnings += 1;
                }
            }
        }
        let stamp = ImportStamp { relative: relative.into(), size: stat.size, modified_ms: stat.modified_ms, digest, records: archive.records.len(), account: None };
        Ok((archive, stamp))
    }
}

impl Engine {
    pub(super) fn import_archive(&mut self, imported: Imported) {
        let Imported { request, project, workspace, mut stamp, archive: Archive { preview, records, warnings } } = imported;
        let target = &preview.file.target;
        let provider = preview.provider;
        if !self.settings.enabled(provider) || &workspace.root.target != target || !self.hosts.get(target).is_some_and(|h| h.ready) {
            self.emit(Update::ImportFailed { request, message: Error::TargetMismatch.to_string() });
            return;
        }
        let duplicate = self.saved.values().map(|(m, _)| m).chain(self.sessions.values().map(|s| &s.meta)).any(|meta| {
            &meta.root.target == target
                && meta.provider == provider
                && (meta.history.source.as_ref().is_some_and(|s| s.session == preview.source.session && s.profile == preview.source.profile)
                    || meta.external_id.as_ref() == Some(&preview.source.session)
                    || meta.history.previous.iter().any(|(key, _)| key == &preview.source.session))
        });
        if duplicate {
            self.emit(Update::Imported { request, session: None, warnings: 0 });
            return;
        }
        stamp.account = self.history_account(&QuotaScope { login: None, provider, target: target.clone() });
        let id = SessionId::fresh();
        let mut meta = SessionMeta {
            id,
            project,
            workspace: workspace.id,
            root: workspace.root,
            facts: self.facts.get(target).cloned().map(Arc::new),
            history: Arc::new(SessionHistory { source: Some(preview.source), import_stamp: Some(stamp), ..Default::default() }),
            provider,
            external_id: None,
            title: preview.title,
            titled_by_user: true,
            settings: syntra_core::command::ProviderSettings { model: preview.model, ..Default::default() },
            pinned: false,
            archived: false,
            created_ms: preview.at_ms,
            active_ms: preview.at_ms,
        };
        let mut state = SessionState::new(id, Resume::default());
        let mut batches = vec![];
        for (index, (at, record)) in records.into_iter().enumerate() {
            meta.active_ms = meta.active_ms.max(at);
            state.import_record(at, record);
            if index % 256 == 255 {
                batches.extend(state.take_batch());
            }
        }
        state.finish_import();
        state.note(meta.active_ms, syntra_core::phrase!("Local copy · New messages start a clean thread. Earlier messages are not shared.", "Локальная копия · Новая ветка начнётся без предыдущих сообщений."));
        batches.extend(state.take_batch());
        let session = Box::new(StoredSession { meta, revision: state.revision(), blocks: state.transcript().len() as u32, workers: Default::default(), draft: Default::default(), view: Default::default() });
        self.write(Write::Import { request, session, batches, warnings });
    }
}
