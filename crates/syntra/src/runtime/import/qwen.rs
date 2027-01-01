use super::*;
use syntra_host::proto::{QwenHistory, QwenPage, QwenWorkspace};
use syntra_providers::history::qwen;

impl Roots {
    fn qwen_request(&self, port: &dyn WorkPort, cancel: &Cancellation, request: QwenHistory) -> Result<Vec<u8>> {
        cancel.check()?;
        let Reply::Bytes { bytes, total } = port.request(&self.root.target, Request::QwenHistory(request), cancel)? else { return Err(Error::InvalidData) };
        cancel.check()?;
        if total != bytes.0.len() as u64 || bytes.0.len() > syntra_host::proto::MAX_FRAME {
            return Err(Error::InvalidData);
        }
        Ok(bytes.0)
    }

    pub(super) fn qwen_listing(&self, port: &dyn WorkPort, cancel: &Cancellation, directory: Option<&str>) -> Result<(Listing, Vec<QwenWorkspace>)> {
        let bytes = self.qwen_request(port, cancel, QwenHistory::Workspaces { launcher: self.launcher.clone() })?;
        let mut scopes: Vec<QwenWorkspace> = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)?;
        scopes.retain(|scope| profile_path(&self.root.target, &scope.cwd) && directory.is_none_or(|d| d == scope.cwd));
        let mut listing = Listing::default();
        let mut ids = HashSet::new();
        let mut total = 0;
        let mut pages = 0;
        'workspaces: for scope in &scopes {
            for archived in [false, true] {
                let mut cursor = None;
                let mut seen = HashSet::new();
                loop {
                    let query = QwenPage::Sessions { cursor, archived };
                    let bytes = self.qwen_request(port, cancel, QwenHistory::Page { scope: scope.clone(), query })?;
                    pages += 1;
                    total += bytes.len();
                    let (page, next) = qwen::page(&self.root, self.profile, &scope.cwd, &scope.workspace, &bytes).map_err(parse_error)?;
                    listing.unreadable += page.unreadable;
                    for mut row in page.rows {
                        if !ids.insert(row.source.session.clone()) {
                            continue;
                        }
                        Arc::make_mut(&mut row).lineage.legacy_profiles = self.legacy.clone();
                        listing.rows.push(row);
                        if listing.rows.len() >= MAX_FILES {
                            listing.truncated = true;
                            break 'workspaces;
                        }
                    }
                    if total >= MAX_LIST_BYTES || pages >= 256 {
                        listing.truncated = true;
                        break 'workspaces;
                    }
                    let Some(next) = next else { break };
                    if !seen.insert(next.clone()) {
                        return Err(Error::InvalidData);
                    }
                    cursor = Some(next);
                }
            }
        }
        Ok((listing, scopes))
    }

    pub(super) fn merge_qwen(&self, port: &dyn WorkPort, cancel: &Cancellation, local: &mut Listing) -> Result<()> {
        let mut remote = match self.qwen_listing(port, cancel, None) {
            Ok((listing, _)) => listing,
            Err(Error::Host(e)) if e.kind == HostErrorKind::Unsupported => return Ok(()),
            Err(error) if interrupted(&error) => return Err(error),
            Err(_) => {
                local.unavailable += 1;
                local.unreadable += 1;
                return Ok(());
            }
        };
        let mut ids: HashSet<_> = remote.rows.iter().map(|r| r.source.session.clone()).collect();
        local.rows.retain(|r| ids.insert(r.source.session.clone()));
        local.rows.append(&mut remote.rows);
        local.rows.sort_by_key(|row| std::cmp::Reverse(row.last_activity_ms));
        let mut budget = 0;
        let count = local
            .rows
            .iter()
            .take(MAX_FILES)
            .take_while(|r| {
                budget += discovery::weight(r);
                budget <= MAX_LIST_BYTES
            })
            .count();
        local.unreadable += remote.unreadable;
        local.truncated |= remote.truncated || local.rows.len() > count;
        local.rows.truncate(count);
        Ok(())
    }

    pub(super) fn qwen_load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        let (listing, scopes) = self.qwen_listing(port, cancel, Some(&row.source.directory))?;
        let [scope] = scopes.as_slice() else { return Err(Error::Busy) };
        let fresh = listing.rows.iter().find(|r| r.source == row.source && r.provider == row.provider && r.file == row.file && r.last_activity_ms == row.last_activity_ms && r.at_ms == row.at_ms).ok_or(Error::Busy)?;
        let id = fresh.source.session.as_str();
        let fetch = |query| self.qwen_request(port, cancel, QwenHistory::Page { scope: scope.clone(), query });
        let mut replay = qwen::Replay::new(fresh);
        let mut snapshot = None;
        let mut start = 0;
        loop {
            let bytes = fetch(QwenPage::Turns { id: id.into(), snapshot, start })?;
            let Some((token, next)) = replay.index(&bytes).map_err(parse_error)? else { break };
            snapshot = Some(token);
            start = next;
        }
        let mut cursors = HashSet::new();
        let mut cursor = None;
        loop {
            let bytes = match fetch(QwenPage::Transcript { id: id.into(), cursor }) {
                Ok(bytes) => bytes,
                Err(Error::Host(e)) if e.kind == HostErrorKind::TooLarge => {
                    let local = self.scan_matching(port, cancel, Some(&self.format.suffix(id)), &mut ScanBudget::default())?;
                    let [entry] = local.rows.as_slice() else { return Err(Error::TooLarge) };
                    if entry.source != fresh.source || entry.provider != fresh.provider {
                        return Err(Error::TargetMismatch);
                    }
                    let (mut archive, stamp) = self.load_group(port, cancel, entry)?;
                    if archive.preview.source != fresh.source {
                        return Err(Error::TargetMismatch);
                    }
                    archive.preview.lineage.parent = fresh.lineage.parent.clone().or_else(|| fresh.lineage.forked_from.clone());
                    archive.preview.title = fresh.title.clone();
                    archive.preview.at_ms = fresh.at_ms;
                    archive.preview.last_activity_ms = fresh.last_activity_ms;
                    return Ok((archive, stamp));
                }
                Err(error) => return Err(error),
            };
            let Some(token) = replay.transcript(&bytes).map_err(parse_error)? else { break };
            if !cursors.insert(token.clone()) {
                return Err(Error::InvalidData);
            }
            if cursors.len() > 1024 {
                return Err(Error::TooLarge);
            }
            cursor = Some(token);
        }
        let mut archive = replay.finish().map_err(parse_error)?;
        self.filter_attachments(port, cancel, &mut archive, &mut 0)?;
        let digest = antigravity::record_digest(&archive.records)?;
        let stamp =
            ImportStamp { relative: self.relative(&row.file)?.into(), size: archive.preview.size, modified_ms: fresh.last_activity_ms, digest, record_digest: Some(digest), records: archive.records.len(), recovered: row.lineage.recovered, grouped: false, account: None };
        Ok((archive, stamp))
    }
}
