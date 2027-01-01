use super::*;

impl App {
    pub(super) fn stats_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, op: Op, label: &str) {
        if let Op::Menu(ref m) = op {
            if !matches!(m, Menu::Search | Menu::Page) {
                let open = self.popup.as_ref().is_some_and(|p| matches!(&p.kind,Panel::Stats(active) if active==m));
                return self.dropdown_button(ui, Rect { h: 30. * ui.scale, ..r }, Action::Stats(op), label, open);
            }
        }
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
        Self::stats_type(ui, r, text, false);
    }

    pub(super) fn stats_type<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, text: &str, number: bool) -> f32 {
        use syntra_gfx::text::{FontFamily, FontStyle};
        let family = if number { FontFamily::Mono } else { FontFamily::Ui };
        let size = if number { 20. } else { 16. };
        let style = FontStyle::new(family, size * ui.scale * ui.text_scale * (Style::Control.size() / 13.), !number);
        let fm = ui.gfx.metrics(style);
        let baseline = (r.y + (r.h + fm.ascent - fm.descent) * 0.5).round();
        ui.gfx.text(r.x, baseline, text, style, ui.palette.text, r.w.max(0.))
    }

    fn stats_section<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, y: f32, contents: impl FnOnce(&mut Self, &mut Ui<'_, B>, Rect, f32) -> f32) -> f32 {
        let k = ui.scale;
        let padding = 16. * k;
        let mark = ui.gfx.dl.instances.len();
        let bottom = contents(self, ui, area.inset(padding, 0.), y + padding) + padding;
        self.surface.clip(Some(area));
        ui.gfx.dl.set_clip(Some(area));
        if bottom > area.y && y < area.bottom() {
            let bounds = Rect::new(area.x, y, area.w, bottom - y);
            ui.gfx.dl.beneath(mark, |dl| {
                dl.round_rect(bounds, navigation::mix(ui.palette.background, ui.palette.raised, 0.42), 10. * k);
                dl.outline(bounds, ui.palette.border, 10. * k, k);
            });
        }
        bottom + 16. * k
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
        if self.popup.is_some() || self.stats.drag.is_some() {
            ui.pointer = None
        }
        self.surface.group(Role::Pane, title, area, Region::Document, 65531);
        ui.gfx.dl.rect(area, p.background);
        self.surface.put(area, Action::Disabled, Role::Pane, title);
        let report = self.stats.report.clone();
        let font_scale = ui.text_scale;
        ui.text_scale *= 13. / Style::Control.size();
        let wide = area.w >= 800. * k;
        let pad = ((area.w - 1200. * k) * 0.5).max(24. * k);
        let x = area.x + pad;
        let width = (area.w - 2. * pad).max(1.);
        let right = x + width;
        let mut y = area.y + 14. * k;
        self.stats.tooltip = None;
        self.stats.key_tip = None;
        self.stats.day_tip = None;
        self.stats.calendar.clip = Rect::default();
        self.stats.tracks = [Rect::default(); 3];
        self.stats.tables = [Rect::default(); 3];
        let export = ui.say("Export", "Экспорт");
        let export_w = ui.measure(export, Style::Control) + 44. * k;
        let commands = export_w + 72. * k;
        let title_rect = Rect::new(x, y, (width - commands - 4. * k).max(0.), 30. * k);
        if ui.measure(title, Style::Heading(1)) <= title_rect.w {
            ui.label(title_rect, title, Style::Heading(1), p.text);
        } else {
            self.stats_heading(ui, title_rect, title);
        }
        self.stats_button(ui, Rect::new(right - 30. * k, y, 30. * k, 30. * k), Op::Close, "×");
        self.stats_button(ui, Rect::new(right - 66. * k, y, 30. * k, 30. * k), Op::Reload, "↻");
        self.stats_button(ui, Rect::new(right - commands, y, export_w, 30. * k), Op::Menu(Menu::Export), export);
        if let Some(r) = &report {
            let dates = if r.from == r.to { format!("{}  ·  {}", r.from, r.zone) } else { format!("{}  —  {}  ·  {}", r.from, r.to, r.zone) };
            let title_width = ui.measure(title, Style::Heading(1)) + 24. * k;
            if width > title_width + commands + ui.measure(&dates, Style::Control) + 8. * k {
                ui.label(Rect::new(x + title_width, y, width - title_width - commands, 30. * k), &dates, Style::Control, p.secondary);
            } else {
                y += 34. * k;
                ui.label(Rect::new(x, y, width, 24. * k), &dates, Style::Control, p.secondary);
                y -= 10. * k;
            }
        }
        y += 42. * k;
        let d = &self.stats.query;
        let mut controls = vec![
            ("‹".into(), Op::Shift(-1)),
            (period(&d.range, ru).to_string(), Op::Menu(Menu::Dates)),
            ("›".into(), Op::Shift(1)),
            (ui.say("Filters", "Фильтры").to_string(), Op::Menu(Menu::Filters)),
            (if d.search.is_empty() { ui.say("Search…", "Поиск…").into() } else { d.search.clone() }, Op::Menu(Menu::Search)),
        ];
        if !d.filters.is_empty() || !d.search.is_empty() {
            let shown = if wide { 4 } else { 1 };
            for (dim, keys) in d.filters.iter().take(shown) {
                let first = keys.first().map_or_else(String::new, |s| self.stats_name(*dim, s));
                let suffix = if keys.len() > 1 { format!(" +{}", keys.len() - 1) } else { String::new() };
                controls.push((format!("{} · {first}{suffix}", dimension(*dim, ru)), Op::Menu(Menu::Values(*dim))));
            }
            if d.filters.len() > shown {
                controls.push((format!("+{}", d.filters.len() - shown), Op::Menu(Menu::Filters)));
            }
            controls.push((ui.say("Reset", "Сбросить").into(), Op::Reset));
        }
        let mut left = x;
        for (label, op) in controls {
            let extra = match op {
                Op::Menu(Menu::Search) => 20.,
                Op::Menu(_) => 44.,
                _ => 20.,
            };
            let min = if matches!(op, Op::Menu(Menu::Search)) { 130. } else { 30. };
            let w = (ui.measure(&label, Style::Control) + extra * k).clamp(min * k, 218. * k).min(width);
            if left + w > right + 1. {
                left = x;
                y += 35. * k;
            }
            self.stats_button(ui, Rect::new(left, y, w, 30. * k), op, &label);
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
        self.stats.track = Rect::new(area.right() - 15. * k, y, 15. * k, content.h);
        ui.pointer = ui.pointer.filter(|&(x, y)| content.contains(x, y));
        self.surface.clip(Some(content));
        ui.gfx.dl.set_clip(Some(content));
        if let Some(r) = &report {
            let mut pos = y - self.stats.scroll;
            if r.total.turns == 0 {
                ui.label(Rect::new(x, pos + 15. * k, width, 32. * k), ui.say("No statistics for this period", "За этот период данных нет"), Style::Heading(2), p.text);
                ui.label(Rect::new(x, pos + 52. * k, width, 24. * k), ui.say("Change filters or complete a turn to see usage.", "Измените фильтры или завершите первый ход."), Style::Control, p.secondary);
                pos += 100. * k;
                if !r.chart.is_empty() {
                    pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_chart(ui, r, inner.x, pos, inner.w));
                }
            } else {
                let mut notes = vec![
                    format!("{} {}", ui.say("Tracked since", "Данные с"), r.first),
                    format!("{} {} / {}", ui.say("Token coverage", "С токенами"), r.total.measured, r.total.turns),
                    format!("{} {}", ui.say("Active wall time", "Без перекрытий"), crate::duration::elapsed(r.wall_ms, ru)),
                ];
                if r.unreadable > 0 {
                    notes.push(format!("{} {}", ui.say("Unreadable turns skipped", "Пропущено нечитаемых ходов"), r.unreadable));
                }
                if r.incomplete {
                    notes.push(ui.say("Large selection · some groups are limited", "Большая выборка · часть групп ограничена").to_owned());
                }
                let mut left = x;
                for note in notes {
                    let nw = ui.measure(&note, Style::Control) + 24. * k;
                    if left > x && left + nw > right {
                        left = x;
                        pos += 22. * k;
                    }
                    ui.label(Rect::new(left, pos, nw.min(width), 21. * k), &note, Style::Control, p.secondary);
                    left += nw;
                }
                pos += 32. * k;
                pos = self.stats_section(ui, content, pos, |app, ui, inner, mut pos| {
                    let (x, width) = (inner.x, inner.w);
                    app.stats_heading(ui, Rect::new(x, pos, width, 30. * k), ui.say("Overview", "Обзор"));
                    pos += 36. * k;
                    let cols = if wide { 4 } else { 2 };
                    let col = width / cols as f32;
                    for (i, m) in [Metric::Tokens, Metric::Input, Metric::Output, Metric::Hit, Metric::Completed, Metric::Time, Metric::Commands, Metric::Files].into_iter().enumerate() {
                        let cell = Rect::new(x + (i % cols) as f32 * col, pos + (i / cols) as f32 * 65. * k, col, 60. * k);
                        let value = r.total.value(m);
                        let compact = col < 146. * k;
                        if i % cols > 0 && !compact {
                            ui.gfx.dl.rect(Rect::new(cell.x - 10. * k, cell.y + 6. * k, k, 40. * k), p.border);
                        }
                        let label = if compact && m == Metric::Files { ui.say("Files", "Файлы") } else { metric(m, ru) };
                        ui.label(Rect::new(cell.x, cell.y, cell.w - 3. * k, 20. * k), label, Style::Control, p.secondary);
                        let used = Self::stats_type(ui, Rect::new(cell.x, cell.y + 20. * k, cell.w - if compact { 2. } else { 15. } * k, 29. * k), &display(m, value, ru, false), true);
                        if let Some((a, b)) = value.zip(r.previous.value(m)).filter(|(_, b)| *b > 0.) {
                            let delta = (a / b - 1.) * 100.;
                            let text = format!("{delta:+.0}%");
                            if delta.abs() >= 0.5 && used + ui.measure(&text, Style::Caption) + 23. * k < col {
                                ui.label(Rect::new(cell.x + used + 8. * k, cell.y + 22. * k, col - used - 22. * k, 26. * k), &text, Style::Caption, p.secondary);
                            }
                        }
                        if ui.hovered(cell) {
                            app.stats.tooltip = Some(format!("{}  {}\n{}  {}", metric(m, ru), display(m, value, ru, true), ui.say("Previous period", "За прошлый период"), display(m, r.previous.value(m), ru, true)));
                        }
                    }
                    pos + 65. * k * (8 / cols) as f32 - 9. * k
                });
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| {
                    let y = app.stats_chart(ui, r, inner.x, pos, inner.w);
                    app.stats_distribution(ui, r, inner, y)
                });
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_table(ui, r, inner, pos, false));
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_tokens(ui, r, inner, pos));
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_activity(ui, r, inner, pos));
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_table(ui, r, inner, pos, true));
            }
            if !r.days.is_empty() {
                pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_calendar(ui, r, inner, pos));
            }
            pos = self.stats_section(ui, content, pos, |app, ui, inner, pos| app.stats_history(ui, r, inner, pos));
            self.stats.max = (pos + self.stats.scroll - area.bottom()).max(0.);
            let old = self.stats.scroll;
            if !self.stats.loading && std::mem::take(&mut self.stats.reveal_page) {
                self.stats.scroll = self.stats.history_top;
            }
            self.stats.scroll = self.stats.scroll.clamp(0., self.stats.max);
            if old != self.stats.scroll {
                ui.animate();
            }
            ui.gfx.dl.set_clip(Some(area));
            self.stats.paint_bar(ui, 0);
        } else if self.stats.loading {
            self.stats_section(ui, content, y, |app, ui, inner, pos| {
                let header = Rect::new(inner.x, pos, inner.w, 30. * k);
                app.stats_heading(ui, header, ui.say("Trends", "Динамика"));
                app.stats_scope(ui, &Report::default(), header)
            });
        }
        ui.gfx.dl.set_clip(None);
        self.surface.clip(None);
        if self.popup.is_none() {
            if let Some((rect, msg)) = &self.stats.day_tip {
                self.anchored_tip(ui, msg, rect.x, rect.y, rect.bottom());
            } else if let (Some((px, py)), Some(msg)) = (self.stats.key_tip.or(pointer), &self.stats.tooltip) {
                if content.contains(px, py) {
                    self.draw_tip(ui, msg, px, py);
                }
            }
        }
        ui.text_scale = font_scale;
        ui.pointer = pointer;
    }
}
