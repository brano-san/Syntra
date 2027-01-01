use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Review {
    pub(super) id: SessionId,
    pub(super) block: BlockId,
    pub(super) native: bool,
    pub(super) rewind: bool,
    pub(super) latest: bool,
    connection: Option<ConnectionId>,
    source: NativeId,
    root: TargetPath,
    settings: ProviderSettings,
    profile: QuotaProfile,
    loading: bool,
    preview: Option<Box<TurnPreview>>,
}

impl Review {
    pub(super) fn before(mut self) -> Self {
        self.rewind = true;
        self
    }

    pub(super) fn latest(mut self) -> Self {
        self.latest = true;
        self
    }

    pub(super) fn editable(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.completed && (self.rewind || !p.point.native))
    }
}

impl App {
    fn branch_side(&self) -> Option<Side> {
        [Side::Right, Side::Bottom].into_iter().find(|&side| self.can_split(Source::New, self.layout.focused(), side))
    }

    pub(super) fn review_turn(&self, id: SessionId, block: BlockId) -> Option<Review> {
        let c = self.chats.get(&id)?;
        if self.current() != Some(id) || self.closing || !c.persisted || c.scope != Scope::Foreground || c.meta.archived || c.meta.history.issue.is_some() || c.fork_revision.is_some() || c.save_failed || c.saving_settings > 0 || !self.settings.enabled(c.meta.provider) {
            return None;
        }
        let source = c.meta.external_id.clone()?;
        let native = c.status.connection.is_some() && c.status.link == Link::Ready && c.status.ready.as_ref().is_some_and(|r| r.capabilities.fork_at_turn && r.external_id == source);
        let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() });
        Some(Review { id, block, native, rewind: false, latest: false, source, connection: c.status.connection, root: c.meta.root.clone(), settings: c.meta.settings.clone(), profile, loading: true, preview: None })
    }

    pub(super) fn can_rewind(&self, review: &Review) -> bool {
        review.native
            && self.chats.get(&review.id).is_some_and(|c| c.meta.provider == ProviderKind::Qwen && c.meta.history.qwen_native && c.status.turn.is_none() && c.status.approvals.is_empty() && c.pending.is_none() && c.outbox.state.items.is_empty() && !c.outbox.state.busy)
    }

    pub(super) fn turn_details(&mut self, request: u64, mut preview: Option<Box<TurnPreview>>) {
        let Some(p) = self.popup.as_mut().filter(|p| p.field == request) else { return };
        let Panel::Turn(r) = &mut p.kind else { return };
        if !r.loading {
            return;
        }
        let review = Arc::make_mut(r);
        review.loading = false;
        if let Some(info) = &mut preview {
            let in_range = if review.rewind { info.point.through <= review.block.0 } else { review.latest || info.point.through > review.block.0 };
            if info.point.parent != review.id || !in_range || info.point.native && !review.native || review.rewind && (!review.native || info.point.native != (info.point.through != 0)) {
                return;
            }
            let text = std::mem::take(&mut info.context);
            p.editor = Editor::from_draft(Draft { cursor: text.len(), text, ..Default::default() });
        }
        review.preview = preview;
        self.refresh_choices();
    }

    pub(super) fn turn_rows(&self, r: &Review, p: &Popup) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let cancel = Item::new(l.t(L::Cancel), Action::Dismiss);
        let disabled = |msg: &str| Item::new(msg, Action::Disabled);
        if r.loading {
            return vec![disabled(l.t(L::Loading)), cancel];
        }
        let Some(info) = &r.preview else {
            if r.rewind {
                return vec![disabled(say("Choose a completed Qwen Code text turn without attachments and with a verified history.", "Выберите завершённый текстовый ход Qwen Code без вложений с подтверждённой историей.")), cancel];
            }
            return vec![disabled(say("No confirmed turn boundary. Wait for completion or choose a newer turn.", "Граница хода неизвестна. Дождитесь ответа или выберите более новый ход.")), cancel];
        };
        let Some(current) = self.review_turn(r.id, r.block) else { return vec![disabled(l.t(L::ContextChanged)), cancel] };
        if current.source != r.source || current.root != r.root || current.connection != r.connection || current.settings != r.settings || current.profile != r.profile || current.native != r.native || r.rewind && !self.can_rewind(&current) {
            return vec![disabled(l.t(L::ContextChanged)), cancel];
        }
        let chat = &self.chats[&r.id];
        let path = format!("{} · {} · {}", say("Shared folder", "Общая папка"), l.target(&r.root.target), r.root.path);
        let mut rows = vec![
            disabled(&format!("{} {} · {}", if r.rewind { say("Before turn", "До хода") } else { say("Through turn", "После хода") }, info.ordinal, info.label)).help(&info.label).decor(Decor::Heading),
            disabled("").decor(Decor::Header(path)),
            disabled(&format!("{} · {}", chat.meta.provider.label(), self.model_names(chat).0)).value(&format!("{} · {}", say("Messages", "Сообщения"), info.point.messages)),
        ];
        if !info.completed {
            rows.push(disabled(say("Only completed turns can be forked.", "Ветку можно создать только после успешно завершённого хода.")));
            rows.push(cancel);
            return rows;
        }
        rows.push(disabled(say("Later messages and live tasks stay in the original chat.", "Поздние сообщения и задачи останутся в исходном чате.")));
        if matches!(r.settings.permissions, PermissionMode::Full | PermissionMode::Auto | PermissionMode::AcceptEdits) {
            rows.push(disabled(say("The fork will ask for approval.", "Ветка будет запрашивать разрешения.")));
        }
        if r.rewind {
            rows.push(disabled(say("The original chat and files stay unchanged. Review the draft and send it manually.", "Исходный чат и файлы сохранятся. Проверьте черновик и отправьте его вручную.")));
        } else if info.point.native {
            rows.push(disabled(if chat.meta.provider == syntra_core::event::ProviderKind::Qwen {
                say("Qwen Code will branch at this turn when you send the first message. Files stay unchanged.", "При отправке первого сообщения Qwen Code создаст ветку до этого хода включительно. Файлы останутся без изменений.")
            } else if chat.meta.provider.is_opencode() {
                say("OpenCode will copy the conversation and verify approval rules before the first message.", "Перед первым сообщением OpenCode скопирует чат и проверит правила разрешений.")
            } else {
                say("Codex will fork this thread when you send the first message.", "Codex создаст ветку при отправке первого сообщения.")
            }));
        } else {
            rows.push(disabled(say("New session. Send the draft manually after review.", "Новая сессия. Проверьте черновик и отправьте его вручную.")));
            if info.included < info.point.messages {
                rows.push(disabled(say("The draft is limited to 64 KiB. Edit it or write a summary.", "Черновик ограничен 64 КиБ. Отредактируйте его или напишите резюме.")));
            }
            rows.push(disabled(&format!("{} {} / {} · {} / 65536 {}", say("Prefilled messages", "Подставлено реплик"), info.included, info.point.messages, p.editor.draft.text.len(), say("B", "Б"))));
        }
        let text = &p.editor.draft.text;
        let allowed = p.editor.preedit.text.is_empty() && text.len() <= recovery::CONTEXT_LIMIT && !text.trim_start().starts_with('/') && !text.contains(['\0', '\u{1e}', '\u{1f}']) && (info.point.native || !text.trim().is_empty());
        let label = if r.rewind {
            say("Open earlier conversation with draft", "Открыть прежнюю переписку с черновиком")
        } else {
            match self.branch_side() {
                Some(Side::Right) => say("Create fork to the right", "Создать ветку справа"),
                Some(_) => say("Create fork below", "Создать ветку снизу"),
                None => say("Create fork in a new tab", "Создать ветку в новой вкладке"),
            }
        };
        rows.push(Item::new(label, if allowed && (!r.rewind || !text.trim().is_empty()) { Action::CreateBranch(p.field, p.editor.draft.revision) } else { Action::Disabled }));
        rows.push(cancel);
        rows
    }

    pub(super) fn create_branch(&mut self, field: u64, revision: u64) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field && p.editor.draft.revision == revision) else { return };
        let Panel::Turn(r) = &p.kind else { return };
        if !self.turn_rows(r, p).iter().any(|i| i.action == Action::CreateBranch(field, revision)) {
            self.error(self.lang().t(L::ContextChanged));
            return;
        }
        let Some(info) = &r.preview else { return };
        let Some(c) = self.chats.get_mut(&r.id) else { return };
        c.fork_revision = Some(c.editor.draft.revision);
        self.effects.push(Effect::ForkSession(Box::new(ForkRequest {
            branch: Some(info.point.clone()),
            parent: r.id,
            connection: r.connection,
            source: r.source.clone(),
            revision: c.editor.draft.revision,
            settings: r.settings.clone(),
            name: String::new(),
            prompt: p.editor.draft.text.clone(),
            background: false,
        })));
        self.popup = None;
    }
}

