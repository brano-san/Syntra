use super::*;
use syntra_ui::effect::CliHistory;

pub(crate) struct Discovery {
    homes: Vec<TargetPath>,
    providers: Vec<ProviderKind>,
    known: HashSet<(Target, ProviderKind, Option<u64>, NativeId)>,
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
        Box::new(Discovery { homes, providers, known })
    }
}

impl Discovery {
    pub(crate) fn scan(&self, port: &dyn WorkPort, cancel: &Cancellation, workspaces: &[Workspace]) -> Result<Vec<CliHistory>> {
        let mut budget = ScanBudget::default();
        let mut groups = Vec::new();
        let mut seen = HashSet::new();
        let mut failure = None;
        for home in &self.homes {
            let target = &home.target;
            let folders: HashMap<_, _> = workspaces.iter().filter(|w| &w.root.target == target).map(|w| (normalized(target, &w.root.path), w)).collect();
            for &provider in &self.providers {
                cancel.check()?;
                if budget.exhausted() {
                    break;
                }
                let result = Roots::new(home.clone(), provider, port, cancel).and_then(|roots| roots.scan_matching(port, cancel, None, &mut budget));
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
                    let group = matches.entry(workspace.id).or_insert_with(|| CliHistory { workspace: workspace.clone(), provider, listing: Listing { truncated: listing.truncated, unreadable: listing.unreadable, ..Default::default() } });
                    group.listing.rows.push(row);
                }
                groups.extend(matches.into_values());
            }
        }
        if groups.is_empty() {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        for group in &mut groups {
            group.listing.unreadable += u32::from(failure.is_some());
            group.listing.truncated |= budget.exhausted();
        }
        groups.sort_by_key(|g| (std::cmp::Reverse(g.listing.rows.first().map(|row| row.at_ms)), g.workspace.id, g.provider));
        Ok(groups)
    }
}
