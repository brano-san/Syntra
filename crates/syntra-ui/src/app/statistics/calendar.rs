use super::*;

fn intensity(turns: u64, max: u64) -> usize {
    if turns == 0 {
        0
    } else {
        ((turns as f64 / max.max(1) as f64).sqrt() * 4.).ceil() as usize
    }
}

fn column<B: TextBackend>(ui: &mut Ui<'_, B>, top: Rect, rise: f32, shear: f32, color: Color) {
    let dl = &mut ui.gfx.dl;
    if shear < 0.5 {
        dl.round_rect(top, color, 2. * ui.scale);
        return;
    }
    let h = top.h.round().max(1.) as usize;
    let face = navigation::mix(ui.palette.background, color, color.to_f32()[3]);
    let side = navigation::mix(ui.palette.background, face, 0.44);
    let front = navigation::mix(ui.palette.background, face, 0.68);
    for i in 0..h {
        let t = i as f32 / h as f32;
        let x = top.x + (1. - t) * shear;
        dl.rect(Rect::new(x, top.y + i as f32, top.w, 1.), face);
        if rise > 0. {
            dl.rect(Rect::new(x + top.w, top.y + i as f32, (shear / h as f32).max(1.), rise), side);
        }
    }
    if rise > 0. {
        dl.rect(Rect::new(top.x, top.y + h as f32, top.w, rise), front);
    }
}

