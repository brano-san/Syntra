use super::*;
use syntra_core::history::{ComparisonIssue as Problem, ComparisonResult, Difference};

fn issue_text(l: Lang, reason: Problem) -> &'static str {
    let (en, ru) = match reason {
        Problem::Offline => ("Target offline. Connect it and try again.", "Среда недоступна. Подключите её и повторите сверку."),
        Problem::AccountChanged => ("The provider account changed. Switch to the original account.", "Аккаунт провайдера изменился. Вернитесь в исходный аккаунт."),
        Problem::ProfileChanged => ("The history folder, user or target changed.", "Изменилась папка истории, пользователь или среда."),
        Problem::SignedOut => ("Sign in to the original account before comparing.", "Перед сверкой войдите в исходный аккаунт."),
        Problem::UnverifiedAccount => ("Cannot verify the original account. Check sign-in.", "Не удалось подтвердить исходный аккаунт. Проверьте вход."),
        Problem::Missing => ("The source file was deleted or moved.", "Исходный файл удалён или перемещён."),
        Problem::Denied => ("Access to the source file was denied.", "Нет прав на чтение исходного файла."),
        Problem::IdentityChanged => ("The source session ID or working folder no longer matches.", "Идентификатор исходной сессии или её рабочая папка не совпадают."),
        Problem::ChangedWhileReading => ("The file changed during comparison. Try again.", "Файл изменился во время сверки. Повторите попытку."),
        Problem::Incomplete => ("Some history folders could not be checked.", "Не все папки истории удалось проверить."),
        Problem::TooLarge => ("The source is too large to compare safely.", "Размер исходной истории превышает лимит сверки."),
        Problem::Unreadable => ("Could not read the CLI history file.", "Не удалось прочитать файл истории CLI."),
        Problem::Disabled => ("Enable this provider in Settings to compare.", "Для сверки включите провайдера в настройках."),
    };
    if l.0 {
        ru
    } else {
        en
    }
}

fn describe(l: Lang, chat: &Chat, result: ComparisonResult, offset: i64) -> String {
    let say = |en, ru| if l.0 { ru } else { en };
    let unchanged = say("Your local copy was not changed.", "Локальная копия сохранена без изменений.");
    let report = match result {
        Err(reason) => return format!("{}\n\n{unchanged}", issue_text(l, reason)),
        Ok(report) => report,
    };
    let summary = match report.difference {
        Difference::Identical => say("The source content is unchanged since import.", "Содержимое файла не изменилось с момента импорта."),
        Difference::Appended => say("New material since import", "Новые данные после импорта"),
        Difference::MessagesOnly if report.messages.is_empty() => say("The messages match. Only text was compared for this older copy.", "Сообщения совпадают. Для этой старой копии проверен только текст."),
        Difference::MessagesOnly => say("New messages since import. Only text was compared for this older copy.", "Новые сообщения после импорта. Для этой старой копии проверен только текст."),
        Difference::Diverged => say("The histories diverged. Showing the CLI version separately.", "Истории расходятся. Версия CLI показана отдельно."),
        Difference::Unverified => say("Older import without a file fingerprint. Showing the CLI version separately.", "У старой копии нет исходной контрольной суммы. Версия CLI показана отдельно."),
    };
    let now = now_ms().saturating_add(offset);
    let stamp = |size, modified: i64| format!("{size} {} · {}", say("B", "Б"), l.clock(modified.saturating_add(offset), now));
    let mut text = format!("{summary}\n{unchanged}\n");
    if let Some(original) = &chat.meta.history.import_stamp {
        text.push_str(&format!("\n{} · {}", say("At import", "При импорте"), stamp(original.size, original.modified_ms)));
    }
    text.push_str(&format!("\nCLI · {}", stamp(report.size, report.modified_ms)));
    if !report.account_verified {
        text.push_str(say("\nThe account was not recorded at import. Only the local profile was checked.", "\nПри импорте аккаунт не был известен. Проверен только локальный профиль."));
    }
    if report.warnings > 0 {
        text.push_str(&format!("\n{} · {}", say("Parsing warnings", "Предупреждения при чтении"), report.warnings));
    }
    if report.truncated {
        text.push_str(say("\nOnly part of the latest text is shown.", "\nПоказана только часть последних сообщений."));
    }
    if report.difference == Difference::Appended && report.messages.is_empty() {
        text.push_str(say("\nNo new text messages.", "\nНовых текстовых сообщений нет."));
    }
    for message in report.messages {
        let role = if message.user { say("You", "Вы") } else { chat.meta.provider.label() };
        text.push_str(&format!("\n\n{role}\n{}", l.pick(&message.text)));
    }
    text
}

