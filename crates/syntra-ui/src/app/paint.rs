use super::*;
use crate::ui::symbols::{self, Symbol};
mod side_panel;
mod pane_tools;
use std::fmt::Write;
#[cfg(test)]
mod tests;
use std::hash::{Hash, Hasher, DefaultHasher};
struct Identity<'a>(&'a mut DefaultHasher);
impl Write for Identity<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.write(text.as_bytes());
        Ok(())
    }
}
pub(super) fn center<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, text: &str, role: Style, color: Color) {
    let w = ui.measure(text, role);
    ui.label(Rect::new(r.x + (r.w - w).max(0.) * 0.5, r.y, r.w, r.h), text, role, color);
}
#[derive(Clone, Copy)]
pub(super) enum ButtonTone {
    Primary,
    Secondary,
    Warning(Color),
    Busy,
}
pub(super) fn dialog_button<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect, label: &str, tone: ButtonTone, focus: bool) {
    let (p, k) = (ui.palette, ui.scale);
    let hover = ui.hovered(area);
    let (fill, ink, border) = match tone {
        ButtonTone::Primary => (if hover { navigation::mix(p.accent, p.on_accent, 0.12) } else { p.accent }, p.on_accent, p.accent),
        ButtonTone::Secondary => (if hover { p.pressed } else { p.raised }, p.text, p.outline),
        ButtonTone::Warning(color) => (color.alpha(if hover { 58 } else { 32 }), tinted_text(p, color), color.alpha(125)),
        ButtonTone::Busy => (p.input, p.secondary, p.border),
    };
    ui.gfx.dl.round_rect(area, fill, 7. * k);
    ui.gfx.dl.outline(area, if focus { p.focus } else { border }, 7. * k, if focus { 1.5 * k } else { k });
    center(ui, area.inset(6. * k, 0.), label, Style::Control, ink);
}
pub(super) fn toggle<B: TextBackend>(ui: &mut Ui<'_, B>, button: Rect, position: f32) {
    let (k, p) = (ui.scale, ui.palette);
    let pill = Rect::new(button.right() - 38. * k, button.y + button.h / 2. - 10. * k, 38. * k, 20. * k);
    ui.gfx.dl.round_rect(pill, navigation::mix(p.track, p.accent, position), 10. * k);
    if position < 1. {
        ui.gfx.dl.outline(pill, p.neutral.alpha(((1. - position) * 255.) as u8), 10. * k, k)
    }
    ui.gfx.dl.circle(Rect::new(pill.x + (3. + 18. * position) * k, pill.y + 3. * k, 14. * k, 14. * k), navigation::mix(p.secondary, p.on_accent, position));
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
        self.repeated_names.clear();
    }

    pub(super) fn node_name(&mut self, name: &str) -> String {
        let mut buffer = self.node_names.get_mut(self.tree.nodes.len()).map(std::mem::take).unwrap_or_default();
        buffer.push_str(name);
        buffer
    }

    pub(super) fn node(&mut self, id: u64, parent: Option<u64>, role: Role, name: &str, bounds: Rect) {
        let name = self.node_name(name);
        let bounds = self.pane_clip.map_or(bounds, |pane| overlap(bounds, pane));
        self.tree.nodes.push(Node::new(id, parent, role, name, bounds));
    }

    pub(super) fn clip(&mut self, clip: Option<Rect>) {
        let clip = match self.pane_clip {
            Some(pane) => Some(clip.map_or(pane, |c| overlap(c, pane))),
            None => clip,
        };
        self.clip = clip;
        self.hits.set_clip(match self.hit_clip {
            Some(pane) => Some(clip.map_or(pane, |c| overlap(c, pane))),
            None => clip,
        })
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
            Action::WorkerControl(op) => op.hash(&mut hasher),
            Action::UpdateNotice(version, op) => (version, op).hash(&mut hasher),
            Action::Stream(id, child) => (id, child).hash(&mut hasher),
            Action::InspectWorker(id, run) => (id, run).hash(&mut hasher),
            Action::StopGroup(id, conn, kind, runs) => (id, conn, kind, runs).hash(&mut hasher),
            Action::Tab(t) | Action::Close(t) => t.hash(&mut hasher),
            Action::Expand(p) => p.hash(&mut hasher),
            Action::FoldSection(section) => section.hash(&mut hasher),
            Action::Shortcut(section, id) => (section, id).hash(&mut hasher),
            Action::Open(Panel::Project(project)) => project.hash(&mut hasher),
            Action::Open(Panel::Changes(root)) => root.hash(&mut hasher),
            Action::NewIn(project, workspace) => (project, workspace).hash(&mut hasher),
            Action::Reveal(s, b) => {
                s.hash(&mut hasher);
                b.hash(&mut hasher)
            }
            Action::Question(id, block, op) => (id, block, op).hash(&mut hasher),
            Action::Field(f) => f.hash(&mut hasher),
            Action::Pick(session, Choice::Fast(_)) => (session, "fast").hash(&mut hasher),
            Action::Pick(session, Choice::Effort(level)) => (session, "effort", level).hash(&mut hasher),
            Action::Pick(session, Choice::ResetModel) => (session, "reset").hash(&mut hasher),
            Action::Open(Panel::Select(session, Selector::Model)) => (session, "model").hash(&mut hasher),
            Action::Doc(id) | Action::Attach(id) | Action::Working(id) | Action::LimitText(id) => id.hash(&mut hasher),
            Action::FoldWorkGroup(group) => group.hash(&mut hasher),
            Action::Queue(id, message, action) => {
                (id, message, std::mem::discriminant(action)).hash(&mut hasher);
                if let QueueAction::Steer(conn, turn) = action {
                    (conn, turn).hash(&mut hasher);
                }
            }
            Action::QueueHandle(id, message) | Action::QueueFiles(id, message) | Action::QueueUndo(id, message) => (id, message).hash(&mut hasher),
            Action::Latest(id) | Action::QueueFold(id) => id.hash(&mut hasher),
            Action::QueueFinish(id, generation, save) => (id, generation, save).hash(&mut hasher),
            Action::Submit(id, steer) => (id, steer).hash(&mut hasher),
            Action::Phone(request) => request.hash(&mut hasher),
            Action::SendShared(review) => review.hash(&mut hasher),
            Action::Stop(id, conn, turn) | Action::StopDeliveryWait(id, conn, turn) => (id, conn, turn).hash(&mut hasher),
            Action::Remove(id, i, revision) | Action::Inspect(id, i, revision) => (id, i, revision).hash(&mut hasher),
            Action::Answer(id, approval, option) => (id, approval, option).hash(&mut hasher),
            Action::New(_) | Action::ManageProviders | Action::Open(Panel::Palette | Panel::Settings) | Action::Add(None) | Action::Archive | Action::Resize if self.region == Some(Region::Sidebar) => name.hash(&mut hasher),
            Action::Disabled if self.region == Some(Region::Sidebar) && role == Role::Pane => name.hash(&mut hasher),
            _ => {
                name.hash(&mut hasher);
                let _ = write!(Identity(&mut hasher), "{a:?}");
                let repeats = self.repeated_names.entry(hasher.clone().finish()).or_default();
                repeats.hash(&mut hasher);
                *repeats += 1;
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
    pub(super) fn navigation_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, action: Action, label: L, shortcut: Option<&str>) {
        let p = ui.palette;
        let k = ui.scale;
        let enabled = action != Action::Disabled;
        let text = Lang(ui.russian).t(label);
        let hot = ui.hovered(r);
        if let Some(color) = self.feedback.hover(ui, r, enabled && hot) {
            ui.gfx.dl.round_rect(r.inset(k, k), color, 5. * k);
        }
        let ink = if !enabled {
            p.decoration
        } else if hot {
            p.text
        } else {
            p.secondary
        };
        let direction = if label == L::Back { -1. } else { 1. };
        let point = |(x, y): (f32, f32)| (r.x + r.w * 0.5 + x * direction * k, r.y + r.h * 0.5 + y * k);
        ui.gfx.dl.polyline(&[(-6., 0.), (6., 0.)].map(point), 1.5 * k, ink);
        ui.gfx.dl.polyline(&[(1., -5.), (6., 0.), (1., 5.)].map(point), 1.5 * k, ink);
        if let Some(node) = self.put(r, action, Role::Button, text) {
            node.show_help = true;
            node.help = Some(shortcut.map_or_else(|| text.to_owned(), |keys| format!("{text} · {keys}")));
        }
    }

    pub(super) fn button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, a: Action, name: &str, text: &str) {
        let p = ui.palette;
        if let Some(hover) = self.feedback.hover(ui, r, ui.hovered(r) && a != Action::Disabled) {
            ui.gfx.dl.round_rect(r.inset(1., 2.), hover, 5. * ui.scale)
        }
        let color = if a == Action::Disabled { p.secondary } else { p.text };
        match (&a, text) {
            (Action::Close(_), _) => Symbol::Close.draw(&mut ui.gfx.dl, r, 12. * ui.scale, color),
            (_, "＋" | "+") => Symbol::Plus.draw(&mut ui.gfx.dl, r, 16. * ui.scale, color),
            (_, "…") => Symbol::More.draw(&mut ui.gfx.dl, r, 16. * ui.scale, color),
            _ => center(ui, r, text, Style::Control, color),
        }
        if let Some(n) = self.put(r, a, Role::Button, name) {
            if !name.is_empty() && (text.is_empty() || text.chars().all(|c| !c.is_alphanumeric()) || ui.hovered(r) && ui.measure(text, Style::Control) > r.w) {
                n.show_help = true;
                n.help = Some(name.into());
            }
        }
    }
}
impl App {
    pub fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        let focused = self.attention.frame_focus(info.focused);
        self.update_notice.bounds = None;
        self.drain();
        self.resume_notification();
        self.usage_tick(info.now);
        self.maintenance.verification_timeout(info.now);
        let k = info.scale.max(0.5);
        self.scale = k;
        let (w, h) = (info.width, info.height);
        self.size = Rect::new(0., 0., w, h);
        self.validate_autoscroll(focused);
        let dark = match self.settings.theme {
            ThemeChoice::System => self.dark,
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
        };
        let mut p = if dark { DARK } else { LIGHT };
        let look = &self.settings.appearance;
        self.preferences.missing_fonts = [!gfx.set_ui_family(&look.ui_family), !gfx.set_reading_family(&look.reading_family), !gfx.set_mono_family(&look.code_family)];
        p.reading_font = if look.reading_family.is_empty() { look.reading_font.min(2) } else { 3 };
        p.line_height = look.line_height;
        p.collapse_prompts = look.collapse_prompts;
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
        gfx.request_blur = alpha && look.blur && gfx.supports_blur && look.blur_strengths.is_none();
        let [window_blur, sidebar_blur, chat_blur] = if alpha && gfx.supports_regional_blur && look.blur_strengths.is_some() { look.blur_levels() } else { [0; 3] };
        let window_blur = if look.background < 100 { window_blur } else { 0 };
        let sidebar_blur = if look.sidebar < 100 { sidebar_blur } else { 0 };
        let chat_blur = if look.conversation < 100 { chat_blur } else { 0 };
        let opacity = |percent: u8| if alpha { ((percent.clamp(65, 100) as u16 * 255 + 50) / 100) as u8 } else { 255 };
        let window = p.window.alpha(opacity(look.background));
        let chat = p.background.alpha(opacity(look.conversation));
        p.tabs = p.tabs.alpha(opacity(look.background));
        self.refresh_docs |= gfx.atlas_reset || gfx.cache_bytes() == 0;
        let show_panes = self.held.is_none() && !self.stats.open;
        for (id, revision, range) in self.surface.composer_paints.drain(..) {
            let Some(chat) = self.chats.get_mut(&id) else { continue };
            let Some(stream) = chat.streams.get_mut(&Scope::Foreground) else { continue };
            if stream.view.flights.is_empty() {
                continue;
            }
            let active = self
                .layout
                .session_tab(id)
                .or_else(|| self.fresh.iter().find_map(|(&t, &s)| (s == id).then_some(t)))
                .is_some_and(|tab| self.layout.home(tab).is_some_and(|pane| self.zoomed.is_none_or(|zoom| zoom == pane) && self.layout.pane(pane).is_ok_and(|pane| pane.active == Some(tab))));
            if !active || !show_panes || self.navigation.hidden || gfx.atlas_reset || chat.scope != Scope::Foreground {
                stream.view.flights.clear();
            } else if let Some(glyphs) = gfx.dl.instances.get(range) {
                for f in &mut stream.view.flights {
                    f.capture(revision, glyphs, info.now);
                }
            }
        }
        if show_panes {
            self.splits.capture(gfx, &self.layout, self.zoomed);
        } else {
            self.splits = Default::default();
        }
        self.surface.worker_motion.capture(gfx, self.popup.is_none() && show_panes && !self.gallery.visible());
        gfx.begin(if alpha { Color::rgba(0) } else { p.background });
        self.refresh_docs |= gfx.atlas_reset;
        self.sync_sides();
        self.doc_nodes.clear();
        self.gallery.prepare(gfx);
        if !matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::ProjectIcons(_))) {
            self.released_textures.append(&mut self.icon_previews);
        }
        let released = std::mem::take(&mut self.released_textures);
        for &key in &released {
            gfx.textures.release(key);
        }
        let (mut stored, mut failed) = (Vec::new(), Vec::new());
        for (key, image) in std::mem::take(&mut self.images) {
            if released.contains(&key) {
                continue;
            }
            if let Err(error) = gfx.textures.insert_preview(key, image.width, image.height, image.rgba) {
                if let Some(info) = self.image_info.iter_mut().find(|i| i.key == key) {
                    if gfx.textures.get(key).is_none() || self.image_files.tracks(key) {
                        gfx.textures.release(key);
                        self.image_files.forget(key);
                        info.width = 0;
                        info.height = 0;
                        info.error = Some(
                            match error {
                                syntra_gfx::texture::TextureError::Budget => gallery::IMAGE_MEMORY,
                                _ => syntra_core::phrase!("Could not prepare the image for display. Reopen the viewer.", "Не удалось подготовить изображение к показу. Откройте просмотр заново."),
                            }
                            .into(),
                        );
                    }
                } else {
                    failed.push(key);
                }
            } else {
                stored.push(key);
            }
        }
        if !stored.is_empty() || !failed.is_empty() {
            self.settle_icons(&gfx.textures, &stored, &failed);
        }
        let l = self.lang();
        let mut ui = Ui {
            reading_width: self.settings.reading_width as f32,
            activity_detail: self.settings.activity_detail,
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
        self.follow_link(&mut ui);
        let mut ime = None;
        let mut entering_clip = None;
        if self.reset_scroll_cursor {
            ui.animate();
        }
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
        if show_panes && self.splits.advance(&mut self.solved, self.space, ui.now, ui.animate && !resizing) {
            ui.animate();
        }
        let navigation = self
            .current()
            .and_then(|id| self.chats.get(&id))
            .map(|chat| {
                let (back, forward) = chat.current().map(|s| s.view.history_available()).unwrap_or_default();
                (back || matches!(chat.scope, Scope::Worker(_)), forward || chat.next_child.as_ref().is_some_and(|w| chat.workers.get(w).is_some()))
            })
            .unwrap_or_default();
        let surface = &mut self.surface;
        surface.worker_motion.advance(
            &mut ui,
            self.popup.as_ref().and_then(|pop| match pop.kind {
                Panel::Workers(id, _) | Panel::Confirm(id, ..) => Some(id),
                _ => None,
            }),
        );
        surface.disclosures.begin();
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
        if window_blur > 0 {
            ui.gfx.blur_regions.push((Rect::new(0., 0., w, bar).snap(), window_blur));
        }
        let controls_right = w;
        let available = self.update_available();
        let surface = &mut self.surface;
        for (i, (hint, a)) in [(L::Sidebar, Action::Sidebar), (L::Settings, Action::Open(Panel::Settings)), (L::Back, Action::Back(true)), (L::Forward, Action::Back(false))].into_iter().enumerate() {
            if i > 1 && controls_right < 395. * k {
                break;
            }
            let r = Rect::new((6. + i as f32 * 32.) * k, 2. * k, 32. * k, 32. * k);
            let unavailable = matches!(a,Action::Back(true) if self.past.is_empty() && !navigation.0) || matches!(a,Action::Back(false) if self.future.is_empty() && !navigation.1);
            if matches!(hint, L::Settings | L::Sidebar) {
                let pointer_over = ui.hovered(r);
                if let Some(color) = surface.feedback.hover(&mut ui, r, pointer_over) {
                    ui.gfx.dl.round_rect(r.inset(1., 2.), color, 5. * k)
                }
                sidebar_icon(&mut ui, hint, r.x + 16. * k, r.y + 16. * k);
                if available && hint == L::Settings {
                    ui.gfx.dl.circle(Rect::new(r.right() - 8. * k, r.y + 3. * k, 6. * k, 6. * k), p.accent);
                }
                if let Some(n) = surface.put(r, a, Role::Button, l.t(hint)) {
                    n.show_help = true;
                    n.help = Some(l.t(hint).into());
                    if available && hint == L::Settings {
                        n.help = Some(ui.say("Update available in About Syntra", "Доступно обновление в разделе «О Syntra»").into());
                    }
                }
            } else {
                surface.navigation_button(&mut ui, r, if unavailable { Action::Disabled } else { a }, hint, None);
            }
        }
        let left = if controls_right < 395. * k { 74. } else { 138. } * k;
        let mut right = controls_right - 146. * k;
        let reserve = if self.settings.show_limits && self.settings.quota_providers().next().is_some() { 24. * k } else { 0. };
        if self.held.is_none() && right - left >= 126. * k + reserve {
            right -= 30. * k;
            let area = Rect::new(right, 3. * k, 30. * k, 30. * k);
            let active = self.layout.focus_history().len() > 1 && !self.stats.open;
            surface.button(&mut ui, area, if active { Action::EqualiseAll } else { Action::Disabled }, l.t(L::EqualiseAll), "");
            let ink = if !active {
                p.decoration
            } else if ui.hovered(area) {
                p.text
            } else {
                p.secondary
            };
            let pt = |(x, y): (f32, f32)| (area.x + x * k, area.y + y * k);
            for x in [7., 15., 23.] {
                ui.gfx.dl.polyline(&[(x, 7.), (x, 23.)].map(pt), 1.35 * k, ink);
            }
            for x in [11., 19.] {
                for y in [13., 17.] {
                    ui.gfx.dl.polyline(&[(x - 1.7, y), (x + 1.7, y)].map(pt), 1.35 * k, ink);
                }
            }
        }
        let metrics = if self.show_process_usage() { 36. * k } else { 0. };
        let slots = if right - left >= 60. * k + reserve + metrics && self.current().is_some() {
            2.
        } else if right - left >= 30. * k + reserve {
            1.
        } else {
            0.
        };
        let tools_left = right - slots * 30. * k;
        let quota_end = if tools_left - left >= 36. * k + reserve { self.process_toolbar(&mut ui, tools_left, bar) } else { tools_left };
        self.quota_toolbar(&mut ui, Rect::new(left, 0., (quota_end - left).max(0.), bar));
        if self.held.is_none() {
            self.pane_toolbar(&mut ui, tools_left, right);
        }
        let surface = &mut self.surface;
        surface.hits.set_layer(5);
        for (i, (hit, hint, label)) in [(HitArea::Close, L::Close, "×"), (HitArea::Maximize, if info.maximized { L::Restore } else { L::Maximize }, if info.maximized { "❐" } else { "□" }), (HitArea::Minimize, L::Minimize, "−")].into_iter().enumerate() {
            let r = Rect::new(controls_right - (i + 1) as f32 * 46. * k, 0., 46. * k, bar);
            surface.button(&mut ui, r, Action::Window(hit), l.t(hint), label)
        }
        surface.hits.set_layer(0);
        if let Some(message) = &self.held {
            let message = l.pick(message);
            let area = Rect::new(0., bar, w, (h - bar).max(0.));
            ui.gfx.dl.rect(area, chat);
            if !message.is_empty() {
                let text = area.inset(24. * k, 0.);
                let line = ui.line_height(Style::Control).max(20. * k);
                let mut lines = [""; 16];
                let count = notice_lines(&mut ui, &message, text.w.min(720. * k).max(1.), Style::Control, &mut lines);
                let top = text.y + (text.h - line * count as f32).max(0.) / 2.;
                for (i, row) in lines[..count].iter().enumerate() {
                    center(&mut ui, Rect::new(text.x, top + i as f32 * line, text.w, line), row, Style::Control, p.secondary);
                }
                self.surface.node(3, Some(1), Role::Alert, message.as_ref(), area);
            }
            self.surface.node_names.clear();
            return FrameOutcome { next: ui.next_frame, ime: None };
        }
        let pointer = ui.pointer;
        if sidebar_blur > 0 && inset > 0. {
            ui.gfx.blur_regions.push((Rect::new(0., bar, inset, h - bar).snap(), sidebar_blur));
        }
        ui.pointer = pointer.filter(|&(x, y)| x >= side || y < bar);
        if self.stats.open {
            self.draw_stats(&mut ui, Rect::new(inset, bar, w - inset, h - bar));
        } else {
            self.splits.exits(&mut ui, chat);
            for i in 0..self.solved.panes.len() {
                let (id, area) = self.solved.panes[i];
                let visible = rect(area);
                let entering = self.layout.focused() == id && self.splits.entering(i);
                if !entering && (visible.w < 1. || visible.h < 1.) {
                    continue;
                }
                let (target, opacity) = self.splits.pane(i);
                let r = if entering { rect(target) } else { Rect { w: visible.w.max(target.w.min(min.w)), h: visible.h.max(target.h.min(min.h)), ..visible } };
                let pane_pointer = ui.pointer;
                ui.pointer = pane_pointer.filter(|&(x, y)| visible.contains(x, y));
                self.surface.pane_clip = (!entering && r != visible).then_some(visible);
                self.surface.hit_clip = entering.then_some(visible);
                self.surface.clip(Some(r));
                let first_node = self.surface.tree.nodes.len();
                self.surface.group(Role::Pane, l.t(L::Pane), r, Region::Tabs, id.0);
                self.surface.put(r, Action::Focus(id), Role::Pane, l.t(L::Pane));
                let session = self.layout.pane(id).ok().and_then(|p| p.active).and_then(|t| self.session(t));
                if let Some(s) = session.filter(|_| focused && visible.h > 34. * k && visible.right() > side && opacity >= 0.9) {
                    self.acknowledge(s);
                }
                if alpha {
                    let tabs = Rect::new(visible.x, visible.y, visible.w, visible.h.min(34. * k));
                    let conversation = Rect::new(visible.x, tabs.bottom(), visible.w, (visible.h - tabs.h).max(0.));
                    ui.gfx.dl.rect(conversation, chat);
                    if window_blur > 0 {
                        ui.gfx.blur_regions.push((tabs.snap(), window_blur));
                    }
                    if chat_blur > 0 && conversation.h >= 1. {
                        ui.gfx.blur_regions.push((conversation.snap(), chat_blur));
                    }
                }
                let first = ui.gfx.dl.instances.len();
                self.tabs(&mut ui, id, visible);
                self.surface.parent = id.0;
                if let Some(s) = session {
                    let body = self.split_side(s, Rect::new(r.x, r.y + 34. * k, r.w, (r.h - 34. * k).max(0.)), k * ui.text_scale.max(1.));
                    if body.h > 0. {
                        self.surface.clip(Some(body));
                        self.body(&mut ui, s, body, focused && id == self.layout.focused() && self.field() != Some(Field::Side(s)), &mut ime);
                        self.draw_suggestions(&mut ui, s, body);
                        self.drop_overlay(&mut ui, s, body);
                        self.surface.clip(Some(r));
                    }
                    self.draw_side(&mut ui, s, &mut ime);
                }
                if entering {
                    entering_clip = Some((first_node..self.surface.tree.nodes.len(), visible));
                }
                ui.gfx.dl.confine(first, visible);
                self.splits.record(i, first..ui.gfx.dl.instances.len());
                if opacity < 1. {
                    ui.gfx.dl.fade(first, opacity);
                }
                ui.pointer = pane_pointer;
                self.surface.pane_clip = None;
                self.surface.hit_clip = None;
                self.surface.clip(None)
            }
            self.navigation.badges.retain(|_, badge| badge.last == ui.now);
            self.surface.parent = 1;
            for (i, d) in self.solved.dividers.iter().enumerate() {
                let r = rect(d.area);
                if r.w < 1. || r.h < 1. {
                    continue;
                }
                let horiz = d.axis == Axis::Horizontal;
                ui.gfx.dl.rect(r, if self.hover == Some(Action::Divider(i, d.axis)) { p.accent } else { p.border });
                let zone = if horiz { r.inset(-3. * k, 0.) } else { r.inset(0., -3. * k) };
                self.surface.put(zone, Action::Divider(i, d.axis), Role::Splitter, l.t(L::Resize));
            }
        }
        self.surface.parent = 1;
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
        self.paint_autoscroll(&mut ui);
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..))) && self.link_source.as_ref().is_some_and(|(id, scope, key)| self.chats.get(id).filter(|c| c.scope == *scope).and_then(|c| c.streams.get(scope)).is_none_or(|s| !s.view.still_visible(*key)))
        {
            self.popup = None;
            self.link_source = None
        }
        if let Some(field) = self.popup.as_ref().map(|p| self.popup_animation_key(p)) {
            if let Some(mut parent) = self.popup.as_mut().filter(|p| matches!(p.kind, Panel::TableCopy(_))).and_then(|p| p.link_parent.take()) {
                self.draw_preview(&mut ui, &mut parent, &mut ime);
                if let Some(p) = &mut self.popup {
                    p.link_parent = Some(parent);
                }
            }
            let first = ui.gfx.dl.instances.len();
            ui.pointer = self.pointer.filter(|_| self.edit_menu.is_none());
            self.draw_popup(&mut ui, &mut ime);
            if !self
                .popup
                .as_ref()
                .is_some_and(|p| p.confirmation() || matches!(p.kind, Panel::Commands(_, suggestions::Listing::Native(suggestions::Report::Context)) | Panel::Link(..) | Panel::Workers(..) | Panel::Confirm(..) | Panel::Select(_, Selector::Model | Selector::Effort)))
            {
                self.transitions.popup(&mut ui, field, first);
            }
            ui.pointer = self.pointer;
            self.draw_edit_menu(&mut ui);
        }
        if self.popup.is_none() {
            self.surface.worker_motion.exit(&mut ui);
        }
        if self.gallery.visible() {
            ime = None;
            ui.pointer = self.pointer;
            self.draw_gallery(&mut ui, info.maximized);
        } else {
            self.draw_update_notice(&mut ui);
            self.focus_and_tip(&mut ui, entering_clip);
            self.copy_notice(&mut ui);
        }
        self.finish_frame(ui, ime)
    }

    fn finish_frame<B: TextBackend>(&mut self, mut ui: Ui<'_, B>, ime: Option<Rect>) -> FrameOutcome {
        let (p, k, l, w, h, now) = (ui.palette, ui.scale, self.lang(), self.size.w, self.size.h, ui.now);
        self.toast = self.toast.take().filter(|(_, until)| *until > now);
        self.failures.retain(|(.., until)| *until > now);
        let shown = self.toast.as_ref().and_then(|(text, _)| self.failures.iter().rposition(|(_, failure, _)| failure == text));
        let mut notices: Vec<_> = self.failures.iter().enumerate().filter(|(index, _)| Some(*index) != shown).map(|(_, (_, text, until))| (text.clone(), *until)).collect();
        notices.extend(self.toast.clone());
        let mut above = None;
        for (index, (msg, until)) in notices.iter().rev().enumerate() {
            let width = (w - 48. * k).min(600. * k).max(1.);
            let line = ui.line_height(Style::Control).max(20. * k);
            let mut lines = [""; 8];
            let limit = (((h - 52. * k) / line) as usize).clamp(1, lines.len());
            let count = notice_lines(&mut ui, msg, width, Style::Control, &mut lines[..limit]);
            let longest = lines[..count].iter().map(|text| ui.measure(text, Style::Control)).fold(0., f32::max);
            let rw = (longest.min(width) + 32. * k).min((w - 16. * k).max(1.));
            let rh = line * count.max(1) as f32 + 18. * k;
            if above.is_some_and(|bottom| bottom < rh) {
                break;
            }
            let first = ui.gfx.dl.instances.len();
            let (dy, opacity) = if index == 0 { self.transitions.toast(&mut ui, *until) } else { (0., 1.) };
            let bottom = above.unwrap_or_else(|| self.surface.tree.nodes.iter().filter(|node| node.role == Role::Edit && node.name == l.t(L::Prompt) && node.bounds.y > rh + 24. * k).map(|node| node.bounds.y - 12. * k).fold(h - 24. * k, f32::min));
            let top = (bottom - rh).max(0.);
            above = Some(top - 8. * k);
            let r = Rect::new((w - rw) / 2., top + dy, rw, rh);
            ui.gfx.dl.shadow(r, p.shadow, 8. * k, 12. * k);
            ui.gfx.dl.round_rect(r, p.input, 8. * k);
            ui.gfx.dl.outline(r, p.red, 8. * k, k);
            for (i, text) in lines[..count].iter().enumerate() {
                let row = Rect::new(r.x, r.y + 9. * k + i as f32 * line, rw, line);
                center(&mut ui, row.inset(8. * k, 0.), text, Style::Control, p.text);
            }
            ui.gfx.dl.fade(first, opacity);
            self.surface.node(3 | (index as u64) << 56, Some(1), Role::Alert, msg, r);
            ui.wake_in(*until - now)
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
        self.restore_missing_icons(&ui.gfx.textures.take_missing());
        if !self.navigation.hidden && !self.image_info.is_empty() {
            self.image_files.check(&mut ui, &mut self.effects);
        }
        if !self.queue.is_empty() || self.reset_scroll_cursor {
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
        let icon = anchor.w <= 36. * k && anchor.h <= 36. * k && anchor.w.min(anchor.h) >= 16. * k;
        if !icon {
            ui.gfx.dl.shadow(r, p.shadow, 8. * k, 9. * k);
            ui.gfx.dl.round_rect(r, p.input, 8. * k);
            ui.gfx.dl.outline(r, p.border, 8. * k, k);
            center(ui, r, label, Style::Caption, p.text);
        } else {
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
    fn focus_and_tip<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, entering_clip: Option<(Range<usize>, Rect)>) {
        let k = ui.scale;
        let p = ui.palette;
        let desired = match self.holder() {
            Some(Holder::Field(field)) => Some(Action::Field(field)),
            Some(Holder::Feed(id)) => Some(Action::Doc(id)),
            Some(Holder::Control(action)) => Some(action),
            None => self.focused.clone().filter(|_| self.popup.is_none()),
        };
        if let Some((id, a, _)) = self.surface.actions.iter().filter(|(_, a, _)| Some(a) == desired.as_ref()).max_by_key(|(id, _, _)| Some(*id) == self.focus_node) {
            self.surface.tree.focus = Some(*id);
            if self.focused.as_ref() == Some(a) && !matches!(a, Action::Field(_)) && (self.tabbed || !matches!(a, Action::Doc(_))) && self.popup.is_none() {
                if let Some((index, n)) = self.surface.tree.nodes.iter().enumerate().find(|(_, n)| n.id == *id) {
                    let first = ui.gfx.dl.instances.len();
                    ui.gfx.dl.outline(n.bounds.inset(1., 1.), p.focus, 4. * k, 1.5 * k);
                    if let Some((_, visible)) = entering_clip.filter(|(nodes, _)| nodes.contains(&index)) {
                        ui.gfx.dl.confine(first, visible);
                    }
                }
            }
        }
        let inner = match &self.popup {
            Some(pop) => pop.viewer.as_ref().and_then(|v| v.inner_focus()),
            None if desired.as_ref().is_some_and(|a| matches!(a, Action::Doc(_))) => self.current().and_then(|id| self.chats.get(&id)).and_then(Chat::current).and_then(|s| s.view.focused_prompt().or_else(|| s.view.focused_node())),
            None => None,
        };
        if inner.is_some() {
            self.surface.tree.focus = inner;
        }
        if self.popup.as_ref().is_some_and(|pop| matches!(pop.kind, Panel::Workers(..) | Panel::Confirm(..))) {
            self.worker_tip(ui);
            return;
        }
        if self.process_tip(ui) {
            return;
        }
        if self.draw_attachment_preview(ui) {
            return;
        }
        if self.queue_preview(ui) {
            return;
        }
        let Some((x, y)) = self.pointer.filter(|_| self.capture.is_none() && self.hover.is_some()) else { return };
        let Some(hit) = self.surface.hits.at(x, y) else {
            self.hover = None;
            self.hover_id = None;
            return;
        };
        let (id, a, _) = &self.surface.actions[hit.action];
        if self.hover_id != Some(*id) || self.hover.as_ref() != Some(a) {
            self.hover = None;
            self.hover_id = None;
            return;
        }
        if matches!(a, Action::FoldWorking | Action::Doc(_) | Action::Focus(_) | Action::Field(_) | Action::Divider(..) | Action::Resize) {
            return;
        }
        if self.copied.is_some_and(|(anchor, _)| anchor.contains(x, y)) {
            return;
        }
        let Some(n) = self.surface.tree.nodes.iter().find(|n| n.id == *id) else { return };
        if matches!(n.role, Role::Window | Role::Pane | Role::Tree | Role::Menu | Role::Dialog | Role::TabList | Role::List | Role::Heading) {
            return;
        }
        let Some(msg) = n.tooltip() else { return };
        let delay = Duration::from_millis(550);
        let elapsed = ui.now.saturating_duration_since(self.hover_since);
        if elapsed < delay {
            ui.wake_in(delay - elapsed);
            return;
        }
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Select(_, Selector::Effort))) {
            self.anchored_tip(ui, msg, x, n.bounds.y, n.bounds.bottom());
        } else {
            self.draw_tip(ui, msg, x, y);
        }
    }

    pub(super) fn draw_tip<B: TextBackend>(&self, ui: &mut Ui<'_, B>, msg: &str, x: f32, y: f32) {
        let bottom = y + 14. * ui.scale;
        self.anchored_tip(ui, msg, x, y, bottom);
    }

    pub(super) fn anchored_tip<B: TextBackend>(&self, ui: &mut Ui<'_, B>, msg: &str, x: f32, y: f32, bottom: f32) {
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
        let r = Rect::new(x.min(self.size.w - w - 4. * k), if y > h + 8. * k { y - h - 8. * k } else { (bottom + 8. * k).min(self.size.h - h - 4. * k) }, w, h);
        ui.gfx.dl.shadow(r, p.shadow, 6. * k, 10. * k);
        ui.gfx.dl.round_rect(r, p.input, 6. * k);
        ui.gfx.dl.outline(r, p.border, 6. * k, k);
        for (i, s) in lines.enumerate() {
            ui.label(Rect::new(r.x + 10. * k, r.y + 6. * k + i as f32 * line, w - 20. * k, line), s, Style::Control, p.text);
        }
    }
    pub(super) fn icon<B: TextBackend>(&self, ui: &mut Ui<'_, B>, id: ProjectId, r: Rect) {
        if self.settings.project_icons && self.icons.get(&id).is_some_and(|icon| icon.draw(ui, r)) {
            return;
        }
        let p = ui.palette;
        let k = r.w / 16.;
        let color = p.secondary;
        let pt = |x: f32, y: f32| (r.x + x * k, r.y + y * k);
        ui.gfx.dl.polyline(&[pt(1., 6.), pt(1., 3.5), pt(2., 2.5), pt(6., 2.5), pt(8., 4.5), pt(14., 4.5), pt(15., 5.5), pt(15., 12.5), pt(14., 13.5), pt(2., 13.5), pt(1., 12.5), pt(1., 6.), pt(14.5, 6.)], 1.2 * k, color);
    }

    fn tabs<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: PaneId, r: Rect) {
        let Ok(pane) = self.layout.pane(id) else { return };
        let k = ui.scale;
        let l = self.lang();
        let p = ui.palette;
        let h = 34. * k;
        let strip = Rect::new(r.x, r.y, r.w, h.min(r.h));
        ui.gfx.dl.rect(strip, p.tabs);
        self.surface.group(Role::TabList, l.t(L::Tabs), strip, Region::Tabs, id.0 ^ 0x4000000000000000);
        let count = pane.tabs.len().max(1) as f32;
        let zoom_width = if self.layout.focus_history().len() > 1 { (34. * k).min(strip.w) } else { 0. };
        let request = self.zoomed.and_then(|_| {
            let current = self.current();
            let chat = self.navigation.work_groups().filter(|(group, _)| matches!(group, navigation::WorkGroup::Permission | navigation::WorkGroup::Answer)).flat_map(|(_, ids)| ids).find_map(|&id| self.chats.get(&id).filter(|_| Some(id) != current))?;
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
        let over = count > 1. && available > 114. * k && count * 128. * k > available - 36. * k;
        let room = (available - if over { 84. * k } else { 36. * k }).max(1.);
        let cap = if let [tab] = pane.tabs.as_slice() {
            let chat = self.session(tab.id).and_then(|id| self.chats.get(&id));
            let title = chat.map_or(l.t(L::New).into(), |c| self.codex_tab_title(c, l));
            let preferred = ui.measure(&title, Style::Control).ceil() + if tab.pinned { 91. } else { 77. } * k;
            preferred.clamp(220. * k, 380. * k)
        } else {
            220. * k
        };
        let tw = if over { (128. * k).min(room) } else { (room / count).min(cap) };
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
        let dragging = matches!(&self.capture, Some(Capture::Drag(d)) if d.moving && !matches!(d.origin, Action::Expand(_)));
        let (selection, end) = rail.animate(ui, pane, viewport, tw, dragging || self.splits.resizing_column, &mut self.surface);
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
            if let Some(c) = chat.filter(|c| c.meta.project.0 != 0 || c.meta.projectless()) {
                if self.settings.project_icons && tab.w >= 80. * k {
                    let art = Rect::new(x, tab.y + (tab.h - 16. * k) * 0.5, 16. * k, 16. * k);
                    if c.meta.projectless() {
                        sidebar::chat_icon(ui, art);
                    } else {
                        self.icon(ui, c.meta.project, art);
                    }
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
                let motion = ui.animate;
                ui.animate &= chat.and_then(Chat::work_start).is_none_or(|start| crate::duration::live_ms(ui.now_ms, start).is_some());
                let color = mark_color(ui, status);
                let badge = self.navigation.badges.entry(t.id).or_insert_with(|| navigation::Badge::new(ui.now, status));
                let color = badge.update(ui, status, color);
                tab_mark(ui, status, color, label.right() - 7. * k, label.y + label.h * 0.5);
                label.w -= 16. * k;
                ui.animate = motion;
            }
            ui.label(label, &title, Style::Control, p.text);
            ui.gfx.dl.confine(content, tab);
            if let Some(n) = self.surface.put(tab, Action::Tab(t.id), Role::Tab, &title) {
                n.selected = Some(active);
                describe_mark(n, l, status);
                let failure = chat.and_then(|c| c.failure_label(l));
                let description = match status {
                    Some(L::ChatFailed) => failure.as_deref().unwrap_or(l.t(L::ChatFailed)),
                    Some(L::ChatFinished) => ui.say("Work complete", "Работа завершена"),
                    Some(L::NeedsReply) => ui.say("Reply required", "Требуется ответ"),
                    Some(L::NeedsPermission) => ui.say("Permission required", "Требуется разрешение"),
                    Some(label) => l.t(label),
                    None => "",
                };
                if !description.is_empty() {
                    let mut help = format!("{title}\n{description}");
                    if status == Some(L::Running) {
                        if let Some(ms) = chat.and_then(|c| c.work_duration(ui.now_ms)) {
                            help.push_str(&format!(" · {}", crate::duration::elapsed(ms, ui.russian)));
                        }
                    }
                    n.help = Some(help);
                    n.show_help = true;
                } else if ui.hovered(label) && ui.measure(&title, Style::Control) > label.w {
                    n.help = Some(title.to_string());
                    n.show_help = true;
                }
            }
            if close && tab.w >= 28. * k {
                self.surface.button(ui, Rect::new(tab.right() - 24. * k, tab.y + (tab.h - 20. * k) * 0.5, 20. * k, 20. * k), Action::Close(t.id), l.t(L::CloseTab), "×")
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
        let plus = Rect::new(x, r.y, (36. * k).min((r.right() - zoom_width - prompt_width - x).max(0.)), h);
        if plus.w >= 16. * k {
            self.surface.button(ui, plus, action, l.t(label), "＋");
        }
        if let Some((session, label, name, width, text)) = request {
            let area = Rect::new(r.right() - zoom_width - width, r.y, width, h);
            self.surface.button(ui, area, Action::Working(session), &name, "");
            prompt_label(ui, area.inset(7. * k, 0.), label, &text);
        }
        if zoom_width >= 20. * k {
            let area = Rect::new(r.right() - zoom_width, r.y, zoom_width, h);
            let zoomed = self.zoomed.is_some();
            self.surface.button(ui, area, Action::ZoomPane(id), l.t(if zoomed { L::RestorePanes } else { L::ZoomPane }), "");
            let edge = if zoomed { 2. } else { 7. };
            let end = 9. - edge;
            for (dx, dy) in [(-k, -k), (k, -k), (k, k), (-k, k)] {
                let pt = |x: f32, y: f32| (area.x + area.w * 0.5 + x * dx, area.y + area.h * 0.5 + y * dy);
                ui.gfx.dl.polyline(&[pt(edge, end), pt(edge, edge), pt(end, edge)], 1.4 * k, p.secondary);
            }
        }
        ui.gfx.dl.rect(Rect::new(r.x, r.y + h - k, r.w, k), p.border)
    }
    fn preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        self.sidebar_preview(ui);
        let Some((x, y)) = self.pointer.filter(|&(x, y)| matches!(&self.capture, Some(Capture::Drag(d)) if d.moving && !matches!(d.origin, Action::Expand(_)) && (d.entry().is_none() || !self.on_side(x, y)))) else {
            self.transitions.preview(ui, None);
            return;
        };
        let mut target = None;
        let k = ui.scale;
        let p = ui.palette;
        if let Some(Capture::Drag(d)) = &mut self.capture {
            d.needs_frame = false;
        }
        let speed = self.drag_target(Point { x, y });
        let Some(Capture::Drag(d)) = &mut self.capture else { return };
        let dt = d.last_frame.replace(ui.now).map_or(0., |last| ui.now.saturating_duration_since(last).as_secs_f32().min(0.05));
        let Some(Capture::Drag(d)) = &self.capture else { return };
        let title = if d.unavailable {
            Some(ui.say("Cannot split here", "Разделение недоступно").into())
        } else if let Action::Tab(t) = d.origin {
            self.session(t).and_then(|id| self.chats.get(&id)).map(|c| self.codex_tab_title(c, self.lang()))
        } else {
            d.origin.drag_session().and_then(|id| self.chats.get(&id)).map(|c| self.codex_tab_title(c, self.lang()))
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
                _ => target = d.preview.map(rect),
            }
        }
        if d.unavailable {
            self.transitions.clear_preview();
        } else {
            self.transitions.preview(ui, target);
        }
        if let (Some(pair), Some(r)) = (d.pair, target) {
            let label = if pair.above { ui.say("Above two chats", "Над двумя чатами") } else { ui.say("Below two chats", "Под двумя чатами") };
            let w = (ui.measure(label, Style::Control) + 24. * k).min(r.w);
            let hint = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - 32. * k) * 0.5, w, 32. * k);
            ui.gfx.dl.round_rect(hint, p.pressed, 6. * k);
            center(ui, hint, label, Style::Control, p.text);
        }
        let width = (ui.measure(&title, Style::Control) + 22. * k).clamp(104. * k, 212. * k).min(self.size.w);
        let right = self.size.w - width - 4. * k;
        let bottom = self.size.h - 34. * k;
        let ghost_y = if y + 46. * k > self.size.h { y - 42. * k } else { y + 12. * k };
        let ghost = Rect::new((x + 10. * k).min(right).max(0.), ghost_y.min(bottom).max(0.), width, 30. * k);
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
    let (key, data): (u64, &[u8]) = if r.w > 96. { (0xd9c7_99a3_2b59_8ff1, include_bytes!(concat!(env!("OUT_DIR"), "/about.png"))) } else { (0xf867_bb96_41c5_09a7, include_bytes!("../../../../assets/icon/hicolor/96x96/apps/syntra.png")) };
    if ui.gfx.image(key, r) {
        return;
    }
    let Ok(mut decoder) = png::Decoder::new(std::io::Cursor::new(data)).read_info() else { return };
    let Some(len) = decoder.output_buffer_size() else { return };
    let mut bytes = vec![0; len];
    let Ok(info) = decoder.next_frame(&mut bytes) else { return };
    let pixels = match info.color_type {
        png::ColorType::Rgb => bytes[..info.buffer_size()].as_chunks::<3>().0.iter().flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255]).collect(),
        png::ColorType::Rgba => bytes,
        _ => return,
    };
    if ui.gfx.textures.insert(key, info.width, info.height, pixels).is_ok() {
        ui.gfx.image(key, r);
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

pub(super) fn sidebar_icon<B: TextBackend>(ui: &mut Ui<'_, B>, icon: L, x: f32, y: f32) {
    let k = ui.scale;
    let color = if icon == L::New { ui.palette.accent } else { ui.palette.secondary };
    let stroke = 1.35 * k;
    let rect = |dx: f32, dy: f32, w: f32, h: f32| Rect::new(x + dx * k, y + dy * k, w * k, h * k);
    let dl = &mut ui.gfx.dl;
    match icon {
        L::Sidebar => {
            dl.outline(rect(-8., -7., 16., 14.), color, 2.5 * k, stroke);
            dl.polyline(&[(x - 2.5 * k, y - 6.5 * k), (x - 2.5 * k, y + 6.5 * k)], stroke, color);
        }
        L::New | L::EnableProvider => Symbol::Plus.draw(dl, rect(-8., -8., 16., 16.), 16. * k, color),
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
        L::Statistics => {
            for (dx, h) in [(-5., 6.), (0., 13.), (5., 9.)] {
                dl.round_rect(rect(dx - 1.1, 6. - h, 2.2, h), color, k);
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
}

fn chat_label(c: &Chat) -> Option<L> {
    (c.work_activity() != Activity::Quiet || c.mark().is_some()).then(|| c.work_state())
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

pub(super) fn tinted_text(p: crate::theme::Palette, color: Color) -> Color {
    if p.dark {
        color
    } else {
        navigation::mix(color, p.text, 0.4)
    }
}

fn prompt_label<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, label: L, text: &str) -> f32 {
    let k = ui.scale;
    let amber = ui.palette.amber;
    prompt_icon(ui, label, amber, r.x + 7. * k, r.y + r.h * 0.5);
    if text.is_empty() {
        return 14. * k;
    }
    18. * k + ui.label(Rect::new(r.x + 18. * k, r.y, (r.w - 18. * k).max(0.), r.h), text, Style::Caption, tinted_text(ui.palette, amber))
}

fn prompt_icon<B: TextBackend>(ui: &mut Ui<'_, B>, label: L, amber: Color, x: f32, cy: f32) {
    let k = ui.scale;
    ui.gfx.dl.ring(Rect::new(x - 7. * k, cy - 7. * k, 14. * k, 14. * k), amber, 1.35 * k);
    if label == L::NeedsReply {
        let points = [(-2., -2.), (-1.6, -3.), (-0.4, -3.6), (1., -3.5), (2., -2.6), (2., -1.3), (0., 0.4), (0., 1.3)].map(|(dx, dy)| (x + dx * k, cy + dy * k));
        ui.gfx.dl.polyline(&points, 1.35 * k, amber);
    } else {
        ui.gfx.dl.round_rect(Rect::new(x - 0.8 * k, cy - 4. * k, 1.6 * k, 5.4 * k), amber, 0.8 * k);
    }
    ui.gfx.dl.circle(Rect::new(x - k, cy + 2.4 * k, 2. * k, 2. * k), amber);
}

fn tab_mark<B: TextBackend>(ui: &mut Ui<'_, B>, state: Option<L>, color: Color, x: f32, y: f32) {
    let k = ui.scale;
    match state {
        Some(label @ (L::NeedsReply | L::NeedsPermission)) => prompt_icon(ui, label, color, x, y),
        Some(L::ChatFailed) => {
            let points = [(0., -6.), (6., 5.), (-6., 5.), (0., -6.)].map(|(dx, dy)| (x + dx * k, y + dy * k));
            ui.gfx.dl.polyline(&points, 1.7 * k, color);
        }
        Some(L::Running) => ui.gfx.dl.ring(Rect::new(x - 5. * k, y - 5. * k, 10. * k, 10. * k), color, 2. * k),
        _ => status_dot(ui, color, x, y),
    }
}

fn mark_color<B: TextBackend>(ui: &mut Ui<'_, B>, state: Option<L>) -> Color {
    let p = ui.palette;
    match state {
        Some(L::NeedsReply | L::NeedsPermission | L::Attention) => p.amber,
        Some(L::ChatFailed) => p.red,
        Some(L::Running) => crate::duration::working(ui),
        Some(L::ChatFinished) => p.green,
        _ => Color::default(),
    }
}

fn status_dot<B: TextBackend>(ui: &mut Ui<'_, B>, color: Color, x: f32, y: f32) {
    if color.0 >> 24 != 0 {
        let d = (7. * ui.scale).round();
        ui.gfx.dl.circle(Rect::new((x - d * 0.5).round(), (y - d * 0.5).round(), d, d), color);
    }
}

fn mark<B: TextBackend>(ui: &mut Ui<'_, B>, label: Option<L>, x: f32, y: f32) -> Option<L> {
    let color = mark_color(ui, label);
    status_dot(ui, color, x, y);
    label
}
