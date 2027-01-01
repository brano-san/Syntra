use super::*;
use std::borrow::Cow;

pub(in crate::app) fn label(name: &str) -> L {
    match name {
        "pet" | "pets" => L::CodexPet,
        "title" => L::CodexTitle,
        "statusline" => L::CodexStatusline,
        "vim" => L::CodexVim,
        "tui" => L::CodexTui,
        "voice" => L::CodexVoice,
        "ide" | "ide-context" => L::CodexIde,
        "presets" => L::CodexPresets,
        "persistent" => L::CodexPersistent,
        "approve" => L::CodexApprove,
        "app" => L::CodexApp,
        "chat" => L::CodexChats,
        "init" => L::CodexInit,
        _ => L::SlashDenied,
    }
}

fn init_prompt(l: Lang, args: &str) -> String {
    let instructions = if l.0 {
        "Изучи структуру проекта, документацию и конфигурацию сборки. Подготовь краткий AGENTS.md в корне проекта. Опиши архитектуру, соглашения, проверенные команды сборки и тестирования и ограничения для изменений. Если AGENTS.md уже есть, сохрани все действующие инструкции и предложи дополнения без перезаписи. Не меняй другие файлы."
    } else {
        "Inspect the project structure, documentation and build configuration. Create a concise AGENTS.md at the root covering architecture, conventions, verified build and test commands, and constraints on changes. If AGENTS.md already exists, preserve its instructions and propose additions without overwriting it. Leave other files untouched."
    };
    if args.is_empty() {
        instructions.into()
    } else {
        format!("{instructions}\n\n{args}")
    }
}

