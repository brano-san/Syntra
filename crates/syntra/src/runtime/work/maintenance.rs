use super::*;
use syntra_core::maintenance::Operation;
use syntra_host::proto::{Launch, Program};
use syntra_ui::effect::MaintenanceFailure;

pub(in crate::runtime) fn maintenance_message() -> &'static str {
    phrase!("Provider update in progress. Wait for it to finish before sending.", "Провайдер обновляется. Дождитесь завершения перед отправкой сообщения.")
}

impl Engine {
    pub(in crate::runtime) fn updating(&self, provider: ProviderKind, target: &Target) -> bool {
        provider.is_opencode() && self.pool.utilities.iter().any(|(id, (p, t))| *p == provider && t == target && matches!(self.pool.pending.get(id), Some((Key::LocalModels(_), ..))))
            || self.pool.maintenance.values().any(|(scope, installing)| *installing && scope.provider == provider && &scope.target == target)
    }

    fn installation_busy(&self, scope: &QuotaScope) -> bool {
        self.auth.values().any(|a| a.scope.provider == scope.provider && a.scope.target == scope.target)
            || self.processes.values().any(|p| p.scope.provider == scope.provider && p.scope.target == scope.target)
            || self.pool.utilities.values().any(|(p, t)| *p == scope.provider && *t == scope.target)
            || self
                .sessions
                .values()
                .any(|s| s.meta.provider == scope.provider && s.meta.root.target == scope.target && (s.pending.is_some() || s.waiting.is_some() || s.state.status().turn.is_some() || s.state.workers().has_running_agents() || !s.state.status().approvals.is_empty()))
    }

    pub(super) fn access_launch(&self, provider: ProviderKind, target: &Target) -> Option<Launch> {
        let scope = QuotaScope { provider, target: target.clone(), login: None };
        let home = self.facts.get(target)?.home.clone();
        let mut plan = self.ports.adapters.create(ConnectionId::fresh(), &scope, None).ok()?.launch();
        self.apply_provider_override(&scope, &mut plan);
        Some(Launch { program: Program::Named(plan.program), args: Vec::new(), env: plan.env, cwd: home })
    }

    pub(super) fn cancel_install(&mut self, request: u64, target: &Target, provider: ProviderKind) {
        if let Some(i) = self.pool.deferred.iter().position(|(t, e, _)| t == target && matches!(e, Effect::Maintain { request: r, provider: p, install: Some(Operation::Install(..)), .. } if *r == request && *p == provider)) {
            self.pool.deferred.remove(i);
            self.emit(Update::Maintenance { request, result: Err(MaintenanceFailure::Cancelled) });
            return;
        }
        for (id, (scope, running)) in &self.pool.maintenance {
            if *running && self.pool.installs.contains(id) && &scope.target == target && scope.provider == provider {
                if let Some((Key::Maintenance(r), cancel, _)) = self.pool.pending.get(id) {
                    if request == *r {
                        cancel.cancel();
                    }
                }
            }
        }
    }

