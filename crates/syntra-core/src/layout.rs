use crate::ids::{PaneId, SessionId, TabId};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

mod tree;
mod geometry;
mod drag;
mod pair;
mod persistence;

pub use geometry::{Area, Divider, MinSize, Point, Solved};
pub use drag::{Drop, Source, Strip, StripGeometry, TabDrag};
pub use pair::PairTarget;
pub use persistence::{LayoutState, TabDraft};

#[cfg(test)]
mod tests;

pub const CLOSED_LIMIT: usize = 32;
pub const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Top | Self::Bottom => Axis::Vertical,
        }
    }

    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Strip { pane: PaneId, index: usize },
    Edge { pane: PaneId, side: Side },
    Root { side: Side },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    UnknownPane(PaneId),
    UnknownTab(TabId),
    UnknownSession(SessionId),
    SessionVisible(TabId),
    InvalidIndex(usize),
    InvalidPath,
    InvalidWeights,
    InvalidGeometry,
    NoNeighbour,
    NothingClosed,
    UnsupportedVersion(u32),
    TooDeep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub session: Option<SessionId>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pane {
    pub id: PaneId,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    pub active: Option<TabId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Pane(Pane),
    Split(Split),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Split {
    pub axis: Axis,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default, deserialize_with = "persistence::weights")]
    pub weights: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedTab {
    pub tab: Tab,
    pub pane: PaneId,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "LayoutState")]
pub struct Layout {
    version: u32,
    #[serde(serialize_with = "persistence::present")]
    root: Node,
    #[serde(serialize_with = "persistence::present")]
    focused: PaneId,
    history: Vec<PaneId>,
    closed: VecDeque<ClosedTab>,
    drafts: Vec<TabDraft>,
}

impl Pane {
    fn insert(&mut self, tab: Tab, index: usize) {
        let boundary = self.tabs.partition_point(|t| t.pinned);
        let index = if tab.pinned { index.min(boundary) } else { index.max(boundary).min(self.tabs.len()) };
        self.tabs.insert(index, tab);
    }

    fn remove(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);
        if self.active == Some(tab.id) {
            self.active = self.tabs.get(index).or_else(|| self.tabs.last()).map(|t| t.id);
        }
        tab
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

impl Layout {
    pub fn new() -> Self {
        let id = PaneId::fresh();
        Self { version: VERSION, root: Node::Pane(Pane { id, tabs: Vec::new(), active: None }), focused: id, history: vec![id], closed: VecDeque::new(), drafts: Vec::new() }
    }

    pub fn root(&self) -> &Node {
        &self.root
    }

    pub fn focused(&self) -> PaneId {
        self.focused
    }

    pub fn focus_history(&self) -> &[PaneId] {
        &self.history
    }

    pub fn closed(&self) -> &VecDeque<ClosedTab> {
        &self.closed
    }

    pub fn pane(&self, id: PaneId) -> Result<&Pane, LayoutError> {
        self.root.find(&|p| p.id == id).ok_or(LayoutError::UnknownPane(id))
    }

    fn pane_mut(&mut self, id: PaneId) -> Result<&mut Pane, LayoutError> {
        match self.root.leaf_mut(id) {
            Some(Node::Pane(p)) => Ok(p),
            _ => Err(LayoutError::UnknownPane(id)),
        }
    }

    pub fn home(&self, id: TabId) -> Option<PaneId> {
        self.locate(id).ok().map(|(pane, _)| pane)
    }

    fn locate(&self, id: TabId) -> Result<(PaneId, usize), LayoutError> {
        self.root.find_map(&|p| p.tabs.iter().position(|t| t.id == id).map(|i| (p.id, i))).ok_or(LayoutError::UnknownTab(id))
    }

    pub fn tab(&self, id: TabId) -> Result<&Tab, LayoutError> {
        self.root.find_map(&|p| p.tabs.iter().find(|t| t.id == id)).ok_or(LayoutError::UnknownTab(id))
    }

    pub fn session_tab(&self, session: SessionId) -> Option<TabId> {
        self.root.find_map(&|p| p.tabs.iter().find(|t| t.session == Some(session)).map(|t| t.id))
    }

    pub fn set_session(&mut self, id: TabId, session: Option<SessionId>) -> Result<(), LayoutError> {
        let (pane, index) = self.locate(id)?;
        if let Some(other) = session.and_then(|s| self.session_tab(s)).filter(|other| *other != id) {
            return Err(LayoutError::SessionVisible(other));
        }
        self.pane_mut(pane)?.tabs[index].session = session;
        Ok(())
    }

    pub fn reveal(&mut self, session: SessionId) -> Result<TabId, LayoutError> {
        let id = self.session_tab(session).ok_or(LayoutError::UnknownSession(session))?;
        self.activate(id)?;
        Ok(id)
    }

    pub fn focus(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        self.pane(pane)?;
        self.focused = pane;
        self.history.retain(|&p| p != pane);
        self.history.push(pane);
        Ok(())
    }

    pub fn focus_previous(&mut self) -> Result<PaneId, LayoutError> {
        let pane = self.history.iter().rev().nth(1).copied().ok_or(LayoutError::NoNeighbour)?;
        self.focus(pane)?;
        Ok(pane)
    }

