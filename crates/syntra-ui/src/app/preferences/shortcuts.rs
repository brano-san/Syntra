use super::*;
use Key::*;

#[cfg(test)]
mod tests;

const CTRL: Mods = Mods::CTRL;
const CTRL_SHIFT: Mods = Mods::CTRL_SHIFT;
const ALT: Mods = Mods { alt: true, ..Mods::NONE };
const PANE: Mods = Mods { alt: true, ..CTRL };

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Chord(Key, Mods);

struct Shortcut {
    id: &'static str,
    label: L,
    default: Chord,
}

const fn shortcut(id: &'static str, label: L, key: Key, mods: Mods) -> Shortcut {
    Shortcut { id, label, default: Chord(key, mods) }
}

const SHORTCUTS: &[Shortcut] = &[
    shortcut("new", L::New, Char('t'), CTRL),
    shortcut("close", L::CloseTab, Char('w'), CTRL),
    shortcut("reopen", L::Reopen, Char('t'), CTRL_SHIFT),
    shortcut("sidebar", L::Sidebar, Char('b'), CTRL),
    shortcut("side_question", L::SideQuestion, Char('b'), CTRL_SHIFT),
    shortcut("search", L::Search, Char('k'), CTRL),
    shortcut("find", L::Find, Char('f'), CTRL),
    shortcut("chat_actions", L::ChatActions, Char('k'), CTRL_SHIFT),
    shortcut("project_actions", L::ProjectActions, Char('p'), CTRL_SHIFT),
    shortcut("composer", L::FocusComposer, Char('l'), CTRL),
    shortcut("latest", L::Latest, End, CTRL),
    shortcut("attach", L::Attach, Char('o'), CTRL),
    shortcut("attention", L::NextAttention, F(8), Mods::NONE),
    shortcut("back", L::Back, Left, ALT),
    shortcut("forward", L::Forward, Right, ALT),
    shortcut("prompt_up", L::Prompts, Up, ALT),
    shortcut("prompt_down", L::Prompts, Down, ALT),
    shortcut("next_tab", L::CycleTabs, Tab, CTRL),
    shortcut("previous_tab", L::CycleTabs, Tab, CTRL_SHIFT),
    shortcut("tab_left", L::Reorder, PageUp, CTRL_SHIFT),
    shortcut("tab_right", L::Reorder, PageDown, CTRL_SHIFT),
    shortcut("split_right", L::SplitRight, Char('d'), CTRL),
    shortcut("split_down", L::SplitDown, Char('d'), CTRL_SHIFT),
    shortcut("split_right_alt", L::SplitRight, Char('\\'), CTRL),
    shortcut("split_down_alt", L::SplitDown, Char('\\'), CTRL_SHIFT),
    shortcut("zoom_pane", L::ZoomPane, Char('m'), CTRL_SHIFT),
    shortcut("focus_left", L::FocusPane, Left, PANE),
    shortcut("focus_right", L::FocusPane, Right, PANE),
    shortcut("focus_up", L::FocusPane, Up, PANE),
    shortcut("focus_down", L::FocusPane, Down, PANE),
    shortcut("move_left", L::MoveTab, Left, CTRL_SHIFT),
    shortcut("move_right", L::MoveTab, Right, CTRL_SHIFT),
    shortcut("move_up", L::MoveTab, Up, CTRL_SHIFT),
    shortcut("move_down", L::MoveTab, Down, CTRL_SHIFT),
    shortcut("tab_1", L::JumpTab, Char('1'), CTRL),
    shortcut("tab_2", L::JumpTab, Char('2'), CTRL),
    shortcut("tab_3", L::JumpTab, Char('3'), CTRL),
    shortcut("tab_4", L::JumpTab, Char('4'), CTRL),
    shortcut("tab_5", L::JumpTab, Char('5'), CTRL),
    shortcut("tab_6", L::JumpTab, Char('6'), CTRL),
    shortcut("tab_7", L::JumpTab, Char('7'), CTRL),
    shortcut("tab_8", L::JumpTab, Char('8'), CTRL),
    shortcut("tab_9", L::JumpTab, Char('9'), CTRL),
];

