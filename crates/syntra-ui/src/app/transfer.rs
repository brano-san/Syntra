use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct Recipient {
    pub(super) provider: ProviderKind,
    pub(super) name: String,
    pub(super) account: Option<String>,
    login: Option<u64>,
    project: ProjectId,
    workspace: WorkspaceId,
    root: TargetPath,
    settings: ProviderSettings,
    profile: QuotaProfile,
}

fn other(provider: ProviderKind) -> Option<ProviderKind> {
    Some(match provider {
        ProviderKind::Acp(_) => return None,
        ProviderKind::Claude => ProviderKind::Codex,
        ProviderKind::Codex => ProviderKind::Claude,
    })
}

impl App {
    pub(super) fn transfer_items(&self, id: SessionId) -> Vec<Item> {
        let Some(c) = self.chats.get(&id).filter(|c| self.current() == Some(id) && c.started && c.scope == Scope::Foreground && !c.meta.archived) else { return Vec::new() };
        let Some(provider) = other(c.meta.provider) else { return Vec::new() };
        let row = |dest: String, scope: QuotaScope| {
            let name = if self.lang().0 { format!("Черновик для {dest}…") } else { format!("Draft for {dest}…") };
            let action = if self.transfer_recipient(id, &scope).is_some() { Action::Open(Panel::Transfer(id, scope)) } else { Action::Disabled };
            Item::new(name, action)
        };
        let target = &c.meta.root.target;
        let mut rows = vec![row(provider.label().into(), QuotaScope { login: None, provider, target: target.clone() })];
        let accounts = self.login_scopes(c.meta.provider, target).into_iter().map(|scope| row(format!("{} · {}", scope.provider.label(), self.login_name(&scope)), scope));
        rows.extend(accounts.filter(|item| item.action != Action::Disabled));
        rows
    }

    fn account_ready(&self, scope: &QuotaScope) -> bool {
        if self.settings.hidden_logins.contains(scope) || !self.settings.accepts_login(scope) {
            return false;
        }
        match self.setup.get(&(scope.provider, scope.target.clone(), scope.login)) {
            Some(ProviderSetup::Ready { .. }) => true,
            Some(ProviderSetup::Checking) | None => self.quota.entry(scope).is_some_and(|entry| entry.account.is_some() && entry.availability == QuotaAvailability::Reported),
            _ => false,
        }
    }

    pub(super) fn transfer_recipient(&self, id: SessionId, scope: &QuotaScope) -> Option<Recipient> {
        let c = self.chats.get(&id)?;
        let provider = scope.provider;
        let target = &c.meta.root.target;
        let same = provider == c.meta.provider;
        if &scope.target != target || if same { *scope == c.meta.quota_scope() || !self.account_ready(scope) } else { scope.login.is_some() || other(c.meta.provider) != Some(provider) } {
            return None;
        }
        if self.current() != Some(id) || !c.started || c.scope != Scope::Foreground || c.meta.archived || c.meta.history.issue == Some(DisconnectReason::AccountMismatch) || !self.settings.enabled(provider) || !self.targets.contains(target) {
            return None;
        }
        if !(c.meta.projectless() && c.meta.isolated_root()) {
            self.projects.iter().find(|p| p.id == c.meta.project && !p.archived)?.workspaces.iter().find(|w| w.id == c.meta.workspace && w.root == c.meta.root)?;
        }
        let models = match self.setup.get(&(provider, target.clone(), scope.login)) {
            Some(ProviderSetup::Ready { models, .. }) => models.as_slice(),
            _ => &[],
        };
        let mut binding = c.meta.clone();
        binding.provider = provider;
        Arc::make_mut(&mut binding.history).login = scope.login;
        let mut settings = self.settings.for_project(&binding, models);
        settings.permissions = PermissionMode::Ask;
        let mut name = models::names(self.lang(), models, &settings).0;
        if settings.awaiting_catalog && settings.model.is_none() {
            name = provider.suggested_model().into();
        }
        if settings.awaiting_catalog || !models.is_empty() && !settings.available(models) {
            name = format!("⚠ {name}");
        }
        Some(Recipient { provider, name, account: same.then(|| self.login_name(scope)), login: scope.login, project: c.meta.project, workspace: c.meta.workspace, root: c.meta.root.clone(), settings, profile: self.quota.profile(scope) })
    }

    pub(super) fn selected_transfer(&self, id: SessionId, scope: &QuotaScope) -> Option<String> {
        self.transfer_recipient(id, scope)?;
        let c = self.chats.get(&id)?;
        let stream = c.current()?;
        let (a, b) = stream.view.selection()?;
        let (from, to) = (a.min(b), a.max(b));
        if from.block != to.block || from.leaf != Leaf::Text || to.leaf != Leaf::Text {
            return None;
        }
        let block = stream.document.block(from.block)?;
        let (_, text) = recovery::message(&block.body, c.meta.provider, self.lang())?;
        let value = text.get(usize::try_from(from.byte).ok()?..usize::try_from(to.byte).ok()?)?;
        Some(value.to_owned())
    }

    pub(super) fn create_transfer(&mut self, recipient: Recipient, text: String) {
        let old = self.active();
        let pane = self.layout.focused();
        let space = self.can_split(Source::New, pane, Side::Right);
        if !space || self.layout.split_with_new(pane, Side::Right).is_err() {
            let Ok(current) = self.layout.pane(pane) else { return };
            let index = current.tabs.iter().position(|t| Some(t.id) == old).map_or(current.tabs.len(), |i| i + 1);
            if self.layout.open_tab(pane, index).is_err() {
                self.error(if self.lang().0 {
                    "Не удалось открыть вкладку для передачи контекста. Выберите панель и повторите передачу."
                } else {
                    "Could not open a tab for the context transfer. Select a pane and retry the transfer."
                });
                return;
            }
        }
        self.changed_layout(old);
        let Some(id) = self.active().and_then(|tab| self.fresh.get(&tab).copied()) else { return };
        let Some(chat) = self.chats.get_mut(&id).filter(|c| !c.started && !c.persisted) else { return };
        chat.meta.root = recipient.root;
        chat.meta.project = recipient.project;
        chat.meta.workspace = recipient.workspace;
        chat.meta.provider = recipient.provider;
        Arc::make_mut(&mut chat.meta.history).login = recipient.login;
        chat.meta.settings = recipient.settings;
        chat.inherited_access = false;
        chat.editor.insert(&text, false);
        self.popup = None;
        self.focus_field(Field::Composer(id));
    }
}
