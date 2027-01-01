use super::*;
use syntra_providers::opencode::{History, Query};

impl Imported {
    pub(in crate::runtime) fn verify_opencode(&mut self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<()> {
        let archive = &mut self.archive;
        let row = &archive.preview;
        let roots = Roots { root: row.file.clone(), project: None, format: Format::OpenCode, launcher: None, profile: row.source.profile, legacy: Arc::default() }.for_project(Some(&self.workspace.root));
        archive.warnings += roots.filter_records(port, cancel, &row.source.directory, &mut archive.records, &mut 0)?;
        self.stamp.record_digest = Some(antigravity::record_digest(&self.archive.records)?);
        Ok(())
    }
}
impl Engine {
    pub(in crate::runtime) fn cancel_opencode_import(&mut self, request: Option<u64>) {
        for process in self.processes.values_mut() {
            if process.opencode_import.as_ref().is_some_and(|(r, _, _)| request.is_none_or(|id| *r == id)) {
                process.opencode_import = None
            }
        }
    }

    pub(in crate::runtime) fn start_opencode_import(&mut self, request: u64, effect: Effect, target: Target) {
        let scope = QuotaScope { provider: ProviderKind::Acp(AcpAgent::OpenCode), target, login: None };
        if !self.processes.values().any(|p| p.scope == scope && p.catalog_owner) {
            self.start(scope.clone(), None);
        }
        let Some((&conn, p)) = self.processes.iter_mut().find(|(_, p)| p.scope == scope && p.catalog_owner) else {
            self.emit(Update::ImportFailed { request, message: Error::Busy.to_string() });
            return;
        };
        p.opencode_import = Some((request, Box::new(effect), false));
        if p.initialized {
            self.dispatch_opencode_import(conn)
        }
    }

    pub(in crate::runtime) fn dispatch_opencode_import(&mut self, conn: ConnectionId) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let Some((request, effect, sent)) = &mut p.opencode_import else { return };
        if *sent {
            return;
        }
        *sent = true;
        let target = p.scope.target.clone();
        if p.opencode_path.as_deref() != self.settings.provider_path(p.scope.provider, &target) {
            let id = *request;
            self.finish_opencode_import(conn, id, None);
            return;
        }
        let entry = match effect.as_ref() {
            Effect::ImportOne { entry, .. } => Some(entry.clone()),
            _ => None,
        };
        let Some(facts) = self.facts.get(&target) else { return };
        let home = TargetPath { target: target.clone(), path: facts.home.as_str().into() };
        let profile = profile_id(&home, self.settings.provider_path(p.scope.provider, &target).unwrap_or("opencode"));
        let query = Query::new(*request, home, profile, entry);
        self.call(conn, |a, out| a.opencode_history(query, out));
    }

    pub(in crate::runtime) fn finish_opencode_import(&mut self, conn: ConnectionId, request: u64, history: Option<History>) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        if !p.opencode_import.as_ref().is_some_and(|(r, _, _)| request == *r) {
            return;
        }
        let Some((_, effect, _)) = p.opencode_import.take() else { return };
        let scope = p.scope.clone();
        let complete = p.probe_until.is_some();
        let home = self.facts.get(&scope.target).map(|facts| TargetPath { target: scope.target.clone(), path: facts.home.as_str().into() });
        let profile = home.as_ref().map(|h| profile_id(h, self.settings.provider_path(scope.provider, &scope.target).unwrap_or("opencode")));
        let fail =
            Update::ImportFailed { request, message: self.local(syntra_core::phrase!("OpenCode history changed or could not be read. Refresh the list.", "История OpenCode изменилась или недоступна. Обновите список.")) };
        if !self.settings.enabled(scope.provider) {
            self.emit(fail)
        } else {
            match (*effect, history) {
                (Effect::BrowseImport { .. }, Some(History::Listing(mut listing))) => {
                    listing.rows.retain(|row| Some(row.source.profile) == profile && profile_path(&scope.target, &row.source.directory));
                    self.emit(Update::ImportListing { request, listing })
                }
                (Effect::ImportOne { entry, project, workspace, .. }, Some(History::Loaded(archive))) if entry.source == archive.preview.source && Some(entry.source.profile) == profile => {
                    let digest = lineage::record_digest(&archive.records);
                    let stamp = ImportStamp {
                        relative: entry.source.session.as_str().into(),
                        size: entry.size,
                        modified_ms: entry.last_activity_ms,
                        digest,
                        record_digest: Some(digest),
                        records: archive.records.len(),
                        recovered: entry.lineage.recovered,
                        grouped: false,
                        account: None,
                    };
                    if self.pool.queue_opencode(Imported { request, project, workspace, archive: (*archive).into(), stamp }).is_err() {
                        self.emit(fail)
                    }
                }
                _ => self.emit(fail),
            }
        }
        if complete {
            self.finish_probe(conn)
        }
    }
}
