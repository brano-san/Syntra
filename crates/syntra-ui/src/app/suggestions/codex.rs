use super::*;
use syntra_core::command::CodexOperation as Op;

pub(super) const COMMANDS: &[(&str, L, Op)] = &[
    ("feedback", L::CodexFeedback, Op::Feedback),
    ("daybreak", L::CodexDaybreak, Op::Daybreak),
    ("goal", L::CodexGoal, Op::Goal),
    ("memories", L::CodexMemory, Op::Memories),
    ("hooks", L::CodexHooks, Op::Hooks),
    ("apps", L::CodexApps, Op::Apps),
    ("plugins", L::CodexPlugins, Op::Plugins),
    ("mcp", L::CodexMcp, Op::Mcp),
    ("experimental", L::CodexFeatures, Op::Experimental),
    ("rc", L::CodexRemote, Op::Remote),
    ("remote", L::CodexRemote, Op::Remote),
    ("setup-default-sandbox", L::CodexSandbox, Op::Sandbox),
    ("review", L::CodexReview, Op::Review),
];

pub(super) fn lookup(name: &str) -> Option<Op> {
    COMMANDS.iter().find(|r| r.0 == name).map(|r| r.2)
}

enum State {
    Confirm,
    Waiting,
    Done(Option<Vec<String>>),
}

pub(in crate::app) struct CodexResult {
    request: u64,
    op: Op,
    connection: ConnectionId,
    revision: u64,
    profile: QuotaProfile,
    state: State,
}

impl CodexResult {
    pub(in crate::app) fn waiting(&self, connection: Option<ConnectionId>) -> bool {
        matches!(self.state, State::Waiting) && Some(self.connection) == connection
    }
}

fn profile(app: &App, c: &Chat) -> QuotaProfile {
    app.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() })
}

fn valid(app: &App, c: &Chat, key: u64, q: &CodexResult) -> bool {
    q.request == key && c.meta.provider == ProviderKind::Codex && app.settings.enabled(c.meta.provider) && c.scope == Scope::Foreground && c.status.connection == Some(q.connection) && c.status.link == Link::Ready && profile(app, c) == q.profile
}

fn separate(c: &Chat) -> bool {
    c.status.ready.as_ref().is_some_and(|r| r.capabilities.separate_review && c.meta.external_id.as_ref() == Some(&r.external_id))
        && !c.meta.archived
        && !c.meta.settings.awaiting_catalog
        && c.meta.history.issue.is_none()
        && !c.save_failed
        && c.saving_settings == 0
        && c.status.approvals.is_empty()
        && slash::parse(&c.editor.draft.text).is_some_and(|(name, args)| name.eq_ignore_ascii_case("review") && syntra_core::command::review_target(args))
}

