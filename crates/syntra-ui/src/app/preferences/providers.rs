use super::*;
use syntra_core::maintenance::{Installer, Operation};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum FieldKind {
    Preferred,
    Application(ProviderKind),
    Installer(ProviderKind),
    Environment,
    Access,
    Model(ProviderKind),
    Effort(ProviderKind),
}

#[derive(Clone, PartialEq)]
pub(super) enum Value {
    Preferred(ProviderKind),
    NewInstall(Target, Installer),
    Install(Target, Box<syntra_core::maintenance::Ticket>),
    Check,
    NoAction,
    Environment(Target),
    Access(DefaultAccess),
    Model(DefaultModel),
    Retry(ProviderKind),
    Effort(Option<String>),
}

fn picker(field: FieldKind, name: impl Into<String>, value: &str, detail: impl Into<String>) -> Item {
    Item::new(name, A::Setting(Setting::Menu(Select::Provider(field)))).value(value).help(detail)
}

impl App {
    pub(super) fn settings_target(&self) -> Target {
        self.preferences.environment.clone().or_else(|| self.current().and_then(|id| self.chats.get(&id)).map(|c| c.meta.root.target.clone())).unwrap_or(Target::Local)
    }

    fn settings_models(&self, provider: ProviderKind) -> &[ModelInfo] {
        if matches!(self.hosts.get(&self.settings_target()), Some(HostStatus::Lost { .. } | HostStatus::Idle | HostStatus::Connecting)) {
            return &[];
        }
        match self.setup.get(&(provider, self.settings_target(), None)) {
            Some(ProviderSetup::Ready { models, .. }) => models,
            _ => &[],
        }
    }

    pub(super) fn provider_choices(&self, field: FieldKind) -> (Vec<(String, Value)>, Value) {
        let l = self.lang();
        let mut choices = Vec::new();
        let current = match field {
            FieldKind::Installer(p) => {
                let target = self.settings_target();
                let windows = cfg!(windows) && target.is_local();
                if self.can_install(p, &target) {
                    for installer in Installer::ALL {
                        if installer.command(p, windows).is_some() {
                            let name = match installer {
                                Installer::Official if l.0 => "Официальный установщик",
                                Installer::Official => "Official installer",
                                Installer::Npm => "npm",
                                Installer::WinGet => "WinGet",
                            };
                            choices.push((name.into(), Value::NewInstall(target.clone(), installer)));
                        }
                    }
                }
                Value::NoAction
            }
            FieldKind::Application(p) => {
                let target = self.settings_target();
                if let Some(ticket) = self.maintenance.ticket(p, &target) {
                    let label = if l.0 { "Установить" } else { "Install" };
                    let title = if ticket.method == syntra_core::maintenance::Method::Native {
                        let label = if l.0 { "Обновить канал" } else { "Update channel" };
                        format!("{label} {}", ticket.channel)
                    } else {
                        format!("{label} {}", ticket.latest)
                    };
                    choices.push((title, Value::Install(target, Box::new(ticket.clone()))));
                }
                choices.push((if l.0 { "Проверить ещё раз" } else { "Check again" }.into(), Value::Check));
                Value::NoAction
            }
            FieldKind::Preferred => {
                choices.extend(self.settings.enabled_providers().map(|p| (p.label().into(), Value::Preferred(p))));
                Value::Preferred(self.settings.preferred_provider().unwrap_or(self.settings.preferred))
            }
            FieldKind::Environment => {
                choices.extend(self.targets.iter().map(|t| (l.target(t), Value::Environment(t.clone()))));
                Value::Environment(self.settings_target())
            }
            FieldKind::Access => {
                choices.extend([DefaultAccess::Ask, DefaultAccess::AcceptEdits, DefaultAccess::Plan, DefaultAccess::Full].map(|mode| (l.permission(mode.into()).into(), Value::Access(mode))));
                Value::Access(self.settings.default_access)
            }
            FieldKind::Model(p) => {
                let catalogue = self.settings_models(p);
                let profile = self.settings.defaults(p);
                let current = self.settings.for_new_chat(p, catalogue);
                let selected = if current.awaiting_catalog {
                    let name = current.model.as_deref().map_or_else(|| p.suggested_model().into(), |id| models::names(l, catalogue, &ProviderSettings { model: Some(id.to_owned()), ..Default::default() }).0);
                    let status = models::catalogue_status(l, catalogue, current.model.as_deref());
                    choices.push((format!("{name} · {status}"), Value::Retry(p)));
                    Value::Retry(p)
                } else {
                    Value::Model(current.model.map(DefaultModel::Id).unwrap_or(profile.model))
                };
                if !p.requires_model() {
                    choices.push((if l.0 { "Автоматически" } else { "Provider default" }.into(), Value::Model(DefaultModel::Provider)));
                }
                choices.extend(catalogue.iter().filter(|model| !model.unavailable && !model.id.is_empty() && model.id != "default").map(|model| (models::label(l, model), Value::Model(DefaultModel::Id(model.id.clone())))));
                selected
            }
            FieldKind::Effort(p) => {
                let catalogue = self.settings_models(p);
                let current = self.settings.for_new_chat(p, catalogue);
                choices.push((l.t(L::DefaultEffort).into(), Value::Effort(None)));
                if let Some(model) = models::selection(catalogue, current.model.as_deref()).filter(|_| !current.awaiting_catalog) {
                    for level in model.efforts.iter().chain(model.default_effort.iter()).filter(|s| !s.is_empty() && *s != "default") {
                        let value = Value::Effort(Some(level.clone()));
                        if !choices.iter().any(|(_, v)| v == &value) {
                            choices.push((models::effort(l, level), value));
                        }
                    }
                }
                Value::Effort(current.effort)
            }
        };
        (choices, current)
    }

