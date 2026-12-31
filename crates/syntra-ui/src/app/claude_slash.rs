use super::*;

#[derive(PartialEq)]
pub(super) struct Review {
    id: SessionId,
    pub(super) provider: ProviderKind,
    connection: ConnectionId,
    root: TargetPath,
    settings: ProviderSettings,
    model: String,
    profile: QuotaProfile,
    revision: u64,
    command_revision: u64,
    name: String,
    text: Arc<str>,
}

impl std::fmt::Debug for Review {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Review").field("id", &self.id).field("connection", &self.connection).field("revision", &self.revision).finish_non_exhaustive()
    }
}

impl Review {
    pub(super) fn rows(&self, l: Lang, token: u64) -> Vec<Item> {
        let warning = if self.provider.is_acp() {
            if l.0 {
                "Агент получит команду и аргументы в этом чате. Возможны расходы, правки файлов и обращения к внешним сервисам."
            } else {
                "The agent will receive this command and its arguments. It may incur charges, edit files and contact external services."
            }
        } else if l.0 {
            "Claude получит команду и аргументы в этом чате. Возможны расходы, изменения файлов и обращения к внешним сервисам с текущими правами."
        } else {
            "Claude will receive the command and arguments in this chat. It may incur charges, edit files and contact external services with the current permissions."
        };
        let mut rows = vec![
            Item::new(format!("/{} · {}", self.name, self.provider.label()), Action::Disabled),
            Item::new(format!("{} · {} · {}", l.target(&self.root.target), self.model, l.provider_permission(self.provider.is_acp(), self.settings.permissions)), Action::Disabled),
            Item::new(self.root.path.as_ref(), Action::Disabled),
            Item::new(warning, Action::Disabled),
        ];
        let args = self.text[self.name.len() + 1..].trim_start();
        let extra = match (self.name.as_str(), l.0) {
            ("ship", true) if args.trim() != "stop" => Some("Может создать коммит, отправить код, открыть пул-реквест и публиковать исправления в ходе наблюдения."),
            ("ship", false) if args.trim() != "stop" => Some("May commit and push code, open a pull request and keep publishing fixes while monitoring it."),
            ("loop", true) => Some("После 10 минут простоя Syntra может остановить Claude. Запланированные запуски могут быть пропущены."),
            ("loop", false) => Some("Syntra may stop Claude after 10 idle minutes. Scheduled runs may be missed."),
            ("schedule" | "routines", true) => Some("Команда может создать или запустить облачную задачу, которая расходует лимит даже при закрытой Syntra."),
            ("schedule" | "routines", false) => Some("This may create or start a cloud task that uses quota even when Syntra is closed."),
            ("auto-mode-setup", true) if !args.contains("scope=project depth=here") => Some("Проверьте область анализа. Она может включать историю команд, другие проекты и недавние чаты. Claude предложит правила и не применит их автоматически."),
            ("auto-mode-setup", false) if !args.contains("scope=project depth=here") => Some("Check the analysis scope. It may include shell history, other projects and recent chats. Claude will propose rules without applying them."),
            ("auto-mode-setup", true) => Some("Claude проанализирует проект и предложит правила авторежима. Настройки автоматически не применяются."),
            ("auto-mode-setup", false) => Some("Claude will analyze the project and propose auto mode rules. Settings are not applied automatically."),
            _ => None,
        };
        if let Some(message) = extra {
            rows.push(Item::new(message, Action::Disabled));
        }
        if !args.is_empty() {
            let end = args.floor_char_boundary(1024.min(args.len()));
            let mut preview = args[..end].replace('\n', " ↵ ").replace(['\r', '\t'], " ");
            if end < args.len() {
                preview.push_str(if l.0 { "… (полный текст в поле ввода)" } else { "… (full text in composer)" });
            }
            rows.push(Item::new(preview, Action::Disabled));
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        rows.push(Item::new(if l.0 { "Выполнить один раз" } else { "Run once" }, Action::RunSlash(token)));
        rows
    }
}

impl App {
    fn slash_review(&self, id: SessionId, connection: ConnectionId, name: &str) -> Result<Review, &'static str> {
        use syntra_core::phrase;
        let l = self.lang();
        let expired = l.t(L::SlashExpired);
        let c = self.chats.get(&id).ok_or(expired)?;
        if self.closing || self.current() != Some(id) {
            return Err(expired);
        }
        if !self.settings.enabled(c.meta.provider) {
            return Err(phrase!("The agent is disabled. Enable it in provider settings.", "Агент отключён. Включите его в настройках провайдеров."));
        }
        if c.meta.provider == ProviderKind::Codex || c.scope != Scope::Foreground {
            return Err(phrase!("Run this command in the main agent chat.", "Запустите команду в основном чате."));
        }
        if c.meta.archived {
            return Err(phrase!("Restore this chat from the archive to run a command.", "Чтобы выполнить команду, верните чат из архива."));
        }
        if c.meta.history.issue.is_some() {
            return Err(phrase!("Resolve the history issue or open a new chat.", "Устраните проблему с историей или откройте новый чат."));
        }
        if let Some(status) = self.folder_status(id) {
            return Err(l.t(status));
        }
        if c.meta.root.path.is_empty() {
            return Err(l.t(L::Choose));
        }
        match self.setup.get(&(c.meta.provider, c.meta.root.target.clone(), c.meta.history.login)) {
            Some(ProviderSetup::SignedOut { .. }) => return Err(l.t(L::LoginRequired)),
            Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. }) => return Err(l.t(L::Install)),
            Some(ProviderSetup::Incompatible { .. }) => return Err(l.t(L::IncompatibleCli)),
            Some(ProviderSetup::Foreign { .. }) => return Err(l.t(L::Foreign)),
            _ => {}
        }
        if c.status.connection != Some(connection) || c.status.link != Link::Ready {
            return Err(phrase!("The agent connection changed. Reconnect and select the command again.", "Подключение к агенту изменилось. Подключитесь заново и повторно выберите команду."));
        }
        if !c.commands.as_ref().is_some_and(|(conn, names)| *conn == connection && names.iter().any(|n| n == name)) {
            return Err(phrase!("The agent no longer lists this command. Open the command list and choose an available one.", "Агент больше не предлагает эту команду. Откройте список команд и выберите доступную."));
        }
        if !c.status.approvals.is_empty() {
            return Err(phrase!("Respond to the pending agent request before running a command.", "Сначала ответьте на запрос агента в этом чате."));
        }
        if c.status.turn.is_some() || c.pending.is_some() {
            return Err(phrase!("The agent is busy. Wait for the reply or stop the current turn.", "Агент занят. Дождитесь ответа или остановите текущий ход."));
        }
        if c.outbox.adding.is_some() || c.outbox.taking.is_some() || c.outbox.state.busy || !c.outbox.state.items.is_empty() {
            return Err(phrase!("Wait for the message queue to clear before running an agent command.", "Перед запуском команды агента дождитесь, пока очередь сообщений опустеет."));
        }
        if c.attaching > 0 || self.requests.values().any(|r| matches!(r, Request::Clipboard(Recipient::Composer(s)) | Request::Files(s) if *s == id)) {
            return Err(phrase!("Finish selecting or pasting files before running the command.", "Сначала завершите выбор или вставку файлов."));
        }
        let draft = &c.editor.draft;
        if !draft.attachments.is_empty() {
            return Err(phrase!("Agent commands do not accept attachments. Remove the files before running the command.", "Команды агента не принимают вложения. Уберите файлы перед запуском команды."));
        }
        if !c.editor.preedit.text.is_empty() {
            return Err(phrase!("Finish composing text before running the command.", "Завершите ввод текста перед запуском команды."));
        }
        let invoked = confirmed_slash_invocation(c.meta.provider, &draft.text).ok_or(expired)?;
        let text: Arc<str> = match (invoked, name) {
            ("routines", "schedule") => draft.text.replacen("/routines", "/schedule", 1).into(),
            _ if invoked == name => draft.text.as_str().into(),
            _ => return Err(expired),
        };
        let settings = c.next_settings(models::catalogue(&self.setup, &c.meta));
        let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() });
        let (model, _) = self.model_names(c);
        Ok(Review { id, command_revision: c.command_revision, provider: c.meta.provider, connection, root: c.meta.root.clone(), settings, model, profile, revision: draft.revision, name: name.into(), text })
    }

    pub(super) fn confirm_slash(&mut self, id: SessionId, connection: ConnectionId, name: &str, cx: &mut dyn WindowCx) {
        let review = match self.slash_review(id, connection, name) {
            Ok(review) => review,
            Err(reason) => {
                self.error(reason);
                return;
            }
        };
        if self.model_available(id) {
            self.suggestions = None;
            self.show(Panel::ConfirmedSlash(Arc::new(review)), Rect::default());
            cx.announce(if self.lang().0 { "Подтвердите выполнение команды агента" } else { "Confirm agent command" }, false);
        }
    }

    pub(super) fn execute_slash(&mut self, token: u64) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == token) else { return };
        let Panel::ConfirmedSlash(review) = &p.kind else { return };
        let review = review.clone();
        self.popup = None;
        let (id, connection) = (review.id, review.connection);
        if self.slash_review(id, connection, &review.name).ok().as_ref() != Some(&review) {
            self.error(self.lang().t(L::SlashExpired));
            return;
        }
        if !self.model_available(id) {
            return;
        }
        let Some(c) = self.chats.get_mut(&id) else { return };
        let submission = Submission { answers: None, session: id, message: NativeId::unique(), draft_revision: review.revision, text: review.text.clone(), attachments: Vec::new(), settings: review.settings.clone(), steer: None };
        c.outbox.awaiting_slash = true;
        c.follow_on_submit();
        c.pending = Some(submission.clone());
        self.effects.push(Effect::ConfirmedSlash { connection, revision: review.command_revision, submission });
    }
}
