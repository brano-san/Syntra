use super::*;
use super::paint::{center, wrap_line};

impl Popup {
    pub(super) fn confirmation(&self) -> bool {
        self.entries.last().is_some_and(|entry| matches!(entry.action, Action::RunCodex(..) | Action::RunSeparateReview(..) | Action::RunRemote(_) | Action::CodexExtra(_, "voice", _)))
            || matches!(self.kind, Panel::FullDefault | Panel::FullAccess(_) | Panel::Delete(_) | Panel::DeleteProject(_) | Panel::ClaudeSlash(_))
    }
}

impl App {
    pub(super) fn draw_confirmation<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup) {
        let (k, p, l) = (ui.scale, ui.palette, self.lang());
        let title = match pop.kind {
            Panel::Commands(_, suggestions::Listing::Codex(_)) => ui.say("Run Codex command?", "Выполнить команду Codex?"),
            Panel::ClaudeExtra(_, claude_extra::View::ConfirmRemote(_)) => ui.say("Change Remote Control?", "Изменить удалённое управление?"),
            Panel::CodexExtra(_, L::CodexVoice) => ui.say("Start voice dictation?", "Начать диктовку?"),
            Panel::ClaudeSlash(_) => ui.say("Run Claude command?", "Выполнить команду Claude?"),
            Panel::Delete(_) => ui.say("Delete chat", "Удалить чат"),
            Panel::DeleteProject(_) => l.t(L::RemoveProject),
            Panel::FullDefault => ui.say("Full access by default", "Полный доступ по умолчанию"),
            _ => l.t(L::Full),
        };
        let (alternate, entries) = match pop.entries.split_last() {
            Some((item, rest)) if matches!(item.action, Action::RunSeparateReview(..)) => (Some(item), rest),
            _ => (None, pop.entries.as_slice()),
        };
        let Some((confirm, rows)) = entries.split_last() else { return };
        let Some((cancel, details)) = rows.split_last() else { return };
        let Some((subject, body)) = details.split_first() else { return };
        let danger = matches!(pop.kind, Panel::Delete(_) | Panel::DeleteProject(_));
        let color = if danger { p.red } else { p.amber };
        let w = (464. * k * ui.text_scale.max(1.)).min(self.size.w - 24. * k).max(1.);
        let pad = (20. * k).min(w * 0.08);
        let width = w - 2. * pad;
        let heading = (40. * k).max(ui.line_height(Style::Heading(2)) + 8. * k);
        let line = ui.line_height(Style::Control).max(19. * k);
        let button = (34. * k).max(line + 12. * k);
        let primary = (ui.measure(&confirm.name, Style::Control) + 32. * k).min(width);
        let neutral = (ui.measure(&cancel.name, Style::Control) + 32. * k).max(84. * k);
        let stacked = primary + neutral + 8. * k > width;
        let main_footer = if stacked { button * 2. + 8. * k } else { button };
        let footer = main_footer + if alternate.is_some() { button + 8. * k } else { 0. };
        let mut lines = Vec::new();
        let mut total = 0.;
        for item in body {
            let mut s = item.name.as_str();
            while !s.is_empty() {
                let (text, rest) = wrap_line(ui, s, width, Style::Control);
                lines.push((text, total));
                total += line;
                s = rest;
            }
            total += 6. * k;
        }
        let fixed = heading + line + footer + 60. * k;
        let h = (fixed + total).min(self.size.h - 16. * k).max(fixed);
        let r = Rect::new(((self.size.w - w) * 0.5).round(), ((self.size.h - h) * 0.5).round(), w, h);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, title, r, Region::Menu, pop.field);
        sf.put(self.size, Action::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, title);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 22. * k);
        ui.gfx.dl.round_rect(r, p.window, 12. * k);
        ui.gfx.dl.outline(r, p.outline, 12. * k, k);
        let left = r.x + pad;
        let head = Rect::new(left, r.y + 8. * k, width - 32. * k, heading);
        ui.label(head, title, Style::Heading(2), p.text);
        sf.button(ui, Rect::new(r.right() - 42. * k, head.y + (heading - 32. * k) * 0.5, 32. * k, 32. * k), Action::Dismiss, l.t(L::Close), "×");
        let subject_rect = Rect::new(left, head.bottom(), width, line);
        ui.label(subject_rect, &subject.name, Style::Strong, p.text);
        sf.put(subject_rect, Action::Disabled, Role::Heading, &subject.name);
        let view = Rect::new(left, subject_rect.bottom() + 10. * k, width, h - fixed);
        pop.scroll = pop.scroll.clamp(0., (total - view.h).max(0.));
        sf.clip(Some(view));
        let start = ui.gfx.dl.instances.len();
        for (text, top) in lines {
            let at = Rect::new(left, view.y + top - pop.scroll, width, line);
            ui.label(at, text, Style::Control, p.secondary);
            sf.put(at, Action::Disabled, Role::Text, text);
        }
        ui.gfx.dl.confine(start, view);
        sf.clip(None);
        if total > view.h + 0.5 {
            let thumb_bounds = Rect::new(view.right() + 5. * k, view.y + view.h * pop.scroll / total, 3. * k, view.h * view.h / total);
            ui.gfx.dl.round_rect(thumb_bounds, p.track, 2. * k);
            sf.feedback.thumb(ui, thumb_bounds);
        }
        let y = r.bottom() - footer - 16. * k;
        ui.gfx.dl.rect(Rect::new(left, y - 12. * k, width, k), p.border);
        let primary = Rect::new(if stacked { left } else { left + width - primary }, y + main_footer - button, if stacked { width } else { primary }, button);
        let neutral = Rect::new(if stacked { left } else { primary.x - 8. * k - neutral }, y, if stacked { width } else { neutral }, button);
        let extra = alternate.map(|item| (Rect::new(left, y + footer - button, width, button), item, color));
        for (area, item, ink) in [(neutral, cancel, p.text), (primary, confirm, color)].into_iter().chain(extra) {
            let selected = pop.entries.get(pop.selected).is_some_and(|chosen| chosen.action == item.action);
            let hover = ui.hovered(area);
            let action = item.action != Action::Dismiss;
            let fill = if action {
                color.alpha(if hover { 58 } else { 32 })
            } else if hover {
                p.pressed
            } else {
                p.raised
            };
            ui.gfx.dl.round_rect(area, fill, 7. * k);
            ui.gfx.dl.outline(
                area,
                if selected && self.tabbed {
                    p.focus
                } else if action {
                    color.alpha(125)
                } else {
                    p.outline
                },
                7. * k,
                k,
            );
            center(ui, area, &item.name, Style::Control, ink);
            if let Some(node) = sf.put(area, item.action.clone(), Role::Button, &item.name) {
                node.selected = Some(selected);
            }
        }
    }
}
