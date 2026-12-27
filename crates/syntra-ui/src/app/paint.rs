use super::*;
use std::hash::{Hash, Hasher, DefaultHasher};
pub(super) fn center<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, text: &str, role: Style, color: Color) {
    let w = ui.measure(text, role);
    ui.label(Rect::new(r.x + (r.w - w).max(0.) * 0.5, r.y, r.w, r.h), text, role, color);
}
pub(super) fn toggle<B: TextBackend>(ui: &mut Ui<'_, B>, button: Rect, on: bool) {
    let (k, p) = (ui.scale, ui.palette);
    let pill = Rect::new(button.right() - 38. * k, button.y + button.h / 2. - 10. * k, 38. * k, 20. * k);
    ui.gfx.dl.round_rect(pill, if on { p.accent } else { p.track }, 10. * k);
    if !on {
        ui.gfx.dl.outline(pill, p.neutral, 10. * k, k)
    }
    ui.gfx.dl.circle(Rect::new(pill.x + if on { 21. } else { 3. } * k, pill.y + 3. * k, 14. * k, 14. * k), if on { p.on_accent } else { p.secondary });
}
impl Surface {
    fn begin_tree(&mut self) {
        self.node_names.extend(self.tree.nodes.drain(..).take(512).map(|mut n| {
            if n.name.capacity() > 4096 {
                return String::new();
            }
            n.name.clear();
            n.name
        }));
        self.tree.focus = None;
    }

    pub(super) fn node_name(&mut self, name: &str) -> String {
        let mut buffer = self.node_names.get_mut(self.tree.nodes.len()).map(std::mem::take).unwrap_or_default();
        buffer.push_str(name);
        buffer
    }

    pub(super) fn node(&mut self, id: u64, parent: Option<u64>, role: Role, name: &str, bounds: Rect) {
        let name = self.node_name(name);
        self.tree.nodes.push(Node::new(id, parent, role, name, bounds));
    }

