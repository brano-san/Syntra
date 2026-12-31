use super::*;
use syntra_core::records::ChatPlacement;

#[derive(Default)]
pub(super) struct Placement {
    order: Vec<SessionId>,
    saved_projects: Option<Vec<ProjectId>>,
    pending_orders: usize,
    pending_unassigned: usize,
    after_recent: bool,
    rows: HashMap<Row, Tween>,
    preview: Option<Preview>,
    settling: Option<Instant>,
}

struct Preview {
    source: Entry,
    x: Tween,
    y: Tween,
    lift: Tween,
}

impl Placement {
    pub(super) fn loaded(sessions: &[StoredSession]) -> Self {
        Self { order: sessions.iter().map(|s| s.meta.id).collect(), ..Default::default() }
    }
}

fn group(chat: &Chat) -> ProjectId {
    if chat.meta.projectless() {
        ProjectId(0)
    } else {
        chat.meta.project
    }
}

const RECENT_LIMIT: usize = 12;

pub(super) fn chat_icon<B: TextBackend>(ui: &mut Ui<'_, B>, art: Rect) {
    let k = art.w / 16.;
    let pt = |x: f32, y: f32| (art.x + x * k, art.y + y * k);
    ui.gfx.dl.polyline(&[pt(4., 11.), pt(2., 11.), pt(1., 10.), pt(1., 3.), pt(2., 2.), pt(14., 2.), pt(15., 3.), pt(15., 10.), pt(14., 11.), pt(8., 11.), pt(4., 14.), pt(4., 11.)], 1.2 * k, ui.palette.secondary);
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Row {
    Heading(Section),
    Unassigned,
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
            Self::Unassigned => Action::Unassigned,
            Self::Project(p) => Action::Expand(p),
            Self::Chat(id) => Action::Reveal(id, None),
            Self::Shortcut(s, id) => Action::Shortcut(s, id),
        }
    }

    fn entry(self) -> Option<Entry> {
        match self {
            Self::Project(id) => Some(Entry::Project(id)),
            Self::Chat(id) => Some(Entry::Chat(id)),
            Self::Shortcut(Section::Pinned, id) => Some(Entry::Pin(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Entry {
    Project(ProjectId),
    Pin(SessionId),
    Chat(SessionId),
    Group(ProjectId),
}

impl Drag {
    pub(super) fn entry(&self) -> Option<Entry> {
        match self.origin {
            Action::Reveal(id, None) | Action::Shortcut(Section::Recent, id) | Action::Working(id) => Some(Entry::Chat(id)),
            Action::Expand(id) => Some(Entry::Project(id)),
            Action::Shortcut(Section::Pinned, id) => Some(Entry::Pin(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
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
        self.placement.order.retain(|s| *s != id);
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
        let mut seen: HashSet<_> = self.placement.order.iter().copied().collect();
        let mut new: Vec<_> = self.chats.values().filter(|c| c.persisted && seen.insert(c.meta.id)).collect();
        new.sort_unstable_by_key(|c| (c.meta.created_ms, c.meta.id));
        self.placement.order.extend(new.into_iter().map(|c| c.meta.id));
        let mut grouped: HashMap<ProjectId, Vec<&Chat>> = HashMap::new();
        let mut titles = HashMap::new();
        let mut duplicates = HashMap::new();
        let lang = self.lang();
        for c in self.placement.order.iter().filter_map(|id| self.chats.get(id)).filter(|c| c.persisted) {
            let project = group(c);
            grouped.entry(project).or_default().push(c);
            let key = (c.meta.created_ms, c.meta.id);
            let first = *titles.entry((project, c.title(lang))).or_insert(key);
            if first != key {
                duplicates.entry(first).or_insert_with(|| vec![first]).push(key);
            }
        }
        self.navigation.title_numbers.clear();
        for mut chats in duplicates.into_values() {
            chats.sort_unstable();
            self.navigation.title_numbers.extend(chats.into_iter().enumerate().map(|(i, (_, id))| (id, i + 1)));
        }
        let mut heading = false;
        let mut isolated = grouped.remove(&ProjectId(0)).unwrap_or_default();
        isolated.retain(|c| c.meta.archived == self.archive);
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
            if !p.collapsed {
                self.sidebar_rows.extend(chats.into_iter().map(|c| Row::Chat(c.meta.id)));
            }
        }
        let temporary = !self.archive && (self.placement.pending_unassigned > 0 || matches!(&self.capture, Some(Capture::Drag(d)) if d.moving && d.origin.drag_session().is_some_and(|id| self.chats.get(&id).is_some_and(|c| !c.meta.projectless()))));
        if temporary && isolated.is_empty() && self.placement.after_recent {
            self.shortcuts(Section::Recent);
            self.sidebar_rows.push(Row::Unassigned);
            return;
        }
        if !isolated.is_empty() || temporary {
            if !heading {
                self.sidebar_rows.push(Row::Heading(Section::Projects));
            }
            if self.archive || self.settings.sidebar.projects_open || temporary {
                self.sidebar_rows.push(Row::Unassigned);
                if self.settings.sidebar.unassigned_open {
                    self.sidebar_rows.extend(isolated.into_iter().map(|c| Row::Chat(c.meta.id)));
                }
            }
        }
        self.shortcuts(Section::Recent);
    }

    fn neighbor(&self, source: Entry, up: bool) -> Option<Entry> {
        match source {
            Entry::Chat(id) => {
                let project = group(self.chats.get(&id)?);
                adjacent(self.placement.order.iter().copied().filter(|s| self.available(*s) && group(&self.chats[s]) == project).map(Entry::Chat), source, up)
            }
            Entry::Group(_) => None,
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
                (_, Entry::Chat(_) | Entry::Group(_), _) => continue,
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
                let before = self.projects.iter().map(|p| p.id).collect();
                if !reorder(&mut self.projects, from, to, after) {
                    return;
                }
                self.placement.saved_projects.get_or_insert(before);
                for (i, p) in self.projects.iter_mut().enumerate() {
                    p.order = i as i64 + 1;
                }
                if !self.effects.iter().any(|e| matches!(e, Effect::OrderProjects(_))) {
                    self.placement.pending_orders += 1;
                }
                self.effects.retain(|e| !matches!(e, Effect::OrderProjects(_)));
                self.effects.push(Effect::OrderProjects(self.projects.iter().map(|p| p.id).collect()));
            }
            (Entry::Chat(id) | Entry::Pin(id), Entry::Group(project)) => self.place_chat(id, project, None),
            (Entry::Chat(id) | Entry::Pin(id), Entry::Chat(other)) => {
                if let Some(chat) = self.chats.get(&other) {
                    self.place_chat(id, group(chat), Some((other, after)));
                }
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

    pub(super) fn place_chat(&mut self, session: SessionId, project: ProjectId, anchor: Option<(SessionId, bool)>) {
        let Some(c) = self.chats.get(&session).filter(|_| self.available(session)) else { return };
        if c.clearing.is_some() {
            self.error(if self.lang().0 { "Дождитесь очистки чата." } else { "Wait for chat clearing to finish." });
            return;
        }
        if project.0 != 0 && !self.projects.iter().any(|p| p.id == project && !p.archived) {
            self.error(if self.lang().0 { "Проект больше недоступен." } else { "This project is no longer available." });
            return;
        }
        if group(c) == project && anchor.is_none_or(|(target, after)| target == session || self.neighbor(Entry::Chat(session), after) == Some(Entry::Chat(target))) {
            return;
        }
        if project.0 == 0 {
            self.placement.pending_unassigned += 1;
        }
        self.effects.push(Effect::PlaceChat(ChatPlacement { session, project, anchor }));
    }

    pub(super) fn end_placement(&mut self, project: ProjectId) {
        if project.0 == 0 {
            self.placement.pending_unassigned = self.placement.pending_unassigned.saturating_sub(1);
            if self.placement.pending_unassigned == 0 {
                self.placement.after_recent = false;
            }
            self.sidebar_dirty = true;
        }
    }

    pub(super) fn chat_placed(&mut self, placement: ChatPlacement) {
        self.end_placement(placement.project);
        let ChatPlacement { session, project, anchor } = placement;
        let Some(c) = self.chats.get_mut(&session).or_else(|| self.deleting.get_mut(&session).map(|d| &mut d.chat)) else { return };
        self.placement.rows.remove(&Row::Chat(session));
        c.meta.project = project;
        if let Some(previous) = &mut c.clearing {
            previous.meta.project = project;
        }
        let order = &mut self.placement.order;
        order.retain(|s| *s != session);
        let at = anchor.and_then(|(id, after)| order.iter().position(|s| *s == id).map(|i| i + usize::from(after))).unwrap_or(order.len());
        order.insert(at, session);
        self.settle_sidebar();
    }

    pub(super) fn projects_saved(&mut self, order: Vec<ProjectId>, success: bool) {
        let Some(saved) = &mut self.placement.saved_projects else { return };
        self.placement.pending_orders = self.placement.pending_orders.saturating_sub(1);
        let latest = self.placement.pending_orders == 0;
        if success {
            *saved = order;
        } else if latest {
            for project in &mut self.projects {
                if let Some(i) = saved.iter().position(|id| *id == project.id) {
                    project.order = i as i64 + 1;
                }
            }
            self.sidebar_dirty = true;
        }
        if latest {
            self.placement.saved_projects = None;
        }
    }

    pub(super) fn sidebar_row_visible(&self, action: &Action) -> bool {
        let (view, h) = self.navigation.sidebar_view;
        self.sidebar_rows.iter().position(|row| row.action() == *action).is_some_and(|i| {
            let y = i as f32 * h - self.side_scroll;
            y + h > 0. && y < view.h
        })
    }

    pub(super) fn show_sidebar_row(&mut self, action: &Action) {
        if let Some(index) = self.sidebar_rows.iter().position(|row| row.action() == *action) {
            self.scroll_to_row(index)
        }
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
                Row::Unassigned => self.settings.sidebar.unassigned_open,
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
            (Entry::Chat(_) | Entry::Pin(_), Row::Project(id)) => (Entry::Group(id), false, index),
            (Entry::Chat(_) | Entry::Pin(_), Row::Unassigned) => (Entry::Group(ProjectId(0)), false, index),
            (Entry::Chat(_) | Entry::Pin(_), Row::Chat(id)) => {
                let after = position.fract() >= 0.5;
                (Entry::Chat(id), after, index + usize::from(after))
            }
            (Entry::Project(_), Row::Project(_) | Row::Chat(_)) => {
                let first = self.sidebar_rows[..=index].iter().rposition(|r| !matches!(r, Row::Chat(_)))?;
                let Row::Project(id) = self.sidebar_rows[first] else { return None };
                let target = Entry::Project(id);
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

    fn dragging_sidebar(&self) -> Option<(Entry, f32, f32)> {
        let Some(Capture::Drag(d)) = &self.capture else { return None };
        let (x, y) = self.pointer.filter(|_| d.moving)?;
        Some((d.entry()?, x, y))
    }

    pub(super) fn prepare_rows(&mut self, range: std::ops::Range<usize>) -> Option<f32> {
        if self.placement.rows.len() > range.len() + 4 || self.placement.rows.len() > 128 {
            self.placement.rows.retain(|row, _| self.sidebar_rows[range.clone()].contains(row));
        }
        let (entry, x, y) = self.dragging_sidebar()?;
        let insertion = self.sidebar_target(entry, x, y)?;
        (!matches!(insertion.target, Entry::Group(_)) && insertion.target != entry).then_some(insertion.y)
    }

    pub(super) fn row_y<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, index: usize, gap: Option<f32>) -> f32 {
        let (view, h) = self.navigation.sidebar_view;
        let y = index as f32 * h;
        let base = view.y - self.side_scroll;
        let distance = gap.map_or(0., |at| if y + base + h * 0.5 < at { -4. } else { 4. });
        let active = self.dragging_sidebar().is_some() || self.placement.settling.is_some_and(|until| ui.now < until);
        let tween = self.placement.rows.entry(self.sidebar_rows[index]).or_insert_with(|| Tween::at(y));
        let offset = tween.step(ui, y + distance * ui.scale, 140, active) - y;
        base + y + offset.clamp(-h * 0.24, h * 0.24).round()
    }

    pub(super) fn start_sidebar(&mut self) {
        self.placement.after_recent = matches!(&self.capture, Some(Capture::Drag(d)) if matches!(d.origin,Action::Shortcut(Section::Recent,_)));
        self.placement.rows.clear();
        self.placement.preview = None;
        self.placement.settling = None;
    }

    pub(super) fn settle_sidebar(&mut self) {
        self.sidebar_dirty = true;
        self.placement.settling = Some(Instant::now() + Duration::from_millis(210));
    }

    pub(super) fn sidebar_preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let moving = self.dragging_sidebar().filter(|(_, x, y)| self.on_side(*x, *y));
        let (view, h) = self.navigation.sidebar_view;
        let k = ui.scale;
        let state = &mut self.placement.preview;
        let (x, y, lift) = if let Some((source, x, y)) = moving {
            if state.as_ref().is_none_or(|s| s.source != source) {
                *state = Some(Preview { source, x: Tween::default(), y: Tween::default(), lift: Tween::default() });
            }
            (x + 12. * k, y + 9. * k, 1.)
        } else if let Some(preview) = state {
            let at = self.sidebar_rows.iter().position(|row| row.entry() == Some(preview.source) || matches!(preview.source,Entry::Chat(id) if row.session()==Some(id)));
            let Some(i) = at else {
                *state = None;
                return;
            };
            (view.x + 32. * k, view.y + i as f32 * h - self.side_scroll, 0.)
        } else {
            return;
        };
        let Some(preview) = state else { return };
        let raised = preview.lift.step(ui, lift, 145, true);
        if moving.is_none() && raised <= 0.01 {
            *state = None;
            return;
        }
        let x = preview.x.step(ui, x, 145, moving.is_none());
        let y = preview.y.step(ui, y, 145, moving.is_none());
        let source = preview.source;
        let name = match source {
            Entry::Chat(id) | Entry::Pin(id) => self.chats.get(&id).map(|c| c.title(self.lang()).into_owned()),
            Entry::Project(id) => self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()),
            Entry::Group(_) => None,
        };
        let Some(name) = name else { return };
        let w = (ui.measure(&name, Style::Control) + 44. * k).clamp(100. * k, 220. * k);
        let r = Rect::new(x.min(self.size.w - w - 4. * k), y.min(self.size.h - h), w, h);
        let p = ui.palette;
        ui.gfx.dl.shadow(r, p.shadow, 7. * k, 12. * raised * k);
        ui.gfx.dl.round_rect(r, p.window, 7. * k);
        ui.gfx.dl.outline(r, p.accent, 7. * k, k);
        let art = Rect::new(r.x + 9. * k, r.y + h * 0.5 - 8. * k, 16. * k, 16. * k);
        if let Entry::Project(id) = source {
            self.icon(ui, id, art)
        } else {
            chat_icon(ui, art)
        }
        ui.label(Rect::new(r.x + 32. * k, r.y, w - 40. * k, h), &name, Style::Control, p.text);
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
        if matches!(insertion.target, Entry::Group(_)) {
            d.line = None;
            let row = Rect::new(view.x + 8. * k, insertion.y, view.w - 16. * k, self.navigation.sidebar_view.1);
            ui.gfx.dl.round_rect(row, ui.palette.accent.alpha(30), 6. * k);
            ui.gfx.dl.outline(row.inset(k, k), ui.palette.accent, 6. * k, k);
            return;
        }
        let target = insertion.y.max(view.y + k).min(view.bottom() - k);
        let animate = d.line.is_some();
        let top = d.line.get_or_insert_with(Tween::default).step(ui, target, 105, animate);
        let color = ui.palette.accent;
        ui.gfx.dl.round_rect(Rect::new(view.x + 14. * k, top - k, view.w - 24. * k, 2. * k), color, k);
        ui.gfx.dl.circle(Rect::new(view.x + 11. * k, top - 3. * k, 6. * k, 6. * k), color);
    }
}
