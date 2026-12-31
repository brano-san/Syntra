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
            for provider in ProviderKind::ALL.into_iter().chain(syntra_core::event::AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)) {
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
            _ => match self.setup.get(&(provider, original.clone(), c.meta.history.login)) {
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
                _ if provider.is_acp() => L::Setup,
                _ => return None,
            },
        };
        Some(Arc::new(Review { id: c.meta.id, model: c.meta.settings.model.clone(), profile: self.quota.profile(&scope), scope, generation: self.availability.generation, reason }))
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
            if provider.is_acp() {
                self.effects.push(Effect::CheckProfile(QuotaScope { provider, target: target.clone(), login: None }));
            }
        }
        if self.settings.quota_providers().next().is_some() {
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
            Step::Check if review.scope.provider.is_acp() || review.scope.login.is_some() => self.check_login(review.scope.clone()),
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
        self.settings.quota_providers().find(|&provider| {
            let login = self.settings.default_login(provider, target);
            let scope = QuotaScope { provider, login, target: target.clone() };
            provider != current && !self.availability.stale.contains_key(&scope) && matches!(self.setup.get(&(provider, target.clone(), login)), Some(ProviderSetup::Ready { .. }))
        })
    }

    pub(super) fn install_rows(&self, rows: &mut Vec<Item>, provider: ProviderKind, target: &Target, tools: Option<syntra_core::maintenance::InstallTools>) {
        let l = self.lang();
        let windows = target.is_local() && cfg!(windows);
        if !windows {
            let hint = if l.0 { "Для nvm добавьте папку Node в PATH оболочки входа или разместите CLI в ~/.local/bin." } else { "For nvm, add the Node directory to your login PATH or put the CLI in ~/.local/bin." };
            rows.push(Item::new(hint, Action::Disabled).decor(Decor::Footnote));
        }
        let Some(npm) = provider.install_command() else { return };
        let copy = |text: &str| Item::new(text, Action::CopyCommand(text.into())).value(l.t(L::Copy)).decor(Decor::Command);
        let repair = self.npm_recovery(provider, target);
        let recovering = repair.is_some();
        rows.extend(repair);
        if let Some(tools) = tools {
            let winget = tools.winget && windows;
            if !tools.npm {
                rows.push(Item::new(if l.0 { "В этой среде не найден npm с Node.js." } else { "npm with Node.js was not found in this environment." }, Action::Disabled).decor(Decor::Footnote));
            } else if winget && !recovering {
                rows.push(Item::new(if l.0 { "Выберите один способ установки." } else { "Choose one installation method." }, Action::Disabled).decor(Decor::Footnote));
            }
            if winget {
                if let Some(command) = provider.winget_command() {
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
            ProviderKind::Acp(_) => return,
        };
        rows.push(copy(url).help(if l.0 { "Инструкция по установке" } else { "Installation guide" }));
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
        if self.checking_install(target) {
            rows.push(row(L::Checking, Action::Disabled));
            rows.push(row(L::Settings, Action::Open(Panel::Settings)));
            return rows;
        }
        let review = self.before_send(chat);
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
                rows.push(row(L::Settings, Action::Open(Panel::Settings)));
                return rows;
            }
        }
        let setup = self.setup.get(&(provider, target.clone(), chat.meta.history.login));
        if chat.meta.history.login.is_some() && !matches!(setup, Some(ProviderSetup::Missing { .. } | ProviderSetup::Foreign { .. })) {
            let scope = chat.meta.quota_scope();
            rows.push(Item::new(self.login_name(&scope), Action::Open(Panel::Login(scope.clone()))));
            rows.extend(self.login_rows(&scope).into_iter().filter(|row| matches!(row.action, Action::LoginRefresh(_) | Action::CopyCommand(_))));
            return rows;
        }
        match setup {
            Some(ProviderSetup::SignedOut { executable, command }) => {
                let login = self.login_item(target, provider, executable, command);
                if target.is_local() {
                    rows.push(row(L::Login, Action::Disabled));
                } else if login.action != Action::Disabled {
                    rows.push(row(L::PowerShellLogin, Action::Disabled));
                }
                rows.push(login);
                check = L::CheckLogin;
            }
            Some(ProviderSetup::Missing { searched, .. }) => rows.push(row(L::Install, Action::Disabled).help(l.pick(searched))),
            Some(ProviderSetup::Foreign { found, .. }) => rows.push(row(L::Foreign, Action::Disabled).help(l.pick(found))),
            Some(ProviderSetup::Ready { .. }) => {
                if let Some(r) = &review {
                    rows.push(row(r.reason, Action::Disabled).value(&self.model_names(chat).0));
                    if matches!(r.reason, L::UnavailableModel | L::UnverifiedModel | L::ModelUnavailable | L::ModelSubstituted | L::ModelDiffers) {
                        rows.push(row(L::ChooseModel, Action::Diagnose(r.clone(), Step::Model)));
                    }
                } else {
                    rows.push(row(L::Ready, Action::Dismiss));
                }
            }
            Some(ProviderSetup::Failed { reason }) => rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Footnote)),
            _ => rows.push(row(L::Checking, Action::Disabled)),
        }
        let mut settings = row(L::Settings, Action::Open(Panel::Settings));
        if let Some(ProviderSetup::Missing { tools, .. } | ProviderSetup::Foreign { tools, .. }) = setup {
            if let Some(repair) = self.npm_recovery(provider, target) {
                rows.push(Item::new(repair.detail, Action::Disabled).decor(Decor::Footnote));
            }
            self.install_rows(&mut rows, provider, target, *tools);
            if let Some(r) = &review {
                if let Some(other) = self.ready_alternative(provider, target) {
                    let label = if l.0 { "Перейти на" } else { "Switch to" };
                    rows.push(Item::new(format!("{label} {}", other.display_name()), Action::Diagnose(r.clone(), Step::Switch(other))));
                }
                settings = Item::new(preferences::Page::Hosts.label(l), Action::Diagnose(r.clone(), Step::Environments));
            }
        }
        rows.push(row(check, review.map_or_else(|| if provider.is_acp() || chat.meta.history.login.is_some() { Action::LoginRefresh(chat.meta.quota_scope()) } else { Action::Check(target.clone()) }, |r| Action::Diagnose(r, Step::Check))));
        rows.push(settings);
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