impl Shortcut {
    fn name(&self, l: Lang) -> String {
        let label = l.t(self.label);
        match (self.label, self.default.0) {
            (L::CycleTabs, _) => match (l.0, self.default.1.shift) {
                (true, true) => "Предыдущая вкладка",
                (true, false) => "Следующая вкладка",
                (false, true) => "Previous tab",
                (false, false) => "Next tab",
            }
            .into(),
            (L::JumpTab, Char(n)) => format!("{label} {n}"),
            (L::Reorder, PageUp) | (L::MoveTab | L::FocusPane, Left) => format!("{label} ←"),
            (L::Reorder, PageDown) | (L::MoveTab | L::FocusPane, Right) => format!("{label} →"),
            (_, Up) => format!("{label} ↑"),
            (_, Down) => format!("{label} ↓"),
            (_, Char('\\')) => format!("{label} · 2"),
            _ => label.into(),
        }
    }
}

impl Chord {
    fn reserved(self) -> Option<L> {
        Some(match self {
            Self(Char('a'), CTRL | CTRL_SHIFT) => L::All,
            Self(Char('c'), CTRL | CTRL_SHIFT) | Self(Insert, CTRL) => L::Copy,
            Self(Char('v'), CTRL | CTRL_SHIFT) | Self(Insert, Mods::SHIFT) => L::Paste,
            Self(Char('x'), CTRL | CTRL_SHIFT) => L::Cut,
            Self(Char('z'), CTRL) => L::Undo,
            Self(Char('y'), CTRL | CTRL_SHIFT) | Self(Char('z'), CTRL_SHIFT) => L::Redo,
            Self(Enter, CTRL) => L::Steer,
            Self(F(1), _) => L::Shortcuts,
            Self(F(6), _) => L::Regions,
            Self(F(10), Mods::SHIFT) | Self(Apps, _) => L::Context,
            Self(Tab, Mods::NONE | Mods::SHIFT) => L::Controls,
            _ => return None,
        })
    }

    fn from_key(key: Key, mods: Mods) -> Self {
        let key = match key {
            Char('|') if mods.ctrl => Char('\\'),
            Char(c) => Char(c.to_ascii_lowercase()),
            other => other,
        };
        Self(key, mods)
    }

    fn text(self) -> String {
        self.format(false)
    }

    fn label(self) -> String {
        self.format(true)
    }

    fn format(self, compact: bool) -> String {
        let mut text = String::new();
        for (on, prefix) in [(self.1.ctrl, "Ctrl+"), (self.1.alt, "Alt+"), (self.1.shift, "Shift+")] {
            if on {
                text.push_str(prefix);
            }
        }
        match self.0 {
            Char(c) => text.push(c.to_ascii_uppercase()),
            F(n) => text.push_str(&format!("F{n}")),
            Left if compact => text.push('←'),
            Right if compact => text.push('→'),
            Up if compact => text.push('↑'),
            Down if compact => text.push('↓'),
            PageUp if compact => text.push_str("PgUp"),
            PageDown if compact => text.push_str("PgDn"),
            other => text.push_str(&format!("{other:?}")),
        }
        text
    }

