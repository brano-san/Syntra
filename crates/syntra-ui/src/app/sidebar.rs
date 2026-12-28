use super::*;

const RECENT_LIMIT: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(super) enum Section {
    Pinned,
    Projects,
    Recent,
}

impl Section {
    pub(super) fn title(self, l: Lang) -> &'static str {
        match (self, l.0) {
            (Self::Pinned, true) => "Закреплённые",
            (Self::Pinned, false) => "Pinned",
            (Self::Projects, _) => l.t(L::Projects),
            (Self::Recent, true) => "Недавние",
            (Self::Recent, false) => "Recent",
        }
    }

    pub(super) fn expanded(self, settings: &Settings) -> bool {
        match self {
            Self::Pinned => settings.sidebar.pinned_open,
            Self::Projects => settings.sidebar.projects_open,
            Self::Recent => settings.sidebar.recent_open,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Row {
    Heading(Section),
    Project(ProjectId),
    Chat(SessionId),
    Shortcut(Section, SessionId),
}

impl Row {
    pub(super) fn session(self) -> Option<SessionId> {
        match self {
            Self::Chat(id) | Self::Shortcut(_, id) => Some(id),
            _ => None,
        }
    }

    fn action(self) -> Action {
        match self {
            Self::Heading(s) => Action::FoldSection(s),
            Self::Project(p) => Action::Expand(p),
            Self::Chat(id) => Action::Reveal(id, None),
            Self::Shortcut(s, id) => Action::Shortcut(s, id),
        }
    }

    fn entry(self) -> Option<Entry> {
        match self {
            Self::Project(id) => Some(Entry::Project(id)),
            Self::Shortcut(Section::Pinned, id) => Some(Entry::Pin(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Entry {
    Project(ProjectId),
    Pin(SessionId),
}

impl Drag {
    pub(super) fn entry(&self) -> Option<Entry> {
        match self.origin {
            Action::Expand(id) => Some(Entry::Project(id)),
            Action::Shortcut(Section::Pinned, id) => Some(Entry::Pin(id)),
            _ => None,
        }
    }
}

pub(super) struct Insertion {
    target: Entry,
    after: bool,
    y: f32,
}

fn adjacent(mut list: impl Iterator<Item = Entry>, source: Entry, up: bool) -> Option<Entry> {
    let mut previous = None;
    while let Some(entry) = list.next() {
        if entry == source {
            return if up { previous } else { list.next() };
        }
        previous = Some(entry);
    }
    None
}

fn reorder<T>(rows: &mut Vec<T>, from: usize, target: usize, after: bool) -> bool {
    let index = target + usize::from(after);
    let index = index - usize::from(from < index);
    if from == index {
        return false;
    }
    let item = rows.remove(from);
    rows.insert(index, item);
    true
}

impl App {
    pub(super) fn restore_sidebar(&mut self) {
        let sidebar = &mut self.settings.sidebar;
        let mut seen = HashSet::new();
        sidebar.history.retain(|id| self.chats.contains_key(id) && seen.insert(*id));
        sidebar.history.truncate(RECENT_LIMIT);
        seen.clear();
        sidebar.pins.retain(|id| self.chats.get(id).is_some_and(|c| c.meta.pinned) && seen.insert(*id));
        let mut legacy: Vec<_> = self.chats.values().filter(|c| c.meta.pinned && !seen.contains(&c.meta.id)).collect();
        legacy.sort_unstable_by_key(|c| (std::cmp::Reverse(c.meta.active_ms), c.meta.id));
        sidebar.pins.extend(legacy.into_iter().map(|c| c.meta.id));
    }

    pub(super) fn forget_chat(&mut self, id: SessionId) {
        let sidebar = &mut self.settings.sidebar;
        let count = sidebar.pins.len() + sidebar.history.len();
        sidebar.pins.retain(|s| *s != id);
        sidebar.history.retain(|s| *s != id);
        if count != sidebar.pins.len() + sidebar.history.len() {
            self.save_settings();
        }
    }

    pub(super) fn remember_opened(&mut self) {
        let Some(id) = self.current().filter(|id| self.chats.get(id).is_some_and(|c| c.persisted && !c.meta.archived)) else { return };
        let sidebar = &mut self.settings.sidebar;
        if !sidebar.recent || sidebar.history.first() == Some(&id) {
            return;
        }
        sidebar.history.retain(|s| *s != id);
        sidebar.history.insert(0, id);
        sidebar.history.truncate(RECENT_LIMIT);
        self.sidebar_dirty = true;
        self.save_settings();
    }

    pub(super) fn fold_section(&mut self, section: Section) {
        let sidebar = &mut self.settings.sidebar;
        let open = match section {
            Section::Pinned => &mut sidebar.pinned_open,
            Section::Projects => &mut sidebar.projects_open,
            Section::Recent => &mut sidebar.recent_open,
        };
        *open = !*open;
        self.sidebar_dirty = true;
        self.save_settings();
    }

    fn available(&self, id: SessionId) -> bool {
        self.chats.get(&id).is_some_and(|c| c.persisted && !c.meta.archived && (c.meta.projectless() || self.projects.iter().any(|p| p.id == c.meta.project && !p.archived)))
    }

    fn shortcuts(&mut self, section: Section) {
        if self.archive {
            return;
        }
        let sidebar = &self.settings.sidebar;
        let ids = match section {
            Section::Pinned => &sidebar.pins,
            Section::Recent if sidebar.recent => &sidebar.history,
            _ => return,
        };
        let mut heading = false;
        for &id in ids {
            if !self.available(id) || section == Section::Recent && self.chats[&id].meta.pinned {
                continue;
            }
            if !heading {
                self.sidebar_rows.push(Row::Heading(section));
                if !section.expanded(&self.settings) {
                    break;
                }
                heading = true;
            }
            self.sidebar_rows.push(Row::Shortcut(section, id));
        }
    }

    pub(super) fn rebuild_sidebar(&mut self) {
        self.sidebar_dirty = false;
        self.sidebar_rows.clear();
        self.navigation.refresh(&self.chats);
        self.attention.projects.clear();
        self.projects.sort_by_key(|p| (p.order, p.id));
        self.shortcuts(Section::Pinned);
        let mut grouped: HashMap<ProjectId, Vec<&Chat>> = HashMap::new();
        for c in self.chats.values().filter(|c| c.persisted) {
            grouped.entry(c.meta.project).or_default().push(c)
        }
        let mut heading = false;
        for p in &self.projects {
            let mut chats = grouped.remove(&p.id).unwrap_or_default();
            chats.retain(|c| (p.archived || c.meta.archived) == self.archive);
            if p.archived != self.archive && chats.is_empty() {
                continue;
            }
            if !heading {
                self.sidebar_rows.push(Row::Heading(Section::Projects));
                heading = true;
            }
            if !self.archive && !self.settings.sidebar.projects_open {
                break;
            }
            self.sidebar_rows.push(Row::Project(p.id));
            if let Some(mark) = chats.iter().filter_map(|c| c.mark()).min() {
                self.attention.projects.insert(p.id, mark);
            }
            if p.collapsed {
                continue;
            }
            chats.sort_unstable_by_key(|c| (std::cmp::Reverse(c.meta.created_ms), c.meta.id));
            self.sidebar_rows.extend(chats.into_iter().map(|c| Row::Chat(c.meta.id)))
        }
        let mut isolated: Vec<_> = grouped.values().flatten().filter(|c| c.meta.projectless() && c.meta.archived == self.archive).collect();
        isolated.sort_unstable_by_key(|c| (std::cmp::Reverse(c.meta.created_ms), c.meta.id));
        self.sidebar_rows.extend(isolated.into_iter().map(|c| Row::Chat(c.meta.id)));
        self.shortcuts(Section::Recent);
    }

    fn neighbor(&self, source: Entry, up: bool) -> Option<Entry> {
        match source {
            Entry::Project(_) => adjacent(self.projects.iter().filter(|p| !p.archived).map(|p| Entry::Project(p.id)), source, up),
            Entry::Pin(_) => adjacent(self.settings.sidebar.pins.iter().filter(|id| self.available(**id)).map(|&id| Entry::Pin(id)), source, up),
        }
    }

    pub(super) fn reorder_items(&self, rows: &mut Vec<Item>, source: Entry) {
        for up in [true, false] {
            if self.neighbor(source, up).is_none() {
                continue;
            }
            let name = match (self.lang().0, source, up) {
                (true, Entry::Project(_), true) => "Переместить проект выше",
                (true, Entry::Project(_), false) => "Переместить проект ниже",
                (false, Entry::Project(_), true) => "Move project up",
                (false, Entry::Project(_), false) => "Move project down",
                (true, Entry::Pin(_), true) => "Выше в закреплённых",
                (true, Entry::Pin(_), false) => "Ниже в закреплённых",
                (false, Entry::Pin(_), true) => "Move pin up",
                (false, Entry::Pin(_), false) => "Move pin down",
            };
            rows.push(Item::new(name, Action::Reorder(source, up)).value(if up { "Shift+↑" } else { "Shift+↓" }));
        }
    }

    pub(super) fn shift_entry(&mut self, source: Entry, up: bool) {
        if let Some(target) = self.neighbor(source, up) {
            self.reorder_entry(source, target, !up);
            self.rebuild_sidebar();
            if let Some(i) = self.sidebar_rows.iter().position(|row| row.entry() == Some(source)) {
                self.scroll_to_row(i);
            }
        }
    }

    fn reorder_entry(&mut self, source: Entry, target: Entry, after: bool) {
        match (source, target) {
            (Entry::Project(id), Entry::Project(other)) => {
                let position = |id| self.projects.iter().position(|p| p.id == id && !p.archived);
                let (Some(from), Some(to)) = (position(id), position(other)) else { return };
                if !reorder(&mut self.projects, from, to, after) {
                    return;
                }
                for (i, p) in self.projects.iter_mut().enumerate() {
                    p.order = i as i64 + 1;
                }
                self.effects.retain(|e| !matches!(e, Effect::OrderProjects(_)));
                self.effects.push(Effect::OrderProjects(self.projects.iter().map(|p| p.id).collect()));
            }
            (Entry::Pin(id), Entry::Pin(other)) if self.available(id) && self.available(other) => {
                let pins = &mut self.settings.sidebar.pins;
                let (Some(from), Some(to)) = (pins.iter().position(|s| *s == id), pins.iter().position(|s| *s == other)) else { return };
                if !reorder(pins, from, to, after) {
                    return;
                }
                self.save_settings();
            }
            _ => return,
        }
        self.sidebar_dirty = true;
    }

    fn scroll_to_row(&mut self, index: usize) {
        let (view, h) = self.navigation.sidebar_view;
        let y = index as f32 * h;
        self.side_scroll = self.side_scroll.min(y).max(y + h - view.h).clamp(0., self.side_max);
    }

    pub(super) fn sidebar_key(&mut self, k: Key, mods: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        if self.focus != Region::Sidebar || self.capture.is_some() {
            return false;
        }
        let Some(i) = self.sidebar_rows.iter().position(|r| self.focused.as_ref() == Some(&r.action())) else { return false };
        let row = self.sidebar_rows[i];
        if mods.ctrl && !mods.alt && !mods.shift && k == Key::Char('p') {
            if let Some(id) = row.session().filter(|id| self.chats.contains_key(id)) {
                if !repeat {
                    self.run(Action::Pin(id, !self.chats[&id].meta.pinned), Rect::default(), cx);
                    if matches!(row, Row::Shortcut(_, _)) {
                        self.focused = Some(Action::FoldSection(if self.settings.sidebar.pins.is_empty() { Section::Projects } else { Section::Pinned }));
                    }
                }
                return true;
            }
        }
        if mods == Mods::NONE && matches!(k, Key::Left | Key::Right) {
            let expanded = match row {
                Row::Heading(s) if !self.archive => s.expanded(&self.settings),
                Row::Project(id) => self.projects.iter().any(|p| p.id == id && !p.collapsed),
                _ => return false,
            };
            if expanded == (k == Key::Left) {
                self.run(row.action(), Rect::default(), cx);
            }
            return true;
        }
        if mods.ctrl || mods.alt || !matches!(k, Key::Up | Key::Down | Key::Home | Key::End) {
            return false;
        }
        let up = k == Key::Up;
        if mods.shift {
            if let Some(entry) = row.entry().filter(|_| !self.archive && matches!(k, Key::Up | Key::Down)) {
                self.shift_entry(entry, up);
            }
            return true;
        }
        let last = self.sidebar_rows.len() - 1;
        let next = match k {
            Key::Home => 0,
            Key::End => last,
            Key::Up => i.saturating_sub(1),
            _ => (i + 1).min(last),
        };
        self.focused = Some(self.sidebar_rows[next].action());
        self.tabbed = true;
        self.scroll_to_row(next);
        true
    }

    pub(super) fn sidebar_target(&self, source: Entry, x: f32, y: f32) -> Option<Insertion> {
        let (view, h) = self.navigation.sidebar_view;
        if !view.contains(x, y) || self.archive || h <= 0. {
            return None;
        }
        let position = (y - view.y + self.side_scroll) / h;
        let index = position.floor() as usize;
        let row = *self.sidebar_rows.get(index)?;
        let (target, after, boundary) = match (source, row) {
            (Entry::Pin(_), Row::Shortcut(Section::Pinned, id)) => {
                let after = position.fract() >= 0.5;
                (Entry::Pin(id), after, index + usize::from(after))
            }
            (Entry::Project(_), Row::Project(_) | Row::Chat(_)) => {
                let (first, target) = self.sidebar_rows[..=index].iter().enumerate().rev().find_map(|(i, row)| row.entry().map(|e| (i, e)))?;
                let after = index != first || position.fract() >= 0.5;
                let end = first + 1 + self.sidebar_rows[first + 1..].iter().take_while(|r| matches!(r, Row::Chat(_))).count();
                (target, after, if after { end } else { first })
            }
            _ => return None,
        };
        Some(Insertion { target, after, y: view.y + boundary as f32 * h - self.side_scroll })
    }

    pub(super) fn drop_sidebar(&mut self, source: Entry, x: f32, y: f32) {
        if let Some(insertion) = self.sidebar_target(source, x, y) {
            self.reorder_entry(source, insertion.target, insertion.after);
        }
    }

    pub(super) fn insertion_line<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some(Capture::Drag(d)) = &self.capture else { return };
        let Some(entry) = d.entry() else { return };
        let Some((x, y)) = self.pointer.filter(|_| d.moving) else { return };
        let (view, _) = self.navigation.sidebar_view;
        let insertion = self.sidebar_target(entry, x, y);
        let Some(Capture::Drag(d)) = &mut self.capture else { return };
        let k = ui.scale;
        if view.contains(x, y) && self.side_max > 0. {
            let margin = 30. * k;
            let velocity = ((y - view.bottom() + margin).max(0.) - (view.y + margin - y).max(0.)) * 14.;
            let dt = d.last_frame.replace(ui.now).map_or(0.016, |old| ui.now.saturating_duration_since(old).as_secs_f32()).min(0.05);
            let scroll = (self.side_scroll + dt * velocity).clamp(0., self.side_max);
            if scroll != self.side_scroll {
                self.side_scroll = scroll;
                ui.animate();
            }
        }
        let Some(insertion) = insertion else {
            d.line = None;
            return;
        };
        let target = insertion.y.max(view.y + k).min(view.bottom() - k);
        let animate = d.line.is_some();
        let top = d.line.get_or_insert_with(Tween::default).step(ui, target, 105, animate);
        let color = ui.palette.accent;
        ui.gfx.dl.round_rect(Rect::new(view.x + 14. * k, top - k, view.w - 24. * k, 2. * k), color, k);
        ui.gfx.dl.circle(Rect::new(view.x + 11. * k, top - 3. * k, 6. * k, 6. * k), color);
    }
}
