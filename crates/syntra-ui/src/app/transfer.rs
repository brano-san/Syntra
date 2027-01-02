use super::*;
use syntra_core::git::{GitData, GitQuery, ReviewBase};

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

fn review_request(l: Lang, author: &str, base: &ReviewBase) -> String {
    let ReviewBase { commit, against } = base;
    if l.0 {
        format!(
            "Проверь изменения в этой рабочей папке. Их сделал другой агент ({author}). Нужен только отчёт: не изменяй файлы, не добавляй их в индекс и не создавай коммиты.\n\nБазовый коммит: {commit} (общий с {against})\nИзменения: git diff {commit}\nНовые файлы: git status --short\n\nПроверь правильность, регрессии, безопасность и недостающие тесты. Для каждого замечания укажи файл, строку, причину и важность. Если замечаний нет, так и напиши."
        )
    } else {
        format!(
            "Review the changes in this working folder. Another agent ({author}) made them. Report only: do not edit, stage or commit files.\n\nBase commit: {commit} (shared with {against})\nChanges: git diff {commit}\nNew files: git status --short\n\nCheck correctness, regressions, security and missing tests. For each finding give the file, line, reason and severity. If there are no findings, say so."
        )
    }
}

impl App {
    fn transfer_scope(&self, provider: ProviderKind, target: &Target) -> QuotaScope {
        let mut scope = QuotaScope { login: None, provider, target: target.clone() };
        if provider == ProviderKind::ZCode || self.settings.hidden_logins.contains(&scope) {
            scope.login = self.settings.default_login(provider, target);
        }
        scope
    }

    fn peers(&self, current: ProviderKind) -> impl Iterator<Item = ProviderKind> + '_ {
        ProviderKind::ALL.into_iter().filter(move |&p| p != current && (!p.is_opencode() && !matches!(p, ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Qwen | ProviderKind::Kimi) || self.settings.enabled(p)))
    }

    pub(super) fn transfer_items(&self, id: SessionId) -> Vec<Item> {
        let Some(c) = self.chats.get(&id).filter(|c| self.current() == Some(id) && c.started && c.scope == Scope::Foreground && !c.meta.archived) else { return Vec::new() };
        if !c.meta.provider.managed_cli() {
            return Vec::new();
        }
        let row = |dest: String, scope: QuotaScope| {
            let name = if self.lang().0 { format!("Черновик для {dest}…") } else { format!("Draft for {dest}…") };
            let action = if self.transfer_recipient(id, &scope).is_some() { Action::Open(Panel::Transfer(id, scope)) } else { Action::Disabled };
            Item::new(name, action)
        };
        let target = &c.meta.root.target;
        let mut rows: Vec<_> = self.peers(c.meta.provider).map(|provider| row(provider.label().into(), self.transfer_scope(provider, target))).collect();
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
        if &scope.target != target
            || if same {
                *scope == c.meta.quota_scope() || !self.account_ready(scope)
            } else {
                *scope != self.transfer_scope(provider, target) || !self.settings.accepts_login(scope) || self.settings.hidden_logins.contains(scope) || !c.meta.provider.managed_cli() || !provider.managed_cli()
            }
        {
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
        let mut name = models::names(self.lang(), provider, models, &settings).0;
        if provider == ProviderKind::ZCode && settings.model.is_none() {
            name = self.lang().t(L::PickModel).into();
        } else if provider == ProviderKind::ZCode {
            if let Some(model) = ModelInfo::lookup(models, settings.model.as_deref()) {
                name = models::choice_label(self.lang(), provider, model);
            }
        } else if settings.awaiting_catalog && settings.model.is_none() {
            name = provider.suggested_model().into();
        }
        if settings.awaiting_catalog || !models.is_empty() && !settings.available(models) {
            name = format!("⚠ {name}");
        }
        Some(Recipient {
            provider,
            name,
            account: (same || provider == ProviderKind::ZCode || scope.login.is_some()).then(|| self.login_name(scope)),
            login: scope.login,
            project: c.meta.project,
            workspace: c.meta.workspace,
            root: c.meta.root.clone(),
            settings,
            profile: self.quota.profile(scope),
        })
    }

    pub(super) fn peer_review_items(&self, id: SessionId) -> Vec<Item> {
        let Some(chat) = self.chats.get(&id) else { return Vec::new() };
        if self.transfer_items(id).is_empty() {
            return Vec::new();
        }
        let say = |en, ru| if self.lang().0 { ru } else { en };
        self.peers(chat.meta.provider)
            .map(|provider| {
                let name = format!("{}: {}…", say("Check with another agent", "Проверить другим агентом"), provider.label());
                let scope = self.transfer_scope(provider, &chat.meta.root.target);
                if self.transfer_recipient(id, &scope).is_some() {
                    return Item::new(name, Action::PeerReview(id, provider));
                }
                let (reason, hint) = if !self.settings.enabled(provider) {
                    (say("Turned off", "Выключен"), say("Turn this provider on in Settings → Providers.", "Включите провайдера в разделе «Настройки → Провайдеры»."))
                } else if self.settings.hidden_logins.contains(&scope) || !self.settings.accepts_login(&scope) {
                    (say("No profile", "Нет профиля"), say("Restore or add a profile in Settings → Accounts.", "Верните или добавьте профиль в разделе «Настройки → Аккаунты»."))
                } else {
                    (say("Project unavailable", "Проект недоступен"), say("The chat’s project or environment is no longer available.", "Проект или среда этого чата больше недоступны."))
                };
                Item::new(name, Action::Disabled).value(reason).tip(hint)
            })
            .collect()
    }

    pub(super) fn start_peer_review(&mut self, id: SessionId, provider: ProviderKind) {
        let Some(chat) = self.chats.get(&id).filter(|c| c.meta.provider != provider) else { return };
        let scope = self.transfer_scope(provider, &chat.meta.root.target);
        let Some(recipient) = self.transfer_recipient(id, &scope) else { return };
        let request = token();
        self.peer_review = Some((id, scope, request));
        self.popup = None;
        self.effects.push(Effect::ReadGit { request, root: recipient.root, query: GitQuery::ReviewBase });
    }

    pub(super) fn peer_review_base(&mut self, request: u64, data: Result<GitData, String>) -> Option<Result<GitData, String>> {
        let Some((id, scope, _)) = self.peer_review.take_if(|(_, _, waiting)| *waiting == request) else { return Some(data) };
        if self.popup.is_some() || self.current() != Some(id) {
            return None;
        }
        let l = self.lang();
        match data {
            Ok(GitData::ReviewBase(base)) if self.transfer_recipient(id, &scope).is_some() => {
                let author = self.chats.get(&id).map(|c| c.meta.provider.label())?;
                let text = review_request(l, author, &base);
                let panel = Panel::Transfer(id, scope);
                self.show(panel.clone(), Rect::default());
                if let Some(popup) = self.popup.as_mut().filter(|p| p.kind == panel) {
                    popup.editor.select_all();
                    popup.editor.insert(&text, false);
                }
                self.refresh_choices();
            }
            Err(reason) => self.error(l.pick(&reason).into_owned()),
            Ok(_) => self.error(l.t(L::ContextChanged)),
        }
        None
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