impl App {
    pub(super) fn comparison_item(&self, id: SessionId) -> Option<Item> {
        let c = self.chats.get(&id)?;
        if self.current() != Some(id) || c.scope != Scope::Foreground || c.meta.history.source.is_none() {
            return None;
        }
        let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() });
        Some(Item::new(self.lang().t(L::CompareHistory), Action::Open(Panel::Compare(id, profile))))
    }

    pub(super) fn begin_comparison(&mut self, pop: &mut Popup) {
        let Panel::Compare(session, profile) = pop.kind else { return };
        if let Some(reason) = self.comparison_problem(session, profile) {
            pop.editor = Editor::from_draft(Draft { text: issue_text(self.lang(), reason).into(), ..Draft::default() });
        } else {
            self.effects.push(Effect::CompareHistory { request: pop.field, session, profile });
        }
    }

    fn comparison_problem(&self, id: SessionId, profile: QuotaProfile) -> Option<Problem> {
        let Some(c) = self.chats.get(&id).filter(|c| c.scope == Scope::Foreground && c.meta.history.source.is_some() && self.current() == Some(id)) else { return Some(Problem::IdentityChanged) };
        let scope = QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() };
        if !self.settings.enabled(scope.provider) {
            Some(Problem::Disabled)
        } else if !self.targets.contains(&scope.target) || !scope.target.is_local() && matches!(self.hosts.get(&scope.target), Some(HostStatus::Lost { .. } | HostStatus::Idle)) {
            Some(Problem::Offline)
        } else if self.quota.entry(&scope).is_some_and(|q| q.availability == QuotaAvailability::SignedOut) || matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::SignedOut { .. })) {
            Some(Problem::SignedOut)
        } else if self.quota.profile(&scope) != profile || c.meta.history.issue == Some(DisconnectReason::AccountMismatch) {
            Some(Problem::AccountChanged)
        } else {
            None
        }
    }

    pub(super) fn compared(&mut self, request: u64, result: ComparisonResult) {
        let Some(Panel::Compare(id, profile)) = self.popup.as_ref().filter(|p| p.field == request && p.editor.draft.text.is_empty()).map(|p| &p.kind) else { return };
        let Some(c) = self.chats.get(id) else { return };
        let result = self.comparison_problem(*id, *profile).map_or(result, Err);
        let text = describe(self.lang(), c, result, self.utc_offset_ms);
        if let Some(pop) = &mut self.popup {
            pop.editor = Editor::from_draft(Draft { text, ..Draft::default() });
        }
    }

    pub(super) fn draw_comparison<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup) {
        let Panel::Compare(id, profile) = pop.kind else { return };
        let l = self.lang();
        let k = ui.scale;
        let p = ui.palette;
        let r = self.size.inset((self.size.w * 0.06).max((self.size.w - 680. * k) * 0.5), (self.size.h * 0.08).max((self.size.h - 550. * k) * 0.5));
        let target = self.chats.get(&id).map_or_else(String::new, |c| format!("{} · {}", c.meta.provider.label(), l.target(&c.meta.root.target)));
        if let Some(reason) = self.comparison_problem(id, profile) {
            let text = self.chats.get(&id).map_or_else(|| issue_text(l, reason).into(), |chat| describe(l, chat, Err(reason), self.utc_offset_ms));
            if pop.editor.draft.text != text {
                pop.editor = Editor::from_draft(Draft { text, ..Draft::default() });
            }
        }
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, l.t(L::CompareHistory), r, Region::Menu, pop.field);
        sf.put(self.size, Action::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, &target);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        ui.label(Rect::new(r.x + 16. * k, r.y, r.w - 60. * k, 42. * k), l.t(L::CompareHistory), Style::Strong, p.text);
        sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), Action::Dismiss, l.t(L::Close), "×");
        ui.label(Rect::new(r.x + 16. * k, r.y + 38. * k, r.w - 32. * k, 24. * k), &target, Style::Caption, p.secondary);
        let body = Rect::new(r.x + 16. * k, r.y + 72. * k, (r.w - 32. * k).max(1.), (r.h - 88. * k).max(1.));
        pop.editor.draw(ui, body, false, l.t(L::Loading));
        let text = &pop.editor.draft.text;
        sf.put(body, Action::Disabled, Role::Text, if text.is_empty() { l.t(L::Loading) } else { text });
    }
}
