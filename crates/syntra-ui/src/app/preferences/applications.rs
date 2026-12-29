use super::*;
use crate::effect::MaintenanceFailure;
use syntra_core::maintenance::{Installer, Issue, Method, Operation, Report, Ticket};

#[derive(Default)]
pub(in crate::app) struct Applications(HashMap<(ProviderKind, Target), Entry>);

#[derive(Default)]
struct Entry {
    pending: Option<(u64, bool)>,
    report: Option<Box<Report>>,
    failure: Option<MaintenanceFailure>,
    updated: bool,
    installer: Option<Installer>,
    cancelling: bool,
    checked: Option<Instant>,
}

impl Applications {
    pub(super) fn expire(&mut self) {
        self.0.retain(|_, entry| entry.pending.is_some() || entry.checked.is_some_and(|then| then.elapsed() < Duration::from_secs(24 * 3600)));
    }

    pub(in crate::app) fn installing(&self) -> bool {
        self.0.values().any(|e| e.pending.is_some_and(|(_, install)| install))
    }

    pub(in crate::app) fn finished(&mut self, request: u64, result: Result<Box<Report>, MaintenanceFailure>) {
        let Some(entry) = self.0.values_mut().find(|e| e.pending.is_some_and(|(id, _)| id == request)) else { return };
        let installing = entry.pending.take().is_some_and(|(_, install)| install);
        entry.cancelling = false;
        entry.checked = Some(Instant::now());
        match result {
            Ok(report) => {
                entry.updated = installing && report.issue.is_none();
                entry.report = Some(report);
                entry.failure = None;
            }
            Err(failure) => {
                if !matches!(failure, MaintenanceFailure::InUse | MaintenanceFailure::Busy) {
                    entry.report = None;
                }
                entry.failure = Some(failure);
            }
        }
    }

    pub(super) fn problem(&self, provider: ProviderKind, target: &Target) -> bool {
        self.0.get(&(provider, target.clone())).is_some_and(|entry| entry.failure.is_some())
    }

    pub(super) fn provider_busy(&self, provider: ProviderKind) -> bool {
        self.0.iter().any(|((p, _), entry)| *p == provider && entry.pending.is_some_and(|(_, install)| install))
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
    pub(super) fn can_install(&self, provider: ProviderKind, target: &Target) -> bool {
        if provider.is_acp() || !self.settings.enabled(provider) || !target.is_local() && !self.targets.contains(target) {
            return false;
        }
        let entry = self.maintenance.0.get(&(provider, target.clone()));
        if entry.is_some_and(|e| e.pending.is_some() || e.updated) {
            return false;
        }
        matches!(self.setup.get(&(provider, target.clone(), None)), Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Foreign { .. })) || entry.is_some_and(|e| e.failure == Some(MaintenanceFailure::Missing))
    }

    pub(super) fn install_target(&self, target: &Target) -> String {
        if target.is_local() {
            format!("{} · {}", self.lang().target(target), if cfg!(windows) { "Windows" } else { "Linux" })
        } else {
            self.lang().target(target)
        }
    }

    pub(super) fn installation_rows(&self, provider: ProviderKind, target: &Target, installer: Installer) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let windows = cfg!(windows) && target.is_local();
        let mut rows = vec![Item::new(l.t(L::Cancel), A::Setting(Setting::Return))];
        let command = installer.command(provider, windows);
        if self.settings_target() != *target || !self.can_install(provider, target) || command.is_none() {
            rows.push(Item::new(say("Environment or CLI changed. Check again.", "Среда или CLI изменились. Повторите проверку."), A::Disabled));
            return rows;
        }
        let requirements = match installer {
            Installer::Official if windows => say("PowerShell downloads and runs the provider’s installation script.", "PowerShell скачает и запустит скрипт установки провайдера."),
            Installer::Official => say("Requires bash and curl. Downloads and runs the provider’s installation script.", "Нужны bash и curl. Скрипт провайдера будет скачан и запущен."),
            Installer::WinGet => {
                say("Requires App Installer. If agreements or permissions are required, run the command manually in this environment.", "Нужен Установщик приложений. Если требуется согласие с условиями или разрешение, запустите команду вручную в этой среде.")
            }
            Installer::Npm => {
                say("Requires Node.js 18+, npm below 12 and optional dependencies. Uses the public npm registry and a per-user prefix.", "Нужны Node.js 18+, npm ниже 12 и дополнительные зависимости. Используются публичный реестр npm и каталог пользователя.")
            }
        };
        let mut text = command.unwrap_or_default().to_owned();
        if installer == Installer::Npm {
            text.push_str(if windows { r#" --prefix "$env:APPDATA\npm""# } else { " --prefix ~/.local" });
            if provider == ProviderKind::Codex {
                text.push_str(" --ignore-scripts");
            }
        }
        rows.push(Item::new(format!("{} · {}", provider.display_name(), self.install_target(target)), A::Disabled).help(requirements).decor(Decor::Footnote));
        rows.push(Item::new(say("Command", "Команда"), A::Disabled).help(text).decor(Decor::Footnote));
        rows.push(Item::new(say("Install and verify CLI", "Установить и проверить CLI"), A::Setting(Setting::ConfirmInstall)).value(say("Install", "Установить")));
        rows
    }

    pub(super) fn confirm_install(&mut self) {
        let Route::Install(provider, ref target, installer) = self.preferences.route else { return };
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) || !self.installation_rows(provider, target, installer).iter().any(|i| i.action == A::Setting(Setting::ConfirmInstall)) {
            return;
        }
        self.maintain_provider(provider, Some(Operation::Install(installer)));
        self.settings_back();
    }