    pub(super) fn clip(&mut self, clip: Option<Rect>) {
        self.clip = clip;
        self.hits.set_clip(clip)
    }
    pub(super) fn group(&mut self, role: Role, name: &str, r: Rect, region: Region, key: u64) {
        let parent = if role == Role::TabList { self.parent } else { 1 };
        self.parent = key;
        self.region = Some(region);
        self.node(key, Some(parent), role, name, r)
    }
    pub(super) fn put(&mut self, r: Rect, a: Action, role: Role, name: &str) -> Option<&mut Node> {
        let bounds = self.clip.map_or(r, |c| overlap(c, r));
        if bounds.w <= 0. || bounds.h <= 0. {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        self.parent.hash(&mut hasher);
        std::mem::discriminant(&a).hash(&mut hasher);
        match &a {
            Action::Stream(id, child) => (id, child).hash(&mut hasher),
            Action::InspectWorker(id, run) => (id, run).hash(&mut hasher),
            Action::StopGroup(id, conn, kind, runs) => (id, conn, kind, runs).hash(&mut hasher),
            Action::Tab(t) | Action::Close(t) => t.hash(&mut hasher),
            Action::Expand(p) => p.hash(&mut hasher),
            Action::Reveal(s, b) => {
                s.hash(&mut hasher);
                b.hash(&mut hasher)
            }
            Action::Field(f) => f.hash(&mut hasher),
            Action::Pick(session, Choice::Fast(_)) => (session, "fast").hash(&mut hasher),
            Action::Pick(session, Choice::Effort(level)) => (session, "effort", level).hash(&mut hasher),
            Action::Pick(session, Choice::ResetModel) => (session, "reset").hash(&mut hasher),
            Action::Open(Panel::Select(session, Selector::Model)) => (session, "model").hash(&mut hasher),
            Action::Doc(id) | Action::Attach(id) | Action::Working(id) => id.hash(&mut hasher),
            Action::FoldWorkGroup(group) => group.hash(&mut hasher),
            Action::Queue(id, message, action) => (id, message, action).hash(&mut hasher),
            Action::Submit(id, steer) => (id, steer).hash(&mut hasher),
            Action::Phone(request) => request.hash(&mut hasher),
            Action::SendShared(review) => review.hash(&mut hasher),
            Action::Stop(id, conn, turn) => (id, conn, turn).hash(&mut hasher),
            Action::Remove(id, i, revision) | Action::Inspect(id, i, revision) => (id, i, revision).hash(&mut hasher),
            Action::Answer(id, approval, option) => (id, approval, option).hash(&mut hasher),
            Action::New(_) | Action::ManageProviders | Action::Open(Panel::Palette | Panel::Settings) | Action::Add(None) | Action::Archive | Action::ConnectDot | Action::Resize if self.region == Some(Region::Sidebar) => name.hash(&mut hasher),
            Action::Disabled if self.region == Some(Region::Sidebar) && role == Role::Pane => name.hash(&mut hasher),
            _ => {
                name.hash(&mut hasher);
                self.actions.len().hash(&mut hasher)
            }
        }
        let id = hasher.finish() | 1 << 63;
        let cursor = match &a {
            Action::Field(_) => CursorIcon::Text,
            Action::Divider(_, Axis::Vertical) => CursorIcon::ResizeVertical,
            Action::Resize | Action::Divider(..) => CursorIcon::ResizeHorizontal,
            Action::Disabled | Action::Focus(_) | Action::Doc(_) | Action::Dismiss => CursorIcon::Default,
            _ => CursorIcon::Hand,
        };
        let mut n = Node::new(id, Some(self.parent), role, self.node_name(name), bounds);
        n.focusable = !matches!(a, Action::Disabled | Action::Focus(_)) && (a != Action::Dismiss || role != Role::Pane);
        n.enabled = a != Action::Disabled;
        self.hits.add(bounds, cursor, self.actions.len());
        self.actions.push((id, a, self.region.unwrap_or(Region::Title)));
        self.tree.nodes.push(n);
        self.tree.nodes.last_mut()
    }
    pub(super) fn button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, a: Action, name: &str, text: &str) {
        let p = ui.palette;
        if let Some(hover) = self.feedback.hover(ui, r, ui.hovered(r) && a != Action::Disabled) {
            ui.gfx.dl.round_rect(r.inset(1., 2.), hover, 5. * ui.scale)
        }
        let color = if a == Action::Disabled { p.secondary } else { p.text };
        center(ui, r, text, Style::Control, color);
        self.put(r, a, Role::Button, name);
    }
}
impl App {
    pub fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        let focused = self.attention.frame_focus(info.focused);
        self.drain();
        self.usage_tick(info.now);
        let k = info.scale.max(0.5);
        self.scale = k;
        let (w, h) = (info.width, info.height);
        self.size = Rect::new(0., 0., w, h);
        let dark = match self.settings.theme {
            ThemeChoice::System => self.dark,
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
        };
        let mut p = if dark { DARK } else { LIGHT };
        let look = &self.settings.appearance;
        p.reading_font = look.reading_font;
        p.line_height = look.line_height;
        p.accent = match look.accent {
            1 => {
                if dark {
                    Color::rgb(0x81B8EE)
                } else {
                    Color::rgb(0x2267A7)
                }
            }
            2 => {
                if dark {
                    Color::rgb(0x74C9B2)
                } else {
                    Color::rgb(0x20765B)
                }
            }
            3 => {
                if dark {
                    Color::rgb(0xBCABEF)
                } else {
                    Color::rgb(0x7254AE)
                }
            }
            _ => p.accent,
        };
        let alpha = look.transparent && gfx.supports_transparency;
        let opacity = |percent: u8| if alpha { ((percent.clamp(65, 100) as u16 * 255 + 50) / 100) as u8 } else { 255 };
        let window = p.window.alpha(opacity(look.background));
        let chat = p.background.alpha(opacity(look.conversation));
        p.tabs = p.tabs.alpha(opacity(look.background));
        self.refresh_docs |= gfx.atlas_reset || gfx.cache_bytes() == 0;
        gfx.begin(if alpha { Color::rgba(0) } else { p.background });
        self.refresh_docs |= gfx.atlas_reset;
        self.sync_sides();
        self.doc_nodes.clear();
        self.gallery.prepare(gfx);
        for (key, image) in std::mem::take(&mut self.images) {
            if gfx.textures.insert(key, image.width, image.height, image.rgba).is_err() {
                let label = if self.icons.values().any(|id| *id == key) { L::IconError } else { L::ImageDisplayFailed };
                self.error(self.lang().t(label))
            }
        }
        let l = self.lang();
        let mut ui = Ui {
            gfx,
            palette: p,
            scale: k,
            text_scale: self.settings.text_scale,
            now: info.now,
            now_ms: now_ms(),
            pointer: self.pointer.filter(|&(x, y)| self.popup.is_none() && !self.gallery.visible() && !self.copied.is_some_and(|(anchor, _)| anchor.contains(x, y))),
            russian: l.0,
            animate: self.motion && !self.settings.reduce_motion && !self.navigation.hidden,
            next_frame: None,
        };
        let mut ime = None;
        let bar = 36. * k;
        let side = if let Some(Capture::Resize { width, .. }) = self.capture {
            width * k
        } else if self.settings.sidebar_open {
            self.settings.sidebar_width * k
        } else {
            0.
        };
        let min = MinSize { w: MIN.w * k, h: MIN.h * k };
        self.space = Area { x: side, y: bar, w: (w - side).max(0.), h: (h - bar).max(0.) };
        self.layout.solve_into(self.space, min, k, &mut self.solved);
        self.crowded = side > 0. && self.solved.overflow;
        self.drawer &= self.crowded;
        self.overlay = self.drawer;
        let side_target = if self.crowded && !self.drawer { 0. } else { side.min(w) };
        let resizing = matches!(self.capture, Some(Capture::Resize { .. } | Capture::Divider(_)));
        let side = self.transitions.sidebar(&mut ui, self.size, side_target, self.drawer, resizing);
        let inset = if self.crowded { 0. } else { side };
        if inset != self.space.x {
            self.space.x = inset;
            self.space.w = (w - inset).max(0.);
            self.layout.solve_into(self.space, min, k, &mut self.solved)
        }
        if let Some(pane) = self.zoomed {
            self.solved.panes.clear();
            self.solved.panes.push((pane, self.space));
            self.solved.dividers.clear();
            if self.sidebar_dirty {
                self.rebuild_sidebar();
            }
        }
        let navigation = self.current().and_then(|id| self.chats.get(&id)).and_then(Chat::current).map(|s| s.view.history_available()).unwrap_or_default();
        let surface = &mut self.surface;
        surface.feedback.begin();
        surface.hits.clear();
        surface.worker_space.clear();
        surface.clip = None;
        surface.actions.clear();
        surface.begin_tree();
        surface.node(1, None, Role::Window, "Syntra", self.size);
        surface.parent = 1;
        surface.region = Some(Region::Title);
        ui.gfx.dl.rect(Rect::new(0., 0., w, bar), window);
        if self.dot.is_none() {
            for (i, (hint, label, a)) in [(L::Sidebar, "◫", Action::Sidebar), (L::Back, "←", Action::Back(true)), (L::Forward, "→", Action::Back(false))].into_iter().enumerate() {
                let r = Rect::new((6. + i as f32 * 32.) * k, 2. * k, 32. * k, 32. * k);
                let unavailable = matches!(a,Action::Back(true) if self.past.is_empty() && !navigation.0) || matches!(a,Action::Back(false) if self.future.is_empty() && !navigation.1);
                surface.button(&mut ui, r, if unavailable { Action::Disabled } else { a }, l.t(hint), label)
            }
            self.quota_toolbar(&mut ui, Rect::new(106. * k, 0., (w - 248. * k).max(0.), bar));
        }
        let surface = &mut self.surface;
        surface.hits.set_layer(5);
        for (i, (hit, hint, label)) in [(HitArea::Close, L::Close, "×"), (HitArea::Maximize, if info.maximized { L::Restore } else { L::Maximize }, if info.maximized { "❐" } else { "□" }), (HitArea::Minimize, L::Minimize, "−")].into_iter().enumerate() {
            let r = Rect::new(w - (i + 1) as f32 * 46. * k, 0., 46. * k, bar);
            surface.button(&mut ui, r, Action::Window(hit), l.t(hint), label)
        }
        surface.hits.set_layer(0);
        if let Some(message) = &self.held {
            let message = l.pick(message);
            let area = Rect::new(0., bar, w, (h - bar).max(0.));
            ui.gfx.dl.rect(area, chat);
            if !message.is_empty() {
                center(&mut ui, area.inset(24. * k, 0.), &message, Style::Control, p.secondary);
                self.surface.node(3, Some(1), Role::Alert, message.as_ref(), area);
            }
            self.surface.node_names.clear();
            return FrameOutcome { next: ui.next_frame, ime: None };
        }
        if self.dot.is_some() {
            let ime = self.draw_dot(&mut ui);
            return self.finish_frame(ui, ime);
        }
        let pointer = ui.pointer;
        ui.pointer = pointer.filter(|&(x, y)| x >= side || y < bar);
        for i in 0..self.solved.panes.len() {
            let (id, area) = self.solved.panes[i];
            let r = rect(area);
            if r.w < 1. || r.h < 1. {
                continue;
            }
            let first = ui.gfx.dl.instances.len();
            self.surface.clip(Some(r));
            self.surface.group(Role::Pane, l.t(L::Pane), r, Region::Tabs, id.0);
            self.surface.put(r, Action::Focus(id), Role::Pane, l.t(L::Pane));
            let session = self.layout.pane(id).ok().and_then(|p| p.active).and_then(|t| self.session(t));
            if let Some(s) = session.filter(|_| focused && r.h > 34. * k && r.right() > side) {
                self.acknowledge(s);
            }
            if alpha {
                ui.gfx.dl.rect(Rect::new(r.x, r.y + 34. * k, r.w, (r.h - 34. * k).max(0.)), chat);
            }
            self.tabs(&mut ui, id, r);
            self.surface.parent = id.0;
            if let Some(s) = session {
                let body = self.split_side(s, Rect::new(r.x, r.y + 34. * k, r.w, (r.h - 34. * k).max(0.)), k * ui.text_scale.max(1.));
                if body.h > 0. {
                    self.surface.clip(Some(body));
                    self.body(&mut ui, s, body, focused && id == self.layout.focused() && self.field() != Some(Field::Side(s)), &mut ime);
                    self.draw_suggestions(&mut ui, s, body);
                    self.surface.clip(Some(r));
                }
                self.draw_side(&mut ui, s, &mut ime);
            }
            ui.gfx.dl.confine(first, r);
            self.surface.clip(None)
        }
        self.surface.parent = 1;
        for (i, d) in self.solved.dividers.iter().enumerate() {
            let r = rect(d.area);
            let horiz = d.axis == Axis::Horizontal;
            ui.gfx.dl.rect(r, if self.hover == Some(Action::Divider(i, d.axis)) { p.accent } else { p.border });
            let zone = if horiz { r.inset(-3. * k, 0.) } else { r.inset(0., -3. * k) };
            self.surface.put(zone, Action::Divider(i, d.axis), Role::Splitter, l.t(L::Resize));
        }
        if side_target <= 0. {
            self.navigation.sleep(&mut self.effects);
        }
        ui.pointer = pointer.filter(|_| side_target > 0.);
        if side > 0. {
            let width = if matches!(self.capture, Some(Capture::Resize { .. })) { side.max(220. * k) } else { self.settings.sidebar_width * k }.min(w);
            self.sidebar(&mut ui, Rect::new(side - width, bar, width, (h - bar).max(0.)), side_target > 0.);
        }
        if let Some(Capture::Resize { open: false, .. }) = self.capture {
            ui.gfx.dl.rect(Rect::new((side - 2. * k).max(0.), bar, 2. * k, h - bar), p.accent);
        } else if !self.settings.sidebar_open && side == 0. && self.capture.is_none() {
            self.surface.put(Rect::new(7. * k, bar, 5. * k, h - bar), Action::Resize, Role::Splitter, l.t(L::Resize));
        }
        ui.pointer = pointer;
        self.preview(&mut ui);
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..))) && self.link_source.as_ref().is_some_and(|(id, scope, key)| self.chats.get(id).filter(|c| c.scope == *scope).and_then(|c| c.streams.get(scope)).is_none_or(|s| !s.view.still_visible(*key)))
        {
            self.popup = None;
            self.link_source = None
        }
        if let Some(field) = self.popup.as_ref().map(|p| p.field) {
            let first = ui.gfx.dl.instances.len();
            ui.pointer = self.pointer;
            self.draw_popup(&mut ui, &mut ime);
            if !self.popup.as_ref().is_some_and(|p| p.confirmation() || matches!(p.kind, Panel::Select(_, Selector::Model | Selector::Effort))) {
                self.transitions.popup(&mut ui, field, first);
            }
        }
        if self.gallery.visible() {
            ime = None;
            ui.pointer = self.pointer;
            self.draw_gallery(&mut ui, info.maximized);
        } else {
            self.focus_and_tip(&mut ui);
            self.copy_notice(&mut ui);
        }
        self.finish_frame(ui, ime)
    }

    fn finish_frame<B: TextBackend>(&mut self, mut ui: Ui<'_, B>, ime: Option<Rect>) -> FrameOutcome {
        let (p, k, l, w, h, now) = (ui.palette, ui.scale, self.lang(), self.size.w, self.size.h, ui.now);
        if let Some((msg, until)) = &self.toast {
            if *until > now {
                let width = (w - 48. * k).min(600. * k).max(1.);
                let line = ui.line_height(Style::Control).max(20. * k);
                let mut lines = [""; 8];
                let limit = (((h - 52. * k) / line) as usize).clamp(1, lines.len());
                let count = notice_lines(&mut ui, msg, width, Style::Control, &mut lines[..limit]);
                let longest = lines[..count].iter().map(|text| ui.measure(text, Style::Control)).fold(0., f32::max);
                let rw = (longest.min(width) + 32. * k).min((w - 16. * k).max(1.));
                let rh = line * count.max(1) as f32 + 18. * k;
                let first = ui.gfx.dl.instances.len();
                let (dy, opacity) = self.transitions.toast(&mut ui, *until);
                let bottom = self.surface.tree.nodes.iter().filter(|node| node.role == Role::Edit && node.name == l.t(L::Prompt) && node.bounds.y > rh + 24. * k).map(|node| node.bounds.y - 12. * k).fold(h - 24. * k, f32::min);
                let r = Rect::new((w - rw) / 2., (bottom - rh).max(0.) + dy, rw, rh);
                ui.gfx.dl.shadow(r, p.shadow, 8. * k, 12. * k);
                ui.gfx.dl.round_rect(r, p.input, 8. * k);
                ui.gfx.dl.outline(r, p.red, 8. * k, k);
                for (i, text) in lines[..count].iter().enumerate() {
                    let row = Rect::new(r.x, r.y + 9. * k + i as f32 * line, rw, line);
                    center(&mut ui, row.inset(8. * k, 0.), text, Style::Control, p.text);
                }
                ui.gfx.dl.fade(first, opacity);
                self.surface.node(3, Some(1), Role::Alert, msg, r);
                ui.wake_in(*until - now)
            } else {
                self.toast = None
            }
        }
        self.reset_notice(&mut ui);
        if let Some(deadline) = self.discovery.filter(|_| !self.waiting_folders.is_empty()) {
            if now >= deadline {
                self.finish_discovery();
                ui.wake_in(Duration::ZERO)
            } else {
                ui.wake_in(deadline - now)
            }
        }
        if self.folders.front().is_some_and(|f| f.deadline <= now) {
            self.folders.retain(|f| f.deadline > now);
            self.error(l.t(L::FolderTimeout));
            ui.wake_in(Duration::ZERO)
        }
        if let Some(folder) = self.folders.front() {
            ui.wake_in(folder.deadline - now)
        }
        if let Some(next) = self.save_due(now, false) {
            ui.wake_in(next)
        }
        self.budget();
        if !self.queue.is_empty() {
            ui.wake_in(Duration::ZERO)
        }
        self.refresh_docs = false;
        self.surface.node_names.clear();
        FrameOutcome { next: ui.next_frame, ime }
    }
    fn copy_notice<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some((anchor, start)) = self.copied else { return };
        let elapsed = ui.now.saturating_duration_since(start);
        let duration = Duration::from_millis(1420);
        if elapsed >= duration {
            self.copied = None;
            return;
        }
        let (p, k) = (ui.palette, ui.scale);
        let anchor = if let Some((id, scope, key)) = &self.copy_source {
            let Some(s) = self.chats.get(id).filter(|c| &c.scope == scope).and_then(|c| c.streams.get(scope)) else {
                self.copied = None;
                return;
            };
            let Some(mut bounds) = s.view.control_bounds(*key) else {
                self.copied = None;
                return;
            };
            bounds.x += s.shift;
            self.copied = Some((bounds, start));
            bounds
        } else {
            anchor
        };
        let label = self.lang().t(L::Copied);
        let width = (ui.measure(label, Style::Caption) + 20. * k).min(self.size.w);
        let x = (anchor.x + (anchor.w - width) / 2.).clamp(0., (self.size.w - width).max(0.));
        let y = if anchor.y >= 40. * k { anchor.y - 36. * k } else { anchor.bottom() + 6. * k };
        let r = Rect::new(x, y.min((self.size.h - 30. * k).max(0.)), width, 30. * k);
        let t = copy_alpha(elapsed, ui.animate);
        let first = ui.gfx.dl.instances.len();
        ui.gfx.dl.shadow(r, p.shadow, 8. * k, 9. * k);
        ui.gfx.dl.round_rect(r, p.input, 8. * k);
        ui.gfx.dl.outline(r, p.border, 8. * k, k);
        center(ui, r, label, Style::Caption, p.text);
        if anchor.w <= 36. * k && anchor.h <= 36. * k && anchor.w.min(anchor.h) >= 16. * k {
            ui.gfx.dl.round_rect(anchor, p.input, 5. * k);
            ui.gfx.dl.check(Rect::new(anchor.x + (anchor.w - 15. * k) / 2., anchor.y + (anchor.h - 15. * k) / 2., 15. * k, 15. * k), p.green);
        }
        ui.gfx.dl.fade(first, t);
        let out = Duration::from_millis(1220);
        if !ui.animate {
            ui.wake_in(duration - elapsed)
        } else if elapsed < Duration::from_millis(120) || elapsed >= out {
            ui.animate()
        } else {
            ui.wake_in(out - elapsed)
        }
    }
    fn focus_and_tip<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let k = ui.scale;
        let p = ui.palette;
        let desired = if let Some(pop) = &self.popup {
            if pop.editable() && (pop.kind != Panel::Settings || self.preferences.query) {
                Some(Action::Field(Field::Dialog(pop.field)))
            } else {
                pop.entries.get(pop.selected).map(|i| i.action.clone())
            }
        } else {
            self.focused.clone().or_else(|| self.current().map(|id| if self.focus == Region::Document { Action::Doc(id) } else { Action::Field(Field::Composer(id)) }))
        };
        if let Some((id, a, _)) = self.surface.actions.iter().filter(|(_, a, _)| Some(a) == desired.as_ref()).max_by_key(|(id, _, _)| Some(*id) == self.focus_node) {
            self.surface.tree.focus = Some(*id);
            if self.focused.is_some() && !matches!(a, Action::Field(_)) && (self.tabbed || !matches!(a, Action::Doc(_))) && self.popup.is_none() {
                if let Some(n) = self.surface.tree.nodes.iter().find(|n| n.id == *id) {
                    ui.gfx.dl.outline(n.bounds.inset(1., 1.), p.focus, 4. * k, 1.5 * k)
                }
            }
        }
        if self.popup.is_none() {
            if let Some(node) = self.current().and_then(|id| self.chats.get(&id)).and_then(Chat::current).and_then(|s| s.view.focused_prompt()) {
                self.surface.tree.focus = Some(node);
            }
        }
        if self.tabbed && self.popup.as_ref().is_some_and(|pop| matches!(pop.kind, Panel::Workers(..))) {
            if let Some(node) = self.surface.tree.nodes.iter().find(|n| Some(n.id) == self.surface.tree.focus && n.role == Role::MenuItem) {
                if ui.measure(&node.name, Style::Control) > node.bounds.w - 210. * k && matches!(desired, Some(Action::Stream(_, Some(_)))) {
                    self.draw_tip(ui, &node.name, node.bounds.x, node.bounds.y);
                    return;
                }
            }
        }
        let Some((x, y)) = self.pointer.filter(|_| self.capture.is_none() && self.hover.is_some()) else { return };
        let Some(hit) = self.surface.hits.at(x, y) else { return };
        let (id, a, _) = &self.surface.actions[hit.action];
        if matches!(a, Action::Dismiss | Action::Doc(_) | Action::Focus(_) | Action::Field(_) | Action::Divider(..) | Action::Resize) {
            return;
        }
        if self.hover_id != Some(*id) || self.copied.is_some_and(|(anchor, _)| anchor.contains(x, y)) {
            return;
        }
        let Some(n) = self.surface.tree.nodes.iter().find(|n| n.id == *id) else { return };
        let delay = Duration::from_millis(550);
        let elapsed = ui.now.saturating_duration_since(self.hover_since);
        if elapsed < delay {
            ui.wake_in(delay - elapsed);
            return;
        }
        self.draw_tip(ui, n.help.as_deref().unwrap_or(&n.name), x, y);
    }
    fn draw_tip<B: TextBackend>(&self, ui: &mut Ui<'_, B>, msg: &str, x: f32, y: f32) {
        let (p, k) = (ui.palette, ui.scale);
        let mut wrapped = Vec::new();
        for line in msg.lines().take(8) {
            let mut rest = line;
            while !rest.is_empty() && wrapped.len() < 8 {
                let (head, tail) = wrap_line(ui, rest, self.size.w - 30. * k, Style::Control);
                wrapped.push(head);
                rest = tail
            }
        }
        let lines = wrapped.iter().copied();
        let w = (lines.clone().map(|s| ui.measure(s, Style::Control)).fold(0., f32::max) + 20. * k).min(self.size.w - 8. * k);
        let line = ui.line_height(Style::Control);
        let h = lines.clone().count() as f32 * line + 12. * k;
        let r = Rect::new(x.min(self.size.w - w - 4. * k), if y > h + 8. * k { y - h - 8. * k } else { (y + 22. * k).min(self.size.h - h - 4. * k) }, w, h);
        ui.gfx.dl.shadow(r, p.shadow, 6. * k, 10. * k);
        ui.gfx.dl.round_rect(r, p.input, 6. * k);
        ui.gfx.dl.outline(r, p.border, 6. * k, k);
        for (i, s) in lines.enumerate() {
            ui.label(Rect::new(r.x + 10. * k, r.y + 6. * k + i as f32 * line, w - 20. * k, line), s, Style::Control, p.text);
        }
    }
    fn icon<B: TextBackend>(&self, ui: &mut Ui<'_, B>, id: ProjectId, r: Rect) {
        if self.settings.project_icons && self.icons.get(&id).is_some_and(|key| ui.gfx.image(*key, r)) {
            return;
        }
        let p = ui.palette;
        let k = r.w / 16.;
        let color = p.secondary;
        let pt = |x: f32, y: f32| (r.x + x * k, r.y + y * k);
        ui.gfx.dl.polyline(&[pt(1., 6.), pt(1., 3.5), pt(2., 2.5), pt(6., 2.5), pt(8., 4.5), pt(14., 4.5), pt(15., 5.5), pt(15., 12.5), pt(14., 13.5), pt(2., 13.5), pt(1., 12.5), pt(1., 6.), pt(14.5, 6.)], 1.2 * k, color);
    }
    fn rebuild_sidebar(&mut self) {
        self.sidebar_dirty = false;
        self.sidebar_rows.clear();
        self.navigation.refresh(&self.chats);
        self.attention.projects.clear();
        self.projects.sort_by_key(|p| p.order);
        let mut grouped: HashMap<ProjectId, Vec<&Chat>> = HashMap::new();
        for c in self.chats.values().filter(|c| c.persisted) {
            grouped.entry(c.meta.project).or_default().push(c)
        }
        for p in &self.projects {
            let mut chats = grouped.remove(&p.id).unwrap_or_default();
            chats.retain(|c| (p.archived || c.meta.archived) == self.archive);
            if p.archived != self.archive && chats.is_empty() {
                continue;
            }
            self.sidebar_rows.push((p.id, None));
            if let Some(mark) = chats.iter().filter_map(|c| c.mark()).min() {
                self.attention.projects.insert(p.id, mark);
            }
            if p.collapsed {
                continue;
            }
            chats.sort_by_key(|c| (!c.meta.pinned, std::cmp::Reverse(c.meta.active_ms), c.meta.id));
            self.sidebar_rows.extend(chats.into_iter().map(|c| (p.id, Some(c.meta.id))))
        }
    }
    fn sidebar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect, open: bool) {
        if self.sidebar_dirty {
            self.rebuild_sidebar()
        }
        let k = ui.scale;
        let l = self.lang();
        let p = ui.palette;
        if self.crowded {
            ui.gfx.dl.shadow(side, p.shadow, 0., 16. * k)
        }
        let faint = self.settings.appearance.transparent && ui.gfx.supports_transparency && !self.crowded;
        let a = if faint { ((self.settings.appearance.sidebar.clamp(65, 100) as u16 * 255 + 50) / 100) as u8 } else { 255 };
        ui.gfx.dl.rect(side, p.sidebar.alpha(a));
        ui.gfx.dl.rect(Rect::new(side.right() - k, side.y, k, side.h), p.border);
        self.surface.hits.set_layer(1);
        let visible = overlap(side, self.size);
        let interactive = if open { visible } else { Rect::default() };
        if open {
            self.surface.group(Role::Tree, l.t(L::Projects), visible, Region::Sidebar, 2);
        }
        self.surface.put(visible, Action::Disabled, Role::Pane, l.t(L::Projects));
        self.surface.clip(Some(interactive));
        for (hint, a, y) in [
            if self.settings.preferred_provider().is_some() { (L::New, Action::New(self.layout.focused()), side.y + 8. * k) } else { (L::EnableProvider, Action::ManageProviders, side.y + 8. * k) },
            (L::Search, Action::Open(Panel::Palette), side.y + 40. * k),
            (L::Add, Action::Add(None), side.y + 72. * k),
            (L::Archive, Action::Archive, side.bottom() - 72. * k),
            (L::Settings, Action::Open(Panel::Settings), side.bottom() - 40. * k),
        ] {
            let mut r = Rect::new(side.x + 8. * k, y, side.w - 16. * k, 32. * k);
            let dot = if hint == L::New && self.settings.codex {
                let width = (ui.measure("Dot", Style::Control) + 42. * k).min(r.w * 0.4);
                let button = Rect::new(r.right() - width, y, width, r.h);
                r.w = (r.w - width - 4. * k).max(0.);
                Some(button)
            } else {
                None
            };
            let hover = if a == Action::Archive && self.archive { Some(p.hover) } else { self.surface.feedback.hover(ui, r, ui.hovered(r)) };
            if let Some(color) = hover {
                ui.gfx.dl.round_rect(r, color, 6. * k)
            }
            sidebar_icon(ui, hint, r.x + 16. * k, y + 16. * k);
            ui.label(Rect::new(r.x + 36. * k, y, r.w - 40. * k, r.h), l.t(hint), Style::Control, p.text);
            let available = hint == L::Settings && self.update_available();
            if available {
                ui.gfx.dl.circle(Rect::new(r.right() - 18. * k, r.y + r.h / 2. - 3. * k, 6. * k, 6. * k), p.accent);
            }
            if let Some(node) = self.surface.put(r, a, Role::Button, l.t(hint)) {
                if available {
                    node.help = Some(ui.say("Update available in About Syntra", "Доступно обновление в разделе «О Syntra»").into());
                }
            }
            if let Some(button) = dot {
                self.dot_button(ui, button);
            }
        }
        let work_height = self.working_section(ui, side);
        let short = side.h < 246. * k;
        let offset = if short { 104. } else { 140. } * k;
        let view = Rect::new(side.x, side.y + offset, side.w, (side.h - offset - 72. * k - work_height - if work_height > 0. { 7. * k } else { 0. }).max(0.));
        if !short {
            ui.label(Rect::new(side.x + 18. * k, view.y - 30. * k, side.w - 36. * k, 26. * k), l.t(if self.archive { L::Archive } else { L::Projects }), Style::Caption, p.secondary);
        }
        let h = (if self.settings.appearance.compact { 26. } else { 30. } * k).max(ui.line_height(Style::Control) + 4. * k);
        self.side_max = (self.sidebar_rows.len() as f32 * h - view.h).max(0.);
        self.side_scroll = self.side_scroll.min(self.side_max);
        self.surface.clip(Some(overlap(view, interactive)));
        let first = ui.gfx.dl.instances.len();
        let start = (self.side_scroll / h) as usize;
        let end = (start + (view.h / h).ceil() as usize + 1).min(self.sidebar_rows.len());
        if open {
            self.watch_projects(start..end);
        }
        self.transitions.retain_projects(&self.sidebar_rows[start..end]);
        self.navigation.waves.retain(|id, _| self.sidebar_rows[start..end].iter().any(|(_, s)| s == &Some(*id)));
        for i in start..end {
            let (project, session) = self.sidebar_rows[i];
            let r = Rect::new(side.x + 8. * k, view.y + i as f32 * h - self.side_scroll, side.w - 16. * k, h);
            let sel = session.is_some() && session == self.current();
            let context = matches!(self.popup.as_ref().map(|popup|&popup.kind), Some(Panel::Chat(id)) if session==Some(*id));
            let hover = if sel { Some(p.pressed) } else { self.surface.feedback.hover(ui, r, ui.hovered(r) && ui.hovered(view)) };
            if let Some(color) = hover {
                ui.gfx.dl.round_rect(r, color, 6. * k)
            }
            if context {
                ui.gfx.dl.round_rect(r, p.selected, 6. * k);
                ui.gfx.dl.outline(r.inset(k, k), p.accent, 6. * k, k);
            }
            if let Some(c) = session.and_then(|id| self.chats.get(&id)) {
                let title = c.title(l);
                let id = c.meta.id;
                if c.meta.pinned {
                    center(ui, Rect::new(side.x + 17. * k, r.y, 16. * k, h), "◆", Style::Caption, p.secondary)
                }
                let mut label = Rect::new(side.x + 42. * k, r.y, side.w - 60. * k, h);
                let state = chat_label(c);
                reserve_status(ui, &mut label, state);
                if r.y < view.bottom() && r.bottom() > view.y {
                    navigation::title(&mut self.navigation, ui, c, label, &title, open && self.settings.appearance.shimmer);
                }
                if let Some(n) = self.surface.put(r, Action::Reveal(id, None), Role::TreeItem, &title) {
                    n.selected = Some(sel);
                    describe_mark(n, l, state);
                }
            } else if let Some(pr) = self.projects.iter().find(|pr| pr.id == project) {
                let angle = self.transitions.project(ui, pr);
                ui.gfx.dl.chevron((side.x + 20. * k, r.y + 14. * k), 8. * k, angle, 1.3 * k, p.secondary);
                self.icon(ui, project, Rect::new(side.x + 32. * k, r.y + 6. * k, 16. * k, 16. * k));
                let label = self.project_label(pr);
                let mut name_rect = Rect::new(side.x + 56. * k, r.y, side.w - 80. * k, h);
                let state = mark(ui, self.attention.projects.get(&project).map(|m| m.label()), r.right() - 14. * k, r.y + h * 0.5);
                if state.is_some() {
                    name_rect.w -= 14. * k;
                }
                let extra_buttons = self.project_accessories(ui, pr, r, &mut name_rect);
                if let Some(extra) = label.strip_prefix(&pr.name).and_then(|s| s.strip_prefix(" · ")) {
                    let width = ui.measure(extra, Style::Caption).min(name_rect.w * 0.42);
                    ui.label(Rect::new(name_rect.right() - width, r.y, width, h), extra, Style::Caption, p.secondary);
                    name_rect.w -= width + 6. * k
                }
                ui.label(name_rect, &pr.name, Style::Control, p.text);
                if let Some(n) = self.surface.put(r, Action::Expand(project), Role::TreeItem, &label) {
                    describe_mark(n, l, state);
                    if let Some(w) = pr.workspaces.first() {
                        n.help = Some(format!("{}\n{}", n.name, w.root.path));
                    }
                    n.expanded = Some(!pr.collapsed)
                }
                for (bounds, action, name, detail) in extra_buttons {
                    if let Some(n) = self.surface.put(bounds, action, Role::Button, &name) {
                        n.help = Some(detail)
                    }
                }
            }
        }
        ui.gfx.dl.confine(first, view);
        self.surface.clip(None);
        if self.side_max > 0. {
            let h = (view.h * view.h / (view.h + self.side_max)).max(20. * k).min(view.h);
            let thumb_bounds = Rect::new(side.right() - 10. * k, view.y + (view.h - h) * self.side_scroll / self.side_max, 3. * k, h);
            ui.gfx.dl.round_rect(thumb_bounds, p.track, 2. * k);
            self.surface.feedback.scroll_thumb(ui, thumb_bounds, view.h, self.side_max, None);
        }
        if open && side.x == 0. {
            self.surface.put(Rect::new(side.right() - 4. * k, side.y, 7. * k, side.h), Action::Resize, Role::Splitter, l.t(L::Resize));
        }
    }
    fn working_section<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect) -> f32 {
        let k = ui.scale;
        let p = ui.palette;
        let all = self.navigation.working.len();
        if self.archive || !self.settings.working || all == 0 || side.h < 330. * k {
            return 0.;
        }
        let open = self.settings.working_open;
        let progress = self.transitions.working(ui, open);
        use navigation::WorkRow;
        let rows = if progress > 0. { self.navigation.work_preview(side.h / k - 300.) } else { Default::default() };
        let height = (36. + rows.iter().map(WorkRow::height).sum::<f32>() * progress) * k;
        let head = Rect::new(side.x + 8. * k, side.bottom() - 72. * k - height, side.w - 16. * k, 32. * k);
        let label = if ui.russian { format!("В работе  {all}") } else { format!("Working  {all}") };
        ui.gfx.dl.rect(Rect::new(side.x + 16. * k, head.y, side.w - 32. * k, k), p.border);
        if let Some(hover) = self.surface.feedback.hover(ui, head, ui.hovered(head)) {
            ui.gfx.dl.round_rect(head, hover, 5. * k)
        }
        ui.gfx.dl.chevron((side.x + 20. * k, head.y + 16. * k), 8. * k, 90. * progress, 1.3 * k, p.secondary);
        ui.label(Rect::new(side.x + 34. * k, head.y, head.w - 64. * k, head.h), &label, Style::Caption, p.secondary);
        if let Some(node) = self.surface.put(head, Action::FoldWorking, Role::Button, &label) {
            node.expanded = Some(open)
        }
        if rows.iter().filter(|row| matches!(row, WorkRow::Chat(_))).count() < all || self.has_working_workers() {
            self.surface.button(ui, Rect::new(head.right() - 32. * k, head.y, 32. * k, head.h), Action::Open(Panel::Working), ui.say("All active chats and unread results", "Все активные чаты и непросмотренные результаты"), "…");
        }
        let first = ui.gfx.dl.instances.len();
        let view = Rect::new(side.x, head.bottom(), side.w, height - head.h);
        let outer = self.surface.clip;
        self.surface.clip(Some(if open { outer.map_or(view, |r| overlap(view, r)) } else { Rect::default() }));
        let mut y = head.bottom();
        for row in rows {
            let r = Rect::new(head.x, y, head.w, (row.height() - 1.) * k);
            y += row.height() * k;
            if let Some(hover) = self.surface.feedback.hover(ui, r, ui.hovered(view) && ui.hovered(r)) {
                ui.gfx.dl.round_rect(r, hover, 5. * k)
            }
            let id = match row {
                WorkRow::Heading(group, count) => {
                    let expanded = !self.navigation.folded(group);
                    let label = group.label(self.lang(), count);
                    ui.gfx.dl.chevron((r.x + 18. * k, r.y + r.h / 2.), 7. * k, if expanded { 90. } else { 0. }, 1.3 * k, p.secondary);
                    ui.label(Rect::new(r.x + 34. * k, r.y, r.w - 40. * k, r.h), &label, Style::Caption, p.secondary);
                    if let Some(node) = self.surface.put(r, Action::FoldWorkGroup(group), Role::Button, &label) {
                        node.expanded = Some(expanded);
                    }
                    continue;
                }
                WorkRow::Chat(id) => id,
            };
            let Some(c) = self.chats.get(&id) else { continue };
            self.icon(ui, c.meta.project, Rect::new(r.x + 9. * k, r.y + 7. * k, 16. * k, 16. * k));
            let title = c.title(self.lang());
            let location = self.working_location(c);
            let detail = self.working_detail(c, &location, ui.now_ms);
            if let Some(started) = c.work_start().filter(|_| !self.navigation.hidden && c.mark().is_none() && c.work_activity() == Activity::Running) {
                let ms = ui.now_ms.saturating_sub(started).max(0) as u64;
                ui.wake_in(Duration::from_millis(60_000 - ms % 60_000));
            }
            ui.label(Rect::new(r.x + 34. * k, r.y + 2. * k, r.w - 60. * k, 21. * k), &title, Style::Control, p.text);
            let line = Rect::new(r.x + 34. * k, r.y + 22. * k, r.w - 40. * k, 19. * k);
            let state = chat_label(c);
            if let Some(label) = c.pending_label() {
                let room = line.w - ui.measure(&location, Style::Caption) - 26. * k;
                let short = if label == L::NeedsReply { ui.say("Question", "Вопрос") } else { ui.say("Approval", "Разрешение") };
                let status = [self.lang().t(label), short].into_iter().find(|s| ui.measure(s, Style::Caption) <= room).unwrap_or_default();
                let w = prompt_label(ui, line, label, status);
                ui.label(Rect::new(line.x + w + 7. * k, line.y, line.w - w - 7. * k, line.h), &location, Style::Caption, p.secondary);
            } else {
                let caption = if c.mark().is_some() && ui.measure(&detail, Style::Caption) > line.w { &location } else { &detail };
                ui.label(line, caption, Style::Caption, p.secondary);
                mark(ui, state, r.right() - 14. * k, r.y + 13. * k);
            }
            if let Some(n) = self.surface.put(r, Action::Working(id), Role::Button, &title) {
                describe_mark(n, Lang(ui.russian), state);
                n.help = Some(format!("{title}\n{detail}"));
            }
        }
        ui.gfx.dl.confine(first, view);
        self.surface.clip(outer);
        height
    }

    fn project_accessories<B: TextBackend>(&self, ui: &mut Ui<'_, B>, pr: &Project, r: Rect, name: &mut Rect) -> Vec<(Rect, Action, String, String)> {
        let k = ui.scale;
        let p = ui.palette;
        let mut out = Vec::new();
        let mut right = name.right() + 8. * k;
        if self.attention.projects.contains_key(&pr.id) {
            right -= 8. * k
        }
        if let Some((root, stats)) = self.project_root(pr).and_then(|root| self.navigation.stats.get(root).map(|s| (root, s))).filter(|(_, s)| s.changed > 0) {
            let mut x = right;
            for (n, sign, color) in [(stats.deletions, "−", p.red), (stats.additions, "+", p.green)] {
                if n == 0 {
                    continue;
                }
                let value = if n >= 1000000 {
                    format!("{sign}{}M", n / 1_000_000)
                } else if n >= 10000 {
                    format!("{sign}{}k", n / 1000)
                } else {
                    format!("{sign}{n}")
                };
                let width = ui.measure(&value, Style::Caption).ceil() + k;
                if x - width - name.x < 32. * k {
                    break;
                }
                let label = Rect::new(x - width, r.y, width, r.h);
                ui.label(label, &value, Style::Caption, color);
                x = label.x - 6. * k;
            }
            if x == right {
                x -= 14. * k;
                ui.gfx.dl.ring(Rect::new(x + 3. * k, r.y + r.h / 2. - 3. * k, 6. * k, 6. * k), p.neutral, k);
            }
            let zone = Rect::new(x, r.y, right - x, r.h);
            let detail = navigation::stats_detail(stats, ui.russian);
            out.push((zone, Action::Open(Panel::Changes(root.clone())), format!("{} · {} +{} −{}", pr.name, self.lang().t(L::GitChanges), stats.additions, stats.deletions), detail));
            right = x;
        }
        if ui.hovered(r) && !pr.archived && self.settings.preferred_provider().is_some() && right - name.x > 54. * k {
            if let Some(w) = self.project_root(pr).and_then(|root| pr.workspaces.iter().find(|w| w.root == *root)) {
                let rect = Rect::new(right - 21. * k, r.y + 2. * k, 22. * k, r.h - 4. * k);
                if ui.hovered(rect) {
                    ui.gfx.dl.round_rect(rect, p.selected, 4. * k)
                }
                center(ui, rect, "+", Style::Strong, p.text);
                let label = self.lang().t(L::New).to_owned();
                out.push((rect, Action::NewIn(pr.id, w.id), label.clone(), label));
                right = rect.x - 5. * k;
            }
        }
        if let Some(n) = self.navigation.counts.get(&pr.id).filter(|n| **n > 1 && right - name.x > 100. * k) {
            right -= 22. * k;
            center(ui, Rect::new(right, r.y, 20. * k, r.h), &n.to_string(), Style::Caption, p.secondary);
        }
        name.w = (right - name.x - 4. * k).max(0.);
        out
    }

    fn tabs<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: PaneId, r: Rect) {
        let Ok(pane) = self.layout.pane(id) else { return };
        let k = ui.scale;
        let l = self.lang();
        let p = ui.palette;
        let h = 34. * k;
        let strip = Rect::new(r.x, r.y, r.w, h);
        ui.gfx.dl.rect(strip, p.tabs);
        self.surface.group(Role::TabList, l.t(L::Tabs), strip, Region::Tabs, id.0 ^ 0x4000000000000000);
        let count = pane.tabs.len().max(1) as f32;
        let zoom_width = if self.layout.focus_history().len() > 1 { 34. * k } else { 0. };
        let request = self.zoomed.and_then(|_| {
            let current = self.current();
            let (_, ids) = self.navigation.work_groups().find(|(group, _)| *group == navigation::WorkGroup::Answer)?;
            let chat = ids.iter().find_map(|&id| self.chats.get(&id).filter(|_| Some(id) != current))?;
            let label = chat.pending_label()?;
            let name = format!("{} · {}", l.t(label), self.codex_tab_title(chat, l));
            let text = if r.w >= 600. * k {
                name.clone()
            } else if r.w >= 360. * k {
                l.t(label).to_owned()
            } else {
                String::new()
            };
            let width = (ui.measure(&text, Style::Caption) + 32. * k).min(260. * k);
            Some((chat.meta.id, label, name, width, text))
        });
        let prompt_width = request.as_ref().map_or(0., |v| v.3);
        let available = r.w - zoom_width - prompt_width;
        let dot = self.settings.codex && self.layout.focused() == id && (!self.settings.sidebar_open || self.crowded && !self.drawer) && available >= 200. * k;
        let dot_width = if dot { ui.measure("Dot", Style::Control) + 42. * k } else { 0. };
        let over = count > 1. && count * 128. * k > available - 36. * k - dot_width;
        let room = (available - dot_width - if over { 84. * k } else { 36. * k }).max(1.);
        let single_prompt = matches!(pane.tabs.as_slice(), [t] if self.session(t.id).and_then(|id| self.chats.get(&id)).and_then(Chat::pending_label).is_some());
        let cap = if single_prompt { 308. } else { 220. };
        let tw = (room / count).clamp(128. * k, cap * k).min(room);
        let rail = self.rails.entry(id).or_default();
        rail.max = (count * tw - room).max(0.);
        if pane.active != rail.shown || rail.strip.w != strip.w {
            if let Some(i) = pane.tabs.iter().position(|t| Some(t.id) == pane.active) {
                let x = i as f32 * tw;
                rail.offset = rail.offset.min(x).max(x + tw - room)
            }
            rail.shown = pane.active;
        }
        rail.offset = rail.offset.clamp(0., rail.max);
        rail.strip = area(strip);
        rail.body = area(Rect::new(r.x, r.y + h, r.w, (r.h - h).max(0.)));
        let offset = rail.offset;
        let viewport = Rect::new(r.x, r.y, room, h);
        self.surface.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        let dragging = matches!(&self.capture, Some(Capture::Drag(d)) if d.moving);
        let (selection, end) = rail.animate(ui, pane, viewport, tw, dragging, &mut self.surface);
        if let Some(tile) = selection.map(|r| r.inset(2. * k, 3. * k)) {
            ui.gfx.dl.round_rect(tile, p.selected, 6. * k);
            if self.layout.focused() == id && self.solved.panes.len() > 1 {
                ui.gfx.dl.round_rect(Rect::new(tile.x + 10. * k, tile.bottom() - 2. * k, (tile.w - 20. * k).max(0.), 2. * k), p.accent, k);
            }
        }
        for (t, tab) in pane.tabs.iter().zip(self.rails[&id].tabs.iter().copied().map(rect)) {
            if tab.right() <= viewport.x || tab.x >= viewport.right() {
                continue;
            }
            let active = Some(t.id) == pane.active;
            let hot = ui.hovered(tab) && ui.hovered(viewport);
            let tile = tab.inset(2. * k, 3. * k);
            if let Some(hover) = self.surface.feedback.hover(ui, tab, hot && !active).filter(|_| !active) {
                ui.gfx.dl.round_rect(tile, hover, 6. * k)
            }
            let content = ui.gfx.dl.instances.len();
            let chat = self.session(t.id).and_then(|id| self.chats.get(&id));
            let title = chat.map_or(l.t(L::New).into(), |c| self.codex_tab_title(c, l));
            let mut x = tab.x + 10. * k;
            if let Some(c) = chat.filter(|c| c.meta.project.0 != 0) {
                if self.settings.project_icons && tab.w >= 80. * k {
                    self.icon(ui, c.meta.project, Rect::new(x, r.y + 9. * k, 16. * k, 16. * k));
                    x += 22. * k
                }
            }
            if t.pinned && tab.w >= 56. * k {
                center(ui, Rect::new(x, r.y, 12. * k, h), "◆", Style::Caption, p.secondary);
                x += 14. * k;
            }
            let close = active || hot || self.settings.always_close;
            let status = chat.and_then(chat_label);
            let mut label = Rect::new(x, r.y, (tab.right() - 27. * k - x).max(0.), h);
            if label.w >= 18. * k {
                reserve_status(ui, &mut label, status);
            }
            ui.label(label, &title, Style::Control, p.text);
            ui.gfx.dl.confine(content, tab);
            if let Some(n) = self.surface.put(tab, Action::Tab(t.id), Role::Tab, &title) {
                n.selected = Some(active);
                describe_mark(n, l, status);
            }
            if close && tab.w >= 28. * k {
                self.surface.button(ui, Rect::new(tab.right() - 24. * k, r.y + 7. * k, 20. * k, 20. * k), Action::Close(t.id), l.t(L::CloseTab), "×")
            }
        }
        ui.gfx.dl.confine(first, viewport);
        self.surface.clip(Some(r));
        let mut x = if over { viewport.right() } else { end };
        if over {
            for (d, label, text) in [(-1, L::Prev, "‹"), (1, L::More, "›")] {
                let available = if d < 0 { offset > 0. } else { offset < (count * tw - room).max(0.) };
                self.surface.button(ui, Rect::new(x, r.y, 24. * k, h), if available { Action::ScrollTabs(id, d) } else { Action::Disabled }, l.t(label), text);
                x += 24. * k
            }
        }
        let (action, label) = if self.settings.preferred_provider().is_some() { (Action::New(id), L::New) } else { (Action::ManageProviders, L::EnableProvider) };
        self.surface.button(ui, Rect::new(x, r.y, 36. * k, h), action, l.t(label), "＋");
        if dot {
            self.dot_button(ui, Rect::new(x + 36. * k, r.y + k, dot_width, h - 2. * k));
        }
        if let Some((session, label, name, width, text)) = request {
            let area = Rect::new(r.right() - zoom_width - width, r.y, width, h);
            self.surface.button(ui, area, Action::Working(session), &name, "");
            prompt_label(ui, area.inset(7. * k, 0.), label, &text);
        }
        if zoom_width > 0. {
            let area = Rect::new(r.right() - zoom_width, r.y, zoom_width, h);
            let zoomed = self.zoomed.is_some();
            self.surface.button(ui, area, Action::ZoomPane(id), l.t(if zoomed { L::RestorePanes } else { L::ZoomPane }), "");
            let edge = if zoomed { 2. } else { 7. };
            let end = 9. - edge;
            for (dx, dy) in [(-k, -k), (k, -k), (k, k), (-k, k)] {
                let pt = |x: f32, y: f32| (area.x + 17. * k + x * dx, area.y + 17. * k + y * dy);
                ui.gfx.dl.polyline(&[pt(edge, end), pt(edge, edge), pt(end, edge)], 1.4 * k, p.secondary);
            }
        }
        ui.gfx.dl.rect(Rect::new(r.x, r.y + h - k, r.w, k), p.border)
    }
    fn preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some((x, y)) = self.pointer.filter(|_| matches!(&self.capture,Some(Capture::Drag(d)) if d.moving)) else {
            self.transitions.preview(ui, None);
            return;
        };
        let mut target = None;
        let k = ui.scale;
        let p = ui.palette;
        let speed = self.drag_target(Point { x, y });
        let Some(Capture::Drag(d)) = &mut self.capture else { return };
        let dt = d.last_frame.replace(ui.now).map_or(0., |last| ui.now.saturating_duration_since(last).as_secs_f32().min(0.05));
        let Some(Capture::Drag(d)) = &self.capture else { return };
        let title = if d.unavailable {
            Some(ui.say("Cannot split here", "Разделение недоступно").into())
        } else if let Action::Tab(t) = d.origin {
            self.session(t).and_then(|id| self.chats.get(&id)).map(|c| self.codex_tab_title(c, self.lang()))
        } else {
            None
        }
        .unwrap_or(self.lang().t(L::New).into());
        if !self.on_side(x, y) && !d.unavailable {
            match d.dest {
                Some(Destination::Strip { pane, index }) => {
                    if let Some(rail) = self.rails.get_mut(&pane) {
                        if rail.body.contains(Point { x, y }) {
                            let body = rect(rail.body);
                            target = Some(body)
                        }
                        let pos = rail.tabs.get(index).map(|a| a.x).or_else(|| rail.tabs.last().map(|a| a.x + a.w)).unwrap_or(rail.strip.x);
                        target.get_or_insert(Rect::new(pos, rail.strip.y, 2. * k, rail.strip.h));
                        let before = rail.offset;
                        rail.offset = (rail.offset + speed * k * dt).clamp(0., rail.max);
                        if before != rail.offset || dt == 0. && speed != 0. {
                            ui.animate()
                        }
                    }
                }
                Some(Destination::Edge { pane, side }) => {
                    if let Some(a) = self.solved.area(pane) {
                        let mut r = rect(a);
                        match side {
                            Side::Left | Side::Right => {
                                r.w *= 0.5;
                                if side == Side::Right {
                                    r.x += r.w
                                }
                            }
                            _ => {
                                r.h *= 0.5;
                                if side == Side::Bottom {
                                    r.y += r.h
                                }
                            }
                        }
                        target = Some(r)
                    }
                }
                _ => {}
            }
        }
        self.transitions.preview(ui, target);
        let right = self.space.x + self.space.w - 164. * k;
        let bottom = self.space.y + self.space.h - 34. * k;
        let ghost = Rect::new((x + 10. * k).min(right), (y + 12. * k).min(bottom), 160. * k, 30. * k);
        ui.gfx.dl.round_rect(ghost, p.pressed.alpha(220), 6. * k);
        center(ui, ghost.inset(8. * k, 0.), &title, Style::Control, if d.unavailable { p.red } else { p.text })
    }
}
pub(super) fn copy_alpha(elapsed: Duration, animate: bool) -> f32 {
    let ms = elapsed.as_secs_f32() * 1000.;
    if ms >= 1420. {
        0.
    } else if !animate {
        1.
    } else if ms < 120. {
        1. - (1. - ms / 120.).powi(3)
    } else {
        ((1420. - ms) / 200.).min(1.).powi(3)
    }
}

