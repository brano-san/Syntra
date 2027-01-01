use super::*;
mod projection;
pub(super) use projection::Cache;

fn intensity(turns: u64, max: u64) -> usize {
    if turns == 0 {
        0
    } else {
        ((turns as f64 / max.max(1) as f64).sqrt() * 4.).ceil() as usize
    }
}

fn agent_time(ms: u64, ru: bool) -> String {
    let [h, m, s] = if ru { [" ч", " мин", " с"] } else { ["h", "m", "s"] };
    let seconds = ms / 1000;
    match seconds {
        0..=59 => format!("{seconds}{s}"),
        60..=3599 => format!("{}{m} {}{s}", seconds / 60, seconds % 60),
        _ => format!("{}{h} {}{m} {}{s}", seconds / 3600, seconds / 60 % 60, seconds % 60),
    }
}
fn local_date(date: &str, ru: bool) -> String {
    let (Some(year), Some(month), Some(day)) = (date.get(..4), date.get(5..7), date.get(8..10)) else { return date.into() };
    if ru {
        format!("{day}.{month}.{year}")
    } else {
        format!("{month}/{day}/{year}")
    }
}

fn tooltip(date: &str, day: &syntra_core::statistics::Totals, tracked: bool, ru: bool) -> String {
    let mut text = local_date(date, ru);
    if !tracked {
        text.push_str(if ru { "\nНет наблюдений" } else { "\nUntracked" });
        return text;
    }
    let tokens = display(Metric::Tokens, day.tokens.map(|n| n as f64), ru, true);
    let time = if day.timed == 0 { "—".into() } else { agent_time(day.milliseconds, ru) };
    for (m, value) in [(Metric::Turns, day.turns.to_string()), (Metric::Tokens, tokens), (Metric::Time, time)] {
        text.push_str(&format!("\n{}   {value}", metric(m, ru)));
    }
    text
}

