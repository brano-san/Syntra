use super::*;
use syntra_core::layout::Pane;

const FRAME: Duration = Duration::from_millis(16);
const SIDEBAR: u64 = 185;
const TABS: u64 = 155;
const SELECTION: u64 = 135;
const HOVER: u64 = 95;
const REVEAL: u64 = 115;

fn progress<B: TextBackend>(ui: &mut Ui<'_, B>, since: Instant, ms: u64) -> f32 {
    let elapsed = ui.now.saturating_duration_since(since);
    let span = Duration::from_millis(ms);
    if !ui.animate || elapsed >= span {
        return 1.;
    }
    ui.wake_in(FRAME.min(span - elapsed));
    1. - (1. - elapsed.as_secs_f32() / span.as_secs_f32()).powi(3)
}

#[derive(Default)]
struct Tween {
    shown: f32,
    target: f32,
    start: Option<(Instant, f32)>,
}
impl Tween {
    fn at(value: f32) -> Self {
        Self { shown: value, target: value, start: None }
    }

    fn step<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, target: f32, ms: u64, animate: bool) -> f32 {
        if !animate || !ui.animate {
            *self = Self::at(target);
        } else if target != self.target {
            self.target = target;
            self.start = (self.shown != target).then_some((ui.now, self.shown));
        }
        if let Some((since, from)) = self.start {
            let t = progress(ui, since, ms);
            if t >= 1. {
                *self = Self::at(target)
            } else {
                self.shown = from + (target - from) * t
            }
        }
        self.shown
    }
}

#[derive(Default)]
pub(super) struct Transitions {
    viewport: Option<(Rect, f32)>,
    toggle: bool,
    drawer: bool,
    side: Tween,
    working: Option<Tween>,
    projects: HashMap<ProjectId, Tween>,
    popup: Option<(u64, Instant)>,
    toast: Option<(Instant, Instant)>,
}

impl Transitions {
    pub(super) fn toggle_sidebar(&mut self) {
        self.toggle = true;
    }

    pub(super) fn side_width(&self) -> f32 {
        if self.side.start.is_some() {
            self.side.shown.round()
        } else {
            self.side.shown
        }
    }

    pub(super) fn sidebar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, size: Rect, width: f32, drawer: bool, resizing: bool) -> f32 {
        let viewport = (size, ui.scale);
        let same = self.viewport.replace(viewport) == Some(viewport);
        let animate = self.toggle || self.drawer != drawer || self.side.target == width;
        self.toggle = false;
        self.drawer = drawer;
        self.side.step(ui, width, SIDEBAR, same && !resizing && animate);
        if self.side.shown <= 0. {
            self.working = None;
            self.projects.clear();
        }
        self.side_width()
    }

    pub(super) fn document(&self, before: Rect, viewport: Rect) -> (Rect, f32) {
        if self.side.start.is_none() || self.drawer || before.w <= 0. || before.y != viewport.y {
            return (viewport, 0.);
        }
        let shift = (viewport.x - before.x + (viewport.w - before.w) / 2.).round();
        (Rect { h: viewport.h, ..before }, shift)
    }

    pub(super) fn working<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, open: bool) -> f32 {
        let target = f32::from(open);
        self.working.get_or_insert_with(|| Tween::at(target)).step(ui, target, TABS, true)
    }

    pub(super) fn retain_projects(&mut self, rows: &[(ProjectId, Option<SessionId>)]) {
        self.projects.retain(|id, _| rows.contains(&(*id, None)));
    }

    pub(super) fn project<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, project: &Project) -> f32 {
        let target = if project.collapsed { 0. } else { 90. };
        self.projects.entry(project.id).or_insert_with(|| Tween::at(target)).step(ui, target, REVEAL, true)
    }

    pub(super) fn popup<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, key: u64, first: usize) {
        if self.popup.is_none_or(|(id, _)| id != key) {
            self.popup = Some((key, ui.now));
        }
        if let Some((_, since)) = self.popup {
            let t = progress(ui, since, REVEAL);
            ui.gfx.dl.fade(first, 0.55 + 0.45 * t);
        }
    }

    pub(super) fn toast<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, until: Instant) -> (f32, f32) {
        if self.toast.is_none_or(|(end, _)| end != until) {
            self.toast = Some((until, ui.now));
        }
        let entry = self.toast.map_or(1., |(_, since)| progress(ui, since, REVEAL));
        let exit = if let Some(since) = until.checked_sub(Duration::from_millis(150)).filter(|_| ui.animate) {
            if ui.now < since {
                ui.wake_in(since - ui.now);
                0.
            } else {
                progress(ui, since, 150)
            }
        } else {
            0.
        };
        let opacity = entry * (1. - exit);
        ((10. * ui.scale * (1. - opacity)).round(), opacity)
    }
}