    pub(super) fn pick_provider_default(&mut self, field: FieldKind, index: usize) {
        let Some((_, value)) = self.preferences.choices.get(index).cloned() else { return };
        self.preferences.choices.clear();
        if !self.provider_choices(field).0.iter().any(|(_, v)| v == &value) {
            self.error(if self.lang().0 {
                "Выбранный вариант больше недоступен. Откройте список настроек провайдера заново."
            } else {
                "This option is no longer available. Reopen the list in provider settings."
            });
            return;
        }
        match (field, value) {
            (FieldKind::Application(p), Value::Check) => return self.maintain_provider(p, None),
            (FieldKind::Application(p), Value::Install(_, ticket)) => return self.maintain_provider(p, Some(Operation::Update(ticket))),
            (FieldKind::Installer(p), Value::NewInstall(target, installer)) => return self.settings_route(Page::Providers, Route::Install(p, target, installer)),
            (FieldKind::Environment, Value::Environment(target)) => {
                self.preferences.environment = Some(target);
                return;
            }
            (FieldKind::Preferred, Value::Preferred(provider)) => self.settings.preferred = provider,
            (FieldKind::Model(p), Value::Retry(owner)) if p == owner => {
                if p.is_acp() {
                    self.check_login(QuotaScope { provider: p, target: self.settings_target(), login: None });
                } else {
                    self.effects.push(Effect::RefreshSetup { target: self.settings_target() });
                }
                return;
            }
            (FieldKind::Model(p), Value::Model(model)) => {
                let mut defaults = self.settings.defaults(p);
                if p.is_acp() && defaults.model != model {
                    defaults.effort = None;
                }
                defaults.model = model;
                self.settings.provider_defaults.insert(p, defaults);
                let catalogue = self.settings_models(p);
                if !self.settings.for_new_chat(p, catalogue).available(catalogue) {
                    self.settings.provider_defaults.entry(p).or_default().effort = None;
                }
            }
            (FieldKind::Effort(p), Value::Effort(effort)) => {
                let mut defaults = self.settings.defaults(p);
                defaults.effort = effort;
                self.settings.provider_defaults.insert(p, defaults);
            }
            (FieldKind::Access, Value::Access(DefaultAccess::Full)) if self.settings.default_access != DefaultAccess::Full => return self.show(Panel::FullDefault, Rect::default()),
            (FieldKind::Access, Value::Access(mode)) => self.settings.default_access = mode,
            _ => return,
        }
        self.save_settings();
    }

    pub(super) fn toggle_provider(&mut self, provider: ProviderKind) {
        if self.maintenance.provider_busy(provider) {
            return;
        }
        self.settings.toggle_provider(provider);
        self.prune_reminders();
        self.save_settings();
        self.suggestions = None;
        if provider.is_acp() {
            self.setup.retain(|(p, _, _), _| *p != provider);
        }
        if self.settings.enabled(provider) && !provider.is_acp() {
            for target in self.targets.iter().filter(|t| t.is_local() || matches!(self.hosts.get(t), Some(HostStatus::Ready(_)))) {
                self.effects.push(Effect::RefreshSetup { target: target.clone() });
            }
        } else {
            for chat in self.chats.values_mut().filter(|chat| chat.meta.provider == provider) {
                chat.prompt_suggestion = None;
            }
        }
        if let Some(fallback) = self.settings.preferred_provider() {
            for c in self.chats.values_mut().filter(|c| !c.persisted && !self.settings.enabled(c.meta.provider) && c.attaching == 0 && c.editor.draft.text.is_empty() && c.editor.draft.attachments.is_empty()) {
                let access = fallback.switched_access(c.meta.settings.permissions, c.inherited_access && self.settings.default_access == DefaultAccess::Full);
                c.meta.provider = fallback;
                Arc::make_mut(&mut c.meta.history).login = self.settings.default_login(fallback, &c.meta.root.target);
                c.meta.settings = self.settings.for_project(&c.meta, models::catalogue(&self.setup, &c.meta));
                c.meta.settings.permissions = access;
                c.inherited_model = true;
            }
        }
    }

