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
    app.quota.profile(&QuotaScope { provider: c.meta.provider, target: c.meta.root.target.clone() })
}

fn valid(app: &App, c: &Chat, key: u64, q: &CodexResult) -> bool {
    q.request == key && c.meta.provider == ProviderKind::Codex && app.settings.enabled(c.meta.provider) && c.scope == Scope::Foreground && c.status.connection == Some(q.connection) && c.status.link == Link::Ready && profile(app, c) == q.profile
}

pub(super) fn entries(app: &App, c: &Chat, key: u64) -> Vec<Item> {
    let l = app.lang();
    let say = |en, ru| if l.0 { ru } else { en };
    let Some(q) = c.command_result.as_ref().filter(|q| valid(app, c, key, q)) else { return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)] };
    let label = COMMANDS.iter().find(|r| r.2 == q.op).map_or("", |r| l.t(r.1));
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
                say("Starts a review in this chat. May use tools and quota.", "Запустит проверку в чате. Возможен расход лимита и вызов инструментов.")
            } else {
                say("Changes this chat’s goal. Codex may continue working and use quota.", "Изменит цель чата. Codex может продолжить работу и расходовать лимит.")
            };
            rows.push(Item::new(hint, Action::Disabled));
            rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
            rows.push(Item::new(say("Confirm command", "Подтвердить команду"), Action::RunCodex(c.meta.id, key)));
        }
        State::Waiting => rows.push(Item::new(say("Waiting for Codex…", "Ожидание Codex…"), Action::Disabled)),
        State::Done(None) => rows.push(Item::new(say("Request failed or unsupported. Check Codex before retrying.", "Ошибка или команда недоступна. Перед повтором проверьте Codex."), Action::Dismiss)),
        State::Done(Some(data)) => {
            if data.is_empty() {
                rows.push(Item::new(say("No entries", "Нет данных"), Action::Dismiss));
            }
            for line in data {
                rows.push(Item::new(line, Action::Disabled));
            }
        }
    }
    rows
}

impl App {
    pub(super) fn open_codex(&mut self, id: SessionId, name: &str, args: &str) {
        let Some(op) = lookup(name) else { return };
        let args = args.trim();
        if op == Op::Feedback && !args.strip_prefix("--send ").is_some_and(|s| !s.trim().is_empty()) {
            self.error(self.lang().t(L::SlashDenied));
            return;
        }
        let confirm = op == Op::Review || !args.is_empty();
        let Some(c) = self.chats.get(&id) else { return };
        let Some(connection) = c.status.connection.filter(|_| {
            c.status.link == Link::Ready
                && c.editor.draft.attachments.is_empty()
                && c.pending.is_none()
                && (!confirm || c.status.turn.is_none())
                && (args.is_empty() || matches!(op, Op::Review | Op::Goal | Op::Feedback) || op == Op::Daybreak && matches!(args, "on" | "off"))
                && args.len() <= 4096
        }) else {
            self.error(self.lang().t(L::SlashDenied));
            return;
        };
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

    pub(in crate::app) fn run_codex(&mut self, id: SessionId, request: u64) {
        let Some(c) = self.chats.get(&id) else { return };
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Commands(id, Listing::Codex(request)) && p.entries.iter().any(|e| e.action == Action::RunCodex(id, request))) || self.current() != Some(id) {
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
        let command = AgentCommand::Codex { request, op: q.op, args: args.trim().to_owned() };
        let connection = q.connection;
        if let Some(q) = self.chats.get_mut(&id).and_then(|c| c.command_result.as_mut()) {
            q.state = State::Waiting;
        }
        self.refresh_choices();
        self.route(Effect::Agent(CommandEnvelope { session: id, connection, command }));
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
