use super::*;
use syntra_core::layout::LayoutError;

impl Action {
    pub(super) fn drag_session(&self) -> Option<SessionId> {
        match *self {
            Self::Reveal(id, None) | Self::Shortcut(_, id) | Self::Working(id) => Some(id),
            _ => None,
        }
    }
}

fn preview(layout: &Layout, source: Source, dest: Destination, space: Area, k: f32) -> Option<Area> {
    let min = MinSize { w: MIN.w * k, h: MIN.h * k };
    layout.preview_split(source, dest, space, min, k).ok().or_else(|| {
        if space.x <= 0. {
            return None;
        }
        layout.preview_split(source, dest, Area { x: 0., w: space.x + space.w, ..space }, min, k).ok()
    })
}

impl App {
    pub(super) fn can_split(&self, source: Source, pane: PaneId, side: Side) -> bool {
        let k = self.scale;
        preview(&self.layout, source, Destination::Edge { pane, side }, self.space, k).is_some()
    }

    pub(super) fn allow_split(&mut self, source: Source, pane: PaneId, side: Side) -> bool {
        if self.size == Rect::default() || self.can_split(source, pane, side) {
            return true;
        }
        self.error(LayoutError::InvalidGeometry.to_string());
        false
    }

    fn drag_source(&self, origin: &Action) -> Source {
        let tab = match *origin {
            Action::Tab(tab) => Some(tab),
            _ => origin.drag_session().and_then(|id| self.layout.session_tab(id)),
        };
        tab.map_or(Source::New, Source::Existing)
    }

    pub(super) fn begin_drag(&mut self, origin: Action, x: f32, y: f32) {
        let mut tab = TabDrag::new(self.drag_source(&origin));
        tab.press(Point { x, y });
        self.capture = Some(Capture::Drag(Box::new(Drag { tab, origin, moving: false, dest: None, pair: None, needs_frame: false, unavailable: false, preview: None, line: None, last_frame: None })));
    }

    pub(super) fn drag_target(&mut self, p: Point) -> f32 {
        let over_sidebar = self.on_side(p.x, p.y);
        let Some(Capture::Drag(d)) = &mut self.capture else { return 0. };
        d.preview = None;
        d.unavailable = false;
        if d.needs_frame || over_sidebar || self.stats.open || !self.space.contains(p) || matches!(d.origin, Action::Expand(_)) {
            d.dest = None;
            d.pair = None;
            return 0.;
        }
        let source = d.tab.source();
        let k = self.scale;
        let strips: Vec<_> = self
            .solved
            .panes
            .iter()
            .filter_map(|&(pane, visible)| {
                let r = self.rails.get(&pane)?;
                let clip = |bounds| area(overlap(rect(bounds), rect(visible)));
                Some(Strip { pane, area: clip(r.strip), body: clip(r.body), tabs: &r.tabs })
            })
            .collect();
        let over_strip = strips.iter().any(|strip| strip.area.contains(p));
        let previous = d.pair.take();
        if !over_strip {
            if let Some(pair) = self.solved.pair_target(p, k, previous) {
                let min = MinSize { w: MIN.w * k, h: MIN.h * k };
                if let Ok((_, _, bounds)) = self.layout.propose_pair(source, pair, self.space, min, k) {
                    d.pair = Some(pair);
                    d.dest = None;
                    d.preview = Some(bounds);
                    return 0.;
                }
            }
        }
        let home = if let Action::Tab(t) = d.origin { self.layout.home(t) } else { None };
        let outer = outer_targets(self.space, k);
        let root_targets = if strips.len() > 1 && !over_strip { &outer[..] } else { &[] };
        let geometry = StripGeometry { strips: &strips, root_targets, home };
        d.dest = d.tab.target_scaled(p, &geometry, k).or_else(|| {
            let divider = self.solved.dividers.iter().find(|divider| divider.area.contains(p))?;
            let (point, side) = match divider.axis {
                Axis::Horizontal => (Point { x: divider.area.x - 0.5, ..p }, Side::Right),
                Axis::Vertical => (Point { y: divider.area.y - 0.5, ..p }, Side::Bottom),
            };
            let &(pane, _) = self.solved.panes.iter().find(|(_, area)| area.contains(point))?;
            Some(Destination::Edge { pane, side })
        });
        match d.dest {
            Some(dest @ (Destination::Edge { .. } | Destination::Root { .. })) => {
                d.preview = preview(&self.layout, source, dest, self.space, k);
                d.unavailable = d.preview.is_none();
            }
            Some(Destination::Strip { pane, ref mut index }) => {
                if let Ok(target) = self.layout.pane(pane) {
                    let pinned = match source {
                        Source::Existing(tab) => {
                            if self.rails.get(&pane).is_some_and(|r| r.body.contains(p)) {
                                if let Some(position) = target.tabs.iter().position(|t| t.id == tab) {
                                    *index = position;
                                }
                            }
                            self.layout.tab(tab).is_ok_and(|t| t.pinned)
                        }
                        Source::New => d.origin.drag_session().and_then(|id| self.chats.get(&id)).is_some_and(|c| c.meta.pinned),
                    };
                    let boundary = target.tabs.partition_point(|t| t.pinned);
                    *index = if pinned { (*index).min(boundary) } else { (*index).max(boundary) };
                }
            }
            None => {}
        }
        geometry.auto_scroll_velocity(p)
    }

