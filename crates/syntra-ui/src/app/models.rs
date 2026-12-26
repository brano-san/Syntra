use super::*;

pub(super) fn catalogue<'a>(setup: &'a HashMap<(ProviderKind, Target), ProviderSetup>, meta: &SessionMeta) -> &'a [ModelInfo] {
    match setup.get(&(meta.provider, meta.root.target.clone())) {
        Some(ProviderSetup::Ready { models, .. }) => models,
        _ => &[],
    }
}

fn is_default(m: &ModelInfo) -> bool {
    m.is_default || m.id.eq_ignore_ascii_case("default")
}

fn find<'a>(models: &'a [ModelInfo], id: Option<&str>) -> Option<&'a ModelInfo> {
    models.iter().find(|m| match id {
        None | Some("default") => is_default(m),
        Some(s) => m.id == s,
    })
}

pub(super) fn selection<'a>(models: &'a [ModelInfo], id: Option<&str>) -> Option<&'a ModelInfo> {
    match (models, id) {
        ([only], None | Some("default")) => Some(only),
        _ => find(models, id),
    }
}

fn display_name(name: &str) -> String {
    let name = name.strip_prefix("Claude · ").or_else(|| name.strip_prefix("Codex · ")).or_else(|| name.strip_prefix("Claude ")).unwrap_or(name);
    if let Some(id) = name.strip_prefix("claude-") {
        let mut terms: Vec<_> = id.split('-').collect();
        if terms.last().is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())) {
            terms.pop();
        }
        let family = |v: &str| match v {
            "opus" => Some("Opus"),
            "haiku" => Some("Haiku"),
            "sonnet" => Some("Sonnet"),
            _ => None,
        };
        let model = match terms.as_slice() {
            [family_id, major, minor] if family(family_id).is_some() => Some((family_id, *major, Some(*minor))),
            [major, minor, family_id] => Some((family_id, *major, Some(*minor))),
            [family_id, major] if family(family_id).is_some() => Some((family_id, *major, None)),
            [major, family_id] => Some((family_id, *major, None)),
            _ => None,
        };
        if let Some((family_id, major, minor)) = model {
            if let Some(family) = family(family_id).filter(|_| major.parse::<u8>().is_ok() && minor.is_none_or(|m| m.parse::<u8>().is_ok())) {
                return format!("{family} {major}{}", minor.map(|m| format!(".{m}")).unwrap_or_default());
            }
        }
    }
    if let Some(id) = name.strip_prefix("gpt-") {
        let mut parts = id.split('-');
        let mut s = format!("GPT-{}", parts.next().unwrap_or_default());
        for part in parts {
            s.push(' ');
            s.push_str(if part == "codex" { "Codex" } else { part });
        }
        return s;
    }
    name.to_owned()
}

pub(super) fn label(l: Lang, model: &ModelInfo) -> String {
    let raw = l.pick(&model.label);
    let name = raw.trim().strip_prefix("Default (").and_then(|s| s.strip_suffix(')')).or_else(|| raw.strip_prefix("Default · ")).unwrap_or(raw.trim());
    if name.eq_ignore_ascii_case("default") || name.is_empty() {
        if model.id == "default" {
            String::new()
        } else {
            display_name(&model.id)
        }
    } else {
        display_name(name)
    }
}

pub(super) fn effort(l: Lang, id: &str) -> String {
    let s = l.pick(id);
    match s.as_ref() {
        "none" if l.0 => "Без рассуждений".into(),
        "minimal" if l.0 => "Минимальное".into(),
        "low" if l.0 => "Низкое".into(),
        "medium" if l.0 => "Среднее".into(),
        "high" if l.0 => "Высокое".into(),
        "max" if l.0 => "Максимальное".into(),
        "xhigh" => l.t(L::ExtraHigh).into(),
        _ => {
            let mut chars = s.chars();
            chars.next().map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())).unwrap_or_default()
        }
    }
}