    pub(super) fn access_item(&self) -> Item {
        let l = self.lang();
        let name = if l.0 { "Доступ для новых чатов" } else { "Default access for new chats" };
        let detail = if l.0 {
            "Открытые и импортированные чаты сохраняют свои разрешения. Полный доступ можно отменить здесь."
        } else {
            "Existing and imported chats keep their permissions. Change this setting to turn off full access."
        };
        picker(FieldKind::Access, name, l.permission(self.settings.default_access.into()), detail)
    }

    pub(super) fn provider_rows(&self) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let target = self.settings_target();
        let mut rows = Vec::new();
        if let Route::Install(p, target, installer) = &self.preferences.route {
            return self.installation_rows(*p, target, *installer);
        }
        let selected = match self.preferences.route {
            Route::Provider(p) => Some(p),
            _ => None,
        };
        let catalog = matches!(self.preferences.route, Route::Catalog);
        if selected.is_some() || catalog {
            rows.push(Item::new(l.t(L::Back), A::Setting(Setting::Return)).value(l.t(L::Providers)));
        } else {
            let preferred = self.settings.preferred_provider();
            if let Some(p) = preferred {
                let hint = if p == self.settings.preferred {
                    say("Used when opening a new chat", "При создании нового чата").to_owned()
                } else {
                    format!("{} · {}", self.settings.preferred.label(), say("disabled, using fallback for new chats", "отключён, используется замена для новых чатов"))
                };
                rows.push(picker(FieldKind::Preferred, say("Preferred provider", "Основной провайдер"), p.label(), hint));
            } else {
                rows.push(Item::new(l.t(L::EnableProvider), A::Disabled).decor(Decor::Heading));
            }
            rows.push(Item::new(l.t(L::Accounts), Action::Open(Panel::Accounts(None))).help(say("CLI profiles, sign-in and defaults", "Профили CLI, вход и выбор по умолчанию")));
        }
        if self.targets.len() > 1 || !target.is_local() {
            rows.push(picker(
                FieldKind::Environment,
                say("Check availability in", "Проверить доступность в среде"),
                &l.target(&target),
                say("Project defaults in the chat model menu override these settings", "В меню модели чата можно задать отдельные настройки проекта"),
            ));
        }
        if !catalog && selected.is_none() && self.settings.acp.len() < AcpAgent::ALL.len() {
            rows.push(Item::new(say("Add provider…", "Добавить провайдера…"), A::Setting(Setting::Catalog)).help(say("Experimental ACP · CLI settings apply, including API charges", "Экспериментальный ACP · действуют настройки и тарифы CLI")));
        }
        for p in ProviderKind::ALL.into_iter().chain(AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)) {
            if selected.is_some_and(|provider| p != provider) || catalog && self.settings.enabled(p) {
                continue;
            }
            let on = self.settings.enabled(p);
            let status = if !on {
                l.t(L::Off).into()
            } else if !matches!(self.hosts.get(&target), Some(HostStatus::Lost { .. } | HostStatus::Idle | HostStatus::Connecting)) && matches!(self.setup.get(&(p, target.clone(), None)), Some(ProviderSetup::Ready { .. })) {
                l.t(L::Ready).into()
            } else {
                self.provider_summary(&target, p).0
            };
            let name = p.display_name();
            let integration = match p {
                ProviderKind::Acp(a) => format!("ACP · {} · {}", say("Preview", "Пробная версия"), a.program()),
                _ => say("Native CLI", "Встроенная поддержка CLI").to_string(),
            };
            if selected.is_none() {
                let state = if on { l.t(L::On) } else { l.t(L::Off) };
                let detail = format!("{} · {integration} · {state}", l.target(&target));
                rows.push(Item::new(name, A::Setting(Setting::Inspect(p))).help(detail).value(if on { &status } else { say("Set up", "Настроить") }));
                continue;
            }
            if let ProviderKind::Acp(a) = p {
                let text = say("Install and sign in to this CLI in the selected environment. CLI charges may apply.", "Установите CLI и войдите в выбранной среде. Возможны расходы по тарифу CLI.");
                rows.push(Item::new(integration, A::Disabled).help(format!("{text} {} {}", a.program(), a.args().join(" "))));
            }
            let mut item = Item::new(name, A::Setting(Setting::Provider(p))).help(format!("{} · {status}", l.target(&target))).value(l.t(if on { L::On } else { L::Off }));
            item.checked = Some(on);
            if self.maintenance.provider_busy(p) {
                item.action = A::Disabled;
                item.detail = say("Wait for CLI installation to finish before disabling this provider.", "Перед отключением провайдера дождитесь завершения установки CLI.").into();
            }
            rows.push(item);
            if !on {
                continue;
            }
            if let ProviderKind::Acp(agent) = p {
                let (summary, diag) = self.provider_summary(&target, p);
                let scope = QuotaScope { provider: p, target: target.clone(), login: None };
                let action = if matches!(self.setup.get(&(p, target.clone(), None)), Some(ProviderSetup::Checking)) { A::Disabled } else { A::LoginRefresh(scope) };
                let help = diag.unwrap_or_else(|| say("Checks CLI and models. May create an empty session.", "Проверка CLI и моделей может создать пустую сессию.").into());
                rows.push(Item::new(format!("{} · {}", l.t(L::Setup), agent.program()), action).value(&summary).help(help));
                if let Some(ProviderSetup::SignedOut { executable, command }) = self.setup.get(&(p, target.clone(), None)) {
                    rows.push(self.login_item(&target, p, executable, command));
                }
                if self.settings_models(p).is_empty() {
                    continue;
                }
            } else {
                if self.can_install(p, &target) {
                    let label = say("Install", "Установить");
                    let detail = say("Choose a method and review the command before installing.", "Выберите способ и проверьте команду перед установкой.");
                    rows.push(picker(FieldKind::Installer(p), format!("{label} {}", p.display_name()), label, format!("{} · {detail}", self.install_target(&target))));
                    if self.maintenance.problem(p, &target) {
                        rows.push(self.application_row(p, &target));
                    }
                } else {
                    rows.push(self.application_row(p, &target));
                }
                match self.setup.get(&(p, target.clone(), None)) {
                    Some(ProviderSetup::SignedOut { executable, command }) => rows.push(self.login_item(&target, p, executable, command)),
                    Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. } | ProviderSetup::Failed { .. }) if !self.maintenance.provider_busy(p) => {
                        let (summary, detail) = self.provider_summary(&target, p);
                        rows.push(Item::new(l.t(L::Setup), A::Check(target.clone())).value(&summary).help(detail.unwrap_or_else(|| l.target(&target))));
                    }
                    _ => {}
                }
            }
            let catalogue = self.settings_models(p);
            let current = self.settings.for_new_chat(p, catalogue);
            let (mut model, level) = models::names(l, catalogue, &current);
            if current.model.is_none() {
                model = if p.requires_model() {
                    l.t(L::ChooseModel).into()
                } else if current.awaiting_catalog {
                    p.suggested_model().into()
                } else {
                    l.t(L::ProviderDefault).into()
                };
            }
            let hint = if current.awaiting_catalog { models::catalogue_status(l, catalogue, current.model.as_deref()) } else { "" };
            rows.push(picker(FieldKind::Model(p), format!("{} · {}", p.label(), l.t(L::DefaultModel)), &model, hint));
            if p.is_acp() && !models::selection(catalogue, current.model.as_deref()).is_some_and(|m| !m.efforts.is_empty()) {
                continue;
            }
            let hint = if !current.awaiting_catalog && !current.available(catalogue) { l.t(L::ChooseModel) } else { "" };
            rows.push(picker(FieldKind::Effort(p), format!("{} · {}", p.label(), l.t(L::Effort)), if current.effort.is_some() { &level } else { l.t(L::DefaultEffort) }, hint));
        }
        if catalog || selected.is_some() {
            return rows;
        }
        if self.settings.enabled_providers().any(ProviderKind::has_local_history) {
            rows.push(Item::new(say("Import conversations", "Импортировать чаты"), A::OpenImport(None)).value(say("Import", "Импорт")));
        }
        rows.push(Item::new(Page::Hosts.label(l), A::Setting(Setting::Page(Page::Hosts))).help(say("Check installations and manage sign-in for each environment", "Проверить установку и вход отдельно для каждой среды")).value(say("Manage", "Управление")));
        rows
    }

    pub(in crate::app) fn settings_wheel(&mut self, by: f32) -> bool {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return false;
        }
        let Some((kind, n)) = self.preferences.menu else { return false };
        let key = if by < 0. { Key::Up } else { Key::Down };
        if n > 0 || by > 0. {
            self.settings_key(key, Mods::NONE, false);
        }
        self.preferences.menu.is_some_and(|(active, _)| active == kind)
    }
}
