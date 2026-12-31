use super::*;

impl App {
    pub(in crate::app) fn expand_finished(&self, pop: &mut Popup, focus: Option<&Action>) {
        let Panel::Workers(session, ref mut expanded) = pop.kind else { return };
        let Some(chat) = self.chats.get(&session) else { return };
        let focused = match focus {
            Some(A::Stream(_, Some(id))) => chat.workers.get(id),
            Some(A::StopGroup(_, _, _, runs)) if runs.len() == 1 => chat.workers.get(&runs[0].id),
            _ => None,
        };
        if let Some(w) = focused.filter(|w| w.status != WorkerStatus::Running) {
            *expanded = Some(w.kind);
        } else if expanded.is_none() && KINDS.into_iter().all(|kind| chat.workers.running(kind).next().is_none()) {
            *expanded = KINDS.into_iter().find(|&kind| chat.workers.finished(kind).next().is_some());
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct Motion {
    owner: Option<SessionId>,
    angle: motion::Tween,
    visibility: motion::Tween,
    turn: f32,
    progress: f32,
    drawn: Option<Range<usize>>,
    closing: Vec<syntra_gfx::render::Instance>,
    exit_start: f32,
}
impl Motion {
    pub(in crate::app) fn capture<B: TextBackend>(&mut self, gfx: &Gfx<B>, closing: bool) {
        if !closing || gfx.atlas_reset {
            self.closing.clear();
            self.drawn = None;
        } else if let Some(draw) = self.drawn.take().filter(|r| r.len() <= 16384) {
            self.exit_start = self.progress;
            if let Some(instances) = gfx.dl.instances.get(draw) {
                self.closing.extend_from_slice(instances);
            }
        }
    }
    pub(in crate::app) fn advance<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: Option<SessionId>) {
        if id.is_some() && self.owner != id {
            *self = Self { owner: id, ..Self::default() };
        }
        let open = id.is_some();
        let target = f32::from(open);
        self.turn = disclosure::turn(ui, &mut self.angle, open);
        self.progress = self.visibility.step(ui, target, if open { 165 } else { 135 }, true);
        if !open && self.turn == 0. {
            self.owner = None;
        }
        if self.progress == 0. || ui.gfx.atlas_reset {
            self.closing.clear();
        }
    }
    pub(in crate::app) fn angle(&self, id: SessionId) -> f32 {
        if self.owner == Some(id) {
            -90. * self.turn
        } else {
            0.
        }
    }
    pub(in crate::app) fn exit<B: TextBackend>(&self, ui: &mut Ui<'_, B>) {
        if self.closing.is_empty() || self.exit_start <= 0. {
            return;
        }
        let k = ui.scale;
        let dl = &mut ui.gfx.dl;
        let start = dl.instances.len();
        dl.instances.extend_from_slice(&self.closing);
        dl.shift(start, 0., ((self.exit_start - self.progress) * 5. * k).round());
        dl.fade(start, self.opacity() / (self.exit_start * (2. - self.exit_start)));
    }
    fn opacity(&self) -> f32 {
        self.progress * (2. - self.progress)
    }
}

#[derive(Default)]
pub(super) struct Layout {
    positions: Vec<f32>,
    clip: BySection<Option<(f32, f32)>>,
    height: f32,
    key: Option<(f32, f32, BySection<f32>)>,
}
impl Popup {
    pub(in crate::app) fn worker_wheel(&mut self, by: f32, animate: bool) {
        let list = &mut self.worker_list;
        self.reveal = false;
        list.anchor = None;
        if !animate {
            list.glide = None;
            self.scroll = (self.scroll + by).max(0.);
            return;
        }
        let (remaining, tick) = list.glide.take().filter(|(left, _)| left * by > 0.).unwrap_or_else(|| (0., Instant::now()));
        let span = list.bounds.h.max(by.abs());
        let delta = (remaining + by).clamp(-span, span);
        self.scroll = (self.scroll + delta * 0.12).max(0.);
        list.glide = Some((delta * 0.88, tick));
    }
}

impl List {
    fn scroll_step<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pos: &mut f32, max: f32) {
        let Some((remaining, since)) = self.glide.take() else {
            return;
        };
        let dt = ui.now.saturating_duration_since(since).as_secs_f32();
        let delta = remaining.clamp(-*pos, max - *pos);
        if !ui.animate || delta.abs() < 0.45 || dt > 0.14 {
            *pos += delta;
        } else {
            let rest = delta * (-dt * 32.).exp();
            *pos += delta - rest;
            self.glide = Some((rest, ui.now));
            ui.animate();
        }
    }

    pub(super) fn anchor_at(&self, rows: &[Item], scroll: f32) -> Option<(WorkerRun, bool, f32)> {
        let start = self.layout.positions.partition_point(|y| *y < scroll);
        rows.iter().zip(&self.layout.positions).skip(start).find_map(|(row, y)| {
            let A::Stream(_, Some(id)) = &row.action else {
                return None;
            };
            let e = self.get(id)?;
            Some((e.run.clone(), e.active, *y - scroll))
        })
    }
}
impl Layout {
    fn arrange(&mut self, rows: &[Item], line: f32, k: f32, amount: BySection<f32>, closing: &BySection<Vec<Item>>) {
        if self.key == Some((line, k, amount)) && self.positions.len() == rows.len() {
            return;
        }
        self.key = Some((line, k, amount));
        self.positions.clear();
        self.clip.fill(None);
        let mut y = 0.;
        let mut group: Option<usize> = None;
        for (i, item) in rows.iter().enumerate() {
            if matches!(item.action, A::WorkerControl(Op::Fold { .. })) {
                if let Some(slot) = group.take() {
                    let Some((start, _)) = self.clip[slot] else { continue };
                    y = start + (y - start) * amount[slot];
                    self.clip[slot] = Some((start, y));
                }
                if i > 0 {
                    y += 12. * k;
                }
            }
            if matches!(item.decor, Decor::Stop) {
                self.positions.push(self.positions.last().copied().unwrap_or_default());
                continue;
            }
            self.positions.push(y);
            y += line;
            if let A::WorkerControl(Op::Fold { kind, active }) = item.action {
                let slot = section_index(kind, active);
                self.clip[slot] = Some((y, y));
                group = Some(slot);
                y += closing[slot].len() as f32 * line;
            }
        }
        if let Some(slot) = group {
            if let Some((start, _)) = self.clip[slot] {
                y = start + (y - start) * amount[slot];
                self.clip[slot] = Some((start, y));
            }
        }
        for i in (1..self.positions.len()).rev() {
            self.positions[i - 1] = self.positions[i - 1].min(self.positions[i]);
        }
        self.height = y;
    }

