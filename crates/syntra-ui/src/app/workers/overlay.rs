use super::*;

fn section(item: &Item) -> bool {
    matches!(item.decor, Decor::Header(_)) || matches!(item.action, A::Open(Panel::Workers(..)))
}

fn row_positions(entries: &[Item], line: f32, space: f32) -> impl Iterator<Item = f32> + '_ {
    let mut offset = -line;
    entries.iter().enumerate().map(move |(i, item)| {
        if !matches!(item.decor, Decor::Stop) {
            offset += line;
            if i > 0 && section(item) {
                offset += space;
            }
        }
        offset
    })
}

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
        } else if expanded.is_none() && [WorkerKind::Agent, WorkerKind::Task].into_iter().all(|kind| chat.workers.running(kind).next().is_none()) {
            *expanded = [WorkerKind::Agent, WorkerKind::Task].into_iter().find(|&kind| chat.workers.finished(kind).next().is_some());
        }
    }

    pub(in crate::app) fn draw_worker_overlay<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup, id: SessionId) {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let sf = &mut self.surface;
        let Some(area) = sf.worker_space.get(&id).copied() else { return };
        if let Some(hit) = sf.hits.iter().find(|h| sf.actions[h.action].1 == A::Open(Panel::Workers(id, None))) {
            pop.anchor = hit.area;
        }
        let confirm = matches!(pop.kind, Panel::Confirm(..));
        let title = l.t(if confirm { L::ConfirmStop } else { L::Workers });
        let compact = area.h < 152. * k;
        let margin = if compact { 0. } else { 12. * k };
        let bottom = area.bottom() - if compact { 0. } else { 10. * k };
        let available = (bottom - area.y - margin).max(0.);
        let width = (area.w - 2. * margin).max(0.).min(if compact { area.w } else { 464. * k });
        let line = if compact { 30. * k } else { 34. * k };
        let gap = 10. * k;
        let pad = if compact { 0. } else { 10. * k };
        let header = if compact || confirm { (34. * k).min(available * 0.5) } else { 0. };
        let rows_h = row_positions(&pop.entries, line, gap).last().unwrap_or_default() + line;
        let body = if compact { available - header } else { rows_h.min((available - header - 2. * pad).min(392. * k)).max(0.) };
        let height = body + header + 2. * pad;
        let left = area.x + margin;
        let x = pop.anchor.x.clamp(left, (area.right() - margin - width).max(left));
        let r = Rect::new(x, bottom - height, width, height);
        let radius = if compact { 0. } else { 12. * k };
        sf.hits.set_layer(3);
        sf.group(Role::Menu, title, r, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, A::Disabled, Role::Pane, title);
        if !compact {
            ui.gfx.dl.shadow(r, p.shadow, radius, 14. * k);
        }
        ui.gfx.dl.round_rect(r, p.raised.alpha(255), radius);
        ui.gfx.dl.outline(r, p.outline, radius, k);
        if header > 0. {
            let bar = Rect::new(r.x + 6. * k, r.y + pad, r.w - 12. * k, header);
            let back = Rect::new(bar.x, bar.y, (ui.measure(l.t(L::Back), Style::Control) + 32. * k).min(bar.w * 0.45), bar.h);
            if ui.hovered(back) {
                ui.gfx.dl.round_rect(back, p.hover, 6. * k);
            }
            ui.gfx.dl.chevron((back.x + 11. * k, back.y + back.h / 2.), 8. * k, 180., 1.4 * k, p.text);
            ui.label(Rect::new(back.x + 21. * k, back.y, back.w - 21. * k, back.h), l.t(L::Back), Style::Control, p.text);
            sf.put(back, A::Dismiss, Role::Button, l.t(L::Back));
            ui.label(Rect::new(back.right(), bar.y, bar.w - back.w, bar.h), title, Style::Strong, p.text);
        }
        let viewport = Rect::new(r.x + 6. * k, r.y + pad + header, (r.w - 12. * k).max(0.), body);
        if pop.reveal {
            let at = row_positions(&pop.entries, line, gap).nth(pop.selected).unwrap_or_default();
            pop.scroll = pop.scroll.min(at).max(at + line - body);
            pop.reveal = false;
        }
        pop.scroll = pop.scroll.clamp(0., (rows_h - body).max(0.));
        sf.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        if pop.entries.is_empty() {
            paint::center(ui, viewport, l.t(L::SlashNoAgents), Style::Control, p.secondary);
        }
        for (i, (item, offset)) in pop.entries.iter().zip(row_positions(&pop.entries, line, gap)).enumerate() {
            let row = Rect::new(viewport.x, viewport.y + offset - pop.scroll, viewport.w, line);
            if row.y - gap > viewport.bottom() {
                break;
            }
            if row.bottom() <= viewport.y {
                continue;
            }
            if i > 0 && section(item) {
                ui.gfx.dl.rect(Rect::new(row.x + 9. * k, row.y - gap / 2., row.w - 18. * k, k), p.border);
            }
            if sf.row(ui, row, item, i == pop.selected, None) {
                continue;
            }
            let enabled = item.action != A::Disabled;
            if enabled && (ui.hovered(row) || i == pop.selected) {
                ui.gfx.dl.round_rect(row, p.red.alpha(26), 6. * k);
            }
            ui.label(row.inset(10. * k, 0.), &item.name, Style::Control, if enabled { p.red } else { p.secondary });
            sf.put(row, item.action.clone(), if enabled { Role::MenuItem } else { Role::Text }, &item.name);
        }
        ui.gfx.dl.confine(first, viewport);
        sf.clip(None);
        if rows_h > body && body > 0. {
            let thumb = Rect::new(r.right() - 5. * k, viewport.y + pop.scroll * body / rows_h, 3. * k, body * body / rows_h);
            ui.gfx.dl.round_rect(thumb, p.track, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb, body, rows_h - body, Some(pop.field));
        }
    }
}
