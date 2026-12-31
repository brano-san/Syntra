use super::*;
use syntra_gfx::a11y::TextSelection;

impl App {
    pub(super) fn stats_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, op: Op, label: &str) {
        let action = Action::Stats(op);
        let p = ui.palette;
        let k = ui.scale;
        let hover = ui.hovered(r);
        ui.gfx.dl.round_rect(r, if hover { p.selected } else { p.input }, 6. * k);
        if self.focused.as_ref() == Some(&action) {
            ui.gfx.dl.outline(r, p.focus, 6. * k, k);
        }
        let style = Style::Control;
        let offset = ((r.w - ui.measure(label, style)) * 0.5).max(5. * k);
        ui.label(r.inset(offset, 0.), label, style, p.text);
        self.surface.put(r, action, Role::Button, label);
    }
    pub(super) fn stats_heading<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: Rect, text: &str) {
        ui.label(r, text, Style::Strong, ui.palette.text);
    }
    fn stats_menu<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, report: Option<&Report>) {
        let Some((m, anchor)) = self.stats.menu.clone() else { return };
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let mut rows = Vec::<(String, Op)>::new();
        let mut field = None;
        let (title, editable) = (menu_title(&m, ru), m != Menu::Clear);
        match m {
            Menu::Dates => {
                for range in [Period::Today, Period::Yesterday, Period::Hours, Period::Week, Period::Month, Period::Seven, Period::Thirty, Period::Ninety, Period::Year, Period::All] {
                    rows.push((period(&range, ru).into(), Op::Date(range)))
                }
                rows.push((ui.say("Custom dates…", "Свой период…").into(), Op::Menu(Menu::Custom)));
            }
            Menu::Custom => {
                field = Some("YYYY-MM-DD   YYYY-MM-DD");
                rows.push((ui.say("Apply dates", "Применить даты").into(), Op::Apply));
            }
            Menu::Search => {
                field = Some(ui.say("Model, project, conversation…", "Модель, проект, чат…"));
                rows.push((ui.say("Find", "Найти").into(), Op::Apply));
            }
            Menu::Filters | Menu::Group => {
                for d in Dim::ALL {
                    if d == Dim::Account && !report.and_then(|r| r.choices.get(&d)).is_some_and(|s| s.iter().any(|k| !k.is_empty())) {
                        continue;
                    }
                    if m == Menu::Group && matches!(d, Dim::Conversation | Dim::Status) {
                        continue;
                    }
                    let count = self.stats.query.filters.get(&d).map_or(0, BTreeSet::len);
                    rows.push((if count > 0 { format!("{} · {count}", dimension(d, ru)) } else { dimension(d, ru).into() }, if m == Menu::Filters { Op::Menu(Menu::Values(d)) } else { Op::Group(d) }));
                }
                rows.push((ui.say("Reset filters", "Сбросить фильтры").into(), Op::Reset));
            }
            Menu::Values(d) => {
                field = Some(ui.say("Search…", "Поиск…"));
                if self.stats.menu_ops.is_empty() {
                    let projects = if d == Dim::Project { self.projects.iter().map(|p| (p.id.0.to_string(), p.name.to_string())).collect::<std::collections::HashMap<_, _>>() } else { Default::default() };
                    let search = self.stats.input.to_lowercase();
                    for key in report.and_then(|r| r.choices.get(&d)).into_iter().flatten() {
                        let name = projects.get(key).cloned().unwrap_or_else(|| self.stats_name(d, key));
                        if !search.is_empty() && !name.to_lowercase().contains(&search) {
                            continue;
                        }
                        rows.push((name, Op::Filter(d, key.clone())));
                    }
                    rows.push((ui.say("Done", "Готово").into(), Op::Dismiss));
                }
            }
            Menu::Metric => {
                for m in Metric::ALL {
                    rows.push((metric(m, ru).into(), Op::Metric(m)))
                }
            }
            Menu::Interval => {
                for i in [Interval::Auto, Interval::Hour, Interval::Day, Interval::Week, Interval::Month] {
                    rows.push((interval(i, ru).into(), Op::Interval(i)))
                }
            }
            Menu::Chart => {
                for i in 0..5 {
                    if self.stats.metric.additive() || !matches!(i, 2 | 4) {
                        rows.push((chart_name(i, ru).into(), Op::Chart(i)))
                    }
                }
            }
            Menu::Columns => {
                for (i, title) in tables::columns(ru).iter().enumerate() {
                    rows.push(((*title).into(), Op::Column(i)));
                }
            }
            Menu::Export => {
                for (d, name) in [(Dataset::Summary, ui.say("Overview", "Общая сводка")), (Dataset::Models, ui.say("Models", "Модели")), (Dataset::Projects, ui.say("Projects", "Проекты")), (Dataset::Turns, ui.say("Turn history", "История ходов"))]
                {
                    for csv in [true, false] {
                        rows.push((format!("{}  ·  {}", name, if csv { "CSV" } else { "JSON" }), Op::Save(d, csv)));
                    }
                }
                rows.push((ui.say("Clear statistics…", "Очистить статистику…").into(), Op::Menu(Menu::Clear)));
            }
            Menu::Clear => {
                field = Some(ui.say("Chat history will be kept", "История чатов сохранится"));
                rows.push((ui.say("Clear all statistics", "Удалить всю статистику").into(), Op::Clear));
                rows.push((ui.say("Cancel", "Отмена").into(), Op::Dismiss));
            }
        }
        if !rows.is_empty() {
            self.stats.menu_ops = rows;
        }
        let rows = &self.stats.menu_ops;
        let area = self.stats.area;
        let width = (264. * k).min(area.w);
        let line = 30. * k;
        let field_h = if field.is_some() { 38. * k } else { 0. };
        let cap = (((area.h - field_h - 24. * k) / line) as usize).clamp(1, 14).min(rows.len());
        let height = cap as f32 * line + field_h + 12. * k;
        let x = anchor.x.min(area.right() - width - 6. * k).max(area.x);
        let y = (anchor.bottom() + 5. * k).min(area.bottom() - height - 6. * k).max(area.y);
        let panel = Rect::new(x, y, width, height);
        self.surface.group(Role::Menu, title, panel, Region::Menu, 65532);
        self.surface.put(area, Action::Stats(Op::Dismiss), Role::Pane, ui.say("Close", "Закрыть"));
        ui.gfx.dl.shadow(panel, p.shadow, k * 9., k * 14.);
        ui.gfx.dl.round_rect(panel, p.raised, k * 9.);
        ui.gfx.dl.outline(panel, p.border, k * 9., k);
        if let Some(hint) = field {
            let cell = Rect::new(x + 6. * k, y + 6. * k, width - 12. * k, 31. * k);
            ui.gfx.dl.round_rect(cell, if self.stats.selected { p.selected } else { p.input }, k * 5.);
            ui.label(cell.inset(7. * k, 0.), if self.stats.input.is_empty() { hint } else { &self.stats.input }, Style::Control, if self.stats.input.is_empty() { p.secondary } else { p.text });
            if !editable {
                self.surface.put(cell, Action::Disabled, Role::Text, hint);
            } else if let Some(node) = self.surface.put(cell, Action::Stats(Op::Field), Role::Edit, title) {
                let end = self.stats.input.len();
                node.value = Some(self.stats.input.clone());
                node.text_selection = Some(TextSelection { anchor_byte: if self.stats.selected { 0 } else { end }, caret_byte: end });
                node.help = Some(hint.into());
                let id = node.id;
                if self.focused.is_none() && self.popup.is_none() {
                    self.surface.tree.focus = Some(id);
                }
            }
        }
        let n = rows.len();
        self.stats.cap = cap;

        self.stats.offset = self.stats.offset.min(n.saturating_sub(cap));
        for (i, (name, op)) in rows.iter().skip(self.stats.offset).take(cap).cloned().enumerate() {
            let row = Rect::new(x + 6. * k, y + 6. * k + field_h + i as f32 * line, width - 12. * k, line);
            let mark = match &op {
                Op::Filter(d, key) => Some(self.stats.query.filters.get(d).is_some_and(|values| values.contains(key))),
                Op::Column(i) => Some(!self.stats.columns.contains(i)),
                _ => None,
            };
            let a = Action::Stats(op);
            if ui.hovered(row) || self.focused.as_ref() == Some(&a) {
                ui.gfx.dl.round_rect(row, p.hover, 5. * k)
            }
            let label = match mark {
                Some(true) => format!("✓  {name}"),
                Some(false) => format!("    {name}"),
                None => name.clone(),
            };
            ui.label(row.inset(8. * k, 0.), &label, Style::Control, if a == Action::Stats(Op::Clear) { p.red } else { p.text });
            if let Some(node) = self.surface.put(row, a, if mark.is_some() { Role::ToggleButton } else { Role::Button }, &name) {
                node.selected = mark;
            }
        }
        if n > cap {
            let unit = cap as f32 * line / n as f32;
            ui.gfx.dl.round_rect(Rect::new(panel.right() - 4. * k, y + 6. * k + field_h + unit * self.stats.offset as f32, 2. * k, (unit * cap as f32).max(3. * k)), p.track, k);
        }
    }
    pub(in crate::app) fn draw_stats<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) {
        self.stats.area = area;
        if let Some(t) = self.stats.refresh {
            if ui.now >= t && !self.stats.loading {
                self.stats_request(Task::Load)
            } else {
                ui.wake_in(t.saturating_duration_since(ui.now).max(Duration::from_millis(50)))
            }
        }
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let title = self.lang().t(L::Statistics);
        let pointer = ui.pointer;
        if self.stats.menu.is_some() || self.popup.is_some() {
            ui.pointer = None
        }
        self.surface.group(Role::Pane, title, area, Region::Document, 65531);
        ui.gfx.dl.rect(area, p.background);
        self.surface.put(area, Action::Disabled, Role::Pane, title);
        let report = self.stats.report.clone();
        let wide = area.w >= 810. * k;
        let pad = if wide { 26. } else { 14. } * k;
        let x = area.x + pad;
        let width = (area.w - 2. * pad).max(1.);
        let right = x + width;
        let mut y = area.y + 14. * k;
        self.stats.tooltip = None;
        ui.label(Rect::new(x, y, (width - 156. * k).max(0.), 32. * k), title, Style::Heading(1), p.text);
        self.stats_button(ui, Rect::new(right - 32. * k, y, 32. * k, 30. * k), Op::Close, "×");
        self.stats_button(ui, Rect::new(right - 72. * k, y, 32. * k, 30. * k), Op::Reload, "↻");
        self.stats_button(ui, Rect::new(right - 168. * k, y, 88. * k, 30. * k), Op::Menu(Menu::Export), ui.say("Export ⌄", "Экспорт ⌄"));
        if let Some(r) = &report {
            let dates = if r.from == r.to { format!("{}  ·  {}", r.from, r.zone) } else { format!("{}  —  {}  ·  {}", r.from, r.to, r.zone) };
            if wide {
                ui.label(Rect::new(x + 168. * k, y, width - 355. * k, 32. * k), &dates, Style::Caption, p.secondary);
            }
        }
        y += 42. * k;
        let d = &self.stats.query;
        let mut controls = vec![
            ("‹".into(), Op::Shift(-1)),
            (format!("{}  ⌄", period(&d.range, ru)), Op::Menu(Menu::Dates)),
            ("›".into(), Op::Shift(1)),
            (format!("{}  ⌄", ui.say("Filters", "Фильтры")), Op::Menu(Menu::Filters)),
            (if d.search.is_empty() { ui.say("Search…", "Поиск…").into() } else { d.search.clone() }, Op::Menu(Menu::Search)),
        ];
        if !d.filters.is_empty() || !d.search.is_empty() {
            for (dim, keys) in &d.filters {
                controls.push((format!("{} · {}", dimension(*dim, ru), keys.len()), Op::Menu(Menu::Values(*dim))));
            }
            controls.push((ui.say("Reset", "Сбросить").into(), Op::Reset));
        }
        let mut left = x;
        for (label, op) in controls {
            let w = (ui.measure(&label, Style::Control) + 20. * k).clamp(30. * k, 213. * k).min(width);
            if left + w > right + 1. {
                left = x;
                y += 35. * k;
            }
            self.stats_button(ui, Rect::new(left, y, w, 28. * k), op, &label);
            left += w + 6. * k;
        }
        y += 39. * k;
        let notice = if self.stats.error {
            ui.say("Check dates or file name, then retry", "Проверьте даты или имя файла и повторите попытку")
        } else if self.stats.loading {
            ui.say("Updating…", "Обновление…")
        } else if self.stats.exported {
            ui.say("Export saved", "Экспорт сохранён")
        } else if report.as_ref().is_some_and(|r| r.indexing) {
            ui.say("Indexing saved turns…", "Индексация сохранённых ходов…")
        } else {
            ""
        };
        if !notice.is_empty() {
            ui.label(Rect::new(x, y, width, 20. * k), notice, Style::Caption, p.secondary);
            y += 24. * k;
        }
        let content = Rect::new(x, y, width, (area.bottom() - y).max(0.));
        self.surface.clip(Some(content));
        ui.gfx.dl.set_clip(Some(content));
        if let Some(r) = &report {
            if r.total.turns == 0 {
                ui.label(Rect::new(x, y + 40. * k, width, 32. * k), ui.say("No statistics for this period", "За этот период данных нет"), Style::Heading(2), p.text);
                ui.label(Rect::new(x, y + 78. * k, width, 24. * k), ui.say("Change filters or complete a turn to see usage.", "Измените фильтры или завершите первый ход."), Style::Control, p.secondary);
                self.stats.max = 0.;
                self.stats.scroll = 0.;
            } else {
                let mut pos = y - self.stats.scroll;
                let msg = if r.incomplete {
                    ui.say("Large selection · some groups are limited", "Большая выборка · часть групп ограничена").to_owned()
                } else {
                    format!(
                        "{}  ·  {} {} / {}   ·   {} {}",
                        if wide { format!("{} {}", ui.say("Since", "Данные с"), r.first) } else { format!("{} — {}", r.from, r.to) },
                        ui.say("Token coverage", "С токенами"),
                        r.total.measured,
                        r.total.turns,
                        ui.say("Active wall time", "Без перекрытий"),
                        crate::duration::elapsed(r.wall_ms, ru)
                    )
                };
                ui.label(Rect::new(x, pos, width, 21. * k), &msg, Style::Caption, p.secondary);
                pos += 30. * k;
                let cols = if width > 670. * k { 4 } else { 2 };
                let col = width / cols as f32;
                for (i, m) in [Metric::Tokens, Metric::Input, Metric::Output, Metric::Hit, Metric::Completed, Metric::Time, Metric::Commands, Metric::Files].into_iter().enumerate() {
                    let cell = Rect::new(x + (i % cols) as f32 * col, pos + (i / cols) as f32 * 65. * k, col, 60. * k);
                    let value = r.total.value(m);
                    if i % cols > 0 {
                        ui.gfx.dl.rect(Rect::new(cell.x - 10. * k, cell.y + 6. * k, k, 40. * k), p.border);
                    }
                    ui.label(Rect::new(cell.x, cell.y, cell.w - 14. * k, 20. * k), metric(m, ru), Style::Caption, p.secondary);
                    let used = ui.label(Rect::new(cell.x, cell.y + 20. * k, cell.w - 15. * k, 29. * k), &display(m, value, ru, false), Style::Heading(1), p.text);
                    if let Some((a, b)) = value.zip(r.previous.value(m)).filter(|(_, b)| *b > 0.) {
                        let delta = (a / b - 1.) * 100.;
                        let text = format!("{delta:+.0}%");
                        if delta.abs() >= 0.5 && used + ui.measure(&text, Style::Caption) + 23. * k < col {
                            ui.label(Rect::new(cell.x + used + 8. * k, cell.y + 22. * k, col - used - 22. * k, 26. * k), &text, Style::Caption, p.secondary);
                        }
                    }
                    if ui.hovered(cell) {
                        self.stats.tooltip = Some(format!("{}  {}\n{}  {}", metric(m, ru), display(m, value, ru, true), ui.say("Previous period", "За прошлый период"), display(m, r.previous.value(m), ru, true)));
                    }
                }
                pos += 65. * k * (8 / cols) as f32;
                pos = self.stats_chart(ui, r, x, pos, width);
                pos = self.stats_tables(ui, r, content, pos);
                self.stats.max = (pos + 20. * k + self.stats.scroll - area.bottom()).max(0.);
                if self.stats.scroll > self.stats.max {
                    self.stats.scroll = self.stats.max;
                    ui.animate();
                }
                if self.stats.max > 0. {
                    ui.gfx.dl.set_clip(Some(area));
                    let h = content.h * content.h / (content.h + self.stats.max);
                    ui.gfx.dl.round_rect(Rect::new(content.right() + 5. * k, y + self.stats.scroll / self.stats.max * (content.h - h), 3. * k, h), p.track, 2. * k);
                }
            }
        }
        ui.gfx.dl.set_clip(None);
        self.surface.clip(None);
        if self.stats.menu.is_none() && self.popup.is_none() {
            if let (Some((px, py)), Some(msg)) = (pointer, &self.stats.tooltip) {
                if content.contains(px, py) {
                    self.draw_tip(ui, msg, px, py);
                }
            }
        }
        ui.pointer = pointer;
        self.stats_menu(ui, report.as_deref());
        self.surface.clip(None);
    }
}