pub(super) fn document_event(event: &Event, shift: f32) -> Option<Event> {
    if shift == 0. {
        return None;
    }
    Some(match *event {
        Event::MouseMove { x, y, mods } => Event::MouseMove { x: x - shift, y, mods },
        Event::MouseDown { x, y, button, clicks, mods } => Event::MouseDown { x: x - shift, y, button, clicks, mods },
        Event::MouseUp { x, y, button, mods } => Event::MouseUp { x: x - shift, y, button, mods },
        Event::Wheel { x, y, dx, dy, precise, mods } => Event::Wheel { x: x - shift, y, dx, dy, precise, mods },
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Feedback {
    hovers: Vec<(Rect, Tween, bool)>,
}
impl Feedback {
    pub(super) fn begin(&mut self) {
        self.hovers.retain_mut(|(_, tween, seen)| std::mem::take(seen) && (tween.target > 0. || tween.shown > 0.));
    }

    pub(super) fn hover<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, hot: bool) -> Option<Color> {
        let color = ui.palette.hover;
        if !ui.animate {
            return hot.then_some(color);
        }
        let index = if let Some(i) = self.hovers.iter().position(|(rect, ..)| *rect == r) {
            i
        } else if hot {
            if self.hovers.len() == 6 {
                self.hovers.remove(0);
            }
            self.hovers.push((r, Tween::default(), true));
            self.hovers.len() - 1
        } else {
            return None;
        };
        let (_, tween, seen) = &mut self.hovers[index];
        *seen = true;
        let alpha = tween.step(ui, f32::from(hot), HOVER, true);
        (alpha > 0.).then(|| color.alpha((alpha * 255.).round() as u8))
    }
}

#[derive(Default)]
pub(super) struct StripMotion {
    slots: Vec<Slot>,
    offset: Tween,
    selection: Tween,
    active: Option<TabId>,
    viewport: f32,
}
struct Slot {
    id: TabId,
    width: Tween,
    leaving: bool,
}

impl StripMotion {
    fn sync_slots(&mut self, pane: &Pane, width: f32, animate: bool, scale: f32) {
        if self.slots.iter().filter(|s| !s.leaving).map(|s| s.id).eq(pane.tabs.iter().map(|t| t.id)) {
            return;
        }
        let mut previous: HashMap<_, _> = self.slots.drain(..).enumerate().map(|(i, slot)| (slot.id, (i, slot))).collect();
        for tab in &pane.tabs {
            let width = previous.remove(&tab.id).map_or_else(|| Tween::at(if animate { width.min(64. * scale) } else { width }), |(_, old)| old.width);
            self.slots.push(Slot { id: tab.id, width, leaving: false });
        }
        if animate {
            if let Some((index, mut slot)) = previous.into_values().filter(|(_, s)| !s.leaving).min_by_key(|(index, _)| *index) {
                slot.leaving = true;
                self.slots.insert(index.min(self.slots.len()), slot);
            }
        }
    }
}

impl Rail {
    pub(super) fn animate<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pane: &Pane, viewport: Rect, width: f32, dragging: bool, surface: &mut Surface) -> (Option<Rect>, f32) {
        let motion = &mut self.motion;
        let k = ui.scale;
        let animate = ui.animate && !dragging && motion.viewport == self.strip.w;
        motion.viewport = self.strip.w;
        motion.sync_slots(pane, width, animate, k);
        let offset = motion.offset.step(ui, self.offset, SELECTION, animate);
        let mut x = viewport.x - offset;
        let mut selected = None;
        let mut moving = false;
        self.tabs.clear();
        for slot in &mut motion.slots {
            let w = slot.width.step(ui, if slot.leaving { 0. } else { width }, TABS, animate);
            let w = if slot.width.start.is_some() { w.round() } else { w };
            moving |= slot.width.start.is_some();
            let tile = Rect::new(x, viewport.y, w, viewport.h);
            if slot.leaving {
                if w > 4. * k {
                    let alpha = (w / width).clamp(0., 1.);
                    ui.gfx.dl.round_rect(tile.inset(2. * k, 3. * k), ui.palette.pressed.alpha((alpha * 220.) as u8), 6. * k);
                    surface.hits.add(tile, CursorIcon::Default, surface.actions.len());
                    surface.actions.push((surface.parent, Action::Disabled, Region::Tabs));
                }
            } else {
                if Some(slot.id) == pane.active {
                    selected = Some(tile);
                }
                self.tabs.push(area(tile));
            }
            x += w;
        }
        motion.slots.retain(|s| !s.leaving || s.width.shown > 0.);
        if let Some(tile) = &mut selected {
            let follow = animate && !moving && motion.active.is_some();
            let left = motion.selection.step(ui, tile.x + offset - viewport.x, SELECTION, follow);
            tile.x = viewport.x + left - offset;
        }
        motion.active = pane.active;
        (selected, (x + offset).min(viewport.right()))
    }
}
