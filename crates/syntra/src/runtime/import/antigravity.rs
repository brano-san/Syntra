use super::*;
use syntra_host::proto::{AntigravityHistory, Launch, Program};
use syntra_providers::history::antigravity;

pub(super) fn record_digest(records: &[(i64, Record)]) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"syntra-antigravity-replay-v1");
    hash.update(lineage::record_digest(records));
    for (_, record) in records {
        let body = match record {
            Record::User { text, attachments, .. } => serde_json::to_vec(&(text, attachments)),
            Record::Assistant { text, .. } | Record::Notice(text) => serde_json::to_vec(text),
            Record::Tool { operation, .. } => serde_json::to_vec(operation),
            Record::Result { result, .. } => serde_json::to_vec(result),
            Record::Image { image, alt, operation, .. } => serde_json::to_vec(&(image, alt, operation)),
        }
        .map_err(|_| Error::InvalidData)?;
        hash.update((body.len() as u64).to_le_bytes());
        hash.update(body);
    }
    Ok(hash.finalize().into())
}

impl Roots {
    pub(super) fn antigravity_identity(&self, port: &dyn WorkPort, cancel: &Cancellation, expected: Option<&str>) -> Result<(String, Option<u64>)> {
        cancel.check()?;
        let env = self.launcher.as_ref().map(|path| ("SYNTRA_AGY_PATH".into(), Some(path.clone()))).into_iter().collect();
        let launch = Launch { program: Program::Named("agy".into()), cwd: self.root.path.to_string(), args: Vec::new(), env };
        let executable = if let Some(expected) = expected {
            expected.to_owned()
        } else {
            let Reply::Resolved { executable, .. } = port.request(&self.root.target, Request::Resolve { launch: launch.clone() }, cancel)? else { return Err(Error::InvalidData) };
            executable
        };
        let request = Request::AntigravityIdentity { launch, executable: executable.clone() };
        let Reply::AntigravityIdentity(tag) = port.request(&self.root.target, request, cancel)? else { return Err(Error::InvalidData) };
        Ok((executable, tag))
    }

    fn antigravity_request(&self, port: &dyn WorkPort, cancel: &Cancellation, query: AntigravityHistory, launcher: Option<String>) -> Result<Vec<u8>> {
        cancel.check()?;
        let request = Request::AntigravityHistory { launcher, query };
        let Reply::Bytes { bytes, total } = port.request(&self.root.target, request, cancel)? else { return Err(Error::InvalidData) };
        cancel.check()?;
        if bytes.0.len() as u64 != total || bytes.0.len() > syntra_host::proto::MAX_FRAME {
            return Err(Error::InvalidData);
        }
        Ok(bytes.0)
    }

    pub(super) fn antigravity_listing(&self, port: &dyn WorkPort, cancel: &Cancellation, budget: &mut ScanBudget<'_>) -> Result<Listing> {
        self.antigravity_pages(port, cancel, budget, None)
    }

    pub(super) fn antigravity_pages(&self, port: &dyn WorkPort, cancel: &Cancellation, budget: &mut ScanBudget<'_>, session: Option<&str>) -> Result<Listing> {
        let mut listing = Listing::default();
        let mut cursor = None;
        let mut cursors = HashSet::new();
        let mut ids = HashSet::new();
        let mut total = 0;
        loop {
            let bytes = self.antigravity_request(port, cancel, AntigravityHistory::List { cursor }, self.launcher.clone())?;
            total += bytes.len();
            let (page, next) = antigravity::page(&self.root, self.profile, &bytes).map_err(parse_error)?;
            listing.unreadable += page.unreadable;
            listing.truncated |= page.truncated;
            for row in page.rows {
                if budget.exhausted() {
                    listing.truncated = true;
                    break;
                }
                budget.visited += 1;
                if !profile_path(&self.root.target, &row.source.directory) || !ids.insert(row.source.session.clone()) {
                    listing.unreadable += 1;
                    continue;
                }
                budget.total += discovery::weight(&row);
                listing.rows.push(row);
            }
            if session.is_some_and(|id| listing.rows.iter().any(|r| r.source.session.as_str() == id)) {
                break;
            }
            let Some(token) = next else { break };
            if !cursors.insert(token.clone()) {
                return Err(Error::InvalidData);
            }
            if cursors.len() >= 128 || budget.exhausted() || total >= MAX_LIST_BYTES {
                listing.truncated = true;
                break;
            }
            cursor = Some(token);
        }
        listing.rows.sort_by_key(|row| std::cmp::Reverse(row.last_activity_ms));
        Ok(listing)
    }

    pub(super) fn antigravity_load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        let id = row.source.session.as_str();
        let relative = self.format.suffix(id);
        if row.source.profile != self.profile || row.provider != ProviderKind::ANTIGRAVITY || row.file != self.file(&relative) {
            return Err(Error::TargetMismatch);
        }
        let (executable, account) = self.antigravity_identity(port, cancel, None)?;
        let current = self.antigravity_pages(port, cancel, &mut ScanBudget::default(), Some(id))?;
        let fresh = current.rows.iter().find(|entry| entry.source == row.source && entry.file == row.file && entry.provider == row.provider && entry.last_activity_ms == row.last_activity_ms).ok_or(Error::Busy)?;
        let (archive, mut stamp) = self.antigravity_replay(port, cancel, fresh, executable, account)?;
        stamp.recovered = row.lineage.recovered;
        Ok((archive, stamp))
    }

    pub(super) fn antigravity_replay(&self, port: &dyn WorkPort, cancel: &Cancellation, fresh: &Preview, executable: String, account: Option<u64>) -> Result<(Archive, ImportStamp)> {
        let id = fresh.source.session.as_str();
        let relative = self.format.suffix(id);
        let query = AntigravityHistory::Load { id: id.to_owned(), cwd: fresh.source.directory.clone() };
        let bytes = self.antigravity_request(port, cancel, query, Some(executable.clone()))?;
        if self.antigravity_identity(port, cancel, Some(&executable))?.1.zip(account).is_some_and(|(after, before)| after != before) {
            return Err(Error::TargetMismatch);
        }
        let archive = antigravity::replay(fresh, &bytes).map_err(parse_error)?;
        let stamp = ImportStamp {
            relative,
            size: bytes.len() as u64,
            modified_ms: fresh.last_activity_ms,
            digest: Sha256::digest(&bytes).into(),
            record_digest: Some(record_digest(&archive.records)?),
            records: archive.records.len(),
            recovered: fresh.lineage.recovered,
            grouped: false,
            account,
        };
        Ok((archive, stamp))
    }
}
