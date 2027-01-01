use super::*;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) fn record_digest(records: &[(i64, Record)]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"syntra-history-records-v1");
    for (_, record) in records {
        let (kind, key) = match record {
            Record::User { key, .. } => (0, key.as_str()),
            Record::Assistant { key, .. } => (1, key.as_str()),
            Record::Tool { key, .. } => (2, key.as_str()),
            Record::Result { key, .. } => (3, key.as_str()),
            Record::Image { key, .. } => (4, key.as_str()),
            Record::Notice(text) => (5, text.as_str()),
        };
        hash.update([kind]);
        hash.update((key.len() as u64).to_le_bytes());
        hash.update(key.as_bytes());
    }
    hash.finalize().into()
}

pub(super) fn group(listing: &mut Listing) {
    let mut groups = BTreeMap::<NativeId, Preview>::new();
    listing.rows.sort_by(|a, b| (a.at_ms, &a.file.path).cmp(&(b.at_ms, &b.file.path)));
    for row in listing.rows.drain(..) {
        let row = Arc::unwrap_or_clone(row);
        let id = row.source.session.clone();
        let Some(first) = groups.get_mut(&id) else {
            groups.insert(id, row);
            continue;
        };
        if first.lineage.parent.is_some() && row.lineage.parent.is_some() && first.lineage.parent != row.lineage.parent {
            listing.unreadable += 1;
            first.damaged = true;
            continue;
        }
        first.lineage.parent = first.lineage.parent.take().or(row.lineage.parent);
        first.last_activity_ms = first.last_activity_ms.max(row.last_activity_ms);
        first.lineage.segments.push((row.file, row.size));
        if first.count == Some(0) && row.count != Some(0) {
            first.title = row.title;
        }
        first.damaged |= row.damaged;
        first.count = None;
    }
    let mut children = Vec::new();
    for (id, row) in &groups {
        let mut current = row;
        let mut depth = 0;
        while let Some(parent) = current.lineage.parent.as_ref().and_then(|p| groups.get(p)) {
            depth += 1;
            if depth > 64 || &parent.source.session == id {
                current = row;
                break;
            }
            current = parent;
        }
        if current.source.session != *id {
            children.push((depth, current.source.session.clone(), id.clone()));
        }
    }
    children.sort();
    for (_, root, id) in children {
        if let Some(child) = groups.remove(&id) {
            if let Some(row) = groups.get_mut(&root) {
                row.last_activity_ms = row.last_activity_ms.max(child.last_activity_ms);
                row.lineage.agents.push(child);
            } else {
                groups.insert(id, child);
            }
        }
    }
    for row in groups.into_values() {
        if row.count != Some(0) || !row.lineage.agents.is_empty() {
            listing.rows.push(Arc::new(row));
        } else if row.damaged {
            listing.unreadable += 1;
        }
    }
}

#[derive(Default)]
struct Budget {
    references: usize,
    bytes: usize,
    records: usize,
    size: u64,
    modified_ms: i64,
    digests: Vec<[u8; 32]>,
}

#[derive(Default)]
struct Seen {
    files: HashSet<[u8; 32]>,
    keys: HashSet<(bool, NativeId)>,
    messages: HashMap<[u8; 32], usize>,
}

impl Seen {
    fn merge(&mut self, data: &mut Archive, mut segment: Archive, file: usize) {
        let mut occurrences = HashMap::<[u8; 32], usize>::new();
        data.preview.last_activity_ms = data.preview.last_activity_ms.max(segment.preview.last_activity_ms);
        data.warnings += segment.warnings;
        if data.preview.count == Some(0) && segment.preview.count != Some(0) {
            data.preview.title = segment.preview.title;
        }
        data.preview.lineage.outcome = segment.preview.lineage.outcome;
        for (at, mut record) in segment.records.drain(..) {
            let result = matches!(record, Record::Result { .. });
            let (key, message) = match &mut record {
                Record::Tool { key, .. } | Record::Result { key, .. } | Record::Image { key, .. } => (key, None),
                Record::User { key, text, .. } => (key, Some(text.as_bytes())),
                Record::Assistant { key, text } => (key, Some(text.as_bytes())),
                Record::Notice(_) => {
                    data.records.push((at, record));
                    continue;
                }
            };
            if let Some(text) = message.filter(|_| key.as_str().contains("/line-")) {
                let mut hash = Sha256::new();
                hash.update(key.as_str().split("/line-").next().unwrap_or_default());
                hash.update(at.to_le_bytes());
                hash.update(text);
                let fingerprint = hash.finalize().into();
                let n = occurrences.entry(fingerprint).or_default();
                *n += 1;
                if at != 0 && *n <= self.messages.get(&fingerprint).copied().unwrap_or_default() {
                    continue;
                }
            }
            if file > 0 && (key.as_str().contains("/line-") || key.as_str().starts_with("archive/generated/")) {
                *key = format!("archive/part-{file}/{}", key.as_str()).into();
            }
            if self.keys.insert((result, key.clone())) {
                data.records.push((at, record));
            }
        }
        for (k, v) in occurrences {
            self.messages.entry(k).and_modify(|n| *n = (*n).max(v)).or_insert(v);
        }
    }
}

