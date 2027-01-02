use super::*;

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    stale: HashMap<QuotaScope, L>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Review {
    pub(super) id: SessionId,
    scope: QuotaScope,
    model: Option<String>,
    profile: QuotaProfile,
    generation: u64,
    pub(super) reason: L,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Inspect,
    Connect,
    Check,
    Model,
    Environments,
    Switch(ProviderKind),
}

impl State {
    pub(super) fn host_changed(&mut self, target: &Target, status: &HostStatus, profiles: &[SavedLogin]) {
        self.generation = token();
        if matches!(status, HostStatus::Lost { .. } | HostStatus::Idle) {
            for entry in profiles.iter().filter(|p| &p.scope.target == target) {
                self.stale.insert(entry.scope.clone(), L::StaleCatalogue);
            }
            for provider in ProviderKind::all_providers() {
                self.stale.insert(QuotaScope { login: None, provider, target: target.clone() }, L::StaleCatalogue);
            }
        }
    }

    pub(super) fn targets_changed(&mut self, targets: &[Target]) {
        self.generation = token();
        self.stale.retain(|scope, _| targets.contains(&scope.target));
    }

    pub(super) fn is_stale(&self, target: &Target, provider: ProviderKind) -> bool {
        self.stale.contains_key(&QuotaScope { login: None, provider, target: target.clone() })
    }

    pub(super) fn setup_changed(&mut self, target: &Target, provider: ProviderKind, login: Option<u64>) {
        self.generation = token();
        self.stale.remove(&QuotaScope { login, provider, target: target.clone() });
    }

    pub(super) fn accounts_changed(&mut self, old: &QuotaCache, next: &QuotaCache) {
        for entry in old.entries() {
            if entry.account.is_some() && old.profile(&entry.scope) != next.profile(&entry.scope) {
                self.stale.insert(entry.scope.clone(), L::AccountChanged);
            }
        }
    }
}

impl App {
    pub(super) fn before_send(&self, c: &Chat) -> Option<Arc<Review>> {
        let provider = c.meta.provider;
        if c.started || c.scope != Scope::Foreground || !self.settings.enabled(provider) {
            return None;
        }
        let original = &c.meta.root.target;
        let target = self.targets.iter().find(|t| *t == original);
        let scope = QuotaScope { login: c.meta.history.login, provider, target: target.unwrap_or(original).clone() };
        let reason = match (target, self.hosts.get(original)) {
            (None, _) => L::NoDistro,
            (_, Some(HostStatus::Lost { .. } | HostStatus::Idle)) => L::HostUnavailable,
            (_, Some(HostStatus::Connecting)) => return None,
            (Some(t), Some(HostStatus::Ready(f))) if t.accepts(c.meta.facts.as_deref(), f).is_err() => L::HostMismatch,
            _ if self.needs_model_provider(&scope) => L::ModelProviderNeeded,
            _ => match self.setup.get(&(provider, original.clone(), c.meta.history.login)) {
                Some(ProviderSetup::Desktop { .. }) => L::DesktopDetected,
                Some(ProviderSetup::Incompatible { .. }) => L::IncompatibleCli,
                Some(ProviderSetup::Missing { .. }) => L::CliMissing,
                Some(ProviderSetup::Foreign { .. }) => L::CliForeign,
                Some(ProviderSetup::SignedOut { .. }) => L::LoginRequired,
                Some(ProviderSetup::Failed { .. }) => L::CheckFailed,
                Some(ProviderSetup::Ready { models, .. }) => {
                    let settings = &c.meta.settings;
                    if provider.requires_model() && settings.model.is_none() {
                        L::UnverifiedModel
                    } else if let Some(reason) = self.availability.stale.get(&scope) {
                        *reason
                    } else if settings.awaiting_catalog || settings.model.is_some() && models.is_empty() || !models.is_empty() && !settings.available(models) {
                        match ModelInfo::lookup(models, settings.model.as_deref()) {
                            Some(model) if model.unavailable => L::UnavailableModel,
                            Some(_) if !settings.awaiting_catalog => L::ModelUnavailable,
                            _ => L::UnverifiedModel,
                        }
                    } else {
                        self.unexpected_model(c, models)?
                    }
                }
                _ if provider.uses_acp() => L::Setup,
                _ => return None,
            },
        };
        Some(Arc::new(Review { id: c.meta.id, model: c.meta.settings.model.clone(), profile: self.quota.profile(&scope), scope, generation: self.availability.generation, reason }))
    }

