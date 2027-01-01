use super::*;
use syntra_core::history::{ComparedMessage, Comparison, ComparisonIssue as Problem, ComparisonResult, Difference};
use syntra_core::quota::QuotaProfile;
use syntra_core::records::HistorySource;

const MESSAGE_BYTES: usize = 24 << 10;
const MESSAGE_COUNT: usize = 64;

#[derive(PartialEq)]
pub(crate) struct Check {
    request: u64,
    session: SessionId,
    profile: QuotaProfile,
    generation: ConnectionId,
    home: TargetPath,
    project: Option<TargetPath>,
    provider: ProviderKind,
    history: Arc<SessionHistory>,
    launcher: Option<String>,
}

pub(super) fn read_problem(error: Error) -> Problem {
    match error {
        Error::Host(e) => match e.kind {
            HostErrorKind::NotFound => Problem::Missing,
            HostErrorKind::PermissionDenied => Problem::Denied,
            HostErrorKind::TargetMismatch => Problem::ProfileChanged,
            HostErrorKind::TooLarge => Problem::TooLarge,
            _ => Problem::Unreadable,
        },
        Error::TooLarge => Problem::TooLarge,
        Error::Busy => Problem::ChangedWhileReading,
        Error::TargetMismatch => Problem::ProfileChanged,
        Error::Closed => Problem::Offline,
        _ => Problem::Unreadable,
    }
}

impl Engine {
    pub(crate) fn history_account(&self, scope: &QuotaScope) -> Option<u64> {
        let account = self.quota.entry(scope)?.account.as_deref().filter(|s| !s.is_empty())?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        account.hash(&mut h);
        Some(h.finish())
    }

    pub(crate) fn history_check(&self, request: u64, session: SessionId, profile: QuotaProfile) -> std::result::Result<Box<Check>, Problem> {
        let meta = self.sessions.get(&session).map(|s| &s.meta).or_else(|| self.saved.get(&session).map(|s| &s.0)).ok_or(Problem::IdentityChanged)?;
        if self.storage.deleting(session) || meta.history.source.is_none() {
            return Err(Problem::IdentityChanged);
        }
        let provider = meta.provider;
        if !self.settings.enabled(provider) {
            return Err(Problem::Disabled);
        }
        let target = &meta.root.target;
        let host = self.hosts.get(target).filter(|h| h.ready && (target.is_local() || self.targets.contains(target))).ok_or(Problem::Offline)?;
        let facts = self.facts.get(target).ok_or(Problem::Offline)?;
        target.accepts(meta.facts.as_deref(), facts).map_err(|_| Problem::ProfileChanged)?;
        let scope = QuotaScope { login: None, provider, target: target.clone() };
        if self.quota.entry(&scope).is_some_and(|q| q.availability == QuotaAvailability::SignedOut) || self.processes.values().any(|p| p.scope == scope && p.signed_out) {
            return Err(Problem::SignedOut);
        }
        if self.quota.profile(&scope) != profile || meta.history.issue == Some(DisconnectReason::AccountMismatch) {
            return Err(Problem::AccountChanged);
        }
        if let Some(known) = meta.history.import_stamp.as_ref().and_then(|s| s.account).filter(|_| provider != ProviderKind::Antigravity) {
            if self.history_account(&scope).ok_or(Problem::UnverifiedAccount)? != known {
                return Err(Problem::AccountChanged);
            }
        }
        let home = TargetPath { target: target.clone(), path: facts.home.as_str().into() };
        let project = (!meta.projectless()).then(|| meta.root.clone());
        let launcher = self.settings.provider_path(provider, target).map(str::to_owned);
        Ok(Box::new(Check { request, session, profile, generation: host.generation, home, project, provider, history: meta.history.clone(), launcher }))
    }

    pub(crate) fn finish_comparison(&mut self, check: Check, result: ComparisonResult) {
        let request = check.request;
        let result = match self.history_check(request, check.session, check.profile) {
            Err(issue) => Err(issue),
            Ok(current) if *current != check => Err(Problem::ProfileChanged),
            Ok(_) => result,
        };
        self.emit(Update::Compared { request, result });
    }
}

impl Check {
    pub(crate) fn compare(&self, port: &dyn WorkPort, cancel: &Cancellation) -> ComparisonResult {
        let roots = Roots::new(self.home.clone(), self.provider, port, cancel).map_err(read_problem)?.with_launcher(self.launcher.clone()).for_project(self.project.as_ref());
        let source = self.history.source.as_ref().ok_or(Problem::IdentityChanged)?;
        roots.compare(port, cancel, self.session, source, self.history.import_stamp.as_ref())
    }
}