pub(super) fn brand<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect) {
    const KEY: u64 = 0xf867_bb96_41c5_09a7;
    if ui.gfx.image(KEY, r) {
        return;
    }
    let data = include_bytes!("../../../../assets/icon/hicolor/96x96/apps/syntra.png");
    let Ok(mut decoder) = png::Decoder::new(std::io::Cursor::new(data)).read_info() else { return };
    let mut bytes = vec![0; 96 * 96 * 4];
    let Ok(info) = decoder.next_frame(&mut bytes) else { return };
    let pixels = match info.color_type {
        png::ColorType::Rgb => bytes[..info.buffer_size()].as_chunks::<3>().0.iter().flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255]).collect(),
        png::ColorType::Rgba => bytes,
        _ => return,
    };
    if ui.gfx.textures.insert(KEY, info.width, info.height, pixels).is_ok() {
        ui.gfx.image(KEY, r);
    }
}

pub(super) fn notice_lines<'a, B: TextBackend>(ui: &mut Ui<'_, B>, text: &'a str, width: f32, style: Style, lines: &mut [&'a str]) -> usize {
    let mut rest = text.trim();
    let mut count = 0;
    while !rest.is_empty() && count < lines.len() {
        let (mut head, mut tail) = if count + 1 == lines.len() { (rest, "") } else { wrap_line(ui, rest, width, style) };
        if !tail.is_empty() {
            if let Some(split) = head.rfind(". ") {
                let sentence = &rest[split + 2..];
                if !sentence.contains(['\n', '\r']) && ui.measure(sentence, style) <= width {
                    head = &rest[..=split];
                    tail = sentence.trim_start();
                }
            }
        }
        lines[count] = head;
        count += 1;
        rest = tail;
    }
    count
}

