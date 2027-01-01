use super::*;
use syntra_ui::effect::CliHistory;
#[cfg(test)]
mod tests;

struct Cached {
    profile: u64,
    format: Format,
    size: u64,
    modified_ms: i64,
    described: (u64, i64),
    skipped: bool,
    row: Result<Arc<Preview>>,
    bytes: usize,
    seen: bool,
}

#[derive(Default)]
pub(crate) struct PreviewCache {
    entries: HashMap<TargetPath, Cached>,
    zcode: HashMap<TargetPath, RecentListing>,
    bytes: usize,
}

pub(super) fn weight(row: &Preview) -> usize {
    row.title.len() + row.file.path.len() + row.source.directory.len() + 512
}

struct RecentListing {
    launcher: Option<String>,
    profile: u64,
    at: Instant,
    listing: Listing,
    bytes: usize,
}

impl PreviewCache {
    pub(super) fn zcode_scan(&mut self, roots: &Roots, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Listing> {
        self.zcode.retain(|_, entry| entry.at.elapsed() < Duration::from_secs(30));
        if let Some(entry) = self.zcode.get(&roots.root).filter(|entry| entry.launcher == roots.launcher && entry.profile == roots.profile) {
            return Ok(entry.listing.clone());
        }
        let listing = roots.zcode_listing(port, cancel, None)?;
        let bytes = listing.rows.iter().map(|row| weight(row)).sum::<usize>() + 512;
        if self.zcode.len() < 16 && self.zcode.values().map(|entry| entry.bytes).sum::<usize>() + bytes <= MAX_LIST_BYTES / 4 {
            self.zcode.insert(roots.root.clone(), RecentListing { launcher: roots.launcher.clone(), profile: roots.profile, at: Instant::now(), listing: listing.clone(), bytes });
        }
        Ok(listing)
    }

    fn retain_seen(&mut self) {
        self.entries.retain(|_, entry| {
            if entry.seen {
                entry.seen = false;
                true
            } else {
                self.bytes -= entry.bytes;
                false
            }
        });
    }

    fn insert(&mut self, file: TargetPath, item: Cached) {
        if let Some(old) = self.entries.remove(&file) {
            self.bytes -= old.bytes;
        }
        if self.bytes + item.bytes <= MAX_LIST_BYTES {
            self.bytes += item.bytes;
            self.entries.insert(file, item);
        }
    }
}

impl Roots {
    pub(super) fn preview(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, mut cache: Option<&mut PreviewCache>, workspaces: Option<&[Workspace]>) -> Result<Arc<Preview>> {
        let stat = self.verify(port, cancel, relative, false)?;
        let file = self.file(relative);
        let size = stat.size;
        let modified_ms = stat.modified_ms;
        let described = self.kimi_stamp(port, cancel, relative)?;
        let in_project = |cwd: &str| workspaces.is_none_or(|projects| projects.iter().any(|w| w.root.target == file.target && path_eq(&file.target, &w.root.path, cwd)));
        if let Some(entry) = cache.as_deref_mut().and_then(|c| c.entries.get_mut(&file)) {
            let reread = entry.skipped && entry.row.as_ref().is_ok_and(|row| in_project(&row.source.directory));
            if !reread && entry.profile == self.profile && entry.format == self.format && entry.size == size && entry.modified_ms == modified_ms && entry.described == described {
                entry.seen = true;
                return entry.row.clone();
            }
        }
        let mode = workspaces.map_or(ReadMode::Preview, ReadMode::Discovery);
        let mut skipped = false;
        let row = self.parse_file(port, cancel, relative, stat, mode).and_then(|parsed| {
            skipped = !parsed.complete && parsed.parser.preview_directory().is_some_and(|cwd| !in_project(cwd));
            let mut row = parsed.parser.finish_preview(parsed.complete).map_err(parse_error)?;
            row.lineage.legacy_profiles = self.legacy.clone();
            Ok(Arc::new(row))
        });
        if let Some(cache) = cache.filter(|_| matches!(row, Ok(_) | Err(Error::InvalidData | Error::TooLarge))) {
            let bytes = row.as_ref().map_or(file.path.len() + 512, |r| weight(r));
            let key = row.as_ref().map_or(file, |r| r.file.clone());
            cache.insert(key, Cached { profile: self.profile, format: self.format, size, modified_ms, described, skipped, row: row.clone(), bytes, seen: true });
        }
        row
    }
}

pub(crate) struct Discovery {
    homes: Vec<TargetPath>,
    launchers: HashMap<(Target, ProviderKind), String>,
    providers: Vec<ProviderKind>,
    known: HashSet<(Target, ProviderKind, Option<u64>, NativeId)>,
}

pub(crate) struct Found {
    pub groups: Vec<CliHistory>,
    pub cut: Vec<(ProviderKind, Target)>,
}

impl Engine {
    pub(crate) fn discovery(&self, workspaces: &[Workspace]) -> Box<Discovery> {
        let mut homes = Vec::new();
        let mut targets = HashSet::new();
        for workspace in workspaces {
            let target = &workspace.root.target;
            if !targets.insert(target) || !self.hosts.get(target).is_some_and(|host| host.ready) || !target.is_local() && !self.targets.contains(target) {
                continue;
            }
            if let Some(facts) = self.facts.get(target).filter(|facts| target.accepts(None, facts).is_ok()) {
                homes.push(TargetPath { target: target.clone(), path: facts.home.as_str().into() });
            }
        }
        let providers = self.settings.enabled_providers().filter(|p| p.has_local_history()).collect();
        let mut known = HashSet::new();
        for meta in self.saved.values().map(|(m, _)| m).chain(self.sessions.values().map(|s| &s.meta)).chain(self.storage.pending_imports()) {
            if !targets.contains(&meta.root.target) {
                continue;
            }
            if let Some(source) = &meta.history.source {
                known.insert((meta.root.target.clone(), meta.provider, Some(source.profile), source.session.clone()));
            }
            for id in meta.external_id.iter().chain(meta.history.previous.iter().map(|(id, _)| id)) {
                known.insert((meta.root.target.clone(), meta.provider, None, id.clone()));
            }
        }
        let mut launchers = HashMap::new();
        for target in targets {
            for provider in [ProviderKind::ZCode, ProviderKind::Antigravity] {
                if let Some(path) = self.settings.provider_path(provider, target) {
                    launchers.insert((target.clone(), provider), path.to_owned());
                }
            }
        }
        Box::new(Discovery { homes, providers, known, launchers })
    }
}

impl Discovery {
    pub(crate) fn scan(&self, port: &dyn WorkPort, cancel: &Cancellation, workspaces: &[Workspace], cache: &mut PreviewCache) -> Result<Found> {
        let mut groups = Vec::new();
        let mut cut = Vec::new();
        let mut kept = 0;
        let mut seen = HashSet::new();
        let mut failure = None;
        for home in &self.homes {
            let target = &home.target;
            let folders: HashMap<_, _> = workspaces.iter().filter(|w| &w.root.target == target).map(|w| (normalized(target, &w.root.path), w)).collect();
            for &provider in &self.providers {
                cancel.check()?;
                let mut budget = ScanBudget { cache: Some(cache), workspaces: Some(workspaces), ..Default::default() };
                let result = Roots::new(home.clone(), provider, port, cancel).and_then(|roots| roots.with_launcher(self.launchers.get(&(target.clone(), provider)).cloned()).scan_matching(port, cancel, None, &mut budget));
                let listing = match result {
                    Ok(listing) => listing,
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) if interrupted(&error) => {
                        failure = Some(error);
                        break;
                    }
                    Err(Error::Host(e)) if e.kind == HostErrorKind::NotFound => continue,
                    Err(error) => {
                        failure = Some(error);
                        continue;
                    }
                };
                let mut truncated = listing.truncated;
                let mut matches = HashMap::new();
                for row in listing.rows {
                    if row.count == Some(0) && row.lineage.agents.is_empty() || row.source.directory.is_empty() {
                        continue;
                    }
                    let Some(&workspace) = folders.get(&normalized(target, &row.source.directory)) else { continue };
                    let session = &row.source.session;
                    if std::iter::once(None).chain(row.profiles().map(Some)).any(|profile| self.known.contains(&(target.clone(), provider, profile, session.clone()))) || !seen.insert((target.clone(), provider, row.source.profile, session.clone())) {
                        continue;
                    }
                    kept += weight(&row);
                    if kept > MAX_LIST_BYTES {
                        truncated = true;
                        break;
                    }
                    let group = matches.entry(workspace.id).or_insert_with(|| CliHistory { workspace: workspace.clone(), provider, listing: Listing { unreadable: listing.unreadable, ..Default::default() } });
                    group.listing.rows.push(row);
                }
                groups.extend(matches.into_values().map(|mut group| {
                    group.listing.truncated = truncated;
                    group
                }));
                if truncated {
                    cut.push((provider, target.clone()));
                }
            }
        }
        if groups.is_empty() {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        for group in &mut groups {
            group.listing.unreadable += u32::from(failure.is_some());
        }
        cache.retain_seen();
        groups.sort_by_key(|g| (std::cmp::Reverse(g.listing.rows.first().map(|row| row.at_ms)), g.workspace.id, g.provider));
        Ok(Found { groups, cut })
    }
}
