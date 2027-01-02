use super::*;

pub(super) fn catalogue<'a>(setup: &'a HashMap<(ProviderKind, Target, Option<u64>), ProviderSetup>, meta: &SessionMeta) -> &'a [ModelInfo] {
    match setup.get(&(meta.provider, meta.root.target.clone(), meta.history.login)) {
        Some(ProviderSetup::Ready { models, .. }) => models,
        _ => &[],
    }
}

pub(super) fn chat_catalogue<'a>(setup: &'a HashMap<(ProviderKind, Target, Option<u64>), ProviderSetup>, chat: &'a Chat) -> &'a [ModelInfo] {
    if chat.meta.provider.is_opencode() {
        if let Some(models) = &chat.status.opencode_models {
            return models;
        }
    }
    catalogue(setup, &chat.meta)
}

fn is_default(m: &ModelInfo) -> bool {
    m.is_default || m.id.eq_ignore_ascii_case("default")
}

fn find<'a>(models: &'a [ModelInfo], id: Option<&str>) -> Option<&'a ModelInfo> {
    models.iter().find(|m| match id {
        None | Some("default") => is_default(m),
        Some(s) => m.id == s,
    })
}

pub(super) fn selection<'a>(models: &'a [ModelInfo], id: Option<&str>) -> Option<&'a ModelInfo> {
    ModelInfo::lookup(models, id).filter(|m| !m.unavailable)
}

pub(super) fn other_source<'a>(provider: ProviderKind, models: &'a [ModelInfo], settings: &ProviderSettings) -> Option<&'a str> {
    let model = selection(models, settings.model.as_deref()).filter(|_| provider == ProviderKind::Kimi)?;
    Some(model.description.as_str()).filter(|source| !source.trim().is_empty())
}

fn display_name(provider: ProviderKind, name: &str) -> String {
    let native = provider == ProviderKind::Claude;
    let name = name.strip_prefix("Claude · ").or_else(|| name.strip_prefix("Codex · ")).or_else(|| name.strip_prefix("Claude ").filter(|_| native)).unwrap_or(name);
    if let Some(id) = name.strip_prefix("claude-") {
        let mut terms: Vec<_> = id.split('-').collect();
        if terms.last().is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())) {
            terms.pop();
        }
        let family = |v: &str| match v {
            "opus" => Some("Opus"),
            "haiku" => Some("Haiku"),
            "sonnet" => Some("Sonnet"),
            _ => None,
        };
        let model = match terms.as_slice() {
            [family_id, major, minor] if family(family_id).is_some() => Some((family_id, *major, Some(*minor))),
            [major, minor, family_id] => Some((family_id, *major, Some(*minor))),
            [family_id, major] if family(family_id).is_some() => Some((family_id, *major, None)),
            [major, family_id] => Some((family_id, *major, None)),
            _ => None,
        };
        if let Some((family_id, major, minor)) = model {
            if let Some(family) = family(family_id).filter(|_| major.parse::<u8>().is_ok() && minor.is_none_or(|m| m.parse::<u8>().is_ok())) {
                let maker = if native { "" } else { "Claude " };
                return format!("{maker}{family} {major}{}", minor.map(|m| format!(".{m}")).unwrap_or_default());
            }
        }
    }
    if let Some(id) = name.strip_prefix("gpt-") {
        let mut parts = id.split('-');
        let mut s = String::with_capacity(name.len());
        s.push_str("GPT-");
        s.push_str(parts.next().unwrap_or_default());
        for part in parts {
            s.push(' ');
            s.push_str(if part == "codex" { "Codex" } else { part });
        }
        return s;
    }
    name.to_owned()
}

pub(super) fn label(l: Lang, provider: ProviderKind, model: &ModelInfo) -> String {
    let raw = l.pick(&model.label);
    let name = raw.trim().strip_prefix("Default (").and_then(|s| s.strip_suffix(')')).or_else(|| raw.strip_prefix("Default · ")).unwrap_or(raw.trim());
    if name.eq_ignore_ascii_case("default") || name.is_empty() {
        if model.id == "default" {
            String::new()
        } else {
            display_name(provider, &model.id)
        }
    } else {
        display_name(provider, name)
    }
}