fn valid_preset(name: &str) -> bool {
    !matches!(name, "" | "save" | "delete") && name.len() <= 48 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

impl App {
    pub(super) fn codex_tab_title<'a>(&self, c: &'a Chat, l: Lang) -> Cow<'a, str> {
        let title = c.title(l);
        let mode = self.settings.codex_ui.title.as_str();
        if c.meta.provider != ProviderKind::Codex || mode.is_empty() {
            return title;
        }
        let model = || models::names(l, c.meta.provider, models::catalogue(&self.setup, &c.meta), &c.meta.settings).0;
        match mode {
            "model" => format!("{} · {title}", model()).into(),
            "target" => format!("{} · {title}", l.target(&c.meta.root.target)).into(),
            "all" => format!("{} · {} · {title}", l.target(&c.meta.root.target), model()).into(),
            _ => title,
        }
    }

    pub(super) fn codex_status(&self, c: &Chat, l: Lang) -> String {
        if c.meta.provider != ProviderKind::Codex || c.scope != Scope::Foreground {
            return String::new();
        }
        let ui = &self.settings.codex_ui;
        let mut parts = Vec::<String>::new();
        if self.dictation.is_some_and(|(_, id, _)| id == c.meta.id) {
            parts.push(if l.0 { "Слушаю · Esc для отмены" } else { "Listening · Esc to cancel" }.into());
        }
        if ui.vim {
            parts.push(if c.vim_normal { "Vim NORMAL · i" } else { "Vim INSERT · Esc" }.into());
        }
        let footer = self.settings.footer;
        if footer.status && matches!(ui.statusline.as_str(), "model" | "all") {
            let (model, effort) = models::names(l, c.meta.provider, models::catalogue(&self.setup, &c.meta), c.applied());
            if footer.model {
                parts.push(model);
            }
            if footer.effort {
                parts.push(effort);
            }
        }
        if footer.status && footer.permissions && ui.statusline == "all" {
            parts.push(l.permission(c.applied().permissions).to_owned());
        }
        parts.join(" · ")
    }

    pub(super) fn vim_escape(&mut self) -> bool {
        let Some(Field::Composer(id)) = self.field() else { return false };
        if !self.settings.codex_ui.vim || self.capture.is_some() {
            return false;
        }
        let Some(c) = self.chats.get_mut(&id).filter(|c| c.meta.provider == ProviderKind::Codex && !c.vim_normal && c.editor.preedit.text.is_empty()) else { return false };
        c.vim_normal = true;
        true
    }

    pub(super) fn vim_text(&mut self, text: &str, cx: &mut dyn WindowCx) -> bool {
        let Some(field @ Field::Composer(id)) = self.field() else { return false };
        if !self.settings.codex_ui.vim {
            return false;
        }
        if !self.chats.get(&id).is_some_and(|c| c.meta.provider == ProviderKind::Codex && c.vim_normal) {
            return false;
        }
        let motion = match text {
            "j" => Some(Key::Down),
            "k" => Some(Key::Up),
            "0" | "I" => Some(Key::Home),
            "$" | "A" | "o" => Some(Key::End),
            _ => None,
        };
        if let Some(key) = motion {
            self.arrange_editor(field, key, Mods::NONE, cx);
        }
        let Some(c) = self.chats.get_mut(&id) else { return false };
        let editor = &mut c.editor;
        let (key, mods) = match text {
            "h" => (Key::Left, Mods::NONE),
            "j" => (Key::Down, Mods::NONE),
            "k" => (Key::Up, Mods::NONE),
            "l" => (Key::Right, Mods::NONE),
            "b" => (Key::Left, Mods::CTRL),
            "w" => (Key::Right, Mods::CTRL),
            "0" => (Key::Home, Mods::NONE),
            "$" => (Key::End, Mods::NONE),
            "x" => (Key::Delete, Mods::NONE),
            "u" => (Key::Char('z'), Mods::CTRL),
            "i" | "I" | "a" | "A" | "o" => {
                match text {
                    "I" => {
                        editor.key(Key::Home, Mods::NONE);
                    }
                    "a" => {
                        editor.key(Key::Right, Mods::NONE);
                    }
                    "A" | "o" => {
                        editor.key(Key::End, Mods::NONE);
                    }
                    _ => {}
                }
                if text == "o" {
                    editor.insert("\n", false);
                }
                c.vim_normal = false;
                return true;
            }
            _ => return true,
        };
        editor.key(key, mods);
        true
    }

    pub(super) fn cancel_dictation(&mut self, cx: &mut dyn WindowCx) {
        if self.dictation.take().is_some() {
            cx.stop_dictation();
        }
    }

    pub(super) fn dictated(&mut self, request: u64, text: Option<String>) {
        let Some((_, id, revision)) = self.dictation.filter(|(key, ..)| *key == request) else { return };
        self.dictation = None;
        let Some(text) = text else {
            self.error(if self.lang().0 { "Речь не распознана. Проверьте микрофон и настройки распознавания речи Windows." } else { "No speech recognized. Check your microphone and Windows speech settings." });
            return;
        };
        if let Some(c) = self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground && c.editor.draft.revision == revision && c.editor.draft.text.is_empty() && c.meta.provider == ProviderKind::Codex) {
            c.editor.insert(&text, false);
        } else {
            self.error(self.lang().t(L::SlashExpired));
        }
    }

    pub(super) fn codex_extra_items(&self, id: SessionId, kind: L) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let Some(chat) = self.chats.get(&id).filter(|c| c.meta.provider == ProviderKind::Codex && c.scope == Scope::Foreground && self.current() == Some(id)) else {
            return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
        };
        let choice = |name, args: &str, title: &str, checked: bool| {
            let mut item = Item::new(title, Action::CodexExtra(id, name, args.to_owned()));
            item.checked = Some(checked);
            item
        };
        let ui = &self.settings.codex_ui;
        let off = l.t(L::Off);
        let all = say("All", "Все");
        match kind {
            L::CodexPet => vec![choice("pet", "off", off, ui.pet.is_empty()), choice("pet", "cat", say("Cat", "Кот"), ui.pet == "cat"), choice("pet", "dog", say("Dog", "Пёс"), ui.pet == "dog"), choice("pet", "owl", say("Owl", "Сова"), ui.pet == "owl")],
            L::CodexTitle => vec![
                choice("title", "off", say("Chat title only", "Только название чата"), ui.title.is_empty()),
                choice("title", "model", l.t(L::Model), ui.title == "model"),
                choice("title", "target", l.t(L::Target), ui.title == "target"),
                choice("title", "all", all, ui.title == "all"),
            ],
            L::CodexStatusline => vec![
                choice("statusline", "auto", say("Show context when available", "Показывать контекст при наличии данных"), ui.statusline == "auto"),
                choice("statusline", "off", off, ui.statusline.is_empty()),
                choice("statusline", "model", l.t(L::Model), ui.statusline == "model"),
                choice("statusline", "context", l.t(L::SlashTokens), ui.statusline == "context"),
                choice("statusline", "all", all, ui.statusline == "all"),
                Item::new(l.t(L::CodexPet), Action::Open(Panel::CodexExtra(id, L::CodexPet))),
            ],
            L::CodexTui => vec![
                choice("tui", "normal", say("Standard spacing", "Обычные интервалы"), !self.settings.appearance.compact),
                choice("tui", "compact", say("Compact sidebar", "Компактная боковая панель"), self.settings.appearance.compact),
                Item::new(l.t(L::Settings), Action::Open(Panel::Settings)),
            ],
            L::CodexIde => vec![
                Item::new(say("Choose which files to include in this draft.", "Выберите файлы для этого черновика."), Action::Disabled),
                Item::new(l.t(L::MentionFiles), Action::Prefill(id, "@".into())),
                Item::new(l.t(L::Attach), Action::Attach(id)),
                Item::new(l.t(L::GitChanges), Action::Open(Panel::Changes(chat.meta.root.clone()))),
            ],
            L::CodexVoice if cfg!(windows) => vec![
                Item::new(say("Windows speech recognition", "Распознавание речи Windows"), Action::Disabled),
                Item::new(say("Dictate one phrase into the draft. Esc cancels.", "Продиктуйте фразу в черновик. Esc отменяет ввод."), Action::Disabled),
                Item::new(say("Windows may send audio to Microsoft for recognition.", "Windows может отправить звук в Microsoft для распознавания."), Action::Disabled),
                Item::new(l.t(L::Cancel), Action::Dismiss),
                Item::new(say("Start microphone", "Включить микрофон"), Action::CodexExtra(id, "voice", "record".into())),
            ],
            L::CodexVoice => vec![Item::new(say("Built-in dictation requires Windows.", "Встроенная диктовка доступна в Windows."), Action::Dismiss)],
            L::CodexPresets => {
                let mut entries = vec![
                    Item::new(say("Presets are saved locally. Choose one to fill a draft.", "Шаблоны сохраняются локально. Выберите шаблон для черновика."), Action::Disabled),
                    Item::new(say("Save · /presets save NAME TEXT", "Сохранить · /presets save ИМЯ ТЕКСТ"), Action::Prefill(id, "/presets save ".into())),
                    Item::new(say("Delete · /presets delete NAME", "Удалить · /presets delete ИМЯ"), Action::Prefill(id, "/presets delete ".into())),
                ];
                for (key, value) in ui.presets.iter().take(32) {
                    entries.push(Item::new(key, Action::Prefill(id, value.clone())).value(&value.replace(['\r', '\n'], " ")));
                }
                entries
            }
            _ => vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)],
        }
    }

    fn extra_draft(&mut self, id: SessionId, text: &str) {
        self.suggestions = None;
        self.focus_field(Field::Composer(id));
        if let Some(chat) = self.chats.get_mut(&id) {
            chat.editor.select_all();
            chat.editor.insert(text, false);
            chat.vim_normal = false;
        }
    }

    fn extra_presets(&mut self, id: SessionId, args: &str) -> bool {
        let l = self.lang();
        if let Some(input) = args.strip_prefix("save ") {
            let Some((name, value)) = input.trim().split_once(char::is_whitespace) else { return false };
            let value = value.trim();
            if side::sensitive(input) {
                self.error(if l.0 { "Шаблон не сохранён. Уберите возможные секреты." } else { "Preset not saved. Remove possible credentials." });
                return true;
            }
            let presets = &mut self.settings.codex_ui.presets;
            let say = |en, ru| if l.0 { ru } else { en };
            let reason = if matches!(name, "save" | "delete") {
                Some(say("The names save and delete are reserved. Choose another preset name.", "Имена save и delete зарезервированы. Выберите другое имя шаблона."))
            } else if !valid_preset(name) {
                Some(say("Use a preset name of up to 48 bytes with letters, digits, hyphens or underscores.", "В имени шаблона допустимы буквы, цифры, дефис и подчёркивание. Максимум 48 байт."))
            } else if value.is_empty() || value.len() > 4096 {
                Some(say("Enter up to 4 KiB of preset text after the name.", "Введите после имени текст шаблона объёмом до 4 КиБ."))
            } else if presets.contains_key(name) {
                Some(say("A preset with this name exists. Choose a different name.", "Шаблон с таким именем уже есть. Выберите другое имя."))
            } else if presets.len() >= 32 {
                Some(say("Limit of 32 presets reached. Review saved presets with /presets.", "Сохранено 32 шаблона. Проверьте список через /presets и удалите ненужный."))
            } else {
                None
            };
            if let Some(reason) = reason {
                self.error(reason);
                return true;
            }
            presets.insert(name.into(), value.into());
        } else if let Some(name) = args.strip_prefix("delete ") {
            if self.settings.codex_ui.presets.remove(name.trim()).is_none() {
                self.error(if l.0 { "Удалять нечего. Проверьте имя шаблона через /presets." } else { "No preset to delete. Check the name with /presets." });
                return true;
            }
        } else {
            let Some(value) = self.settings.codex_ui.presets.get(args).cloned() else {
                if valid_preset(args) {
                    self.error(if l.0 { "Шаблон не найден. Проверьте его имя через /presets." } else { "Preset not found. Check the name with /presets." });
                    return true;
                }
                return false;
            };
            self.extra_draft(id, &value);
            return true;
        }
        self.save_settings();
        self.extra_draft(id, "");
        self.show(Panel::CodexExtra(id, L::CodexPresets), Rect::default());
        true
    }

    fn toggle_persistent(&mut self, id: SessionId) {
        let Some(chat) = self.chats.get(&id) else { return };
        let models = models::catalogue(&self.setup, &chat.meta);
        let settings = chat.next_settings(models);
        let selected = models::selection(models, settings.model.as_deref());
        let active = settings.effort.as_deref() == Some("persistent");
        let next = if active {
            selected.and_then(|m| {
                chat.effort_before_persistent.as_ref().filter(|(model, level)| *model == m.id && m.efforts.contains(level)).map(|(_, level)| level.clone()).or_else(|| m.default_effort.iter().chain(m.efforts.iter()).find(|e| e.as_str() != "persistent").cloned())
            })
        } else if selected.is_some_and(|m| m.efforts.iter().any(|e| e == "persistent")) {
            Some("persistent".into())
        } else {
            self.show(Panel::Select(id, Selector::Effort), Rect::default());
            self.error(if self.lang().0 { "Текущая модель не объявила поддержку Persistent." } else { "Current model has not reported Persistent support." });
            return;
        };
        if next.is_none() && selected.is_some_and(|m| m.default_effort.as_deref() == Some("persistent")) {
            self.show(Panel::Select(id, Selector::Effort), Rect::default());
            return;
        }
        let restore = if active { None } else { selected.map(|m| m.id.clone()).zip(settings.effort) };
        if let Some(c) = self.chats.get_mut(&id) {
            c.effort_before_persistent = restore;
        }
        self.choose(id, Choice::Effort(next));
        self.extra_draft(id, "");
    }

    pub(in crate::app) fn run_codex_extra(&mut self, id: SessionId, name: &str, args: &str, cx: &mut dyn WindowCx) {
        let l = self.lang();
        let args = args.trim();
        let Some(chat) = self.chats.get(&id).filter(|c| c.meta.provider == ProviderKind::Codex && c.scope == Scope::Foreground && self.current() == Some(id) && self.settings.codex && c.pending.is_none()) else {
            self.error(l.t(L::SlashExpired));
            return;
        };
        let kind = label(name);
        if args.len() > 8192 {
            self.error(if l.0 { "Сократите аргументы команды Codex до 8 КиБ." } else { "Shorten the Codex command arguments to 8 KiB." });
            return;
        }
        if args.contains('\0') {
            self.error(l.t(L::SlashCharacters));
            return;
        }
        match kind {
            L::CodexPet | L::CodexTitle | L::CodexStatusline | L::CodexTui | L::CodexPresets | L::CodexIde | L::CodexVoice if args.is_empty() || kind == L::CodexVoice && args == "settings" => {
                if kind != L::CodexVoice || cfg!(windows) {
                    self.extra_draft(id, "");
                }
                if kind == L::CodexVoice && self.dictation.is_some() {
                    self.cancel_dictation(cx);
                } else {
                    self.show(Panel::CodexExtra(id, kind), Rect::default());
                }
            }
            L::CodexVoice if matches!(args, "stop" | "mute") && self.dictation.is_some() => {
                self.cancel_dictation(cx);
                self.extra_draft(id, "");
            }
            L::CodexPet | L::CodexTitle | L::CodexStatusline | L::CodexTui | L::CodexVim => self.apply_codex_extra(id, name, args, cx, true),
            L::CodexPresets => {
                if !self.extra_presets(id, args) {
                    self.error(if l.0 { "Используйте /presets save ИМЯ ТЕКСТ или /presets ИМЯ" } else { "Use /presets save NAME TEXT or /presets NAME" });
                }
            }
            L::CodexInit => self.extra_draft(id, &init_prompt(l, args)),
            L::CodexIde if args.len() <= 500 && !args.contains(['\n', '\r']) => {
                let text = format!("@{}", args.trim_start_matches('@'));
                self.extra_draft(id, &text);
                self.suggest(id, text.len());
            }
            L::CodexPersistent if args.is_empty() => self.toggle_persistent(id),
            L::CodexApprove if args.is_empty() => {
                let Some(request) = chat.status.approvals.iter().find(|q| !q.answered && !chat.answered.contains(&q.request.id) && chat.status.connection == Some(q.request.id.connection)) else {
                    self.error(if l.0 { "Нет ожидающих запросов в этом чате." } else { "No pending requests in this chat." });
                    return;
                };
                let approval = request.request.id;
                self.extra_draft(id, "");
                self.show(Panel::Approval(id, approval), Rect::default());
            }
            L::CodexApp if args.is_empty() => {
                self.extra_draft(id, "");
                self.run(Action::Latest(id), Rect::default(), cx);
            }
            L::CodexChats if args.len() <= 512 && !args.contains(['\n', '\r']) => {
                self.extra_draft(id, "");
                self.show(Panel::Palette, Rect::default());
                if !args.is_empty() {
                    if let Some(p) = self.popup.as_mut() {
                        p.editor.insert(args, false);
                    }
                    self.effects.push(Effect::SearchHistory { query: args.into() });
                    self.refresh_choices();
                }
            }
            L::CodexIde => self.error(if l.0 { "Укажите путь в одну строку длиной до 500 байт." } else { "Enter a single-line path of up to 500 bytes." }),
            L::CodexChats => self.error(if l.0 { "Введите запрос для поиска чатов в одну строку длиной до 512 байт." } else { "Enter a single-line chat search of up to 512 bytes." }),
            L::CodexVoice if matches!(args, "stop" | "mute") => self.error(if l.0 { "Голосовой ввод уже выключен. Для запуска откройте /voice." } else { "Dictation is already off. Open /voice to start it." }),
            L::CodexVoice => self.error(if l.0 { "Введите /voice для настроек или /voice stop для остановки записи." } else { "Use /voice for settings or /voice stop to end recording." }),
            _ => self.error(l.t(L::SlashNoArgs)),
        }
    }

    pub(super) fn apply_codex_extra(&mut self, id: SessionId, name: &str, args: &str, cx: &mut dyn WindowCx, from_draft: bool) {
        let l = self.lang();
        let Some(c) = self.chats.get(&id).filter(|c| c.scope == Scope::Foreground && c.meta.provider == ProviderKind::Codex && self.current() == Some(id) && self.settings.codex) else { return };
        let ui = &mut self.settings.codex_ui;
        let value = if args == "off" { "" } else { args };
        match label(name) {
            L::CodexPet if matches!(args, "cat" | "dog" | "owl" | "off" | "none" | "hide") => ui.pet = if matches!(args, "none" | "hide") { String::new() } else { value.into() },
            L::CodexTitle if matches!(args, "off" | "model" | "target" | "all") => ui.title = value.into(),
            L::CodexStatusline if matches!(args, "auto" | "off" | "model" | "context" | "all") => ui.statusline = value.into(),
            L::CodexTui if matches!(args, "compact" | "normal") => {
                if self.settings.appearance.compact != (args == "compact") {
                    self.setting(Setting::Compact);
                }
                self.extra_draft(id, "");
                return;
            }
            L::CodexVim if matches!(args, "" | "on" | "off") => {
                ui.vim = if args.is_empty() { !ui.vim } else { args == "on" };
                for chat in self.chats.values_mut() {
                    chat.vim_normal = false;
                }
            }
            L::CodexVoice if args == "record" && c.editor.draft.text.is_empty() && self.dictation.is_none() => {
                let request = token();
                if cx.start_dictation(request) {
                    self.dictation = Some((request, id, c.editor.draft.revision));
                    self.focus_field(Field::Composer(id));
                } else {
                    self.error(if l.0 { "Голосовой ввод недоступен. Проверьте разрешения Windows." } else { "Dictation is unavailable. Check Windows permissions." });
                }
                return;
            }
            _ => {
                let say = |en, ru| if l.0 { ru } else { en };
                let reason = match label(name) {
                    L::CodexPet => say("Use /pet with cat, dog, owl or off.", "После /pet укажите cat, dog, owl или off."),
                    L::CodexTitle => say("Use /title with model, target, all or off.", "После /title укажите model, target, all или off."),
                    L::CodexStatusline => say("Use /statusline with auto, model, context, all or off.", "После /statusline укажите auto, model, context, all или off."),
                    L::CodexTui => say("Use /tui compact or /tui normal.", "Введите /tui compact или /tui normal."),
                    L::CodexVim => say("Use /vim on or /vim off.", "Введите /vim on или /vim off."),
                    L::CodexVoice if self.dictation.is_some() => say("Stop the current recording before starting another.", "Перед новой записью остановите текущую."),
                    L::CodexVoice => say("Clear the composer before dictating.", "Освободите поле ввода перед диктовкой."),
                    _ => l.t(L::SlashExpired),
                };
                self.error(reason);
                return;
            }
        }
        self.save_settings();
        if from_draft {
            self.extra_draft(id, "");
        }
    }
}

