use super::*;
use crate::effect::MaintenanceFailure;
use syntra_core::maintenance::{Installer, Inventory, Issue, Method, NpmRepair, Operation, Report, Ticket, InstallError, InstallCause, InstallProgress, desktop_url};

mod updates;

#[derive(Default)]
pub(in crate::app) struct Applications(HashMap<(ProviderKind, Target), Entry>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Background,
    Check,
    Download,
    Install,
}

#[derive(Default)]
struct Entry {
    deprecations: Vec<(Option<u64>, String, Option<String>)>,
    pending: Option<(u64, Stage)>,
    inventory: Option<Inventory>,
    expanded: bool,
    choice: Option<Installer>,
    website: bool,
    waiting: bool,
    browser: bool,
    opening: bool,
    details: bool,
    logs: bool,
    inspecting: bool,
    events: Vec<InstallProgress>,
    timestamps: Vec<Duration>,
    verifying: bool,
    began: Option<Instant>,
    elapsed: Duration,
    last: Option<(i64, ProviderSetup)>,
    report: Option<Box<Report>>,
    failure: Option<MaintenanceFailure>,
    updated: bool,
    installer: Option<Installer>,
    cancelling: bool,
    checked: Option<Instant>,
    next_check: Option<(Instant, bool)>,
    offer: Option<updates::Offer>,
}

impl Entry {
    fn installing(&self) -> bool {
        matches!(self.pending, Some((_, Stage::Install)))
    }

    fn updating(&self) -> bool {
        self.installer.is_none() && matches!(self.pending, Some((_, Stage::Download | Stage::Install)))
    }
}

fn progress_text(event: InstallProgress, ru: bool) -> String {
    use InstallProgress::*;
    let say = |en: &'static str, text: &'static str| if ru { text } else { en };
    match event {
        Started => say("Installer started", "Установщик запущен"),
        Downloading => say("Downloading package", "Загрузка пакета"),
        CheckingPackage => say("Checking package", "Проверка пакета"),
        Extracting => say("Unpacking files", "Распаковка файлов"),
        Applying => say("Installing package", "Установка пакета"),
        Installed => say("Installer reports completion", "Установщик сообщил о завершении"),
        Diagnostic(InstallCause::Network) => say("Network error", "Ошибка сети"),
        Diagnostic(InstallCause::Elevation) => say("Administrator approval required", "Нужны права администратора"),
        Diagnostic(InstallCause::Tool) => say("Prerequisite missing", "Отсутствует необходимая утилита"),
        Diagnostic(InstallCause::Cancelled) => say("Installation cancelled", "Установка отменена"),
        Diagnostic(InstallCause::Unknown) => say("Installer error", "Ошибка установщика"),
        Exit(Some(code)) => return format!("{} {code}", say("Exit code", "Код выхода")),
        Exit(None) => say("No exit code", "Нет кода выхода"),
    }
    .into()
}

impl Applications {
    pub(in crate::app) fn last_setup(&self, provider: ProviderKind, target: &Target) -> Option<&ProviderSetup> {
        self.0.get(&(provider, target.clone()))?.last.as_ref().map(|(_, setup)| setup)
    }

    pub(in crate::app) fn verification_timeout(&mut self, now: Instant) {
        for entry in self.0.values_mut().filter(|e| e.verifying) {
            if entry.checked.is_some_and(|then| now.saturating_duration_since(then) >= Duration::from_secs(45)) {
                entry.verifying = false;
                entry.failure = Some(MaintenanceFailure::Verification);
                entry.elapsed = entry.began.map(|start| start.elapsed()).unwrap_or_default();
            }
        }
    }

    pub(super) fn expire(&mut self) {
        self.0.retain(|_, entry| entry.pending.is_some() || entry.offer.is_some() || entry.checked.is_some_and(|then| then.elapsed() < updates::INTERVAL));
    }

    pub(in crate::app) fn progress(&mut self, request: u64, event: InstallProgress) {
        if let Some(entry) = self.0.values_mut().find(|e| e.pending == Some((request, Stage::Install)) && e.installer.is_some()) {
            if entry.events.len() < InstallProgress::LIMIT && !entry.events.contains(&event) {
                entry.events.push(event);
                entry.timestamps.push(entry.began.map(|start| start.elapsed()).unwrap_or_default());
            }
        }
    }

    pub(in crate::app) fn inventory(&mut self, request: u64, inventory: Inventory) {
        let Some(entry) = self.0.values_mut().find(|e| e.pending == Some((request, Stage::Check)) && e.inspecting) else { return };
        entry.inspecting = false;
        entry.pending = None;
        entry.checked = Some(Instant::now());
        if entry.installer.is_none() && entry.report.is_none() {
            entry.failure = None;
        }
        if entry.choice.is_none_or(|c| !inventory.commands.iter().any(|(m, _)| *m == c)) {
            entry.choice = inventory.commands.first().map(|(m, _)| *m);
        }
        entry.inventory = Some(inventory);
    }

    pub(in crate::app) fn deprecation(&mut self, scope: QuotaScope, summary: String, detail: Option<String>) {
        let entry = self.0.entry((scope.provider, scope.target)).or_default();
        entry.checked = Some(Instant::now());
        let notice = (scope.login, summary, detail);
        if !entry.deprecations.contains(&notice) {
            if entry.deprecations.len() == 8 {
                entry.deprecations.remove(0);
            }
            entry.deprecations.push(notice);
        }
    }

    pub(in crate::app) fn observed(&mut self, provider: ProviderKind, target: &Target, setup: &ProviderSetup) {
        if matches!(setup, ProviderSetup::Checking | ProviderSetup::Unknown) {
            return;
        }
        let entry = self.0.entry((provider, target.clone())).or_default();
        let current = updates::installation(setup);
        let verified_update = entry.updated && entry.installer.is_none() && current.is_some_and(|(path, _)| entry.report.as_ref().is_some_and(|report| report.executable == path));
        let changed = entry.last.as_ref().map_or(current.is_none(), |(_, last)| updates::installation(last) != current || current.is_none() && std::mem::discriminant(last) != std::mem::discriminant(setup));
        if !verified_update && !entry.updating() && changed {
            entry.invalidate_check();
        }
        entry.last = Some((now_ms(), setup.clone()));
        entry.checked = Some(Instant::now());
        let installed = current.is_some();
        if entry.verifying || (entry.installer.is_some() && entry.failure == Some(MaintenanceFailure::Verification) && installed) {
            entry.verifying = false;
            entry.updated = installed;
            entry.failure = (!entry.updated).then_some(MaintenanceFailure::Verification);
            entry.elapsed = entry.began.map(|start| start.elapsed()).unwrap_or_default();
        }
        if installed {
            entry.expanded = false;
            entry.website = false;
            entry.waiting = false;
        } else {
            entry.updated = false;
        }
    }

    pub(in crate::app) fn installing(&self) -> bool {
        self.0.values().any(|e| e.verifying || e.installing())
    }

    pub(in crate::app) fn installing_at(&self, provider: ProviderKind, target: Target) -> bool {
        self.0.get(&(provider, target)).is_some_and(|entry| entry.verifying || entry.installing())
    }

    pub(in crate::app) fn provider_busy(&self, provider: ProviderKind) -> bool {
        self.0.iter().any(|((p, _), entry)| *p == provider && (entry.verifying || entry.installing()))
    }

