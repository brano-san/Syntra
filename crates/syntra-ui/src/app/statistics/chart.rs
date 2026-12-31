use super::*;
pub(super) fn tint(r: &Report, dim: Dim, key: &str, p: crate::theme::Palette) -> Color {
    if dim == Dim::Model {
        if let Some(model) = r.distribution.get(key).filter(|m| !m.provider.is_empty()) {
            let base = series_color(&model.provider, p);
            let index = r.distribution.iter().take_while(|(k, _)| k.as_str() != key).filter(|(_, group)| group.provider == model.provider).count();
            return match index % 4 {
                1 => navigation::mix(base, Color::rgb(0xffffff), 0.38),
                2 => navigation::mix(base, Color::rgb(0), 0.28),
                3 => navigation::mix(base, p.green, 0.3),
                _ => base,
            };
        }
    }
    series_color(key, p)
}
fn series_color(key: &str, p: crate::theme::Palette) -> Color {
    match key {
        "Codex" => p.blue,
        "Claude" => p.accent,
        _ => {
            let h = key.bytes().fold(0usize, |x, b| x.wrapping_mul(31).wrapping_add(b as usize));
            [p.blue, p.green, p.amber, p.accent, Color::rgb(if p.dark { 0xb59adf } else { 0x8155bf }), Color::rgb(if p.dark { 0x6bbeba } else { 0x258280 })][h % 6]
        }
    }
}
use syntra_core::statistics::Bucket;

pub(super) fn viewport(r: &Report, tracked: bool) -> &[Bucket] {
    if tracked {
        if let (Some(first), Some(last)) = (r.chart.iter().position(|b| b.tracked), r.chart.iter().rposition(|b| b.tracked)) {
            return &r.chart[first..=last];
        }
    }
    &r.chart
}

pub(super) fn preference(saved: Option<u8>, metric: Metric) -> usize {
    usize::from(saved.filter(|&i| i < 5 && (metric.additive() || !matches!(i, 2 | 4))).unwrap_or(1))
}

type Point = (f32, f32, f32);
fn midpoint(a: Point, b: Point) -> Point {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5, (a.2 + b.2) * 0.5)
}

fn subdivide([a, b, c, d]: [Point; 4], out: &mut Vec<Point>) {
    let deviation = |x: Point, from: Point, to: Point| (x.1 - (2. * from.1 + to.1) / 3.).abs().max((x.2 - (2. * from.2 + to.2) / 3.).abs());
    if deviation(b, a, d).max(deviation(c, d, a)) <= 0.25 {
        out.push(d);
        return;
    }
    let ab = midpoint(a, b);
    let bc = midpoint(b, c);
    let cd = midpoint(c, d);
    let l = midpoint(ab, bc);
    let r = midpoint(bc, cd);
    let m = midpoint(l, r);
    subdivide([a, ab, l, m], out);
    subdivide([m, r, cd, d], out);
}

fn slope(points: &[Point], i: usize, coord: fn(Point) -> f32) -> f32 {
    let h = coord(points[i]);
    let prev = i.checked_sub(1).map(|p| h - coord(points[p]));
    let next = points.get(i + 1).map(|&p| coord(p) - h);
    match (prev, next) {
        (Some(a), Some(b)) if a * b > 0. => 2. * a * b / (a + b),
        (Some(a), None) | (None, Some(a)) => a,
        _ => 0.,
    }
}

pub(super) fn curve(points: &[Point], straight: bool) -> Vec<Point> {
    if straight || points.len() < 3 {
        return points.to_vec();
    }
    let mut path = Vec::with_capacity(points.len());
    path.push(points[0]);
    for (i, pair) in points.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let control = |index: usize, delta: f32| {
            let p = points[index];
            (p.0 + (b.0 - a.0) * delta, p.1 + slope(points, index, |v| v.1) * delta, p.2 + slope(points, index, |v| v.2) * delta)
        };
        subdivide([a, control(i, 1. / 3.), control(i + 1, -1. / 3.), b], &mut path);
    }
    path
}

fn trace<B: TextBackend>(ui: &mut Ui<'_, B>, samples: &[Option<Point>], straight: bool, fill: bool, color: Color) {
    let k = ui.scale;
    for run in samples.split(Option::is_none).filter(|r| !r.is_empty()) {
        let points = run.iter().flatten().copied().collect::<Vec<_>>();
        if let [(x, y, _)] = points.as_slice() {
            ui.gfx.dl.circle(Rect::new(x - 3. * k, y - 3. * k, 6. * k, 6. * k), color);
            continue;
        }
        let path = curve(&points, straight);
        if fill {
            for pair in path.windows(2) {
                ui.gfx.dl.band(pair[0], pair[1], color, [0.18, 0.02]);
            }
        }
        let stroke = path.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>();
        ui.gfx.dl.stroke_path(&stroke, 2. * k, color);
    }
}

