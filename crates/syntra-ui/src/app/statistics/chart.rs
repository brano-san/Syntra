use super::*;
pub(super) fn tint(key: &str, p: crate::theme::Palette) -> Color {
    match key {
        "Codex" => p.blue,
        "Claude" => p.accent,
        _ => {
            let h = key.bytes().fold(0usize, |x, b| x.wrapping_mul(31).wrapping_add(b as usize));
            [p.blue, p.green, p.amber, p.accent, Color::rgb(if p.dark { 0xb59adf } else { 0x8155bf }), Color::rgb(if p.dark { 0x6bbeba } else { 0x258280 })][h % 6]
        }
    }
}
pub(super) fn ease(t: f32, straight: bool) -> f32 {
    if straight {
        t
    } else {
        t * t * (3. - 2. * t)
    }
}

fn segment<B: TextBackend>(ui: &mut Ui<'_, B>, a: (f32, f32, f32), b: (f32, f32, f32), straight: bool, fill: bool, color: Color) {
    let (x, y, base) = a;
    let dx = b.0 - x;
    let dy = b.1 - y;
    if fill {
        for pixel in x.round() as i32..b.0.round() as i32 {
            let t = ease(((pixel as f32 + 0.5 - x) / dx).clamp(0., 1.), straight);
            let top = y + dy * t;
            let bottom = base + (b.2 - base) * t;
            ui.gfx.dl.rect(Rect::new(pixel as f32, top, 1., bottom - top), color.alpha(44));
        }
    }
    let count = if straight { 1 } else { (dx / (2. * ui.scale)).ceil().clamp(1., 128.) as usize };
    let mut previous = (x, y);
    for i in 1..=count {
        let t = i as f32 / count as f32;
        let next = (x + dx * t, y + dy * ease(t, straight));
        ui.gfx.dl.polyline(&[previous, next], 2.2 * ui.scale, color);
        previous = next;
    }
}