    pub(in crate::app) fn limited(&self, provider: ProviderKind, target: &Target) -> bool {
        self.0.get(&(provider, target.clone())).and_then(|e| e.report.as_deref()).is_some_and(|report| report.requires_update(provider))
    }

    pub(super) fn ticket(&self, provider: ProviderKind, target: &Target) -> Option<&Ticket> {
        let entry = self.0.get(&(provider, target.clone()))?;
        entry.pending.is_none().then_some(())?;
        let report = entry.report.as_ref()?;
        (report.available() && !provider.cli_below_minimum(report.latest.as_deref()?)).then_some(())?;
        let ticket = report.ticket.as_ref()?;
        (provider.managed_cli()
            && report.issue.is_none()
            && ticket.provider == provider
            && ticket.method == report.method
            && ticket.method != Method::Other
            && ticket.executable == report.executable
            && !ticket.executable.is_empty()
            && Some(&ticket.installed) == report.installed.as_ref()
            && Some(&ticket.latest) == report.latest.as_ref()
            && Some(&ticket.channel) == report.channel.as_ref())
        .then_some(ticket)
    }
}

impl App {
    pub(in crate::app) fn finish_maintenance(&mut self, request: u64, result: Result<Box<Report>, MaintenanceFailure>) {
        let Some(((provider, target), entry)) = self.maintenance.0.iter_mut().find(|(_, e)| e.pending.is_some_and(|(id, _)| id == request)) else { return };
        let (provider, target) = (*provider, target.clone());
        let installing = entry.installing();
        let background = entry.pending == Some((request, Stage::Background));
        let retrying = entry.pending == Some((request, Stage::Check)) && !entry.inspecting && entry.offer.is_some();
        entry.pending = None;
        entry.cancelling = false;
        entry.checked = Some(Instant::now());
        if background {
            self.provider_scan = Some(Instant::now());
            if self.settings.enabled(provider) && matches!(self.hosts.get(&target), Some(HostStatus::Ready(_))) {
                entry.background_result(provider, request, result);
            } else {
                entry.invalidate_check();
            }
            return;
        }
        if std::mem::take(&mut entry.inspecting) {
            entry.inventory = None;
            entry.failure = result.err();
            return;
        }
        entry.elapsed = entry.began.map(|start| start.elapsed()).unwrap_or_default();
        match result {
            Ok(mut report) => {
                if retrying && matches!(report.issue, None | Some(Issue::Manual)) {
                    entry.offer = updates::Offer::from_report(provider, request, &report);
                }
                if installing && entry.installer.is_none() && report.issue.is_none() && (report.installed.is_none() || entry.report.as_ref().and_then(|previous| previous.latest.as_ref()) != report.installed.as_ref()) {
                    report.issue = Some(Issue::Verification);
                }
                entry.verifying = entry.installer.is_some() && installing && report.issue.is_none();
                entry.updated = !entry.verifying && installing && report.issue.is_none();
                entry.failure = None;
                let info = entry.report.insert(report);
                match (&info.issue, &info.latest) {
                    (Some(Issue::NpmTimeout { prefix } | Issue::NpmInterrupted { prefix }), Some(version)) => {
                        let repair = NpmRepair { provider, target, prefix: prefix.clone(), version: version.clone() };
                        self.remember_repair(repair);
                    }
                    _ if info.installed.is_some() => self.clear_repair(provider, &target),
                    _ => {}
                }
            }
            Err(failure) => {
                let refused = matches!(failure, MaintenanceFailure::InUse | MaintenanceFailure::Busy);
                if !refused {
                    entry.report = None;
                }
                entry.failure = Some(failure);
                if installing && refused && entry.installer.is_none() {
                    self.clear_repair(provider, &target);
                }
            }
        }
    }

    fn remember_repair(&mut self, repair: NpmRepair) {
        let repairs = &mut self.settings.npm_repairs;
        if repairs.contains(&repair) {
            return;
        }
        repairs.retain(|r| r.provider != repair.provider || r.target != repair.target);
        repairs.insert(0, repair);
        repairs.truncate(128);
        self.save_settings();
    }

    pub(in crate::app) fn clear_repair(&mut self, provider: ProviderKind, target: &Target) {
        if self.installing_provider(provider, target) {
            return;
        }
        let repairs = &mut self.settings.npm_repairs;
        let before = repairs.len();
        repairs.retain(|r| r.provider != provider || &r.target != target);
        if repairs.len() != before {
            if let Some(entry) = self.maintenance.0.get_mut(&(provider, target.clone())) {
                if matches!(entry.report.as_deref().and_then(|r| r.issue.as_ref()), Some(Issue::NpmTimeout { .. } | Issue::NpmInterrupted { .. })) {
                    entry.report = None;
                }
                if entry.failure == Some(MaintenanceFailure::Missing) {
                    entry.failure = None;
                }
            }
            self.save_settings();
        }
    }

    pub(in crate::app) fn npm_downloaded(&mut self, request: u64, prefix: String) {
        let Some(((provider, target), entry)) = self.maintenance.0.iter_mut().find(|(_, e)| e.pending == Some((request, Stage::Download))) else { return };
        entry.pending = None;
        if self.closing || !self.settings.enabled(*provider) {
            return;
        }
        let Some(ticket) = entry.report.as_ref().and_then(|report| report.ticket.clone()) else { return };
        let (provider, target) = (*provider, target.clone());
        let request = token();
        entry.pending = Some((request, Stage::Install));
        entry.began = Some(Instant::now());
        self.remember_repair(NpmRepair { provider, target: target.clone(), prefix, version: ticket.latest.clone() });
        self.effects.push(Effect::Maintain { request, target, provider, install: Some(Operation::Update(Box::new(ticket))) });
    }

    pub(super) fn cancel_npm_download(&mut self, request: u64) {
        if let Some(entry) = self.maintenance.0.values_mut().find(|e| e.pending == Some((request, Stage::Download))) {
            entry.pending = None;
            if let Some(offer) = entry.offer.as_mut() {
                offer.cancelled();
            }
            self.effects.push(Effect::CancelNpmDownload(request));
        }
    }

    fn installing_provider(&self, provider: ProviderKind, target: &Target) -> bool {
        self.maintenance.0.get(&(provider, target.clone())).is_some_and(Entry::installing)
    }

    pub(in crate::app) fn npm_recovery(&self, provider: ProviderKind, target: &Target) -> Option<Item> {
        if self.installing_provider(provider, target) {
            return None;
        }
        let NpmRepair { prefix, version, .. } = self.settings.npm_repairs.iter().find(|r| r.provider == provider && &r.target == target)?;
        syntra_core::maintenance::version(version)?;
        let install = provider.install_command()?.trim_end_matches("@latest");
        let windows = target.is_local() && cfg!(windows);
        let mut command = format!("{install}@{version}");
        let ru = self.lang().0;
        let help = if prefix.is_empty() || prefix.chars().any(char::is_control) {
            return None;
        } else if windows && prefix.contains(['%', '!', '&', '^', '"', '‘', '’', '‚', '‛']) {
            let hint = if ru { "Восстановление только если npm prefix -g показывает" } else { "Restore only if npm prefix -g shows" };
            format!("{hint} {prefix}")
        } else {
            let path = prefix.replace('\'', if windows { "''" } else { "'\\''" });
            command.push_str(&format!(" --prefix '{path}'"));
            match (windows, ru) {
                (true, true) => "Для восстановления выполните в PowerShell",
                (true, false) => "Run in PowerShell to restore the CLI",
                (false, true) => "Для восстановления выполните в терминале этой среды",
                (false, false) => "Run in this environment’s terminal to restore the CLI",
            }
            .into()
        };
        Some(Item::new(command.clone(), A::CopyCommand(command)).value(self.lang().t(L::Copy)).help(help).decor(Decor::Command))
    }