    pub(super) fn cancel_install(&mut self, provider: ProviderKind, request: u64) {
        let target = self.settings_target();
        let Some(entry) = self.maintenance.0.get_mut(&(provider, target.clone())) else { return };
        if entry.pending == Some((request, true)) && entry.installer.is_some() && !entry.cancelling {
            entry.cancelling = true;
            self.effects.push(Effect::Maintain { request, target, provider, install: Some(Operation::Cancel) });
        }
    }

    pub(super) fn maintain_provider(&mut self, provider: ProviderKind, install: Option<Operation>) {
        let target = self.settings_target();
        if !self.settings.enabled(provider) {
            return;
        }
        match &install {
            Some(Operation::Update(ticket)) if self.maintenance.ticket(provider, &target) != Some(ticket) => return,
            Some(Operation::Install(_)) if !self.can_install(provider, &target) => return,
            Some(Operation::Cancel) => return,
            _ => {}
        }
        self.maintenance.0.retain(|(_, t), e| e.pending.is_some() || self.targets.contains(t) || t.is_local());
        let entry = self.maintenance.0.entry((provider, target.clone())).or_default();
        if entry.pending.is_some() {
            return;
        }
        let request = token();
        entry.pending = Some((request, install.is_some()));
        entry.failure = None;
        entry.installer = if let Some(Operation::Install(installer)) = install { Some(installer) } else { None };
        entry.updated = false;
        self.effects.push(Effect::Maintain { request, target, provider, install });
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
        if let Some((request, install)) = entry.pending {
            if entry.installer.is_some() {
                let title = if entry.cancelling { say("Stopping…", "Остановка…") } else { say("Installing and checking CLI…", "Установка и проверка CLI…") };
                let help = say("Cancellation may leave files or external installers running. Recheck before retrying.", "При отмене могут остаться файлы или внешний установщик. Проверьте CLI перед повтором.");
                let action = if entry.cancelling { A::Disabled } else { A::Setting(Setting::CancelInstall(provider, request)) };
                return Item::new(title, action).help(format!("{} · {help}", self.install_target(target))).value(l.t(L::Cancel));
            }
            let status = if install { say("Updating…", "Обновление…") } else { say("Checking…", "Проверка…") };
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
            match info.issue {
                Some(Issue::Version) => say("Unknown version. Check the CLI installation.", "Версия неизвестна. Проверьте установку CLI."),
                Some(Issue::Network) => say("Cannot check releases. Check your connection.", "Выпуски недоступны. Проверьте соединение."),
                Some(Issue::Channel) => say("Check your release channel in the CLI", "Проверьте канал обновлений в CLI"),
                Some(Issue::Manual) => say("Update with the original package manager or installer", "Обновите через исходный менеджер пакетов или установщик"),
                Some(Issue::Changed) => say("Installation or release changed. Check again.", "Установка или выпуск изменились. Проверьте ещё раз."),
                Some(Issue::Update) => say("Update failed. Check access and package manager.", "Сбой обновления. Проверьте права и менеджер пакетов."),
                Some(Issue::Verification) => say("Update not verified. Check the CLI installation.", "Обновление не подтверждено. Проверьте установку CLI."),
                None if entry.updated && entry.installer.is_some() => say("Installed and verified", "Установлено и проверено"),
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