pub(super) fn draw_pet<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, pet: &str, busy: bool) {
    let k = ui.scale;
    let active = busy && ui.animate;
    let phase = if active { ui.now_ms.rem_euclid(1600) / 200 } else { 0 };
    if active {
        ui.wake_in(Duration::from_millis(200));
    }
    let x = r.x + r.w / 2.;
    let y = r.y + r.h / 2. + if matches!(phase, 1 | 2) { -k } else { 0. };
    let point = |(a, b): (f32, f32)| (x + a * k, y + b * k);
    let rect = |a, b, w, h| Rect::new(x + a * k, y + b * k, w * k, h * k);
    let p = ui.palette;
    let dl = &mut ui.gfx.dl;
    let ink = if busy { p.accent } else { p.secondary };
    for side in [-1., 1.] {
        match pet {
            "dog" => dl.round_rect(rect(9. * side - 2.5, -6., 5., 10.), ink, 2.5 * k),
            "cat" => dl.polyline(&[(8. * side, -2.), (7. * side, -8.), (3. * side, -4.)].map(point), 2. * k, ink),
            _ => dl.polyline(&[(8. * side, -7.), (3. * side, -5.), (0., -3.)].map(point), 1.6 * k, ink),
        }
    }
    dl.round_rect(rect(-8., -5., 16., 13.), p.input, 6. * k);
    dl.outline(rect(-8., -5., 16., 13.), ink, 6. * k, 1.3 * k);
    for side in [-1., 1.] {
        let eye = 3.5 * side;
        if pet == "owl" {
            dl.ring(rect(eye - 3., -3., 6., 6.), ink, k);
        }
        if phase == 6 {
            dl.rect(rect(eye - 1.3, -0.5, 2.6, 1.), ink);
        } else {
            dl.circle(rect(eye - 1., -1., 2., 2.), ink);
        }
        if pet == "cat" {
            for dy in [1.5, 3.5] {
                dl.polyline(&[(6. * side, dy), (10. * side, dy + 0.5)].map(point), k, ink);
            }
        }
    }
    dl.polyline(&[(-1.5, 2.5), (0., 4.), (1.5, 2.5)].map(point), 1.4 * k, ink);
}
