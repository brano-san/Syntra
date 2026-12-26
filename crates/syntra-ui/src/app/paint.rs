use super::*;
use std::hash::{Hash, Hasher, DefaultHasher};
pub(super) fn center<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, text: &str, role: Style, color: Color) {
    let w = ui.measure(text, role);
    ui.label(Rect::new(r.x + (r.w - w).max(0.) * 0.5, r.y, r.w, r.h), text, role, color);
}
impl Surface {
    pub(super) fn clip(&mut self, clip: Option<Rect>) {
        self.clip = clip;
        self.hits.set_clip(clip)
    }
    pub(super) fn group(&mut self, role: Role, name: &str, r: Rect, region: Region, key: u64) {
        let parent = if role == Role::TabList { self.parent } else { 1 };
        self.parent = key;
        self.region = Some(region);
        self.tree.nodes.push(Node::new(key, Some(parent), role, name, r))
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
            Action::Tab(t) | Action::Close(t) => t.hash(&mut hasher),
            Action::Expand(p) => p.hash(&mut hasher),
            Action::Reveal(s, b) => {
                s.hash(&mut hasher);
                b.hash(&mut hasher)
            }
            Action::Field(f) => f.hash(&mut hasher),
            Action::Doc(id) | Action::Attach(id) => id.hash(&mut hasher),
            Action::Queue(id, message, action) => (id, message, action).hash(&mut hasher),
            Action::Submit(id, steer) => (id, steer).hash(&mut hasher),
            Action::Stop(id, conn, turn) => (id, conn, turn).hash(&mut hasher),
            Action::Remove(id, i, revision) | Action::Inspect(id, i, revision) => (id, i, revision).hash(&mut hasher),
            Action::Answer(id, approval, option) => (id, approval, option).hash(&mut hasher),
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
        let mut n = Node::new(id, Some(self.parent), role, name, bounds);
        n.focusable = !matches!(a, Action::Disabled | Action::Focus(_)) && (a != Action::Dismiss || role != Role::Pane);
        n.enabled = a != Action::Disabled;
        self.hits.add(bounds, cursor, self.actions.len());
        self.actions.push((id, a, self.region.unwrap_or(Region::Title)));
        self.tree.nodes.push(n);
        self.tree.nodes.last_mut()
    }
    pub(super) fn button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, a: Action, name: &str, text: &str) {
        let p = ui.palette;
        if ui.hovered(r) && a != Action::Disabled {
            ui.gfx.dl.round_rect(r.inset(1., 2.), p.hover, 5. * ui.scale)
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
        self.doc_nodes.clear();
        for (key, image) in std::mem::take(&mut self.images) {
            if gfx.textures.insert(key, image.width, image.height, image.rgba).is_err() {
                self.error(self.lang().t(L::IconError))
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
            pointer: self.pointer.filter(|_| self.popup.is_none()),
            russian: l.0,
            animate: self.motion && !self.settings.reduce_motion && !self.navigation.hidden,
            next_frame: None,
        };
        let mut ime = None;
        let bar = 36. * k;
        let side = if self.settings.sidebar_open { self.settings.sidebar_width * k } else { 0. };
        let min = MinSize { w: MIN.w * k, h: MIN.h * k };
        self.space = Area { x: side, y: bar, w: (w - side).max(0.), h: (h - bar).max(0.) };
        self.layout.solve_into(self.space, min, k, &mut self.solved);
        self.crowded = side > 0. && self.solved.overflow;
        self.drawer &= self.crowded;
        self.overlay = self.drawer;
        let side = if self.crowded && !self.drawer { 0. } else { side };
        if self.crowded {
            self.space.x = 0.;
            self.space.w = w;
            self.layout.solve_into(self.space, min, k, &mut self.solved)
        }
        let surface = &mut self.surface;
        surface.hits.clear();
        surface.actions.clear();
        surface.tree.nodes.clear();
        surface.tree.focus = None;
        surface.tree.nodes.push(Node::new(1, None, Role::Window, "Syntra", self.size));
        surface.parent = 1;
        surface.region = Some(Region::Title);
        ui.gfx.dl.rect(Rect::new(0., 0., w, bar), window);
        for (i, (hint, label, a)) in [(L::Sidebar, "◫", Action::Sidebar), (L::Back, "←", Action::Back(true)), (L::Forward, "→", Action::Back(false))].into_iter().enumerate() {
            let r = Rect::new((6. + i as f32 * 32.) * k, 2. * k, 32. * k, 32. * k);
            let unavailable = matches!(a,Action::Back(true) if self.past.is_empty()) || matches!(a,Action::Back(false) if self.future.is_empty());
            surface.button(&mut ui, r, if unavailable { Action::Disabled } else { a }, l.t(hint), label)
        }
        center(&mut ui, Rect::new(138. * k, 0., (w - 276. * k).max(0.), bar), "Syntra", Style::Control, p.secondary);
        for (i, (hit, hint, label)) in [(HitArea::Close, L::Close, "×"), (HitArea::Maximize, if info.maximized { L::Restore } else { L::Maximize }, if info.maximized { "❐" } else { "□" }), (HitArea::Minimize, L::Minimize, "−")].into_iter().enumerate() {
            let r = Rect::new(w - (i + 1) as f32 * 46. * k, 0., 46. * k, bar);
            surface.button(&mut ui, r, Action::Window(hit), l.t(hint), label)
        }
        if let Some(message) = &self.held {
            let message = l.pick(message);
            let area = Rect::new(0., bar, w, (h - bar).max(0.));
            ui.gfx.dl.rect(area, chat);
            if !message.is_empty() {
                center(&mut ui, area.inset(24. * k, 0.), &message, Style::Control, p.secondary);
                self.surface.tree.nodes.push(Node::new(3, Some(1), Role::Alert, message.as_ref(), area));
            }
            return FrameOutcome { next: ui.next_frame, ime: None };
        }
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
            if let Some(s) = session.filter(|_| focused && r.h > 34. * k && (!self.overlay || r.right() > side)) {
                self.acknowledge(s);
            }
            if alpha {
                ui.gfx.dl.rect(Rect::new(r.x, r.y + 34. * k, r.w, (r.h - 34. * k).max(0.)), chat);
            }
            self.tabs(&mut ui, id, r);
            self.surface.parent = id.0;
            if let Some(s) = session {
                self.body(&mut ui, s, Rect::new(r.x, r.y + 34. * k, r.w, (r.h - 34. * k).max(0.)), focused && id == self.layout.focused(), &mut ime);
                self.draw_suggestions(&mut ui, s, r)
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
        if side > 0. {
            self.sidebar(&mut ui, Rect::new(0., bar, side.min(w), (h - bar).max(0.)))
        } else {
            self.navigation.sleep(&mut self.effects);
        }
        self.preview(&mut ui);
        if self.popup.is_some() {
            ui.pointer = self.pointer;
            self.draw_popup(&mut ui, &mut ime)
        }
        self.focus_and_tip(&mut ui);
        if let Some((msg, until)) = &self.toast {
            if *until > info.now {
                let msg = &l.pick(msg);
                let rw = (ui.measure(msg, Style::Control) + 32. * k).min(w - 16. * k);
                let r = Rect::new((w - rw) / 2., h - 62. * k, rw, 38. * k);
                ui.gfx.dl.shadow(r, p.shadow, 8. * k, 12. * k);
                ui.gfx.dl.round_rect(r, p.input, 8. * k);
                ui.gfx.dl.outline(r, p.red, 8. * k, k);
                center(&mut ui, r.inset(8. * k, 0.), msg, Style::Control, p.text);
                self.surface.tree.nodes.push(Node::new(3, Some(1), Role::Alert, msg.as_ref(), r));
                ui.wake_in(*until - info.now)
            } else {
                self.toast = None
            }
        }
        if let Some(deadline) = self.discovery.filter(|_| !self.waiting_folders.is_empty()) {
            if info.now >= deadline {
                self.finish_discovery();
                ui.wake_in(Duration::ZERO)
            } else {
                ui.wake_in(deadline - info.now)
            }
        }
        if self.folders.front().is_some_and(|f| f.deadline <= info.now) {
            self.folders.retain(|f| f.deadline > info.now);
            self.error(l.t(L::FolderTimeout));
            ui.wake_in(Duration::ZERO)
        }
        if let Some(folder) = self.folders.front() {
            ui.wake_in(folder.deadline - info.now)
        }
        if let Some(next) = self.save_due(info.now, false) {
            ui.wake_in(next)
        }
        self.budget();
        if !self.queue.is_empty() {
            ui.wake_in(Duration::ZERO)
        }
        self.refresh_docs = false;
        FrameOutcome { next: ui.next_frame, ime }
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
        let Some((x, y)) = self.pointer.filter(|_| self.capture.is_none() && self.hover.is_some()) else { return };
        let Some(hit) = self.surface.hits.at(x, y) else { return };
        let (id, a, _) = &self.surface.actions[hit.action];
        if matches!(a, Action::Dismiss | Action::Doc(_) | Action::Focus(_) | Action::Field(_) | Action::Divider(..) | Action::Resize) {
            return;
        }
        if self.hover_id != Some(*id) {
            return;
        }
        let Some(n) = self.surface.tree.nodes.iter().find(|n| n.id == *id) else { return };
        let delay = Duration::from_millis(550);
        let elapsed = ui.now.saturating_duration_since(self.hover_since);
        if elapsed < delay {
            ui.wake_in(delay - elapsed);
            return;
        }
        let msg = n.help.as_deref().unwrap_or(&n.name);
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
    fn sidebar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect) {
        if self.sidebar_dirty {
            self.rebuild_sidebar()
        }
        let k = ui.scale;
        let l = self.lang();
        let p = ui.palette;
        if self.overlay {
            ui.gfx.dl.shadow(side, p.shadow, 0., 16. * k)
        }
        let faint = self.settings.appearance.transparent && ui.gfx.supports_transparency && !self.overlay;
        let a = if faint { ((self.settings.appearance.sidebar.clamp(65, 100) as u16 * 255 + 50) / 100) as u8 } else { 255 };
        ui.gfx.dl.rect(side, p.sidebar.alpha(a));
        ui.gfx.dl.rect(Rect::new(side.right() - k, side.y, k, side.h), p.border);
        self.surface.hits.set_layer(1);
        self.surface.group(Role::Tree, l.t(L::Projects), side, Region::Sidebar, 2);
        self.surface.put(side, Action::Disabled, Role::Pane, l.t(L::Projects));
        for (hint, a, y) in [
            (L::New, Action::New(self.layout.focused()), side.y + 8. * k),
            (L::Search, Action::Open(Panel::Palette), side.y + 40. * k),
            (L::Add, Action::Add(None), side.y + 72. * k),
            (L::Archive, Action::Archive, side.bottom() - 72. * k),
            (L::Settings, Action::Open(Panel::Settings), side.bottom() - 40. * k),
        ] {
            let r = Rect::new(8. * k, y, side.w - 16. * k, 32. * k);
            if ui.hovered(r) || a == Action::Archive && self.archive {
                ui.gfx.dl.round_rect(r, p.hover, 6. * k)
            }
            sidebar_icon(ui, hint, r.x + 16. * k, y + 16. * k);
            ui.label(Rect::new(r.x + 36. * k, y, r.w - 40. * k, r.h), l.t(hint), Style::Control, p.text);
            self.surface.put(r, a, Role::Button, l.t(hint));
        }
        let work_height = self.working_section(ui, side);
        let short = side.h < 246. * k;
        let offset = if short { 104. } else { 140. } * k;
        let view = Rect::new(0., side.y + offset, side.w, (side.h - offset - 72. * k - work_height - if work_height > 0. { 7. * k } else { 0. }).max(0.));
        if !short {
            ui.label(Rect::new(18. * k, view.y - 30. * k, side.w - 36. * k, 26. * k), l.t(if self.archive { L::Archive } else { L::Projects }), Style::Caption, p.secondary);
        }
        let h = (if self.settings.appearance.compact { 26. } else { 30. } * k).max(ui.line_height(Style::Control) + 4. * k);
        self.side_max = (self.sidebar_rows.len() as f32 * h - view.h).max(0.);
        self.side_scroll = self.side_scroll.min(self.side_max);
        self.surface.clip(Some(view));
        let first = ui.gfx.dl.instances.len();
        let start = (self.side_scroll / h) as usize;
        let end = (start + (view.h / h).ceil() as usize + 1).min(self.sidebar_rows.len());
        self.watch_projects(start..end);
        self.navigation.waves.retain(|id, _| self.sidebar_rows[start..end].iter().any(|(_, s)| s == &Some(*id)));
        for i in start..end {
            let (project, session) = self.sidebar_rows[i];
            let r = Rect::new(8. * k, view.y + i as f32 * h - self.side_scroll, side.w - 16. * k, h);
            let sel = session.is_some() && session == self.current();
            if sel || ui.hovered(r) {
                ui.gfx.dl.round_rect(r, if sel { p.pressed } else { p.hover }, 6. * k)
            }
            if let Some(c) = session.and_then(|id| self.chats.get(&id)) {
                let title = c.title(l);
                let id = c.meta.id;
                if c.meta.pinned {
                    center(ui, Rect::new(17. * k, r.y, 16. * k, h), "◆", Style::Caption, p.secondary)
                }
                let label = Rect::new(42. * k, r.y, side.w - 78. * k, h);
                if r.y < view.bottom() && r.bottom() > view.y {
                    navigation::title(&mut self.navigation, ui, c, label, &title, self.settings.appearance.shimmer);
                }
                let mark = mark(ui, chat_label(c), r.right() - 14. * k, r.y + h * 0.5);
                if let Some(n) = self.surface.put(r, Action::Reveal(id, None), Role::TreeItem, &title) {
                    n.selected = Some(sel);
                    describe_mark(n, l, mark);
                }
            } else if let Some(pr) = self.projects.iter().find(|pr| pr.id == project) {
                ui.gfx.dl.chevron((20. * k, r.y + 14. * k), 8. * k, if pr.collapsed { 0. } else { 90. }, 1.3 * k, p.secondary);
                self.icon(ui, project, Rect::new(32. * k, r.y + 6. * k, 16. * k, 16. * k));
                let label = self.project_label(pr);
                let mut name_rect = Rect::new(56. * k, r.y, side.w - 80. * k, h);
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
            let h = view.h * view.h / (view.h + self.side_max);
            ui.gfx.dl.round_rect(Rect::new(side.right() - 5. * k, view.y + (view.h - h) * self.side_scroll / self.side_max, 3. * k, h), p.track, 2. * k)
        }
        self.surface.put(Rect::new(side.right() - 4. * k, side.y, 7. * k, side.h), Action::Resize, Role::Splitter, l.t(L::Resize));
    }
    fn working_section<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect) -> f32 {
        let k = ui.scale;
        let p = ui.palette;
        let all = self.navigation.working.len();
        if self.archive || !self.settings.working || all == 0 || side.h < 330. * k {
            return 0.;
        }
        let open = self.settings.working_open;
        let rows = if open { all.min((((side.h / k - 300.) / 130.).ceil() as usize).clamp(1, 3)) } else { 0 };
        let height = (36. + rows as f32 * 46.) * k;
        let head = Rect::new(8. * k, side.bottom() - 72. * k - height, side.w - 16. * k, 32. * k);
        let label = if ui.russian { format!("В работе  {all}") } else { format!("Working  {all}") };
        ui.gfx.dl.rect(Rect::new(16. * k, head.y, side.w - 32. * k, k), p.border);
        if ui.hovered(head) {
            ui.gfx.dl.round_rect(head, p.hover, 5. * k)
        }
        ui.gfx.dl.chevron((20. * k, head.y + 16. * k), 8. * k, if open { 90. } else { 0. }, 1.3 * k, p.secondary);
        ui.label(Rect::new(34. * k, head.y, head.w - 64. * k, head.h), &label, Style::Caption, p.secondary);
        if let Some(node) = self.surface.put(head, Action::FoldWorking, Role::Button, &label) {
            node.expanded = Some(open)
        }
        if rows < all {
            self.surface.button(ui, Rect::new(head.right() - 32. * k, head.y, 32. * k, head.h), Action::Open(Panel::Working), ui.say("All active chats", "Все активные чаты"), "…");
        }
        for (i, id) in self.navigation.working.iter().take(rows).enumerate() {
            let Some(c) = self.chats.get(id) else { continue };
            let Some(project) = self.projects.iter().find(|p| p.id == c.meta.project) else { continue };
            let r = Rect::new(head.x, head.bottom() + 46. * k * i as f32, head.w, 45. * k);
            if ui.hovered(r) {
                ui.gfx.dl.round_rect(r, p.hover, 5. * k)
            }
            self.icon(ui, project.id, Rect::new(r.x + 9. * k, r.y + 7. * k, 16. * k, 16. * k));
            let title = c.title(self.lang());
            let mut detail = self.working_detail(c, project, ui.now_ms);
            if let Some(started) = c.work_start().filter(|_| !self.navigation.hidden && c.work_activity() == Activity::Running) {
                let ms = ui.now_ms.saturating_sub(started).max(0) as u64;
                ui.wake_in(Duration::from_millis(60_000 - ms % 60_000));
            }
            ui.label(Rect::new(r.x + 34. * k, r.y + 2. * k, r.w - 60. * k, 21. * k), &title, Style::Control, p.text);
            ui.label(Rect::new(r.x + 34. * k, r.y + 22. * k, r.w - 40. * k, 19. * k), &detail, Style::Caption, p.secondary);
            let state = mark(ui, chat_label(c), r.right() - 14. * k, r.y + 13. * k);
            if let Some(n) = self.surface.put(r, Action::Working(*id), Role::Button, &title) {
                describe_mark(n, Lang(ui.russian), state);
                detail.push_str(&format!(" · {} · {}", c.meta.provider.label(), Lang(ui.russian).target(&c.meta.root.target)));
                n.help = Some(format!("{title}\n{detail}"));
            }
        }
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
        if ui.hovered(r) && !pr.archived && right - name.x > 54. * k {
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
        let over = count * 128. * k > r.w - 36. * k;
        let room = (r.w - if over { 84. * k } else { 36. * k }).max(1.);
        let tw = (room / count).clamp(128. * k, 220. * k).min(room);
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
        rail.tabs.clear();
        let offset = rail.offset;
        let viewport = Rect::new(r.x, r.y, room, h);
        self.surface.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        for (i, t) in pane.tabs.iter().enumerate() {
            let tab = Rect::new(r.x + i as f32 * tw - offset, r.y, tw, h);
            if let Some(rail) = self.rails.get_mut(&id) {
                rail.tabs.push(area(tab));
            }
            if tab.right() <= viewport.x || tab.x >= viewport.right() {
                continue;
            }
            let active = Some(t.id) == pane.active;
            let hot = ui.hovered(tab);
            let tile = tab.inset(2. * k, 3. * k);
            if active || hot {
                ui.gfx.dl.round_rect(tile, if active { p.selected } else { p.hover }, 6. * k)
            }
            if active && self.layout.focused() == id {
                ui.gfx.dl.outline(tile, p.focus, 6. * k, k);
            }
            let chat = self.session(t.id).and_then(|id| self.chats.get(&id));
            let title = chat.map_or(l.t(L::New).into(), |c| c.title(l));
            let mut x = tab.x + 10. * k;
            if let Some(c) = chat.filter(|c| c.meta.project.0 != 0) {
                if self.settings.project_icons && tab.w >= 80. * k {
                    self.icon(ui, c.meta.project, Rect::new(x, r.y + 9. * k, 16. * k, 16. * k));
                    x += 22. * k
                }
            }
            if t.pinned {
                center(ui, Rect::new(x, r.y, 12. * k, h), "◆", Style::Caption, p.secondary);
                x += 14. * k;
            }
            let close = active || hot || self.settings.always_close;
            let mut end = tab.right() - 27. * k;
            let status = mark(ui, chat.and_then(chat_label), end - 5. * k, tab.y + h * 0.5);
            if status.is_some() {
                end -= 14. * k
            }
            ui.label(Rect::new(x, r.y, (end - x).max(0.), h), &title, Style::Control, p.text);
            if let Some(n) = self.surface.put(tab, Action::Tab(t.id), Role::Tab, &title) {
                n.selected = Some(active);
                describe_mark(n, l, status);
            }
            if close {
                self.surface.button(ui, Rect::new(tab.right() - 24. * k, r.y + 7. * k, 20. * k, 20. * k), Action::Close(t.id), l.t(L::CloseTab), "×")
            }
        }
        ui.gfx.dl.confine(first, viewport);
        self.surface.clip(Some(r));
        let mut x = r.x + (tw * count).min(room);
        if over {
            for (d, label, text) in [(-1, L::Prev, "‹"), (1, L::More, "›")] {
                let available = if d < 0 { offset > 0. } else { offset < (count * tw - room).max(0.) };
                self.surface.button(ui, Rect::new(x, r.y, 24. * k, h), if available { Action::ScrollTabs(id, d) } else { Action::Disabled }, l.t(label), text);
                x += 24. * k
            }
        }
        self.surface.button(ui, Rect::new(x, r.y, 36. * k, h), Action::New(id), l.t(L::New), "＋");
        ui.gfx.dl.rect(Rect::new(r.x, r.y + h - k, r.w, k), p.border)
    }
    fn preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some((x, y)) = self.pointer else { return };
        let k = ui.scale;
        let p = ui.palette;
        if !matches!(&self.capture,Some(Capture::Drag(d)) if d.moving) {
            return;
        }
        let speed = self.drag_target(Point { x, y });
        let Some(Capture::Drag(d)) = &self.capture else { return };
        let title = if let Action::Tab(t) = d.origin { self.session(t).and_then(|id| self.chats.get(&id)).map(|c| c.title(self.lang())) } else { None }.unwrap_or(self.lang().t(L::New).into());
        if !self.on_side(x, y) {
            match d.dest {
                Some(Destination::Strip { pane, index }) => {
                    if let Some(rail) = self.rails.get_mut(&pane) {
                        if rail.body.contains(Point { x, y }) {
                            let body = rect(rail.body);
                            ui.gfx.dl.rect(body, p.drop);
                            ui.gfx.dl.outline(body, p.accent, 0., k)
                        }
                        let pos = rail.tabs.get(index).map(|a| a.x).or_else(|| rail.tabs.last().map(|a| a.x + a.w)).unwrap_or(rail.strip.x);
                        ui.gfx.dl.rect(Rect::new(pos, rail.strip.y, 2. * k, rail.strip.h), p.accent);
                        let before = rail.offset;
                        rail.offset = (rail.offset + speed * k / 60.).clamp(0., rail.max);
                        if before != rail.offset {
                            ui.wake_in(Duration::from_millis(16))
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
                        ui.gfx.dl.rect(r, p.drop);
                        ui.gfx.dl.outline(r, p.accent, 0., k)
                    }
                }
                _ => {}
            }
        }
        let right = self.space.x + self.space.w - 164. * k;
        let bottom = self.space.y + self.space.h - 34. * k;
        let ghost = Rect::new((x + 10. * k).min(right), (y + 12. * k).min(bottom), 160. * k, 30. * k);
        ui.gfx.dl.round_rect(ghost, p.pressed.alpha(220), 6. * k);
        center(ui, ghost.inset(8. * k, 0.), &title, Style::Control, p.text)
    }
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
        L::New => {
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
    c.mark().map(attention::Mark::label).or_else(|| (c.work_activity() == Activity::Running).then_some(L::Running))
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
impl App {
    fn body<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, r: Rect, focused: bool, ime: &mut Option<Rect>) {
        let folder = self.folder_status(id);
        let Some(c) = self.chats.get_mut(&id) else { return };
        let p = ui.palette;
        let k = ui.scale;
        let l = Lang(ui.russian);
        let pad = if r.w < 240. * k {
            6.
        } else if r.w < 420. * k {
            12.
        } else {
            20.
        } * k;
        let w = (r.w - 2. * pad).clamp(1., 760. * k);
        let x = r.x + (r.w - w) * 0.5;

        self.surface.region = Some(Region::Composer);
        let new = !c.started;
        let chip = if c.editor.draft.attachments.is_empty() { 0. } else { 42. * k };
        let lines = c.editor.draft.text.split('\n').take(50).map(|s| (s.chars().take(4096).count() as f32 * 7. * k * ui.text_scale / (w - 96. * k).max(1.)).ceil().max(1.)).sum::<f32>();
        let split = w < (if l.0 { 475. } else { 335. }) * k && (new || r.h >= 218. * k);
        let footer = if split { 60. } else { 34. } * k;
        let suggesting = self.suggestions.as_ref().is_some_and(|s| s.session == id);
        let spacious = new && r.h >= footer + chip + (if suggesting { 185. } else { 140. }) * k;
        let min_height = (ui.line_height(Style::Prose) + 20. * k).max(44. * k) + chip;
        let height = if spacious { 112. * k + chip } else { (lines * ui.line_height(Style::Prose) + 20. * k + chip).clamp(min_height, (r.h * 0.4).max(min_height)) };
        let top = if new { r.y + ((r.h - height) * 0.46).max(if suggesting { 70. * k } else { 0. }).min(r.h - height - footer).max(0.) } else { r.bottom() - height - footer };
        let input = Rect::new(x, top, w, height);
        if new && top - r.y >= 68. * k && !suggesting {
            let rect = Rect::new(x, (top - 86. * k).max(r.y), w, 44. * k);
            let scale = ui.text_scale;
            let natural = ui.measure(l.t(L::Greeting), Style::Greeting);
            ui.text_scale *= ((w - 3. * k) / natural).clamp(0.55, 1.);
            center(ui, rect, l.t(L::Greeting), Style::Greeting, p.text);
            ui.text_scale = scale;
            self.surface.tree.nodes.push(Node::new(id.0 ^ 0x2000000000000000, Some(self.surface.parent), Role::Heading, l.t(L::Greeting), rect));
        }
        let focus = focused && self.focus == Region::Composer && self.popup.is_none() && self.focused.as_ref().is_none_or(|a| matches!(a, Action::Field(_)));
        ui.gfx.dl.round_rect(input, p.input, 14. * k);
        ui.gfx.dl.outline(
            input,
            if self.drop == Some(id) {
                p.accent
            } else if focus {
                p.focus
            } else {
                p.border
            },
            14. * k,
            k,
        );
        if let Some(node) = self.surface.put(input, Action::Field(Field::Composer(id)), Role::Edit, l.t(L::Prompt)) {
            node.value = Some(c.editor.draft.text[..c.editor.draft.text.floor_char_boundary(c.editor.draft.text.len().min(4096))].into())
        }
        let n = c.editor.draft.attachments.len();
        if n > 0 {
            let capacity = (((w - 16. * k) / (124. * k)) as usize).max(1);
            let visible = if n > capacity { capacity.saturating_sub(1) } else { n };
            let width = ((w - 16. * k) / n.min(capacity) as f32).min(200. * k);
            let chip_rect = |i: usize| Rect::new(x + 8. * k + i as f32 * width, top + 6. * k, (width - 4. * k).max(1.), 34. * k);
            for (i, a) in c.editor.draft.attachments.iter().take(visible).enumerate() {
                let r = chip_rect(i);
                ui.gfx.dl.round_rect(r, if ui.hovered(r) { p.hover } else { p.track }, 6. * k);
                let name = resources::filename(&a.source.path);
                let mut left = r.x + 6. * k;
                if a.image {
                    let key = if let Some(key) = self.thumbnails.get(&a.source) {
                        *key
                    } else {
                        if self.thumbnails.len() >= 256 {
                            self.thumbnails.clear()
                        }
                        let key = token();
                        self.thumbnails.insert(a.source.clone(), key);
                        self.effects.push(resources::decode(key, &a.source, 96));
                        key
                    };
                    if let Some(size) = resources::fit(&self.image_info, key, Rect::new(r.x + 3. * k, r.y + 3. * k, 28. * k, 28. * k)) {
                        if ui.gfx.image(key, size) {
                            self.surface.tree.nodes.push(Node::new(key ^ id.0.rotate_left(20) ^ (i as u64) << 40, Some(self.surface.parent), Role::Image, name, size));
                        } else {
                            self.thumbnails.remove(&a.source);
                            ui.wake_in(Duration::ZERO);
                        }
                    }
                    left += 30. * k;
                }
                let remove = Rect::new(r.right() - 26. * k, r.y, 26. * k, r.h);
                ui.label(Rect::new(left, r.y, (remove.x - left).max(1.), r.h), name, Style::Caption, p.text);
                if let Some(node) = self.surface.put(Rect::new(r.x, r.y, (r.w - remove.w).max(1.), r.h), Action::Inspect(id, i, c.editor.draft.revision), Role::Button, &format!("{} · {name}", l.t(L::Preview))) {
                    node.help = Some(a.source.path.to_string());
                }
                self.surface.button(ui, remove, Action::Remove(id, i, c.editor.draft.revision), &format!("{} · {name}", l.t(L::Remove)), "×");
            }
            if n > visible {
                let r = chip_rect(visible);
                ui.gfx.dl.round_rect(r, p.track, 6. * k);
                let name = format!("{} · {}", l.t(L::Attachments), n);
                self.surface.button(ui, r, Action::Open(Panel::Attachments(id)), &name, &name)
            }
        }
        let bottom = input.bottom() - 37. * k;
        self.surface.button(ui, Rect::new(x + 7. * k, bottom, 30. * k, 30. * k), if folder.is_some() { Action::Disabled } else { Action::Attach(id) }, l.t(L::Attach), "＋");
        let live = c.live();
        let filled = c.pending.is_none() && c.outbox.adding.is_none() && c.attaching == 0 && (!c.editor.draft.text.trim().is_empty() || n > 0);
        let steer = live.is_some() && c.can_steer() && filled;
        let edit = if spacious { Rect::new(x + 14. * k, top + 12. * k + chip, w - 28. * k, height - 54. * k - chip) } else { Rect::new(x + 42. * k, top + 10. * k + chip, (w - if steer { 126. * k } else { 86. * k }).max(1.), height - 20. * k - chip) };
        let hint = if let Some(status) = folder {
            l.t(status)
        } else if c.attaching > 0 {
            l.t(L::Attaching)
        } else if ui.measure(l.t(L::Prompt), Style::Prose) > edit.w {
            l.t(L::ShortPrompt)
        } else {
            l.t(L::Prompt)
        };
        if let Some(caret) = c.editor.draw(ui, edit, focus, hint) {
            *ime = Some(caret)
        }
        let send = Rect::new(input.right() - 38. * k, bottom, 30. * k, 30. * k);
        let (a, hint, glyph) = if let Some((conn, turn)) = live {
            if steer {
                self.surface.button(ui, Rect::new(send.x - 40. * k, bottom, 36. * k, 30. * k), if filled { Action::Submit(id, Some((conn, turn.clone()))) } else { Action::Disabled }, l.t(L::Steer), "↗")
            }
            if c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) {
                (Action::Stop(id, conn, turn), L::Stop, "■")
            } else {
                (Action::Disabled, L::UnsupportedStop, "■")
            }
        } else {
            (
                if folder.is_none() && (filled || c.meta.root.path.is_empty()) && c.pending.is_none() { Action::Submit(id, None) } else { Action::Disabled },
                if let Some(status) = folder {
                    status
                } else if c.attaching > 0 {
                    L::Attaching
                } else if c.pending.is_some() || c.outbox.adding.is_some() {
                    L::Waiting
                } else if !c.outbox.state.items.is_empty() {
                    L::QueueAdd
                } else {
                    L::Send
                },
                "↑",
            )
        };
        let enabled = a != Action::Disabled;
        ui.gfx.dl.circle(send, if enabled { p.accent } else { p.track });
        center(ui, send, glyph, Style::Strong, if enabled { p.on_accent } else { p.secondary });
        self.surface.put(send, a, Role::Button, l.t(hint));
        let project = self.projects.iter().find(|p| p.id == c.meta.project).map_or(l.t(L::Project), |p| &p.name);
        let models = models::catalogue(&self.setup, &c.meta);
        let target = l.target(&c.meta.root.target);
        let applied = c.applied();
        let next = c.next_settings();
        let (model, effort) = models::names(l, models, &next);
        let running = c.status.turn.as_ref().map(|_| models::names(l, models, applied));
        let differs = |now: fn(&(String, String)) -> &String, next: &String| running.as_ref().map(now).filter(|v| *v != next).map(String::as_str);
        let mut pos = x;
        let mut values = [
            (Selector::Project, L::Project, project, None),
            (Selector::Target, L::Target, &target, None),
            (Selector::Model, L::Model, model.as_str(), differs(|n| &n.0, &model)),
            (Selector::Effort, L::Effort, effort.as_str(), differs(|n| &n.1, &effort)),
            (Selector::Permission, L::Permissions, l.permission(next.permissions), (running.is_some() && applied.permissions != next.permissions).then_some(l.permission(applied.permissions))),
        ];
        let compact = w < 475. * k;
        if split {
            values[2..].rotate_right(1)
        }
        let first = if split { 3 } else { values.len() };
        let tiny = w < 220. * k;
        let shown = values.map(|(sel, hint, value, _)| match sel {
            Selector::Target if compact && !c.meta.root.target.is_local() => match &c.meta.root.target {
                Target::Wsl(w) => w.distro.as_ref(),
                _ => value,
            },
            Selector::Target if tiny && new => l.t(L::LocalShort),
            Selector::Effort if tiny && value == l.t(L::ExtraHigh) => l.t(L::ExtraHighShort),
            Selector::Model if value == l.t(L::DefaultModel) => c.meta.provider.label(),
            Selector::Effort if value == l.t(L::DefaultEffort) => l.t(hint),
            Selector::Permission if tiny && next.permissions == PermissionMode::Ask => l.t(L::ShortAsk),
            _ => value,
        });
        let widths = std::array::from_fn::<_, 5, _>(|i| {
            let locked = c.started && matches!(values[i].0, Selector::Project | Selector::Target);
            ui.measure(shown[i], Style::Caption).min(w * if split { 0.58 } else { 0.33 })
                + if compact && locked {
                    7. * k
                } else if compact {
                    17. * k
                } else {
                    24. * k
                }
        });
        let mut sum = widths[..first].iter().sum::<f32>();
        let mut row_y = input.bottom() + 2. * k;
        for (i, ((sel, hint, value, pending), width)) in values.into_iter().zip(widths).enumerate() {
            if i == first {
                sum = widths[first..].iter().sum();
                pos = x;
                row_y += 26. * k;
            }
            let width = if w < sum { w * width / sum } else { width };
            let zone = Rect::new(pos, row_y, width, 26. * k);
            pos += width;
            let locked = c.started && matches!(sel, Selector::Project | Selector::Target);
            if ui.hovered(zone) {
                ui.gfx.dl.round_rect(zone, p.hover, 5. * k)
            }
            let text = zone.inset(if compact { 2. * k } else { 5. * k }, 0.);
            let shown = shown[i];
            ui.label(Rect::new(text.x, text.y, (text.w - if locked { 0. } else { 9. * k }).max(1.), text.h), shown, Style::Caption, p.secondary);
            if !locked {
                ui.gfx.dl.chevron((zone.right() - 8. * k, zone.y + 14. * k), 6. * k, 90., k, p.secondary)
            }
            let name = if sel == Selector::Model { format!("{} · {} · {value}", l.t(hint), c.meta.provider.label()) } else { format!("{} · {value}", l.t(hint)) };
            if let Some(n) = self.surface.put(zone, if locked { Action::Disabled } else { Action::Open(Panel::Select(id, sel)) }, Role::Button, &name) {
                if let Some(now) = pending {
                    n.help = Some(format!("{name}\n{}\n{} · {now}", l.t(L::Pending), l.t(L::Applied)))
                } else if locked {
                    n.help = Some(format!("{name} · {}", l.t(L::Locked)))
                }
            }
        }
        let mut y = top - 24. * k;
        if y < r.y {
            return;
        }
        quota::strip(ui, &mut self.surface, &self.quota, &self.settings, &c.meta.root.target, self.utc_offset_ms, Rect::new(x, y, w, 22. * k));
        y = queue::draw(ui, &mut self.surface, c, Rect::new(x, r.y, w, y - r.y));
        if new {
            return;
        }
        if !c.workers.all().is_empty() {
            y -= 26. * k;
            let active = c.workers.active();
            let a = l.count(WorkerKind::Agent, active.agents);
            let t = l.count(WorkerKind::Task, active.tasks);
            let name = format!("{a} · {t}");
            let label = match active.indicator() {
                Some(Indicator::Agents(_)) => &a,
                Some(Indicator::Tasks(_)) => &t,
                None => l.t(L::Workers),
            };
            let button = Rect::new(x, y, (ui.measure(label, Style::Control) + 36. * k).min(w), 26. * k);
            if ui.hovered(button) {
                ui.gfx.dl.round_rect(button, p.hover, 5. * k)
            }
            let dot = Rect::new(x + 4. * k, y + 9. * k, 8. * k, 8. * k);
            if active.indicator().is_some() {
                ui.gfx.dl.circle(dot, p.green)
            } else {
                ui.gfx.dl.ring(dot, p.decoration, k)
            }
            ui.label(Rect::new(x + 19. * k, y, button.w - 30. * k, button.h), label, Style::Control, p.secondary);
            ui.gfx.dl.chevron((button.right() - 7. * k, y + 13. * k), 7. * k, -90., k, p.secondary);
            self.surface.put(button, Action::Open(Panel::Workers(id, None)), Role::Button, &name);
            if c.scope != Scope::Foreground {
                self.surface.button(ui, Rect::new(button.right(), y, (w - button.w).max(0.), 26. * k), Action::Stream(id, None), l.t(L::Main), l.t(L::Main))
            }
        }
        let target = &c.meta.root.target;
        let setup = self.setup.get(&(c.meta.provider, target.clone()));
        let login = !target.is_local() && matches!(setup, Some(ProviderSetup::SignedOut { .. }));
        if login || matches!(c.status.link, Link::Lost { .. }) {
            let (lost, detail) = match &c.status.link {
                Link::Lost { reason: DisconnectReason::SignedOut, .. } if matches!(setup, Some(ProviderSetup::Ready { .. })) => (None, ""),
                Link::Lost { reason, detail, .. } => (Some(*reason), detail.as_str()),
                _ => (None, ""),
            };
            let reason = l.pick(detail);
            let mut msg = match setup {
                Some(ProviderSetup::SignedOut { command, .. }) if login => {
                    let current = self.targets.iter().find(|t| *t == target).unwrap_or(target);
                    format!("{} · {} · {command}", l.t(L::SignedOut), l.target(current))
                }
                Some(ProviderSetup::SignedOut { command, .. }) => format!("{} · {command}.", l.t(L::Login)),
                Some(ProviderSetup::Foreign { .. }) => l.t(L::Foreign).to_owned(),
                Some(ProviderSetup::Missing { .. }) => l.t(L::Install).to_owned(),
                _ => l
                    .t(match lost {
                        Some(DisconnectReason::SignedOut) => L::Login,
                        Some(DisconnectReason::ExecutableMissing) => L::Install,
                        _ => L::Disconnected,
                    })
                    .to_owned(),
            };
            if !reason.trim().is_empty() {
                if !msg.ends_with(['.', '!', '?', '…']) {
                    msg.push('.')
                }
                msg.push(' ');
                msg.push_str(reason.trim());
                if !msg.ends_with(['.', '!', '?', '…']) {
                    msg.push('.')
                }
            }
            let (action, label) = if login { (Action::Open(Panel::Setup(id)), l.t(L::SignIn)) } else { (Action::Reconnect(id), l.t(L::Reconnect)) };
            let bw = (ui.measure(label, Style::Control) + 20. * k).min(w);
            let stack = w - bw < 100. * k;
            let mw = if stack { w } else { w - bw - 10. * k };
            let line = ui.line_height(Style::Control);
            let (first, rest) = wrap_line(ui, &msg, mw, Style::Control);
            let text_h = if rest.is_empty() { line } else { line * 2. };
            let bh = (line + 6. * k).max(26. * k);
            let row_h = if stack { text_h + bh + 4. * k } else { text_h.max(bh) };
            y -= row_h + 6. * k;
            let alert = Rect::new(x, y + (if stack { 0. } else { (row_h - text_h) / 2. }), mw, text_h);
            self.surface.put(alert, Action::Disabled, Role::Alert, &msg);
            ui.label(Rect::new(x, alert.y, mw, line), first, Style::Control, p.red);
            if !rest.is_empty() {
                ui.label(Rect::new(x, alert.y + line, mw, line), &rest.replace(['\n', '\r'], " "), Style::Control, p.red);
            }
            let b = Rect::new(if stack { x } else { x + w - bw }, y + if stack { text_h + 4. * k } else { (row_h - bh) / 2. }, bw, bh);
            ui.gfx.dl.round_rect(b, p.input, 6. * k);
            ui.gfx.dl.outline(b, p.track, 6. * k, k);
            self.surface.button(ui, b, action, label, label);
        }
        self.surface.region = Some(Region::Document);
        let Some(s) = c.streams.get_mut(&c.scope) else {
            self.surface.button(ui, Rect::new(x, r.y + 12. * k, w, 32. * k), Action::Reload(id), l.t(L::Reload), l.t(L::Reload));
            return;
        };
        let doc = Rect::new(r.x, r.y + 8. * k, r.w, (y - r.y - 10. * k).max(0.));
        let reuse = !self.refresh_docs && s.bounds == doc && !s.draw.is_empty();
        s.bounds = doc;
        let doc_node = self.surface.put(doc, Action::Doc(id), Role::List, &l.pick(if c.meta.title.is_empty() { l.t(L::Main) } else { &c.meta.title })).map(|n| n.id).unwrap_or(self.surface.parent);
        let mut effects = vec![];
        if s.loading {
            center(ui, doc, l.t(L::Loading), Style::Control, p.secondary)
        } else if doc.h > 0. {
            if reuse {
                ui.gfx.dl.instances.extend_from_slice(&s.draw);
            } else {
                let find = self.popup.as_ref().filter(|p| p.kind == Panel::Find(id)).map_or("", |p| p.editor.draft.text.as_str());
                let context = doc::DocContext { root: &c.meta.root, status: &c.status, find, budget: &self.layout_budget, leaves: &s.leaves, images: &self.image_info };
                let first = ui.gfx.dl.instances.len();
                let previous = ui.next_frame.take();
                let stats = s.view.frame(ui, doc, &mut s.document, &context, &mut effects);
                let idle = ui.next_frame.is_none() && !stats.pending;
                if let Some(delay) = previous {
                    ui.wake_in(delay)
                }
                ui.gfx.dl.confine(first, doc);
                if stats.pending {
                    ui.wake_in(Duration::from_millis(8))
                }
                s.visible = stats.visible;
                s.document.touch(stats.keep);
                let instances = &ui.gfx.dl.instances[first..];
                let cap = 32768 / self.solved.panes.len().max(1);
                s.draw.clear();
                if s.draw.capacity() > cap {
                    s.draw = Vec::new()
                }
                if idle && instances.len() <= cap && !instances.iter().any(|i| i.texture_id().is_some()) {
                    s.draw.reserve_exact(instances.len());
                    s.draw.extend_from_slice(instances)
                }
            }
            let start = self.surface.tree.nodes.len();
            s.view.accessibility(doc_node, &mut self.surface.tree.nodes);
            for node in &mut self.surface.tree.nodes[start..] {
                for text in std::iter::once(&mut node.name).chain(node.value.iter_mut()).chain(node.help.iter_mut()) {
                    if let std::borrow::Cow::Owned(chosen) = l.pick(text) {
                        *text = chosen
                    }
                }
                if node.focusable && node.enabled && matches!(node.role, Role::Button | Role::ToggleButton | Role::Link | Role::Edit) {
                    self.surface.actions.push((node.id, Action::DocumentItem(id, node.id), Region::Document));
                }
                self.doc_nodes.insert(node.id, id);
            }
        }
        let pending = c.status.approvals.iter().find(|a| !a.answered && !c.answered.contains(&a.request.id) && (!doc::INLINE_APPROVALS || c.scope != Scope::Foreground || !s.visible.contains(&a.block.0) || s.document.block(a.block).is_none()));
        if let Some(a) = pending {
            let row = Rect::new(x, y - 30. * k, w, 28. * k);
            ui.gfx.dl.round_rect(row, p.input, 6. * k);
            ui.gfx.dl.outline(row, p.amber, 6. * k, k);
            let short = w < 440. * k;
            let button = Rect::new(x, row.y, if short { w * 0.56 } else { 150. * k }, row.h);
            self.surface.button(ui, button, Action::Reveal(id, Some(a.block)), l.t(L::Attention), l.t(L::Attention));
            let rest = Rect::new(button.right(), row.y, w - button.w, row.h);
            let choices = &a.request.options;
            let summary = match &a.request.subject {
                ApprovalSubject::Command { command, kind: CommandRequest::Run, extra, cwd: None } if extra.is_empty() && !command.contains(['\n', '\r']) => Some(l.pick(command)),
                _ => None,
            };
            let option_width = choices.iter().map(|o| ui.measure(&l.option(o), Style::Control) + 24. * k).sum::<f32>();
            if let Some(command) = summary.filter(|command| {
                a.worker.is_none()
                    && a.request.reason.is_none()
                    && !choices.is_empty()
                    && choices.iter().all(|o| o.detail.is_none() && matches!(o.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Deny | ApprovalChoice::DenyAndStop | ApprovalChoice::AllowSession))
                    && ui.measure(command, Style::Code) + option_width + 16. * k < rest.w
            }) {
                ui.label(Rect::new(rest.x, rest.y, rest.w - option_width, rest.h), &command, Style::Code, p.text);
                let mut left = rest.right() - option_width;
                for o in choices {
                    let label = l.option(o);
                    let width = ui.measure(&label, Style::Control) + 24. * k;
                    self.surface.button(ui, Rect::new(left, row.y, width, row.h), Action::Answer(id, a.request.id, o.id.clone()), &format!("{label} · {command}"), &label);
                    left += width
                }
            } else {
                self.surface.button(ui, rest, Action::Open(Panel::Approval(id, a.request.id)), l.t(L::Review), l.t(L::Review));
            }
            y -= 30. * k;
        }
        if !s.view.following() && y - r.y >= 36. * k {
            let jump = Rect::new(x + w - 36. * k, y - 36. * k, 32. * k, 32. * k);
            ui.gfx.dl.circle(jump, p.input);
            ui.gfx.dl.ring(jump, p.border, k);
            center(ui, jump, "↓", Style::Strong, p.text);
            let n = s.view.unread_below();
            let label = format!("{} · {n}", l.t(L::Latest));
            if n > 0 {
                ui.label(Rect::new(jump.x - 36. * k, jump.y, 36. * k, jump.h), &n.to_string(), Style::Caption, p.blue);
            }
            self.surface.put(jump, Action::Latest(id), Role::Button, &label);
        }
        for e in effects {
            self.route(e)
        }
    }
}
