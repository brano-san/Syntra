use super::*;
use crate::transcript::icons::Glyph;

impl List {
    pub(super) fn toolbar_draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, sf: &mut Surface, field: u64, editor: &mut Editor, r: Rect, ime: &mut Option<Rect>) -> Rect {
        let (p, k) = (ui.palette, ui.scale);
        let hint = ui.say("Search agents and tasks", "Поиск агентов и задач");
        let button = Rect::new(r.right() - r.h, r.y, r.h, r.h);
        let search = Rect::new(r.x, r.y, (button.x - r.x - 6. * k).max(0.), r.h);
        ui.gfx.dl.round_rect(search, p.input, 7. * k);
        ui.gfx.dl.outline(search, if self.editing() { p.focus } else { p.border }, 7. * k, k);
        let lens = Rect::new(search.x + 2. * k, r.y, 28. * k, r.h);
        Glyph::Search.draw(ui, lens, p.secondary, false);
        let clear = !editor.draft.text.is_empty();
        let text = Rect::new(lens.right(), r.y + (r.h - ui.line_height(Style::Prose)) * 0.5, (search.w - if clear { 60. } else { 37. } * k).max(1.), ui.line_height(Style::Prose));
        let cursor = editor.draw(ui, text, self.editing(), hint);
        if self.editing() {
            *ime = cursor
        }
        if let Some(node) = sf.put(search, A::Field(Field::Dialog(field)), Role::Edit, hint) {
            editor.describe(node, 4096);
        }
        if clear {
            let close = Rect::new(search.right() - 29. * k, r.y + 2. * k, 27. * k, r.h - 4. * k);
            let name = ui.say("Clear search", "Очистить поиск");
            if self.focus == Some(Op::Clear) || ui.hovered(close) {
                ui.gfx.dl.round_rect(close, p.hover, 5. * k);
            }
            paint::center(ui, close, "×", Style::Control, p.secondary);
            sf.put(close, A::WorkerControl(Op::Clear), Role::Button, name);
        }
        let hot = self.menu.is_some() || self.focus == Some(Op::Filter) || ui.hovered(button);
        let color = if self.active() {
            p.accent
        } else if hot {
            p.text
        } else {
            p.secondary
        };
        ui.gfx.dl.round_rect(
            button,
            if hot {
                p.pressed
            } else if self.active() {
                p.accent.alpha(24)
            } else {
                p.input
            },
            7. * k,
        );
        ui.gfx.dl.outline(button, if self.active() { p.accent.alpha(165) } else { p.border }, 7. * k, k);
        let (x, y) = (button.x + button.w / 2., button.y + button.h / 2.);
        for (dy, dx) in [(-4., -3.), (4., 3.)] {
            let cy = y + dy * k;
            let cx = x + dx * k;
            for (a, b) in [(x - 8. * k, cx - 2. * k), (cx + 2. * k, x + 8. * k)] {
                ui.gfx.dl.round_rect(Rect::new(a, cy - 0.7 * k, b - a, 1.4 * k), color, k);
            }
            ui.gfx.dl.ring(Rect::new(cx - 2.5 * k, cy - 2.5 * k, 5. * k, 5. * k), color, 1.4 * k);
        }
        let name = ui.say("Filter by type and status", "Фильтр по типу и статусу");
        if let Some(n) = sf.put(button, A::WorkerControl(Op::Filter), Role::Button, name) {
            n.selected = Some(self.active());
        }
        button
    }

    pub(super) fn dropdown<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, sf: &mut Surface, button: Rect, window: Rect) {
        let Some(cursor) = &self.menu else { return };
        let (k, p, l) = (ui.scale, ui.palette, Lang(ui.russian));
        let choices = self.choices();
        let step = 30. * k;
        let gap = 9. * k;
        let offset = |i: usize| i as f32 * step + f32::from(i >= 3) * gap + f32::from(i + 1 == choices.len()) * gap;
        let content = offset(choices.len() - 1) + step;
        let w = (244. * k).min(window.w - 16. * k);
        let below = window.bottom() - button.bottom() - 14. * k;
        let above = button.y - 14. * k;
        let down = below >= content + 10. * k || below >= above;
        let h = (content + 10. * k).min(if down { below } else { above }).max(0.);
        let x = (button.right() - w).clamp(8. * k, (window.right() - w - 8. * k).max(8. * k));
        let y = if down { button.bottom() + 6. * k } else { button.y - h - 6. * k };
        let r = Rect::new(x, y, w, h);
        let view = r.inset(5. * k, 5. * k);
        sf.hits.set_layer(4);
        sf.put(window, A::WorkerControl(Op::Dismiss), Role::Pane, l.t(L::Close));
        sf.put(r, A::Disabled, Role::Pane, ui.say("Filters", "Фильтры"));
        ui.gfx.dl.shadow(r, p.shadow, 9. * k, 11. * k);
        ui.gfx.dl.round_rect(r, p.raised.alpha(255), 9. * k);
        ui.gfx.dl.outline(r, p.outline, 9. * k, k);
        self.menu_scroll.layout(content, view.h);
        if self.menu_reveal {
            let pos = offset(choices.iter().position(|op| op == cursor).unwrap_or_default());
            self.menu_scroll.reveal(pos, pos + step);
            self.menu_reveal = false;
        }
        self.menu_scroll.advance(ui);
        let scrolled = self.menu_scroll.offset();
        sf.clip(Some(view));
        let first = ui.gfx.dl.instances.len();
        for (i, op) in choices.iter().enumerate() {
            let row = Rect::new(view.x, view.y + offset(i) - scrolled, view.w, step);
            if row.bottom() <= view.y || row.y >= view.bottom() + gap {
                continue;
            }
            if i == 3 || i + 1 == choices.len() {
                ui.gfx.dl.rect(Rect::new(row.x + 6. * k, row.y - 5. * k, row.w - 12. * k, k), p.border);
            }
            let (label, on, count) = match op {
                Op::Type(kind) => (
                    match kind {
                        None => ui.say("All types", "Все типы"),
                        Some(WorkerKind::Agent) => ui.say("Agents", "Агенты"),
                        Some(WorkerKind::Task) => l.t(L::Background),
                    },
                    *kind == self.kind,
                    None,
                ),
                Op::Status(Some(state)) => (state.label(l), self.states.contains(state), Some(self.counts[*state as usize])),
                Op::Status(None) => (ui.say("All statuses", "Все статусы"), self.states.is_empty(), Some(self.total)),
                Op::Reset => (ui.say("Reset filters", "Сбросить фильтры"), false, None),
                _ => continue,
            };
            let mid = row.y + row.h / 2.;
            if cursor == op || ui.hovered(row) {
                ui.gfx.dl.round_rect(row, p.hover, 5. * k);
            }
            if on {
                ui.gfx.dl.polyline(&[(row.x + 8. * k, mid), (row.x + 12. * k, mid + 4. * k), (row.x + 19. * k, mid - 4. * k)], 1.5 * k, p.accent);
            }
            let mut start = row.x + 26. * k;
            if let Op::Status(Some(state)) = op {
                ui.gfx.dl.circle(Rect::new(start, mid - 3. * k, 6. * k, 6. * k), state.color(ui));
                start += 14. * k;
            }
            let area = Rect::new(start, row.y, (row.right() - start - if count.is_some() { 42. } else { 6. } * k).max(0.), step);
            ui.label(area, label, Style::Control, if *op == Op::Reset { p.accent } else { p.text });
            if let Some(n) = count {
                let text = n.to_string();
                let w = ui.measure(&text, Style::Caption) + k;
                ui.label(Rect::new(row.right() - w - 10. * k, row.y, w, row.h), &text, Style::Caption, p.secondary);
            }
            if let Some(n) = sf.put(row, A::WorkerControl(op.clone()), Role::MenuItem, label) {
                n.selected = Some(cursor == op);
                n.mark = match op {
                    Op::Type(_) | Op::Status(None) => Some(Mark::Choice(on)),
                    Op::Status(Some(_)) => Some(Mark::Toggle(on)),
                    _ => None,
                };
                n.value = count.map(|n| n.to_string());
            }
        }
        ui.gfx.dl.confine(first, view);
        sf.clip(None);
        if content > view.h {
            ui.gfx.dl.round_rect(Rect::new(r.right() - 4. * k, view.y + scrolled * view.h / content, 3. * k, view.h * view.h / content), p.track, 1.5 * k);
        }
    }
}