    fn parse(text: &str) -> Option<Self> {
        let mut key = text;
        let mut mods = Mods::NONE;
        for (flag, prefix) in [(&mut mods.ctrl, "Ctrl+"), (&mut mods.alt, "Alt+"), (&mut mods.shift, "Shift+")] {
            if let Some(rest) = key.strip_prefix(prefix) {
                *flag = true;
                key = rest;
            }
        }
        let k = match key {
            "Tab" => Tab,
            "End" => End,
            "Left" => Left,
            "Right" => Right,
            "Up" => Up,
            "Down" => Down,
            "PageUp" => PageUp,
            "PageDown" => PageDown,
            _ if key.len() == 1 => Char(key.chars().next()?.to_ascii_lowercase()),
            _ => F(key.strip_prefix('F')?.parse().ok()?),
        };
        let chord = Self(k, mods);
        let allowed = match k {
            Char(c) => mods.ctrl && !mods.alt && (c.is_ascii_alphanumeric() || matches!(c, '\\' | ',' | '.' | '/' | '-' | '=')),
            F(2..=24) => !(mods.alt || k == F(10) && mods.shift),
            _ => SHORTCUTS.iter().any(|s| s.default == chord),
        };
        (allowed && chord.reserved().is_none() && chord.text() == text).then_some(chord)
    }
}

fn bindings(settings: &Settings) -> [Chord; SHORTCUTS.len()] {
    let mut keys = std::array::from_fn(|i| {
        let shortcut = &SHORTCUTS[i];
        settings.shortcuts.get(shortcut.id).and_then(|v| Chord::parse(v)).unwrap_or(shortcut.default)
    });
    loop {
        let mut changed = false;
        for (i, s) in SHORTCUTS.iter().enumerate() {
            if keys[i] != s.default && keys.iter().enumerate().any(|(j, k)| i != j && *k == keys[i]) {
                keys[i] = s.default;
                changed = true;
            }
        }
        if !changed {
            return keys;
        }
    }
}

#[derive(Default)]
pub(super) struct Capture {
    recording: Option<usize>,
    warning: Option<(usize, String)>,
}

