use super::*;
use syntra_core::phrase;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Op {
    Cancel,
    Auto,
    Review,
    Resume,
    Apply(AutoCompact),
    Help,
    Settings,
}

pub(super) struct Card {
    pub(in crate::app) generation: u64,
    revision: u64,
    model: Option<String>,
    external: Option<NativeId>,
    connection: Option<ConnectionId>,
    editor: Option<Editor>,
    message: &'static str,
    pub(in crate::app) action: Option<Op>,
    pub(super) queued: Option<Arc<claude_slash::Review>>,
    pub(super) paused: bool,
}

impl Card {
    fn new(c: &Chat, message: &'static str, action: Op) -> Box<Self> {
        Box::new(Self { generation: token(), revision: c.editor.draft.revision, model: c.meta.settings.model.clone(), external: c.meta.external_id.clone(), connection: c.status.connection, editor: None, message, action: Some(action), queued: None, paused: false })
    }

    pub(super) fn queue(c: &Chat, review: Arc<claude_slash::Review>) -> Box<Self> {
        let mut card = Self::new(c, phrase!("Queued after this turn", "В очереди после хода"), Op::Review);
        card.queued = Some(review);
        card
    }

    pub(super) fn height(&self, k: f32) -> f32 {
        if self.queued.is_some() && !self.paused {
            46. * k
        } else {
            82. * k
        }
    }
}

fn supports_override(version: &str) -> bool {
    syntra_core::maintenance::version(version.trim_start_matches('v')).is_some_and(|v| v >= [2, 1, 221])
}

const FORMAT: &str = phrase!("Use auto or at least 100k tokens, e.g. 400000, 400k or 0.4M.", "Введите auto или от 100 тыс. токенов, например 400000, 400k или 0.4M.");
const NO_SESSION: &str = phrase!("No Claude session to resume. Send your first message first.", "Нет сессии Claude для продолжения. Сначала отправьте первое сообщение.");
const CHECKING: &str = phrase!("Checking commands in this Claude session…", "Проверка команд в этой сессии Claude…");
const OVERRIDE: &str = phrase!("This chat only. Claude will check for conflicting settings on resume.", "Только этот чат. При возобновлении проверим настройки Claude.");

impl Chat {
    pub(super) fn claude_field(&self, generation: u64) -> Option<&Editor> {
        self.outbox.claude.as_ref().filter(|p| p.generation == generation && self.scope == Scope::Foreground)?.editor.as_ref()
    }

    pub(super) fn claude_field_mut(&mut self, generation: u64) -> Option<&mut Editor> {
        self.outbox.claude.as_mut().filter(|p| p.generation == generation && self.scope == Scope::Foreground)?.editor.as_mut()
    }

    fn resume_window(&self) -> Option<u32> {
        self.meta.settings.resume_window.as_ref().filter(|w| Some(&w.external) == self.meta.external_id.as_ref()).map(|w| w.tokens)
    }

    fn may_override(&self, value: AutoCompact) -> bool {
        if !self.persisted || self.meta.provider != ProviderKind::Claude || self.meta.archived || self.meta.history.issue.is_some() || self.meta.external_id.is_none() || self.saving_settings != 0 || !self.editor.draft.attachments.is_empty() {
            return false;
        }
        if value == AutoCompact::Auto && self.resume_window().is_some() {
            return true;
        }
        self.status.link == Link::Ready
            && self.status.ready.as_ref().is_some_and(|r| r.capabilities.resume && Some(&r.external_id) == self.meta.external_id.as_ref() && r.provider_version.as_deref().is_some_and(supports_override))
            && !self.commands.as_ref().is_some_and(|(connection, names)| Some(*connection) == self.status.connection && names.iter().any(|name| name == "autocompact"))
    }
}