impl Roots {
    pub(super) fn relative<'a>(&self, file: &'a TargetPath) -> Result<&'a str> {
        if self.root.target != file.target {
            return Err(Error::TargetMismatch);
        }
        file.path.strip_prefix(self.root.path.as_ref()).and_then(|s| s.strip_prefix('/')).ok_or(Error::InvalidData)
    }

    fn load_thread(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview, budget: &mut Budget) -> Result<Archive> {
        if row.source.profile != self.profile {
            return Err(Error::TargetMismatch);
        }
        let mut archive = Archive { preview: row.clone(), records: Vec::new(), warnings: 0, agents: Vec::new() };
        archive.preview.lineage.agents.clear();
        let mut seen = Seen::default();
        let grouped = !row.lineage.segments.is_empty();
        let parts = std::iter::once((&row.file, row.size)).chain(row.lineage.segments.iter().map(|(p, size)| (p, *size)));
        for (index, (file, size)) in parts.enumerate() {
            let relative = self.relative(file)?;
            let Parsed { parser, stat, digest, .. } = self.parse(port, cancel, relative, None)?;
            if stat.size != size {
                return Err(Error::Busy);
            }
            budget.size = budget.size.saturating_add(size);
            budget.modified_ms = budget.modified_ms.max(stat.modified_ms);
            budget.digests.push(digest);
            if !seen.files.insert(digest) {
                continue;
            }
            budget.bytes += parser.content_bytes();
            let segment = parser.segment().map_err(parse_error)?;
            let p = &segment.preview;
            if p.provider != row.provider || p.source.session != row.source.session || p.lineage.parent.is_some() && p.lineage.parent != row.lineage.parent {
                return Err(Error::InvalidData);
            }
            budget.records += segment.records.len();
            if budget.bytes > 16 << 20 || budget.records > 32768 {
                return Err(Error::TooLarge);
            }
            if grouped {
                if index == 0 {
                    archive.preview = segment.preview.clone();
                    archive.preview.lineage.parent = row.lineage.parent.clone();
                }
                seen.merge(&mut archive, segment, index);
            } else {
                archive = segment;
            }
        }
        if grouped {
            if archive.records.iter().all(|(at, _)| *at > 0) {
                archive.records.sort_by_key(|(at, _)| *at);
            }
            archive.preview.count = Some(archive.records.iter().filter(|(_, r)| matches!(r, Record::User { .. } | Record::Assistant { .. })).count() as u32);
        }
        if archive.preview.count == Some(0) && row.lineage.agents.is_empty() && row.lineage.parent.is_none() && !archive.records.iter().any(|(_, r)| matches!(r, Record::Image { .. })) {
            return Err(Error::InvalidData);
        }
        if archive.records.is_empty() && row.lineage.parent.is_some() {
            archive.records.push((archive.preview.at_ms, Record::Notice(syntra_core::phrase!("The CLI did not save this agent's messages.", "CLI не сохранил сообщения этого агента.").into())));
            archive.warnings += 1;
        }
        self.filter_attachments(port, cancel, &mut archive, &mut budget.references)?;
        Ok(archive)
    }

    pub(super) fn load_group(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        let mut budget = Budget::default();
        let mut archive = self.load_thread(port, cancel, row, &mut budget)?;
        if row.lineage.agents.len() > 500 {
            return Err(Error::TooLarge);
        }
        let mut ids = HashSet::from([row.source.session.clone()]);
        for agent in &row.lineage.agents {
            if !agent.lineage.parent.as_ref().is_some_and(|parent| ids.contains(parent)) || !ids.insert(agent.source.session.clone()) || agent.provider != row.provider {
                return Err(Error::InvalidData);
            }
            let child = self.load_thread(port, cancel, agent, &mut budget)?;
            archive.preview.last_activity_ms = archive.preview.last_activity_ms.max(child.preview.last_activity_ms);
            archive.warnings += child.warnings;
            archive.agents.push(child);
        }
        let grouped = budget.digests.len() > 1;
        let digest = if grouped { Sha256::digest(budget.digests.as_flattened()).into() } else { budget.digests.first().copied().ok_or(Error::InvalidData)? };
        archive.preview.lineage.legacy_profiles = self.legacy.clone();
        let stamp = ImportStamp {
            record_digest: Some(record_digest(&archive.records)),
            recovered: row.lineage.recovered,
            grouped,
            relative: self.relative(&row.file)?.into(),
            size: budget.size,
            modified_ms: budget.modified_ms,
            digest,
            records: archive.records.len(),
            account: None,
        };
        Ok((archive, stamp))
    }
}