fn legacy_messages(port: &dyn WorkPort, cancel: &Cancellation, session: SessionId, archive: &Archive) -> (Difference, usize) {
    use syntra_core::transcript::Body;
    let mut messages = archive.records.iter().enumerate().filter_map(|(i, (_, record))| match record {
        Record::User { key, text, .. } => Some((i, true, key, text.as_ref())),
        Record::Assistant { key, text } => Some((i, false, key, text.as_str())),
        _ => None,
    });
    let unknown = (Difference::Unverified, 0);
    let mut next = 0;
    let mut matched = false;
    while next as usize <= archive.records.len() {
        let Ok(page) = port.page(session, &Scope::Foreground, next..next + 64, cancel) else { return unknown };
        if page.is_empty() {
            return unknown;
        }
        for block in page {
            if block.id.0 != next {
                return unknown;
            }
            next += 1;
            let local = match &block.body {
                Body::User { key, text, .. } => (true, key, text.as_ref()),
                Body::Assistant { key, text, .. } => (false, key, text.as_str()),
                Body::Work(_) => continue,
                Body::Notice { .. } if matched => return (Difference::MessagesOnly, messages.next().map_or(archive.records.len(), |m| m.0)),
                _ => return unknown,
            };
            let Some((_, user, key, text)) = messages.next() else { return (Difference::Diverged, 0) };
            if user != local.0 || key != local.1 || text != local.2 && ![false, true].iter().any(|&ru| syntra_core::phrase::pick(text, ru) == local.2) {
                return (Difference::Diverged, 0);
            }
            matched = true;
        }
    }
    unknown
}

impl Roots {
    fn locate(&self, port: &dyn WorkPort, cancel: &Cancellation, source: &HistorySource) -> std::result::Result<String, Problem> {
        let suffix = self.format.suffix(source.session.as_str());
        let listing = self.scan_matching(port, cancel, Some(&suffix), &mut ScanBudget::default()).map_err(read_problem)?;
        let mut matches = listing.rows.iter().filter(|row| row.source.session == source.session);
        let Some(row) = matches.next() else {
            return Err(if listing.truncated || listing.unreadable > 0 { Problem::Incomplete } else { Problem::Missing });
        };
        if matches.next().is_some() {
            return Err(Problem::IdentityChanged);
        }
        row.file.path.strip_prefix(self.root.path.as_ref()).and_then(|s| s.strip_prefix('/')).map(str::to_owned).ok_or(Problem::ProfileChanged)
    }

    pub(crate) fn compare(&self, port: &dyn WorkPort, cancel: &Cancellation, session: SessionId, source: &HistorySource, stamp: Option<&ImportStamp>) -> ComparisonResult {
        if self.profile != source.profile && !self.legacy.contains(&source.profile) {
            return Err(Problem::ProfileChanged);
        }
        if matches!(self.format, Format::ZCode | Format::Antigravity) || self.format == Format::Qwen && stamp.is_some_and(|s| s.relative.starts_with("@qwen/")) {
            let listing = match self.format {
                Format::ZCode => self.zcode_listing(port, cancel, Some(source.session.as_str())),
                Format::Qwen => self.qwen_listing(port, cancel, Some(&source.directory)).map(|(listing, _)| listing),
                _ => self.antigravity_pages(port, cancel, &mut ScanBudget::default(), Some(source.session.as_str())),
            }
            .map_err(read_problem)?;
            let missing = if self.format == Format::Antigravity && (listing.truncated || listing.unreadable > 0) { Problem::Incomplete } else { Problem::Missing };
            let row = listing.rows.iter().find(|r| r.source.session == source.session).ok_or(missing)?;
            if row.source.directory != source.directory {
                return Err(Problem::IdentityChanged);
            }
            let (archive, current) = if self.format == Format::Antigravity {
                let (exe, account) = self.antigravity_identity(port, cancel, None).map_err(read_problem)?;
                if let Some(known) = stamp.and_then(|s| s.account) {
                    if account.ok_or(Problem::UnverifiedAccount)? != known {
                        return Err(Problem::AccountChanged);
                    }
                }
                self.antigravity_replay(port, cancel, row, exe, account).map_err(read_problem)?
            } else {
                self.load_other(port, cancel, row).map_err(read_problem)?
            };
            return comparison(port, cancel, session, stamp, (archive, current.size, current.modified_ms, current.digest));
        }
        let relative = match stamp {
            Some(info) => info.relative.clone(),
            None => self.locate(port, cancel, source)?,
        };
        if !relative.ends_with(&self.format.suffix(source.session.as_str())) || !self.format.discover(&relative, false) {
            return Err(Problem::IdentityChanged);
        }
        let (directory, _) = relative.rsplit_once('/').ok_or(Problem::IdentityChanged)?;
        self.verify(port, cancel, directory, true).map_err(read_problem)?;
        if self.format == Format::Kimi {
            let (archive, stat, difference, first) = self.kimi_compared(port, cancel, &relative, source, stamp)?;
            return Ok(compared(stamp, &archive, (stat.size, stat.modified_ms), difference, first));
        }
        let (archive, size, modified_ms, digest) = if stamp.is_some_and(|s| s.grouped) {
            let listing = self.scan(port, cancel).map_err(read_problem)?;
            if listing.truncated {
                return Err(Problem::Incomplete);
            }
            let row = listing.rows.iter().find(|r| r.source.session == source.session).ok_or(Problem::Missing)?;
            let (archive, current) = self.load_other(port, cancel, row).map_err(read_problem)?;
            if archive.preview.source.directory != source.directory {
                return Err(Problem::IdentityChanged);
            }
            (archive, current.size, current.modified_ms, current.digest)
        } else {
            let Parsed { parser, stat, digest, .. } = self.parse(port, cancel, &relative, stamp.map(|s| s.size)).map_err(read_problem)?;
            if !parser.matches_source(&HistorySource { profile: self.profile, ..source.clone() }) {
                return Err(Problem::IdentityChanged);
            }
            let mut archive = parser.import().map_err(|e| read_problem(parse_error(e)))?;
            self.filter_attachments(port, cancel, &mut archive, &mut 0).map_err(read_problem)?;
            (archive, stat.size, stat.modified_ms, digest)
        };
        comparison(port, cancel, session, stamp, (archive, size, modified_ms, digest))
    }
}