pub(super) fn entries(app: &App, c: &Chat, key: u64) -> Vec<Item> {
    let l = app.lang();
    let say = |en, ru| if l.0 { ru } else { en };
    let Some(q) = c.command_result.as_ref().filter(|q| valid(app, c, key, q)) else { return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)] };
    let label = if q.op == Op::Review && slash::parse(&c.editor.draft.text).is_some_and(|(_, args)| args.trim().is_empty()) {
        say("Review uncommitted changes", "Проверка незакоммиченных изменений")
    } else {
        COMMANDS.iter().find(|r| r.2 == q.op).map_or("", |r| l.t(r.1))
    };
    let mut rows = vec![Item::new(label, Action::Disabled).value(&l.target(&c.meta.root.target))];
    match &q.state {
        State::Confirm => {
            rows.push(Item::new(format!("{} · {}", l.target(&c.meta.root.target), l.permission(c.meta.settings.permissions)), Action::Disabled));
            rows.push(Item::new(c.meta.root.path.as_ref(), Action::Disabled));
            rows.push(Item::new(c.editor.draft.text.replace(['\n', '\r', '\t'], " "), Action::Disabled));
            let hint = if q.op == Op::Feedback {
                say("Send this text and technical metadata to OpenAI without logs or chat history.", "Передать этот текст и технические данные OpenAI без журналов и истории чата.")
            } else if q.op == Op::Daybreak {
                say("Saves the thread preference only. Access stays unchanged.", "Сохранится только выбор для чата. Права не изменятся.")
            } else if q.op == Op::Review {
                if separate(c) {
                    say("A separate review is read-only and shares this Git working tree. Both options may use tools and quota.", "В отдельном чате доступно только чтение в той же папке Git. Оба варианта могут расходовать лимит и вызывать инструменты.")
                } else {
                    say("Only available in this chat. May use tools and quota.", "Доступно только в этом чате. Возможен расход лимита и вызов инструментов.")
                }
            } else {
                say("Changes this chat’s goal. Codex may continue working and use quota.", "Изменит цель чата. Codex может продолжить работу и расходовать лимит.")
            };
            rows.push(Item::new(hint, Action::Disabled));
            rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
            let separate = q.op == Op::Review && separate(c);
            let title = if separate { say("Confirm command in this chat", "Подтвердить команду в этом чате") } else { say("Confirm command", "Подтвердить команду") };
            rows.push(Item::new(title, Action::RunCodex(c.meta.id, key)));
            if separate {
                rows.push(Item::new(say("Review separately · read only", "Проверить отдельно · только чтение"), Action::RunSeparateReview(c.meta.id, key)));
            }
        }
        State::Waiting => rows.push(Item::new(say("Waiting for Codex…", "Ожидание Codex…"), Action::Disabled)),
        State::Done(None) => {
            let reason = match q.op {
                Op::Feedback => say("Codex did not confirm delivery. Avoid sending duplicate feedback.", "Codex не подтвердил отправку отзыва. Не отправляйте его повторно без проверки."),
                Op::Review => say("Codex did not confirm the review. Check active reviews before retrying.", "Codex не подтвердил запуск проверки. Перед повтором проверьте активные задачи."),
                Op::Goal => say("Codex did not return a goal. Check the current goal with /goal.", "Codex не вернул цель. Проверьте текущую цель через /goal."),
                Op::Daybreak => say("Daybreak status unavailable. Check /daybreak before changing it again.", "Информация о Daybreak недоступна. Перед повторным изменением проверьте /daybreak."),
                _ => say("No result from Codex. Check the connection and command support.", "Нет результата от Codex. Проверьте подключение и поддержку команды."),
            };
            rows.push(Item::new(reason, Action::Dismiss).help(reason));
        }
        State::Done(Some(data)) => {
            if data.is_empty() {
                rows.push(Item::new(say("No entries", "Нет данных"), Action::Dismiss));
            }
            for line in data {
                rows.push(Item::new(syntra_core::phrase::pick(line, l.0).as_ref(), Action::Disabled));
            }
        }
    }
    rows
}

impl App {
    pub(super) fn open_codex(&mut self, id: SessionId, name: &str, args: &str) {
        let Some(op) = lookup(name) else { return };
        let args = args.trim();
        let l = self.lang();
        if op == Op::Feedback && !args.strip_prefix("--send ").is_some_and(|s| !s.trim().is_empty()) {
            self.error(if l.0 {
                "После --send нужен текст отзыва. Для локального отчёта используйте /feedback без --send."
            } else {
                "Feedback text is required after --send. Use /feedback without --send for a local report."
            });
            return;
        }
        let confirm = op == Op::Review || !args.is_empty();
        let Some(c) = self.chats.get(&id) else { return };
        if args.len() > 4096 {
            self.error(if l.0 { "Сократите аргументы команды Codex до 4 КиБ." } else { "Shorten the Codex command arguments to 4 KiB." });
            return;
        }
        if !args.is_empty() && !matches!(op, Op::Review | Op::Goal | Op::Feedback) && !(op == Op::Daybreak && matches!(args, "on" | "off")) {
            self.error(if op == Op::Daybreak {
                if l.0 {
                    "Для /daybreak укажите on или off."
                } else {
                    "Use on or off with /daybreak."
                }
            } else {
                l.t(L::SlashNoArgs)
            });
            return;
        }
        let Some(connection) = c.status.connection.filter(|_| c.status.link == Link::Ready) else {
            self.error(l.t(L::SlashConnect));
            return;
        };
        if !c.editor.draft.attachments.is_empty() {
            self.error(l.t(L::SlashAttachments));
            return;
        }
        if c.pending.is_some() || confirm && c.status.turn.is_some() {
            self.error(l.t(L::SlashBusy));
            return;
        }
        let request = token();
        let q = CodexResult { request, connection, op, profile: profile(self, c), revision: c.editor.draft.revision, state: if confirm { State::Confirm } else { State::Waiting } };
        if let Some(c) = self.chats.get_mut(&id) {
            c.command_result = Some(q);
        }
        self.show(Panel::Commands(id, Listing::Codex(request)), Rect::default());
        if !confirm {
            self.route(Effect::Agent(CommandEnvelope { session: id, connection, command: AgentCommand::Codex { request, op, args: String::new() } }));
        }
    }

