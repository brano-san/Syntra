use super::*;

impl App {
    pub(in crate::app) fn opencode_unavailable(&self, scope: &QuotaScope) -> bool {
        !self.settings.enabled(scope.provider)
            || !self.targets.contains(&scope.target)
            || self.installation.contains_key(&(scope.provider, scope.target.clone()))
            || matches!(self.hosts.get(&scope.target), Some(HostStatus::Lost { .. } | HostStatus::Idle | HostStatus::Connecting))
            || !scope.target.is_local() && !self.hosts.contains_key(&scope.target)
    }

    pub(in crate::app) fn opencode_status(&self, scope: &QuotaScope) -> &'static str {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        if let Some(status) = self.sign_in.status(scope, l) {
            return status;
        }
        if self.installation.get(&(scope.provider, scope.target.clone())).is_some_and(Option::is_some) || matches!(self.hosts.get(&scope.target), Some(HostStatus::Connecting)) {
            return l.t(L::Checking);
        }
        if self.installation.contains_key(&(scope.provider, scope.target.clone())) {
            return l.t(L::CheckFailed);
        }
        if self.opencode_unavailable(scope) {
            return l.t(L::HostUnavailable);
        }
        match self.setup.get(&(scope.provider, scope.target.clone(), scope.login)) {
            Some(ProviderSetup::Ready { models, .. }) if models.iter().all(|m| m.unavailable) => say("No models", "Нет моделей"),
            Some(ProviderSetup::Ready { .. }) if self.maintenance.limited(scope.provider, &scope.target) => say("Limited support", "Ограниченная поддержка"),
            Some(ProviderSetup::Ready { .. }) => l.t(L::Ready),
            Some(ProviderSetup::SignedOut { .. }) => l.t(L::LoginRequired),
            Some(ProviderSetup::Missing { .. }) => l.t(L::Missing),
            Some(ProviderSetup::Incompatible { .. }) => l.t(L::IncompatibleCli),
            Some(ProviderSetup::Desktop { .. }) => l.t(L::DesktopDetected),
            Some(ProviderSetup::Foreign { .. }) => l.t(L::Foreign),
            Some(ProviderSetup::Failed { .. }) => l.t(L::CheckFailed),
            Some(ProviderSetup::Checking) => l.t(L::Checking),
            _ => l.t(L::Setup),
        }
    }

    pub(in crate::app) fn opencode_account_rows(&self, scope: &QuotaScope) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let mut rows = vec![self.account_link(), Item::new(format!("OpenCode · {}", l.target(&scope.target)), Action::Disabled).decor(Decor::Heading)];
        let Some(index) = self.targets.iter().position(|t| t == &scope.target) else {
            rows.push(Item::new(l.t(L::HostUnavailable), Action::Disabled));
            return rows;
        };
        rows.push(Item::new(say("Provider settings", "Настройки провайдера"), Action::Setting(Setting::InspectHost(scope.provider, index))).value(self.opencode_status(scope)));
        if !self.settings.enabled(scope.provider) || scope.login.is_some() {
            return rows;
        }
        let setup = self.setup.get(&(scope.provider, scope.target.clone(), scope.login));
        let checking = self.sign_in.running(scope) || self.maintenance.provider_busy(scope.provider) || matches!(setup, Some(ProviderSetup::Checking)) || self.installation.get(&(scope.provider, scope.target.clone())).is_some_and(Option::is_some);
        let action = if checking { Action::Disabled } else { Action::LoginRefresh(scope.clone()) };
        rows.push(
            Item::new(say("Model providers", "Поставщики моделей"), action)
                .help(say(
                    "OpenCode reports configured providers. Server authentication is separate. Model access and billing depend on the provider.",
                    "OpenCode сообщает о настроенных поставщиках. Вход на сервер выполняется отдельно. Доступ и оплату определяет поставщик модели.",
                ))
                .value(say("Check again", "Проверить снова")),
        );
        rows.extend(self.sign_in_rows(scope));
        if self.opencode_unavailable(scope) {
            return rows;
        }
        let executable = match setup {
            Some(ProviderSetup::Ready { models, executable, .. }) => {
                let mut backends = std::collections::BTreeMap::new();
                for model in models.iter().filter(|m| !m.unavailable) {
                    if let Some((id, _)) = model.id.split_once('/') {
                        *backends.entry(id).or_insert(0usize) += 1;
                    }
                }
                let heading = say("Providers with available models", "Поставщики с доступными моделями");
                if backends.is_empty() {
                    rows.push(Item::new(say("No models available. Choose a provider in the CLI and check again.", "Нет доступных моделей. Выберите поставщика в CLI и повторите проверку."), Action::Disabled).decor(Decor::Footnote));
                } else {
                    let labels = backends.into_iter().map(|(id, n)| format!("{id} ({n})")).collect::<Vec<_>>().join(" · ");
                    rows.push(Item::new(heading, Action::Disabled).help(labels).decor(Decor::Footnote));
                }
                executable
            }
            Some(ProviderSetup::SignedOut { executable, .. }) => executable,
            _ => return rows,
        };
        if let Some((_, methods)) = self.sign_in.methods.get(scope).filter(|(path, methods)| path == executable && !methods.is_empty()) {
            rows.push(Item::new(say("Sign-in methods in the CLI", "Способы входа в CLI"), Action::Disabled).decor(Decor::Heading));
            let available = rows.iter().any(|r| matches!(r.action, Action::Authenticate(_, AuthMethod::Terminal)));
            let mut grouped = std::collections::BTreeMap::new();
            for (id, label) in methods {
                grouped.entry(id).or_insert_with(Vec::new).push(label.split_once(" · ").map_or(label.as_str(), |v| v.1));
            }
            for (id, mut labels) in grouped {
                labels.sort_unstable();
                labels.dedup();
                let action = if available && syntra_core::opencode::integration_id(id) { Action::Authenticate(Box::new(scope.clone()), AuthMethod::OpenCode(id.clone())) } else { Action::Disabled };
                rows.push(Item::new(format!("{id} · {}", labels.join(", ")), action).value(say("Connect", "Подключить")).tip(say("Continue in the official OpenCode CLI.", "Продолжите в официальном CLI OpenCode.")));
            }
        }
        rows
    }

    pub(in crate::app) fn opencode_inventory_rows(&self, scope: &QuotaScope) -> Vec<Item> {
        if self.opencode_unavailable(scope) || !matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::Ready { .. })) {
            return vec![];
        }
        let Some(data) = self.sign_in.inventory.get(scope) else { return vec![] };
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let mut rows = vec![Item::new(say("OpenCode extensions", "Расширения OpenCode"), Action::Disabled)
            .help(say("Checked in the profile’s home folder. Projects may have different settings. Manage hooks and plugins in OpenCode.", "Проверены в домашней папке профиля. В проектах настройки могут отличаться. Управляйте хуками и плагинами в OpenCode."))
            .decor(Decor::Footnote)];
        let list = |title: &str, items: Option<&[String]>| {
            let detail = match items {
                None => say("Unavailable", "Недоступно").to_owned(),
                Some([]) => say("None found", "Не найдены").to_owned(),
                Some(names) => names.join(" · "),
            };
            Item::new(title, Action::Disabled).help(detail).decor(Decor::Footnote)
        };
        rows.push(list(say("Agents", "Агенты"), self.sign_in.agents.get(scope).map(Vec::as_slice)));
        rows.push(list(say("Tools", "Инструменты"), data.tools.as_deref()));
        rows.push(list(say("Skills", "Навыки"), data.skills.as_deref()));
        let mcp = data.mcp.as_ref().map(|servers| servers.iter().map(|(name, state)| format!("{name} ({})", l.pick(state))).collect::<Vec<_>>());
        rows.push(list(say("MCP servers", "Серверы MCP"), mcp.as_deref()));
        rows
    }
}