impl App {
    pub(in crate::app) fn ignore_settings_text(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) && (self.preferences.keys.recording.is_some() || self.preferences.menu.is_some() && self.preferences.font_search.is_none())
    }

    pub(in crate::app) fn shortcut_keys(&self, k: Key, m: Mods) -> Option<(Key, Mods)> {
        if m.ctrl && m.alt && matches!(k, Char(_)) {
            return None;
        }
        if !m.ctrl && !m.alt && !matches!(k, F(_)) {
            return Some((k, m));
        }
        let chord = Chord::from_key(k, m);
        if !self.settings.shortcuts.is_empty() {
            let keys = bindings(&self.settings);
            if let Some(i) = keys.iter().position(|v| *v == chord) {
                let Chord(key, mods) = SHORTCUTS[i].default;
                return Some((key, mods));
            }
            let unshifted = Chord(chord.0, Mods { shift: false, ..m });
            if SHORTCUTS.iter().zip(keys).any(|(s, bound)| s.default != bound && (s.default == chord || k != End && s.default == unshifted)) {
                return None;
            }
        }
        Some((k, m))
    }

    pub(super) fn binding_action(&mut self, s: Setting) {
        self.preferences.keys = Capture::default();
        if let (Setting::Bind(i) | Setting::Reset(i), Some(p)) = (s, self.popup.as_mut()) {
            if let Some(selected) = p.entries.iter().position(|row| row.action == A::Setting(Setting::Bind(i))) {
                p.selected = selected;
                p.reveal = true;
            }
        }
        match s {
            Setting::Bind(i) if i < SHORTCUTS.len() => self.preferences.keys.recording = Some(i),
            Setting::Reset(i) => {
                if let Some(shortcut) = SHORTCUTS.get(i) {
                    self.assign(i, shortcut.default)
                }
            }
            Setting::Defaults => {
                let mut changed = false;
                for shortcut in SHORTCUTS {
                    changed |= self.settings.shortcuts.remove(shortcut.id).is_some();
                }
                if changed {
                    self.save_settings()
                }
            }
            _ => {}
        }
    }

    pub(super) fn capture_binding(&mut self, k: Key, m: Mods, repeat: bool) -> bool {
        let Some(i) = self.preferences.keys.recording else {
            if k == Delete && m == Mods::NONE && !self.preferences.query && self.preferences.menu.is_none() {
                if let Some(A::Setting(Setting::Bind(i))) = self.popup.as_ref().and_then(|p| p.entries.get(p.selected)).map(|item| &item.action) {
                    if !repeat {
                        self.binding_action(Setting::Reset(*i))
                    }
                    return true;
                }
            }
            return false;
        };
        if repeat || k == Other {
            return true;
        }
        if k == Escape && m == Mods::NONE {
            self.preferences.keys = Capture::default();
        } else {
            self.assign(i, Chord::from_key(k, m));
        }
        true
    }

    fn assign(&mut self, i: usize, chord: Chord) {
        let l = self.lang();
        let text = chord.text();
        let capture = &mut self.preferences.keys;
        let keys = bindings(&self.settings);
        let conflict = keys.iter().enumerate().find(|(j, v)| i != *j && **v == chord).map(|(j, _)| SHORTCUTS[j].name(l)).or_else(|| chord.reserved().map(|name| l.t(name).into()));
        if let Some(name) = conflict {
            capture.warning = Some((i, if l.0 { format!("{text} уже назначено для «{name}»") } else { format!("{text} is assigned to “{name}”") }));
            return;
        }
        if Chord::parse(&text) != Some(chord) {
            capture.warning = Some((i, if l.0 { "Недоступно. Попробуйте Ctrl с буквой или F2" } else { "Unavailable. Try Ctrl with a letter or F2" }.into()));
            return;
        }
        *capture = Capture::default();
        let s = &SHORTCUTS[i];
        let changed = if chord == s.default {
            self.settings.shortcuts.remove(s.id).is_some()
        } else if keys[i] != chord {
            self.settings.shortcuts.insert(s.id.into(), text);
            true
        } else {
            false
        };
        if changed {
            self.save_settings()
        }
    }

    pub(in crate::app) fn shortcut_help(&self) -> Vec<Item> {
        let l = self.lang();
        let mut items = vec![Item::new(l.t(L::Shortcuts), A::Disabled).value("F1")];
        for (s, key) in SHORTCUTS.iter().zip(bindings(&self.settings)) {
            items.push(Item::new(s.name(l), A::Disabled).value(&key.label()));
        }
        items
    }

    pub(in crate::app) fn pane_hint(&self, label: L) -> Option<String> {
        let index = SHORTCUTS.iter().position(|s| s.label == label)?;
        Some(if self.settings.shortcuts.is_empty() { SHORTCUTS[index].default } else { bindings(&self.settings)[index] }.label())
    }

    pub(in crate::app) fn close_hint(&self) -> String {
        SHORTCUTS.iter().zip(bindings(&self.settings)).find_map(|(s, key)| (s.id == "close").then(|| key.label())).unwrap_or_default()
    }

    pub(super) fn shortcut_items(&self) -> Vec<Item> {
        let l = self.lang();
        let capture = &self.preferences.keys;
        let mut items = Vec::new();
        for (i, (s, key)) in SHORTCUTS.iter().zip(bindings(&self.settings)).enumerate() {
            let mut item = Item::new(s.name(l), A::Setting(Setting::Bind(i))).value(&key.label());
            if let Some((_, warning)) = capture.warning.as_ref().filter(|(index, _)| *index == i) {
                item.detail = warning.clone();
                if capture.recording == Some(i) {
                    item.detail.push_str(if l.0 { " · Esc для отмены" } else { " · Esc to cancel" });
                }
            } else if capture.recording == Some(i) {
                item.detail = if l.0 { "Нажмите сочетание · Esc для отмены" } else { "Press shortcut · Esc to cancel" }.into();
            }
            if key != s.default {
                if !item.detail.is_empty() {
                    item.detail.push_str(" · ");
                }
                item.detail.push_str(&format!("{} · {}", l.t(L::Default), s.default.label()));
            }
            items.push(item);
        }
        items.push(Item::new(if l.0 { "Все сочетания клавиш" } else { "All keyboard shortcuts" }, A::Setting(Setting::Defaults)).value(if l.0 { "Восстановить" } else { "Restore defaults" }));
        items
    }
}