    pub(super) fn can_install(&self, provider: ProviderKind, target: &Target) -> bool {
        if provider.is_opencode() || !provider.managed_cli() || !self.settings.enabled(provider) || !target.is_local() && !self.targets.contains(target) || self.settings.provider_path(provider, target).is_some() {
            return false;
        }
        let entry = self.maintenance.0.get(&(provider, target.clone()));
        if entry.is_some_and(|e| e.pending.is_some() || e.verifying || e.updated) {
            return false;
        }
        match self.setup.get(&(provider, target.clone(), None)) {
            Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Foreign { .. }) => true,
            Some(ProviderSetup::Incompatible { .. }) => provider == ProviderKind::Kimi,
            Some(ProviderSetup::Unknown) | None => entry.is_some_and(|e| matches!(e.failure, Some(MaintenanceFailure::Missing))),
            _ => false,
        }
    }

    pub(super) fn install_target(&self, target: &Target) -> String {
        if target.is_local() {
            format!("{} · {}", self.lang().target(target), if cfg!(windows) { "Windows" } else { "Linux" })
        } else {
            self.lang().target(target)
        }
    }

    pub(super) fn inspect_installers(&mut self) {
        if let Route::Provider(provider) = self.preferences.route {
            if self.settings.enabled(provider) && provider.managed_cli() {
                self.maintain_provider(provider, Some(Operation::Inspect));
            }
        }
    }

    pub(in crate::app) fn recheck_provider(&mut self, provider: ProviderKind, target: Target) {
        if !self.settings.enabled(provider) || !self.targets.contains(&target) || self.installation.get(&(provider, target.clone())).is_some_and(Option::is_some) {
            return;
        }
        self.installation.insert((provider, target.clone()), Some(Instant::now() + Duration::from_secs(45)));
        self.effects.push(Effect::RecheckProvider { provider, target: target.clone() });
        if let Some(login) = self.provider_login(provider, &target) {
            self.check_login(QuotaScope { provider, target: target.clone(), login: Some(login) });
        }
        if self.settings_target() == target && matches!(self.preferences.route, Route::Provider(p) if p==provider) {
            self.inspect_installers();
        }
    }

    pub(in crate::app) fn installer_return(&mut self) {
        let mut returning = Vec::new();
        for ((provider, target), entry) in &mut self.maintenance.0 {
            entry.opening = false;
            if std::mem::take(&mut entry.browser) {
                returning.push((*provider, target.clone()));
            }
        }
        for (provider, target) in returning {
            self.recheck_provider(provider, target);
        }
    }

    pub(in crate::app) fn installer_site_failed(&mut self) {
        for entry in self.maintenance.0.values_mut() {
            entry.opening = false;
        }
    }

    pub(in crate::app) fn provider_action(&mut self, provider: ProviderKind, website: bool, cx: &mut dyn WindowCx) {
        if !matches!(self.preferences.route,Route::Provider(p) if p==provider) || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return;
        }
        let target = self.settings_target();
        if !target.is_local() || !self.settings.enabled(provider) || self.maintenance.provider_busy(provider) || self.sign_in.provider_busy(provider) {
            return;
        }
        if website {
            let Some(url) = desktop_url(provider) else { return };
            let Some(entry) = self.maintenance.0.get_mut(&(provider, target)).filter(|e| (provider == ProviderKind::ZCode || e.expanded && e.website) && !e.opening) else { return };
            entry.opening = true;
            entry.browser = true;
            entry.waiting = true;
            self.effects.push(Effect::OpenUrl { url: url.into() });
        } else if let Some(id) = self.request(Request::Program(provider, target)) {
            let extensions: &[&str] = match (cfg!(windows), provider) {
                (true, ProviderKind::Antigravity) => &["exe"],
                (true, ProviderKind::ZCode) => &["exe", "cjs", "mjs"],
                (true, _) => &["exe", "cmd"],
                _ => &[],
            };
            cx.pick_file(id, if self.lang().0 { "Выберите исполняемый файл" } else { "Choose executable" }, extensions);
        }
    }

    pub(in crate::app) fn provider_path(&mut self, provider: ProviderKind, target: Target, path: Option<&std::path::Path>) {
        if !matches!(self.preferences.route,Route::Provider(p) if p==provider)
            || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings)
            || self.settings_target() != target
            || !target.is_local() && (!matches!(provider, ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi | ProviderKind::Acp(AcpAgent::OpenCode)) || !self.targets.contains(&target))
            || !self.settings.enabled(provider)
            || self.maintenance.provider_busy(provider)
            || self.sign_in.provider_busy(provider)
        {
            return;
        }
        let valid = |p: &std::path::Path| {
            let Some(s) = p.to_str().filter(|s| s.len() <= 8192 && !s.chars().any(char::is_control)) else { return false };
            if target.is_local() {
                return p.is_absolute();
            }
            s.starts_with('/') && !s.contains('\\') && s.split('/').skip(1).all(|part| !matches!(part, "" | "." | "..")) && ![".exe", ".cmd", ".bat", ".ps1"].iter().any(|ext| s.to_ascii_lowercase().ends_with(ext))
        };
        if path.is_some_and(|p| !valid(p)) {
            self.error(if self.lang().0 { "Укажите полный путь к программе." } else { "Choose an absolute executable path." });
            return;
        }
        self.settings.provider_paths.retain(|(p, t, _)| *p != provider || *t != target);
        if let Some(path) = path {
            self.settings.provider_paths.push((provider, target.clone(), path.to_string_lossy().into_owned()));
        }
        self.save_settings();
        if provider.is_opencode() || matches!(provider, ProviderKind::ZCode | ProviderKind::Qwen | ProviderKind::Kimi) {
            self.setup.retain(|(kind, environment, _), _| *kind != provider || *environment != target);
        }
        self.installation.remove(&(provider, target.clone()));
        if let Some(Entry { pending: Some((request, Stage::Download)), .. }) = self.maintenance.0.remove(&(provider, target.clone())) {
            self.effects.push(Effect::CancelNpmDownload(request));
        }
        self.maintenance.0.entry((provider, target.clone())).or_default().details = true;
        self.recheck_provider(provider, target);
    }

    pub(super) fn installer_setting(&mut self, s: Setting) {
        let Route::Provider(provider) = self.preferences.route else { return };
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return;
        }
        let target = self.settings_target();
        let entry = self.maintenance.0.entry((provider, target.clone())).or_default();
        match s {
            Setting::ExpandInstall => entry.expanded = true,
            Setting::SelectInstaller(method) if entry.expanded && entry.pending.is_none() && !entry.verifying => {
                if let Some(m) = method {
                    if !entry.inventory.as_ref().is_some_and(|i| i.commands.iter().any(|(k, _)| *k == m)) {
                        return;
                    }
                    entry.choice = Some(m);
                } else if !target.is_local() {
                    return;
                }
                entry.website = method.is_none();
            }
            Setting::DismissInstall => {
                entry.expanded = false;
                entry.waiting = false;
                entry.browser = false;
                entry.opening = false;
            }
            Setting::ProviderDiagnostics => entry.details = !entry.details,
            Setting::InstallLog => entry.logs = !entry.logs,
            Setting::ClearProgram => self.provider_path(provider, target, None),
            Setting::CheckProvider => self.recheck_provider(provider, target),
            Setting::ConfirmInstall if entry.expanded && !entry.website => {
                let Some((method, preview)) = entry.inventory.as_ref().and_then(|i| i.commands.iter().find(|(k, _)| Some(*k) == entry.choice)).cloned() else { return };
                if self.can_install(provider, &target) && (method != Installer::Npm || self.npm_recovery(provider, &target).is_none()) {
                    self.maintain_provider(provider, Some(Operation::Install(method, preview)));
                }
            }
            _ => {}
        }
    }

    pub(super) fn cancel_install(&mut self, provider: ProviderKind, request: u64) {
        let target = self.settings_target();
        let Some(entry) = self.maintenance.0.get_mut(&(provider, target.clone())) else { return };
        if entry.pending == Some((request, Stage::Install)) && entry.installer.is_some() && !entry.cancelling {
            entry.cancelling = true;
            self.effects.push(Effect::Maintain { request, target, provider, install: Some(Operation::Cancel) });
        }
    }

    pub(super) fn maintain_provider(&mut self, provider: ProviderKind, install: Option<Operation>) {
        self.maintain_provider_at(provider, self.settings_target(), install);
    }

    fn maintain_provider_at(&mut self, provider: ProviderKind, target: Target, install: Option<Operation>) {
        if !self.settings.enabled(provider) {
            return;
        }
        match &install {
            Some(Operation::Update(ticket)) if self.maintenance.ticket(provider, &target) != Some(ticket) => return,
            Some(Operation::Install(..)) if !self.can_install(provider, &target) => return,
            Some(Operation::Cancel) => return,
            _ => {}
        }
        self.maintenance.0.retain(|(_, t), e| e.pending.is_some() || self.targets.contains(t) || t.is_local());
        let entry = self.maintenance.0.entry((provider, target.clone())).or_default();
        if entry.pending.is_some() || entry.verifying {
            return;
        }
        let request = token();
        entry.inspecting = matches!(install, Some(Operation::Inspect));
        entry.pending = Some((request, Stage::Check));
        if entry.inspecting {
            self.effects.push(Effect::Maintain { request, target, provider, install });
            return;
        }
        entry.offer = match &install {
            Some(Operation::Update(ticket)) => Some(updates::Offer::for_update(request, ticket)),
            _ => None,
        };
        let next = Instant::now() + updates::INTERVAL;
        entry.next_check = Some((next, true));
        self.provider_scan = Some(self.provider_scan.map_or(next, |deadline| deadline.min(next)));
        entry.began = Some(Instant::now());
        entry.events.clear();
        entry.timestamps.clear();
        entry.verifying = false;
        entry.failure = None;
        entry.installer = if let Some(Operation::Install(installer, _)) = install { Some(installer) } else { None };
        entry.updated = false;
        match install {
            Some(Operation::Update(ticket)) if ticket.method == Method::Npm => {
                entry.pending = Some((request, Stage::Download));
                self.effects.push(Effect::DownloadNpm { request, target, ticket });
            }
            install => {
                if install.is_some() {
                    entry.pending = Some((request, Stage::Install));
                }
                self.effects.push(Effect::Maintain { request, target, provider, install });
            }
        }
    }

    pub(super) fn provider_status(&self, provider: ProviderKind, target: &Target) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let empty = Entry::default();
        let key = (provider, target.clone());
        let entry = self.maintenance.0.get(&key).unwrap_or(&empty);
        let pending = self.installation.get(&key).is_some_and(Option::is_some);
        let login = self.provider_login(provider, target);
        let setup = self.setup.get(&(provider, target.clone(), login));
        let busy = pending || matches!(setup, Some(ProviderSetup::Checking));
        let previous = entry.last.as_ref().filter(|_| login.is_none()).map(|(_, result)| result);
        let result = if busy { previous.or(setup) } else { setup };
        let time = entry
            .last
            .as_ref()
            .map(|(at, _)| {
                let sec = self.zone.local(*at).div_euclid(1000).rem_euclid(86400);
                format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
            })
            .unwrap_or_else(|| "—".into());
        let (mut title, mut reason) = match result {
            Some(ProviderSetup::Ready { version, models, .. }) if provider.is_opencode() && !self.maintenance.limited(provider, target) => {
                let owner = say("Managed by Syntra", "Под управлением Syntra");
                let available = models.iter().any(|m| !m.unavailable);
                let backend = if available {
                    say("Model access depends on the selected backend.", "Доступ к модели зависит от поставщика.")
                } else {
                    say("Server connected. Configure a model provider in OpenCode.", "Сервер подключён. Настройте поставщика модели в OpenCode.")
                };
                let status = if available { l.t(L::Ready) } else { say("No models", "Нет моделей") };
                (status, format!("opencode serve {} · HTTP + SSE · {owner}\n{backend}", version.as_deref().unwrap_or_default()))
            }
            Some(ProviderSetup::Ready { version, .. }) if provider == ProviderKind::Qwen && !self.maintenance.limited(provider, target) => {
                let owner = say("Managed by Syntra", "Под управлением Syntra");
                (l.t(L::Ready), format!("qwen serve {} · HTTP + SSE · {owner}", version.as_deref().unwrap_or_default()))
            }
            Some(ProviderSetup::Ready { .. }) if self.maintenance.limited(provider, target) => (say("Limited support", "Ограниченная поддержка"), say("Connected. Update the CLI for full support.", "Подключено. Для полной поддержки обновите CLI.").into()),
            Some(ProviderSetup::Ready { .. }) if self.sign_in.not_required(&QuotaScope { provider, target: target.clone(), login }) => (l.t(L::Ready), say("No sign-in required", "Вход не требуется").into()),
            _ if self.needs_model_provider(&QuotaScope { provider, target: target.clone(), login }) => (l.t(L::ModelProviderNeeded), self.model_provider_help(target).into()),
            Some(ProviderSetup::Ready { .. }) if provider == ProviderKind::ZCode => (l.t(L::Ready), say("Protocol ready · Preview", "Протокол готов · Пробная версия").into()),
            Some(ProviderSetup::Ready { models, .. })
                if provider.uses_acp() || provider.device_login() && !(self.sign_in.access(provider, target).is_some_and(|access| access.subscription) && models.iter().any(|model| model.is_default && provider.account_model(&model.id))) =>
            {
                (l.t(L::Ready), say("Protocol ready", "Протокол готов").into())
            }
            Some(ProviderSetup::Ready { .. }) => (l.t(L::Ready), say("Protocol ready · Signed in", "Протокол готов · Вход выполнен").to_owned()),
            Some(ProviderSetup::SignedOut { executable, version, .. }) => {
                let note = say("CLI installed. Sign in to continue.", "CLI установлен. Войдите, чтобы продолжить.");
                let version = version.as_deref().or_else(|| entry.report.as_ref().filter(|r| &r.executable == executable).and_then(|r| r.installed.as_deref())).unwrap_or_default();
                (l.t(L::LoginRequired), format!("{version} {note}").trim().to_owned())
            }
            Some(ProviderSetup::Incompatible { reason }) => (l.t(L::IncompatibleCli), l.pick(reason).into_owned()),
            Some(ProviderSetup::Desktop { reason }) => (l.t(L::DesktopDetected), l.pick(reason).into_owned()),
            Some(ProviderSetup::Foreign { found, .. }) => (l.t(L::Foreign), l.pick(found).into_owned()),
            Some(ProviderSetup::Failed { reason }) => (l.t(L::CheckFailed), l.pick(reason).into_owned()),
            Some(ProviderSetup::Missing { searched, .. }) => (l.t(L::Missing), l.pick(searched).into_owned()),
            Some(ProviderSetup::Checking) => (l.t(L::Checking), String::new()),
            _ => (l.t(L::NoData), String::new()),
        };
        if provider == ProviderKind::Antigravity && !busy {
            if let Some(status) = self.sign_in.status(&QuotaScope { provider, target: target.clone(), login }, l) {
                title = status;
                reason = say("Antigravity CLI · ACP · Preview", "Antigravity CLI · ACP · Пробная версия").into();
            }
        }
        if let Some(ProviderSetup::Ready { version, executable, .. }) = result.filter(|_| entry.updated && entry.installer.is_some() && !busy) {
            let installed = entry.report.as_ref().filter(|r| &r.executable == executable).and_then(|r| r.installed.as_deref()).or(version.as_deref()).unwrap_or_default();
            reason = format!("{} · {installed} · {reason}", say("Installed and verified", "Установлено и проверено"));
        }
        if !busy && (self.installation.contains_key(&key) || matches!(self.hosts.get(target), Some(HostStatus::Lost { .. } | HostStatus::Idle))) {
            title = l.t(L::CheckFailed);
            reason = self.provider_summary(target, provider).0;
        }
        let recheck = say("Check again", "Проверить снова");
        let action = if busy || entry.pending.is_some() || !self.settings.enabled(provider) || entry.verifying { A::Disabled } else { A::Setting(Setting::CheckProvider) };
        let heading = match (provider, result) {
            (p, None | Some(ProviderSetup::Unknown)) if p.is_opencode() && self.settings.enabled(p) => {
                reason = say("Check the authenticated local server, events and models without sending a prompt.", "Проверьте доступ к локальному серверу, событиям и моделям без отправки запроса.").into();
                format!("{} · opencode", l.t(L::Setup))
            }
            (ProviderKind::Qwen, None | Some(ProviderSetup::Unknown)) if self.settings.enabled(provider) => {
                reason = say("Checks the local server and model configuration without sending a prompt.", "Проверка локального сервера и настроек модели без отправки сообщения.").into();
                format!("{} · qwen serve", l.t(L::Setup))
            }
            (ProviderKind::Antigravity, None | Some(ProviderSetup::Unknown)) if self.settings.enabled(provider) => {
                reason = say("Checks the CLI, ACP, sign-in and usage without sending a prompt.", "Проверка CLI, ACP, входа и лимитов без отправки сообщения.").into();
                format!("{} · Antigravity CLI", l.t(L::Setup))
            }
            (ProviderKind::Kimi, None | Some(ProviderSetup::Unknown)) if self.settings.enabled(provider) => {
                reason = say("Checks the CLI, sign-in and models without sending a prompt.", "Проверка CLI, входа и моделей без отправки сообщения.").into();
                format!("{} · kimi", l.t(L::Setup))
            }
            (ProviderKind::Acp(agent), None | Some(ProviderSetup::Unknown)) if self.settings.enabled(provider) => {
                reason = say("Checks CLI and models. May create an empty session.", "Проверка CLI и моделей может создать пустую сессию.").into();
                format!("{} · {}", l.t(L::Setup), agent.program())
            }
            _ => {
                let desktop = if entry.inventory.as_ref().is_some_and(|i| i.desktop) && !matches!(result, Some(ProviderSetup::Desktop { .. })) { format!(" · {}", l.t(L::DesktopDetected)) } else { String::new() };
                format!("{title} · {} · {time}{desktop}", l.target(target))
            }
        };
        let mut rows = vec![Item::new(heading, action).value(if busy { l.t(L::Checking) } else { recheck }).help(reason).decor(Decor::ProviderStatus(matches!(result, Some(ProviderSetup::Ready { .. })) && title == l.t(L::Ready)))];
        if provider == ProviderKind::Codex {
            if matches!(result, Some(ProviderSetup::Ready { version: Some(version), .. }) if syntra_core::maintenance::codex_supports_177(version)) {
                rows.push(
                    Item::new(say("Interactive questions", "Интерактивные вопросы"), A::Disabled)
                        .help(say("Syntra uses an experimental Codex CLI feature to ask questions outside plan mode.", "Для вопросов вне режима планирования Syntra использует экспериментальную функцию Codex CLI."))
                        .decor(Decor::Footnote),
                );
            }
            for (login, summary, detail) in &entry.deprecations {
                let scope = QuotaScope { provider, target: target.clone(), login: *login };
                if login.is_some() && !self.settings.logins.iter().any(|p| p.scope == scope) {
                    continue;
                }
                let mut title = say("Deprecated Codex setting or feature", "Устаревшая настройка или функция Codex").to_owned();
                if login.is_some() {
                    title.push_str(" · ");
                    title.push_str(&self.login_name(&scope));
                }
                let mut hint = l.pick(summary).into_owned();
                if let Some(detail) = detail {
                    hint.push('\n');
                    hint.push_str(&l.pick(detail));
                }
                rows.push(Item::new(title, A::Disabled).help(hint).decor(Decor::Footnote));
            }
        }
        let exe = match result {
            Some(ProviderSetup::Ready { executable, .. } | ProviderSetup::SignedOut { executable, .. }) => Some(executable.as_str()),
            _ => None,
        };
        let explicit = self.settings.provider_path(provider, target);
        if provider == ProviderKind::Qwen && (!busy || self.sign_in.provider_busy(provider)) {
            rows.extend(self.sign_in_rows(&QuotaScope { provider, target: target.clone(), login }));
        }
        if entry.installing() || entry.verifying || self.sign_in.provider_busy(provider) {
            return rows;
        }
        let installed = exe.is_some();
        let label = if installed && !provider.is_opencode() && provider != ProviderKind::Qwen { say("Change installation", "Изменить установку") } else { say("Advanced", "Дополнительно") };
        rows.push(Item::new(label, A::Setting(Setting::ProviderDiagnostics)).value(if entry.details { say("Hide details", "Скрыть подробности") } else { say("Details", "Подробнее") }));
        if entry.details {
            if provider.is_opencode() {
                rows.push(self.opencode_server_picker());
            }
            if provider == ProviderKind::Qwen {
                rows.push(self.qwen_daemon_picker());
            }
            if let Some(path) = explicit.or(exe) {
                let label = if explicit.is_some() { say("Selected executable", "Выбранный файл") } else { say("Executable", "Исполняемый файл") };
                let mut item = Item::new(label, A::CopyCommand(path.to_owned())).help(path).value(l.t(L::Copy)).decor(Decor::Footnote);
                if explicit.is_some() {
                    item.action = A::Setting(Setting::ClearProgram);
                    item = item.value(say("Use automatic detection", "Искать автоматически"));
                }
                rows.push(item);
            }
            if target.is_local() {
                if installed || provider != ProviderKind::ZCode {
                    rows.push(self.executable_row(provider));
                }
            } else if matches!(provider, ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi | ProviderKind::Acp(AcpAgent::OpenCode)) {
                rows.push(Item::new(l.t(L::WslProgram), A::Open(Panel::WslProgram(provider, target.clone()))).value(say("Edit…", "Изменить…")));
            }
            if let Some(ProviderSetup::SignedOut { executable, command, .. }) = result.filter(|_| provider != ProviderKind::ZCode && !provider.device_login()) {
                rows.push(self.login_item(target, provider, executable, command));
            }
            if provider.is_opencode() {
                rows.extend(self.opencode_inventory_rows(&QuotaScope { provider, target: target.clone(), login }));
            } else if provider == ProviderKind::Qwen {
                rows.extend(self.qwen_inventory_rows(&QuotaScope { provider, target: target.clone(), login }));
            }
            if let Some(info) = entry.inventory.as_ref() {
                let paths = info.locations.iter().map(|(path, found)| format!("{}  {path}", if *found { "✓" } else { "—" })).collect::<Vec<_>>().join("\n");
                let report = format!("{title} · {time}\n{}\n{paths}", exe.unwrap_or_default());
                rows.push(Item::new(say("Checked locations", "Где искали"), A::CopyCommand(report)).help(paths).value(l.t(L::Copy)).decor(Decor::Footnote));
            }
        }
        rows
    }

    fn executable_row(&self, provider: ProviderKind) -> Item {
        let (name, value) = if self.lang().0 { ("Выбрать исполняемый файл…", "Обзор…") } else { ("Choose executable…", "Browse…") };
        Item::new(name, A::ConfigureProvider(provider, false)).value(value)
    }

    pub(super) fn installation_rows(&self, provider: ProviderKind, target: &Target) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let empty = Entry::default();
        let entry = self.maintenance.0.get(&(provider, target.clone())).unwrap_or(&empty);
        let mut rows = Vec::new();
        let busy = entry.installing() || entry.verifying;
        let mut recovery = self.npm_recovery(provider, target);
        let recovering = recovery.is_some();
        let current = self.setup.get(&(provider, target.clone(), None));
        if !entry.expanded && entry.installer.is_none() || entry.updating() {
            let fresh = self.can_install(provider, target) && provider != ProviderKind::ZCode;
            if (provider == ProviderKind::ZCode || provider.is_opencode()) && !matches!(current, Some(ProviderSetup::Ready { .. } | ProviderSetup::SignedOut { .. })) {
                self.install_rows(&mut rows, provider, target, None);
                if entry.waiting {
                    rows.push(Item::new(say("Waiting for installation", "Ожидание установки"), A::Disabled).help(say("Return here after installation to check the CLI.", "После установки вернитесь для проверки CLI.")));
                }
                let absent = matches!(current, Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Foreign { .. }));
                if let Some(url) = desktop_url(provider).filter(|_| target.is_local() && absent) {
                    rows.push(Item::new(say("Get ZCode…", "Скачать ZCode…"), A::ConfigureProvider(provider, true)).value(say("Open website ↗", "Открыть сайт ↗")).help(url));
                }
                if target.is_local() {
                    rows.push(self.executable_row(provider));
                }
            }
            if fresh {
                rows.push(Item::new(format!("{} {}", say("Install", "Установить"), provider.display_name()), A::Setting(Setting::ExpandInstall)).value(say("Install", "Установить")));
            }
            if recovering || !fresh && (entry.report.is_some() || matches!(current, Some(ProviderSetup::Ready { .. } | ProviderSetup::SignedOut { .. })) || provider != ProviderKind::ZCode && !entry.inspecting) {
                rows.push(self.application_row(provider, target));
            }
            rows.extend(recovery);
            return rows;
        }
        let windows = cfg!(windows) && target.is_local();
        let mut selected = None;
        if !busy && entry.expanded {
            for method in Installer::ALL {
                if method.command(provider, windows).is_none() {
                    continue;
                }
                let (name, requirement) = match method {
                    Installer::Official if provider == ProviderKind::Antigravity => (say("Official installer", "Официальный установщик"), if windows { r"PowerShell · %LOCALAPPDATA%\agy\bin\agy.exe" } else { "bash + curl · ~/.local/bin/agy" }),
                    Installer::Official if windows => (say("Official installer", "Официальный установщик"), say("PowerShell · Download and run the vendor’s CLI installer", "PowerShell · Загрузить и запустить установщик CLI разработчика")),
                    Installer::Official => (say("Official installer", "Официальный установщик"), say("bash + curl · Install the vendor’s CLI for this user", "bash и curl · Установить CLI разработчика для текущего пользователя")),
                    Installer::WinGet => ("WinGet", say("App Installer · Install the CLI package from WinGet", "Установщик приложений · Получить пакет CLI из WinGet")),
                    Installer::Npm if provider == ProviderKind::Qwen => ("npm", say("Node.js 22+, npm < 12 · Install @qwen-code/qwen-code for this user", "Node.js 22+, npm < 12 · Установить @qwen-code/qwen-code для этого пользователя")),
                    Installer::Npm if provider == ProviderKind::Kimi => ("npm", say("Node.js 24.15+, npm < 12 · Install @moonshot-ai/kimi-code for this user", "Node.js 24.15+, npm < 12 · Установить @moonshot-ai/kimi-code для этого пользователя")),
                    Installer::Npm => ("npm", say("Node.js 18+, npm < 12 · Install in the user prefix with the public registry", "Node.js 18+, npm < 12 · Установить для пользователя из публичного реестра")),
                };
                let preview = entry.inventory.as_ref().and_then(|i| i.commands.iter().find(|(k, _)| *k == method)).filter(|_| method != Installer::Npm || !recovering);
                let checked = !entry.website && entry.choice == Some(method);
                if checked {
                    selected = preview;
                }
                let action = if preview.is_some() && !busy && !entry.inspecting { A::Setting(Setting::SelectInstaller(Some(method))) } else { A::Disabled };
                let state = if entry.inventory.is_none() && entry.failure.is_none() { l.t(L::Checking) } else { say("Unavailable", "Недоступно") };
                let description = if preview.is_none() { format!("{state} · {requirement}") } else { requirement.to_owned() };
                let mut row = Item::new(name, action).help(description).decor(Decor::InstallRadio);
                row.checked = Some(checked);
                rows.push(row);
            }
            rows.extend(recovery.take());
            let website = desktop_url(provider).filter(|_| target.is_local());
            let mut row = Item::new(say("Desktop app · Official website", "Приложение · Официальный сайт"), if website.is_some() && !busy { A::Setting(Setting::SelectInstaller(None)) } else { A::Disabled })
                .help(if target.is_local() {
                    say("Opens the vendor’s website. CLI availability is checked separately.", "Откроется сайт разработчика. Доступность CLI проверяется отдельно.")
                } else {
                    say("Host only · Switch to Local", "Только на основном компьютере · Выберите локальную среду")
                })
                .decor(Decor::InstallRadio);
            row.checked = Some(entry.website);
            if !provider.is_opencode() && !matches!(provider, ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi) {
                rows.push(row);
            }
        }
        if busy || entry.installer.is_some() && (!entry.updated || entry.details) {
            let elapsed = if busy { entry.began.map(|start| start.elapsed()).unwrap_or_default() } else { entry.elapsed };
            let needs_login = matches!(current, Some(ProviderSetup::SignedOut { .. }));
            let last = entry.events.last().copied();
            let success = matches!(last, Some(InstallProgress::Exit(Some(0))));
            let stage = if entry.cancelling {
                say("Cancelling…", "Остановка…")
            } else if entry.verifying {
                say("Verifying protocol…", "Проверка протокола…")
            } else if busy && success {
                say("Verifying CLI…", "Проверка CLI…")
            } else if busy && matches!(last, Some(InstallProgress::Downloading)) {
                say("Downloading…", "Загрузка…")
            } else if busy && last.is_some() {
                say("Installing…", "Установка…")
            } else if busy {
                say("Preparing…", "Подготовка…")
            } else if needs_login {
                l.t(L::SignedOut)
            } else if entry.updated {
                l.t(L::Ready)
            } else {
                l.t(L::CheckFailed)
            };
            let detail = if needs_login {
                say("CLI installed. Sign in, then check again.", "CLI установлен. Войдите в аккаунт и проверьте снова.").into()
            } else if let Some(error) = entry.failure {
                let status = self.application_row(provider, target).detail;
                let code = match error {
                    MaintenanceFailure::Install(InstallError::Launch(code)) => format!("{} {}", say("Launch error", "Ошибка запуска"), code.map_or_else(|| "—".into(), |v| v.to_string())),
                    MaintenanceFailure::Install(InstallError::Failed { code: Some(code), .. }) => progress_text(InstallProgress::Exit(Some(code)), l.0),
                    MaintenanceFailure::Verification => say("Verification failed", "Проверка не пройдена").into(),
                    _ => String::new(),
                };
                if code.is_empty() {
                    status
                } else {
                    format!("{code} · {status}")
                }
            } else if entry.updated || entry.verifying {
                let version = entry.report.as_ref().and_then(|r| r.installed.as_deref()).unwrap_or("—");
                if let Some(exit @ InstallProgress::Exit(_)) = last {
                    format!("{} · {version}", progress_text(exit, l.0))
                } else {
                    version.into()
                }
            } else if let Some(event) = last {
                progress_text(event, l.0)
            } else {
                self.install_target(target)
            };
            let installer = match entry.installer {
                Some(Installer::WinGet) => "WinGet",
                Some(Installer::Npm) => "npm",
                _ => say("Official installer", "Официальный установщик"),
            };
            let complete = entry.updated && !busy;
            let name = if complete { say("Installation log", "Журнал установки") } else { stage };
            let heading = format!("{name} · {installer} · {} {}", l.decimal(elapsed.as_secs_f64()), say("s", "с"));
            rows.push(Item::new(heading, A::Setting(Setting::InstallLog)).help(if complete { "" } else { detail.as_str() }).value(if entry.logs { say("Hide log", "Скрыть журнал") } else { say("Show log", "Показать журнал") }));
            if entry.logs {
                let mut log = vec![say("Preparing", "Подготовка").to_owned()];
                log.extend(entry.events.iter().zip(&entry.timestamps).map(|(event, stamp)| format!("+{} {}  {}", l.fixed_decimal(stamp.as_secs_f64()), say("s", "с"), progress_text(*event, l.0))));
                if success {
                    log.push(say("Verifying", "Проверка").into());
                }
                if !busy {
                    log.push(format!("{stage} · {detail}"));
                }
                let details = log.join("\n");
                rows.push(Item::new(say("Installation log", "Журнал установки"), A::CopyCommand(details.clone())).help(details).value(l.t(L::Copy)).decor(Decor::InstallLog));
            }
        }
        if busy {
            if let Some((request, Stage::Install)) = entry.pending.filter(|_| entry.installer.is_some()) {
                rows.push(Item::new(say("Cancel installation", "Отменить установку"), if entry.cancelling { A::Disabled } else { A::Setting(Setting::CancelInstall(provider, request)) }).value(l.t(L::Cancel)));
            }
            return rows;
        }
        if !entry.expanded {
            rows.extend(recovery.take());
            if matches!(current, Some(ProviderSetup::Ready { .. })) && (!entry.updated || entry.details) {
                rows.push(self.application_row(provider, target));
            }
            return rows;
        }
        if entry.waiting {
            rows.push(Item::new(say("Waiting for installation", "Ожидание установки"), A::Disabled).help(say("Return here after installation to check the CLI.", "После установки вернитесь для проверки CLI.")));
        }
        if entry.website {
            if let Some(url) = desktop_url(provider).filter(|_| target.is_local()) {
                let title = say("Open official website ↗", "Открыть официальный сайт ↗");
                rows.push(Item::new(title, A::ConfigureProvider(provider, true)).value(title).help(url));
            }
        } else if let Some((_, preview)) = selected.filter(|_| self.can_install(provider, target)) {
            let role = if windows { "PowerShell" } else { "bash" };
            rows.push(Item::new(format!("{} · {role}", self.install_target(target)), A::CopyCommand(preview.clone())).help(preview).value(l.t(L::Copy)).decor(Decor::InstallCommand));
            if let Some(effect) = entry.choice.and_then(|method| method.side_effect(provider, windows)) {
                rows.push(Item::new(say("Also changes this PC", "Также изменит на этом ПК"), A::Disabled).help(l.pick(effect)).decor(Decor::Warning));
            }
            let title = if entry.failure.is_some() { say("Retry and verify", "Повторить и проверить") } else { say("Install and verify", "Установить и проверить") };
            rows.push(Item::new(title, A::Setting(Setting::ConfirmInstall)).value(title));
        }
        rows.push(Item::new(if entry.updated { say("Done", "Готово") } else { l.t(L::Cancel) }, A::Setting(Setting::DismissInstall)).value(if entry.updated { say("Done", "Готово") } else { l.t(L::Cancel) }));
        rows
    }

    pub(super) fn application_row(&self, provider: ProviderKind, target: &Target) -> Item {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let empty = Entry::default();
        let entry = self.maintenance.0.get(&(provider, target.clone())).unwrap_or(&empty);
        let report = entry.report.as_deref();
        let installed = match report {
            Some(info) => info.installed.as_deref(),
            None => match self.setup.get(&(provider, target.clone(), None)) {
                Some(ProviderSetup::Ready { version, .. }) if entry.failure.is_none() && provider != ProviderKind::ZCode => version.as_deref().filter(|v| v.len() <= 32 && !v.chars().any(char::is_control)),
                _ => None,
            },
        };
        let name = format!("{} · {}", provider.label(), say("CLI version", "Версия CLI"));
        let mut detail = vec![l.target(target)];
        if let Some(version) = installed {
            detail.push(version.to_owned());
            if provider.cli_below_minimum(version) {
                let minimum = provider.cli_support().minimum;
                detail.push(if l.0 { format!("Нужна версия {minimum} или новее. Часть функций может быть недоступна.") } else { format!("Requires {minimum} or newer. Some features may be unavailable.") });
            }
        }
        if let Some(info) = report {
            if let Some(latest) = info.latest.as_ref().filter(|v| info.available() && info.ticket.is_none() && !provider.cli_below_minimum(v)) {
                detail.push(format!("{} {latest}", say("Available", "Доступно")));
            }
            match info.method {
                Method::Npm => detail.push("npm".into()),
                Method::Native => detail.push(say("Native installer", "Установщик").into()),
                Method::Other => {}
            }
            if let Some(channel) = &info.channel {
                if channel != "latest" {
                    detail.push(channel.clone());
                }
            }
        }
        if let Some((request, stage)) = entry.pending.filter(|_| !entry.inspecting) {
            if entry.installer.is_some() {
                let title = if entry.cancelling {
                    say("Stopping…", "Остановка…")
                } else if entry.events.is_empty() {
                    say("Preparing…", "Подготовка…")
                } else {
                    say("Installing and checking CLI…", "Установка и проверка CLI…")
                };
                let help = say("Cancellation may leave files or external installers running. Recheck before retrying.", "При отмене могут остаться файлы или внешний установщик. Проверьте CLI перед повтором.");
                let action = if entry.cancelling { A::Disabled } else { A::Setting(Setting::CancelInstall(provider, request)) };
                return Item::new(title, action).help(format!("{} · {help}", self.install_target(target))).value(l.t(L::Cancel));
            }
            if stage == Stage::Download {
                detail.push(say("Downloading npm packages…", "Загрузка пакетов npm…").into());
                return Item::new(name, A::Setting(Setting::CancelDownload(request))).help(detail.join(" · ")).value(say("Cancel", "Отменить"));
            }
            let status = if stage == Stage::Install { say("Updating…", "Обновление…") } else { say("Checking…", "Проверка…") };
            return Item::new(name, A::Disabled).help(detail.join(" · ")).value(status);
        }
        let check = A::Setting(Setting::CheckVersion(provider));
        let (mut action, label) = if let Some(ticket) = self.maintenance.ticket(provider, target) {
            let button = if ticket.method == Method::Native {
                detail.push(format!("{} {}", say("Expected version", "Ожидаемая версия"), ticket.latest));
                say("Update", "Обновить").into()
            } else {
                format!("{} {}", say("Update to", "Обновить до"), ticket.latest)
            };
            (A::Setting(Setting::Menu(Select::Provider(FieldKind::Application(provider)))), button)
        } else {
            (check, say("Check for updates", "Проверить обновления").into())
        };
        if entry.inspecting {
            action = A::Disabled;
        }
        let status = if let Some(error) = entry.failure {
            use MaintenanceFailure::*;
            match error {
                Install(InstallError::Launch(_)) => say("Could not launch installer. Check permissions and the executable.", "Не удалось запустить установщик. Проверьте права и путь."),
                Install(InstallError::Changed) => say("Installer changed. Check again before installing.", "Установщик изменился. Перед установкой проверьте снова."),
                Install(InstallError::TimedOut) => say("Installer timed out. Check network and permissions.", "Истекло время установки. Проверьте сеть и права."),
                Install(InstallError::Failed { cause, .. }) => match cause {
                    InstallCause::Network => say("Network error. Check connection and proxy.", "Ошибка сети. Проверьте соединение и прокси."),
                    InstallCause::Elevation => say("Administrator approval required. Run the reviewed command manually.", "Нужны права администратора. Выполните проверенную команду вручную."),
                    InstallCause::Cancelled => say("Installation cancelled.", "Установка отменена."),
                    InstallCause::Tool => say("Required tool missing. Choose another method.", "Утилита не найдена. Выберите другой способ."),
                    InstallCause::Unknown => say("Installer exited with an error. Check logs or choose another method.", "Установщик завершился с ошибкой. Проверьте журнал или выберите другой способ."),
                },
                InUse => say("Provider in use. Close active sessions first.", "Провайдер используется. Завершите активные сеансы."),
                Busy => say("Another operation is in progress. Try again shortly.", "Идёт другая операция. Повторите позже."),
                Environment => say("Check the environment connection", "Проверьте подключение к среде"),
                Missing if self.settings.npm_repairs.iter().any(|r| r.provider == provider && &r.target == target) => say("CLI not found. Use the recovery command below.", "CLI не найден. Используйте команду восстановления ниже."),
                Missing => say("CLI not found. Check PATH in this environment.", "CLI не найден. Проверьте PATH в этой среде."),
                Permission => say("Access denied. Check installation permissions.", "Нет доступа. Проверьте права на установку."),
                Unsupported => say("Use the installer for this environment", "Используйте установщик для этой среды"),
                Installer => say("Installer unavailable. Check prerequisites or choose another method.", "Установщик недоступен. Проверьте требования или выберите другой способ."),
                Verification => say("Installation not confirmed. Check permissions, network and PATH before retrying.", "Установка не подтверждена. Перед повтором проверьте права, сеть и PATH."),
                AlreadyInstalled => say("CLI already present. Rechecking availability.", "CLI уже установлен. Проверяем доступность."),
                Cancelled => say("Cancelled. Check CLI before retrying.", "Отменено. Проверьте CLI перед повтором."),
                Interrupted => say("Could not verify the version. Check again.", "Версия не подтверждена. Повторите проверку."),
            }
        } else if let Some(info) = report {
            match &info.issue {
                Some(Issue::Version) => say("Unknown version. Check the CLI installation.", "Версия неизвестна. Проверьте установку CLI."),
                Some(Issue::Network) => say("Cannot check releases. Check your connection.", "Выпуски недоступны. Проверьте соединение."),
                Some(Issue::Channel) => say("Check your release channel in the CLI", "Проверьте канал обновлений в CLI"),
                Some(Issue::Manual) => say("Update with the original package manager or installer", "Обновите через исходный менеджер пакетов или установщик"),
                Some(Issue::Changed) => say("Installation or release changed. Check again.", "Установка или выпуск изменились. Проверьте ещё раз."),
                Some(Issue::Update) => say("Update failed. Check access and package manager.", "Сбой обновления. Проверьте права и менеджер пакетов."),
                Some(Issue::NpmDownload) => say("npm download failed. Installation did not start.", "Не удалось загрузить пакеты npm. Установка не началась."),
                Some(Issue::NpmTimeout { .. }) => say("npm timed out. If the CLI is broken, use the recovery command below.", "Время установки npm истекло. Если CLI не запускается, используйте команду восстановления ниже."),
                Some(Issue::NpmInterrupted { .. }) => say("CLI unavailable after npm install. Use the recovery command below.", "После установки npm CLI недоступен. Используйте команду восстановления ниже."),
                Some(Issue::Verification) => say("Update not verified. Check the CLI installation.", "Обновление не подтверждено. Проверьте установку CLI."),
                None if entry.updated && entry.installer.is_some() => say("Installed and verified", "Установлено и проверено"),
                None if entry.updated => say("Updated", "Обновлено"),
                None if info.requires_update(provider) || info.latest.is_none() => "",
                None if info.available() => say("Update available", "Доступно обновление"),
                None if info.latest == info.installed => say("Up to date", "Последняя версия"),
                None => say("Installed version is newer", "Установленная версия новее"),
            }
        } else if installed.is_none() {
            say("Version not checked", "Версия не проверена")
        } else {
            ""
        };
        if !status.is_empty() {
            detail.push(status.into());
        }
        Item::new(name, action).help(detail.join(" · ")).value(&label)
    }
}