pub(super) fn choice_label(l: Lang, provider: ProviderKind, model: &ModelInfo) -> String {
    let name = label(l, provider, model);
    if provider == ProviderKind::ZCode && name != model.id {
        if let Some((source, _)) = model.id.split_once('/') {
            let source = match source {
                "account:zai-start-plan" => "Start Plan",
                "account:zai-individual-coding-plan" => "Coding Plan",
                _ => source,
            };
            return format!("{name} · {source}");
        }
    }
    name
}

pub(super) fn effort(l: Lang, id: &str) -> String {
    let s = l.pick(id);
    match s.as_ref() {
        "none" if l.0 => "Без рассуждений".into(),
        "minimal" if l.0 => "Минимальное".into(),
        "low" if l.0 => "Низкое".into(),
        "medium" if l.0 => "Среднее".into(),
        "high" if l.0 => "Высокое".into(),
        "max" if l.0 => "Максимальное".into(),
        "xhigh" => l.t(L::ExtraHigh).into(),
        _ => {
            let mut chars = s.chars();
            chars.next().map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())).unwrap_or_default()
        }
    }
}

pub(super) fn names(l: Lang, provider: ProviderKind, models: &[ModelInfo], settings: &ProviderSettings) -> (String, String) {
    let model = selection(models, settings.model.as_deref());
    let name = model.map(|m| label(l, provider, m)).or_else(|| settings.model.as_deref().map(|s| display_name(provider, &l.pick(s)))).filter(|s| !s.is_empty() && s != "default").unwrap_or_else(|| l.t(L::DefaultModel).into());
    let level = settings.effort.as_deref().filter(|s| *s != "default").or_else(|| model?.default_effort.as_deref()).filter(|s| *s != "default").map_or_else(|| l.t(L::DefaultEffort).into(), |s| effort(l, s));
    let name = if settings.fast { format!("{name} · Fast") } else { name };
    (name, level)
}

pub(super) fn supports_fast(models: &[ModelInfo], settings: &ProviderSettings) -> bool {
    selection(models, settings.model.as_deref()).is_some_and(|model| model.supports_fast)
}

pub(super) fn default_model(models: &[ModelInfo]) -> Option<String> {
    find(models, None).filter(|m| m.id != "default").map(|m| m.id.clone())
}

fn recommended(model: &ModelInfo) -> Option<&str> {
    model.default_effort.as_deref().filter(|s| !s.is_empty() && *s != "default")
}

pub(super) fn catalogue_status(l: Lang, models: &[ModelInfo], id: Option<&str>) -> &'static str {
    match (l.0, id.is_some() && ModelInfo::lookup(models, id).is_some_and(|m| m.unavailable)) {
        (true, true) => "Недоступна",
        (false, true) => "Unavailable",
        (true, false) => "Не удалось проверить",
        (false, false) => "Unverified",
    }
}

fn context_model<'a>(models: &'a [ModelInfo], id: Option<&'a str>) -> Option<&'a str> {
    selection(models, id).map(|m| m.id.as_str()).or(id).filter(|id| !id.is_empty() && *id != "default")
}

impl Chat {
    pub(super) fn context_usage(&self, models: &[ModelInfo]) -> Option<ContextUsage> {
        let usage = self.status.context?;
        let applied = self.status.applied.as_ref().or_else(|| self.status.ready.as_ref().map(|r| &r.settings))?;
        let next = self.next_settings(models);
        let last_known = self.last_known_model(&next);
        let selected = last_known.or_else(|| context_model(models, next.model.as_deref()));
        if next.awaiting_catalog || selected != context_model(models, applied.model.as_deref()) {
            return None;
        }
        if let Some(reported) = self.status.effective_model.as_deref() {
            if self.status.measured_model.as_deref() != Some(reported) && selected.is_some() && selected != context_model(models, Some(reported)) {
                return None;
            }
        }
        Some(usage)
    }

