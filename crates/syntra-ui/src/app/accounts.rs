use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Edit {
    Add(QuotaScope),
    Prefer(QuotaScope),
    Confirm(QuotaScope),
    Remove(QuotaScope),
    Restore(QuotaScope),
    ChangeSignIn(QuotaScope),
}

impl App {
    pub(super) fn check_login(&mut self, scope: QuotaScope) {
        if !self.settings.accepts_login(&scope) || !self.settings.enabled(scope.provider) || !self.targets.contains(&scope.target) {
            return;
        }
        if self.can_check_usage(&scope) && self.quota.entry(&scope).is_some() {
            self.request_scope(scope);
        } else if !matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::Checking)) {
            self.effects.push(Effect::CheckProfile(scope));
        }
    }

    pub(super) fn selected_scope(&self, provider: ProviderKind, target: &Target) -> QuotaScope {
        self.current()
            .and_then(|id| self.chats.get(&id))
            .filter(|c| c.meta.provider == provider && &c.meta.root.target == target)
            .map_or_else(|| QuotaScope { provider, target: target.clone(), login: self.settings.default_login(provider, target) }, |c| c.meta.quota_scope())
    }

    pub(super) fn login_name(&self, scope: &QuotaScope) -> String {
        let l = self.lang();
        if let Some(p) = self.settings.logins.iter().find(|p| p.scope == *scope) {
            return p.name.clone();
        }
        if scope.login.is_some() {
            return if l.0 { "Профиль удалён" } else { "Removed profile" }.into();
        }
        let label = if l.0 { "Основной CLI" } else { "CLI profile" };
        if let Some(pin) = self.quota.entry(scope).filter(|q| q.account.as_deref().is_some_and(|s| s.starts_with("verified:"))).and_then(QuotaEntry::pin) {
            format!("{label} · {}", pin.alias())
        } else {
            label.into()
        }
    }

    pub(super) fn account_line(&self, c: &Chat) -> Option<String> {
        let meta = &c.meta;
        if c.started || c.scope != Scope::Foreground || !self.settings.enabled(meta.provider) || meta.history.login.is_none() && self.login_scopes(meta.provider, &meta.root.target).len() < 2 {
            return None;
        }
        Some(format!("{} · {}", if self.lang().0 { "Аккаунт" } else { "Account" }, self.login_name(&meta.quota_scope())))
    }

    pub(super) fn login_scopes(&self, provider: ProviderKind, target: &Target) -> Vec<QuotaScope> {
        let mut scopes = vec![QuotaScope { login: None, provider, target: target.clone() }];
        scopes.extend(self.settings.logins.iter().filter(|p| p.scope.provider == provider && p.scope.target == *target && p.scope.login.is_some()).map(|p| p.scope.clone()));
        scopes.retain(|scope| !self.settings.hidden_logins.contains(scope));
        scopes
    }

    pub(super) fn api_key_billing(&self, scope: &QuotaScope, chat: Option<&Chat>) -> bool {
        if !matches!(scope.provider, ProviderKind::Claude | ProviderKind::ZCode) {
            return false;
        }
        if let Some(ready) = chat.filter(|c| c.meta.quota_scope() == *scope && c.status.link == Link::Ready).and_then(|c| c.status.ready.as_ref()) {
            return ready.capabilities.api_key_billing;
        }
        matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::Ready { capabilities, .. }) if capabilities.api_key_billing)
    }

    pub(super) fn account_rows(&self, id: Option<SessionId>) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let chat = id.and_then(|id| self.chats.get(&id));
        let mut rows = Vec::new();
        let targets = chat.map_or_else(|| self.usage_targets(), |c| vec![c.meta.root.target.clone()]);
        if chat.is_some_and(|c| c.started) {
            rows.push(Item::new(say("This session is bound to its profile. Choose another profile in a new chat.", "Сессия закреплена за профилем. Сменить его можно в новом чате."), Action::Disabled).decor(Decor::Footnote));
        }
        for provider in self.settings.enabled_providers().filter(|p| p.supports_profiles() && chat.is_none_or(|c| c.meta.provider == *p)) {
            for target in &targets {
                let scopes = self.login_scopes(provider, target);
                let preferred = self.settings.default_login(provider, target);
                rows.push(Item::new(format!("{} · {}", provider.label(), l.target(target)), Action::Disabled).decor(Decor::Heading));
                for scope in scopes {
                    let mut name = self.login_name(&scope);
                    if self.api_key_billing(&scope, chat) {
                        name.push_str(say(" · API key, pay per use", " · API-ключ, оплата по расходу"));
                    }
                    if preferred == scope.login {
                        name.push_str(say(" · Default", " · По умолчанию"))
                    }
                    let active = self.chats.values().filter(|c| c.meta.provider == provider && c.meta.history.login == scope.login && c.meta.root.target == *target && c.work_activity() != Activity::Quiet).count();
                    if active > 0 {
                        name.push_str(&format!(" · {} {active}", say("Running", "В работе")))
                    }
                    if self.current().and_then(|id| self.chats.get(&id)).is_some_and(|c| c.meta.quota_scope() == scope) {
                        name.push_str(say(" · Selected", " · Выбран"));
                    }
                    let e = self.quota.entry(&scope);
                    let status = quota::usage_status(self, &scope, e, l);
                    let mut detail = Vec::new();
                    if let Some(q) = e {
                        if let Some(plan) = q.plan.as_deref().filter(|s| quota::public_label(s)) {
                            detail.push(plan.to_string());
                        }
                        if quota::still_blocked(q, now_ms()) {
                            detail.push(l.t(L::Blocked).into())
                        } else {
                            for m in q.ordered().into_iter().take(2) {
                                detail.push(format!("{} {}", quota::window(l, m), quota::percent(l, q.reading(m, now_ms()))));
                            }
                        }
                    }
                    if !status.is_empty() {
                        detail.push(status.to_string());
                    }
                    let mut row = Item::new(name, Action::Open(Panel::Login(scope.clone()))).help(detail.join(" · "));
                    if let Some(c) = chat {
                        row.checked = Some(c.meta.history.login == scope.login);
                        if !c.started {
                            row.action = Action::Pick(c.meta.id, Choice::Login(scope.login));
                        }
                    }
                    rows.push(row);
                }
                if chat.is_none() {
                    for scope in self.settings.hidden_logins.iter().filter(|s| s.provider == provider && s.target == *target) {
                        let label = say("Restore profile", "Вернуть профиль");
                        rows.push(Item::new(format!("{label} · {}", self.login_name(scope)), Action::Account(Edit::Restore(scope.clone()))));
                    }
                }
                if chat.is_none() && self.settings.logins.len() < LOGIN_LIMIT && self.targets.contains(target) {
                    rows.push(Item::new(say("Add account", "Добавить аккаунт"), Action::Account(Edit::Add(QuotaScope { provider, target: target.clone(), login: None }))));
                }
            }
        }
        if chat.is_none() {
            for provider in self.settings.enabled_providers().filter(|p| !p.supports_profiles()) {
                for target in &targets {
                    let scope = QuotaScope { provider, target: target.clone(), login: None };
                    let name = format!("{} · {}", provider.display_name(), l.target(target));
                    if provider.is_opencode() {
                        let status = self.opencode_status(&scope);
                        rows.push(Item::new(name, Action::Open(Panel::Login(scope))).value(status).help(say("Model providers and sign-in methods", "Поставщики моделей и способы входа")));
                        continue;
                    }
                    let status = self.sign_in.status(&scope, l).unwrap_or_else(|| match self.setup.get(&(provider, target.clone(), None)) {
                        Some(ProviderSetup::SignedOut { .. }) => l.t(L::LoginRequired),
                        Some(ProviderSetup::Ready { .. }) if provider.managed_cli() => l.t(L::Ready),
                        Some(ProviderSetup::Ready { .. }) => say("ACP connected", "ACP подключён"),
                        _ => l.t(L::Setup),
                    });
                    if let Some(index) = self.targets.iter().position(|t| t == target) {
                        rows.push(Item::new(name, Action::Setting(Setting::InspectHost(provider, index))).value(status));
                    }
                }
            }
        }
        if chat.is_some() {
            rows.push(self.account_link())
        } else {
            rows.push(Item::new(say("Profiles apply to new chats. Interrupted turns are never transferred between accounts.", "Профиль выбирается для нового чата. Прерванные ходы между аккаунтами не переносятся."), Action::Disabled).decor(Decor::Footnote));
        }
        rows
    }

    pub(super) fn account_link(&self) -> Item {
        Item::new(if self.lang().0 { "Управление аккаунтами" } else { "Manage accounts" }, Action::Open(Panel::Accounts(None)))
    }

    pub(super) fn login_rows(&self, scope: &QuotaScope) -> Vec<Item> {
        if scope.provider.is_opencode() {
            return self.opencode_account_rows(scope);
        }
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let row = |key, action| Item::new(l.t(key), action);
        let mut rows = vec![Item::new(format!("{} · {} · {}", scope.provider.label(), self.login_name(scope), l.target(&scope.target)), Action::Disabled).decor(Decor::Heading)];
        if self.settings.hidden_logins.contains(scope) {
            rows.push(Item::new(say("Restore profile", "Вернуть профиль"), Action::Account(Edit::Restore(scope.clone()))));
        } else if self.settings.accepts_login(scope) {
            let busy = self.chats.values().any(|c| c.meta.quota_scope() == *scope && c.using_resources());
            rows.extend(self.sign_in_rows(scope));
            if scope.provider != ProviderKind::ZCode {
                let ps = cfg!(windows) && scope.target.is_local();
                let command = scope.sign_in_command(ps);
                rows.push(Item::new(
                    if ps {
                        say("Copy sign-in command for PowerShell", "Скопировать команду входа для PowerShell")
                    } else {
                        say("Copy sign-in command for this environment", "Скопировать команду входа для этой среды")
                    },
                    if busy || self.sign_in.running(scope) { Action::Disabled } else { Action::CopyCommand(command) },
                ));
            }
            let hint = if busy {
                say("Finish active turns, subagents and background tasks before signing in again.", "Перед повторным входом завершите активные ходы, работу подагентов и фоновые задачи.")
            } else if self.needs_model_provider(scope) {
                self.model_provider_help(&scope.target)
            } else if scope.provider == ProviderKind::ZCode {
                say("Uses your Z.ai sign-in in Syntra and the model providers with API keys configured in ZCode in this environment.", "Используются вход Z.ai в Syntra и провайдеры моделей с ключами API, настроенные в ZCode в этой среде.")
            } else if scope.login.is_none() {
                say("Uses the existing CLI login. Add an isolated profile for another account.", "Используется текущий вход CLI. Для другого аккаунта добавьте отдельный профиль.")
            } else {
                say("Run in the specified environment, sign in through the CLI, then check sign-in.", "Выполните команду в указанной среде, войдите через CLI и нажмите «Проверить вход».")
            };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
            if self.needs_model_provider(scope) {
                rows.push(self.model_provider_guide());
            }
            let mut item = Item::new(say("Default for new chats", "По умолчанию для новых чатов"), Action::Account(Edit::Prefer(scope.clone())));
            item.checked = Some(self.settings.default_login(scope.provider, &scope.target) == scope.login);
            rows.push(item);
            rows.push(row(L::Rename, Action::Open(Panel::RenameLogin(scope.clone()))));
            rows.push(row(if scope.provider == ProviderKind::ZCode { L::CheckAgain } else { L::CheckLogin }, Action::LoginRefresh(scope.clone())));
            if scope.provider == ProviderKind::ZCode {
                let inspect = self.targets.iter().position(|t| t == &scope.target).map_or(Action::Disabled, |index| Action::Setting(Setting::InspectHost(scope.provider, index)));
                rows.push(
                    Item::new(quota::usage_status(self, scope, None, l), inspect)
                        .help(say("Check billing and remaining usage in ZCode before sending. Syntra cannot verify your plan.", "Перед отправкой проверьте способ оплаты и остаток лимита в ZCode. Syntra не может подтвердить тариф.")),
                );
            } else {
                rows.extend(self.quota_rows(Some(scope)));
            }
            rows.insert(1, Item::new(say("Remove from Syntra…", "Убрать из Syntra…"), Action::Account(Edit::Confirm(scope.clone()))));
        }
        rows.insert(0, self.account_link());
        rows
    }

    pub(super) fn edit_account(&mut self, change: Edit) {
        let added = matches!(change, Edit::Add(_));
        let scope = match change {
            Edit::Add(mut scope) => {
                if self.settings.logins.len() >= LOGIN_LIMIT || !self.settings.enabled(scope.provider) || !self.targets.contains(&scope.target) {
                    return;
                }
                use std::hash::{BuildHasher, RandomState};
                let id = RandomState::new().hash_one(NativeId::unique());
                if self.settings.logins.iter().any(|entry| entry.scope.login == Some(id)) {
                    return;
                }
                scope.login = Some(id);
                let name = format!("{} · {:06x}", scope.provider.label(), id & 0xffffff);
                self.settings.logins.push(SavedLogin { scope: scope.clone(), name, preferred: false });
                scope
            }
            Edit::Prefer(scope) => {
                if !self.settings.accepts_login(&scope) || self.settings.hidden_logins.contains(&scope) {
                    return;
                }
                for p in &mut self.settings.logins {
                    if p.scope.provider == scope.provider && p.scope.target == scope.target {
                        p.preferred = p.scope == scope;
                    }
                }
                scope
            }
            Edit::Confirm(scope) => {
                if self.settings.accepts_login(&scope) && !self.settings.hidden_logins.contains(&scope) {
                    self.confirm_remove(scope);
                }
                return;
            }
            Edit::Remove(scope) => {
                if !self.removal_allowed(&scope) || !self.settings.accepts_login(&scope) || self.settings.hidden_logins.contains(&scope) {
                    return;
                }
                self.settings.quota_pins.retain(|p| p.scope != scope);
                for login in self.settings.logins.iter_mut().filter(|p| p.scope == scope) {
                    login.preferred = false;
                }
                self.settings.hidden_logins.push(scope);
                self.prune_reminders();
                self.limits_bar = None;
                self.save_settings();
                self.return_to_accounts();
                return;
            }
            Edit::ChangeSignIn(scope) => {
                self.sign_in.toggle_change(scope);
                self.refresh_choices();
                return;
            }
            Edit::Restore(scope) => {
                self.settings.hidden_logins.retain(|s| s != &scope);
                scope
            }
        };
        self.limits_bar = None;
        self.save_settings();
        if added {
            self.check_login(scope.clone());
        }
        self.account_detail(scope);
    }

    pub(super) fn rename_login(&mut self, scope: QuotaScope, name: &str) {
        let name: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
        if name.trim().is_empty() {
            return;
        }
        if let Some(item) = self.settings.logins.iter_mut().find(|p| p.scope == scope) {
            item.name = name;
        } else if scope.login.is_none() && self.settings.logins.len() < LOGIN_LIMIT {
            self.settings.logins.push(SavedLogin { scope: scope.clone(), name, preferred: false });
        }
        self.limits_bar = None;
        self.save_settings();
        self.account_detail(scope);
    }
}
