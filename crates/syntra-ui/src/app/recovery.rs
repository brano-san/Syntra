use super::*;

pub(super) fn explanation(l: Lang, reason: DisconnectReason) -> &'static str {
    match (reason, l.0) {
        (DisconnectReason::MissingHistory, true) => "Ветка не найдена. Локальная история сохранена.",
        (DisconnectReason::MissingHistory, false) => "Thread not found. Your local history is safe.",
        (DisconnectReason::AccountMismatch, true) => "Открыт другой аккаунт. Войдите в исходный аккаунт.",
        (DisconnectReason::AccountMismatch, false) => "Different account. Sign in to the original account.",
        (_, true) => "Ветка недоступна. Проверьте аккаунт и среду.",
        (_, false) => "Thread unavailable. Check your account and target.",
    }
}

impl App {
    pub(super) fn recovery_entries(&self, id: SessionId, popup: &Popup) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let Some(chat) = self.chats.get(&id) else { return vec![] };
        let Some(issue) = chat.meta.history.issue else { return vec![] };
        let mut rows = vec![Item::new(explanation(l, issue), Action::Disabled).decor(Decor::Heading)];
        let provider = chat.meta.provider.label();
        let project = self.projects.iter().find(|p| p.id == chat.meta.project).map_or(l.t(L::Project), |p| &p.name);
        rows.push(Item::new(format!("{provider} · {}", l.target(&chat.meta.root.target)), Action::Disabled).value(project).help(chat.meta.root.path.as_ref()));
        let enabled = self.settings.enabled(chat.meta.provider) && chat.status.connection.is_none();
        let restart = enabled && issue != DisconnectReason::AccountMismatch;
        if popup.kind == Panel::Context(id) && restart {
            rows.push(Item::new(say("Only the reviewed text is added to your draft. Send it manually.", "Добавим текст в черновик. Отправьте его вручную после проверки."), Action::Disabled));
            rows.push(Item::new(say("Create new thread and add to draft", "Создать ветку и добавить в черновик"), if popup.editor.draft.text.trim().is_empty() { Action::Disabled } else { Action::Recover(id, true) }));
            rows.push(Item::new(say("Add recent messages to the summary", "Добавить недавние сообщения в резюме"), Action::Disabled).decor(Decor::Heading));
            if let Some(stream) = chat.streams.get(&Scope::Foreground) {
                for n in (chat.blocks.saturating_sub(96)..chat.blocks).rev() {
                    let Some(block) = stream.document.block(BlockId(n)) else { continue };
                    let (role, text) = match &block.body {
                        Body::User { text, .. } => (say("You", "Вы"), text.as_ref()),
                        Body::Assistant { text, complete: true, .. } => (provider, text.as_str()),
                        _ => continue,
                    };
                    let preview: String = text.chars().take(90).collect();
                    if !preview.is_empty() && text.len() <= 65536 && rows.len() < 21 {
                        rows.push(Item::new(format!("+  {role} · {}", preview.replace(['\n', '\r'], " ")), Action::Include(id, block.id)));
                    }
                }
            }
        } else {
            rows.push(Item::new(say("A new thread cannot see the previous context or tool state.", "Новой ветке недоступны история и состояние инструментов."), Action::Disabled));
            if enabled {
                rows.push(Item::new(say("Check original account and target again", "Проверить исходный аккаунт и среду ещё раз"), Action::Recover(id, false)));
            }
            if restart {
                rows.push(Item::new(if l.0 { format!("Создать новую ветку {provider} без контекста") } else { format!("Start a clean {provider} thread") }, Action::Recover(id, true)));
                rows.push(Item::new(say("Review summary or select messages…", "Составить резюме или выбрать сообщения…"), Action::Open(Panel::Context(id))));
            }
            if !chat.editor.draft.text.is_empty() {
                rows.push(Item::new(say("Copy draft", "Скопировать черновик"), Action::CopyCommand(chat.editor.draft.text.clone())));
            }
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        rows
    }

    pub(super) fn include_in_summary(&mut self, id: SessionId, block: BlockId) {
        let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Context(id) && p.entries.iter().any(|i| i.action == Action::Include(id, block))) else { return };
        let Some(chat) = self.chats.get(&id) else { return };
        let Some(block) = chat.streams.get(&Scope::Foreground).and_then(|s| s.document.block(block)) else { return };
        let text = match &block.body {
            Body::User { text, .. } => text.as_ref(),
            Body::Assistant { text, complete: true, .. } => text.as_str(),
            _ => return,
        };
        let n = p.editor.draft.text.len();
        if n + text.len() + 2 <= 65536 {
            p.editor.select(n, false);
            if n > 0 {
                p.editor.insert("\n\n", false);
            }
            p.editor.insert(text, false);
        } else {
            self.error(syntra_core::phrase!("Summary exceeds 64 KiB", "Резюме больше 64 КиБ"));
        }
    }

    pub(super) fn recover(&mut self, session: SessionId, restart: bool) {
        let Some(p) = self.popup.as_ref().filter(|p| matches!(p.kind,Panel::Recover(s) | Panel::Context(s) if s == session) && p.entries.iter().any(|i| i.action == Action::Recover(session, restart))) else { return };
        let Some(c) = self.chats.get_mut(&session).filter(|c| c.status.connection.is_none() && c.meta.history.issue.is_some() && self.settings.enabled(c.meta.provider)) else { return };
        if !c.opened {
            let Some(external) = c.meta.external_id.clone() else { return };
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(external) });
            c.opened = true;
        }
        if restart && p.kind == Panel::Context(session) && !p.editor.draft.text.trim().is_empty() {
            let prefix = format!("{}\n\n", p.editor.draft.text.trim());
            if !c.editor.draft.text.starts_with(&prefix) {
                c.editor.select(0, false);
                c.editor.insert(&prefix, false);
                self.effects.push(c.save_draft());
            }
        }
        self.popup = None;
        self.focus_field(Field::Composer(session));
        self.effects.push(Effect::Recover { session, restart });
    }
}