    pub(super) fn finish_drag(&mut self, d: Drag, x: f32, y: f32, cx: &mut dyn WindowCx) {
        if !d.moving {
            if self.surface.at(x, y).is_some_and(|h| h.0 == d.origin) {
                self.run(d.origin, Rect::default(), cx);
            }
            return;
        }
        if self.on_side(x, y) {
            if let Some(source) = d.entry() {
                self.drop_sidebar(source, x, y);
            }
            return;
        }
        if d.unavailable || d.needs_frame || self.drag_source(&d.origin) != d.tab.source() {
            return;
        }
        if let Action::NewIn(project, workspace) = d.origin {
            if !self.projects.iter().any(|p| p.id == project && !p.archived && p.workspaces.iter().any(|w| w.id == workspace)) {
                return;
            }
        }
        let old = self.active();
        let mut blank = None;
        if let Some(pair) = d.pair {
            let k = self.scale;
            let min = MinSize { w: MIN.w * k, h: MIN.h * k };
            let current = self.layout.solve(self.space, min, k);
            if current.pair_target(Point { x, y }, k, Some(pair)) != Some(pair) {
                return;
            }
            let Ok((mut layout, tab, area)) = self.layout.propose_pair(d.tab.source(), pair, self.space, min, k) else { return };
            if d.preview != Some(area) {
                return;
            }
            if let Some(id) = d.origin.drag_session() {
                let Some(chat) = self.chats.get(&id).filter(|c| c.persisted) else { return };
                if layout.set_session(tab, Some(id)).is_err() || layout.pin(tab, chat.meta.pinned).is_err() {
                    return;
                }
            } else if d.tab.source() == Source::New {
                let pane = if self.layout.focused() == pair.right { pair.right } else { pair.left };
                let previous = self.layout.pane(pane).ok().and_then(|p| p.active).and_then(|tab| self.session(tab));
                blank = Some((previous, tab));
            }
            self.layout = layout;
        } else if let Some(destination) = d.dest {
            if let Some(id) = d.origin.drag_session() {
                let Some(chat) = self.chats.get(&id).filter(|c| c.persisted) else { return };
                if self.layout.place_session(id, chat.meta.pinned, destination).is_err() {
                    return;
                }
            } else if let Action::Tab(tab) = d.origin {
                if self.layout.move_tab(tab, destination).is_err() {
                    return;
                }
            } else {
                let pane = match destination {
                    Destination::Strip { pane, .. } | Destination::Edge { pane, .. } => pane,
                    Destination::Root { .. } => self.solved.panes.iter().find(|(_, area)| area.contains(Point { x, y })).map_or(self.layout.focused(), |p| p.0),
                };
                let previous = self.layout.pane(pane).ok().and_then(|p| p.active).and_then(|tab| self.session(tab));
                let Ok(tab) = self.layout.open_at(destination) else { return };
                blank = Some((previous, tab));
            }
        } else {
            return;
        }
        if let Some((previous, tab)) = blank {
            let id = self.blank(tab, previous.or_else(|| old.and_then(|t| self.session(t))));
            if let Action::NewIn(project, workspace) = d.origin {
                self.choose(id, Choice::Workspace(project, workspace));
            }
        }
        self.drawer = false;
        self.changed_layout(old);
    }
}

fn outer_targets(Area { x, y, w, h }: Area, scale: f32) -> [(Side, Area); 4] {
    let band = 7. * scale;
    [(Side::Left, Area { x, y, w: band, h }), (Side::Right, Area { x: x + w - band, y, w: band, h }), (Side::Top, Area { x, y: y + 34. * scale, w, h: band }), (Side::Bottom, Area { x, y: y + h - band, w, h: band })]
}