pub(super) fn names(l: Lang, models: &[ModelInfo], settings: &ProviderSettings) -> (String, String) {
    let model = selection(models, settings.model.as_deref());
    let name = model.map(|m| label(l, m)).or_else(|| settings.model.as_deref().map(|s| display_name(&l.pick(s)))).filter(|s| !s.is_empty() && s != "default").unwrap_or_else(|| l.t(L::DefaultModel).into());
    let level = settings.effort.as_deref().filter(|s| *s != "default").or_else(|| model?.default_effort.as_deref()).filter(|s| *s != "default").map_or_else(|| l.t(L::DefaultEffort).into(), |s| effort(l, s));
    let name = if settings.fast { format!("{name} · Fast") } else { name };
    (name, level)
}

pub(super) fn supports_fast(models: &[ModelInfo], settings: &ProviderSettings) -> bool {
    selection(models, settings.model.as_deref()).is_some_and(|model| model.supports_fast)
}

pub(super) fn default_model(models: &[ModelInfo]) -> Option<String> {
    find(models, None).filter(|m| m.id != "default").map(|m| m.id.clone())
}

fn recommended(model: &ModelInfo) -> Option<&str> {
    model.default_effort.as_deref().filter(|s| !s.is_empty() && *s != "default")
}

impl Chat {
    pub(super) fn next_settings(&self, models: &[ModelInfo]) -> ProviderSettings {
        let mut next = self.meta.settings.clone();
        if self.meta.provider.pin_default() && next.model.is_none() && !next.awaiting_catalog {
            next.model.clone_from(&self.applied().model);
        }
        if !next.awaiting_catalog && next.effort.as_deref().is_none_or(|s| s == "default") {
            next.effort = selection(models, next.model.as_deref()).and_then(recommended).map(str::to_owned);
        }
        next
    }

    pub(super) fn applied(&self) -> &ProviderSettings {
        self.status.applied.as_ref().or_else(|| self.status.ready.as_ref().map(|r| &r.settings)).unwrap_or(&self.meta.settings)
    }
}

impl App {
    pub(super) fn manage_providers(&mut self) {
        self.show(Panel::Settings, Rect::default());
        self.category(preferences::Page::Providers);
    }

    pub(super) fn model_names(&self, c: &Chat) -> (String, String) {
        let models = catalogue(&self.setup, &c.meta);
        let next = c.next_settings(models);
        let (mut name, level) = names(self.lang(), models, &next);
        if next.awaiting_catalog && next.model.is_none() {
            name = c.meta.provider.suggested_model().into();
        }
        if next.awaiting_catalog || !models.is_empty() && !next.available(models) {
            name = format!("⚠ {name}");
        }
        (name, level)
    }

    pub(super) fn model_available(&mut self, id: SessionId) -> bool {
        let Some(c) = self.chats.get(&id) else { return false };
        if !self.settings.enabled(c.meta.provider) {
            self.manage_providers();
            return false;
        }
        let models = catalogue(&self.setup, &c.meta);
        let settings = &c.meta.settings;
        if settings.awaiting_catalog || !models.is_empty() && !settings.available(models) {
            let selector = if settings.awaiting_catalog || selection(models, settings.model.as_deref()).is_none() || settings.fast { Selector::Model } else { Selector::Effort };
            self.show(Panel::Select(id, selector), Rect::default());
            return false;
        }
        true
    }

