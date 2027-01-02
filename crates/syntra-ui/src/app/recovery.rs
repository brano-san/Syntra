use super::*;

pub(super) fn explanation(l: Lang, reason: DisconnectReason) -> &'static str {
    match (reason, l.0) {
        (DisconnectReason::StopUnconfirmed, true) => "Прошлый сеанс отсоединён. Остановка его работы не подтверждена. История сохранена.",
        (DisconnectReason::StopUnconfirmed, false) => "Previous session detached. Its work may still be running. Local history is preserved.",
        (DisconnectReason::MissingHistory, true) => "Ветка не найдена. Локальная история сохранена.",
        (DisconnectReason::MissingHistory, false) => "Thread not found. Your local history is safe.",
        (DisconnectReason::AccountMismatch, true) => "Открыт другой аккаунт. Войдите в исходный аккаунт.",
        (DisconnectReason::AccountMismatch, false) => "Different account. Sign in to the original account.",
        (_, true) => "Ветка недоступна. Проверьте аккаунт и среду.",
        (_, false) => "Thread unavailable. Check your account and target.",
    }
}

const CONTINUE_PAUSE: Duration = Duration::from_secs(3);

pub(super) const CONTEXT_LIMIT: usize = 64 << 10;

#[derive(PartialEq)]
pub(super) struct Review {
    revision: u64,
    root: TargetPath,
    provider: ProviderKind,
    model: Option<String>,
    profile: QuotaProfile,
    history: Arc<SessionHistory>,
    external: Option<NativeId>,
    recipient: Option<transfer::Recipient>,
}

impl Review {
    pub(super) fn imported(&self) -> bool {
        self.recipient.is_none() && self.history.source.is_some() && self.external.is_none()
    }
}

impl Chat {
    pub(super) fn detached_copy(&self) -> bool {
        self.meta.root.path.is_empty() && self.imported_copy()
    }

    pub(super) fn continuable_import(&self) -> bool {
        self.meta.provider == ProviderKind::Kimi && self.imported_copy() && !self.meta.root.path.is_empty() && self.meta.history.source.as_ref().is_some_and(|source| source.agent.is_none())
    }

    pub(super) fn imported_copy(&self) -> bool {
        self.meta.history.source.is_some()
            && self.meta.history.issue.is_none()
            && self.meta.history.forked_from.is_none()
            && self.meta.external_id.is_none()
            && self.status.connection.is_none()
            && self.scope == Scope::Foreground
            && self.pending.is_none()
            && self.outbox.state.items.is_empty()
            && !self.meta.archived
    }
}

pub(super) fn message(body: &Body, provider: ProviderKind, l: Lang) -> Option<(&'static str, &str)> {
    let (role, text) = match body {
        Body::User { text, delivery: Delivery::Accepted, .. } => (if l.0 { "Вы" } else { "You" }, text.as_ref()),
        Body::Assistant { text, complete: true, .. } => (provider.label(), text.as_str()),
        _ => return None,
    };
    (text.len() <= CONTEXT_LIMIT && !text.trim().is_empty()).then_some((role, text))
}

impl App {
    pub(super) fn continue_import(&mut self, id: SessionId, original: bool) {
        let enabled = self.settings.enabled(ProviderKind::Kimi);
        let now = Instant::now();
        let Some(chat) = self.chats.get_mut(&id).filter(|chat| enabled && chat.continuable_import() && chat.continued.is_none_or(|at| now.saturating_duration_since(at) >= CONTINUE_PAUSE)) else { return };
        chat.continued = Some(now);
        self.effects.push(Effect::ContinueImport { session: id, original });
        self.focus_field(Field::Composer(id));
    }