    pub(super) fn needs_model_provider(&self, scope: &QuotaScope) -> bool {
        scope.provider == ProviderKind::ZCode
            && match self.setup.get(&(scope.provider, scope.target.clone(), scope.login)) {
                Some(ProviderSetup::Ready { models, .. }) => models.iter().all(|m| m.unavailable),
                Some(ProviderSetup::SignedOut { .. }) => true,
                _ => false,
            }
    }

    pub(super) fn model_provider_help(&self, target: &Target) -> &'static str {
        self.lang().t(if target.is_local() { L::ModelProviderHelp } else { L::ModelProviderHelpWsl })
    }

    pub(super) fn zcode_account(&self, scope: &QuotaScope) -> bool {
        scope.provider == ProviderKind::ZCode && matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::Ready { models, .. }) if models.iter().any(|m| !m.unavailable && m.id.starts_with("account:")))
    }

    pub(super) fn model_provider_guide(&self) -> Item {
        Item::new(self.lang().t(L::ModelProviderGuide), Action::AuthGuide("https://zcode.z.ai/en/docs/configuration"))
    }

    fn unexpected_model(&self, c: &Chat, models: &[ModelInfo]) -> Option<L> {
        let provider = c.meta.provider;
        if c.chosen_model || models.is_empty() || self.settings.project_model(&c.meta).is_some() || self.settings.defaults(provider).model != DefaultModel::Suggested {
            return None;
        }
        let selected = ModelInfo::lookup(models, c.meta.settings.model.as_deref()).map(|m| &m.id);
        match provider.suggestion(models) {
            Some(suggested) => (c.inherited_model && selected != Some(&suggested.id)).then_some(L::ModelDiffers),
            None if selected == ModelInfo::flagged_default(models).map(|m| &m.id) => Some(L::ModelSubstituted),
            None => Some(L::ModelDiffers),
        }
    }

    pub(super) fn checking_install(&self, target: &Target) -> bool {
        self.installation.iter().any(|((_, t), at)| t == target && at.is_some())
    }
    pub(super) fn check_install(&mut self, target: Target) {
        if self.checking_install(&target) || !self.targets.contains(&target) {
            return;
        }
        let until = Instant::now() + Duration::from_secs(45);
        for provider in self.settings.enabled_providers() {
            self.installation.insert((provider, target.clone()), Some(until));
            if !provider.managed_cli() {
                self.effects.push(Effect::CheckProfile(QuotaScope { provider, target: target.clone(), login: None }));
            }
        }
        if self.settings.enabled_providers().any(|p| p.managed_cli()) {
            self.effects.push(Effect::RefreshSetup { target });
        }
    }

    pub(super) fn diagnose(&mut self, review: Arc<Review>, step: Step) {
        let id = review.id;
        if self.current() != Some(id) || self.chats.get(&id).and_then(|c| self.before_send(c)).as_ref() != Some(&review) {
            return;
        }
        if step == Step::Inspect {
            if self.popup.is_none() {
                self.show(Panel::Setup(id), Rect::default());
            }
            return;
        }
        let Some(p) = self.popup.as_ref().filter(|p| p.kind == Panel::Setup(id)) else { return };
        let target = review.scope.target.clone();
        if !self.targets.contains(&target) || !p.entries.iter().any(|i| i.action == Action::Diagnose(review.clone(), step)) {
            return;
        }
        match step {
            Step::Connect => self.effects.push(Effect::ConnectTarget { target }),
            Step::Check if review.scope.login.is_some() => self.check_login(review.scope.clone()),
            Step::Check if matches!(review.reason, L::DesktopDetected | L::IncompatibleCli | L::CliMissing | L::CliForeign | L::CheckFailed | L::ModelProviderNeeded) => self.recheck_provider(review.scope.provider, target),
            Step::Check if review.scope.provider.uses_acp() || review.scope.provider.starts_on_demand() => self.check_login(review.scope.clone()),
            Step::Check => self.check_install(target),
            Step::Model => self.show(Panel::Select(id, Selector::Model), Rect::default()),
            Step::Environments => {
                self.show(Panel::Settings, Rect::default());
                self.category(preferences::Page::Hosts);
                if let Some(index) = self.targets.iter().position(|t| t == &target) {
                    self.setting(Setting::Details(index));
                    self.refresh_choices();
                }
            }
            Step::Switch(provider) => {
                if self.ready_alternative(review.scope.provider, &target) == Some(provider) {
                    self.popup = None;
                    self.choose(id, Choice::Model(provider, None));
                    if let Some(current) = self.current() {
                        self.focus_field(Field::Composer(current));
                    }
                }
            }
            Step::Inspect => {}
        }
    }

    fn ready_alternative(&self, current: ProviderKind, target: &Target) -> Option<ProviderKind> {
        self.settings.enabled_providers().filter(|p| p.managed_cli()).find(|&provider| {
            let login = self.settings.default_login(provider, target);
            let scope = QuotaScope { provider, login, target: target.clone() };
            provider != current && !self.availability.stale.contains_key(&scope) && matches!(self.setup.get(&(provider, target.clone(), login)), Some(ProviderSetup::Ready { .. }))
        })
    }

    pub(super) fn install_rows(&self, rows: &mut Vec<Item>, provider: ProviderKind, target: &Target, tools: Option<syntra_core::maintenance::InstallTools>) {
        let l = self.lang();
        if provider.is_opencode() {
            let minimum = provider.cli_support().minimum;
            let hint = if l.0 {
                format!("Установите OpenCode CLI {minimum} или новее в выбранной среде. При необходимости укажите путь в настройках провайдера.")
            } else {
                format!("Install OpenCode CLI {minimum} or later in the selected environment. Set the executable path in provider settings if needed.")
            };
            let url = "https://github.com/anomalyco/opencode/releases";
            rows.push(Item::new(hint, Action::Setting(Setting::Inspect(provider))).decor(Decor::Footnote));
            rows.push(Item::new(url, Action::CopyCommand(url.into())).value(l.t(L::Copy)).decor(Decor::Command));
            return;
        }
        if provider == ProviderKind::Antigravity {
            let hint = if l.0 { "Установите Antigravity CLI или выберите файл agy в настройках Antigravity." } else { "Install the Antigravity CLI or select the agy executable in Antigravity settings." };
            rows.push(Item::new(hint, Action::Setting(Setting::Inspect(provider))).decor(Decor::Footnote));
            return;
        }
        if provider == ProviderKind::ZCode {
            let hint = if l.0 { "Укажите путь к ZCode Agent CLI с поддержкой app-server в настройках провайдера." } else { "Choose a ZCode Agent CLI with app-server support in provider settings." };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
            return;
        }
        let windows = target.is_local() && cfg!(windows);
        if !windows {
            let hint = if l.0 { "Для nvm добавьте папку Node в PATH оболочки входа или разместите CLI в ~/.local/bin." } else { "For nvm, add the Node directory to your login PATH or put the CLI in ~/.local/bin." };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
        }
        use syntra_core::maintenance::Installer;
        let Some(npm) = Installer::Npm.command(provider, windows) else { return };
        let winget_command = provider.winget_command().or_else(|| Installer::WinGet.command(provider, windows));
        let copy = |text: &str| Item::new(text, Action::CopyCommand(text.into())).value(l.t(L::Copy)).decor(Decor::Command);
        let repair = self.npm_recovery(provider, target);
        let recovering = repair.is_some();
        rows.extend(repair);
        if let Some(tools) = tools {
            let winget = tools.winget && windows && winget_command.is_some();
            if !tools.npm {
                rows.push(Item::new(if l.0 { "В этой среде не найден npm с Node.js." } else { "npm with Node.js was not found in this environment." }, Action::Disabled).decor(Decor::Footnote));
            } else if winget && !recovering {
                rows.push(Item::new(if l.0 { "Выберите один способ установки." } else { "Choose one installation method." }, Action::Disabled).decor(Decor::Footnote));
            }
            if winget {
                if let Some(command) = winget_command {
                    rows.push(copy(command));
                }
            }
            if tools.npm && !recovering {
                rows.push(copy(npm));
            }
            if winget || tools.npm {
                return;
            }
        } else if recovering {
            return;
        }
        let url = match provider {
            ProviderKind::Claude => "https://code.claude.com/docs/en/setup",
            ProviderKind::Codex => "https://github.com/openai/codex#quickstart",
            ProviderKind::Qwen => "https://github.com/QwenLM/qwen-code",
            ProviderKind::Kimi => "https://www.kimi.com/code/docs/en/",
            ProviderKind::Antigravity | ProviderKind::Acp(_) | ProviderKind::ZCode => return,
        };
        rows.push(copy(url).help(if l.0 { "Инструкция по установке" } else { "Installation guide" }));
    }

    fn install_help(&self, provider: ProviderKind, target: &Target, setup: Option<&ProviderSetup>, review: Option<&Arc<Review>>) -> Vec<Item> {
        let l = self.lang();
        let tools = match setup {
            Some(ProviderSetup::Missing { tools, .. } | ProviderSetup::Foreign { tools, .. }) => *tools,
            Some(ProviderSetup::Desktop { .. }) => None,
            _ => return Vec::new(),
        };
        let mut rows = Vec::new();
        if let Some(repair) = self.npm_recovery(provider, target) {
            rows.push(Item::new(repair.detail, Action::Disabled).decor(Decor::Footnote));
        }
        self.install_rows(&mut rows, provider, target, tools);
        let Some(review) = review else {
            rows.push(Item::new(l.t(L::Settings), Action::Open(Panel::Settings)));
            return rows;
        };
        if let Some(other) = self.ready_alternative(provider, target) {
            let label = if l.0 { "Перейти на" } else { "Switch to" };
            rows.push(Item::new(format!("{label} {}", other.display_name()), Action::Diagnose(review.clone(), Step::Switch(other))));
        }
        rows.push(Item::new(preferences::Page::Hosts.label(l), Action::Diagnose(review.clone(), Step::Environments)));
        rows
    }

    pub(super) fn setup_items(&self, chat: &Chat) -> Vec<Item> {
        let l = self.lang();
        let row = |key, action| Item::new(l.t(key), action);
        let provider = chat.meta.provider;
        let original = &chat.meta.root.target;
        let target = self.targets.iter().find(|t| *t == original).unwrap_or(original);
        let mut rows = vec![Item::new(format!("{} · {}", provider.label(), l.target(target)), Action::Disabled).decor(Decor::Heading)];
        if !self.settings.enabled(provider) {
            rows.push(row(L::EnableProvider, Action::ManageProviders));
            return rows;
        }
        if !chat.started && matches!(self.hosts.get(target), Some(HostStatus::Connecting)) {
            rows.push(row(L::Connecting, Action::Disabled));
            return rows;
        }
        let review = self.before_send(chat);
        if chat.meta.history.login.is_none() && !review.as_ref().is_some_and(|r| matches!(r.reason, L::HostUnavailable | L::HostMismatch | L::NoDistro)) {
            let setup = self.setup.get(&(provider, target.clone(), None));
            let current = if matches!(setup, Some(ProviderSetup::Checking)) && self.checking_install(target) { self.maintenance.last_setup(provider, target) } else { setup };
            let diagnosis = match current {
                Some(ProviderSetup::Desktop { reason } | ProviderSetup::Incompatible { reason } | ProviderSetup::Failed { reason }) => Some(reason.as_str()),
                Some(ProviderSetup::Missing { searched, .. }) => Some(searched.as_str()),
                Some(ProviderSetup::Foreign { found, .. }) => Some(found.as_str()),
                _ => None,
            };
            if let Some(reason) = diagnosis {
                rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Diagnostic));
                let check = if self.checking_install(target) { Action::Disabled } else { review.as_ref().map_or_else(|| Action::Check(target.clone()), |r| Action::Diagnose(r.clone(), Step::Check)) };
                rows.push(Item::new(
                    if self.checking_install(target) {
                        l.t(L::Checking)
                    } else if l.0 {
                        "Проверить снова"
                    } else {
                        "Check again"
                    },
                    check,
                ));
                rows.push(Item::new(if l.0 { "Настроить провайдера" } else { "Configure provider" }, Action::Setting(Setting::Inspect(provider))));
                rows.extend(self.install_help(provider, target, current, review.as_ref()));
                return rows;
            }
        }
        let scope = QuotaScope { provider, target: target.clone(), login: chat.meta.history.login };
        if self.needs_model_provider(&scope) && !review.as_ref().is_some_and(|r| matches!(r.reason, L::HostUnavailable | L::HostMismatch | L::NoDistro)) {
            rows.push(Item::new(self.model_provider_help(target), Action::Disabled).decor(Decor::Diagnostic));
            rows.extend(self.sign_in_rows(&scope));
            let check = review.map_or(Action::LoginRefresh(scope), |r| Action::Diagnose(r, Step::Check));
            rows.push(if self.checking_install(target) { row(L::Checking, Action::Disabled) } else { row(L::CheckAgain, check) });
            rows.push(self.model_provider_guide());
            rows.push(Item::new(if l.0 { "Настроить провайдера" } else { "Configure provider" }, Action::Setting(Setting::Inspect(provider))));
            return rows;
        }
        if self.checking_install(target) {
            rows.push(row(L::Checking, Action::Disabled));
            rows.push(row(L::Settings, Action::OpenSettings(preferences::Page::Hosts)));
            return rows;
        }
        let mut check = L::Setup;
        if let Some(r) = &review {
            if matches!(r.reason, L::HostUnavailable | L::HostMismatch | L::NoDistro) {
                rows.push(row(r.reason, Action::Disabled));
                if r.reason == L::HostUnavailable {
                    if let Some(HostStatus::Lost { reason }) = self.hosts.get(target) {
                        if !reason.trim().is_empty() {
                            rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Footnote));
                        }
                    }
                    rows.push(row(L::Connect, Action::Diagnose(r.clone(), Step::Connect)));
                }
                rows.push(row(L::Settings, Action::OpenSettings(preferences::Page::Hosts)));
                return rows;
            }
        }
        let setup = self.setup.get(&(provider, target.clone(), chat.meta.history.login));
        if chat.meta.history.login.is_some() && !matches!(setup, Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. })) {
            let scope = chat.meta.quota_scope();
            rows.push(Item::new(self.login_name(&scope), Action::Open(Panel::Login(scope.clone()))));
            rows.extend(self.login_rows(&scope).into_iter().filter(|row| matches!(row.action, Action::LoginRefresh(_) | Action::CopyCommand(_))));
            return rows;
        }
        match setup {
            Some(ProviderSetup::SignedOut { executable, command, .. }) => {
                rows.extend(self.sign_in_rows(&chat.meta.quota_scope()));
                let login = self.login_item(target, provider, executable, command);
                if provider.device_login() {
                    rows.push(row(L::Settings, Action::Setting(Setting::Inspect(provider))));
                } else if target.is_local() {
                    rows.push(row(L::LoginThenCheck, Action::Disabled));
                } else if login.action != Action::Disabled {
                    rows.push(row(L::PowerShellLogin, Action::Disabled));
                }
                if !provider.device_login() {
                    rows.push(login);
                }
                check = L::CheckLogin;
            }
            Some(ProviderSetup::Desktop { reason }) => rows.push(row(L::Install, Action::Setting(Setting::Inspect(provider))).help(l.pick(reason))),
            Some(ProviderSetup::Incompatible { reason }) => rows.push(row(L::IncompatibleCli, Action::Setting(Setting::Inspect(provider))).help(l.pick(reason))),
            Some(ProviderSetup::Missing { searched, .. }) => rows.push(row(L::Install, Action::Setting(Setting::Inspect(provider))).help(l.pick(searched))),
            Some(ProviderSetup::Foreign { found, .. }) => rows.push(row(L::Foreign, Action::Disabled).help(l.pick(found))),
            Some(ProviderSetup::Ready { models, .. }) if provider.is_opencode() && models.iter().all(|model| model.unavailable) => {
                rows.push(Item::new(if l.0 { "Нет доступных моделей. Войдите у поставщика в OpenCode." } else { "No models available. Sign in to a provider in OpenCode." }, Action::Disabled).decor(Decor::Diagnostic));
                rows.push(row(L::Accounts, Action::Open(Panel::Login(chat.meta.quota_scope()))));
                rows.push(row(L::Settings, Action::Setting(Setting::Inspect(provider))));
                return rows;
            }
            Some(ProviderSetup::Ready { .. }) => {
                if let Some(r) = &review {
                    rows.push(row(r.reason, Action::Disabled).value(&self.model_names(chat).0));
                    if matches!(r.reason, L::UnavailableModel | L::UnverifiedModel | L::ModelUnavailable | L::ModelSubstituted | L::ModelDiffers) {
                        rows.push(row(L::ChooseModel, Action::Diagnose(r.clone(), Step::Model)));
                    }
                } else {
                    rows.push(row(L::Ready, Action::Setting(Setting::Inspect(provider))));
                }
            }
            Some(ProviderSetup::Failed { reason }) => rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Footnote)),
            _ => rows.push(row(L::Checking, Action::Disabled)),
        }
        let help = self.install_help(provider, target, setup, review.as_ref());
        let settings = help.is_empty().then(|| row(L::Settings, Action::OpenSettings(preferences::Page::Hosts)));
        rows.extend(help);
        rows.push(row(
            check,
            review.map_or_else(|| if provider.uses_acp() || provider.starts_on_demand() || chat.meta.history.login.is_some() { Action::LoginRefresh(chat.meta.quota_scope()) } else { Action::Check(target.clone()) }, |r| Action::Diagnose(r, Step::Check)),
        ));
        rows.extend(settings);
        rows
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, review: Arc<Review>, area: Rect) {
    let l = Lang(ui.russian);
    let k = ui.scale;
    let reason = l.t(review.reason);
    let provider = review.scope.provider.label();
    let target = l.target(&review.scope.target);
    let name = format!("{provider} · {target} · {reason}");
    let full = format!("{name} · {}", ui.say("Details", "Подробнее"));
    let label = if ui.measure(&full, Style::Caption) + 32. * k <= area.w { &full } else { reason };
    let width = (ui.measure(label, Style::Caption) + 30. * k).min(area.w);
    let r = Rect::new(area.right() - width, area.y, width, area.h);
    if ui.hovered(r) {
        ui.gfx.dl.round_rect(r, ui.palette.hover, 5. * k);
    }
    let text = Rect::new(r.x + 6. * k, r.y, (r.w - 24. * k).max(0.), r.h);
    ui.label(text, label, Style::Caption, ui.palette.amber);
    ui.gfx.dl.chevron((r.right() - 9. * k, r.y + r.h * 0.5), 7. * k, 0., 1.3 * k, ui.palette.amber);
    if let Some(node) = surface.put(r, Action::Diagnose(review, Step::Inspect), Role::Button, &full) {
        node.show_help = label != full || ui.measure(label, Style::Caption) > text.w;
        node.help = Some(full);
    }
}

