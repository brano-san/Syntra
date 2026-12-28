use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Existing(TabId),
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    Click,
    Place { source: Source, destination: Destination },
}

#[derive(Clone, Copy, Debug)]
pub struct Strip<'a> {
    pub pane: PaneId,
    pub area: Area,
    pub tabs: &'a [Area],
    pub body: Area,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StripGeometry<'a> {
    pub strips: &'a [Strip<'a>],
    pub root_targets: &'a [(Side, Area)],
    pub home: Option<PaneId>,
}

impl StripGeometry<'_> {
    pub fn hit_test(&self, point: Point) -> Option<Destination> {
        self.resolve(point, None, 0.)
    }

    fn resolve(&self, point: Point, previous: Option<Destination>, band: f32) -> Option<Destination> {
        for &(side, area) in self.root_targets {
            if area.contains(point) {
                return Some(Destination::Root { side });
            }
        }
        for strip in self.strips {
            let pane = strip.pane;
            if strip.area.contains(point) {
                let index = strip.tabs.partition_point(|tab| point.x >= tab.x + tab.w * 0.5);
                return Some(Destination::Strip { pane, index });
            }
            if strip.body.contains(point) {
                let Area { x, y, w, h } = strip.body;
                let zones = [(Side::Left, point.x - x, w), (Side::Right, x + w - point.x, w), (Side::Top, point.y - y, h), (Side::Bottom, y + h - point.y, h)];
                let dock = matches!(previous,Some(Destination::Strip{pane:p,..})if p==pane);
                let edge = zones
                    .into_iter()
                    .filter_map(|(side, distance, extent)| {
                        let margin = band.min(extent * 0.08);
                        let distance = if previous == Some(Destination::Edge { pane, side }) {
                            distance - margin
                        } else if dock {
                            distance + margin
                        } else {
                            distance
                        };
                        (distance <= extent * 0.32).then_some((side, distance / extent))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                let join = (self.home != Some(pane)).then_some(Destination::Strip { pane, index: strip.tabs.len() });
                return edge.map(|(side, _)| Destination::Edge { pane, side }).or(join);
            }
        }
        None
    }

    pub fn auto_scroll_velocity(&self, point: Point) -> f32 {
        const MAX_SPEED: f32 = 800.0;
        let Some(strip) = self.strips.iter().find(|strip| strip.area.contains(point)) else { return 0.0 };
        let margin = (strip.area.w * 0.5).min(40.0);
        let x = point.x - strip.area.x;
        let left = (margin - x).max(0.0);
        let right = (margin - (strip.area.w - x)).max(0.0);
        MAX_SPEED * ((right - left) / margin).clamp(-1.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Idle,
    Pressed(Point),
    Dragging(Option<Destination>),
}

#[derive(Debug)]
pub struct TabDrag {
    source: Source,
    phase: Phase,
}

impl TabDrag {
    pub fn source(&self) -> Source {
        self.source
    }

    pub fn new(source: Source) -> Self {
        Self { source, phase: Phase::Idle }
    }

    pub fn press(&mut self, point: Point) {
        self.phase = if point.is_finite() { Phase::Pressed(point) } else { Phase::Idle };
    }

    pub fn moved(&mut self, point: Point, threshold: f32) -> bool {
        if !point.is_finite() || !threshold.is_finite() {
            self.cancel();
            return false;
        }
        match self.phase {
            Phase::Idle => return false,
            Phase::Pressed(start) if (point.x - start.x).hypot(point.y - start.y) <= threshold.max(0.0) => return false,
            Phase::Dragging(_) => return true,
            _ => self.phase = Phase::Dragging(None),
        }
        true
    }

    pub fn target(&mut self, point: Point, geometry: &StripGeometry<'_>) -> Option<Destination> {
        self.target_scaled(point, geometry, 1.)
    }

    pub fn target_scaled(&mut self, point: Point, geometry: &StripGeometry<'_>, scale: f32) -> Option<Destination> {
        let Phase::Dragging(target) = &mut self.phase else { return None };
        *target = geometry.resolve(point, *target, 8. * scale.max(0.));
        *target
    }

    pub fn drop(&mut self) -> Option<Drop> {
        match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Pressed(_) if self.source == Source::New => Some(Drop::Click),
            Phase::Dragging(Some(destination)) => Some(Drop::Place { source: self.source, destination }),
            _ => None,
        }
    }

    pub fn cancel(&mut self) {
        self.phase = Phase::Idle;
    }
}

impl Layout {
    pub fn preview_split(&self, source: Source, destination: Destination, area: Area, minimum: MinSize, divider: f32) -> Result<Area, LayoutError> {
        if matches!(destination, Destination::Strip { .. }) {
            return Err(LayoutError::InvalidGeometry);
        }
        let mut projected = Self { version: self.version, root: self.root.clone(), focused: self.focused, history: Vec::new(), closed: VecDeque::new(), drafts: Vec::new() };
        let tab = projected.apply_drop(Drop::Place { source, destination })?;
        let pane = projected.home(tab).ok_or(LayoutError::UnknownTab(tab))?;
        if self.pane(pane).is_ok() {
            return Err(LayoutError::InvalidGeometry);
        }
        let solved = projected.solve(area, minimum, divider);
        if solved.overflow {
            return Err(LayoutError::InvalidGeometry);
        }
        solved.area(pane).ok_or(LayoutError::UnknownPane(pane))
    }

    pub fn apply_drop(&mut self, action: Drop) -> Result<TabId, LayoutError> {
        match action {
            Drop::Click => self.open_tab(self.focused, self.pane(self.focused)?.tabs.len()),
            Drop::Place { source: Source::New, destination } => self.open_at(destination),
            Drop::Place { source: Source::Existing(id), destination } => {
                self.move_tab(id, destination)?;
                Ok(id)
            }
        }
    }
}
