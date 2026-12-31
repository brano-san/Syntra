use super::*;
use crate::transcript::icons::Glyph;
use unicode_segmentation::UnicodeSegmentation;
use std::borrow::Cow;

pub(super) fn shorten<'a, B: TextBackend>(ui: &mut Ui<'_, B>, s: &'a str, width: f32, style: Style) -> Cow<'a, str> {
    if ui.measure(s, style) <= width {
        return s.into();
    }
    let target = (width - ui.measure("…", style)).max(0.);
    let end = ui.gfx.hit(s, ui.style(style), target);
    let mut at = s.grapheme_indices(true).map(|(i, _)| i).take_while(|i| *i <= end).last().unwrap_or_default();
    while at > 0 && ui.measure(&s[..at], style) + ui.measure("…", style) > width {
        at = s[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
    }
    if let Some(word) = s[..at].rfind(char::is_whitespace).filter(|word| *word > 0 && at - word < 9 && *word > at / 2) {
        at = word
    }
    format!("{}…", s[..at].trim_end()).into()
}

impl Surface {
    pub(in crate::app) fn worker_row<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, item: &Item, selected: bool, list: Option<&List>) {
        let Decor::Worker { state, started, ended } = item.decor else { return };
        let (p, k) = (ui.palette, ui.scale);
        let entry = match &item.action {
            A::Stream(_, Some(id)) => list.and_then(|l| l.get(id)),
            _ => None,
        };
        let active = state == WorkerStatus::Running;
        let elapsed = started
            .zip(ended.or_else(|| active.then_some(ui.now_ms)))
            .filter(|(s, e)| *s > 0 && (*s < *e || active && s == e))
            .map(|(s, e)| {
                let ms = (e - s) as u64;
                if active {
                    ui.wake_in(Duration::from_millis(1000 - ms % 1000));
                }
                if ms < 1000 && !active {
                    ui.say("<1s", "<1 с").into()
                } else {
                    crate::duration::elapsed(ms, ui.russian)
                }
            })
            .unwrap_or_else(|| "—".into());
        let cy = r.y + r.h / 2.;
        let copy = entry.filter(|e| e.command.is_some());
        let reserve = if copy.is_some() { 56. * k } else { 0. };
        let stop = if list.is_some_and(|l| !l.has_stop) { 0. } else { 30. * k };
        let navigation = Rect::new(r.x, r.y, (r.w - stop - reserve).max(0.), r.h);
        if selected || ui.hovered(navigation) {
            ui.gfx.dl.round_rect(navigation.inset(0., k), if ui.hovered(navigation) { p.pressed } else { p.hover }, 6. * k);
        }
        let color = entry.map_or(
            match state {
                WorkerStatus::Running => p.blue,
                WorkerStatus::Completed => p.green,
                WorkerStatus::Failed | WorkerStatus::Lost => p.red,
                _ => p.secondary,
            },
            |e| e.state.color(ui),
        );
        let cx = r.x + 12. * k;
        let icon = Rect::new(cx - 5. * k, cy - 5. * k, 10. * k, 10. * k);
        match state {
            WorkerStatus::Completed => ui.gfx.dl.polyline(&[(cx - 5. * k, cy), (cx - k, cy + 4. * k), (cx + 6. * k, cy - 4. * k)], 1.6 * k, color),
            WorkerStatus::Paused | WorkerStatus::Idle => {
                for dx in [-3., 1.] {
                    ui.gfx.dl.round_rect(Rect::new(cx + dx * k, icon.y, 2. * k, icon.h), color, k);
                }
            }
            WorkerStatus::Running => ui.gfx.dl.circle(icon.inset(k, k), color),
            WorkerStatus::Failed | WorkerStatus::Lost => paint::center(ui, Rect::new(r.x, r.y, 24. * k, r.h), if state == WorkerStatus::Failed { "!" } else { "×" }, Style::Strong, color),
            WorkerStatus::Stopped => ui.gfx.dl.round_rect(icon, color, 2. * k),
        }
        let arrow = navigation.right() - if copy.is_none() && list.is_some_and(|l| l.has_copy) { 56. * k } else { 0. };
        let right = arrow - 26. * k;
        let duration_w = if right - r.x > 150. * k * ui.text_scale { 72. * k * ui.text_scale } else { 0. };

        let status_w = if right - r.x > 360. * k * ui.text_scale { 114. * k * ui.text_scale } else { 0. };
        let start = r.x + 24. * k;
        let end = right - duration_w - status_w - 12. * k;
        let indent = (item.indent as f32 * 12. * k).min((end - start - 74. * k).max(0.));
        let label = Rect::new(start + indent, r.y, (end - start - indent).max(0.), r.h);
        let short = shorten(ui, &item.name, label.w, Style::Control);
        let first = ui.gfx.dl.instances.len();
        if let Some(e) = entry {
            for span in &e.spans {
                if let Some(fragment) = short.get(span.clone()).filter(|s| !s.contains('…')) {
                    let x = label.x + ui.measure(&short[..span.start], Style::Control);
                    let w = ui.measure(fragment, Style::Control);
                    ui.gfx.dl.round_rect(Rect::new(x - k, cy - 9. * k, w + 2. * k, 18. * k), p.accent.alpha(48), 3. * k);
                }
            }
        }
        ui.label(label, &short, Style::Control, p.text);
        ui.gfx.dl.confine(first, label);
        let status = item.value.as_deref().unwrap_or_default();
        if status_w > 0. {
            let rect = Rect::new(right - duration_w - status_w, r.y, status_w - 12. * k, r.h);
            let clipped = shorten(ui, status, rect.w, Style::Caption);
            ui.label(rect, &clipped, Style::Caption, if state == WorkerStatus::Failed { p.red } else { p.secondary });
        }
        if duration_w > 0. {
            let unit = ui.measure("0", Style::Caption).max(6. * k);
            let mut x = right;
            for ch in elapsed.chars().rev() {
                let glyph = ch.to_string();
                let w = if ch.is_ascii_digit() { unit } else { ui.measure(&glyph, Style::Caption) };
                x -= w;
                if x < right - duration_w {
                    break;
                }
                paint::center(ui, Rect::new(x, r.y, w + k, r.h), &glyph, Style::Caption, p.secondary);
            }
        }
        ui.gfx.dl.chevron((arrow - 11. * k, cy), 8. * k, 0., 1.4 * k, p.secondary);
        if let Some(n) = self.put(navigation, item.action.clone(), Role::MenuItem, &item.name) {
            n.value = Some(format!("{status} · {elapsed}"));
            n.show_help = short != item.name;
            if n.show_help {
                n.help = Some(item.name.clone());
            }
            n.selected = Some(selected);
            if !n.show_help && !item.detail.is_empty() && item.detail != item.name {
                n.help = Some(item.detail.clone());
            }
            if status_w == 0. {
                n.show_help = true;
                n.help = Some(format!("{} · {status} · {elapsed}", item.name));
            }
        }
        if let Some(e) = copy {
            let l = Lang(ui.russian);
            let copy = l.t(if e.raw_command { L::CopyCommand } else { L::CopyTaskText });
            let inspect = l.t(if e.raw_command { L::ViewCommand } else { L::ViewTaskText });
            let mut x = navigation.right();
            for (op, glyph, name) in [(Op::Copy(e.run.clone()), Glyph::Copy, copy), (Op::Inspect(e.run.clone()), Glyph::ExpandCode, inspect)] {
                let b = Rect::new(x, cy - 14. * k, 28. * k, 28. * k);
                if ui.hovered(b) || list.is_some_and(|l| l.focus.as_ref() == Some(&op)) {
                    ui.gfx.dl.round_rect(b, p.hover, 5. * k);
                }
                glyph.draw(ui, b, if ui.hovered(b) { p.text } else { p.secondary }, false);
                self.put(b, A::WorkerControl(op), Role::Button, name);
                x += b.w;
            }
        }
    }
}

