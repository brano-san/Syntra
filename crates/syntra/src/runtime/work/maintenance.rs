use super::*;
use syntra_core::maintenance::Ticket;
use syntra_host::proto::{Launch, Program};
use syntra_ui::effect::MaintenanceFailure;

pub(in crate::runtime) fn maintenance_message() -> &'static str {
    phrase!("Provider update in progress. Wait for it to finish before sending.", "Провайдер обновляется. Дождитесь завершения перед отправкой сообщения.")
}

impl Engine {
    pub(in crate::runtime) fn updating(&self, provider: ProviderKind, target: &Target) -> bool {
        self.pool.maintenance.values().any(|(scope, installing)| *installing && scope.provider == provider && &scope.target == target)
    }

    fn installation_busy(&self, scope: &QuotaScope) -> bool {
        self.processes.values().any(|p| p.scope.provider == scope.provider && p.scope.target == scope.target)
            || self.pool.utilities.values().any(|(p, t)| *p == scope.provider && *t == scope.target)
            || self
                .sessions
                .values()
                .any(|s| s.meta.provider == scope.provider && s.meta.root.target == scope.target && (s.pending.is_some() || s.waiting.is_some() || s.state.status().turn.is_some() || s.state.workers().has_running_agents() || !s.state.status().approvals.is_empty()))
    }

    pub(super) fn maintain(&mut self, request: u64, scope: QuotaScope, install: Option<Box<Ticket>>) -> Result<()> {
        if self.pool.maintenance.len() >= 2 || self.pool.maintenance.values().any(|(active, installing)| active.target == scope.target && (active.provider == scope.provider || *installing && install.is_some())) {
            return Err(Error::Busy);
        }
        let provider = scope.provider;
        if !self.settings.enabled(provider) || install.as_ref().is_some_and(|ticket| ticket.provider != provider) {
            return Err(Error::Unsupported);
        }
        let installing = install.is_some();
        if installing && self.installation_busy(&scope) {
            self.emit(Update::Maintenance { request, result: Err(MaintenanceFailure::InUse) });
            return Ok(());
        }
        let home = self.facts.get(&scope.target).ok_or(Error::Closed)?.home.clone();
        let adapter = self.ports.adapters.create(ConnectionId::fresh(), &scope, None)?;
        let plan = adapter.launch();
        let launch = Launch { program: Program::Named(plan.program), args: Vec::new(), env: plan.env, cwd: home };
        let operation = Request::Maintenance { launch, provider, install };
        let target = scope.target.clone();
        let port = self.ports.work.clone();
        let sender = self.pool.sender.clone();
        let cancel = Cancellation::default();
        let guard = cancel.clone();
        self.pool.next += 1;
        let id = self.pool.next;
        thread::Builder::new().name("provider-update".into()).spawn(move || {
            let result = port.request(&target, operation, &guard).and_then(|reply| {
                let Reply::Maintenance(report) = reply else { return Err(Error::InvalidData) };
                Ok(Output::from(Update::Maintenance { request, result: Ok(report) }))
            });
            let _ = sender.send(Completed { id, result, failed_read: None });
        })?;
        self.pool.maintenance.insert(id, (scope, installing));
        self.pool.pending.insert(id, (Key::Maintenance(request), cancel, 0));
        Ok(())
    }

    pub(super) fn maintenance_error(&mut self, request: u64, error: Error) {
        use MaintenanceFailure::*;
        let failure = match error {
            Error::Busy => Busy,
            Error::Closed | Error::TargetMismatch => Environment,
            Error::Unsupported => Unsupported,
            Error::Host(error) => match error.kind {
                HostErrorKind::NotFound => Missing,
                HostErrorKind::PermissionDenied => Permission,
                HostErrorKind::ForeignExecutable | HostErrorKind::Unsupported => Unsupported,
                HostErrorKind::TargetMismatch => Environment,
                _ => Interrupted,
            },
            _ => Interrupted,
        };
        self.emit(Update::Maintenance { request, result: Err(failure) });
    }

    pub(super) fn finish_maintenance(&mut self, key: Key, scope: QuotaScope, install: bool, result: Result<Output>) {
        match result {
            Ok(Output { update: Some(update), .. }) => {
                let refresh = install && matches!(&update, Update::Maintenance { result: Ok(report), .. } if report.issue.is_none());
                self.emit(update);
                if refresh && self.settings.enabled(scope.provider) && self.closing.is_none() {
                    self.start(scope, None);
                }
            }
            Ok(_) => self.work_failed(key, Error::InvalidData),
            Err(error) => self.work_failed(key, error),
        }
    }
}