fn comparison(port: &dyn WorkPort, cancel: &Cancellation, session: SessionId, stamp: Option<&ImportStamp>, (archive, size, modified_ms, digest): (Archive, u64, i64, [u8; 32])) -> ComparisonResult {
    let (difference, first) = match stamp {
        None => legacy_messages(port, cancel, session, &archive),
        Some(s) if archive.preview.provider == ProviderKind::Antigravity || archive.preview.provider == ProviderKind::Qwen && s.relative.starts_with("@qwen/") => match archive.records.get(..s.records) {
            Some(prefix) if Some(antigravity::record_digest(prefix).map_err(read_problem)?) == s.record_digest => {
                if s.records == archive.records.len() {
                    (Difference::Identical, s.records)
                } else {
                    (Difference::Appended, s.records)
                }
            }
            _ => (Difference::Diverged, 0),
        },
        Some(s) if s.size > size || s.digest != digest => (Difference::Diverged, 0),
        Some(s) if s.size == size => (Difference::Identical, archive.records.len()),
        Some(s) if s.record_digest.is_none() && matches!(archive.preview.provider, ProviderKind::Claude | ProviderKind::Codex) => legacy_messages(port, cancel, session, &archive),
        Some(s) if s.records > archive.records.len() || s.record_digest.is_some_and(|expected| lineage::record_digest(&archive.records[..s.records]) != expected) => (Difference::Diverged, 0),
        Some(s) => (Difference::Appended, s.records),
    };
    Ok(compared(stamp, &archive, (size, modified_ms), difference, first))
}

fn compared(stamp: Option<&ImportStamp>, archive: &Archive, (size, modified_ms): (u64, i64), difference: Difference, first: usize) -> Comparison {
    let mut messages = Vec::new();
    let mut left = MESSAGE_BYTES;
    let mut truncated = false;
    for (_, record) in archive.records[first..].iter().rev() {
        let (user, text) = match record {
            Record::Assistant { text, .. } => (false, text.as_str()),
            Record::User { text, .. } => (true, text.as_ref()),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        if messages.len() == MESSAGE_COUNT || left == 0 {
            truncated = true;
            break;
        }
        let take = syntra_core::phrase::prefix(text, left).len();
        truncated |= take != text.len();
        if take > 0 {
            messages.push(ComparedMessage { user, text: text[..take].to_owned() });
            left -= take;
        }
        if truncated {
            break;
        }
    }
    messages.reverse();
    Comparison { difference, size, modified_ms, account_verified: stamp.is_some_and(|s| s.account.is_some()), messages, warnings: archive.warnings, truncated }
}