    fn visible_height(&self, limit: f32, amount: BySection<f32>) -> f32 {
        let mut height = self.height.min(limit);
        for (clip, t) in self.clip.iter().zip(amount) {
            if let Some((start, end)) = clip {
                let rest = self.height - (end - start);
                if rest < limit {
                    height = height.min(rest + (limit - rest) * t);
                }
            }
        }
        height
    }
}

fn section<B: TextBackend>(sf: &mut Surface, ui: &mut Ui<'_, B>, mut r: Rect, entries: &[Item], selected: Option<usize>, angle: f32, open: bool) {
    let (p, k) = (ui.palette, ui.scale);
    let mid = r.y + r.h / 2.;
    if let Some(stop_item) = entries.get(1).filter(|i| matches!(i.action, A::Open(Panel::Confirm(..)))) {
        let width = (ui.measure(&stop_item.name, Style::Caption) + 16. * k).min(r.w * 0.52);
        let stop = Rect::new(r.right() - width, mid - 14. * k, width, 28. * k);
        let hot = selected == Some(1) || ui.hovered(stop);
        if hot {
            ui.gfx.dl.round_rect(stop, p.red.alpha(30), 6. * k);
        }
        let label = presentation::shorten(ui, &stop_item.name, stop.w - 10. * k, Style::Caption);
        paint::center(ui, stop, &label, Style::Caption, if hot { p.red } else { p.secondary });
        sf.put(stop, stop_item.action.clone(), Role::MenuItem, &stop_item.name);
        r.w = (stop.x - r.x - 4. * k).max(0.);
    }
    let item = &entries[0];
    let name = &item.name;
    if selected == Some(0) || ui.hovered(r) {
        ui.gfx.dl.round_rect(r.inset(0., k), p.hover, 6. * k);
    }
    ui.gfx.dl.chevron((r.x + 11. * k, mid), 8. * k, angle * 90., 1.4 * k, p.secondary);
    let x = r.x + 24. * k;
    let right = r.right() - 6. * k;
    let (label, count) = name.rsplit_once(" · ").unwrap_or((name, ""));
    let count_width = ui.measure(count, Style::Control) + k;
    let text = presentation::shorten(ui, label, (right - x - count_width - 10. * k).max(0.), Style::Strong);
    let width = ui.measure(&text, Style::Strong) + k;
    ui.label(Rect::new(x, r.y, width, r.h), &text, Style::Strong, p.text);
    ui.label(Rect::new(x + width + 7. * k, r.y, count_width, r.h), count, Style::Control, p.secondary);
    if let Some(node) = sf.put(r, item.action.clone(), Role::MenuItem, name) {
        node.expanded = Some(open);
    }
}

impl App {
    pub(in crate::app) fn draw_worker_overlay<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup, id: SessionId, ime: &mut Option<Rect>) {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let sf = &mut self.surface;
        let Some(area) = sf.worker_space.get(&id).copied() else { return };
        if let Some(hit) = sf.hits.iter().find(|h| sf.actions[h.action].1 == A::Open(Panel::Workers(id, None))) {
            pop.anchor = hit.area;
        }
        let confirm = matches!(pop.kind, Panel::Confirm(..));
        let list = &mut pop.worker_list;
        let title = l.t(if confirm { L::ConfirmStop } else { L::Workers });
        let compact = area.h < 152. * k;
        let bottom = area.bottom() - if compact { 0. } else { 10. * k };
        let available = (bottom - if compact { area.y } else { (area.y + 12. * k).min(48. * k) }).max(0.);
        let width = if compact { area.w } else { (690. * k).min((self.size.w - 24. * k).max(0.)) };
        let line = if compact { 30. * k } else { 35. * k };
        let pad = if compact { 0. } else { 10. * k };
        let toolbar = list.toolbar() && !confirm;
        let header = if compact || confirm { (32. * k).min(available * 0.32) } else { 0. };
        let search = if toolbar { (42. * k).min((available - header) * 0.58) } else { 0. };
        let amount = std::array::from_fn(|i| {
            let open = list.expanded(i);
            let t = list.sections[i].step(ui, f32::from(open), 195, list.initialized);
            if t == 0. || open {
                list.closing[i].clear();
            }
            t
        });
        list.initialized = true;
        list.layout.arrange(&pop.entries, line, k, amount, &list.closing);
        if let Some((run, active, dy)) = list.anchor.take() {
            if !pop.reveal && list.get(&run.id).is_some_and(|e| e.run == run && e.active == active && e.matched) {
                if let Some(at) = pop.entries.iter().position(|row| matches!(&row.action,A::Stream(_,Some(key)) if key==&run.id)) {
                    pop.scroll = list.layout.positions[at] - dy;
                }
            }
        }
        let empty = pop.entries.is_empty() && list.active();
        let rows_h = if empty { 82. * k } else { list.layout.height };
        let inner = (available - header - 2. * pad - search).max(0.);
        let wanted = if compact {
            inner
        } else if empty {
            rows_h
        } else {
            list.layout.visible_height(inner.min(456. * k), amount).max(line)
        };
        list.height = if list.active() { list.height.max(wanted) } else { wanted };
        let body = list.height.min(inner);
        let height = body + header + search + 2. * pad;
        let left = if compact { area.x } else { 12. * k };
        let x = if compact { left } else { pop.anchor.x.clamp(left, (self.size.w - width - left).max(left)) };
        let shift = ((1. - sf.worker_motion.progress) * 5. * k).round().min(height * 0.08);
        let r = Rect::new(x, bottom - height + shift, width, height - shift);
        list.bounds = r;
        let radius = if compact { 0. } else { 12. * k };
        let start = ui.gfx.dl.instances.len();
        sf.hits.set_layer(3);
        sf.group(Role::Menu, title, r, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, A::Disabled, Role::Pane, title);
        if !compact {
            ui.gfx.dl.shadow(r, p.shadow, radius, 14. * k);
        }
        ui.gfx.dl.round_rect(r, p.raised.alpha(255), radius);
        ui.gfx.dl.outline(r, p.outline, radius, k);
        let outer = if compact { 4. * k } else { 9. * k };
        if header > 0. {
            let bar = Rect::new(r.x + outer, r.y + pad, r.w - 2. * outer, header);
            let back = Rect::new(bar.x, bar.y, (ui.measure(l.t(L::Back), Style::Control) + 32. * k).min(bar.w * 0.45), bar.h);
            if ui.hovered(back) {
                ui.gfx.dl.round_rect(back, p.hover, 6. * k);
            }
            ui.gfx.dl.chevron((back.x + 11. * k, back.y + back.h / 2.), 8. * k, 180., 1.4 * k, p.text);
            ui.label(Rect::new(back.x + 21. * k, back.y, back.w - 21. * k, back.h), l.t(L::Back), Style::Control, p.text);
            sf.put(back, A::Dismiss, Role::Button, l.t(L::Back));
            ui.label(Rect::new(back.right(), bar.y, bar.w - back.w, bar.h), title, Style::Strong, p.text);
        }
        let button = if toolbar {
            let bar = Rect::new(r.x + outer + 3. * k, r.y + pad + header, r.w - 2. * outer - 6. * k, (search - 6. * k).min(33. * k).max(0.));
            list.toolbar_draw(ui, sf, pop.field, &mut pop.editor, bar, ime)
        } else {
            Rect::default()
        };
        let view = Rect::new(r.x + outer, r.y + pad + header + search, (width - 2. * outer).max(0.), (body - (shift - pad).max(0.)).max(0.));
        let shown = pop.row_to_show();
        if shown.is_some() || self.capture.is_some() {
            pop.worker_list.glide = None;
        }
        if let Some(at) = shown.and_then(|row| pop.worker_list.layout.positions.get(row)) {
            pop.scroll = pop.scroll.min(*at).max(at + line - body);
        }
        let list = &mut pop.worker_list;
        let max = (rows_h - body).max(0.);
        pop.scroll = pop.scroll.clamp(0., max);
        list.scroll_step(ui, &mut pop.scroll, max);
        let positions = &list.layout.positions;
        let base = view.y - pop.scroll;
        sf.clip(Some(view));
        let first = ui.gfx.dl.instances.len();
        if empty {
            let mid = view.y + view.h * 0.5;
            let name = ui.say("Nothing found", "Ничего не найдено");
            let msg = Rect::new(view.x, mid - 29. * k, view.w, 28. * k);
            paint::center(ui, msg, name, Style::Control, p.secondary);
            sf.put(msg, A::Disabled, Role::Text, name);
            let action = if list.kind.is_none() && list.states.is_empty() { ui.say("Clear search", "Очистить поиск") } else { ui.say("Reset filters", "Сбросить фильтры") };
            let w = (ui.measure(action, Style::Control) + 22. * k).min(view.w);
            let reset = Rect::new(view.x + (view.w - w) / 2., mid, w, 29. * k);
            if ui.hovered(reset) || list.focus == Some(Op::Reset) {
                ui.gfx.dl.round_rect(reset, p.hover, 6. * k);
            }
            paint::center(ui, reset, action, Style::Control, p.accent);
            sf.put(reset, A::WorkerControl(Op::Reset), Role::Button, action);
        } else if pop.entries.is_empty() {
            paint::center(ui, view, l.t(L::SlashNoAgents), Style::Control, p.secondary);
        }
        for (slot, items) in list.closing.iter().enumerate().filter(|(_, items)| !items.is_empty()) {
            let Some((a, b)) = list.layout.clip[slot] else { continue };
            let clip = Rect::new(view.x, base + a, view.w, b - a);
            let from = ui.gfx.dl.instances.len();
            for (i, item) in items.iter().enumerate() {
                let row = Rect::new(view.x, base + a + i as f32 * line, view.w, line);
                if row.y >= clip.bottom().min(view.bottom()) {
                    break;
                }
                if row.bottom() > view.y {
                    sf.clip(Some(Rect::default()));
                    sf.worker_row(ui, row, item, false, Some(list));
                }
            }
            ui.gfx.dl.confine(from, clip);
            ui.gfx.dl.fade(from, amount[slot]);
            sf.clip(Some(view));
        }
        let begin = positions.partition_point(|pos| *pos + line <= pop.scroll);
        let mut drawn = 0..0;
        for (i, item) in pop.entries.iter().enumerate().skip(begin) {
            let row = Rect::new(view.x, base + positions[i], view.w, line);
            if row.y > view.bottom() + 12. * k {
                break;
            }
            if row.y < view.bottom() {
                Popup::note_drawn(&mut drawn, i);
            }
            let focus = (list.focus.is_none() && list.menu.is_none()).then_some(pop.selected);
            let selected = focus == Some(i);
            if let A::WorkerControl(Op::Fold { kind, active }) = item.action {
                let slot = section_index(kind, active);
                if i > 0 {
                    ui.gfx.dl.rect(Rect::new(row.x + 7. * k, row.y - 6. * k, row.w - 14. * k, k), p.border);
                }
                section(sf, ui, row, &pop.entries[i..], focus.and_then(|n| n.checked_sub(i)), amount[slot], list.expanded(slot));
            } else if matches!(item.action, A::Open(Panel::Confirm(..))) {
                continue;
            } else if let A::Stream(_, Some(key)) = &item.action {
                let Some(e) = list.get(key) else { continue };
                let slot = section_index(e.kind, e.active);
                let Some((_, end)) = list.layout.clip[slot] else { continue };
                let mut clip = row;
                clip.h = (base + end - row.y).clamp(0., line);
                if clip.h <= 0. {
                    continue;
                }
                let at = ui.gfx.dl.instances.len();
                sf.clip(Some(Rect::new(view.x, view.y, view.w, (clip.bottom().min(view.bottom()) - view.y).max(0.))));
                sf.worker_row(ui, row, item, selected, Some(list));
                if let Some(stop) = pop.entries.get(i + 1).filter(|r| matches!(r.decor, Decor::Stop)) {
                    sf.row(ui, row, stop, focus == Some(i + 1), None);
                    if matches!(&self.capture,Some(Capture::WorkerStop(field,action)) if *field==pop.field && action.as_ref()==&stop.action) {
                        let button = Rect::new(row.right() - 30. * k, row.y + (line - 30. * k) * 0.5, 30. * k, 30. * k);
                        if ui.hovered(button) {
                            ui.gfx.dl.round_rect(button, p.red.alpha(38), 6. * k);
                        }
                    }
                }
                ui.gfx.dl.confine(at, clip);
                if amount[slot] < 1. {
                    ui.gfx.dl.fade(at, amount[slot]);
                }
                sf.clip(Some(view));
            } else if matches!(item.decor, Decor::Stop) {
                continue;
            } else if !sf.row(ui, row, item, selected, None) {
                let enabled = item.action != A::Disabled;
                let cancel = item.action == A::Dismiss;
                if enabled && (ui.hovered(row) || selected) {
                    ui.gfx.dl.round_rect(row, if cancel { p.hover } else { p.red.alpha(26) }, 6. * k);
                }
                let text = list::single_line(&item.name);
                let label = presentation::shorten(ui, &text, row.w - 20. * k, Style::Control);
                ui.label(
                    row.inset(10. * k, 0.),
                    &label,
                    Style::Control,
                    if cancel {
                        p.text
                    } else if enabled {
                        p.red
                    } else {
                        p.secondary
                    },
                );
                sf.put(row, item.action.clone(), if enabled { Role::MenuItem } else { Role::Text }, &item.name);
            }
            if matches!(&self.capture,Some(Capture::WorkerStop(field,action)) if *field==pop.field && action.as_ref()==&item.action) {
                let button = row;
                if ui.hovered(button) {
                    ui.gfx.dl.round_rect(button, p.red.alpha(38), 6. * k);
                }
            }
        }
        pop.drawn = drawn;
        ui.gfx.dl.confine(first, view);
        sf.clip(None);
        if rows_h > body && body > 0. {
            let thumb = Rect::new(r.right() - 5. * k, view.y + pop.scroll * body / rows_h, 3. * k, body * body / rows_h);
            ui.gfx.dl.round_rect(thumb, p.track, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb, body, rows_h - body, Some(pop.field));
        }
        sf.worker_motion.drawn = Some(start..ui.gfx.dl.instances.len());
        ui.gfx.dl.fade(start, sf.worker_motion.opacity());
        if list.menu.is_some() {
            list.dropdown(ui, sf, button, self.size);
        }
    }
}