impl App {
    pub(super) fn stats_calendar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let (x, w) = (area.x, area.w);
        let Some((from, _)) = r.days.first_key_value() else {
            return y;
        };
        let Some((to, _)) = r.days.last_key_value() else {
            return y;
        };
        let title = ui.say("Yearly activity", "Активность за год");
        let toggle = Rect::new(area.right() - 106. * k, y, 106. * k, 28. * k);
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), title);
        let mut left = x + ui.measure(title, Style::Strong) + 20. * k;
        if left + 276. * k > area.right() - 116. * k {
            left = x;
            y += 34. * k;
        }
        self.stats_button(ui, Rect::new(left, y, 28. * k, 28. * k), Op::Year(-1), "‹");
        let text = format!("{from}  —  {to}");
        let span = (ui.measure(&text, Style::Control) + 18. * k).min(w - 56. * k);
        paint::center(ui, Rect::new(left + 28. * k, y, span, 28. * k), &text, Style::Control, p.text);
        if self.stats.query.calendar_shift < 0 {
            self.stats_button(ui, Rect::new(left + 28. * k + span, y, 28. * k, 28. * k), Op::Year(1), "›");
        }
        self.stats_button(ui, toggle, Op::Skyline, if self.stats.skyline { ui.say("▦   Flat", "▦   Сетка") } else { ui.say("▥   Skyline", "▥   Объём") });
        y += 40. * k;
        let weeks = (r.weekday + r.days.len()).div_ceil(7).max(1);
        let grid_w = (w - 36. * k).max(weeks as f32 * 10. * k);
        let unit = (grid_w / weeks as f32).min(22. * k);
        let overflow = (grid_w - (w - 36. * k)).max(0.);
        let on_screen = y < area.bottom() && y + unit * 7. + 202. * k > area.y;
        let t = self.stats.tilt.step(ui, f32::from(self.stats.skyline), 420, on_screen);
        let dx = unit * t * 0.68;
        let dy = unit * (1. - 0.45 * t);
        let pitch = (grid_w - 7. * dx).max(1.) / weeks as f32;
        let base = y + 21. * k + 62. * k * t;
        let summary = base + 7. * dy + if overflow > 0. { 24. } else { 10. } * k;
        let narrow = w < 605. * k;
        let bottom = summary + if narrow { 104. } else { 76. } * k;
        if !on_screen {
            return bottom;
        }
        let grid = Rect::new(x + 32. * k, y, (w - 32. * k).max(1.), base + dy * 7. - y);
        let d = &mut self.stats;
        if d.pan[2] >= d.pan_max[2] {
            d.pan[2] = overflow;
        }
        d.pan_max[2] = overflow;
        d.pan[2] = d.pan[2].min(overflow);
        if overflow > 0. {
            if let Some(Action::Stats(Op::Day(i))) = self.focused {
                let index = i + r.weekday;
                let left = (index / 7) as f32 * pitch + (6 - index % 7) as f32 * dx;
                d.pan[2] = d.pan[2].min(left).max(left + pitch + dx - grid.w).clamp(0., overflow);
            }
            d.tables[2] = grid;
            d.tracks[2] = Rect::new(grid.x, grid.bottom() + 3. * k, grid.w, 14. * k);
            d.paint_bar(ui, 3);
        }
        let pan = d.pan[2];
        let max = r.days.values().map(|t| t.turns).max().unwrap_or_default();
        let mut total = 0;
        let mut active = 0;
        let mut streak = 0;
        let mut best = 0;
        let mut peak = None;
        let mut last_month = "";
        let mut last_x = x - 44. * k;
        let month_names = if ru { ["Янв", "Фев", "Мар", "Апр", "Май", "Июн", "Июл", "Авг", "Сен", "Окт", "Ноя", "Дек"] } else { ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] };
        let color = |level: usize| match level {
            0 => p.track.alpha(150),
            _ => p.green.alpha((55 + level * 50) as u8),
        };
        let mut highlight = self.stats.level;
        let low = ui.say("Less", "Меньше");
        let high = ui.say("More", "Больше");
        let left = x + ui.measure(low, Style::Control) + 10. * k;
        ui.label(Rect::new(x, summary, left - x, 22. * k), low, Style::Control, p.secondary);
        for i in 0..5 {
            let cell = Rect::new(left + i as f32 * 20. * k, summary, 20. * k, 22. * k);
            let action = Action::Stats(Op::Level(i));
            ui.gfx.dl.round_rect(cell.inset(2. * k, 3. * k), color(i), 3. * k);
            if ui.hovered(cell) || self.focused.as_ref() == Some(&action) || self.stats.level == Some(i) {
                ui.gfx.dl.outline(cell, p.focus, 3. * k, k);
                highlight = Some(i);
            }
            self.surface.put(cell, action, Role::Button, &format!("{} {i}", ui.say("Intensity", "Уровень")));
        }
        ui.label(Rect::new(left + 108. * k, summary, 72. * k, 22. * k), high, Style::Control, p.secondary);
        if w > 392. * k {
            ui.gfx.dl.outline(Rect::new(left + 184. * k, summary + 4. * k, 14. * k, 14. * k), p.track, 3. * k, k);
            ui.label(Rect::new(left + 205. * k, summary, 150. * k, 22. * k), ui.say("Untracked", "Нет наблюдений"), Style::Control, p.secondary);
        }
        for (i, label) in if ru { [(0, "Пн"), (2, "Ср"), (4, "Пт"), (6, "Вс")] } else { [(0, "Mo"), (2, "We"), (4, "Fr"), (6, "Su")] } {
            if dy < 8. * k && i % 4 != 0 {
                continue;
            }
            ui.label(Rect::new(x + if overflow > 0. { 0. } else { (6 - i) as f32 * dx }, base + (i as f32 + 0.5) * dy - 10. * k, 30. * k, 20. * k), label, Style::Caption, p.secondary);
        }
        let mut selected = None;
        let mut dates = Vec::with_capacity(r.days.len());
        let clip = overlap(area, grid);
        self.surface.clip(Some(clip));
        ui.gfx.dl.set_clip(Some(clip));
        for (index, (date, day)) in r.days.iter().enumerate() {
            let i = index + r.weekday;
            let col = i / 7;
            let row = i % 7;
            let cx = x + 33. * k + col as f32 * pitch - pan;
            let month = date.get(5..7).unwrap_or_default();
            if month != last_month {
                let mx = (cx + dx * 7.).min(area.right() + overflow - pan - 32. * k);
                if mx - last_x >= 34. * k && (!last_month.is_empty() || date.get(8..).is_some_and(|s| s < "22")) {
                    let label = month_names.get(month.parse::<usize>().unwrap_or_default().saturating_sub(1)).copied().unwrap_or(month);
                    ui.label(Rect::new(mx, y, 33. * k, 18. * k), label, Style::Caption, p.secondary);
                    last_x = mx;
                }
                last_month = month;
            }
            let n = day.turns;
            total += n;
            if n > 0 {
                active += 1;
                streak += 1;
                best = best.max(streak);
                if n == max {
                    peak = Some(date);
                }
            } else {
                streak = 0;
            }
            let tracked = !r.first.is_empty() && date >= &r.first && date <= &r.today;
            let level = intensity(n, max);
            let rise = (n as f32 / max.max(1) as f32).sqrt() * 56. * k * t;
            let gap = (pitch.min(dy) * 0.18).clamp(1., 3. * k);
            let cell = Rect::new(cx + (6 - row) as f32 * dx, base + row as f32 * dy - rise, (pitch - gap).max(1.), (dy - gap).max(1.));
            if tracked {
                let c = if highlight.is_none_or(|v| v == level) { color(level) } else { p.track.alpha(74) };
                column(ui, cell, rise, dx, c);
            } else {
                ui.gfx.dl.outline(Rect { x: cell.x + dx * 0.5, ..cell }, p.track.alpha(138), 2. * k, k);
            }
            let hit = Rect::new(cell.x + dx * 0.5, cell.y, pitch, dy + rise);
            let action = Action::Stats(Op::Day(index));
            let focused = self.focused == Some(action.clone());
            let value = if tracked { n.to_string() } else { ui.say("Untracked", "Нет наблюдений").into() };
            self.surface.put(hit, action, Role::Button, &format!("{date} · {} {value}", metric(Metric::Turns, ru)));
            if focused || ui.hovered(clip) && ui.hovered(hit) && !matches!(self.focused, Some(Action::Stats(Op::Day(_)))) {
                selected = Some((index, focused));
            }
            dates.push((hit, date, day, tracked));
        }
        if let Some((index, focused)) = selected {
            let (hit, date, day, tracked) = dates[index];
            ui.gfx.dl.outline(hit, p.focus, 2. * k, k);
            let mut tip = date.clone();
            if tracked {
                for m in [Metric::Turns, Metric::Tokens, Metric::Time] {
                    let v = if m == Metric::Turns { Some(day.turns as f64) } else { day.value(m) };
                    tip.push_str(&format!("\n{}   {}", metric(m, ru), display(m, v, ru, true)));
                }
            } else {
                tip.push_str(ui.say("\nUntracked", "\nНет наблюдений"));
            }
            if focused {
                self.stats.key_tip = Some((hit.x, hit.y));
            }
            self.stats.tooltip = Some(tip);
        }
        self.surface.clip(Some(area));
        ui.gfx.dl.set_clip(Some(area));
        let counts = format!("{} {total}  ·  {} {active}  ·  {} {best}", metric(Metric::Turns, ru), ui.say("Active days", "Активных дней"), ui.say("Longest streak", "Серия"));
        ui.label(Rect::new(x, summary + 26. * k, w, 24. * k), &counts, Style::Control, p.text);
        if let Some(date) = peak {
            let peak = format!("{}  {date}  ·  {max}", ui.say("Peak", "Максимум"));
            let (left, top) = if narrow { (x, summary + 52. * k) } else { (x + ui.measure(&counts, Style::Control) + 24. * k, summary + 26. * k) };
            ui.label(Rect::new(left, top, area.right() - left, 24. * k), &peak, Style::Control, p.secondary);
        }
        bottom
    }
}