impl App {
    fn stats_scope<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect) -> f32 {
        let (p, k) = (ui.palette, ui.scale);
        let full = ui.say("Full range", "Весь период");
        let zoom = ui.say("Tracked dates", "Дни наблюдения");
        let available = viewport(r, true).len() < r.chart.len();
        let widths = [full, zoom].map(|s| ui.measure(s, Style::Control) + 20. * k);
        let width = widths[0] + widths[1] + 4. * k;
        let y = area.y + if area.w < width + 120. * k { 36. * k } else { 0. };
        let mut x = area.right() - width + 2. * k;
        ui.gfx.dl.round_rect(Rect::new(x - 2. * k, y, width, 30. * k), p.input, 7. * k);
        for (i, label) in [full, zoom].into_iter().enumerate() {
            let enabled = i == 0 || available;
            let active = (self.stats.tracked && available) == (i == 1);
            let bounds = Rect::new(x, y + 2. * k, widths[i], 26. * k);
            let action = if enabled { Action::Stats(Op::Tracked(i == 1)) } else { Action::Disabled };
            if active || enabled && ui.hovered(bounds) {
                ui.gfx.dl.round_rect(bounds, if active { p.selected } else { p.hover }, 5. * k);
            }
            if enabled && self.focused.as_ref() == Some(&action) {
                ui.gfx.dl.outline(bounds, p.focus, 5. * k, k);
            }
            paint::center(
                ui,
                bounds,
                label,
                Style::Control,
                if !enabled {
                    p.decoration
                } else if active {
                    p.text
                } else {
                    p.secondary
                },
            );
            if let Some(node) = self.surface.put(bounds, action, Role::ToggleButton, label) {
                node.selected = Some(active);
            }
            x += widths[i];
        }
        y + 38. * k
    }
    fn plot_cursor<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, plot: Rect, idx: usize, buckets: &[Bucket], label: &str) -> Option<usize> {
        let action = Action::Stats(Op::Plot(idx));
        let focused = self.focused.as_ref() == Some(&action);
        self.surface.put(plot, action, Role::Button, label);
        let step = plot.w / buckets.len().max(1) as f32;
        if focused {
            ui.gfx.dl.outline(plot, ui.palette.focus, 3. * ui.scale, ui.scale);
            let i = self.stats.cursor[idx].min(buckets.len().saturating_sub(1));
            self.stats.key_tip = Some((plot.x + (i as f32 + 0.5) * step, plot.y + 0.5 * plot.h));
            Some(i)
        } else if let Some((px, _)) = ui.pointer.filter(|(px, py)| plot.contains(*px, *py)) {
            let i = (((px - plot.x) / step) as usize).min(buckets.len().saturating_sub(1));
            self.stats.cursor[idx] = i;
            Some(i)
        } else {
            None
        }
    }

    fn plot_axis<B: TextBackend>(&self, ui: &mut Ui<'_, B>, buckets: &[Bucket], plot: Rect, m: Metric, high: f64) {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let step = plot.w / buckets.len().max(1) as f32;
        for (i, b) in buckets.iter().enumerate() {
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

    fn plot_dates<B: TextBackend>(&self, ui: &mut Ui<'_, B>, buckets: &[Bucket], interval: Interval, plot: Rect) {
        let (k, p) = (ui.scale, ui.palette);
        let step = plot.w / buckets.len().max(1) as f32;
        let every = ((90. * k / step).ceil() as usize).max(1);
        for (i, b) in buckets.iter().enumerate().rev().step_by(every) {
            let label = match interval {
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
        y = self.stats_scope(ui, r, Rect::new(x, y, w, 30. * k));
        let buckets = viewport(r, self.stats.tracked);
        let mut left = x;
        let mut controls = vec![(metric(metric_id, ru), Menu::Metric), (dimension(dim, ru), Menu::Group), (interval(r.interval, ru), Menu::Interval), (chart_name(kind, ru), Menu::Chart)];
        if kind < 3 {
            controls.push((menus::line_mode(self.settings.statistics_straight, ru), Menu::Lines));
        }
        for (label, m) in controls {
            let width = ui.measure(label, Style::Control) + 44. * k;
            if left + width > x + w {
                left = x;
                y += 34. * k;
            }
            self.stats_button(ui, Rect::new(left, y, width, 30. * k), Op::Menu(m), label);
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
            let c = if hidden { p.decoration } else { tint(r, dim, key, p) };
            ui.gfx.dl.circle(Rect::new(pos + 2. * k, y + 4. * k, 7. * k, 7. * k), c);
            ui.label(Rect::new(pos + 16. * k, y - 5. * k, width - 38. * k, 24. * k), &name, Style::Caption, if hidden { p.decoration } else { p.text });
            if let Some(node) = self.surface.put(area, Action::Stats(Op::Legend((*key).clone())), Role::ToggleButton, &name) {
                node.selected = Some(!hidden);
            }
            if names.len() > 1 {
                let dot = Rect::new(area.right() - 24. * k, y - 5. * k, 20. * k, 24. * k);
                if ui.hovered(area) {
                    paint::center(ui, dot, "◎", Style::Caption, p.secondary);
                }
                self.surface.put(dot, Action::Stats(Op::Isolate((*key).clone())), Role::Button, ui.say("Isolate series", "Только этот ряд"));
            }
            pos += width;
        }
        if buckets.iter().any(|b| !b.tracked) {
            let title = ui.say("Untracked", "Нет наблюдений");
            let width = ui.measure(title, Style::Control) + 24. * k;
            if pos + width > x + w {
                pos = x;
                y += 28. * k;
            }
            ui.gfx.dl.rect(Rect::new(pos, y + 2. * k, 10. * k, 10. * k), p.track.alpha(65));
            ui.label(Rect::new(pos + 16. * k, y - 5. * k, width - 16. * k, 24. * k), title, Style::Control, p.secondary);
        }
        y += 31. * k;
        let plot = Rect::new(x + 86. * k, y, (w - 100. * k).max(k), 174. * k);

        if y > self.size.h || plot.bottom() + 40. * k < self.stats.area.y {
            return plot.bottom() + 44. * k;
        }
        let series = names.into_iter().filter(|n| !self.stats.hidden.contains(*n)).collect::<Vec<_>>();
        let mut high = if matches!(metric_id, Metric::Hit | Metric::Errors) { 100. } else { 1.0_f64 };
        for b in buckets {
            let mut value = 0.0_f64;
            for key in &series {
                if let Some(v) = b.series.get(*key).and_then(|v| v.value(metric_id)) {
                    value = if stacked { value + v } else { value.max(v) };
                }
            }
            high = high.max(value);
        }
        let step = plot.w / buckets.len().max(1) as f32;
        let tick = |i: usize| plot.x + (i as f32 + 0.5) * step;
        high = (high / 4.).ceil() * 4.;
        self.plot_axis(ui, buckets, plot, metric_id, high);
        let opacity = self.stats.fade.map_or(1., |start| if ui.animate { (ui.now.saturating_duration_since(start).as_secs_f32() / 0.18).min(1.) } else { 1. });
        if opacity < 1. {
            ui.animate();
        }
        let mut stack = vec![0.; buckets.len()];
        for (index, key) in series.iter().enumerate() {
            let color = tint(r, dim, key, p).alpha((255. * (0.35 + 0.65 * opacity)) as u8);
            let mut samples = vec![None; buckets.len()];
            for (i, b) in buckets.iter().enumerate() {
                let Some(v) = b.series.get(*key).filter(|_| b.tracked).and_then(|v| v.value(metric_id)) else {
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
                    samples[i] = Some((cx, top, base));
                }
                if stacked {
                    stack[i] += h;
                }
            }
            if kind < 3 {
                trace(ui, &samples, self.settings.statistics_straight, kind > 0, color);
            }
        }
        self.plot_dates(ui, buckets, r.interval, plot);
        if !buckets.iter().any(|b| series.iter().any(|key| b.series.get(*key).and_then(|t| t.value(metric_id)).is_some())) {
            paint::center(ui, plot, ui.say("No measurements", "Нет замеров"), Style::Control, p.secondary);
        }
        if let Some(i) = self.plot_cursor(ui, plot, 0, buckets, metric(metric_id, ru)) {
            if let Some(b) = buckets.get(i) {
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
                        ui.gfx.dl.circle(Rect::new(tick(i) - 3.5 * k, py - 3.5 * k, 7. * k, 7. * k), tint(r, dim, key, p));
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
        self.plot_axis(ui, &r.chart, bars, Metric::Tokens, high);
        self.plot_axis(ui, &r.chart, line, Metric::Hit, 100.);
        self.plot_dates(ui, &r.chart, r.interval, line);
        let selected = self.plot_cursor(ui, full, 1, &r.chart, metric(Metric::Hit, ru));
        let step = width / r.chart.len().max(1) as f32;
        let bar = (step * 0.74).clamp(1., 48. * k);
        let mut samples = vec![None; r.chart.len()];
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
            if let Some(hit) = t.value(Metric::Hit).filter(|_| b.tracked) {
                let top = line.bottom() - hit as f32 * line.h / 100.;
                samples[i] = Some((cx, top, line.bottom()));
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
        trace(ui, &samples, self.settings.statistics_straight, false, p.accent);
        if r.total.value(Metric::Hit).is_none() {
            paint::center(ui, line, ui.say("No cache measurements", "Нет замеров кеша"), Style::Control, p.secondary);
        }
        bottom
    }
}
