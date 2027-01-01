use super::*;

impl App {
    pub(super) fn export_choices(&self, id: SessionId) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        if let Some((owner, request, _)) = self.exporting {
            let title = self.chats.get(&owner).map_or_else(String::new, |c| c.title(l).to_string());
            return vec![Item::new(l.t(L::Exporting), Action::Disabled).help(title), Item::new(say("Continue in background", "Продолжить в фоне"), Action::Dismiss), Item::new(say("Cancel export", "Отменить экспорт"), Action::CancelExport(request))];
        }
        let Some(c) = self.chats.get(&id) else { return vec![Item::new(l.t(L::Close), Action::Dismiss)] };
        let available = c.persisted && c.blocks > 0 && c.status.turn.is_none();
        let mut rows = vec![
            Item::new(c.title(l), Action::Disabled),
            Item::new(say("All saved messages in this chat", "Все сохранённые сообщения чата"), Action::Disabled),
            Item::new(say("Excludes attachments, tools and subagents", "Без вложений, инструментов и подагентов"), Action::Disabled),
            Item::new(say("Choose a new local .md file", "Выберите новый локальный файл .md"), Action::Disabled),
        ];
        if available {
            rows.push(Item::new(say("Choose file…", "Выбрать файл…"), Action::PickExport(id)));
        } else {
            rows.push(Item::new(say("Wait for a complete conversation", "Дождитесь завершения хода"), Action::Disabled));
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        rows
    }

    pub(super) fn pick_export(&mut self, id: SessionId, cx: &mut dyn WindowCx) {
        if self.exporting.is_some() || self.requests.values().any(|r| matches!(r, Request::Export(_))) {
            return;
        }
        let Some(c) = self.chats.get(&id).filter(|c| c.persisted && c.blocks > 0 && c.status.turn.is_none()) else {
            self.error(self.lang().t(L::SlashNotFinished));
            return;
        };
        let chat = ExportChat { session: id, revision: c.revision, blocks: c.blocks, russian: self.lang().0 };
        if let Some(key) = self.request(Request::Export(chat)) {
            cx.pick_save(key, self.lang().t(L::SaveChat), "Syntra.md");
        }
    }

    pub(super) fn start_export(&mut self, request: u64, chat: ExportChat, path: std::path::PathBuf) {
        if self.exporting.is_some() || !self.chats.get(&chat.session).is_some_and(|c| c.persisted && c.blocks == chat.blocks && c.revision == chat.revision && c.status.turn.is_none()) {
            self.export_notice(ExportResult::Incomplete);
            return;
        }
        let Some(c) = self.chats.get(&chat.session) else { return };
        self.exporting = Some((chat.session, request, c.editor.draft.revision));
        self.effects.push(Effect::ExportChat { request, chat, path });
        self.show(Panel::Export(chat.session), Rect::default());
    }

    pub(super) fn finish_export(&mut self, request: u64, result: ExportResult) {
        let Some((id, active, original)) = self.exporting else { return };
        if active != request {
            return;
        }
        self.exporting = None;
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Export(_))) {
            self.popup = None;
        }
        if matches!(result, ExportResult::Saved(_)) {
            if let Some(c) = self.chats.get_mut(&id).filter(|c| c.editor.draft.revision == original && c.editor.draft.text.trim() == "/export file") {
                c.editor.select_all();
                c.editor.insert("", false);
            }
        }
        self.export_notice(result);
    }

    fn export_notice(&mut self, result: ExportResult) {
        let ru = self.lang().0;
        let say = |en: &'static str, ru_text: &'static str| if ru { ru_text } else { en };
        let message: String = match result {
            ExportResult::Saved(n) => return self.success(format!("{} · {n}", say("Messages saved", "Сохранено сообщений"))),
            ExportResult::Incomplete => say("Chat changed or incomplete. No file saved.", "Чат изменился или неполон. Файл не сохранён.").into(),
            ExportResult::Exists => say("File exists. Choose a new name.", "Файл уже существует. Выберите другое имя.").into(),
            ExportResult::InvalidPath => say("Choose a local file name ending in .md and an existing folder.", "Выберите существующую локальную папку и укажите имя файла с расширением .md.").into(),
            ExportResult::MissingDirectory => say("The export folder is missing. Choose an existing folder.", "Папка для экспорта не найдена. Выберите существующую папку.").into(),
            ExportResult::Denied => say("No write access to the export folder. Select another folder.", "Нет прав на запись в папку экспорта. Выберите другую папку.").into(),
            ExportResult::DiskFull => say("Not enough space for export. Free up space or choose another drive.", "Для экспорта не хватает места. Освободите место или выберите другой диск.").into(),
            ExportResult::UnsupportedDestination => say("The destination does not support hard links. Export to another drive.", "Диск не поддерживает жёсткие ссылки. Для экспорта выберите другой диск.").into(),
            ExportResult::HistoryRead => say("Cannot read the chat history. Reopen the chat and check its contents.", "Не удалось прочитать историю. Откройте чат заново и проверьте его содержимое.").into(),
            ExportResult::Busy => say("The export queue is full. Wait for pending tasks to finish.", "Очередь задач заполнена. Дождитесь окончания обработки, чтобы начать экспорт.").into(),
            ExportResult::Cancelled => return self.inform(say("Export cancelled", "Экспорт отменён")),
            ExportResult::Failed => say("Could not finish the export. Check the drive and choose a writable local folder.", "Не удалось завершить экспорт. Проверьте диск и выберите доступную для записи локальную папку.").into(),
        };
        self.error(message);
    }
}
