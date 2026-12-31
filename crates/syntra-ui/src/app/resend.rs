use super::*;

struct Check {
    token: u64,
    submission: Submission,
    queue: bool,
    connection: Option<ConnectionId>,
    turn: Option<NativeId>,
    provider: ProviderKind,
    root: TargetPath,
    unsent: bool,
}

fn unavailable(setup: Option<&ProviderSetup>) -> bool {
    matches!(setup, Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Missing { .. } | ProviderSetup::Foreign { .. }))
}

#[derive(Default)]
pub(super) struct State {
    checking: Option<Check>,
    last: Option<(SessionId, BlockId, Instant)>,
}

impl State {
    pub(super) fn blocks_restart(&self) -> bool {
        self.checking.is_some()
    }
}

impl App {
    pub(super) fn repeat_prompt(&mut self, id: SessionId, block: BlockId, confirmed: Option<bool>) {
        let Some(chat) = self.chats.get(&id) else { return };
        if self.resend.checking.is_some() || self.closing || chat.scope != Scope::Foreground || chat.meta.archived || chat.pending.is_some() || chat.outbox.adding.is_some() || chat.outbox.taking.is_some() {
            return;
        }
        if chat.meta.history.issue.is_some() {
            self.show(Panel::Recover(id), Rect::default());
            return;
        }
        if self.resend.last.is_some_and(|(s, b, when)| s == id && b == block && when.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let Some(Body::User { text, attachments, delivery, steering, .. }) = chat.current().and_then(|s| s.document.block(block)).map(|b| &b.body) else { return };
        if !matches!(delivery, Delivery::Rejected | Delivery::Accepted | Delivery::Unconfirmed) || *steering && *delivery == Delivery::Accepted {
            return;
        }
        if chat.meta.provider != ProviderKind::Codex && claude_slash_name(text.trim_start()).is_some() {
            self.error(if self.lang().0 { "Скопируйте команду в поле ввода и подтвердите запуск." } else { "Copy this command into the composer and confirm it there." });
            return;
        }
        let queue = chat.must_queue();
        if (queue || *delivery == Delivery::Unconfirmed) && confirmed.is_none() {
            self.show(Panel::Resend(id, block, queue), Rect::default());
            return;
        }
        let target = chat.meta.root.target.clone();
        if confirmed.is_some_and(|old| old != queue) {
            self.error(self.lang().t(L::ResendChanged));
            return;
        }
        if attachments.iter().any(|a| a.source.target != target) {
            self.error(self.lang().t(L::WrongTarget));
            return;
        }
        if chat.meta.root.path.is_empty() {
            self.error(self.lang().t(L::Choose));
            return;
        }
        let provider = chat.meta.provider;
        if unavailable(self.setup.get(&(provider, target.clone(), chat.meta.history.login))) {
            self.show(Panel::Setup(id), Rect::default());
            return;
        }
        if !provider.supports_permission(chat.meta.settings.permissions) {
            self.show(Panel::Select(id, Selector::Permission), Rect::default());
            return;
        }
        let unsent = matches!(delivery, Delivery::Rejected | Delivery::Unconfirmed);
        let submission = Submission { session: id, message: native(), draft_revision: 0, text: text.clone(), attachments: attachments.clone(), settings: chat.next_settings(models::catalogue(&self.setup, &chat.meta)), steer: None };
        let connection = chat.status.connection;
        let turn = chat.status.turn.as_ref().map(|t| t.id.clone());
        let root = chat.meta.root.clone();
        if !self.model_available(id) {
            return;
        }
        let request = token();
        let files: Vec<_> = submission.attachments.iter().map(|a| a.source.clone()).collect();
        self.resend.last = Some((id, block, Instant::now()));
        self.resend.checking = Some(Check { token: request, submission, queue, connection, turn, provider, root, unsent });
        if files.is_empty() {
            self.checked_prompt(request, true)
        } else {
            self.effects.push(Effect::CheckAttachments { request, target, files })
        }
    }

    pub(super) fn checked_prompt(&mut self, request: u64, available: bool) {
        if self.resend.checking.as_ref().is_none_or(|c| c.token != request) {
            return;
        }
        let Some(Check { mut submission, queue, connection, turn, provider, root, unsent, .. }) = self.resend.checking.take() else { return };
        if !available {
            self.error(if self.lang().0 {
                "Вложение недоступно. Запрос не отправлен. Проверьте файл и права на чтение."
            } else {
                "An attachment is unavailable. Nothing was sent. Check the file and read permissions."
            });
            return;
        }
        let session = submission.session;
        let Some(c) = self.chats.get_mut(&session) else { return };
        let busy = c.must_queue();
        let models = models::catalogue(&self.setup, &c.meta);
        if self.closing
            || busy != queue
            || connection != c.status.connection
            || turn.as_ref() != c.status.turn.as_ref().map(|t| &t.id)
            || provider != c.meta.provider
            || root != c.meta.root
            || unavailable(self.setup.get(&(provider, root.target, c.meta.history.login)))
            || c.pending.is_some()
            || c.outbox.adding.is_some()
            || c.outbox.taking.is_some()
            || c.meta.history.issue.is_some()
            || c.meta.archived
            || !self.settings.enabled(c.meta.provider)
            || c.next_settings(models) != submission.settings
            || !models.is_empty() && !submission.settings.available(models)
        {
            self.error(self.lang().t(L::ResendChanged));
            return;
        }
        let draft = &c.editor.draft;
        if unsent && draft.text == *submission.text && draft.attachments == submission.attachments {
            submission.draft_revision = draft.revision;
        }
        if !queue {
            self.route(Effect::Submit(submission));
            return;
        }
        let item = Arc::new(QueueItem { message: submission.message, draft: Draft { revision: submission.draft_revision, text: submission.text.to_string(), attachments: submission.attachments, ..Default::default() } });
        c.outbox.adding = Some(item.clone());
        self.effects.push(Effect::Enqueue { session, item, during: c.live(), settings: c.meta.settings.clone() });
    }
}