impl App {
    pub(in crate::app) fn run_fork_command(&mut self, session: SessionId, name: &str, args: &str) {
        let l = self.lang();
        let args = args.trim();
        let Some(c) = self.chats.get(&session) else { return };
        let claude = c.meta.provider == ProviderKind::Claude;
        let say = |en, ru| if l.0 { ru } else { en };
        let reason = if self.closing || self.current() != Some(session) || c.scope != Scope::Foreground || !self.settings.enabled(c.meta.provider) || !claude && name != "fork" {
            Some(l.t(L::SlashDenied))
        } else if let Some(reason) = utility::input_error(c, args).filter(|_| name != "stop") {
            Some(l.t(reason))
        } else if name != "stop" && self.requests.values().any(|r| matches!(r, Request::Clipboard(Recipient::Composer(s)) | Request::Files(s) if *s == session)) {
            Some(say("Finish selecting files or pasting before running this command.", "Перед запуском команды завершите выбор файлов или вставку текста."))
        } else if c.fork_revision.is_some() {
            Some(say("Wait for the current fork to finish.", "Дождитесь создания предыдущей ветки чата."))
        } else if (!claude || matches!(name, "stop" | "restart")) && !args.is_empty() {
            Some(l.t(L::SlashNoArgs))
        } else if args.len() > syntra_core::records::MAX_QUEUE_TEXT {
            Some(say("Shorten the prompt for the new chat to 1 MiB.", "Сократите запрос для нового чата до 1 МиБ."))
        } else if name == "branch" && (args.chars().count() > 160 || args.contains(char::is_control)) {
            Some(say("Use up to 160 characters for the branch name, without control characters.", "Используйте для имени ветки до 160 символов без управляющих знаков."))
        } else if name != "branch" && args.starts_with('/') {
            Some(say("Start the new chat with a message, without a leading slash.", "Начните новый чат с сообщения без символа / в начале."))
        } else {
            None
        };
        if let Some(reason) = reason {
            self.error(reason);
            return;
        }
        if name == "stop" {
            if let Some((connection, message)) = c.delivery_wait() {
                self.effects.push(Effect::StopDeliveryWait { session, connection, message });
                self.clear_fork_command(session);
                return;
            }
            let Some((connection, turn)) = c.live().filter(|_| c.status.link == Link::Ready && c.interrupt.is_none() && c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) && c.status.turn.as_ref().is_some_and(|t| !t.interrupting)) else {
                let reason = if c.status.turn.is_none() {
                    say("No active response to stop in this chat.", "В этом чате нет активного ответа для остановки.")
                } else if c.interrupt.is_some() || c.status.turn.as_ref().is_some_and(|t| t.interrupting) {
                    say("Stop already requested. Wait for confirmation.", "Остановка уже запрошена. Дождитесь подтверждения.")
                } else {
                    say("Stopping the response is unavailable. Check the Claude connection.", "Остановка ответа недоступна. Проверьте подключение к Claude.")
                };
                self.error(reason);
                return;
            };
            self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::Interrupt { turn } }));
            self.clear_fork_command(session);
            return;
        }
        let Some(source) = c.meta.external_id.clone().filter(|_| c.persisted && c.started && c.meta.history.issue.is_none() && !c.meta.archived) else {
            self.error(if l.0 { "Сначала отправьте сообщение в доступном чате." } else { "Send a message in an available chat first." });
            return;
        };
        let connection = c.status.connection;
        let reason = if c.save_failed {
            Some(say("Chat settings could not be saved. Check them before retrying.", "Настройки чата не сохранены. Проверьте их перед повторной попыткой."))
        } else if c.saving_settings != 0 {
            Some(say("Wait for the chat settings to be saved.", "Дождитесь сохранения настроек чата."))
        } else if !c.status.approvals.is_empty() {
            Some(say("Resolve pending requests in the source chat first.", "Сначала ответьте на запросы разрешений в исходном чате."))
        } else if c.pending.is_some() || c.status.turn.is_some() {
            Some(l.t(L::SlashBusy))
        } else if c.outbox.state.busy || !c.outbox.state.items.is_empty() || c.outbox.adding.is_some() || c.outbox.taking.is_some() {
            Some(say("Wait for the source chat queue to empty.", "Дождитесь обработки очереди исходного чата."))
        } else if connection.is_some() && (c.status.link != Link::Ready || !c.status.ready.as_ref().is_some_and(|r| r.external_id == source)) {
            Some(say("Reconnect the source chat before running this command.", "Перед запуском команды переподключите исходный чат."))
        } else if connection.is_some() && name != "restart" && !c.status.ready.as_ref().is_some_and(|r| r.capabilities.fork) {
            Some(say("This connection does not support forking. Open a new chat instead.", "Текущее подключение не поддерживает ветки. Откройте новый чат."))
        } else if name == "restart" && c.workers.active() != Default::default() {
            Some(say("Finish active tasks and subagents before restarting Claude.", "Перед перезапуском Claude завершите активные задачи и работу подагентов."))
        } else {
            None
        };
        if let Some(reason) = reason {
            self.error(reason);
            return;
        }
        if let Some(reason) = self.folder_status(session) {
            self.error(l.t(reason));
            return;
        }
        if !self.model_available(session) {
            return;
        }
        let Some(c) = self.chats.get_mut(&session) else { return };
        if name == "restart" {
            if let Some(connection) = connection {
                self.effects.push(Effect::RestartClaude { session, connection });
            } else {
                if !c.opened {
                    self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(source) });
                    c.opened = true;
                }
                self.effects.push(Effect::Reconnect { session });
            }
            self.clear_fork_command(session);
            return;
        }
        let revision = c.editor.draft.revision;
        c.fork_revision = Some(revision);
        self.suggestions = None;
        self.effects.push(Effect::ForkSession(Box::new(ForkRequest {
            branch: None,
            parent: session,
            source,
            connection,
            revision,
            settings: c.meta.settings.clone(),
            name: if name == "branch" { args.into() } else { String::new() },
            prompt: if name == "branch" { String::new() } else { args.into() },
            background: matches!(name, "background" | "bg"),
        })));
    }

    fn clear_fork_command(&mut self, session: SessionId) {
        if let Some(c) = self.chats.get_mut(&session) {
            c.editor.select_all();
            c.editor.insert("", false);
            self.suggestions = None;
        }
    }

    pub(super) fn forked(&mut self, parent: SessionId, revision: u64, created: Option<Box<StoredSession>>, background: bool, prompt: Option<Box<Submission>>) {
        let mut unchanged = false;
        if let Some(c) = self.chats.get_mut(&parent).filter(|c| c.fork_revision == Some(revision)) {
            c.fork_revision = None;
            unchanged = c.editor.draft.revision == revision;
        }
        let Some(session) = created else { return };
        let id = session.meta.id;
        let branch = session.meta.history.branch.is_some();
        let mut chat = Chat::stored(*session);
        chat.opened = true;
        chat.started = true;
        chat.pending = prompt.map(|s| *s);
        self.chats.insert(id, chat);
        self.sidebar_dirty = true;
        if unchanged && !branch {
            self.clear_fork_command(parent);
        }
        if self.current() != Some(parent) || !unchanged {
            return;
        }
        let pane = self.layout.focused();
        let old = self.active();
        let index = self.layout.pane(pane).map_or(0, |p| p.tabs.len());
        let side = self.branch_side();
        let beside = branch && side.is_some_and(|side| self.layout.split_with_new(pane, side).is_ok());
        let tab = if beside { self.active() } else { self.layout.open_tab(pane, index).ok() };
        if let Some(tab) = tab {
            let _ = self.layout.set_session(tab, Some(id));
            if background {
                let _ = self.layout.reveal(parent);
            }
            self.changed_layout(old);
        }
    }
}