    pub fn activate(&mut self, id: TabId) -> Result<(), LayoutError> {
        let (pane, _) = self.locate(id)?;
        self.pane_mut(pane)?.active = Some(id);
        self.focus(pane)
    }

    pub fn jump_to_tab(&mut self, index: usize) -> Result<TabId, LayoutError> {
        let pane = self.pane_mut(self.focused)?;
        let tab = pane.tabs.get(index).ok_or(LayoutError::InvalidIndex(index))?;
        pane.active = Some(tab.id);
        Ok(tab.id)
    }

    pub fn cycle_tabs(&mut self, delta: isize) -> Result<TabId, LayoutError> {
        let pane = self.pane(self.focused)?;
        let current = pane.tabs.iter().position(|t| Some(t.id) == pane.active).ok_or(LayoutError::NoNeighbour)?;
        let n = pane.tabs.len();
        self.jump_to_tab((current + delta.rem_euclid(n as isize) as usize) % n)
    }

    pub fn pin(&mut self, id: TabId, pinned: bool) -> Result<(), LayoutError> {
        let (pane, index) = self.locate(id)?;
        let p = self.pane_mut(pane)?;
        if p.tabs[index].pinned != pinned {
            let mut tab = p.tabs.remove(index);
            tab.pinned = pinned;
            let boundary = p.tabs.partition_point(|t| t.pinned);
            p.tabs.insert(boundary, tab);
        }
        Ok(())
    }

    fn remember(&mut self, entry: ClosedTab) {
        if self.closed.len() == CLOSED_LIMIT {
            self.closed.pop_front();
        }
        self.closed.push_back(entry);
    }

    pub fn close_tab(&mut self, id: TabId) -> Result<Tab, LayoutError> {
        let (pane, index) = self.locate(id)?;
        let tab = self.pane_mut(pane)?.remove(index);
        self.remember(ClosedTab { pane, index, tab });
        self.collapse_empty(pane);
        Ok(tab)
    }

    pub fn close_others(&mut self, id: TabId) -> Result<usize, LayoutError> {
        let (pane, keep) = self.locate(id)?;
        let n = self.pane(pane)?.tabs.len();
        for index in (0..n).rev().filter(|&i| i != keep) {
            let tab = self.pane_mut(pane)?.remove(index);
            self.remember(ClosedTab { pane, index, tab });
        }
        self.activate(id)?;
        Ok(n - 1)
    }

    pub fn reopen_closed(&mut self) -> Result<TabId, LayoutError> {
        let &ClosedTab { tab, pane, index } = self.closed.back().ok_or(LayoutError::NothingClosed)?;
        if let Some(existing) = tab.session.and_then(|s| self.session_tab(s)) {
            self.activate(existing)?;
            self.closed.pop_back();
            return Ok(existing);
        }
        let target = if self.pane(pane).is_ok() { pane } else { self.focused };
        self.pane_mut(target)?.insert(tab, index);
        self.closed.pop_back();
        self.activate(tab.id)?;
        Ok(tab.id)
    }

    pub fn open_tab(&mut self, pane: PaneId, index: usize) -> Result<TabId, LayoutError> {
        self.open_at(Destination::Strip { pane, index })
    }

    pub fn split_with_new(&mut self, pane: PaneId, side: Side) -> Result<PaneId, LayoutError> {
        self.open_at(Destination::Edge { pane, side })?;
        Ok(self.focused)
    }

    pub fn open_at(&mut self, destination: Destination) -> Result<TabId, LayoutError> {
        self.insert_tab(destination, None, false)
    }

    pub fn place_session(&mut self, session: SessionId, pinned: bool, destination: Destination) -> Result<TabId, LayoutError> {
        if let Some(tab) = self.session_tab(session) {
            self.move_tab(tab, destination)?;
            return Ok(tab);
        }
        self.insert_tab(destination, Some(session), pinned)
    }

    fn insert_tab(&mut self, destination: Destination, session: Option<SessionId>, pinned: bool) -> Result<TabId, LayoutError> {
        self.validate(destination)?;
        let mut id = TabId::fresh();
        while self.tab(id).is_ok() || self.closed.iter().any(|entry| entry.tab.id == id) {
            id = TabId::fresh();
        }
        self.place(Tab { id, session, pinned }, destination)?;
        Ok(id)
    }

    pub fn move_tab(&mut self, id: TabId, mut destination: Destination) -> Result<PaneId, LayoutError> {
        let (source, old) = self.locate(id)?;
        let single = self.pane(source)?.tabs.len() == 1;
        match &mut destination {
            Destination::Edge { pane, .. } if single && source == *pane => return Ok(source),
            Destination::Root { .. } if single && matches!(self.root, Node::Pane(_)) => return Ok(source),
            _ => {}
        }
        self.validate(destination)?;
        if let Destination::Strip { pane, index } = &mut destination {
            if source == *pane {
                *index -= usize::from(old < *index);
                let tab = self.pane_mut(source)?.remove(old);
                self.place(tab, destination)?;
                return Ok(source);
            }
        }
        let tab = self.pane_mut(source)?.remove(old);
        self.collapse_empty(source);
        self.place(tab, destination)?;
        Ok(self.focused)
    }
}
