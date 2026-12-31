use super::*;
use hashbrown::HashSet;

pub(super) fn present<T: Serialize, S: serde::Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_some(value)
}

pub(super) fn weights<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<f32>, D::Error> {
    if !deserializer.is_human_readable() {
        return Vec::<f32>::deserialize(deserializer);
    }
    let raw = Vec::<Option<f32>>::deserialize(deserializer)?;
    Ok(raw.into_iter().flatten().collect())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabDraft {
    #[serde(default)]
    pub login: Option<u64>,
    pub tab: TabId,
    pub provider: crate::event::ProviderKind,
    pub target: crate::target::Target,
    pub settings: crate::command::ProviderSettings,
    pub inherited_access: bool,
    pub inherited_model: bool,
    pub draft: crate::records::Draft,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutState {
    pub version: u32,
    pub root: Option<Node>,
    pub focused: Option<PaneId>,
    pub history: Vec<PaneId>,
    pub closed: VecDeque<ClosedTab>,
    pub drafts: Vec<TabDraft>,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self { version: VERSION, root: None, focused: None, history: Vec::new(), closed: VecDeque::new(), drafts: Vec::new() }
    }
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::phrase;
        f.write_str(match self {
            Self::UnknownPane(_) => phrase!("This pane was closed. Select an open pane.", "Панель закрыта. Выберите открытую панель."),
            Self::UnknownTab(_) => phrase!("This tab is no longer open. Reopen the chat.", "Вкладка закрыта. Снова откройте чат."),
            Self::UnknownSession(_) => phrase!("The chat is no longer available. Choose a chat from history.", "Чат больше недоступен. Выберите чат из истории."),
            Self::SessionVisible(_) => phrase!("This chat is already open. Switch to its tab.", "Чат уже открыт. Перейдите на его вкладку."),
            Self::InvalidIndex(_) | Self::InvalidPath => phrase!("The layout changed. Select the destination again.", "Расположение панелей изменилось. Снова выберите место для вкладки."),
            Self::InvalidWeights => phrase!("The saved pane proportions are invalid. Resize the panes.", "Сохранённые пропорции панелей неверны. Измените размеры панелей."),
            Self::InvalidGeometry => phrase!("The panes do not fit. Enlarge the window or close a pane.", "Панели не помещаются. Увеличьте окно или закройте одну из панелей."),
            Self::NoNeighbour => phrase!("No pane in that direction. Choose another direction.", "В этой стороне нет панели. Выберите другое направление."),
            Self::NothingClosed => phrase!("No closed tabs to reopen. Choose a chat from history.", "Нет закрытых вкладок. Выберите чат из истории."),
            Self::UnsupportedVersion(_) => phrase!("The saved layout uses another format. Update Syntra.", "Формат сохранённой раскладки не поддерживается. Обновите Syntra."),
            Self::TooDeep => phrase!("Too many nested splits. Close a pane before splitting again.", "Слишком много вложенных панелей. Закройте одну из них перед новым разделением."),
        })
    }
}

impl std::error::Error for LayoutError {}

impl TryFrom<LayoutState> for Layout {
    type Error = LayoutError;

    fn try_from(state: LayoutState) -> Result<Self, Self::Error> {
        Self::restore(state, |_| true)
    }
}

#[derive(Default)]
struct Repair {
    panes: HashSet<PaneId>,
    tabs: HashSet<TabId>,
    sessions: HashSet<SessionId>,
    order: Vec<PaneId>,
}

impl Repair {
    fn tab(&mut self, tab: &mut Tab, known: &mut impl FnMut(SessionId) -> bool) {
        while !self.tabs.insert(tab.id) {
            tab.id = TabId::fresh();
        }
        tab.session = tab.session.filter(|&s| known(s));
    }

