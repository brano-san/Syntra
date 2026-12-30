use super::*;
use crate::effect::MaintenanceFailure;
use syntra_core::maintenance::{Issue, Method, NpmRepair, Report, Ticket};

#[derive(Default)]
pub(in crate::app) struct Applications(HashMap<(ProviderKind, Target), Entry>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Check,
    Download,
    Install,
}

#[derive(Default)]
struct Entry {
    pending: Option<(u64, Stage)>,
    report: Option<Box<Report>>,
    failure: Option<MaintenanceFailure>,
    updated: bool,
    checked: Option<Instant>,
}

impl Applications {
    pub(super) fn expire(&mut self) {
        self.0.retain(|_, entry| entry.pending.is_some() || entry.checked.is_some_and(|then| then.elapsed() < Duration::from_secs(24 * 3600)));
    }

    pub(in crate::app) fn installing(&self) -> bool {
        self.0.values().any(|e| matches!(e.pending, Some((_, Stage::Install))))
    }

    pub(super) fn ticket(&self, provider: ProviderKind, target: &Target) -> Option<&Ticket> {
        let entry = self.0.get(&(provider, target.clone()))?;
        entry.pending.is_none().then_some(())?;
        let report = entry.report.as_ref()?;
        report.available().then_some(())?;
        report.ticket.as_ref()
    }
}

impl App {
    pub(in crate::app) fn finish_maintenance(&mut self, request: u64, result: Result<Box<Report>, MaintenanceFailure>) {
        let Some(((provider, target), entry)) = self.maintenance.0.iter_mut().find(|(_, e)| e.pending.is_some_and(|(id, _)| id == request)) else { return };
        let (provider, target) = (*provider, target.clone());
        let installing = matches!(entry.pending.take(), Some((_, Stage::Install)));
        match result {
            Ok(report) => {
                entry.checked = Some(Instant::now());
                entry.updated = installing && report.issue.is_none();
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
                if !matches!(failure, MaintenanceFailure::InUse | MaintenanceFailure::Busy) {
                    entry.report = None;
                }
                entry.failure = Some(failure);
                if installing && matches!(failure, MaintenanceFailure::InUse | MaintenanceFailure::Busy) {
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
        self.remember_repair(NpmRepair { provider, target: target.clone(), prefix, version: ticket.latest.clone() });
        self.effects.push(Effect::Maintain { request, target, provider, install: Some(Box::new(ticket)) });
    }

    pub(super) fn cancel_npm_download(&mut self, request: u64) {
        if let Some(entry) = self.maintenance.0.values_mut().find(|e| e.pending == Some((request, Stage::Download))) {
            entry.pending = None;
            self.effects.push(Effect::CancelNpmDownload(request));
        }
    }

    fn installing_provider(&self, provider: ProviderKind, target: &Target) -> bool {
        self.maintenance.0.get(&(provider, target.clone())).is_some_and(|entry| matches!(entry.pending, Some((_, Stage::Install))))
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

    pub(super) fn maintain_provider(&mut self, provider: ProviderKind, install: Option<Box<Ticket>>) {
        let target = self.settings_target();
        if !self.settings.enabled(provider) || install.as_deref().is_some_and(|t| self.maintenance.ticket(provider, &target) != Some(t)) {
            return;
        }
        self.maintenance.0.retain(|(_, t), e| e.pending.is_some() || self.targets.contains(t) || t.is_local());
        let entry = self.maintenance.0.entry((provider, target.clone())).or_default();
        if entry.pending.is_some() {
            return;
        }
        let request = token();
        entry.failure = None;
        entry.updated = false;
        match install {
            Some(ticket) if ticket.method == Method::Npm => {
                entry.pending = Some((request, Stage::Download));
                self.effects.push(Effect::DownloadNpm { request, target, ticket });
            }
            install => {
                entry.pending = Some((request, if install.is_some() { Stage::Install } else { Stage::Check }));
                self.effects.push(Effect::Maintain { request, target, provider, install });
            }
        }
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
                Some(ProviderSetup::Ready { version, .. }) if entry.failure.is_none() => version.as_deref().filter(|v| v.len() <= 32 && !v.chars().any(char::is_control)),
                _ => None,
            },
        };
        let name = format!("{} · {}", provider.label(), say("CLI version", "Версия CLI"));
        let mut detail = vec![l.target(target)];
        if let Some(version) = installed {
            detail.push(version.to_owned());
        }
        if let Some(info) = report {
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
        if let Some((request, stage)) = entry.pending {
            if stage == Stage::Download {
                detail.push(say("Downloading npm packages…", "Загрузка пакетов npm…").into());
                return Item::new(name, A::Setting(Setting::CancelDownload(request))).help(detail.join(" · ")).value(say("Cancel", "Отменить"));
            }
            let status = if stage == Stage::Install { say("Updating…", "Обновление…") } else { say("Checking…", "Проверка…") };
            return Item::new(name, A::Disabled).help(detail.join(" · ")).value(status);
        }
        let check = A::Setting(Setting::CheckVersion(provider));
        let (action, label) = if let Some(ticket) = self.maintenance.ticket(provider, target) {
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
        let status = if let Some(error) = entry.failure {
            use MaintenanceFailure::*;
            match error {
                InUse => say("Provider in use. Close active sessions first.", "Провайдер используется. Завершите активные сеансы."),
                Busy => say("Another operation is in progress. Try again shortly.", "Идёт другая операция. Повторите позже."),
                Environment => say("Check the environment connection", "Проверьте подключение к среде"),
                Missing if self.settings.npm_repairs.iter().any(|r| r.provider == provider && &r.target == target) => say("CLI not found. Use the recovery command below.", "CLI не найден. Используйте команду восстановления ниже."),
                Missing => say("CLI not found. Check PATH in this environment.", "CLI не найден. Проверьте PATH в этой среде."),
                Permission => say("Access denied. Check installation permissions.", "Нет доступа. Проверьте права на установку."),
                Unsupported => say("Use the installer for this environment", "Используйте установщик для этой среды"),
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
                None if entry.updated => say("Updated", "Обновлено"),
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
