use super::*;
mod slash;
mod external;
mod native;
mod codex;
mod targets;
pub(super) use codex::CodexResult;
pub(super) use native::Report;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Listing {
    Help,
    Skills,
    Native(native::Report),
    Codex(u64),
    Path,
    Status,
}

impl App {
    pub(super) fn command_entries(&self, id: SessionId, kind: Listing) -> Vec<Item> {
        let Some(c) = self.chats.get(&id) else { return vec![] };
        let l = self.lang();
        if let Listing::Native(report) = kind {
            return native::entries(self, c, l, report);
        }
        if let Listing::Codex(key) = kind {
            return codex::entries(self, c, key);
        }
        let mut rows = vec![];
        if matches!(kind, Listing::Path | Listing::Status) {
            rows.push(Item::new(l.target(&c.meta.root.target), Action::Disabled).value(c.meta.provider.label()));
            if !c.meta.root.path.is_empty() {
                let path = c.meta.root.path.to_string();
                rows.push(Item::new(&path, Action::CopyCommand(path.clone())).value(l.t(L::CopyPath)).decor(Decor::Command));
            }
            if kind == Listing::Status {
                rows.push(native::context_row(c.context_usage(models::catalogue(&self.setup, &c.meta)), l));
                let settings = &c.meta.settings;
                let model = settings.model.as_deref().unwrap_or(c.meta.provider.label());
                rows.push(Item::new(model, Action::Open(Panel::Select(id, Selector::Effort))).value(settings.effort.as_deref().unwrap_or(l.t(L::Effort))));
                if self.bar_providers().any(|p| p == c.meta.provider) {
                    rows.push(Item::new(l.t(L::Quota), Action::Open(Panel::Quota)));
                }
                rows.push(Item::new(l.t(L::Setup), Action::Open(Panel::Setup(id))));
            }
        } else {
            for cmd in slash::choices(c, self.layout.focused(), l, "") {
                let skill = cmd.name().starts_with('$');
                if kind == Listing::Skills && !skill {
                    continue;
                }
                let name = cmd.trigger();
                let enabled = matches!(cmd, slash::Command::Local(..)) || skill || cmd.name() == "compact" || c.meta.provider != ProviderKind::Codex;
                let action = if enabled { Action::Prefill(id, name.clone()) } else { Action::Disabled };
                let detail = if enabled {
                    cmd.detail(l, c.meta.provider)
                } else if l.0 {
                    "Недоступно"
                } else {
                    "Unavailable"
                };
                rows.push(match cmd.help(c) {
                    Some(help) => Item::new(format!("{name} {}", help.hint).trim_end(), action).value(&help.description).tip(&help.description),
                    None => Item::new(name, action).value(detail),
                });
            }
            if rows.is_empty() {
                rows.push(Item::new(if l.0 { "Провайдер не сообщил о доступных навыках" } else { "No skills reported by provider" }, Action::Disabled));
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests;

pub(super) struct Suggestions {
    pub session: SessionId,
    root: TargetPath,
    start: usize,
    end: usize,
    revision: u64,
    request: u64,
    query: String,
    pending: bool,
    rows: Vec<String>,
    selected: usize,
    scroll: Scroller,
    shown: Option<usize>,
    status: Option<L>,
    bounds: Rect,
    commands: Vec<slash::Command>,
    review: Option<targets::Review>,
    navigated: bool,
}

impl Suggestions {
    fn new(session: SessionId, chat: &Chat, start: usize) -> Self {
        Self {
            session,
            root: chat.meta.root.clone(),
            start,
            end: chat.editor.draft.cursor,
            revision: chat.editor.draft.revision,
            request: token(),
            query: String::new(),
            pending: false,
            rows: Vec::new(),
            selected: 0,
            scroll: Scroller::default(),
            shown: None,
            status: None,
            bounds: Rect::default(),
            commands: Vec::new(),
            review: None,
            navigated: false,
        }
    }
    fn request(&mut self, query: &str, refresh: bool) -> Effect {
        self.query = query.into();
        self.request = token();
        self.pending = true;
        self.status = Some(L::MentionBusy);
        Effect::FileSuggestions { request: self.request, root: self.root.clone(), query: self.query.clone(), refresh }
    }
    fn valid(&self, chat: &Chat) -> bool {
        let draft = &chat.editor.draft;
        chat.meta.root == self.root && draft.revision == self.revision && draft.cursor == self.end && chat.editor.selection().is_empty()
    }
    fn highlighted(&self) -> bool {
        self.review.is_none() || self.navigated || self.query.is_empty()
    }
    fn step(&mut self, by: isize) {
        if !self.highlighted() {
            self.navigated = true;
            return;
        }
        self.navigated = true;
        self.selected = self.selected.saturating_add_signed(by).min(self.rows.len().saturating_sub(1));
    }
}

impl App {
    pub(super) fn typed_stop(&self, id: SessionId) -> bool {
        let command = self.chats.get(&id).and_then(|c| slash::parse(&c.editor.draft.text));
        command.is_some_and(|(word, args)| word.eq_ignore_ascii_case("stop") && args.trim().is_empty())
    }
    pub(super) fn dispatch_slash(&mut self, id: SessionId, cx: &mut dyn WindowCx) -> bool {
        let Some(chat) = self.chats.get(&id).filter(|c| c.scope == Scope::Foreground) else { return true };
        let draft = &chat.editor.draft.text;
        if !draft.starts_with('/') && (draft.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("/compact")) || chat.meta.provider != ProviderKind::Codex && claude_slash_name(draft.trim_start()).is_some()) {
            self.error(if self.lang().0 {
                "Уберите пробел перед командой. Для обычного текста добавьте обратную косую черту перед /."
            } else {
                "Remove leading whitespace to run a command. For literal text, prefix / with a backslash."
            });
            return true;
        }
        let Some((word, args)) = slash::parse(&chat.editor.draft.text) else { return false };
        if word.starts_with('/') {
            if let Some(c) = self.chats.get_mut(&id) {
                c.editor.select(1, false);
                c.editor.complete(0, if c.meta.provider != ProviderKind::Codex { "\\" } else { "" });
            }
            return false;
        }
        let l = self.lang();
        let lower = word.to_lowercase();
        let command = slash::choices(chat, self.layout.focused(), l, &lower).into_iter().find(|c| c.name().eq_ignore_ascii_case(word) || (c.name() == "prompts:<name>" && word.starts_with("prompts:")));
        if !self.settings.enabled(chat.meta.provider) {
            self.manage_providers();
            return true;
        }
        if chat.meta.provider == ProviderKind::Codex && lower == "setup-default-sandbox" && (!cfg!(windows) || !chat.meta.root.target.is_local()) {
            self.error(if l.0 { "Проверка песочницы доступна только для локального Codex в Windows." } else { "The sandbox check requires local Codex on Windows." });
            return true;
        }
        if chat.meta.provider == ProviderKind::Claude {
            let native = matches!(&command, Some(slash::Command::Provider(_, name)) if name == word);
            if !matches!(command, Some(slash::Command::Local(..))) && (!native || lower == "autocompact") {
                self.claude_command(id, command.is_some() || lower == "compact", native, cx);
                return true;
            }
            if native && lower == "compact" && chat.status.turn.is_some() {
                if let Some(connection) = chat.status.connection {
                    self.confirm_slash(id, connection, "compact", cx);
                }
                return true;
            }
        }
        if lower == "compact" {
            if (chat.meta.provider.is_opencode() || matches!(chat.meta.provider, ProviderKind::Codex | ProviderKind::ZCode | ProviderKind::Qwen)) && !args.trim().is_empty() {
                let provider = chat.meta.provider.label();
                self.error(if l.0 { format!("В {provider} команда /compact не принимает аргументы.") } else { format!("{provider} does not accept arguments for /compact.") });
                return true;
            }
            if chat.status.connection.is_none() || chat.status.link != Link::Ready {
                self.error(if l.0 { "Для сжатия подключитесь к сессии чата." } else { "Connect to the chat session before compacting." });
                return true;
            }
            if command.is_none() {
                self.error(if l.0 { "Текущее подключение не поддерживает сжатие контекста." } else { "The current connection does not support context compaction." });
                return true;
            }
            if chat.live().is_some()
                || chat.status.compacting
                || !chat.status.approvals.is_empty()
                || chat.pending.is_some()
                || chat.meta.archived
                || chat.outbox.state.busy
                || !chat.outbox.state.items.is_empty()
                || chat.outbox.adding.is_some()
                || chat.outbox.taking.is_some()
                || chat.attaching != 0
                || !chat.editor.draft.attachments.is_empty()
            {
                self.error(if l.0 { "Для сжатия нужен свободный чат без очереди и вложений." } else { "Compaction requires an idle chat with no queued messages or attachments." });
                return true;
            }
        }
        if let Some(slash::Command::Provider(connection, name)) = &command {
            if (chat.meta.provider == ProviderKind::Antigravity && name == "usage" || chat.meta.provider == ProviderKind::Qwen) && !args.trim().is_empty() {
                self.error(l.t(L::SlashNoArgs));
                return true;
            }
            if !chat.meta.provider.runs_commands_as_turns() && name == "compact" && args.trim().is_empty() {
                let connection = *connection;
                let command = if chat.meta.provider.is_opencode() {
                    let Some(model) = chat.meta.settings.model.clone().filter(|_| !chat.meta.settings.awaiting_catalog) else {
                        self.error(if l.0 { "Для сжатия выберите модель OpenCode." } else { "Select an OpenCode model before compacting." });
                        return true;
                    };
                    AgentCommand::OpenCodeCompact { model }
                } else {
                    AgentCommand::Compact
                };
                self.route(Effect::Agent(CommandEnvelope { session: id, connection, command }));
                if let Some(c) = self.chats.get_mut(&id) {
                    c.editor.select_all();
                    c.editor.insert("", false);
                }
                return true;
            }
            if name == word && (chat.meta.provider.uses_cli_policy() || chat.meta.provider == ProviderKind::Claude && (name != "compact" || !args.trim().is_empty())) {
                self.confirm_slash(id, *connection, name, cx);
                return true;
            }
        }
        let Some(slash::Command::Local(registered, _, action)) = command else {
            self.error(l.t(L::SlashDenied));
            return true;
        };
        if chat.meta.provider == ProviderKind::Qwen && matches!(registered, "rewind" | "branch") {
            if !args.trim().is_empty() {
                self.error(l.t(L::SlashNoArgs));
                return true;
            }
            let rewind = registered == "rewind";
            let Some(review) = chat.blocks.checked_sub(1).and_then(|n| self.review_turn(id, BlockId(n))).filter(|r| !rewind || self.can_rewind(r)) else {
                self.error(l.t(L::ContextChanged));
                return true;
            };
            if let Some(c) = self.chats.get_mut(&id) {
                c.editor.select_all();
                c.editor.insert("", false);
            }
            self.suggestions = None;
            let review = review.latest();
            self.show(Panel::Turn(Arc::new(if rewind { review.before() } else { review })), Rect::default());
            return true;
        }
        if chat.meta.provider == ProviderKind::Codex && registered == "feedback" && args.trim_start().starts_with("--send") {
            let args = args.to_owned();
            self.open_codex(id, registered, &args);
            return true;
        }
        if super::utility::label(chat.meta.provider, registered).is_some() {
            let (word, args) = (word.to_owned(), args.to_owned());
            self.dispatch_extra(id, registered, &word, &args, cx);
            return true;
        }
        if let Action::Side(_, _) = action {
            let question = args.to_owned();
            if self.open_side(id, &question) {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.editor.select_all();
                    c.editor.insert("", false);
                }
            }
            return true;
        }
        if lower == "login" && chat.meta.provider.device_login() {
            if !args.trim().is_empty() {
                self.error(l.t(L::SlashNoArgs));
                return true;
            }
            self.suggestions = None;
            self.run(action, Rect::default(), cx);
            return true;
        }
        let args = args.to_owned();
        if chat.meta.provider == ProviderKind::Codex && codex::lookup(&lower).is_some() {
            self.open_codex(id, &lower, &args);
            return true;
        }
        if matches!(lower.as_str(), "export" | "raw") {
            self.export_chat(id, &lower, &args, cx);
            return true;
        }
        if lower == "cd" && !args.trim().is_empty() {
            self.change_directory(id, &args, cx);
            return true;
        }
        if lower == "copy" {
            let nth = if args.trim().is_empty() { 1 } else { args.trim().parse::<usize>().unwrap_or_default() };
            let Some(index) = nth.checked_sub(1) else {
                self.error(if l.0 {
                    "Нужен номер ответа от 1. Введите /copy для последнего ответа или /copy 2 для предыдущего."
                } else {
                    "Reply numbers start at 1. Use /copy for the latest reply or /copy 2 for the previous one."
                });
                return true;
            };
            let Some(text) = chat.current().and_then(|s| {
                (s.document.len().saturating_sub(256)..s.document.len())
                    .rev()
                    .filter_map(|i| match &s.document.block(BlockId(i as u32))?.body {
                        Body::Assistant { text, complete: true, .. } => Some(text),
                        _ => None,
                    })
                    .nth(index)
            }) else {
                self.error(if l.0 {
                    "Среди последних 256 блоков нет законченного ответа с таким номером. Проверьте номер в /copy."
                } else {
                    "No matching completed reply in the last 256 blocks. Check the reply number in /copy."
                });
                return true;
            };
            if !cx.set_clipboard_text(text) {
                self.error(l.t(L::Clipboard));
                return true;
            }
            cx.announce(l.t(L::Copied), false);
        } else if !args.trim().is_empty() && lower != "rename" && !(lower == "context" && args.trim() == "all") {
            self.error(if lower == "context" {
                if l.0 {
                    "Используйте /context или /context all."
                } else {
                    "Use /context or /context all."
                }
            } else {
                l.t(L::SlashNoArgs)
            });
            return true;
        }
        if let Some(c) = self.chats.get_mut(&id) {
            c.editor.select_all();
            c.editor.insert("", false);
        }
        self.run(action, Rect::default(), cx);
        if lower == "rename" && !args.trim().is_empty() {
            if let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Rename(id)) {
                p.editor.select_all();
                p.editor.insert(&args, false);
            }
        }
        true
    }

    pub(super) fn validate_suggestions(&mut self) {
        if let Some(s) = &self.suggestions {
            if self.holder() != Some(Holder::Field(Field::Composer(s.session))) || !self.chats.get(&s.session).is_some_and(|c| s.valid(c)) {
                self.suggestions = None;
            }
        }
    }

    pub(super) fn suggest(&mut self, session: SessionId, inserted: usize) {
        if self.field() != Some(Field::Composer(session)) {
            return;
        }
        let Some(chat) = self.chats.get_mut(&session) else { return };
        let draft = &chat.editor.draft;
        if inserted >= draft.cursor || !draft.text.starts_with(['/', '$']) {
            chat.commands_closed = false;
        }
        let Some(chat) = self.chats.get(&session) else { return };
        let draft = &chat.editor.draft;
        let end = draft.cursor;
        let root = &chat.meta.root;
        let mut previous = self.suggestions.take().filter(|s| s.session == session && &s.root == root);
        if !self.settings.enabled(chat.meta.provider) || !chat.editor.selection().is_empty() {
            return;
        }
        if self.suggest_review(session, inserted, &mut previous) {
            return;
        }
        previous = previous.filter(|p| p.review.is_none());
        let Some(chat) = self.chats.get(&session) else { return };
        let draft = &chat.editor.draft;
        let root = &chat.meta.root;
        let prefix = &draft.text[..end];
        let skill = prefix.starts_with('$') && chat.meta.provider == ProviderKind::Codex;
        if end == draft.text.len() && end <= 97 && (skill || prefix.starts_with('/')) && !prefix.contains(char::is_whitespace) {
            if chat.commands_closed {
                return;
            }
            let mut menu = Suggestions::new(session, chat, 0);
            menu.query = prefix[usize::from(!skill)..].to_lowercase();
            let l = self.lang();
            menu.commands = slash::choices(chat, self.layout.focused(), l, &menu.query);
            menu.commands.retain(|c| c.name().starts_with('$') == skill);
            menu.rows = menu
                .commands
                .iter()
                .map(|command| {
                    if let Some(help) = command.help(chat) {
                        let parts = [help.hint.trim(), "·", help.description.trim()];
                        let parts = if help.description.trim().is_empty() { &parts[..1] } else { &parts[..] };
                        return std::iter::once(command.trigger().as_str()).chain(parts.iter().copied().filter(|part| !part.is_empty())).collect::<Vec<_>>().join(" ");
                    }
                    format!(
                        "{} · {}{}",
                        command.trigger(),
                        command.detail(l, chat.meta.provider),
                        match command {
                            slash::Command::Claude(..) => " · Claude",
                            slash::Command::Local(name, ..) if chat.meta.provider == ProviderKind::Codex && codex::lookup(name).is_some() => " · Codex",
                            slash::Command::Local(..) => " · Syntra",
                            slash::Command::Provider(_, name) if !chat.meta.provider.uses_acp() && name == "compact" =>
                                if l.0 {
                                    " · Сжать контекст"
                                } else {
                                    " · Compact context"
                                },
                            _ if skill =>
                                if l.0 {
                                    " · Навык"
                                } else {
                                    " · Skill"
                                },
                            _ if chat.meta.provider == ProviderKind::Claude =>
                                if l.0 {
                                    " · SDK · с подтверждением"
                                } else {
                                    " · SDK · confirm first"
                                },
                            _ if chat.meta.provider.is_opencode() =>
                                if l.0 {
                                    " · HTTP · с подтверждением"
                                } else {
                                    " · HTTP · confirm first"
                                },
                            _ if chat.meta.provider.runs_commands_as_turns() && !chat.meta.provider.uses_acp() =>
                                if l.0 {
                                    " · с подтверждением"
                                } else {
                                    " · confirm first"
                                },
                            _ if chat.meta.provider.uses_acp() =>
                                if l.0 {
                                    " · ACP · с подтверждением"
                                } else {
                                    " · ACP · confirm first"
                                },
                            _ if l.0 => " · недоступно",
                            _ => " · unavailable",
                        }
                    )
                })
                .collect();
            if !menu.rows.is_empty() {
                self.suggestions = Some(menu)
            }
            return;
        }
        previous = previous.filter(|p| p.commands.is_empty());
        let from = prefix.ceil_char_boundary(end.saturating_sub(inserted.min(513)));
        let marker = prefix[from..].rfind('@').map(|i| i + from).filter(|&i| i == 0 || prefix[..i].ends_with(char::is_whitespace));
        if marker.is_some() {
            previous = None;
        }
        let Some(start) = marker.or_else(|| previous.as_ref().map(|s| s.start)) else { return };
        let Some(query) = prefix.get(start..).and_then(|text| text.strip_prefix('@')) else { return };
        if query.len() > 512 || query.contains(['\n', '\r', '\t']) {
            return;
        }
        let refresh = previous.is_none();
        let mut popup = previous.unwrap_or_else(|| Suggestions::new(session, chat, start));
        popup.revision = draft.revision;
        popup.end = end;
        popup.rows.clear();
        popup.scroll = Scroller::default();
        popup.shown = None;
        popup.selected = 0;
        if root.path.is_empty() {
            popup.status = Some(L::Choose);
        } else if !popup.pending && popup.status != Some(L::MentionFailed) {
            self.effects.push(popup.request(query, refresh));
        }
        self.suggestions = Some(popup);
    }

    pub(super) fn file_results(&mut self, request: u64, paths: Option<Vec<String>>, truncated: bool) {
        self.validate_suggestions();
        let Some(p) = self.suggestions.as_mut().filter(|s| s.pending && s.request == request) else { return };
        p.pending = false;
        let Some(paths) = paths else {
            p.status = Some(L::MentionFailed);
            return;
        };
        let latest = &self.chats[&p.session].editor.draft.text[p.start + 1..p.end];
        if p.query != latest {
            self.effects.push(p.request(latest, false));
            return;
        }
        p.status = if truncated {
            Some(L::MentionPartial)
        } else if paths.is_empty() {
            Some(L::Empty)
        } else {
            None
        };
        p.rows = paths;
    }

    pub(super) fn suggestion_key(&mut self, key: Key, mods: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        self.validate_suggestions();
        let Some(p) = &mut self.suggestions else { return false };
        if mods != Mods::NONE || !self.chats[&p.session].editor.preedit.text.is_empty() {
            return false;
        }
        match key {
            Key::Escape => {
                if !p.commands.is_empty() {
                    if let Some(chat) = self.chats.get_mut(&p.session) {
                        chat.commands_closed = true;
                    }
                }
                self.suggestions = None;
            }
            Key::Down | Key::Up => {
                p.step(if key == Key::Down { 1 } else { -1 });
                if let Some(text) = p.rows.get(p.selected) {
                    cx.announce(text, false)
                }
            }
            Key::Tab | Key::Enter => {
                if key == Key::Tab && !p.commands.is_empty() {
                    let Some(cmd) = p.commands.get(p.selected) else { return true };
                    if !repeat {
                        if let Some(c) = self.chats.get_mut(&p.session) {
                            if cmd.name() == "prompts:<name>" {
                                c.editor.complete(0, "/prompts:")
                            } else {
                                c.editor.complete(0, &format!("{} ", cmd.trigger()))
                            }
                        }
                    }
                    let (session, review) = (p.session, cmd.name() == "review");
                    self.suggestions = None;
                    if review {
                        self.suggest_review(session, usize::MAX, &mut None);
                    }
                    return true;
                }
                if p.review.is_some() {
                    if key == Key::Enter && !p.navigated {
                        self.suggestions = None;
                        return false;
                    }
                    if key == Key::Tab && (repeat || !p.highlighted()) {
                        p.navigated = true;
                        return true;
                    }
                    let (session, row) = (p.session, p.selected);
                    if key == Key::Tab {
                        if let Some(review) = self.suggestions.take().and_then(|p| p.review) {
                            self.complete_review(session, &review, row);
                        }
                        return true;
                    }
                }
                if key == Key::Enter && !p.pending && p.rows.is_empty() {
                    self.suggestions = None;
                    return false;
                }
                if key == Key::Enter && !p.navigated && p.commands.get(p.selected).is_some_and(|c| !c.name().eq_ignore_ascii_case(&p.query)) {
                    self.suggestions = None;
                    return false;
                }
                if !repeat && !p.rows.is_empty() {
                    let (id, row) = (p.request, p.selected);
                    self.complete(id, row, cx)
                } else if !p.pending {
                    self.suggestions = None;
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn suggestion_wheel(&mut self, x: f32, y: f32, wheel: Wheel) -> Option<bool> {
        self.suggestions.as_mut().filter(|s| s.bounds.contains(x, y)).map(|s| s.scroll.wheel(wheel))
    }

    pub(super) fn select_suggestion(&mut self, id: u64, row: usize) {
        if let Some(p) = self.suggestions.as_mut().filter(|p| p.request == id && row < p.rows.len()) {
            p.selected = row;
            p.navigated = true;
        }
    }
    pub(super) fn complete(&mut self, id: u64, row: usize, cx: &mut dyn WindowCx) {
        self.validate_suggestions();
        if self.suggestions.as_ref().is_none_or(|s| s.request != id || row >= s.rows.len()) {
            return;
        }
        let command = self.suggestions.as_ref().filter(|s| s.commands.get(row).is_some_and(|c| c.name() != "stop")).map(|s| s.session);
        if command.is_some_and(|id| self.refuse_paste_commit(PasteTarget::Chat(id))) {
            return;
        }
        let Some(p) = self.suggestions.take() else { return };
        let l = self.lang();
        let Some(chat) = self.chats.get_mut(&p.session) else { return };
        if let Some(command) = p.commands.get(row) {
            if !slash::choices(chat, self.layout.focused(), l, &p.query).contains(command) {
                self.error(l.t(L::SlashExpired));
                return;
            }
            if command.name() == "prompts:<name>" && p.query.starts_with("prompts:") && p.query.len() > 8 {
                self.dispatch_slash(p.session, cx);
            } else if command.name() == "prompts:<name>" {
                chat.editor.complete(0, "/prompts:");
            } else if command.name().starts_with('$') {
                chat.editor.complete(0, &format!("{} ", command.trigger()));
            } else {
                chat.editor.complete(0, &command.trigger());
                self.dispatch_slash(p.session, cx);
            }
            return;
        }
        if let Some(review) = &p.review {
            if self.complete_review(p.session, review, row) {
                self.dispatch_slash(p.session, cx);
            }
            return;
        }
        let path = &p.rows[row];
        let mut text = String::new();
        if chat.meta.provider == ProviderKind::Claude {
            text.push('@')
        }
        if path.contains(char::is_whitespace) || path.contains('"') {
            text.push('"');
            text.push_str(&path.replace('\\', "\\\\").replace('"', "\\\""));
            text.push('"');
        } else {
            text.push_str(path);
        }
        if !chat.editor.draft.text[p.end..].starts_with(char::is_whitespace) {
            text.push(' ')
        }
        chat.editor.complete(p.start, &text);
    }

    pub(super) fn draw_suggestions<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, session: SessionId, pane: Rect) {
        self.validate_suggestions();
        let Some(s) = self.suggestions.as_mut().filter(|s| s.session == session) else { return };
        let Some(input) = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == Action::Field(Field::Composer(session))).map(|h| h.area) else { return };
        let k = ui.scale;
        let l = Lang(ui.russian);
        let p = ui.palette;
        let row = (ui.line_height(Style::Control) + 8. * k).max(28. * k);
        let room = ((input.y - pane.y - 48. * k) / row).clamp(1., 11.) as usize;
        let footer = room > 1;
        let count = s.rows.len().min(room - usize::from(footer));
        let height = row * (count + usize::from(footer || count == 0)) as f32 + 8. * k;
        let rect = Rect::new(input.x, input.y - height - 5. * k, input.w, height);
        s.bounds = rect;
        ui.gfx.dl.shadow(rect, p.shadow, 10. * k, 10. * k);
        ui.gfx.dl.round_rect(rect, p.input, 10. * k);
        ui.gfx.dl.outline(rect, p.border, 10. * k, k);
        let (label, help) = if s.commands.is_empty() { (L::MentionFiles, L::MentionHelp) } else { (L::SlashCommands, L::SlashHelp) };
        let review = s.review.as_ref().map(|review| (review.status(l), review.failed()));
        let status = review.as_ref().map_or_else(|| l.t(s.status.unwrap_or(help)), |(status, _)| status.as_str());
        let failed = s.status == Some(L::MentionFailed) || review.as_ref().is_some_and(|(_, failed)| *failed);
        let title = if review.is_none() { l.t(label) } else { ui.say("Review target", "Что проверить") };
        self.surface.group(Role::List, title, rect, Region::Composer, s.request);
        self.surface.put(rect, Action::Disabled, Role::Status, status);
        let list = Rect::new(rect.x + 4. * k, rect.y + 4. * k, rect.w - 8. * k, row * count as f32);
        s.scroll.layout(row * s.rows.len() as f32, list.h);
        if s.shown != Some(s.selected) {
            s.scroll.reveal(row * s.selected as f32, row * (s.selected + 1) as f32);
        }
        s.scroll.advance(ui);
        let scrolled = s.scroll.offset();
        if count > 0 {
            let kept = s.scroll.within(s.selected, row);
            s.navigated |= kept != s.selected;
            s.selected = kept;
        }
        s.shown = Some(s.selected);
        let start = ui.gfx.dl.instances.len();
        let clip = self.surface.clip;
        self.surface.clip(Some(clip.map_or(list, |clip| overlap(clip, list))));
        for (i, path) in s.rows.iter().enumerate().skip((scrolled / row) as usize) {
            let r = Rect::new(list.x, list.y + row * i as f32 - scrolled, list.w, row);
            if r.y >= list.bottom() {
                break;
            }
            let selected = i == s.selected && s.highlighted();
            if selected || ui.hovered(r) {
                ui.gfx.dl.round_rect(r, if selected { p.selection } else { p.hover }, 6. * k)
            }
            let text = r.inset(9. * k, 0.);
            if let Some(command) = s.commands.get(i) {
                let column = (118. * k * ui.text_scale).min(text.w * 0.48);
                let (name, detail) = path.split_once(" · ").unwrap_or((command.name(), ""));
                ui.label(Rect::new(text.x, text.y, column - 6. * k, text.h), name, Style::Control, p.text);
                ui.label(Rect::new(text.x + column, text.y, text.w - column, text.h), detail, Style::Control, if selected { p.text } else { p.secondary });
            } else if let Some((dir, name)) = path.rsplit_once('/').filter(|_| s.review.is_none()) {
                let file_width = ui.measure(name, Style::Control).min(text.w);
                let folder_width = ui.measure(&path[..dir.len() + 1], Style::Control).min((text.w - file_width - 2. * k).max(0.));
                let dir_color = if selected { p.text } else { p.secondary };
                ui.label(Rect::new(text.x, text.y, folder_width, text.h), &path[..dir.len() + 1], Style::Control, dir_color);
                ui.label(Rect::new(text.x + folder_width, text.y, text.w - folder_width, text.h), name, Style::Control, p.text);
            } else {
                ui.label(text, path, Style::Control, p.text);
            }
            if let Some(n) = self.surface.put(r, Action::Complete(s.request, i), Role::ListItem, path) {
                n.selected = Some(selected);
                n.position = Some(syntra_gfx::a11y::SetPosition { index: i as u32, size: s.rows.len() as u32 });
            }
        }
        self.surface.clip(clip);
        ui.gfx.dl.confine(start, list);
        if footer || count == 0 {
            let r = Rect::new(rect.x + 12. * k, rect.bottom() - row - 4. * k, rect.w - 24. * k, row);
            let mut width = r.w;
            if count < s.rows.len() {
                let position = format!("{} / {}", s.selected + 1, s.rows.len());
                let w = ui.measure(&position, Style::Caption);
                width = (width - w - 8. * k).max(0.);
                ui.label(Rect::new(r.right() - w, r.y, w, r.h), &position, Style::Caption, p.secondary);
            }
            ui.label(Rect::new(r.x, r.y, width, r.h), status, Style::Caption, if failed { p.red } else { p.secondary });
        }
    }
}