    pub(in crate::app) fn run_codex(&mut self, id: SessionId, request: u64, new_thread: bool) {
        let Some(c) = self.chats.get(&id) else { return };
        let action = if new_thread { Action::RunSeparateReview(id, request) } else { Action::RunCodex(id, request) };
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Commands(id, Listing::Codex(request)) && p.entries.iter().any(|e| e.action == action)) || self.current() != Some(id) {
            return;
        }
        let Some(q) = c.command_result.as_ref().filter(|q| valid(self, c, request, q) && matches!(q.state, State::Confirm) && c.editor.draft.revision == q.revision && c.pending.is_none() && c.status.turn.is_none()) else {
            self.error(self.lang().t(L::SlashExpired));
            return;
        };
        let Some((name, args)) = slash::parse(&c.editor.draft.text) else { return };
        if lookup(&name.to_lowercase()) != Some(q.op) {
            return;
        }
        let connection = q.connection;
        let effect = if new_thread {
            let Some(source) = c.meta.external_id.clone().filter(|_| q.op == Op::Review && separate(c)) else {
                self.error(self.lang().t(L::SlashExpired));
                return;
            };
            Effect::ReviewSession { parent: id, connection, request, source, profile: q.profile, args: args.trim().to_owned() }
        } else {
            let command = AgentCommand::Codex { request, op: q.op, args: args.trim().to_owned() };
            Effect::Agent(CommandEnvelope { session: id, connection, command })
        };
        if let Some(q) = self.chats.get_mut(&id).and_then(|c| c.command_result.as_mut()) {
            q.state = State::Waiting;
        }
        self.refresh_choices();
        self.route(effect);
    }

    pub(in crate::app) fn review_created(&mut self, parent: SessionId, connection: ConnectionId, request: u64, meta: SessionMeta) {
        let id = meta.id;
        let mut chat = Chat::stored(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Draft::default(), view: Default::default() });
        chat.opened = true;
        chat.started = true;
        self.chats.insert(id, chat);
        self.sidebar_dirty = true;
        if self.current() != Some(parent) || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Commands(parent, Listing::Codex(request))) {
            return;
        }
        let Some(c) = self.chats.get(&parent) else { return };
        if !c.command_result.as_ref().is_some_and(|q| q.connection == connection && q.revision == c.editor.draft.revision && valid(self, c, request, q) && matches!(q.state, State::Waiting)) {
            return;
        }
        self.popup = None;
        self.suggestions = None;
        let old = self.active();
        self.reveal(id, None);
        self.changed_layout(old);
    }

    pub(in crate::app) fn review_parent(&self, child: &Chat) -> Option<&Chat> {
        let link = child.meta.history.review.as_ref()?;
        self.chats.get(&link.parent).filter(|parent| {
            parent.meta.provider == ProviderKind::Codex
                && child.meta.provider == ProviderKind::Codex
                && parent.meta.root == child.meta.root
                && parent.meta.workspace == child.meta.workspace
                && (parent.meta.external_id.as_ref() == Some(&link.thread) || parent.meta.history.previous.iter().any(|(key, _)| key == &link.thread))
        })
    }

    pub(in crate::app) fn review_links(&self, chat: &Chat) -> Vec<Item> {
        if chat.meta.provider != ProviderKind::Codex {
            return vec![];
        }
        let l = self.lang();
        let mut rows = vec![];
        if let Some(parent) = self.review_parent(chat) {
            rows.push(Item::new(if l.0 { "К исходному чату" } else { "Back to source chat" }, Action::Reveal(parent.meta.id, None)).value(&parent.title(l)));
        }
        let mut children: Vec<_> = self.chats.values().filter(|c| self.review_parent(c).is_some_and(|p| p.meta.id == chat.meta.id)).collect();
        children.sort_unstable_by_key(|c| std::cmp::Reverse((c.meta.created_ms, c.meta.id)));
        for child in children.into_iter().take(12) {
            let when = l.clock(child.meta.created_ms.saturating_add(self.utc_offset_ms), now_ms().saturating_add(self.utc_offset_ms));
            rows.push(Item::new(if l.0 { "Открыть проверку" } else { "Open code review" }, Action::Reveal(child.meta.id, None)).value(&when).tip(child.title(l)));
        }
        rows
    }

    pub(in crate::app) fn codex_result(&mut self, id: SessionId, conn: ConnectionId, key: u64, rows: Option<Vec<String>>) {
        let Some(c) = self.chats.get(&id) else { return };
        if !c.command_result.as_ref().is_some_and(|q| q.connection == conn && valid(self, c, key, q) && matches!(q.state, State::Waiting)) {
            return;
        }
        if let Some(c) = self.chats.get_mut(&id) {
            if let Some(q) = &mut c.command_result {
                if rows.is_some() && c.editor.draft.revision == q.revision {
                    c.editor.select_all();
                    c.editor.insert("", false);
                }
                q.state = State::Done(rows);
            }
        }
        if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Commands(id, Listing::Codex(key))) {
            self.refresh_choices();
        }
    }
}