#[derive(Default)]
pub(super) struct ProviderText {
    text: String,
    bounds: Rect,
    dragging: bool,
    focus: bool,
    anchor: Option<(f32, f32)>,
    pointer: Option<(f32, f32)>,
    start: usize,
    end: usize,
}

impl ProviderText {
    pub(super) fn clear_bounds(&mut self) {
        self.bounds = Rect::default();
    }
    fn range(&self) -> std::ops::Range<usize> {
        self.start.min(self.end)..self.start.max(self.end)
    }
    pub(super) fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, line: Rect, clip: Rect, text: &str, lines: &[&str], role: Style) {
        if self.text != text {
            *self = Self { text: text.to_owned(), ..Default::default() };
        }
        self.bounds = overlap(Rect { h: line.h * lines.len() as f32, ..line }, clip);
        let at = |ui: &mut Ui<'_, B>, (x, y): (f32, f32)| {
            let index = ((y - line.y) / line.h).floor().max(0.) as usize;
            let Some(part) = lines.get(index) else { return text.len() };
            if part.is_empty() {
                return text.len();
            }
            let start = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
            let byte = ui.gfx.hit(part, ui.style(role), (x - line.x).max(0.)).min(part.len());
            start.saturating_add(part.floor_char_boundary(byte)).min(text.len())
        };
        if let Some(pt) = self.anchor.take() {
            self.start = at(ui, pt);
            self.end = self.start;
        }
        if let Some(pt) = self.pointer.take() {
            self.end = at(ui, pt);
        }
        let range = self.range();
        if self.focus && !range.is_empty() {
            for (i, &part) in lines.iter().enumerate() {
                if part.is_empty() {
                    continue;
                }
                let offset = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
                let start = range.start.saturating_sub(offset).min(part.len());
                let end = range.end.saturating_sub(offset).min(part.len());
                if start < end {
                    let x = ui.measure(&part[..start], role);
                    let width = ui.measure(&part[..end], role) - x;
                    ui.gfx.dl.rect(Rect::new(line.x + x, line.y + line.h * i as f32, width, line.h), ui.palette.selected);
                }
            }
        }
    }
}