pub(super) fn wrap_line<'a, B: TextBackend>(ui: &mut Ui<'_, B>, s: &'a str, width: f32, style: Style) -> (&'a str, &'a str) {
    use unicode_segmentation::UnicodeSegmentation;
    let line = s.lines().next().unwrap_or_default();
    if ui.measure(line, style) <= width {
        return (line, s[line.len()..].trim_start());
    }
    let at = ui.gfx.hit(line, ui.style(style), width).min(line.len());
    let mut end = line.floor_char_boundary(at);
    while end > 0 && ui.measure(&line[..end], style) > width {
        end = line[..end].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }
    if let Some(at) = line[..end].rfind(char::is_whitespace).filter(|at| *at > 0) {
        end = at
    }
    if end == 0 {
        end = line.graphemes(true).next().map_or(0, str::len)
    }
    (&line[..end], s[end..].trim_start())
}

fn sidebar_icon<B: TextBackend>(ui: &mut Ui<'_, B>, icon: L, x: f32, y: f32) {
    let k = ui.scale;
    let color = if icon == L::New { ui.palette.accent } else { ui.palette.secondary };
    let stroke = 1.35 * k;
    let rect = |dx: f32, dy: f32, w: f32, h: f32| Rect::new(x + dx * k, y + dy * k, w * k, h * k);
    let dl = &mut ui.gfx.dl;
    match icon {
        L::New | L::EnableProvider => {
            dl.round_rect(rect(-6., -0.7, 12., 1.4), color, k);
            dl.round_rect(rect(-0.7, -6., 1.4, 12.), color, k)
        }
        L::Search => {
            dl.ring(rect(-7., -7., 11., 11.), color, stroke);
            dl.polyline(&[(x + 2.25 * k, y + 2.25 * k), (x + 6. * k, y + 6. * k)], stroke, color)
        }
        L::Add => {
            for dx in [-6.5, 1.] {
                for dy in [-6.5, 1.] {
                    dl.outline(rect(dx, dy, 5.5, 5.5), color, 1.5 * k, stroke)
                }
            }
        }
        L::Archive => {
            dl.outline(rect(-6., -3., 12., 9.), color, 1.5 * k, stroke);
            dl.outline(rect(-7., -6., 14., 4.), color, k, stroke);
            dl.round_rect(rect(-2., 0., 4., 1.4), color, k)
        }
        L::Settings => {
            let outline: [_; 33] = std::array::from_fn(|i| {
                let (s, c) = ((i as f32 - 0.5) * std::f32::consts::TAU / 32.).sin_cos();
                let radius = k * if i % 4 < 2 { 7. } else { 5.6 };
                (x + c * radius, y + s * radius)
            });
            dl.polyline(&outline, stroke, color);
            dl.ring(rect(-2.8, -2.8, 5.6, 5.6), color, stroke)
        }
        _ => {}
    }
}
fn describe_mark(node: &mut Node, l: Lang, state: Option<L>) {
    if let Some(label) = state {
        node.name.push_str(" · ");
        node.name.push_str(l.t(label));
    }
    node.help = Some(node.name.clone());
}