impl App {
    fn plot_cursor<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, plot: Rect, idx: usize, r: &Report, label: &str) -> Option<usize> {
        let action = Action::Stats(Op::Plot(idx));
        let focused = self.focused.as_ref() == Some(&action);
        self.surface.put(plot, action, Role::Button, label);
        let step = plot.w / r.chart.len().max(1) as f32;
        if focused {
            ui.gfx.dl.outline(plot, ui.palette.focus, 3. * ui.scale, ui.scale);
            let i = self.stats.cursor[idx].min(r.chart.len().saturating_sub(1));
            self.stats.key_tip = Some((plot.x + (i as f32 + 0.5) * step, plot.y + 0.5 * plot.h));
            Some(i)
        } else if let Some((px, _)) = ui.pointer.filter(|(px, py)| plot.contains(*px, *py)) {
            let i = (((px - plot.x) / step) as usize).min(r.chart.len().saturating_sub(1));
            self.stats.cursor[idx] = i;
            Some(i)
        } else {
            None
        }
    }

    fn plot_axis<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: &Report, plot: Rect, m: Metric, high: f64) {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let step = plot.w / r.chart.len().max(1) as f32;
        for (i, b) in r.chart.iter().enumerate() {
            if !b.tracked {
                ui.gfx.dl.rect(Rect::new(plot.x + i as f32 * step, plot.y, step, plot.h), p.track.alpha(45));
            }
        }
        let count = if m == Metric::Hit && plot.h <= 100. * k { 2 } else { 4 };
        for i in 0..=count {
            let t = i as f32 / count as f32;
            let y = plot.bottom() - plot.h * t;
            ui.gfx.dl.rect(Rect::new(plot.x, y, plot.w, k), p.border);
            let text = display(m, Some(high * t as f64), ru, false);
            ui.label(Rect::new(plot.x - 84. * k, y - 10. * k, 81. * k, 20. * k), &text, Style::Caption, p.secondary);
        }
    }

    fn plot_dates<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: &Report, plot: Rect) {
        let (k, p) = (ui.scale, ui.palette);
        let step = plot.w / r.chart.len().max(1) as f32;
        let every = ((90. * k / step).ceil() as usize).max(1);
        for (i, b) in r.chart.iter().enumerate().rev().step_by(every) {
            let label = match r.interval {
                Interval::Hour => b.label.get(6..11),
                Interval::Month => Some(b.label.as_str()),
                _ => b.label.get(5..),
            }
            .unwrap_or(&b.label);
            paint::center(ui, Rect::new((plot.x + (i as f32 + 0.5) * step - 38. * k).min(plot.right() - 63. * k), plot.bottom() + 6. * k, 76. * k, 24. * k), label, Style::Caption, p.secondary);
        }
    }

    pub(super) fn stats_chart<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, x: f32, mut y: f32, w: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let metric_id = self.stats.metric;
        let dim = self.stats.query.group;
        let kind = self.stats.chart_type;
        let stacked = matches!(kind, 2 | 4);
        let heading = ui.say("Trends", "Динамика");
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), heading);
        let mut left = x + ui.measure(heading, Style::Strong) + 18. * k;
        let mut controls = vec![(metric(metric_id, ru), Menu::Metric), (dimension(dim, ru), Menu::Group), (interval(r.interval, ru), Menu::Interval), (chart_name(kind, ru), Menu::Chart)];
        if kind < 3 {
            controls.push((menus::line_mode(self.settings.statistics_straight, ru), Menu::Lines));
        }
        for (label, m) in controls {
            let label = format!("{label}  ⌄");
            let width = ui.measure(&label, Style::Control) + 24. * k;
            if left + width > x + w {
                left = x;
                y += 34. * k;
            }
            self.stats_button(ui, Rect::new(left, y, width, 28. * k), Op::Menu(m), &label);
            left += width + 7. * k;
        }
        y += 45. * k;
        let names = r.chart.iter().flat_map(|b| b.series.keys()).collect::<BTreeSet<_>>();
        let mut pos = x;
        for key in &names {
            let name = self.stats_name(dim, key);
            let width = (ui.measure(&name, Style::Caption) + 40. * k).min(w.min(208. * k));
            if pos + width > x + w {
                pos = x;
                y += 26. * k;
            }
            let area = Rect::new(pos, y - 5. * k, width, 24. * k);
            let hidden = self.stats.hidden.contains(*key);
            let c = if hidden { p.decoration } else { tint(key, p) };
            ui.gfx.dl.circle(Rect::new(pos + 2. * k, y + 4. * k, 7. * k, 7. * k), c);
            ui.label(Rect::new(pos + 16. * k, y - 5. * k, width - 38. * k, 24. * k), &name, Style::Caption, if hidden { p.decoration } else { p.text });
            self.surface.put(area, Action::Stats(Op::Legend((*key).clone())), Role::Button, &name);
            if names.len() > 1 {
                let dot = Rect::new(area.right() - 24. * k, y - 5. * k, 20. * k, 24. * k);
                if ui.hovered(area) {
                    paint::center(ui, dot, "◎", Style::Caption, p.secondary);
                }
                self.surface.put(dot, Action::Stats(Op::Isolate((*key).clone())), Role::Button, ui.say("Isolate series", "Только этот ряд"));
            }
            pos += width;
        }
        if r.chart.iter().any(|b| !b.tracked) {
            let title = ui.say("Untracked", "Нет наблюдений");
            let width = ui.measure(title, Style::Control) + 24. * k;
            let button = ui.say("Tracked dates", "К данным");
            let bw = ui.measure(button, Style::Control) + 20. * k;
            if pos + width + bw > x + w {
                pos = x;
                y += 28. * k;
            }
            ui.gfx.dl.rect(Rect::new(pos, y + 2. * k, 10. * k, 10. * k), p.track.alpha(65));
            ui.label(Rect::new(pos + 16. * k, y - 5. * k, width - 16. * k, 24. * k), title, Style::Control, p.secondary);
            if !r.first.is_empty() && (r.first > r.from || r.to > r.today) {
                self.stats_button(ui, Rect::new(pos + width, y - 5. * k, bw, 24. * k), Op::Date(Period::Custom(r.from.clone().max(r.first.clone()), r.today.clone().min(r.to.clone()))), button);
            }
        }
        y += 31. * k;
        let plot = Rect::new(x + 86. * k, y, (w - 100. * k).max(k), 174. * k);

        if y > self.size.h || plot.bottom() + 40. * k < self.stats.area.y {
            return plot.bottom() + 44. * k;
        }
        let series = names.into_iter().filter(|n| !self.stats.hidden.contains(*n)).collect::<Vec<_>>();
        let mut high = if matches!(metric_id, Metric::Hit | Metric::Errors) { 100. } else { 1.0_f64 };
        for b in &r.chart {
            let mut value = 0.0_f64;
            for key in &series {
                if let Some(v) = b.series.get(*key).and_then(|v| v.value(metric_id)) {
                    value = if stacked { value + v } else { value.max(v) };
                }
            }
            high = high.max(value);
        }
        let step = plot.w / r.chart.len().max(1) as f32;
        let tick = |i: usize| plot.x + (i as f32 + 0.5) * step;
        high = (high / 4.).ceil() * 4.;
        self.plot_axis(ui, r, plot, metric_id, high);
        let opacity = self.stats.fade.map_or(1., |start| if ui.animate { (ui.now.saturating_duration_since(start).as_secs_f32() / 0.18).min(1.) } else { 1. });
        if opacity < 1. {
            ui.animate();
        }
        let mut stack = vec![0.; r.chart.len()];
        for (index, key) in series.iter().enumerate() {
            let color = tint(key, p).alpha((255. * (0.35 + 0.65 * opacity)) as u8);
            let mut last = None;
            for (i, b) in r.chart.iter().enumerate() {
                let Some(v) = b.series.get(*key).and_then(|v| v.value(metric_id)) else {
                    last = None;
                    continue;
                };
                let h = (v / high) as f32 * plot.h;
                let base = plot.bottom() - stack[i];
                let top = base - h;
                let cx = tick(i);
                if kind >= 3 {
                    let bar = step * 0.74 / if stacked { 1. } else { series.len().max(1) as f32 };
                    let start = cx - step * 0.37 + if stacked { 0. } else { index as f32 * bar };
                    ui.gfx.dl.round_rect(Rect::new(start, top, bar.max(1.), h), color, (bar * 0.12).min(k * 3.));
                } else {
                    if let Some(prev) = last {
                        segment(ui, prev, (cx, top, base), self.settings.statistics_straight, kind > 0, color);
                    }
                    if step >= 6. * k || last.is_none() {
                        ui.gfx.dl.circle(Rect::new(cx - 2.8 * k, top - 2.8 * k, 5.6 * k, 5.6 * k), color);
                    }
                    last = Some((cx, top, base));
                }
                if stacked {
                    stack[i] += h;
                }
            }
        }
        self.plot_dates(ui, r, plot);
        if !r.chart.iter().any(|b| series.iter().any(|key| b.series.get(*key).and_then(|t| t.value(metric_id)).is_some())) {
            paint::center(ui, plot, ui.say("No measurements", "Нет замеров"), Style::Control, p.secondary);
        }
        if let Some(i) = self.plot_cursor(ui, plot, 0, r, metric(metric_id, ru)) {
            if let Some(b) = r.chart.get(i) {
                let mut text = format!("{} · {}\n{}", metric(metric_id, ru), r.zone, b.timestamp);
                if !b.tracked {
                    text.push_str(ui.say("\nUntracked", "\nНет наблюдений"));
                }
                ui.gfx.dl.rect(Rect::new(tick(i), plot.y, k, plot.h), p.secondary);
                let mut cumulative = 0.;
                for key in &series {
                    let value = b.series.get(*key).and_then(|v| v.value(metric_id));
                    text.push_str(&format!("\n{}   {}", self.stats_name(dim, key), display(metric_id, value, ru, true)));
                    if let Some(v) = value {
                        let py = plot.bottom() - (cumulative + v) as f32 / high as f32 * plot.h;
                        ui.gfx.dl.circle(Rect::new(tick(i) - 3.5 * k, py - 3.5 * k, 7. * k, 7. * k), tint(key, p));
                        if stacked {
                            cumulative += v;
                        }
                    }
                }
                if series.len() > 1 && self.stats.hidden.is_empty() {
                    text.push_str(&format!("\n{}   {}", ui.say("Total", "Всего"), display(metric_id, b.totals.value(metric_id), ru, true)));
                }
                self.stats.tooltip = Some(text);
            }
        }
        plot.bottom() + 44. * k
    }

    pub(super) fn stats_cache<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let x = area.x;
        let width = (area.w - 100. * k).max(k);
        let labels = [ui.say("Read", "Из кеша"), ui.say("Miss", "Мимо кеша"), ui.say("Cache unknown", "Кеш неизвестен"), ui.say("Output", "Выход"), ui.say("Hit rate", "Попадания")];
        let colors = [p.blue, p.green, p.secondary, p.amber, p.accent];
        let mut left = x;
        for (i, (label, color)) in labels.into_iter().zip(colors).enumerate() {
            if i == 2 && r.total.input == r.total.cache_base {
                continue;
            }
            let w = ui.measure(label, Style::Control) + 32. * k;
            if left + w > area.right() {
                left = x;
                y += 24. * k;
            }
            ui.gfx.dl.circle(Rect::new(left, y + 7. * k, 8. * k, 8. * k), color);
            ui.label(Rect::new(left + 14. * k, y, w - 18. * k, 22. * k), label, Style::Control, p.text);
            left += w;
        }
        let bars = Rect::new(x + 86. * k, y + 37. * k, width, 102. * k);
        let line = Rect::new(bars.x, bars.bottom() + 24. * k, width, 66. * k);
        let full = Rect::new(bars.x, bars.y, width, line.bottom() - bars.y);
        let bottom = line.bottom() + 45. * k;
        if bottom < area.y || y > area.bottom() {
            return bottom;
        }
        let high = r.chart.iter().map(|b| b.totals.input.unwrap_or_default().saturating_add(b.totals.output.unwrap_or_default())).max().unwrap_or_default().max(4).div_ceil(4) as f64 * 4.;
        self.plot_axis(ui, r, bars, Metric::Tokens, high);
        self.plot_axis(ui, r, line, Metric::Hit, 100.);
        self.plot_dates(ui, r, line);
        let selected = self.plot_cursor(ui, full, 1, r, metric(Metric::Hit, ru));
        let step = width / r.chart.len().max(1) as f32;
        let bar = (step * 0.74).clamp(1., 48. * k);
        let mut prev = None;
        for (i, b) in r.chart.iter().enumerate() {
            let t = &b.totals;
            let cx = bars.x + (i as f32 + 0.5) * step;
            let unknown = t.input.map(|a| a.saturating_sub(t.cache_base.unwrap_or_default()));
            let miss = t.cache_base.zip(t.cached).map(|(a, b)| a.saturating_sub(b));
            let counts = [t.cached, miss, unknown, t.output];
            let mut bot = bars.bottom();
            for (v, c) in counts.into_iter().zip(colors) {
                let h = (v.unwrap_or_default() as f64 / high) as f32 * bars.h;
                bot -= h;
                ui.gfx.dl.rect(Rect::new(cx - bar * 0.5, bot, bar, h), c.alpha(214));
            }
            if let Some(hit) = t.value(Metric::Hit) {
                let top = line.bottom() - hit as f32 * line.h / 100.;
                if let Some(from) = prev {
                    segment(ui, from, (cx, top, line.bottom()), self.settings.statistics_straight, false, p.accent);
                }
                if step > 6. * k || prev.is_none() {
                    ui.gfx.dl.circle(Rect::new(cx - 2.7 * k, top - 2.7 * k, 5.4 * k, 5.4 * k), p.accent);
                }
                prev = Some((cx, top, line.bottom()));
            } else {
                prev = None;
            }
            if selected == Some(i) {
                ui.gfx.dl.rect(Rect::new(cx, full.y, k, full.h), p.secondary);
                let mut tip = b.timestamp.clone();
                if !b.tracked {
                    tip.push_str(ui.say("\nUntracked", "\nНет наблюдений"));
                }
                for (value, label) in counts.into_iter().zip(labels) {
                    tip.push_str(&format!("\n{label}   {}", display(Metric::Tokens, value.map(|n| n as f64), ru, true)));
                }
                tip.push_str(&format!("\n{}   {}", labels[4], display(Metric::Hit, t.value(Metric::Hit), ru, true)));
                self.stats.tooltip = Some(tip);
            }
        }
        if r.total.value(Metric::Hit).is_none() {
            paint::center(ui, line, ui.say("No cache measurements", "Нет замеров кеша"), Style::Control, p.secondary);
        }
        bottom
    }
}
