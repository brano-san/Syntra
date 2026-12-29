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

fn system(l: Lang) -> &'static str {
    if l.0 {
        "Системный по умолчанию"
    } else {
        "System default"
    }
}

pub(super) fn preview_style(item: &Item) -> Style {
    match item.action {
        A::Setting(Setting::Menu(Select::CodeFont)) => Style::Code,
        A::Setting(Setting::Menu(Select::Font)) => Style::Prose,
        A::Setting(Setting::Menu(Select::InterfaceFont)) => Style::Control,
        _ => Style::Caption,
    }
}

impl App {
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
        let page = if role == Select::InterfaceFont { Page::Appearance } else { Page::Chat };
        self.settings_route(page, Route::Fonts(role));
    }

    pub(in crate::app) fn receive_fonts(&mut self, request: u64, families: Vec<String>) {
        if self.preferences.font_request != Some(request) {
            return;
        }
        self.preferences.font_request = None;
        self.preferences.font_names = families;
        if matches!(self.preferences.route, Route::Fonts(_)) {
            self.refresh_choices();
        }
    }

    pub(super) fn font_rows(&self, role: Select, query: &str) -> Vec<Item> {
        let l = self.lang();
        let mut rows = vec![Item::new(l.t(L::Back), A::Setting(Setting::Return))];
        let (family, _) = role.family(&self.settings);
        let legacy = role == Select::Font && self.settings.appearance.reading_font != 0;
        for (index, name) in std::iter::once(system(l)).chain(self.preferences.font_names.iter().map(String::as_str)).enumerate() {
            if !query.is_empty() && !name.to_lowercase().contains(query) {
                continue;
            }
            let selected = if index == 0 { family.is_empty() && !legacy } else { family == name };
            let mut item = Item::new(name, A::Setting(Setting::Pick(role, index)));
            if selected {
                item = item.value(if l.0 { "Выбран" } else { "Selected" });
            }
            rows.push(item);
        }
        if self.preferences.font_request.is_some() {
            rows.push(Item::new(if l.0 { "Загрузка шрифтов…" } else { "Loading fonts…" }, A::Disabled));
        } else if self.preferences.font_names.is_empty() {
            rows.push(Item::new(if l.0 { "Не удалось получить список шрифтов. Откройте список ещё раз." } else { "Could not load installed fonts. Reopen the list to retry." }, A::Disabled));
        } else if rows.len() == 1 {
            rows.push(Item::new(l.t(L::Empty), A::Disabled));
        }
        rows
    }

    pub(super) fn pick_font(&mut self, role: Select, index: usize) {
        if self.preferences.route != Route::Fonts(role) || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings && p.entries.iter().any(|i| i.action == A::Setting(Setting::Pick(role, index)))) {
            return;
        }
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
        self.settings_back();
        self.refresh_docs = true;
        self.save_settings();
    }
}