fn chat_label(c: &Chat) -> Option<L> {
    c.pending_label().or_else(|| c.notice.mark().map(attention::Mark::label)).or_else(|| (c.work_activity() == Activity::Running).then_some(L::Running))
}

fn reserve_status<B: TextBackend>(ui: &mut Ui<'_, B>, title: &mut Rect, state: Option<L>) {
    let k = ui.scale;
    let Some(label) = state else { return };
    if matches!(label, L::NeedsReply | L::NeedsPermission) {
        let full = Lang(ui.russian).t(label);
        let short = if label == L::NeedsReply { ui.say("Question", "Вопрос") } else { ui.say("Approval", "Разрешение") };
        let reserve = if title.w >= 202. * k { 100. } else { 58. };
        let room = title.w - reserve * k * ui.text_scale.max(1.);
        let (text, width) = [full, short].into_iter().map(|t| (t, ui.measure(t, Style::Caption) + 19. * k)).find(|(_, w)| *w <= room).unwrap_or(("", 14. * k));
        prompt_label(ui, Rect::new(title.right() - width, title.y, width, title.h), label, text);
        title.w = (title.w - width - 7. * k).max(0.);
    } else {
        mark(ui, state, title.right() - 5. * k, title.y + title.h * 0.5);
        title.w = (title.w - 14. * k).max(0.);
    }
}

