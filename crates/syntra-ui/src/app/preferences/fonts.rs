use super::*;

impl Select {
    pub(super) fn font_title(self, l: Lang) -> &'static str {
        match (self, l.0) {
            (Self::InterfaceFont, true) => "Шрифт интерфейса",
            (Self::InterfaceFont, false) => "Interface font",
            (Self::CodeFont, true) => "Шрифт кода",
            (Self::CodeFont, false) => "Code font",
            (_, true) => "Шрифт сообщений",
            (_, false) => "Reading font",
        }
    }

    fn family(self, settings: &Settings) -> (&str, usize) {
        let look = &settings.appearance;
        match self {
            Self::InterfaceFont => (&look.ui_family, 0),
            Self::CodeFont => (&look.code_family, 2),
            _ => (&look.reading_family, 1),
        }
    }
}

pub(super) fn system(l: Lang) -> &'static str {
    if l.0 {
        "Системный по умолчанию"
    } else {
        "System default"
    }
}

pub(super) fn preview_style(item: &Item) -> Style {
    if matches!(item.decor, Decor::InstallCommand) {
        return Style::Code;
    }
    match item.action {
        A::Setting(Setting::Menu(Select::CodeFont)) => Style::Code,
        A::Setting(Setting::Menu(Select::Font)) => Style::Prose,
        A::Setting(Setting::Menu(Select::InterfaceFont)) => Style::Control,
        _ => Style::Caption,
    }
}

pub(super) struct Search {
    pub(super) editor: Editor,
    pub(super) matches: Vec<usize>,
    pub(super) field: u64,
    selected: usize,
    pub(super) query_focus: bool,
    scroll: Scroller,
    query: String,
}

impl App {
    pub(in crate::app) fn popup_animation_key(&self, popup: &Popup) -> u64 {
        match (&popup.kind, &self.preferences.font_search) {
            (Panel::Settings, Some(search)) => search.field,
            _ => popup.field,
        }
    }

    pub(super) fn font_button(&self, role: Select) -> Item {
        let l = self.lang();
        let (family, index) = role.family(&self.settings);
        let value = if !family.is_empty() {
            family
        } else {
            match (role, self.settings.appearance.reading_font, l.0) {
                (Select::Font, 1, true) => "С засечками",
                (Select::Font, 1, false) => "Serif",
                (Select::Font, 2, true) => "Моноширинный",
                (Select::Font, 2, false) => "Monospace",
                _ => system(l),
            }
        };
        let sample = if self.preferences.missing_fonts[index] {
            if l.0 {
                "Шрифт не найден. Используется системный."
            } else {
                "Font missing. Using the system default."
            }
        } else if role == Select::CodeFont {
            "let value = 42;  // Пример · 0O 1Il"
        } else {
            "Aa Бб · Syntra 0123456789 · Привет 👋"
        };
        Item::new(role.font_title(l), A::Setting(Setting::Menu(role))).value(value).help(sample)
    }

    pub(super) fn open_fonts(&mut self, role: Select) {
        if self.preferences.font_names.is_empty() && self.preferences.font_request.is_none() {
            let request = token();
            self.preferences.font_request = Some(request);
            self.effects.push(Effect::ListFonts(request));
        }
        let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) else { return };
        self.preferences.font_search = Some(Search {
            editor: std::mem::replace(&mut p.editor, Editor::from_draft(Draft::default())),
            field: std::mem::replace(&mut p.field, token()),
            selected: p.selected,
            scroll: p.scroll,
            query_focus: self.preferences.query,
            matches: Vec::new(),
            query: String::new(),
        });
        self.preferences.query = true;
        self.preferences.menu = Some((role, 0));
        p.reveal = false;
        self.filter_fonts();
    }

    pub(super) fn close_fonts(&mut self) {
        let Some(search) = self.preferences.font_search.take() else { return };
        self.preferences.menu = None;
        self.preferences.query = search.query_focus;
        if let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) {
            p.field = search.field;
            p.editor = search.editor;
            p.selected = search.selected;
            p.scroll = search.scroll;
            p.scroll.halt();
            p.reveal = false;
        }
    }

    pub(in crate::app) fn receive_fonts(&mut self, request: u64, families: Vec<String>) {
        if self.preferences.font_request != Some(request) {
            return;
        }
        self.preferences.font_request = None;
        self.preferences.font_index = families.iter().map(|name| name.to_lowercase()).collect();
        self.preferences.font_names = families;
        self.filter_fonts();
    }

    pub(super) fn filter_fonts(&mut self) {
        let l = self.lang();
        let state = &mut self.preferences;
        let (Some(search), Some(p), Some((role, cursor))) = (&mut state.font_search, self.popup.as_mut(), state.menu.as_mut()) else { return };
        p.selected = search.selected;
        p.scroll = search.scroll;
        p.reveal = false;
        let query = p.editor.draft.text.trim().to_lowercase();
        let (family, _) = role.family(&self.settings);
        let legacy = *role == Select::Font && self.settings.appearance.reading_font != 0;
        let selected = if family.is_empty() && !legacy { Some(0) } else { state.font_names.iter().position(|v| v == family).map(|i| i + 1) };
        let old_len = search.matches.len();
        search.matches.clear();
        if system(l).to_lowercase().contains(&query) {
            search.matches.push(0);
        }
        search.matches.extend(state.font_index.iter().enumerate().filter_map(|(i, name)| (query.is_empty() || name.contains(&query)).then_some(i + 1)));
        state.selected = search.matches.iter().position(|&i| Some(i) == selected);
        if search.query != query || old_len != search.matches.len() {
            *cursor = if query.is_empty() { state.selected.unwrap_or_default() } else { 0 };
            state.choice_scroll = None;
        }
        search.query = query;
    }

    pub(super) fn font_key(&mut self, key: Key, mods: Mods, repeat: bool) -> bool {
        let Some((role, cursor)) = self.preferences.menu.as_mut() else { return false };
        let Some(search) = self.preferences.font_search.as_ref() else { return false };
        let last = search.matches.len().saturating_sub(1);
        match key {
            Key::Escape => self.close_fonts(),
            Key::Up => *cursor = cursor.saturating_sub(1),
            Key::Down => *cursor = (*cursor + 1).min(last),
            Key::Tab if mods.shift => *cursor = cursor.saturating_sub(1),
            Key::Tab => *cursor = (*cursor + 1).min(last),
            Key::PageUp => *cursor = cursor.saturating_sub(8),
            Key::PageDown => *cursor = (*cursor + 8).min(last),
            Key::Enter => {
                let (role, cursor) = (*role, *cursor);
                if !repeat {
                    self.pick_font(role, cursor);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn pick_font(&mut self, role: Select, cursor: usize) {
        if !self.preferences.menu.is_some_and(|(active, _)| active == role) || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return;
        }
        let Some(&index) = self.preferences.font_search.as_ref().and_then(|s| s.matches.get(cursor)) else { return };
        let name = match index.checked_sub(1) {
            Some(i) => {
                let Some(family) = self.preferences.font_names.get(i) else { return };
                family.clone()
            }
            None => String::new(),
        };
        let look = &mut self.settings.appearance;
        match role {
            Select::Font => {
                look.reading_font = 0;
                look.reading_family = name;
            }
            Select::CodeFont => look.code_family = name,
            Select::InterfaceFont => look.ui_family = name,
            _ => return,
        }
        self.close_fonts();
        self.refresh_docs = true;
        self.save_settings();
    }
}