    pub(super) fn model_choices(&self, c: &Chat, selector: Selector) -> Vec<Item> {
        let l = self.lang();
        let m = &c.meta;
        let models = catalogue(&self.setup, m);
        let mut rows = vec![];
        let default = |name: String| if name.is_empty() { l.t(L::ProviderDefault).into() } else { format!("{} · {name}", l.t(L::ProviderDefault)) };
        let mut add = |name: String, choice, checked, help: &str| {
            let mut item = Item::new(name, Action::Pick(m.id, choice)).help(l.pick(help));
            item.checked = Some(checked);
            rows.push(item)
        };
        let next = c.next_settings(models);
        if !self.settings.enabled(m.provider) {
            rows.push(Item::new(l.t(L::EnableProvider), Action::ManageProviders));
            return rows;
        }
        if selector == Selector::Model {
            let current = next.model.as_deref();
            let first = find(models, None);
            add(default(first.map(|v| label(l, v)).unwrap_or_default()), Choice::Model(m.provider, None), !next.awaiting_catalog && (current.is_none() || current == Some("default") || find(models, current).is_some_and(is_default)), first.map_or("", |v| &v.description));
            for model in models.iter().filter(|v| !is_default(v)) {
                add(label(l, model), Choice::Model(m.provider, Some(model.id.clone())), current == Some(&model.id), &model.description)
            }
        } else {
            let model = selection(models, next.model.as_deref()).filter(|_| !next.awaiting_catalog);
            let base = model.and_then(recommended);
            let current = next.effort.as_deref();
            let recommended = l.t(L::DefaultEffort);
            let name = base.map_or_else(|| recommended.to_string(), |s| format!("{recommended} · {}", effort(l, s)));
            add(name, Choice::Effort(None), current.is_none() || current == base || current == Some("default"), "");
            if let Some(model) = model {
                for level in model.efforts.iter().filter(|s| !s.eq_ignore_ascii_case("default") && Some(s.as_str()) != base) {
                    add(effort(l, level), Choice::Effort(Some(level.clone())), current == Some(level), "")
                }
            }
        }
        if selector == Selector::Model && !next.awaiting_catalog && supports_fast(models, &next) {
            let item = Item::new(l.t(L::FastUsage), Action::Pick(m.id, Choice::Fast(!next.fast))).value(l.t(if next.fast { L::On } else { L::Off }));
            rows.insert(0, item);
        }
        if models.is_empty() {
            let status = match self.setup.get(&(m.provider, m.root.target.clone())) {
                Some(ProviderSetup::SignedOut { .. }) => L::SignedOut,
                Some(ProviderSetup::Missing { .. }) => L::Missing,
                Some(ProviderSetup::Foreign { .. }) => L::Foreign,
                Some(ProviderSetup::Failed { .. }) => L::Failed,
                Some(ProviderSetup::Checking) => L::Checking,
                _ => L::NoData,
            };
            rows.insert(0, Item::new(l.t(status), Action::Disabled).decor(Decor::Diagnostic));
            rows.push(Item::new(l.t(L::Setup), Action::Check(m.root.target.clone())));
        }
        if next.awaiting_catalog || !models.is_empty() && !next.available(models) {
            let (name, level) = self.model_names(c);
            rows.insert(0, Item::new(l.t(L::ChooseModel), Action::Disabled).decor(Decor::Diagnostic));
            rows.insert(0, Item::new(format!("{name} · {level}"), Action::Disabled).help(l.t(L::ModelUnavailable)).decor(Decor::Heading));
        }
        rows
    }

    pub(super) fn switch_provider(&mut self, id: SessionId, provider: ProviderKind) {
        let Some(p) = self.popup.as_ref() else { return };
        let Panel::Select(session, selector @ (Selector::Model | Selector::Effort)) = p.kind else { return };
        if session != id || !self.settings.enabled(provider) || !self.chats.get(&id).is_some_and(|c| !c.started && c.meta.provider != provider) {
            return;
        }
        let anchor = p.anchor;
        let Some(chat) = self.chats.get(&id) else { return };
        let mut scroll = p.provider_scroll.clone();
        scroll.entry(chat.meta.provider).or_insert(p.scroll);
        self.focus_field(Field::Composer(id));
        self.choose(id, Choice::Model(provider, None));
        if let Some(id) = self.current() {
            self.show(Panel::Select(id, selector), anchor);
            if let Some(p) = &mut self.popup {
                p.provider_scroll = scroll;
                if let Some(offset) = p.provider_scroll.get(&provider) {
                    p.scroll = *offset;
                    p.reveal = false;
                }
            }
        }
    }
}