fn prompt_label<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, label: L, text: &str) -> f32 {
    let k = ui.scale;
    let amber = ui.palette.amber;
    let cy = r.y + r.h * 0.5;
    let ring = Rect::new(r.x, cy - 7. * k, 14. * k, 14. * k);
    ui.gfx.dl.ring(ring, amber, 1.35 * k);
    let x = ring.x + 7. * k;
    if label == L::NeedsReply {
        let points = [(-2., -2.), (-1.6, -3.), (-0.4, -3.6), (1., -3.5), (2., -2.6), (2., -1.3), (0., 0.4), (0., 1.3)].map(|(dx, dy)| (x + dx * k, cy + dy * k));
        ui.gfx.dl.polyline(&points, 1.35 * k, amber);
    } else {
        ui.gfx.dl.round_rect(Rect::new(x - 0.8 * k, cy - 4. * k, 1.6 * k, 5.4 * k), amber, 0.8 * k);
    }
    ui.gfx.dl.circle(Rect::new(x - k, cy + 2.4 * k, 2. * k, 2. * k), amber);
    if text.is_empty() {
        return ring.w;
    }
    18. * k + ui.label(Rect::new(r.x + 18. * k, r.y, (r.w - 18. * k).max(0.), r.h), text, Style::Caption, amber)
}

fn mark<B: TextBackend>(ui: &mut Ui<'_, B>, label: Option<L>, x: f32, y: f32) -> Option<L> {
    let p = ui.palette;
    let k = ui.scale;
    let label = label?;
    let r = Rect::new(x - 4. * k, y - 4. * k, 8. * k, 8. * k);
    match label {
        L::Attention => ui.gfx.dl.polyline(&[(x, r.y), (r.right(), y), (x, r.bottom()), (r.x, y), (x, r.y)], 1.5 * k, p.amber),
        L::ChatFailed => {
            let top = (x, y - 5. * k);
            ui.gfx.dl.polyline(&[top, (x + 5. * k, r.bottom()), (x - 5. * k, r.bottom()), top], 1.5 * k, p.red);
        }
        L::Running => ui.gfx.dl.ring(r, p.green, 1.8 * k),
        _ => ui.gfx.dl.circle(r.inset(k / 2., k / 2.), p.blue),
    }
    Some(label)
}