impl App {
    pub(in crate::app) fn worker_tip<B: TextBackend>(&self, ui: &mut Ui<'_, B>) {
        let Some(pop) = &self.popup else { return };
        if pop.worker_list.menu.is_some() || pop.worker_list.glide.is_some() || self.capture.is_some() {
            return;
        }
        let keyboard = self.tabbed && pop.worker_list.focus.is_none();
        let id = if keyboard { self.surface.tree.focus } else { self.hover_id };
        let Some(id) = id else { return };
        let Some((_, action, _)) = self.surface.actions.iter().find(|(key, _, _)| *key == id) else { return };
        let Some(node) = self.surface.tree.nodes.iter().find(|n| n.id == id) else { return };
        let msg = match action {
            A::WorkerControl(Op::Filter | Op::Copy(_) | Op::Inspect(_) | Op::Clear) => Some(node.name.as_str()),
            A::StopGroup(..) => Some(self.lang().t(L::Stop)),
            _ => None,
        };
        let Some(msg) = msg else { return };
        if !keyboard {
            if self.hover.as_ref() != Some(action) || !ui.hovered(node.bounds) {
                return;
            }
            let elapsed = ui.now.saturating_duration_since(self.hover_since);
            let delay = Duration::from_millis(460);
            if elapsed < delay {
                ui.wake_in(delay - elapsed);
                return;
            }
        }
        let (p, k) = (ui.palette, ui.scale);
        let popup = pop.worker_list.bounds;
        let origin = node.bounds;
        let width = (410. * k).min(self.size.w - 16. * k);
        let line = ui.line_height(Style::Control);
        let limit = (((self.size.h - 28. * k) / line) as usize).min(6);
        if limit == 0 || width <= 30. * k {
            return;
        }
        let mut lines = Vec::new();
        let mut rest = msg.trim();
        while !rest.is_empty() && lines.len() < limit {
            let (head, tail) = paint::wrap_line(ui, rest, width - 22. * k, Style::Control);
            if lines.len() + 1 == limit && !tail.is_empty() {
                let text = format!("{head}…");
                lines.push(shorten(ui, &text, width - 22. * k, Style::Control).into_owned());
            } else {
                lines.push(head.into())
            }
            rest = tail;
        }
        let w = (lines.iter().map(|line| ui.measure(line, Style::Control)).fold(0., f32::max) + 22. * k).min(width);
        let h = line * lines.len() as f32 + 14. * k;
        let (x, y) = if popup.right() + w + 16. * k <= self.size.w {
            (popup.right() + 8. * k, origin.y)
        } else if popup.x > w + 16. * k {
            (popup.x - w - 8. * k, origin.y)
        } else {
            (origin.x, if origin.y > h + 16. * k { origin.y - h - 6. * k } else { origin.bottom() + 6. * k })
        };
        let x = x.clamp(8. * k, (self.size.w - w - 8. * k).max(8. * k));
        let y = y.clamp(8. * k, (self.size.h - h - 8. * k).max(8. * k));
        let r = Rect::new(x, y, w, h);
        ui.gfx.dl.shadow(r, p.shadow, 7. * k, 10. * k);
        ui.gfx.dl.round_rect(r, p.input.alpha(255), 7. * k);
        ui.gfx.dl.outline(r, p.outline, 7. * k, k);
        for (i, s) in lines.iter().enumerate() {
            ui.label(Rect::new(x + 10. * k, y + 7. * k + line * i as f32, w - 20. * k, line), s, Style::Control, p.text);
        }
    }
}