impl App {
    pub(super) fn claude_command(&mut self, id: SessionId, known: bool, native: bool, cx: &mut dyn WindowCx) {
        self.suggestions = None;
        let l = self.lang();
        let Some(c) = self.chats.get_mut(&id) else { return };
        let (word, args) = c.editor.draft.text.split_once(char::is_whitespace).unwrap_or((&c.editor.draft.text, ""));
        let window = word == "/autocompact";
        let parsed = window.then(|| AutoCompact::parse(args)).flatten();
        if c.outbox.claude.as_ref().is_some_and(|p| p.queued.is_some()) {
            self.error(if l.0 { "Сначала отмените команду в очереди." } else { "Cancel the queued command first." });
            return;
        }
        let editor = window && parsed.is_none();
        let mut connect = false;
        let card = if editor {
            let mut card = Card::new(c, if args.trim().is_empty() { "" } else { FORMAT }, Op::Review);
            let text = args.trim();
            let text = if text.len() <= 32 { text.to_owned() } else { String::new() };
            card.editor = Some(Editor::from_draft(Draft { cursor: text.len(), text, ..Default::default() }));
            card
        } else if c.meta.archived || c.meta.history.issue.is_some() || c.status.link == Link::Ready && c.status.ready.is_none() {
            Card::new(c, phrase!("Restore access to the original Claude session first.", "Восстановите доступ к исходной сессии Claude."), Op::Settings)
        } else if !c.editor.draft.attachments.is_empty() || c.attaching > 0 {
            Card::new(c, phrase!("Remove attachments before running a command.", "Уберите вложения перед запуском команды."), Op::Review)
        } else if let Some(value) = parsed.filter(|value| c.may_override(*value)) {
            if value == AutoCompact::Auto && c.resume_window().is_none() {
                Card::new(c, phrase!("Provider default. No override in this chat.", "По умолчанию у провайдера. В чате нет переопределения."), Op::Settings)
            } else {
                Card::new(c, OVERRIDE, Op::Apply(value))
            }
        } else if native && window {
            c.outbox.claude = None;
            if let Some(connection) = c.status.connection {
                self.confirm_slash(id, connection, "autocompact", cx);
            }
            return;
        } else if word.strip_prefix('/').is_some_and(claude_terminal_only) || c.status.link == Link::Ready && c.status.terminal_commands.iter().any(|s| word.strip_prefix('/') == Some(s)) {
            Card::new(c, phrase!("Use this command in the interactive Claude terminal.", "Выполните команду в интерактивном терминале Claude."), Op::Help)
        } else if !known {
            Card::new(c, phrase!("Unknown command. Check spelling or choose from the list.", "Неизвестная команда. Проверьте ввод или выберите из списка."), Op::Help)
        } else if c.meta.external_id.is_none() {
            Card::new(c, NO_SESSION, Op::Settings)
        } else if c.status.link != Link::Ready {
            if c.outbox.claude.as_ref().is_some_and(|p| p.action == Some(Op::Resume) && p.revision == c.editor.draft.revision) {
                return;
            }
            connect = c.status.connection.is_none();
            Card::new(c, CHECKING, Op::Resume)
        } else if window {
            Card::new(c, phrase!("Need Claude Code 2.1.221+ and a resumable session.", "Нужны Claude Code 2.1.221+ и доступная для продолжения сессия."), Op::Settings)
        } else if c.commands.as_ref().is_none_or(|(conn, names)| Some(*conn) != c.status.connection || names.is_empty()) {
            Card::new(c, phrase!("Claude has not reported its commands yet.", "Claude ещё не передал список команд."), Op::Review)
        } else {
            Card::new(c, phrase!("Unavailable in this SDK session. Check Claude Code.", "Недоступно в этой сессии SDK. Проверьте Claude Code."), Op::Settings)
        };
        let generation = card.generation;
        c.outbox.claude = Some(card);
        if editor {
            self.focus_field(Field::AutoCompact(id, generation));
        }
        if connect && self.model_available(id) {
            self.run(Action::RefreshContext(id, None), Rect::default(), cx);
        }
    }