    fn visit(&mut self, node: &mut Node, depth: usize, known: &mut impl FnMut(SessionId) -> bool) -> Result<(), LayoutError> {
        if depth > tree::MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        match node {
            Node::Split(s) => {
                for child in &mut s.children {
                    self.visit(child, depth + 1, known)?;
                }
            }
            Node::Pane(p) => {
                while !self.panes.insert(p.id) {
                    p.id = PaneId::fresh();
                }
                self.order.push(p.id);
                let mut active = None;
                for tab in &mut p.tabs {
                    let was_active = p.active == Some(tab.id);
                    self.tab(tab, known);
                    tab.session = tab.session.filter(|&s| self.sessions.insert(s));
                    if was_active && active.is_none() {
                        active = Some(tab.id);
                    }
                }
                p.tabs.sort_by_key(|t| !t.pinned);
                p.active = active.or_else(|| p.tabs.first().map(|t| t.id));
            }
        }
        Ok(())
    }
}

impl Layout {
    pub fn restore(state: LayoutState, mut known: impl FnMut(SessionId) -> bool) -> Result<Self, LayoutError> {
        let LayoutState { version, root, focused, history, mut closed, drafts } = state;
        if version != VERSION {
            return Err(LayoutError::UnsupportedVersion(version));
        }
        let mut repair = Repair::default();
        let mut layout = Self::new();
        if let Some(mut root) = root {
            repair.visit(&mut root, 0, &mut known)?;
            if root.compact() || matches!(root, Node::Pane(_)) {
                layout.root = root;
                layout.history.clear();
                let mut seen = HashSet::new();
                for id in history.into_iter().rev().chain(repair.order.iter().rev().copied()) {
                    if layout.pane(id).is_ok() && seen.insert(id) {
                        layout.history.push(id);
                    }
                }
                layout.history.reverse();
                if let Some(id) = focused.filter(|&id| seen.contains(&id)).or_else(|| layout.history.last().copied()) {
                    layout.focus(id)?;
                }
            }
        }
        closed.drain(..closed.len().saturating_sub(CLOSED_LIMIT));
        for mut entry in closed {
            repair.tab(&mut entry.tab, &mut known);
            layout.remember(entry);
        }
        layout.set_drafts(drafts);
        Ok(layout)
    }

    pub fn set_drafts(&mut self, drafts: Vec<TabDraft>) {
        if drafts.is_empty() {
            self.drafts.clear();
            return;
        }
        let mut blank: HashSet<_> = self.history.iter().filter_map(|&id| self.pane(id).ok()).flat_map(|pane| &pane.tabs).chain(self.closed.iter().map(|entry| &entry.tab)).filter(|tab| tab.session.is_none()).map(|tab| tab.id).collect();
        self.drafts = drafts.into_iter().filter(|entry| (!entry.draft.text.is_empty() || !entry.draft.attachments.is_empty()) && blank.remove(&entry.tab)).collect();
    }

    pub fn drafts_only(self) -> Self {
        let mut layout = Self::new();
        if self.drafts.is_empty() {
            return layout;
        }
        let keep: HashSet<_> = self.drafts.iter().map(|d| d.tab).collect();
        if let Node::Pane(pane) = &mut layout.root {
            for source in self.history.iter().filter_map(|&id| self.pane(id).ok()) {
                for &tab in source.tabs.iter().filter(|t| keep.contains(&t.id)) {
                    pane.insert(tab, pane.tabs.len());
                    if pane.active.is_none() || source.active == Some(tab.id) {
                        pane.active = Some(tab.id);
                    }
                }
            }
        }
        for entry in self.closed.into_iter().filter(|e| keep.contains(&e.tab.id)) {
            layout.remember(ClosedTab { pane: layout.focused, ..entry });
        }
        layout.drafts = self.drafts;
        layout
    }

    pub fn drafts(&self) -> &[TabDraft] {
        &self.drafts
    }

    pub fn take_drafts(&mut self) -> Vec<TabDraft> {
        std::mem::take(&mut self.drafts)
    }
}