    fn last_known_model(&self, next: &ProviderSettings) -> Option<&str> {
        let offline = self.meta.provider.uses_cli_policy() && next.model.is_none() && self.status.connection.is_none();
        self.status.applied.as_ref().filter(|_| offline)?.model.as_deref().filter(|id| *id != "default")
    }

    pub(super) fn next_settings(&self, models: &[ModelInfo]) -> ProviderSettings {
        let mut next = self.meta.settings.clone();
        if self.meta.provider.pin_default() && next.model.is_none() && !next.awaiting_catalog {
            next.model.clone_from(&self.applied().model);
        }
        if next.model.as_deref().is_some_and(|id| id != "default") && !next.awaiting_catalog {
            if let Some(resolved) = selection(models, next.model.as_deref()) {
                next.model = Some(resolved.id.clone());
            }
        }
        if !next.awaiting_catalog && next.effort.as_deref().is_none_or(|s| s == "default") {
            next.effort = selection(models, next.model.as_deref()).and_then(recommended).map(str::to_owned);
        }
        next
    }

    pub(super) fn applied(&self) -> &ProviderSettings {
        self.status.applied.as_ref().or_else(|| self.status.ready.as_ref().map(|r| &r.settings)).unwrap_or(&self.meta.settings)
    }
}

impl App {
    pub(super) fn manage_providers(&mut self) {
        self.show(Panel::Settings, Rect::default());
        self.start_category(preferences::Page::Providers);
    }

    pub(super) fn model_names(&self, c: &Chat) -> (String, String) {
        let models = chat_catalogue(&self.setup, c);
        self.model_names_for(c, models, &c.next_settings(models))
    }

    pub(super) fn model_names_for(&self, c: &Chat, models: &[ModelInfo], next: &ProviderSettings) -> (String, String) {
        let (mut name, mut level) = names(self.lang(), c.meta.provider, models, next);
        if c.meta.provider.is_opencode() {
            if let Some(label) = name.strip_prefix("OpenCode · ") {
                name = label.to_owned();
            }
        }
        if c.meta.provider.requires_model() && next.model.is_none() {
            name = self.lang().t(L::PickModel).into();
            level = self.lang().t(L::DefaultEffort).into();
        } else if let Some(known) = c.last_known_model(next) {
            let known = find(models, Some(known)).map_or_else(|| display_name(c.meta.provider, known), |m| label(self.lang(), c.meta.provider, m));
            name = format!("{known} · {}", self.lang().t(L::LastKnown));
        } else if c.meta.provider == ProviderKind::ZCode {
            if let Some(model) = selection(models, next.model.as_deref()) {
                name = choice_label(self.lang(), c.meta.provider, model);
            }
        } else if next.awaiting_catalog && next.model.is_none() {
            name = c.meta.provider.suggested_model().into();
        }
        if next.awaiting_catalog || next.model.is_some() && models.is_empty() || !models.is_empty() && !next.available(models) {
            name = format!("⚠ {name}");
        }
        (name, level)
    }

    fn catalogue_loading(&self, meta: &SessionMeta) -> bool {
        let target = &meta.root.target;
        match self.setup.get(&(meta.provider, target.clone(), meta.history.login)) {
            Some(ProviderSetup::Checking) => true,
            Some(ProviderSetup::Unknown) if meta.provider == ProviderKind::ZCode => true,
            Some(_) => false,
            None => (meta.history.login.is_none() || meta.provider == ProviderKind::ZCode) && self.hosts.get(target).map_or(target.is_local(), |status| matches!(status, HostStatus::Connecting | HostStatus::Ready(_))),
        }
    }