impl App {
    fn calendar_mode<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, skyline: bool) {
        let (k, p) = (ui.scale, ui.palette);
        let action = Action::Stats(Op::Skyline(skyline));
        let active = self.stats.skyline == skyline;
        let label = if skyline { ui.say("Skyline", "Объём") } else { ui.say("Flat", "Сетка") };
        let hot = ui.hovered(r);
        ui.gfx.dl.round_rect(
            r,
            if active {
                p.selected
            } else if hot {
                p.hover
            } else {
                p.input
            },
            6. * k,
        );
        if self.focused.as_ref() == Some(&action) {
            ui.gfx.dl.outline(r, p.focus, 6. * k, k);
        }
        let ink = if active { p.text } else { p.secondary };
        for i in 0..3 {
            let x = r.x + (8. + 5. * i as f32) * k;
            if skyline {
                let h = [6., 14., 10.][i] * k;
                ui.gfx.dl.round_rect(Rect::new(x, r.y + 22. * k - h, 3. * k, h), ink, k);
            } else {
                for j in 0..3 {
                    ui.gfx.dl.rect(Rect::new(x, r.y + (8. + 5. * j as f32) * k, 3. * k, 3. * k), ink);
                }
            }
        }
        if let Some(node) = self.surface.put(r, action, Role::ToggleButton, label) {
            node.selected = Some(active);
            node.show_help = true;
            node.help = Some(label.into());
        }
    }

    pub(super) fn stats_calendar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let (x, w) = (area.x, area.w);
        let Some((from, _)) = r.days.first_key_value() else { return y };
        let title = ui.say("Yearly activity", "Активность за год");
        self.stats_heading(ui, Rect::new(x, y, w - 68. * k, 30. * k), title);
        for skyline in [false, true] {
            let left = area.right() - if skyline { 30. } else { 64. } * k;
            self.calendar_mode(ui, Rect::new(left, y, 30. * k, 30. * k), skyline);
        }
        let mut left = x + ui.measure(title, Style::Heading(2)) + 20. * k;
        if left + 190. * k > area.right() {
            left = x;
            y += 34. * k;
        }
        self.stats_button(ui, Rect::new(left, y, 30. * k, 30. * k), Op::Year(-1), "‹");
        paint::center(ui, Rect::new(left + 30. * k, y, 58. * k, 30. * k), from.get(..4).unwrap_or(from), Style::Control, p.text);
        if self.stats.query.calendar_shift < 0 {
            self.stats_button(ui, Rect::new(left + 88. * k, y, 30. * k, 30. * k), Op::Year(1), "›");
        }
        y += 40. * k;
        let d = &mut self.stats;
        let narrow = w < 720. * k;
        let weeks = (r.weekday + r.days.len()).div_ceil(7).max(1) as f32;
        let flat_pitch = ((w - 32. * k) / weeks).max(10. * k);
        let overflow = (flat_pitch * weeks - (w - 32. * k) - 0.01).max(0.);
        let flat_h = 23. * k + 7. * flat_pitch;
        let flat_summary = flat_h + if overflow > 0. { 24. } else { 10. } * k;
        let sky_h = w / 1.65;
        let t = d.tilt.follow(ui, f32::from(d.skyline), 520);
        let lerp = |a: f32, b: f32| a * (1. - t) + b * t;
        let rows = if narrow { 2. } else { 1. };
        let grid_h = lerp(flat_h, sky_h);
        let summary = lerp(flat_summary, sky_h + 10. * k);
        let legend = y + lerp(flat_summary + rows * 58. * k, if narrow { sky_h + 10. * k + rows * 58. * k } else { sky_h - 13. * k });
        let bottom = legend + 22. * k;
        if y > area.bottom() || bottom < area.y {
            return bottom;
        }
        let grid = Rect::new(x + 32. * k * (1. - t), y, (w - 32. * k * (1. - t)).max(k), grid_h);
        let focused = if let Some(Action::Stats(Op::Day(i))) = self.focused { Some(i) } else { None };
        if t == 0. {
            let latest = d.pan[2].at_end();
            d.pan[2].layout(grid.w + overflow, grid.w);
            if latest {
                d.pan[2].jump_to_end();
            }
            d.pan[2].advance(ui);
            if overflow > 0. {
                if let Some(i) = focused {
                    let pos = ((i + r.weekday) / 7) as f32 * flat_pitch;
                    d.pan[2].reveal(pos, pos + flat_pitch);
                }
                d.tables[2] = grid;
                d.tracks[2] = Rect::new(grid.x, grid.bottom() + 3. * k, grid.w, 14. * k);
                d.paint_bar(ui, 3);
            }
        }
        let days = r.days.iter().collect::<Vec<_>>();
        let mut total = 0_u64;
        let mut active = 0;
        let mut streak = 0;
        let mut best = 0;
        let mut peak = None;
        for (date, day) in &days {
            total = total.saturating_add(day.turns);
            if day.turns > 0 {
                active += 1;
                streak += 1;
                best = best.max(streak);
                if peak.is_none_or(|(_, count)| count <= day.turns) {
                    peak = Some((*date, day.turns));
                }
            } else {
                streak = 0;
            }
        }
        let values = [
            (metric(Metric::Turns, ru), total.to_string()),
            (ui.say("Active days", "Активных дней"), active.to_string()),
            (ui.say("Longest streak", "Лучшая серия"), best.to_string()),
            (ui.say("Peak day", "Пиковый день"), peak.map_or_else(|| "—".into(), |(date, _)| local_date(date, ru))),
        ];
        let cols = if narrow { 2 } else { 4 };
        let cell = w / cols as f32;
        let slot = (w * 0.19).min(188. * k);
        for (i, (label, value)) in values.into_iter().enumerate() {
            let flat_x = x + (i % cols) as f32 * cell;
            let right = i < 2;
            let sky_x = if right { area.right() - (2 - i) as f32 * slot } else { x + (i - 2) as f32 * slot };
            let sky_y = if right { 10. * k } else { sky_h - 61. * k };
            let left = if narrow { flat_x } else { lerp(flat_x, sky_x) };
            let top = y + if narrow { summary + (i / cols) as f32 * 58. * k } else { lerp(flat_summary, sky_y) };
            let width = if narrow { cell } else { lerp(cell, slot) };
            let mark = ui.gfx.dl.instances.len();
            ui.label(Rect::new(left, top, width, 20. * k), label, Style::Control, p.secondary);
            Self::stats_type(ui, Rect::new(left, top + 20. * k, width, 28. * k), &value, true);
            if right && !narrow && t > 0. && t < 1. {
                let opacity = (1. - t * 8.).max((t - 0.58) * 4.).clamp(0., 1.);
                ui.gfx.dl.fade(mark, opacity);
            }
        }
        let color = |level: Option<usize>| match level {
            None => navigation::mix(p.raised, p.secondary, 0.17),
            Some(i) => navigation::mix(p.raised, p.green, [0.20, 0.39, 0.58, 0.78, 1.][i]),
        };
        let mut highlight = d.level;
        let low = ui.say("Less", "Меньше");
        let high = ui.say("More", "Больше");
        let low_w = ui.measure(low, Style::Control) + 10. * k;
        let legend_w = low_w + 108. * k + ui.measure(high, Style::Control);
        let left = area.right() - legend_w;
        ui.label(Rect::new(left, legend, low_w, 22. * k), low, Style::Control, p.secondary);
        for i in 0..5 {
            let cell = Rect::new(left + low_w + i as f32 * 20. * k, legend, 20. * k, 22. * k);
            let action = Action::Stats(Op::Level(i));
            ui.gfx.dl.round_rect(cell.inset(2. * k, 3. * k), color(Some(i)), 2. * k);
            if ui.hovered(cell) || self.focused.as_ref() == Some(&action) || d.level == Some(i) {
                ui.gfx.dl.outline(cell, p.focus, 3. * k, k);
                highlight = Some(i);
            }
            self.surface.put(cell, action, Role::Button, &format!("{} {i}", ui.say("Intensity", "Уровень")));
        }
        ui.label(Rect::new(left + low_w + 108. * k, legend, 92. * k, 22. * k), high, Style::Control, p.secondary);
        if w > 408. * k && (t == 0. || narrow) {
            ui.gfx.dl.rect(Rect::new(x, legend + 4. * k, 14. * k, 14. * k), color(None));
            ui.label(Rect::new(x + 21. * k, legend, 150. * k, 22. * k), ui.say("Untracked", "Нет наблюдений"), Style::Control, p.secondary);
        }
        if t == 0. {
            for (i, label) in if ru { [(0, "Пн"), (2, "Ср"), (4, "Пт"), (6, "Вс")] } else { [(0, "Mo"), (2, "We"), (4, "Fr"), (6, "Su")] } {
                ui.label(Rect::new(x, y + 21.5 * k + (i as f32 + 0.5) * flat_pitch - 10. * k, 30. * k, 20. * k), label, Style::Caption, p.secondary);
            }
        }
        let clip = overlap(area, grid);
        if clip.w <= 0. || clip.h <= 0. {
            return bottom;
        }
        let pan = d.pan[2].offset();
        let cache = &mut d.calendar;
        cache.clip = clip;
        cache.project(r, projection::Layout { origin: (x, y), width: w, scale: k, flat_pitch, pan, t });
        let hover = ui.pointer.and_then(|(px, py)| cache.pick(px, py));
        let selected = focused.or(hover);
        let range = (r.from == r.to).then_some(r.from.as_str());
        self.surface.clip(Some(clip));
        ui.gfx.dl.set_clip(Some(clip));
        let months = if ru { ["Янв", "Фев", "Мар", "Апр", "Май", "Июн", "Июл", "Авг", "Сен", "Окт", "Ноя", "Дек"] } else { ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] };
        for c in &cache.columns {
            let (date, day) = days[c.index];
            if t == 0. && date.ends_with("-01") {
                if let Some(month) = date.get(5..7).and_then(|s| s.parse::<usize>().ok()).and_then(|m| months.get(m.saturating_sub(1))) {
                    ui.label(Rect::new(c.bounds.x, y, 36. * k, 18. * k), month, Style::Caption, p.secondary);
                }
            }
            let visible = overlap(c.bounds, clip);
            if visible.w <= 0. || visible.h <= 0. {
                continue;
            }
            let hot = selected == Some(c.index);
            let mut ink = color(c.level);
            if hot || highlight.is_some() && highlight == c.level {
                ink = navigation::mix(ink, Color::rgb(0xffffff), 0.25);
            } else if highlight.is_some() {
                ink = navigation::mix(ink, p.raised, 0.68);
            }
            let current = range == Some(date.as_str());
            c.draw(
                &mut ui.gfx.dl,
                ink,
                if hot {
                    Some(p.focus)
                } else if current {
                    Some(p.accent)
                } else {
                    None
                },
                k,
            );
            let text = tooltip(date, day, c.level.is_some(), ru);
            let action = Action::Stats(Op::Day(c.index));
            if let Some(node) = self.surface.put(c.bounds, action, Role::Button, &text) {
                node.selected = Some(current);
            }
            if hot {
                d.day_tip = Some((visible, text));
            }
        }
        self.surface.clip(Some(area));
        ui.gfx.dl.set_clip(Some(area));
        bottom
    }
}