impl App {
    pub(super) fn provider_selection(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        if self.ignore_settings_text() {
            return false;
        }
        let Some(popup) = self.popup.as_mut() else { return false };
        let text = &mut popup.provider_text;
        if !matches!(popup.kind, Panel::Setup(_) | Panel::Settings) || text.bounds.w <= 0. || text.bounds.h <= 0. {
            return false;
        }
        match *event {
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, .. } if text.bounds.contains(x, y) => {
                text.focus = true;
                text.dragging = true;
                text.anchor = Some((x, y));
                if clicks > 1 {
                    text.anchor = None;
                    text.start = 0;
                    text.end = text.text.len();
                }
                cx.capture_pointer(true);
            }
            Event::MouseMove { x, y, .. } if text.dragging => {
                text.pointer = Some((x, y));
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } if text.dragging => {
                text.dragging = false;
                text.pointer = Some((x, y));
                cx.capture_pointer(false);
            }
            Event::Key { key: Key::Char('a'), mods, pressed: true, .. } if text.focus && mods == Mods::CTRL => {
                text.start = 0;
                text.end = text.text.len();
            }
            Event::Key { key: Key::Char('c'), mods, pressed: true, .. } if text.focus && mods == Mods::CTRL => {
                if !text.range().is_empty() {
                    self.clipboard = Some(text.text[text.range()].into());
                }
            }
            Event::CaptureLost | Event::Focus(false) | Event::MouseDown { .. } | Event::Key { pressed: true, .. } => {
                text.focus = false;
                text.dragging = false;
                return false;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn provider_dialog<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, popup: &mut Popup) -> bool {
        if !matches!(popup.kind, Panel::Setup(_)) {
            return false;
        }
        let [title, reason, check, configure, more @ ..] = popup.entries.as_slice() else { return false };
        if !matches!(reason.decor, Decor::Diagnostic) {
            return false;
        }
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let w = (536. * k * ui.text_scale.max(1.)).min(self.size.w - 24. * k).max(k);
        let width = (w - 40. * k).max(k);
        let mut lines = Vec::new();
        let mut remaining = reason.name.as_str();
        while !remaining.is_empty() && lines.len() < 256 {
            let (line, rest) = paint::wrap_line(ui, remaining, width, Style::Control);
            lines.push(line);
            remaining = rest;
        }
        let line = ui.line_height(Style::Control);
        let head = ui.line_height(Style::Heading(2)) + 22. * k;
        let check_width = ui.measure(&check.name, Style::Control) + 32. * k;
        let primary_width = ui.measure(&configure.name, Style::Control) + 32. * k;
        let stacked = check_width + primary_width + 8. * k > width;
        let button = line + 15. * k;
        let footer = (if stacked { 2. * button + 8. * k } else { button }) + 36. * k;
        let text = line * lines.len() as f32;
        let (gap, option) = (10. * k, 44. * k * ui.text_scale.max(1.));
        let amount = text + if more.is_empty() { 0. } else { gap + option * more.len() as f32 };
        let h = (head + footer + amount + 20. * k).min(self.size.h - 16. * k);
        let r = Rect::new(((self.size.w - w) * 0.5).round(), ((self.size.h - h) * 0.5).round(), w, h);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, &title.name, r, Region::Menu, popup.field);
        sf.put(self.size, Action::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, &title.name);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 22. * k);
        ui.gfx.dl.round_rect(r, p.window, 12. * k);
        ui.gfx.dl.outline(r, p.outline, 12. * k, k);
        let heading = Rect::new(r.x + 20. * k, r.y + 4. * k, width - 28. * k, head);
        ui.label(heading, &title.name, Style::Heading(2), p.text);
        sf.put(heading, Action::Disabled, Role::Heading, &title.name);
        sf.button(ui, Rect::new(r.right() - 42. * k, heading.y + (head - 32. * k) * 0.5, 32. * k, 32. * k), Action::Dismiss, l.t(L::Close), "×");
        let body = Rect::new(heading.x, heading.bottom() + 6. * k, width, (h - head - footer - 20. * k).max(k));
        popup.scroll.layout(amount, body.h);
        if std::mem::take(&mut popup.reveal) {
            if let Some(index) = popup.selected.checked_sub(4).filter(|i| *i < more.len()) {
                let at = text + gap + option * index as f32;
                popup.scroll.reveal(at, at + option);
            }
        }
        popup.scroll.advance(ui);
        let first = ui.gfx.dl.instances.len();
        let row = Rect::new(body.x, body.y - popup.scroll.offset(), width, line);
        popup.provider_text.draw(ui, row, body, &reason.name, &lines, Style::Control);
        for (i, part) in lines.iter().enumerate() {
            ui.label(Rect { y: row.y + i as f32 * line, ..row }, part, Style::Control, p.secondary);
        }
        sf.put(body, Action::Disabled, Role::Text, &reason.name);
        sf.clip(Some(body));
        for (i, item) in more.iter().enumerate() {
            let area = Rect::new(body.x, row.y + text + gap + option * i as f32, width, option);
            if area.bottom() <= body.y || area.y >= body.bottom() {
                continue;
            }
            let active = self.tabbed && popup.selected == i + 4;
            if sf.row(ui, area, item, active, None) {
                continue;
            }
            let button = area.inset(0., 5. * k);
            paint::dialog_button(ui, button, &item.name, paint::ButtonTone::Secondary, active);
            if let Some(node) = sf.put(button, item.action.clone(), Role::MenuItem, &item.name) {
                node.selected = Some(active);
            }
        }
        sf.clip(None);
        ui.gfx.dl.confine(first, body);
        let primary = Rect::new(if stacked { body.x } else { body.right() - primary_width }, r.bottom() - button - 16. * k, if stacked { body.w } else { primary_width }, button);
        let secondary = if stacked { Rect { y: primary.y - button - 8. * k, ..primary } } else { Rect::new(primary.x - check_width - 8. * k, primary.y, check_width, button) };
        for (index, item, rect, tone) in [(2, check, secondary, paint::ButtonTone::Secondary), (3, configure, primary, paint::ButtonTone::Primary)] {
            paint::dialog_button(ui, rect, &item.name, if item.action == Action::Disabled { paint::ButtonTone::Busy } else { tone }, self.tabbed && popup.selected == index);
            sf.put(rect, item.action.clone(), if item.action == Action::Disabled { Role::Text } else { Role::MenuItem }, &item.name);
        }
        true
    }
}