    pub(super) fn maintain(&mut self, effect: Effect) -> Result<()> {
        let key = Key::of(&effect);
        let (request, target, provider, installing) = match &effect {
            Effect::Maintain { install: Some(Operation::Update(ticket)), provider, .. } if ticket.provider != *provider => return Err(Error::Unsupported),
            Effect::Maintain { request, target, provider, install } => (*request, target.clone(), *provider, matches!(install, Some(Operation::Install(..) | Operation::Update(_)))),
            Effect::DownloadNpm { request, target, ticket } => (*request, target.clone(), ticket.provider, false),
            _ => return Err(Error::Unsupported),
        };
        let scope = QuotaScope { target, provider, login: None };
        if self.pool.maintenance.len() >= 2 || self.pool.maintenance.values().any(|(active, writing)| active.target == scope.target && (active.provider == provider || *writing && installing)) {
            return Err(Error::Busy);
        }
        if !self.settings.enabled(provider) {
            return Err(Error::Unsupported);
        }
        if installing {
            self.stop_unused(&scope);
        }
        if installing && self.installation_busy(&scope) {
            self.emit(Update::Maintenance { request, result: Err(MaintenanceFailure::InUse) });
            return Ok(());
        }
        let home = self.facts.get(&scope.target).ok_or(Error::Closed)?.home.clone();
        let adapter = self.ports.adapters.create(ConnectionId::fresh(), &scope, None)?;
        let mut plan = adapter.launch();
        self.apply_provider_override(&scope, &mut plan);
        let launch = Launch { program: Program::Named(plan.program.clone()), args: Vec::new(), env: plan.env.clone(), cwd: home };
        let operation = match effect {
            Effect::DownloadNpm { ticket, .. } => Request::NpmDownload { launch, ticket },
            Effect::Maintain { install: Some(Operation::Inspect), .. } => Request::InspectInstall(provider),
            Effect::Maintain { install: Some(Operation::Version), .. } => Request::CliVersion { launch, provider },
            Effect::Maintain { install: Some(Operation::Install(installer, preview)), .. } => {
                let windows = cfg!(windows) && scope.target.is_local();
                if preview.is_empty()
                    || self.settings.provider_path(provider, &scope.target).is_some()
                    || installer.command(provider, windows).is_none()
                    || !matches!(
                        (provider, plan.program.as_str()),
                        (ProviderKind::Codex, "codex") | (ProviderKind::Claude, "claude") | (ProviderKind::Antigravity, "agy") | (ProviderKind::Acp(syntra_core::event::AcpAgent::OpenCode), "opencode") | (ProviderKind::Qwen, "qwen") | (ProviderKind::Kimi, "kimi")
                    )
                    || plan.env.iter().any(|(key, _)| key.eq_ignore_ascii_case("PATH"))
                {
                    return Err(Error::Unsupported);
                }
                Request::ReviewedInstall { provider, installer, preview }
            }
            Effect::Maintain { install: Some(Operation::Update(ticket)), .. } => Request::Maintenance { launch, provider, install: Some(ticket) },
            Effect::Maintain { install: None, .. } => Request::Maintenance { launch, provider, install: None },
            _ => return Err(Error::Unsupported),
        };
        let fresh = matches!(operation, Request::ReviewedInstall { .. });
        let target = scope.target.clone();
        let port = self.ports.work.clone();
        let sender = self.pool.sender.clone();
        let cancel = Cancellation::default();
        let guard = cancel.clone();
        self.pool.next += 1;
        let id = self.pool.next;
        thread::Builder::new().name("provider-update".into()).spawn(move || {
            let mut progress = |event| {
                let result = Ok(Output::from(Update::Installing { request, event }));
                let _ = sender.send(Completed { id, result, failed_read: None });
            };
            let result = match port.request_progress(&target, operation, &guard, &mut progress) {
                Ok(Reply::Inventory(inventory)) => {
                    let result = Ok(Output::from(Update::Inventory { request, inventory }));
                    let _ = sender.send(Completed { id, result, failed_read: None });
                    return;
                }
                Ok(Reply::NpmDownloaded { prefix }) if matches!(key, Key::Download(_)) => {
                    let result = Ok(Output::from(Update::NpmDownloaded { request, prefix }));
                    let _ = sender.send(Completed { id, result, failed_read: None });
                    return;
                }
                Ok(Reply::InstallFailed(failure)) => Err(MaintenanceFailure::Install(failure)),
                Ok(Reply::Maintenance(report)) => Ok(report),
                Ok(_) => Err(MaintenanceFailure::Interrupted),
                Err(error) => Err(Self::maintenance_failure(error, fresh)),
            };
            let result = Ok(Output::from(Update::Maintenance { request, result }));
            let _ = sender.send(Completed { id, result, failed_read: None });
        })?;
        if fresh {
            self.pool.installs.insert(id);
        }
        self.pool.maintenance.insert(id, (scope, installing));
        self.pool.pending.insert(id, (key, cancel, 0));
        Ok(())
    }

    pub(super) fn maintenance_error(&mut self, request: u64, error: Error) {
        self.emit(Update::Maintenance { request, result: Err(Self::maintenance_failure(error, false)) });
    }

    fn maintenance_failure(error: Error, fresh: bool) -> MaintenanceFailure {
        use MaintenanceFailure::*;
        match error {
            Error::Cancelled => Cancelled,
            Error::Busy => Busy,
            Error::Closed | Error::TargetMismatch => Environment,
            Error::Unsupported => Unsupported,
            Error::Host(error) => match error.kind {
                HostErrorKind::NotFound if fresh => Installer,
                HostErrorKind::AlreadyExists if fresh => AlreadyInstalled,
                HostErrorKind::Io if fresh => Verification,
                HostErrorKind::TooLarge if fresh => Busy,
                HostErrorKind::NotFound | HostErrorKind::CliMissing(_) => Missing,
                HostErrorKind::Cancelled => Cancelled,
                HostErrorKind::PermissionDenied => Permission,
                HostErrorKind::ForeignExecutable | HostErrorKind::CliForeign(_) | HostErrorKind::Unsupported => Unsupported,
                HostErrorKind::TargetMismatch => Environment,
                _ => Interrupted,
            },
            _ => Interrupted,
        }
    }

    pub(super) fn finish_maintenance(&mut self, key: Key, scope: QuotaScope, install: bool, result: Result<Output>) {
        match result {
            Ok(Output { update: Some(update), .. }) => {
                let refresh = install && (matches!(&update, Update::Maintenance { result: Ok(report), .. } if report.issue.is_none()) || matches!(&update, Update::Maintenance { result: Err(MaintenanceFailure::AlreadyInstalled), .. }));
                self.emit(update);
                if refresh && self.settings.enabled(scope.provider) && self.closing.is_none() {
                    self.recheck_provider(scope);
                }
            }
            Ok(_) => self.work_failed(key, Error::InvalidData),
            Err(error) => self.work_failed(key, error),
        }
    }
}
