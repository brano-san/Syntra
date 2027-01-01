use super::*;
pub(super) fn tint(r: &Report, dim: Dim, key: &str, p: crate::theme::Palette) -> Color {
    if dim == Dim::Model {
        if let Some(model) = r.distribution.get(key).filter(|m| !m.provider.is_empty()) {
            let base = series_color(&model.provider, p);
            let index = r.distribution.iter().take_while(|(k, _)| k.as_str() != key).filter(|(_, group)| group.provider == model.provider).count();
            return match index % 4 {
                1 => navigation::mix(base, Color::rgb(0xffffff), 0.38),
                2 => navigation::mix(base, Color::rgb(0), 0.28),
                3 => navigation::mix(base, if base == p.green { p.blue } else { p.green }, 0.3),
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
        "ZCode (GLM)" => p.green,
        "Antigravity" => Color::rgb(if p.dark { 0xb59adf } else { 0x8155bf }),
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

pub(super) fn narrower(r: &Report) -> bool {
    !r.indexing && viewport(r, true).len() < r.chart.len()
}

pub(super) fn coverage(r: &Report, loading: bool, ru: bool) -> Option<&'static str> {
    let say = |en, other| if ru { other } else { en };
    if loading || r.indexing {
        Some(say("Loading coverage…", "Загружаем данные о наблюдениях…"))
    } else if !r.chart.iter().any(|b| b.tracked) {
        Some(say("No tracking data for this period.", "За этот период нет наблюдений."))
    } else if !narrower(r) {
        Some(say("All selected dates are already tracked.", "Все выбранные даты уже охвачены наблюдениями."))
    } else {
        None
    }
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
    pub(super) fn stats_scope<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect) -> f32 {
        let (p, k) = (ui.palette, ui.scale);
        let full = ui.say("Full range", "Весь период");
        let zoom = ui.say("Tracked dates", "Дни наблюдения");
        let hint = coverage(r, self.stats.loading, ui.russian);
        let available = hint.is_none();
        let widths = [full, zoom].map(|s| ui.measure(s, Style::Control) + 20. * k);
        let width = widths[0] + widths[1] + 4. * k;
        let area = Rect { w: area.w - 38. * k, ..area };
        let y = area.y + if area.w < width + 120. * k { 36. * k } else { 0. };
        let mut x = area.right() - width + 2. * k;
        ui.gfx.dl.round_rect(Rect::new(x - 2. * k, y, width, 30. * k), p.input, 7. * k);
        for (i, label) in [full, zoom].into_iter().enumerate() {
            let enabled = i == 0 || available;
            let active = (self.stats.tracked && viewport(r, true).len() < r.chart.len()) == (i == 1);
            let bounds = Rect::new(x, y + 2. * k, widths[i], 26. * k);
            let action = if enabled { Action::Stats(Op::Tracked(i == 1)) } else { Action::Stats(Op::Coverage) };
            if active || enabled && ui.hovered(bounds) {
                ui.gfx.dl.round_rect(bounds, if active { p.selected } else { p.hover }, 5. * k);
            }
            let focused = self.focused.as_ref() == Some(&action);
            if focused {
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
            let wrapper = if enabled { bounds } else { bounds.inset(-2. * k, -2. * k) };
            if let Some(node) = self.surface.put(wrapper, action, Role::ToggleButton, label) {
                node.selected = Some(active);
                if let Some(hint) = hint.filter(|_| !enabled) {
                    node.enabled = false;
                    node.focusable = true;
                    node.help = Some(hint.to_owned());
                    if focused || ui.hovered(wrapper) {
                        self.stats.day_tip = Some((node.bounds, hint.to_owned()));
                    }
                }
            }
            x += widths[i];
        }
        let gear = Rect::new(area.right() + 8. * k, y, 30. * k, 30. * k);
        let action = Action::Stats(Op::Menu(Menu::Trends));
        let name = ui.say("Trend settings", "Настройки динамики");
        let open = self.popup.as_ref().is_some_and(|p| p.kind == Panel::Stats(Menu::Trends));
        ui.gfx.dl.round_rect(gear, if open || ui.hovered(gear) { p.selected } else { p.input }, 6. * k);
        paint::sidebar_icon(ui, L::Settings, gear.x + 15. * k, gear.y + 15. * k);
        if self.focused.as_ref() == Some(&action) {
            ui.gfx.dl.outline(gear, p.focus, 6. * k, k);
        }
        if let Some(n) = self.surface.put(gear, action, Role::Button, name) {
            n.expanded = Some(open);
            n.help = Some(name.to_string());
            n.show_help = true;
        }
        y + 34. * k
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
        let mut summary = format!("{} · {} · {} · {}", metric(metric_id, ru), dimension(dim, ru), interval(r.interval, ru), chart_name(kind, ru));
        if kind < 3 {
            summary.push_str(" · ");
            summary.push_str(menus::line_mode(self.settings.statistics_straight, ru));
        }
        ui.label(Rect::new(x, y, w, 22. * k), &summary, Style::Caption, p.secondary);
        y += 34. * k;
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
                } else if b.totals.turns == 0 {
                    text.push_str(ui.say("\nNo activity", "\nНет активности"));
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

    pub(super) fn token_info<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, bounds: Rect, i: usize, label: &str, tip: String) {
        let action = Action::Stats(Op::TokenInfo(i));
        let focused = self.focused.as_ref() == Some(&action);
        if let Some(node) = self.surface.put(bounds, action, Role::Button, label) {
            if focused {
                ui.gfx.dl.outline(bounds, ui.palette.focus, 5. * ui.scale, ui.scale);
            }
            if focused || ui.hovered(bounds) {
                self.stats.day_tip = Some((node.bounds, tip.clone()));
            }
            node.help = Some(tip);
        }
    }

    pub(super) fn stats_cache<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let x = area.x;
        let rate = self.stats.cache_rate;
        let modes = [ui.say("Token volume", "Объём токенов"), ui.say("Cache hit rate", "Доля попаданий")];
        let mut left = x;
        let width = (modes.into_iter().map(|name| ui.measure(name, Style::Control)).fold(0., f32::max) + 20. * k).min((area.w - 36. * k) / 2.);
        ui.gfx.dl.round_rect(Rect::new(x, y, width * 2., 30. * k), p.input, 7. * k);
        for (i, label) in modes.into_iter().enumerate() {
            let active = (i == 1) == rate;
            let action = Action::Stats(Op::CacheRate(i == 1));
            let bounds = Rect::new(left, y, width, 30. * k).inset(2. * k, 2. * k);
            if active || ui.hovered(bounds) {
                ui.gfx.dl.round_rect(bounds, if active { p.selected } else { p.hover }, 5. * k);
            }
            if self.focused.as_ref() == Some(&action) {
                ui.gfx.dl.outline(bounds, p.focus, 5. * k, k);
            }
            paint::center(ui, bounds, label, Style::Control, if active { p.text } else { p.secondary });
            if let Some(n) = self.surface.put(bounds, action, Role::Button, label) {
                n.selected = Some(active);
            }
            left += width;
        }
        let info = Rect::new(left + 5. * k, y, 30. * k, 30. * k);
        ui.gfx.dl.outline(info.inset(6. * k, 6. * k), p.secondary, 9. * k, k);
        paint::center(ui, info, "i", Style::Caption, p.secondary);
        let tip = format!(
            "{}\n{}   {} / {}",
            ui.say("Cached reads ÷ input with known cache reads.", "Чтения из кеша / вход с известными чтениями."),
            ui.say("Covered input", "Учтено входных токенов"),
            display(Metric::Input, r.total.cache_base.map(|v| v as f64), ru, true),
            display(Metric::Input, r.total.value(Metric::Input), ru, true)
        );
        self.token_info(ui, info, 5, ui.say("Cache coverage", "Охват данных о кеше"), tip);
        y += 35. * k;
        let labels = [ui.say("Reads", "Чтение"), ui.say("Misses", "Промахи"), ui.say("Output", "Выход")];
        let colors = [p.blue, p.green, p.amber];
        left = x;
        let axis = if rate { Metric::Hit } else { Metric::Tokens };
        let mut axis_name = format!("{} · {}", metric(axis, ru), interval(r.interval, ru));
        if rate {
            axis_name.push_str(&format!("   {}", display(Metric::Hit, r.total.value(Metric::Hit), ru, true)));
        }
        let axis_width = ui.measure(&axis_name, Style::Control) + 24. * k;
        ui.label(Rect::new(left, y, axis_width, 24. * k), &axis_name, Style::Control, p.secondary);
        left += axis_width;
        for (i, color) in colors.into_iter().chain([p.track.alpha(65)]).enumerate() {
            if i < 3 && rate || i == 3 && !r.chart.iter().any(|b| !b.tracked) {
                continue;
            }
            let hidden = self.stats.muted.get(i).copied().unwrap_or_default();
            let label = labels.get(i).copied().unwrap_or_else(|| ui.say("Untracked", "Нет наблюдений"));
            let w = ui.measure(label, Style::Control) + 30. * k;
            if left + w > area.right() {
                left = x;
                y += 26. * k;
            }
            let bounds = Rect::new(left, y, w, 24. * k);
            let dot = Rect::new(left + 5. * k, y + 8. * k, 8. * k, 8. * k);
            if i < 3 {
                let action = Action::Stats(Op::CacheSeries(i));
                if ui.hovered(bounds) {
                    ui.gfx.dl.round_rect(bounds, p.hover, 5. * k);
                }
                if self.focused.as_ref() == Some(&action) {
                    ui.gfx.dl.outline(bounds, p.focus, 5. * k, k);
                }
                if let Some(n) = self.surface.put(bounds, action, Role::Button, label) {
                    n.selected = Some(!hidden);
                }
                ui.gfx.dl.circle(dot, if hidden { p.decoration } else { color });
            } else {
                ui.gfx.dl.rect(dot, color);
            }
            ui.label(Rect::new(left + 18. * k, y, w - 18. * k, 24. * k), label, Style::Control, if hidden { p.decoration } else { p.text });
            left += w;
        }
        let plot = Rect::new(x + 86. * k, y + 38. * k, (area.w - 100. * k).max(k), 174. * k);
        let bottom = plot.bottom() + 40. * k;
        if bottom < area.y || y > area.bottom() {
            return bottom;
        }
        let visible = (0..3).filter(|i| !self.stats.muted[*i]).collect::<Vec<_>>();
        let mut high = if rate { 100. } else { 4_f64 };
        if !rate {
            for b in r.chart.iter().filter(|b| b.tracked) {
                let counts = volumes(&b.totals);
                for i in &visible {
                    if let Some(n) = counts[*i] {
                        high = high.max(n as f64);
                    }
                }
            }
        }
        high = (high / 4.).ceil() * 4.;
        self.plot_axis(ui, &r.chart, plot, axis, high);
        self.plot_dates(ui, &r.chart, r.interval, plot);
        let selected = self.plot_cursor(ui, plot, 1, &r.chart, &axis_name);
        let step = plot.w / r.chart.len().max(1) as f32;
        let bar = (step * 0.8 / visible.len().max(1) as f32).min(42. * k);
        let mut samples = Vec::with_capacity(r.chart.len());
        let mut measured = false;
        for (i, b) in r.chart.iter().enumerate() {
            let cx = plot.x + (i as f32 + 0.5) * step;
            let counts = volumes(&b.totals);
            let hit = b.totals.value(Metric::Hit).filter(|_| b.tracked);
            if rate {
                let point = hit.map(|v| (cx, plot.bottom() - v as f32 * plot.h / 100., plot.bottom()));
                measured |= point.is_some();
                samples.push(point);
            } else if b.tracked {
                for (j, &idx) in visible.iter().enumerate() {
                    if let Some(value) = counts[idx] {
                        measured = true;
                        let h = (value as f64 / high) as f32 * plot.h;
                        let start = cx + bar * (j as f32 - visible.len() as f32 * 0.5);
                        ui.gfx.dl.round_rect(Rect::new(start, plot.bottom() - h, bar * 0.91, h), colors[idx], (bar * 0.1).min(3. * k));
                    }
                }
            }
            if selected == Some(i) {
                ui.gfx.dl.rect(Rect::new(cx, plot.y, k, plot.h), p.secondary);
                let mut tip = b.timestamp.clone();
                if !b.tracked {
                    tip.push_str(ui.say("\nUntracked", "\nНет наблюдений"));
                } else if b.totals.turns == 0 {
                    tip.push_str(ui.say("\nNo activity", "\nНет активности"));
                } else {
                    for (value, label) in counts.into_iter().zip(labels) {
                        tip.push_str(&format!("\n{label}   {}", display(Metric::Tokens, value.map(|n| n as f64), ru, true)));
                    }
                    tip.push_str(&format!("\n{}   {} / {}   {}", modes[1], display(Metric::Cached, b.totals.value(Metric::Cached), ru, true), display(Metric::Input, b.totals.cache_base.map(|n| n as f64), ru, true), display(Metric::Hit, hit, ru, true)));
                }
                self.stats.tooltip = Some(tip);
            }
        }
        if rate {
            trace(ui, &samples, true, false, p.accent);
        }
        if !measured {
            paint::center(ui, plot, ui.say("No measurements", "Нет замеров"), Style::Control, p.secondary);
        }
        bottom
    }
}

pub(super) fn volumes(t: &syntra_core::statistics::Totals) -> [Option<u64>; 3] {
    [t.cached, t.cache_base.zip(t.cached).and_then(|(base, read)| base.checked_sub(read)), t.output]
}
