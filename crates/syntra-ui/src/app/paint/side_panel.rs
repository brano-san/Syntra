use super::*;
use crate::app::sidebar::{Row, Section};
use crate::transcript::icons::Glyph;

fn muted_icon<B: TextBackend>(ui: &mut Ui<'_, B>, label: &mut Rect) {
    let k = ui.scale;
    if label.w < 36. * k {
        return;
    }
    let x = label.right() - 7. * k;
    let y = label.y + label.h / 2.;
    let color = ui.palette.secondary;
    ui.gfx.dl.ring(Rect::new(x - 5. * k, y - 5. * k, 10. * k, 10. * k), color, 1.2 * k);
    ui.gfx.dl.polyline(&[(x - 3.5 * k, y + 3.5 * k), (x + 3.5 * k, y - 3.5 * k)], 1.2 * k, color);
    label.w -= 17. * k;
}

impl App {
    pub(super) fn sidebar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect, open: bool) {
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
        let guide = side.x + 44. * k;
        for (hint, a, y) in [
            if self.settings.preferred_provider().is_some() { (L::New, Action::New(self.layout.focused()), side.y + 8. * k) } else { (L::EnableProvider, Action::ManageProviders, side.y + 8. * k) },
            (L::Search, Action::Open(Panel::Palette), side.y + 40. * k),
            (L::Add, Action::Add(None), side.y + 72. * k),
            (L::Statistics, Action::Stats(statistics::Op::Toggle), side.bottom() - 72. * k),
            (L::Archive, Action::Archive, side.bottom() - 40. * k),
        ] {
            let r = Rect::new(side.x + 8. * k, y, side.w - 16. * k, 32. * k);
            let hover = if a == Action::Archive && self.archive || hint == L::Statistics && self.stats.open { Some(p.hover) } else { self.surface.feedback.hover(ui, r, ui.hovered(r)) };
            if let Some(color) = hover {
                ui.gfx.dl.round_rect(r, color, 6. * k)
            }
            sidebar_icon(ui, hint, r.x + 16. * k, y + 16. * k);
            ui.label(Rect::new(guide, y, r.w - 40. * k, r.h), l.t(hint), Style::Control, p.text);
            self.surface.put(r, a, Role::Button, l.t(hint));
        }
        let mut offset = 108. * k;
        if let Some(label) = self.discovery_label() {
            let r = Rect::new(side.x + 8. * k, side.y + offset - 4. * k, side.w - 16. * k, 32. * k);
            if let Some(color) = self.surface.feedback.hover(ui, r, ui.hovered(r)) {
                ui.gfx.dl.round_rect(r, color, 6. * k);
            }
            ui.label(r.inset(10. * k, 0.), &label, Style::Control, p.accent);
            self.surface.put(r, Action::OpenDiscovered, Role::Button, &label);
            offset += r.h;
        }
        let mut view = Rect::new(side.x, side.y + offset, side.w, (side.h - offset - 72. * k).max(0.));
        let h = (if self.settings.appearance.compact { 26. } else { 30. } * k).max(ui.line_height(Style::Control) + 4. * k);
        view.h -= self.working_section(ui, view, h);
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

        self.navigation.sidebar_view = (view, h);
        self.navigation.waves.retain(|id, _| self.sidebar_rows[start..end].iter().any(|row| matches!(row, Row::Chat(s) if s == id)));
        let current = self.current();
        let primary = current.is_some_and(|id| self.sidebar_rows[start..end].contains(&Row::Chat(id)));
        let gap = self.prepare_rows(start..end);
        for i in start..end {
            let row = self.sidebar_rows[i];
            let session = row.session();
            let hit = Rect::new(side.x + 8. * k, view.y + i as f32 * h - self.side_scroll, side.w - 16. * k, h);
            let r = Rect { y: self.row_y(ui, i, gap), ..hit };
            let sel = session.is_some() && session == current && !(primary && matches!(row, Row::Shortcut(Section::Recent, _)));
            let context = matches!(self.popup.as_ref().map(|popup|&popup.kind), Some(Panel::Chat(id)) if session==Some(*id));
            let hover = if sel { Some(p.pressed) } else { self.surface.feedback.hover(ui, r, ui.hovered(r) && ui.hovered(view)) };
            if let Some(color) = hover {
                ui.gfx.dl.round_rect(r, color, 6. * k)
            }
            if context {
                ui.gfx.dl.round_rect(r, p.selected, 6. * k);
                ui.gfx.dl.outline(r.inset(k, k), p.accent, 6. * k, k);
            }
            if let Row::Heading(section) = row {
                let name = if self.archive { l.t(L::Archive) } else { section.title(l) };
                if !self.archive {
                    let expanded = section.expanded(&self.settings);
                    let angle = disclosure::fold(ui, &mut self.navigation.sections[section as usize], expanded);
                    if ui.hovered(r) || self.focused == Some(Action::FoldSection(section)) {
                        let x = (side.x + 26. * k + ui.measure(name, Style::Caption)).min(r.right() - 8. * k);
                        ui.gfx.dl.chevron((x, r.y + r.h / 2.), 8. * k, angle, 1.3 * k, p.secondary);
                    }
                    if let Some(node) = self.surface.put(hit, Action::FoldSection(section), Role::Button, name) {
                        node.expanded = Some(expanded);
                    }
                }
                ui.label(Rect::new(side.x + 16. * k, r.y, r.w - 30. * k, r.h), name, Style::Caption, p.secondary);
            } else if let Some(c) = session.and_then(|id| self.chats.get(&id)) {
                let title = self.navigation_title(c);
                let id = c.meta.id;
                let mut label = Rect::new(guide, r.y, side.right() - guide - 18. * k, h);
                let state = chat_label(c);
                let animate = ui.animate;
                ui.animate &= open && self.settings.appearance.shimmer && !self.navigation.hidden && r.y < view.bottom() && r.bottom() > view.y;
                reserve_status(ui, &mut label, state);
                if self.muted(notifications::ScopeId::Chat(id), ui.now_ms) {
                    muted_icon(ui, &mut label);
                }
                ui.animate = animate;
                let (action, role) = if let Row::Shortcut(section, _) = row {
                    let art = Rect::new(side.x + 16. * k, r.y + h / 2. - 8. * k, 16. * k, 16. * k);
                    if self.settings.project_icons {
                        if c.meta.projectless() {
                            sidebar::chat_icon(ui, art);
                        } else {
                            self.icon(ui, c.meta.project, art);
                        }
                    }
                    ui.label(label, &title, Style::Control, p.text);
                    (Action::Shortcut(section, id), Role::ListItem)
                } else {
                    if c.meta.pinned {
                        draw_pin(ui, label.x - 15. * k, r.y + h / 2.);
                    }
                    if r.y < view.bottom() && r.bottom() > view.y {
                        navigation::title(&mut self.navigation, ui, c, label, &title, open && self.settings.appearance.shimmer);
                    }
                    (Action::Reveal(id, None), Role::TreeItem)
                };
                let help = if role == Role::ListItem || self.navigation.title_numbers.contains_key(&id) { Some(format!("{title}\n{} · {}", self.working_location(c), c.meta.provider.label())) } else { None };
                if let Some(n) = self.surface.put(hit, action, role, &title) {
                    n.selected = Some(sel);
                    describe_mark(n, l, state);
                    if let Some(failure) = c.failure_label(l).filter(|_| state == Some(L::ChatFailed)) {
                        n.show_help = true;
                        n.help = Some(format!("{}\n{failure}", help.as_deref().unwrap_or(&title)));
                    } else if let Some(help) = help {
                        n.show_help = true;
                        n.help = Some(help);
                    } else if ui.hovered(label) && ui.measure(&title, Style::Control) > label.w {
                        n.show_help = true;
                        n.help = Some(title.to_string());
                    }
                }
            } else if let Row::Unassigned = row {
                let expanded = self.settings.sidebar.unassigned_open;
                let mid = r.y + h * 0.5;
                sidebar::chat_icon(ui, Rect::new(side.x + 16. * k, mid - 8. * k, 16. * k, 16. * k));
                let label = l.t(L::NoProject);
                let name = Rect::new(guide, r.y, side.w - 78. * k, h);
                ui.label(name, label, Style::Control, p.text);
                let angle = disclosure::fold(ui, &mut self.navigation.unassigned, expanded);
                if ui.hovered(r) || self.focused == Some(Action::Unassigned) {
                    let x = name.x + ui.measure(label, Style::Control).min(name.w) + 10. * k;
                    symbols::disclosure(&mut ui.gfx.dl, x, mid, k, angle, p.secondary);
                }
                if let Some(node) = self.surface.put(hit, Action::Unassigned, Role::TreeItem, label) {
                    node.expanded = Some(expanded);
                }
            } else if let Row::Project(project) = row {
                let Some(pr) = self.projects.iter().find(|pr| pr.id == project) else { continue };
                let angle = self.transitions.project(ui, pr);
                if self.icon_drop == Some(project) {
                    ui.gfx.dl.round_rect(r, p.drop, 6. * k);
                    ui.gfx.dl.outline(r.inset(k, k), p.accent, 6. * k, k);
                }
                let mid = r.y + h / 2.;
                self.icon(ui, project, Rect::new(side.x + 16. * k, mid - 8. * k, 16. * k, 16. * k));
                let label = self.project_label(pr);
                let mut name_rect = Rect::new(guide, r.y, side.w - 62. * k, h);
                let state = mark(ui, self.attention.projects.get(&project).filter(|_| pr.collapsed).map(|m| m.label()), name_rect.right() - 5. * k, mid);
                if state.is_some() {
                    name_rect.w -= 16. * k;
                }
                let extra_buttons = self.project_accessories(ui, pr, r, &mut name_rect);
                if self.muted(notifications::ScopeId::Project(project), ui.now_ms) {
                    muted_icon(ui, &mut name_rect);
                }
                if let Some(extra) = label.strip_prefix(&pr.name).and_then(|s| s.strip_prefix(" · ")) {
                    let width = ui.measure(extra, Style::Caption).min(name_rect.w * 0.42);
                    ui.label(Rect::new(name_rect.right() - width, r.y, width, h), extra, Style::Caption, p.secondary);
                    name_rect.w -= width + 6. * k
                }
                name_rect.w = (name_rect.w - 16. * k).max(0.);
                if ui.hovered(r) || self.focused == Some(Action::Expand(project)) {
                    let x = name_rect.x + ui.measure(&pr.name, Style::Control).min(name_rect.w) + 10. * k;
                    symbols::disclosure(&mut ui.gfx.dl, x, mid, k, angle, p.secondary);
                }
                ui.label(name_rect, &pr.name, Style::Control, p.text);
                if let Some(n) = self.surface.put(hit, Action::Expand(project), Role::TreeItem, &label) {
                    describe_mark(n, l, state);
                    if let Some(w) = pr.workspaces.first() {
                        n.show_help = true;
                        n.help = Some(format!("{}\n{}", n.name, w.root.path));
                    }
                    n.expanded = Some(!pr.collapsed)
                }
                for (bounds, action, name, detail) in extra_buttons {
                    if let Some(n) = self.surface.put(Rect { y: bounds.y + hit.y - r.y, ..bounds }, action, Role::Button, &name) {
                        n.show_help = true;
                        n.help = Some(detail)
                    }
                }
            }
        }

        self.insertion_line(ui);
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
    fn working_section<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, side: Rect, project_row: f32) -> f32 {
        use navigation::WorkRow;
        let k = ui.scale;
        let p = ui.palette;
        let all = self.navigation.working.len();
        let caption_height = ui.line_height(Style::Caption).max(16. * k);
        let heading = (26. * k).max(caption_height + 4. * k);
        let head_height = (32. * k).max(caption_height + 8. * k);
        let gap = 7. * k;
        let fixed = gap + head_height + 4. * k;
        let reserve = (2. * project_row).min((side.h - fixed - heading).max(project_row));
        let available = side.h - fixed - reserve;
        if self.archive || !self.settings.working || available < 0. {
            self.transitions.work_rows = Default::default();
            self.navigation.work_area = Rect::default();
            self.navigation.work_rows.clear();
            self.navigation.work_lines.clear();
            self.navigation.cards.clear();
            return 0.;
        }
        let open = self.settings.working_open;
        let progress = self.transitions.working(ui, open);
        let title_height = ui.line_height(Style::Control);
        let card = title_height + 2. * caption_height + 12. * k;
        let row_height = |row: &WorkRow| if matches!(row, WorkRow::Chat(_)) { card } else { heading };
        let rows = if progress == 0. || all == 0 {
            Default::default()
        } else if open && ui.hovered(self.navigation.work_area) && !self.navigation.work_rows.is_empty() && self.navigation.work_rows.iter().map(row_height).sum::<f32>() <= available {
            self.navigation.work_rows.clone()
        } else {
            self.navigation.work_preview(available, heading, card, self.settings.working_limit.maximum())
        };
        self.navigation.work_rows.clone_from(&rows);
        self.navigation.work_lines.clear();
        for row in &rows {
            if let WorkRow::Chat(id) = row {
                self.navigation.work_lines.push(*id);
            }
        }
        let (header, lines) = self.transitions.work_rows.advance(ui, all > 0, &rows, &self.chats, &mut self.navigation.cards);
        self.navigation.cards.retain(|id, _| lines.iter().any(|line| line.row == WorkRow::Chat(*id)));
        if header == 0. {
            self.navigation.work_area = Rect::default();
            return 0.;
        }
        let content = lines.iter().map(|line| line.opacity * row_height(&line.row)).sum::<f32>().min(available) * progress;
        let height = fixed * header + content;
        let head = Rect::new(side.x + 8. * k, side.bottom() - height + gap * header, side.w - 16. * k, head_height);
        let outer = self.surface.clip;
        let first = ui.gfx.dl.instances.len();
        if all == 0 || header < 1. {
            self.surface.clip(Some(Rect::default()));
        }
        let mid = head.y + head.h * 0.5;
        let options = Rect::new(head.right() - 24. * k, mid - 12. * k, 24. * k, 24. * k);
        let fold = Rect { w: options.x - head.x, ..head };
        let active: usize = self.navigation.counts.values().sum();
        let label = if ui.russian { format!("В работе  {active}") } else { format!("Working  {active}") };
        ui.gfx.dl.rect(Rect::new(side.x + 16. * k, head.y, side.w - 32. * k, k), p.border);
        if let Some(hover) = self.surface.feedback.hover(ui, head, all > 0 && ui.hovered(head)) {
            ui.gfx.dl.round_rect(head, hover, 5. * k)
        }
        ui.gfx.dl.chevron((side.x + 20. * k, mid), 8. * k, 90. * progress, 1.3 * k, p.secondary);
        ui.label(Rect::new(side.x + 34. * k, head.y, fold.w - 30. * k, head.h), &label, Style::Caption, p.secondary);
        if let Some(node) = self.surface.put(fold, Action::FoldWorking, Role::Button, &label) {
            node.expanded = Some(open)
        }
        let active = self.popup.as_ref().is_some_and(|popup| matches!(popup.kind, Panel::WorkOptions | Panel::WorkLimit));
        if active || ui.hovered(options) {
            ui.gfx.dl.round_rect(options, if active { p.selected } else { p.pressed }, 5. * k);
        }
        Glyph::Menu.draw(ui, options, p.secondary, true);
        if let Some(node) = self.surface.put(options, Action::Open(Panel::WorkOptions), Role::Button, ui.say("Working section options", "Настроить раздел «В работе»")) {
            node.expanded = Some(active);
        }
        if header < 1. {
            ui.gfx.dl.fade(first, header);
            ui.gfx.dl.confine(first, Rect::new(side.x, head.y, side.w, head_height * header));
        }
        let view = Rect::new(side.x, head.y + head.h * header, side.w, content);
        self.navigation.work_area = view;
        let mut y = view.y;
        for line in lines {
            let row = line.row;
            let row_h = row_height(&row);
            let r = Rect::new(head.x, y, head.w, row_h - k);
            let extent = row_h * line.opacity;
            y += extent;
            if extent < k || r.y >= view.bottom() {
                continue;
            }
            let shown = overlap(view, Rect { h: extent, ..r });
            let enabled = open && !line.leaving && line.opacity >= 0.5;
            self.surface.clip(Some(if enabled { outer.map_or(shown, |r| overlap(shown, r)) } else { Rect::default() }));
            let first = ui.gfx.dl.instances.len();
            if enabled && ui.hovered(shown) {
                ui.gfx.dl.round_rect(r, p.hover, 5. * k)
            }
            match row {
                WorkRow::More(count) => {
                    let label = navigation::more_chats(self.lang(), count);
                    let text = Rect::new(r.x + 34. * k, r.y, r.w - 56. * k, r.h);
                    let width = ui.label(text, &label, Style::Caption, tinted_text(p, p.accent));
                    ui.gfx.dl.chevron((text.x + width.min(text.w) + 10. * k, r.y + r.h / 2.), 7. * k, 0., 1.3 * k, p.accent);
                    self.surface.put(r, Action::Open(Panel::Working(0)), Role::Button, &label);
                }
                WorkRow::Heading(group, count) => {
                    let expanded = !self.navigation.folded(group);
                    let label = group.label(self.lang(), count);
                    let angle = disclosure::fold(ui, &mut self.navigation.groups[group as usize], expanded);
                    ui.gfx.dl.chevron((r.x + 18. * k, r.y + r.h / 2.), 7. * k, angle, 1.3 * k, p.secondary);
                    ui.label(Rect::new(r.x + 34. * k, r.y, r.w - 40. * k, r.h), &label, Style::Caption, p.secondary);
                    if let Some(node) = self.surface.put(r, Action::FoldWorkGroup(group), Role::Button, &label) {
                        node.expanded = Some(expanded);
                    }
                }
                WorkRow::Chat(id) => self.working_card(ui, r, id, enabled),
            }
            ui.gfx.dl.confine(first, shown);
            if line.opacity < 1. {
                ui.gfx.dl.fade(first, line.opacity);
            }
        }
        self.surface.clip(outer);
        height
    }

    fn working_card<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, id: SessionId, enabled: bool) {
        let Some(c) = self.chats.get(&id) else { return };
        let p = ui.palette;
        let k = ui.scale;
        let title_height = ui.line_height(Style::Control);
        let caption_height = ui.line_height(Style::Caption).max(16. * k);

        let l = self.lang();
        let state = c.work_state();
        let selected = self.current() == Some(id);
        let art = Rect::new(r.x + 9. * k, r.y + title_height * 0.5 - 4. * k, 16. * k, 16. * k);
        let indent = if self.settings.project_icons {
            if c.meta.projectless() {
                sidebar::chat_icon(ui, art);
            } else {
                self.icon(ui, c.meta.project, art);
            }
            34. * k
        } else {
            9. * k
        };
        let title = self.navigation_title(c);
        let detail = self.working_detail(c, &self.working_location(c), ui.now_ms);
        let mut first_line = Rect::new(r.x + indent, r.y + 4. * k, r.w - indent - 9. * k, title_height);
        let motion = ui.animate;
        ui.animate &= enabled && !self.navigation.hidden && self.settings.appearance.shimmer;
        let stopped = state == L::ChatFinished && c.work_result == Some(syntra_core::records::WorkResult::Stopped);
        let pill = match state {
            L::UsageStopped => continuation::stage(c.limit_phase.unwrap_or(LimitPhase::Paused), l),
            L::Running => ui.say("Working", "В работе"),
            L::NeedsPermission => ui.say("Needs approval", "Разрешение"),
            L::NeedsReply => ui.say("Needs input", "Нужен ответ"),
            L::ChatFailed => ui.say("Error", "Ошибка"),
            L::ChatInterrupted => ui.say("Interrupted", "Прервано"),
            _ if stopped => ui.say("Stopped", "Остановлено"),
            _ => ui.say("Done", "Готово"),
        };
        let ink = if matches!(state, L::UsageStopped | L::ChatInterrupted) {
            p.amber
        } else if stopped {
            p.secondary
        } else if state == L::Running {
            p.blue
        } else {
            mark_color(ui, Some(state))
        };
        let w = (ui.measure(pill, Style::Caption).ceil() + 12. * k).min(first_line.w.max(0.));
        let bounds = Rect::new(first_line.right() - w, first_line.y + (title_height - caption_height) * 0.5, w, caption_height);
        ui.gfx.dl.round_rect(bounds, ink.alpha(32), caption_height * 0.5);
        center(ui, bounds, pill, Style::Caption, tinted_text(p, ink));
        first_line.w = (first_line.w - w - 6. * k).max(0.);
        ui.label(first_line, &title, Style::Control, p.text);
        let operation = Rect::new(first_line.x, first_line.bottom() + k, r.w - indent - 9. * k, caption_height);
        let epoch = *self.navigation.clock.get_or_insert(ui.now);
        if let Some(wait) = self.limit_for(id).filter(|_| state == L::UsageStopped) {
            ui.label(operation, &self.reset_time(wait, ui.now_ms), Style::Caption, p.secondary);
        } else {
            self.navigation.cards.entry(id).or_default().draw(ui, c, operation, epoch);
        }
        ui.animate = motion;
        let line = Rect { y: operation.bottom() + k, ..operation };
        let project = self.work_project(c);
        if let Some(ms) = c.work_duration(ui.now_ms) {
            let time = format!(" · {}", crate::duration::elapsed(ms, ui.russian));
            let width = ui.measure(&time, Style::Caption);
            let project_width = (line.w - width).max(0.);
            let name = rows::middle(ui, project, project_width, Style::Caption);
            let drawn = ui.label(Rect { w: project_width, ..line }, &name, Style::Caption, p.secondary);
            let x = line.x + drawn.min(project_width);
            ui.label(Rect::new(x, line.y, line.right() - x, line.h), &time, Style::Caption, p.secondary);
            if enabled && c.work_start().is_some() && !self.navigation.hidden && line.y < self.navigation.work_area.bottom() {
                let step = if ms >= 86_400_000 {
                    3_600_000
                } else if ms >= 3_600_000 {
                    60_000
                } else {
                    1000
                };
                ui.wake_in(Duration::from_millis(step - ms % step));
            }
        } else {
            ui.label(line, project, Style::Caption, p.secondary);
        }
        if let Some(n) = self.surface.put(r, Action::Working(id), Role::Button, &title) {
            n.selected = Some(selected);
            describe_mark(n, l, Some(state));
            n.show_help = true;
            n.help = Some(format!("{title}\n{detail}"));
        }
    }

    fn project_accessories<B: TextBackend>(&self, ui: &mut Ui<'_, B>, pr: &Project, r: Rect, name: &mut Rect) -> Vec<(Rect, Action, String, String)> {
        let k = ui.scale;
        let p = ui.palette;
        let mut out = Vec::new();
        let mut right = name.right();
        let menu = Action::Open(Panel::Project(pr.id));
        let active = self.focus == Region::Sidebar
            && self.focused.as_ref().is_some_and(|action| *action == Action::Expand(pr.id) || *action == menu || matches!(action, Action::NewIn(id, _) if *id == pr.id) || matches!(action, Action::Open(Panel::Changes(root)) if Some(root) == self.project_root(pr)));
        let show = active || ui.hovered(r) || self.popup.as_ref().is_some_and(|p| p.kind == Panel::Project(pr.id));
        let new = self.project_root(pr).and_then(|root| pr.workspaces.iter().find(|w| w.root == *root)).filter(|_| !pr.archived && self.settings.preferred_provider().is_some());
        let l = self.lang();
        let actions = if new.is_some() { 50. * k } else { 25. * k };
        if let Some((root, stats)) = self.project_root(pr).and_then(|root| self.navigation.stats.get(root).map(|s| (root, s))).filter(|(_, s)| s.changed > 0) {
            let full = format!("+{} −{}", stats.additions, stats.deletions);
            let compact = |n: u64| match n {
                1_000_000.. => format!("{}M", n / 1_000_000),
                10_000.. => format!("{}k", n / 1000),
                _ => n.to_string(),
            };
            let added = format!("+{}", compact(stats.additions));
            let removed = format!("−{}", compact(stats.deletions));
            let a = ui.signed_width(&added);
            let d = ui.signed_width(&removed);
            let width = a + d + 6. * k;
            let x = if right - width - name.x >= 28. * k + actions {
                let x = right - width;
                ui.signed_count(Rect::new(x, r.y, a, r.h), &added, p.green);
                ui.signed_count(Rect::new(right - d, r.y, d, r.h), &removed, p.red);
                x - 5. * k
            } else {
                let x = right - 18. * k;
                ui.gfx.dl.ring(Rect::new(x + 4. * k, r.y + r.h / 2. - 4. * k, 8. * k, 8. * k), p.neutral, 1.5 * k);
                x
            };
            let zone = Rect::new(x, r.y, right - x, r.h);
            let detail = navigation::stats_detail(stats, ui.russian);
            out.push((zone, Action::Open(Panel::Changes(root.clone())), format!("{} · {} {full}", pr.name, l.t(L::GitChanges)), detail));
            right = x;
        }
        if show {
            let mut add = |button: Action, label: &str, symbol: Symbol| {
                let rect = Rect::new(right - 23. * k, r.y + 2. * k, 23. * k, r.h - 4. * k);
                right = rect.x - 2. * k;
                if ui.hovered(rect) {
                    ui.gfx.dl.round_rect(rect, p.selected, 4. * k)
                }
                symbol.draw(&mut ui.gfx.dl, rect, 16. * k, p.text);
                let label = format!("{label} · {}", pr.name);
                out.push((rect, button, label.clone(), label));
            };
            add(menu, l.t(L::ProjectActions), Symbol::More);
            if let Some(workspace) = new {
                add(Action::NewIn(pr.id, workspace.id), l.t(L::New), Symbol::Plus);
            }
        } else {
            right -= actions;
        }
        if let Some(n) = self.navigation.counts.get(&pr.id).filter(|n| **n > 1 && right - name.x > (100. * k).max(ui.measure(&pr.name, Style::Control) + 26. * k)) {
            right -= 22. * k;
            center(ui, Rect::new(right, r.y, 20. * k, r.h), &n.to_string(), Style::Caption, p.secondary);
        }
        name.w = (right - name.x - 4. * k).max(0.);
        out
    }
}

fn draw_pin<B: TextBackend>(ui: &mut Ui<'_, B>, x: f32, y: f32) {
    let k = ui.scale;
    let pt = |a: f32, b: f32| (x + (a - b) * 0.707 * k, y + (a + b) * 0.707 * k);
    let color = ui.palette.secondary;
    ui.gfx.dl.polyline(&[pt(-3., -6.), pt(3., -6.), pt(2., -5.), pt(2., -1.), pt(4., 1.), pt(-4., 1.), pt(-2., -1.), pt(-2., -5.), pt(-3., -6.)], 1.25 * k, color);
    ui.gfx.dl.polyline(&[pt(0., 1.), pt(0., 6.)], 1.3 * k, color);
}
