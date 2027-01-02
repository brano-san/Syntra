use super::*;
use crate::transcript::icons::Glyph;
use preferences::{Select, work_label};

impl App {
    pub(super) fn work_options(&self) -> Vec<Item> {
        let lang = self.lang();
        let mut items = vec![
            Item::new(if lang.0 { "Агенты и задачи" } else { "Agents and tasks" }, A::Open(Panel::AllWorkers { finished: false, page: 0 })),
            Item::new(if lang.0 { "Показывать чатов" } else { "Visible chats" }, A::Open(Panel::WorkLimit)).value(work_label(self.settings.working_limit, lang)),
        ];
        if self.navigation.working.len() > self.navigation.counts.values().sum::<usize>() {
            items.push(Item::new(if lang.0 { "Убрать завершённые" } else { "Clear finished" }, A::ClearFinished));
        }
        items
    }

    pub(super) fn work_limits(&self) -> Vec<Item> {
        WorkingLimit::OPTIONS
            .into_iter()
            .enumerate()
            .map(|(i, value)| {
                let mut item = Item::new(work_label(value, self.lang()), A::Setting(Setting::Pick(Select::WorkLimit, i)));
                item.checked = Some(self.settings.working_limit == value);
                item
            })
            .collect()
    }

    pub(in crate::app) fn work_options_action(&mut self, action: &A) -> bool {
        if !self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::WorkOptions | Panel::WorkLimit)) {
            return false;
        }
        match action {
            A::Open(Panel::WorkLimit | Panel::WorkOptions) => {
                let Some(mut pop) = self.popup.take() else { return false };
                let submenu = matches!(action, A::Open(Panel::WorkLimit));
                pop.kind = if submenu { Panel::WorkLimit } else { Panel::WorkOptions };
                pop.entries = self.entries(&pop);
                pop.selected = pop.entries.iter().position(|i| i.checked == Some(true)).unwrap_or(1);
                pop.reveal = true;
                pop.scroll.jump(0.);
                self.popup = Some(pop);
                true
            }
            A::Setting(Setting::Pick(Select::WorkLimit, _)) => {
                self.popup = None;
                false
            }
            _ => false,
        }
    }

    pub(in crate::app) fn work_options_key(&mut self, key: Key, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        let Some(pop) = self.popup.as_ref() else { return false };
        match (&pop.kind, key) {
            (Panel::WorkLimit, Key::Left | Key::Escape) => self.work_options_action(&A::Open(Panel::WorkOptions)),
            (Panel::WorkOptions, Key::Right) => {
                if !repeat {
                    if let Some(action) = pop.entries.get(pop.selected).map(|item| item.action.clone()) {
                        self.run(action, Rect::default(), cx);
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn draw_work_options<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup) {
        let k = ui.scale;
        let p = ui.palette;
        let gap = 5. * k;
        let item_h = (32. * k).max(ui.line_height(Style::Control) + 8. * k);
        let width = (248. * k * ui.text_scale.max(1.)).min((self.size.w - 2. * gap).max(k));
        let items = self.work_options();
        let height = items.len() as f32 * item_h + 16. * k;
        let above = pop.anchor.y - gap - height;
        let y = if above >= gap { above } else { pop.anchor.bottom() + gap };
        let menu = Rect::new((pop.anchor.right() - width).clamp(gap, (self.size.w - gap - width).max(gap)), y.clamp(gap, (self.size.h - gap - height).max(gap)), width, height);
        let nested = pop.kind == Panel::WorkLimit;

        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Menu, ui.say("Working section options", "Настроить раздел «В работе»"), menu, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, ui.say("Close", "Закрыть"));
        let surface = |ui: &mut Ui<'_, B>, rect| {
            ui.gfx.dl.shadow(rect, p.shadow, 8. * k, 10. * k);
            ui.gfx.dl.round_rect(rect, p.raised, 8. * k);
            ui.gfx.dl.outline(rect, p.outline, 8. * k, k);
        };
        surface(ui, menu);
        sf.put(menu, A::Disabled, Role::Pane, "");
        ui.gfx.dl.rect(Rect::new(menu.x + 10. * k, (menu.y + item_h + 8. * k).floor(), menu.w - 20. * k, k), p.outline);
        for (i, item) in items.iter().enumerate() {
            let row = Rect::new(menu.x + gap, menu.y + gap + i as f32 * item_h + if i == 0 { 0. } else { 6. * k }, width - 2. * gap, item_h);
            let selected = if nested { i == 1 } else { pop.selected == i };
            if selected || ui.hovered(row) {
                ui.gfx.dl.round_rect(row, if ui.hovered(row) { p.pressed } else { p.hover }, 5. * k);
            }
            let cy = row.y + row.h / 2.;
            let icon = Rect::new(row.x + 9. * k, cy - 8. * k, 16. * k, 16. * k);
            if i == 0 {
                Glyph::Agent(1).draw(ui, icon, p.secondary, false);
            } else if i == 2 {
                ui.gfx.dl.check(icon, p.secondary);
            } else {
                for dy in [-4.5, 0., 4.5] {
                    let top = cy + dy * k;
                    ui.gfx.dl.circle(Rect::new(icon.x + k, top - k, 2. * k, 2. * k), p.secondary);
                    ui.gfx.dl.round_rect(Rect::new(icon.x + 5. * k, top - 0.7 * k, 10. * k, 1.4 * k), p.secondary, k);
                }
            }
            let x = icon.right() + 8. * k;
            let mut right = row.right() - 26. * k;
            if let Some(value) = &item.value {
                let w = ui.measure(value, Style::Control);
                ui.label(Rect::new(right - w, row.y, w, row.h), value, Style::Control, p.secondary);
                right -= w + 8. * k;
            }
            ui.label(Rect::new(x, row.y, (right - x).max(0.), row.h), &item.name, Style::Control, p.text);
            if i < 2 {
                ui.gfx.dl.chevron((row.right() - 13. * k, cy), 7. * k, 0., 1.3 * k, p.secondary);
            }
            if let Some(node) = sf.put(row, item.action.clone(), Role::MenuItem, &item.name) {
                node.value.clone_from(&item.value);
                node.selected = Some(selected);
                if i == 1 {
                    node.expanded = Some(nested);
                }
            }
        }
        if !nested {
            return;
        }
        let w = (98. * k).min((self.size.w - gap * 2.).max(k));
        let rows_h = item_h * pop.entries.len() as f32;
        let h = (rows_h + 2. * gap).min((self.size.h - 2. * gap).max(item_h));
        let x = if menu.right() + w + gap * 2. <= self.size.w { menu.right() + gap } else { menu.x - w - gap };
        let child = Rect::new(x.clamp(gap, (self.size.w - w - gap).max(gap)), (menu.bottom() - h).clamp(gap, (self.size.h - h - gap).max(gap)), w, h);
        surface(ui, child);
        sf.hits.set_layer(4);
        sf.put(child, A::Disabled, Role::Pane, "");
        let view = child.inset(gap, gap);
        pop.scroll.layout(rows_h, view.h);
        if let Some(row) = pop.row_to_show() {
            let top = row as f32 * item_h;
            pop.scroll.reveal(top, top + item_h);
        }
        pop.scroll.advance(ui);
        let scrolled = pop.scroll.offset();
        let limit = (rows_h - view.h).max(0.);
        let first = ui.gfx.dl.instances.len();
        sf.clip(Some(view));
        let mut drawn = 0..0;
        for (i, item) in pop.entries.iter().enumerate() {
            let row = Rect::new(view.x, view.y + item_h * i as f32 - scrolled, view.w, item_h);
            if row.bottom() <= view.y || row.y >= view.bottom() {
                continue;
            }
            Popup::note_drawn(&mut drawn, i);
            if pop.selected == i || ui.hovered(row) {
                ui.gfx.dl.round_rect(row, if ui.hovered(row) { p.pressed } else { p.hover }, 5. * k);
            }
            ui.label(row.inset(10. * k, 0.), &item.name, Style::Control, p.text);
            if item.checked == Some(true) {
                ui.gfx.dl.check(Rect::new(row.right() - 23. * k, row.y + item_h * 0.5 - 7. * k, 14. * k, 14. * k), p.accent);
            }
            if let Some(node) = sf.put(row, item.action.clone(), Role::MenuItem, &item.name) {
                node.selected = Some(pop.selected == i);
                node.mark = item.checked.map(Mark::Choice);
            }
        }
        pop.drawn = drawn;
        ui.gfx.dl.confine(first, view);
        sf.clip(None);
        if limit > 0. {
            let thumb = Rect::new(child.right() - 4. * k, view.y + scrolled * view.h / rows_h, 3. * k, view.h * view.h / rows_h);
            ui.gfx.dl.round_rect(thumb, p.track, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb, view.h, limit, Some(pop.field));
        }
    }
}