    pub(super) fn model_available(&mut self, id: SessionId) -> bool {
        let Some(c) = self.chats.get(&id) else { return false };
        if !self.settings.enabled(c.meta.provider) {
            self.manage_providers();
            return false;
        }
        let models = chat_catalogue(&self.setup, c);
        let settings = &c.meta.settings;
        let missing = c.meta.provider == ProviderKind::ZCode && models.iter().all(|m| m.unavailable);
        if missing && settings.model.is_some() && self.catalogue_loading(&c.meta) {
            if settings.awaiting_catalog {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.meta.settings.awaiting_catalog = false;
                    if c.persisted {
                        c.saving_settings += 1;
                        self.effects.push(Effect::EditSession { session: id, edit: SessionEdit::Settings(c.meta.settings.clone()) });
                    }
                }
            }
            return true;
        }
        if (settings.awaiting_catalog || missing || c.meta.provider.is_opencode() && models.is_empty()) && self.catalogue_loading(&c.meta) {
            self.error(self.lang().t(L::ModelsLoading));
            return false;
        }
        if missing {
            self.show(Panel::Setup(id), Rect::default());
            return false;
        }
        if settings.awaiting_catalog || !models.is_empty() && !settings.available(models) || c.meta.provider.requires_model() && (settings.model.is_none() || models.is_empty()) {
            self.show(Panel::Select(id, Selector::Effort), Rect::default());
            return false;
        }
        true
    }

    pub(super) fn model_choices(&self, c: &Chat, selector: Selector) -> Vec<Item> {
        let l = self.lang();
        let m = &c.meta;
        let models = chat_catalogue(&self.setup, c);
        let mut rows = vec![];
        let default = |name: String| if name.is_empty() { l.t(L::ProviderDefault).into() } else { format!("{} · {name}", l.t(L::ProviderDefault)) };
        let mut add = |name: String, choice, checked, help: &str| {
            let mut item = Item::new(name, Action::Pick(m.id, choice)).tip(l.pick(help));
            item.checked = Some(checked);
            rows.push(item)
        };
        let next = c.next_settings(models);
        if !self.settings.enabled(m.provider) {
            rows.push(Item::new(l.t(L::EnableProvider), Action::ManageProviders));
            return rows;
        }
        if selector == Selector::Effort {
            return self.tuning_choices(c, models, &next);
        }
        let current = next.model.as_deref();
        let first = find(models, None).filter(|m| !m.unavailable);
        let description = first.map_or("", |v| v.description.as_str());
        let description = if !description.is_empty() {
            description
        } else if l.0 {
            "Модель выбирает провайдер"
        } else {
            "The provider chooses the model"
        };
        let separate_default = m.provider == ProviderKind::Claude && first.is_some_and(|v| v.id != "default");
        let automatic = current.is_none() || current == Some("default") || !separate_default && find(models, current).is_some_and(is_default);
        if !m.provider.requires_model() {
            add(default(first.filter(|_| !separate_default).map(|v| label(l, m.provider, v)).unwrap_or_default()), Choice::Model(m.provider, None), !next.awaiting_catalog && automatic, description);
        }
        for model in models.iter().filter(|v| !v.unavailable && (m.provider.requires_model() || !is_default(v) || separate_default && v.id != "default")) {
            add(choice_label(l, m.provider, model), Choice::Model(m.provider, Some(model.id.clone())), current == Some(&model.id), &model.description)
        }
        let unconfigured = self.needs_model_provider(&m.quota_scope());
        if models.is_empty() && !unconfigured {
            let status = match self.setup.get(&(m.provider, m.root.target.clone(), m.history.login)) {
                Some(ProviderSetup::SignedOut { .. }) => L::SignedOut,
                Some(ProviderSetup::Desktop { .. }) => L::DesktopDetected,
                Some(ProviderSetup::Incompatible { .. }) => L::IncompatibleCli,
                Some(ProviderSetup::Missing { .. }) => L::Missing,
                Some(ProviderSetup::Foreign { .. }) => L::Foreign,
                Some(ProviderSetup::Failed { .. }) => L::CheckFailed,
                Some(ProviderSetup::Checking) => L::Checking,
                _ => L::NoData,
            };
            rows.insert(0, Item::new(l.t(status), Action::Disabled).decor(Decor::Diagnostic));
            let check = if m.provider.uses_acp() || m.provider.starts_on_demand() || m.provider.is_opencode() || m.history.login.is_some() { Action::LoginRefresh(m.quota_scope()) } else { Action::Check(m.root.target.clone()) };
            rows.push(Item::new(l.t(L::Setup), check));
        }
        if m.provider.is_opencode() {
            rows.insert(0, self.open_control_item(&m.root.target, Some(c)));
        }
        if m.provider.is_opencode() && !models.is_empty() {
            if c.status.turn.is_some() && (next.model != c.applied().model || next.effort != c.applied().effort) {
                let (active, level) = self.model_names_for(c, models, c.applied());
                rows.insert(0, Item::new(format!("{} · {active} · {level}", l.t(L::Applied)), Action::Disabled).decor(Decor::Diagnostic));
                rows.insert(1, Item::new(if l.0 { "Для следующего хода" } else { "For the next turn" }, Action::Disabled).decor(Decor::Heading));
            }
            let hint = if l.0 { "Оплата зависит от выбранного поставщика модели в OpenCode." } else { "Billing depends on the selected OpenCode model provider." };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
        }
        if m.provider == ProviderKind::ZCode && models.iter().any(|m| !m.unavailable) {
            let hint = if l.0 { "Проверьте источник оплаты в ZCode перед отправкой." } else { "Check the billing source in ZCode before sending." };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
        }
        if unconfigured {
            rows.insert(0, Item::new(l.t(L::ModelProviderNeeded), Action::Disabled).tip(self.model_provider_help(&m.root.target)).decor(Decor::Diagnostic));
            rows.extend(self.sign_in_rows(&m.quota_scope()));
            rows.push(Item::new(l.t(L::CheckAgain), Action::LoginRefresh(m.quota_scope())));
            rows.push(self.model_provider_guide());
        } else if m.provider.requires_model() && next.model.is_none() {
            rows.insert(0, Item::new(l.t(L::PickModel), Action::Disabled).decor(Decor::Diagnostic));
        } else if next.awaiting_catalog || next.model.is_some() && models.is_empty() || !models.is_empty() && !next.available(models) {
            let (name, level) = self.model_names(c);
            rows.insert(0, Item::new(l.t(L::ChooseModel), Action::Disabled).decor(Decor::Diagnostic));
            let diagnosis = if next.awaiting_catalog || selection(models, current).is_none() { catalogue_status(l, models, current) } else { l.t(L::ModelUnavailable) };
            rows.insert(0, Item::new(format!("{name} · {level} · {diagnosis}"), Action::Disabled).decor(Decor::Heading));
        }
        rows.extend(self.project_model_items(c));
        if m.provider == ProviderKind::Qwen {
            rows.push(Item::new(if l.0 { "Выбор применяется со следующего хода. Проверьте тариф модели в Qwen Code." } else { "Changes apply next turn. Check the model’s billing plan in Qwen Code." }, Action::Disabled).decor(Decor::Footnote));
        }
        if m.provider == ProviderKind::Kimi && models.iter().any(|model| !model.description.is_empty()) {
            rows.push(Item::new(if l.0 { "Другие поставщики могут списывать отдельно" } else { "Other providers may charge separately" }, Action::Disabled).decor(Decor::Footnote));
        }
        if m.provider.is_opencode() {
            let scope = m.quota_scope();
            rows.push(Item::new(format!("{} · {}", l.t(L::Accounts), l.target(&scope.target)), Action::Open(Panel::Login(scope.clone()))).value(self.opencode_status(&scope)));
        }
        if matches!(m.provider, ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi) {
            if let Some(index) = self.targets.iter().position(|t| t == &m.root.target) {
                let scope = m.quota_scope();
                let status = self.sign_in.status(&scope, l).unwrap_or_else(|| match self.setup.get(&(m.provider, scope.target.clone(), scope.login)) {
                    Some(ProviderSetup::SignedOut { .. }) => l.t(L::LoginRequired),
                    Some(ProviderSetup::Ready { .. }) => l.t(L::Ready),
                    _ => l.t(L::Setup),
                });
                rows.push(Item::new(format!("{} · {}", l.t(L::Accounts), l.target(&scope.target)), Action::Setting(Setting::InspectHost(m.provider, index))).value(status));
            } else {
                rows.push(self.account_link());
            }
        }
        if !m.provider.supports_profiles() {
            return rows;
        }
        rows.push(Item::new(format!("{} · {}", l.t(L::Accounts), self.login_name(&m.quota_scope())), Action::Open(Panel::Accounts(Some(m.id)))));
        rows
    }

    fn project_model_items(&self, chat: &Chat) -> Vec<Item> {
        let m = &chat.meta;
        let mut rows = vec![];
        let Some(project) = self.projects.iter().find(|p| p.id == m.project && !p.archived && p.workspaces.iter().any(|w| w.id == m.workspace && w.root == m.root)) else { return rows };
        if !self.settings.enabled(m.provider) {
            return rows;
        }
        let l = self.lang();
        let models = chat_catalogue(&self.setup, chat);
        let next = chat.next_settings(models);
        let saved = self.settings.project_model(m);
        let context = format!("{} · {} · {}", project.name, l.target(&m.root.target), m.provider.label());
        if let Some(model) = selection(models, next.model.as_deref()).filter(|v| !v.id.is_empty() && v.id != "default" && next.available(models)) {
            let rule = ProjectModel { project: m.project, target: m.root.target.clone(), provider: m.provider, model: model.id.clone(), effort: next.effort.clone() };
            if saved != Some(&rule) {
                let title = if l.0 { "Для новых чатов проекта" } else { "Use for new project chats" };
                let (_, level) = names(l, m.provider, models, &next);
                rows.push(Item::new(title, Action::ProjectModel(m.id, Arc::new(rule), true)).help(format!("{} · {level}", choice_label(l, m.provider, model))));
            }
        }
        if let Some(rule) = saved {
            let clear = if l.0 { "Убрать настройку проекта" } else { "Remove project default" };
            let level = rule.effort.as_deref().map_or_else(|| l.t(L::DefaultEffort).into(), |id| effort(l, id));
            rows.push(Item::new(clear, Action::ProjectModel(m.id, Arc::new(rule.clone()), false)).help(format!("{} · {level}", rule.model)));
        }
        if !rows.is_empty() {
            rows.insert(0, Item::new(context, Action::Disabled).decor(Decor::Heading));
        }
        rows
    }

    pub(super) fn set_project_model(&mut self, id: SessionId, rule: Arc<ProjectModel>, save: bool) {
        let Some(chat) = self.chats.get(&id) else { return };
        let action = Action::ProjectModel(id, rule.clone(), save);
        if !self.project_model_items(chat).iter().any(|item| item.action == action) {
            self.error(if self.lang().0 {
                "Выбор модели для проекта устарел. Откройте список моделей и выберите заново."
            } else {
                "The project model selection is out of date. Reopen the model list and select again."
            });
            return;
        }
        self.settings.project_models.retain(|r| !r.applies_to(&chat.meta));
        if save {
            self.settings.project_models.push((*rule).clone());
        }
        self.save_settings();
        self.focus_field(Field::Composer(id));
    }

    pub(super) fn switch_provider(&mut self, id: SessionId, provider: ProviderKind) {
        let Some(p) = self.popup.as_ref() else { return };
        let (session, selector) = match p.kind {
            Panel::ProviderList(Some(id)) => (id, Selector::Model),
            Panel::Select(id, s @ (Selector::Model | Selector::Effort)) => (id, s),
            _ => return,
        };
        if session != id || !self.settings.enabled(provider) || !self.chats.get(&id).is_some_and(|c| !c.started && c.meta.provider != provider) {
            return;
        }
        let anchor = p.anchor;
        let Some(chat) = self.chats.get(&id) else { return };
        let mut scroll = p.provider_scroll.clone();
        scroll.entry(chat.meta.provider).or_insert(p.scroll.offset());
        self.focus_field(Field::Composer(id));
        self.choose(id, Choice::Model(provider, None));
        if let Some(id) = self.current() {
            self.show(Panel::Select(id, selector), anchor);
            if let Some(p) = &mut self.popup {
                p.provider_scroll = scroll;
                if let Some(offset) = p.provider_scroll.get(&provider) {
                    p.scroll.jump(*offset);
                    p.reveal = false;
                }
            }
        }
    }
}