    pub(super) fn claude_action(&mut self, id: SessionId, generation: u64, op: Op, cx: &mut dyn WindowCx) {
        if self.current() != Some(id) || self.closing {
            return;
        }
        let l = self.lang();
        let Some(c) = self.chats.get_mut(&id) else { return };
        let Some(p) = c.outbox.claude.as_mut().filter(|p| p.generation == generation) else { return };
        if op == Op::Cancel {
            c.outbox.claude = None;
            self.focus_field(Field::Composer(id));
            return;
        }
        if p.revision != c.editor.draft.revision || !p.paused && (p.model != c.meta.settings.model || p.external != c.meta.external_id) || c.meta.provider != ProviderKind::Claude || c.scope != Scope::Foreground || !self.settings.enabled(ProviderKind::Claude) {
            self.error(l.t(L::SlashExpired));
            return;
        }
        if let Some(editor) = &p.editor {
            let value = match op {
                Op::Auto => AutoCompact::Auto,
                Op::Review => {
                    let Some(value) = AutoCompact::parse(&editor.draft.text) else {
                        p.message = FORMAT;
                        return;
                    };
                    value
                }
                _ => return,
            };
            c.editor.select_all();
            c.editor.insert(&format!("/autocompact {}", value.argument()), false);
        } else if p.action != Some(op) || p.queued.is_some() && !p.paused {
            return;
        }
        if let Op::Apply(value) = op {
            let same = p.connection == c.status.connection;
            let Some(external) = c.meta.external_id.clone().filter(|_| same && c.may_override(value)) else {
                self.error(l.t(L::SlashExpired));
                return;
            };
            let mut settings = c.meta.settings.clone();
            settings.resume_window = match value {
                AutoCompact::Tokens(tokens) => Some(Arc::new(ResumeWindow { external, tokens })),
                AutoCompact::Auto => None,
            };
            c.outbox.claude = None;
            c.outbox.saving_window = Some((c.editor.draft.revision, settings.resume_window.clone()));
            self.edit_meta(id, SessionEdit::Settings(settings));
            self.focus_field(Field::Composer(id));
            return;
        }
        c.outbox.claude = None;
        self.focus_field(Field::Composer(id));
        match op {
            Op::Settings => self.manage_providers(),
            Op::Help => self.show(Panel::Commands(id, suggestions::Listing::Help), Rect::default()),
            _ => {
                self.dispatch_slash(id, cx);
            }
        }
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &mut Chat, focus: Option<&Action>, ime: &mut Option<Rect>, r: Rect) -> Rect {
    let Some(card) = c.outbox.claude.as_ref() else { return r };
    if card.queued.is_none() && (card.revision != c.editor.draft.revision || c.meta.provider != ProviderKind::Claude) {
        c.outbox.claude = None;
        return r;
    }
    let (k, p, l) = (ui.scale, ui.palette, Lang(ui.russian));
    let id = c.meta.id;
    let h = card.height(k).min(r.h);
    let bounds = Rect::new(r.x, r.bottom() - h, r.w, (h - 6. * k).max(0.));
    let room = Rect::new(r.x, r.y, r.w, (r.h - h).max(0.));
    let mut message = l.pick(card.message).into_owned();
    let mut op = card.action;
    if let Some(review) = &card.queued {
        if card.paused {
            message = ui.say("Paused · Review before running", "Приостановлено · Проверьте команду").to_owned();
        } else {
            op = None;
        }
        message.push_str(&format!(" · /{}", review.name));
    } else if op == Some(Op::Resume) {
        match c.status.link {
            Link::Ready => message = ui.say("Connected · Check the command", "Подключено · Проверьте команду").to_owned(),
            Link::Lost { .. } => message = ui.say("Could not resume Claude · Retry", "Не удалось продолжить сессию Claude").to_owned(),
            _ => op = None,
        }
    } else if card.editor.is_some() && message.is_empty() {
        let mut window = c.status.auto_compact.filter(|_| c.status.link == Link::Ready && c.meta.settings.model == c.applied().model).map_or_else(
            || l.t(L::ProviderDefault).to_owned(),
            |(window, threshold)| {
                let threshold = threshold.map_or_else(|| "—".into(), |n| n.to_string());
                format!("{window} · {} {threshold}", ui.say("threshold", "порог"))
            },
        );
        if let Some(n) = c.resume_window() {
            window.push_str(&format!(" · {} {n}", ui.say("On resume", "При продолжении")));
        }
        message = format!("{} · {window}", l.t(L::AutoCompact));
    }
    let generation = card.generation;
    let action = |op| Action::ClaudePanel(id, generation, op);
    ui.gfx.dl.round_rect(bounds, p.input, 9. * k);
    ui.gfx.dl.outline(bounds, p.outline, 9. * k, k);
    let title = Rect::new(bounds.x + 10. * k, bounds.y + 4. * k, (bounds.w - 46. * k).max(1.), 30. * k);
    ui.label(title, &message, Style::Caption, if card.paused || card.message == FORMAT { p.amber } else { p.text });
    if let Some(node) = surface.put(title, Action::Disabled, Role::Text, &message) {
        node.show_help = true;
        node.help = Some(message);
    }
    surface.button(ui, Rect::new(bounds.right() - 34. * k, title.y, 30. * k, title.h), action(Op::Cancel), l.t(L::Cancel), "×");
    let Some(op) = op else { return room };
    let label = match op {
        Op::Apply(_) => ui.say("Apply to this chat on resume", "Применить к этому чату при продолжении"),
        Op::Help => l.t(L::SlashCommands),
        Op::Settings => l.t(L::Providers),
        _ => ui.say("Review", "Проверить"),
    };
    let mut row = Rect::new(title.x, bounds.bottom() - 38. * k, (bounds.w - 20. * k).max(1.), 32. * k);
    if let Some(editor) = c.claude_field_mut(generation) {
        let field = Field::AutoCompact(id, generation);
        let active = focus == Some(&Action::Field(field));
        let width = (row.w - 150. * k).max(row.w * 0.32);
        let area = Rect::new(row.x, row.y, width, row.h);
        ui.gfx.dl.outline(area, if active { p.focus } else { p.outline }, 6. * k, k);
        let name = ui.say("Token count", "Число токенов");
        if let Some(node) = surface.put(area, Action::Field(field), Role::Edit, name) {
            editor.describe(node, 32);
        }
        if let Some(caret) = editor.draw(ui, area.inset(6. * k, 3. * k), active, "400k") {
            *ime = Some(caret);
        }
        let auto = Rect::new(area.right() + 4. * k, row.y, 48. * k, row.h);
        surface.button(ui, auto, action(Op::Auto), ui.say("Auto", "Авто"), ui.say("Auto", "Авто"));
        row = Rect::new(auto.right() + 4. * k, row.y, (row.right() - auto.right() - 4. * k).max(1.), row.h);
    }
    ui.gfx.dl.round_rect(row, p.pressed, 6. * k);
    surface.button(ui, row, action(op), label, label);
    room
}
