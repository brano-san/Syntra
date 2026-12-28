use super::*;

const DEAD_ZONE: f64 = 8.;
const SPEED_LIMIT: f64 = 4500.;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pressed,
    Dragging,
    Latched,
}

pub(super) struct AutoScroll {
    pane: PaneId,
    tab: TabId,
    session: SessionId,
    scope: Scope,
    anchor: Point,
    mode: Mode,
    velocity: f64,
    last_tick: Option<Instant>,
}

fn speed(distance: f64) -> f64 {
    let d = (distance.abs() - DEAD_ZONE).max(0.);
    (d * (2. + d * 0.045)).min(SPEED_LIMIT).copysign(distance)
}

impl AutoScroll {
    fn update(&mut self, y: f32, scale: f32) -> bool {
        let velocity = speed(f64::from(y - self.anchor.y) / f64::from(scale));
        if self.velocity == velocity {
            return false;
        }
        if self.mode == Mode::Pressed {
            self.mode = Mode::Dragging;
        }
        if self.velocity * velocity <= 0. {
            self.last_tick = None;
        }
        self.velocity = velocity;
        true
    }

    fn step(&mut self, now: Instant) -> f64 {
        let Some(last) = self.last_tick.replace(now) else { return 0. };
        self.velocity * now.saturating_duration_since(last).as_secs_f64().min(0.05)
    }

    pub(super) fn advance(&mut self, now: Instant, session: SessionId, viewport: Rect, stream: &mut Stream) -> bool {
        if self.session != session || viewport.h <= 0. || !viewport.contains(self.anchor.x, self.anchor.y) || !stream.view.can_autoscroll(self.velocity) {
            return false;
        }
        let delta = self.step(now);
        if delta == 0. {
            return false;
        }
        stream.view.autoscroll_by(delta);
        stream.draw.clear();
        true
    }

    fn paint<B: TextBackend>(&self, ui: &mut Ui<'_, B>) {
        let (k, p) = (ui.scale, ui.palette);
        let Point { x, y } = self.anchor;
        let disk = Rect::new(x - 13. * k, y - 13. * k, 26. * k, 26. * k);
        let dl = &mut ui.gfx.dl;
        dl.shadow(disk, p.shadow, 13. * k, 5. * k);
        dl.circle(disk, p.raised);
        dl.ring(disk, p.secondary, k);
        dl.circle(disk.inset(11. * k, 11. * k), p.text);
        let rows = (4. * k).round().max(1.);
        for dir in [-1., 1.] {
            let color = if self.velocity * f64::from(dir) > 0. { p.accent } else { p.text };
            for i in 0..rows as usize {
                let half = (i as f32 + 0.5) * 4. * k / rows;
                let top = y + dir * (9. * k - i as f32 - 0.5) - 0.5;
                dl.rect(Rect::new(x - half, top, half * 2., 1.), color);
            }
        }
    }
}

impl App {
    pub(super) fn begin_autoscroll(&mut self, pane: PaneId, session: SessionId, x: f32, y: f32, cx: &mut dyn WindowCx) {
        let Some(tab) = self.layout.pane(pane).ok().and_then(|p| p.active).filter(|&t| self.session(t) == Some(session)) else { return };
        let Some(chat) = self.chats.get_mut(&session) else { return };
        let Some(stream) = chat.current_mut().filter(|s| !s.loading) else { return };
        if !stream.view.begin_autoscroll(x - stream.shift, y) {
            return;
        }
        stream.draw.clear();
        self.autoscroll = Some(AutoScroll { pane, tab, session, scope: chat.scope.clone(), anchor: Point { x, y }, mode: Mode::Pressed, velocity: 0., last_tick: None });
        self.pointer = None;
        self.hover = None;
        self.hover_id = None;
        cx.set_cursor(CursorIcon::ResizeVertical);
    }

    pub(super) fn autoscroll_event(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        let Some(scroll) = &mut self.autoscroll else { return false };
        let consume = match *event {
            Event::MouseMove { y, .. } => {
                if scroll.update(y, self.scale) {
                    cx.request_frame();
                }
                return true;
            }
            Event::MouseLeave => {
                if scroll.mode == Mode::Latched && scroll.update(scroll.anchor.y, self.scale) {
                    cx.request_frame();
                }
                return true;
            }
            Event::MouseUp { button: MouseButton::Middle, y, .. } => {
                scroll.update(y, self.scale);
                if scroll.mode != Mode::Dragging {
                    scroll.mode = Mode::Latched;
                    cx.capture_pointer(false);
                    return true;
                }
                true
            }
            Event::MouseDown { .. } | Event::Key { key: Key::Escape, pressed: true, .. } => true,
            Event::CaptureLost | Event::Focus(false) | Event::Visible(false) | Event::CloseRequested | Event::SessionEnding | Event::ScaleChanged(_) | Event::Wheel { .. } => false,
            _ => return false,
        };
        cx.capture_pointer(false);
        self.autoscroll = None;
        cx.set_cursor(CursorIcon::Default);
        cx.request_frame();
        consume
    }

    pub(super) fn validate_autoscroll(&mut self, focused: bool) {
        let Some(scroll) = &self.autoscroll else { return };
        if !focused
            || self.navigation.hidden
            || self.closing
            || self.held.is_some()
            || self.dot_visible()
            || self.gallery.visible()
            || self.popup.is_some()
            || self.stats.open
            || self.drawer
            || self.layout.pane(scroll.pane).ok().and_then(|p| p.active) != Some(scroll.tab)
            || self.session(scroll.tab) != Some(scroll.session)
            || self.chats.get(&scroll.session).is_none_or(|c| c.scope != scroll.scope || c.current().is_none_or(|s| s.loading))
        {
            self.autoscroll = None;
            self.reset_scroll_cursor = true;
        }
    }

    pub(super) fn paint_autoscroll<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some(scroll) = &mut self.autoscroll else { return };
        let Some(stream) = self.chats.get(&scroll.session).and_then(Chat::current) else { return };
        if !matches!(self.surface.at(scroll.anchor.x, scroll.anchor.y), Some((Action::Doc(id), ..)) if id == scroll.session)
            || !stream.bounds.contains(scroll.anchor.x - stream.shift, scroll.anchor.y)
            || stream.view.autoscroll_area().is_none_or(|area| !area.contains(scroll.anchor.x - stream.shift, scroll.anchor.y))
        {
            self.autoscroll = None;
            self.reset_scroll_cursor = true;
            return;
        }
        scroll.paint(ui);
        if stream.view.can_autoscroll(scroll.velocity) {
            ui.animate();
        } else {
            scroll.last_tick = None;
        }
    }
}