    pub(super) fn continue_original_rows(&self, id: SessionId) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let Some(chat) = self.chats.get(&id).filter(|chat| chat.continuable_import()) else { return vec![Item::new(l.t(L::ContextChanged), Action::Disabled)] };
        vec![
            Item::new(format!("{} · {}", chat.meta.provider.label(), chat.title(l)), Action::Disabled).decor(Decor::Heading),
            Item::new(say("Other Kimi apps cannot use this session while Syntra has it open.", "Другие приложения Kimi не смогут работать с этой сессией, пока она открыта в Syntra."), Action::Disabled),
            Item::new(say("The session leaves the Kimi archive. An old session file may be rewritten in the new format.", "Сессия будет убрана из архива Kimi. Старый файл сессии может быть перезаписан в новом формате."), Action::Disabled),
            Item::new(say("To leave the original untouched, continue as a copy.", "Чтобы не менять исходную сессию, продолжите как копию."), Action::Disabled),
            Item::new(l.t(L::Cancel), Action::Dismiss),
            Item::new(say("Continue the original", "Продолжить исходную"), Action::ContinueImport(id, true)),
        ]
    }

    pub(super) fn context_review(&self, panel: &Panel) -> Option<Review> {
        let (id, recipient) = match panel {
            Panel::Context(id) => (*id, None),
            Panel::Transfer(id, scope) => (*id, Some(self.transfer_recipient(*id, scope)?)),
            _ => return None,
        };
        let c = self.chats.get(&id)?;
        let recovering = c.meta.history.issue.is_some_and(|issue| issue != DisconnectReason::AccountMismatch) && c.meta.external_id.is_some() && c.status.connection.is_none();
        if self.current() != Some(id) || recipient.is_none() && (!self.settings.enabled(c.meta.provider) || !(c.imported_copy() || recovering)) || !c.editor.preedit.text.is_empty() {
            return None;
        }
        let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() });
        Some(Review { recipient, revision: c.editor.draft.revision, root: c.meta.root.clone(), provider: c.meta.provider, model: c.meta.settings.model.clone(), profile, history: c.meta.history.clone(), external: c.meta.external_id.clone() })
    }

    fn context_rows(&self, chat: &Chat, popup: &Popup) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let id = chat.meta.id;
        let cancel = Item::new(l.t(L::Cancel), Action::Dismiss);
        let Some(review) = popup.context.as_ref().filter(|r| self.context_review(&popup.kind).as_ref() == Some(*r)) else {
            return vec![Item::new(l.t(L::ContextChanged), Action::Disabled), cancel];
        };
        let recipient = review.recipient.as_ref();
        let provider = recipient.map_or(chat.meta.provider, |r| r.provider).label();
        let model = recipient.map_or_else(|| self.model_names(chat).0, |r| r.name.clone());
        let project = self.work_project(chat);
        let account = recipient.and_then(|r| r.account.as_deref());
        let heading = account.map_or_else(|| format!("{provider} · {model}"), |account| format!("{provider} · {account} · {model}"));
        let mut rows = vec![Item::new(heading, Action::Disabled).value(&format!("{} · {project}", l.target(&chat.meta.root.target))).help(if chat.meta.isolated_root() { l.t(L::Projectless) } else { chat.meta.root.path.as_ref() })];
        let (label, action) = if recipient.is_some() {
            if account.is_some() {
                rows.push(Item::new(say("The provider’s full context stays with the original account.", "Полный контекст провайдера останется в исходном аккаунте."), Action::Disabled).decor(Decor::Footnote));
            }
            rows.push(Item::new(say("Check for secrets. Only this text goes into the new draft.", "Проверьте текст на секреты. В новый черновик попадёт только этот текст."), Action::Disabled).decor(Decor::Footnote));
            rows.push(
                Item::new(
                    say("The new chat uses the same folder. There is no read-only guarantee: check each request before allowing it.", "Новый чат откроется в той же папке. Режим «Только чтение» не включён: проверяйте каждый запрос перед разрешением."),
                    Action::Disabled,
                )
                .decor(Decor::Footnote),
            );
            let draft = if recipient.is_some_and(|r| r.provider == ProviderKind::Antigravity) {
                say("Create draft · CLI policy", "Создать черновик · По правилам CLI")
            } else {
                say("Create draft · Ask for approval", "Создать черновик · Запрашивать разрешения")
            };
            (draft, Action::AddContext(popup.field, popup.editor.draft.revision))
        } else if review.imported() {
            rows.push(Item::new(say("Check the account before sending. The local copy cannot verify it.", "Перед отправкой проверьте аккаунт. Локальная копия его не подтверждает."), Action::Disabled).decor(Decor::Footnote));
            (say("Add to draft", "Добавить в черновик"), Action::AddContext(popup.field, popup.editor.draft.revision))
        } else {
            rows.push(Item::new(say("Only the reviewed text is added to your draft. Send it manually.", "Добавим текст в черновик. Отправьте его вручную после проверки."), Action::Disabled));
            (say("Create new thread and add to draft", "Создать ветку и добавить в черновик"), Action::Recover(id, true))
        };
        let text = &popup.editor.draft.text;
        let allowed = !text.trim().is_empty() && text.len() <= CONTEXT_LIMIT && popup.editor.preedit.text.is_empty();
        rows.push(Item::new(label, if allowed { action } else { Action::Disabled }).value(&format!("{} {}", text.len(), say("B / 64 KiB", "Б / 64 КиБ"))));
        let mut messages = vec![];
        let mut missing = false;
        if let Some(stream) = chat.streams.get(&Scope::Foreground) {
            let end = if stream.visible.is_empty() { chat.blocks } else { stream.visible.end.min(chat.blocks) };
            for n in (end.saturating_sub(96)..end).rev() {
                let Some(block) = stream.document.block(BlockId(n)) else {
                    missing = true;
                    continue;
                };
                let Some((role, text)) = message(&block.body, chat.meta.provider, l) else { continue };
                let preview: String = text.chars().take(90).collect();
                messages.push(Item::new(format!("+  {role} · {}", preview.replace(['\n', '\r'], " ")), Action::Include(popup.field, block.id, block.revision)));
                if messages.len() == 16 {
                    break;
                }
            }
        } else {
            missing = true;
        }
        let omitted = chat.blocks as usize - messages.len();
        rows.push(Item::new(format!("{} {} · {} {omitted}", say("Messages shown", "Показано реплик"), messages.len(), say("Blocks omitted", "Пропущено блоков")), Action::Disabled).decor(Decor::Heading));
        if missing {
            rows.push(Item::new(say("Some text is not loaded. Scroll to it and reopen this list.", "Часть текста не загружена. Прокрутите ленту к нему и откройте список заново."), Action::Disabled).decor(Decor::Footnote));
        }
        rows.extend(messages.into_iter().rev());
        rows.push(Item::new(say("Only text is copied. Attachments and tools are excluded.", "Переносится только текст. Вложения и действия инструментов исключены."), Action::Disabled).decor(Decor::Footnote));
        rows.push(cancel);
        rows
    }

    pub(super) fn recovery_entries(&self, id: SessionId, popup: &Popup) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let Some(chat) = self.chats.get(&id) else { return vec![] };
        if matches!(popup.kind, Panel::Context(_) | Panel::Transfer(..)) {
            return self.context_rows(chat, popup);
        }
        let Some(issue) = chat.meta.history.issue else { return vec![] };
        let mut rows = vec![Item::new(explanation(l, issue), Action::Disabled).decor(Decor::Heading)];
        let provider = chat.meta.provider.label();
        let project = self.work_project(chat);
        rows.push(Item::new(format!("{provider} · {}", l.target(&chat.meta.root.target)), Action::Disabled).value(project).help(if chat.meta.isolated_root() { l.t(L::Projectless) } else { chat.meta.root.path.as_ref() }));
        let enabled = self.settings.enabled(chat.meta.provider) && chat.status.connection.is_none();
        rows.push(Item::new(say("A new thread cannot see the previous context or tool state.", "Новой ветке недоступны история и состояние инструментов."), Action::Disabled));
        if enabled && issue != DisconnectReason::StopUnconfirmed {
            rows.push(Item::new(say("Check original account and target again", "Проверить исходный аккаунт и среду ещё раз"), Action::Recover(id, false)));
        }
        if enabled && issue != DisconnectReason::AccountMismatch {
            rows.push(Item::new(if l.0 { format!("Создать новую ветку {provider} без контекста") } else { format!("Start a clean {provider} thread") }, Action::Recover(id, true)));
            rows.push(Item::new(say("Review summary or select messages…", "Составить резюме или выбрать сообщения…"), Action::Open(Panel::Context(id))));
        }
        if !chat.editor.draft.text.is_empty() {
            rows.push(Item::new(say("Copy draft", "Скопировать черновик"), Action::CopyCommand(chat.editor.draft.text.clone())));
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        rows
    }

    pub(super) fn include_in_summary(&mut self, field: u64, block: BlockId, revision: u32) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field && p.entries.iter().any(|i| i.action == Action::Include(field, block, revision))) else { return };
        let (Panel::Context(id) | Panel::Transfer(id, _)) = p.kind else { return };
        if p.context.is_none() || self.context_review(&p.kind) != p.context || !p.editor.preedit.text.is_empty() {
            return;
        }
        let Some(chat) = self.chats.get(&id) else { return };
        let Some(block) = chat.streams.get(&Scope::Foreground).and_then(|s| s.document.block(block)).filter(|b| b.revision == revision) else {
            self.error(self.lang().t(L::ContextChanged));
            return;
        };
        let Some((role, text)) = message(&block.body, chat.meta.provider, self.lang()) else { return };
        let Some(p) = self.popup.as_mut() else { return };
        let n = p.editor.draft.text.len();
        let separator = if n == 0 { "" } else { "\n\n" };
        let addition = format!("{separator}{role}\n{text}");
        if n + addition.len() > CONTEXT_LIMIT {
            self.error(self.lang().t(L::ContextLimit));
            return;
        }
        p.editor.select(n, false);
        p.editor.insert(&addition, false);
    }

    pub(super) fn add_context(&mut self, field: u64, revision: u64) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field && p.editor.draft.revision == revision && p.entries.iter().any(|i| i.action == Action::AddContext(field, revision))) else { return };
        let (Panel::Context(id) | Panel::Transfer(id, _)) = p.kind else { return };
        let Some(review) = p.context.as_ref() else { return };
        if self.context_review(&p.kind) != p.context {
            self.error(self.lang().t(L::ContextChanged));
            return;
        }
        let text = &p.editor.draft.text;
        if !p.editor.preedit.text.is_empty() || text.trim().is_empty() || text.len() > CONTEXT_LIMIT {
            return;
        }
        if let Some(recipient) = &review.recipient {
            self.create_transfer(recipient.clone(), text.clone());
            return;
        }
        if !review.imported() {
            return;
        }
        let Some(chat) = self.chats.get_mut(&id) else { return };
        chat.editor.prepend_context(text);
        self.effects.push(chat.save_draft());
        if chat.detached_copy() {
            self.show(Panel::Select(id, Selector::Project), Rect::default());
            return;
        }
        self.popup = None;
        self.focus_field(Field::Composer(id));
    }

    pub(super) fn recover(&mut self, session: SessionId, restart: bool) {
        let Some(p) = self.popup.as_ref().filter(|p| matches!(p.kind,Panel::Recover(s) | Panel::Context(s) if s == session) && p.entries.iter().any(|i| i.action == Action::Recover(session, restart))) else { return };
        let summary = p.kind == Panel::Context(session);
        if summary && (!restart || !p.editor.preedit.text.is_empty() || p.editor.draft.text.trim().is_empty() || p.context.is_none() || self.context_review(&p.kind) != p.context) {
            return;
        }
        let Some(c) = self.chats.get_mut(&session).filter(|c| c.status.connection.is_none() && c.meta.history.issue.is_some() && self.settings.enabled(c.meta.provider)) else { return };
        if !c.opened {
            let Some(external) = c.meta.external_id.clone() else { return };
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(external) });
            c.opened = true;
        }
        if summary {
            c.editor.prepend_context(p.editor.draft.text.trim());
            self.effects.push(c.save_draft());
        }
        self.popup = None;
        self.focus_field(Field::Composer(session));
        self.effects.push(Effect::Recover { session, restart });
    }
}
