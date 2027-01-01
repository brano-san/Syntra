use super::*;

impl App {
    pub(super) fn trend_entries(&self) -> Vec<Item> {
        let d = &self.stats;
        let ru = self.lang().0;
        let say = |en, other| if ru { other } else { en };
        let mut rows = Vec::new();
        for (m, label, value) in [
            (Menu::Metric, say("Metric", "Показатель"), metric(d.metric, ru)),
            (Menu::Group, say("Group by", "Группировка"), dimension(d.query.group, ru)),
            (Menu::Interval, say("Interval", "Интервал"), interval(d.query.interval, ru)),
            (Menu::Chart, say("Chart type", "Вид графика"), chart_name(d.chart_type, ru)),
        ] {
            rows.push(Item::new(label, Action::Stats(Op::TrendList(m.clone()))).value(value));
            if d.trend_list.as_ref() == Some(&m) {
                rows.extend(self.stats_entries(m.clone(), ""));
                if m == Menu::Chart && !d.metric.additive() {
                    rows.push(Item::new(say("Stacking needs an additive metric", "Для накопления нужны суммируемые данные"), Action::Disabled));
                }
            }
        }
        if d.chart_type < 3 {
            rows.extend(self.stats_entries(Menu::Lines, ""));
        } else {
            rows.push(Item::new(say("Smoothing", "Сглаживание"), Action::Disabled).value(say("Unavailable for bars", "Только для линий")));
        }
        rows.push(Item::new(say("Reset", "Сбросить"), Action::Stats(Op::ResetTrends)));
        rows
    }

    pub(in crate::app) fn trend_action(&mut self, a: &Action, cx: &mut dyn WindowCx) -> bool {
        let Action::Stats(op) = a else {
            return false;
        };
        let Some(p) = self.popup.as_ref().filter(|p| p.kind == Panel::Stats(Menu::Trends)) else {
            return false;
        };
        if !p.entries.iter().any(|e| e.action == *a) {
            return false;
        }
        let target = match op {
            Op::Metric(_) => Op::TrendList(Menu::Metric),
            Op::Group(_) => Op::TrendList(Menu::Group),
            Op::Interval(_) => Op::TrendList(Menu::Interval),
            Op::Chart(_) => Op::TrendList(Menu::Chart),
            _ => op.clone(),
        };
        self.stats_action(op.clone(), p.anchor, cx);
        let entries = self.trend_entries();
        if let Some(p) = self.popup.as_mut() {
            p.selected = entries.iter().position(|item| item.action == Action::Stats(target.clone())).unwrap_or_default();
            p.reveal = true;
            p.entries = entries;
        }
        true
    }

    pub(in crate::app) fn draw_trend_menu<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup) {
        let (p, k) = (ui.palette, ui.scale);
        let line = 34. * k;
        let gap = 6. * k;
        let width = (320. * k).min((self.size.w - 2. * gap).max(k));
        let row = |index: usize| index - usize::from(pop.entries[..index].iter().any(|e| matches!(e.action, Action::Stats(Op::Straight(false)))));
        let total = row(pop.entries.len()) as f32 * line;
        let above = pop.anchor.y - gap * 2.;
        let below = self.size.h - pop.anchor.bottom() - gap * 2.;
        let h = (total + gap * 2.).min(above.max(below).max(line));
        let x = (pop.anchor.right() - width).clamp(gap, (self.size.w - width - gap).max(gap));
        self.surface.disclosures.place(ui, below < h);
        let y = if below >= h { pop.anchor.bottom() + gap } else { pop.anchor.y - h - gap };
        let r = Rect::new(x, y, width, h);
        let view = r.inset(gap, gap);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Menu, ui.say("Trend settings", "Настройки динамики"), r, Region::Menu, pop.field);
        sf.put(self.size, Action::Dismiss, Role::Pane, ui.say("Close", "Закрыть"));
        sf.put(r, Action::Disabled, Role::Pane, "");
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 10. * k);
        ui.gfx.dl.outline(r, p.border, 10. * k, k);
        sf.clip(Some(view));
        ui.gfx.dl.set_clip(Some(view));
        pop.scroll.layout(total, view.h);
        if pop.reveal {
            let at = row(pop.selected) as f32 * line;
            pop.scroll.reveal(at, at + line);
            pop.reveal = false;
        }
        pop.scroll.advance(ui);
        let scrolled = pop.scroll.offset();
        for (i, item) in pop.entries.iter().enumerate() {
            let mut bounds = Rect::new(view.x, view.y + row(i) as f32 * line - scrolled, view.w, line);
            if bounds.bottom() <= view.y || bounds.y >= view.bottom() {
                continue;
            }
            if let Action::Stats(Op::Straight(straight)) = item.action {
                let left = bounds.w * 0.39;
                if !straight {
                    ui.label(bounds.inset(8. * k, 0.), ui.say("Smoothing", "Сглаживание"), Style::Control, p.secondary);
                    ui.gfx.dl.round_rect(Rect::new(bounds.x + left, bounds.y + 2. * k, bounds.w - left, 30. * k), p.background, 6. * k);
                }
                let w = (bounds.w - left) * 0.5;
                bounds = Rect::new(bounds.x + left + if straight { w } else { 0. }, bounds.y, w, line).inset(2. * k, 4. * k);
            }
            let enabled = item.action != Action::Disabled;
            let selected = item.checked == Some(true);
            let active = self.tabbed && pop.selected == i;
            if selected || enabled && ui.hovered(bounds) {
                ui.gfx.dl.round_rect(bounds, if selected { p.selected } else { p.hover }, 5. * k);
            }
            if active {
                ui.gfx.dl.outline(bounds, p.focus, 5. * k, k);
            }
            let color = if enabled { p.text } else { p.secondary };
            if let Some(value) = &item.value {
                let slot = bounds.w * 0.39;
                ui.label(Rect::new(bounds.x + 8. * k, bounds.y, slot - 8. * k, line), &item.name, Style::Control, p.secondary);
                ui.label(Rect::new(bounds.x + slot, bounds.y, bounds.w - slot - 19. * k, line), value, Style::Control, color);
                if let Action::Stats(Op::TrendList(ref m)) = item.action {
                    paint::center(ui, Rect::new(bounds.right() - 22. * k, bounds.y, 22. * k, line), if self.stats.trend_list.as_ref() == Some(m) { "−" } else { "+" }, Style::Control, p.secondary);
                }
            } else if matches!(item.action, Action::Stats(Op::Straight(_) | Op::ResetTrends)) {
                paint::center(ui, bounds, &item.name, Style::Control, color);
            } else {
                ui.label(bounds.inset(17. * k, 0.), &item.name, if enabled { Style::Control } else { Style::Caption }, color);
            }
            if let Some(n) = sf.put(bounds, item.action.clone(), Role::MenuItem, &item.name) {
                n.selected = item.checked;
                n.value = item.value.clone();
                if let Action::Stats(Op::TrendList(ref m)) = item.action {
                    n.expanded = Some(self.stats.trend_list.as_ref() == Some(m));
                }
            }
        }
        if total > view.h {
            ui.gfx.dl.round_rect(Rect::new(r.right() - 4. * k, view.y + scrolled * view.h / total, 3. * k, view.h * view.h / total), p.track, 1.5 * k);
        }
        sf.clip(None);
        ui.gfx.dl.set_clip(None);
    }
}
