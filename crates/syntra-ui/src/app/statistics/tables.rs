use super::*;
use syntra_core::statistics::Group;
pub(super) fn columns(ru: bool) -> [&'static str; 12] {
    if ru {
        ["Ходы", "Вход", "Выход", "Из кеша", "Кеш, %", "Медиана", "p95", "Замеры", "Ошибки", "Fast", "Команды", "Файлы"]
    } else {
        ["Turns", "Input", "Output", "Cached", "Hit rate", "Median", "p95", "Samples", "Errors", "Fast", "Commands", "Files"]
    }
}
fn metrics(g: &Group) -> [Option<f64>; 12] {
    let t = &g.totals;
    [
        Some(t.turns as f64),
        t.value(Metric::Input),
        t.value(Metric::Output),
        t.value(Metric::Cached),
        t.value(Metric::Hit),
        g.p50_ms.map(|n| n as f64),
        g.p95_ms.map(|n| n as f64),
        Some(t.timed as f64),
        t.value(Metric::Errors),
        if t.fast_known == 0 { None } else { Some(100. * t.fast as f64 / t.fast_known as f64) },
        t.value(Metric::Commands),
        t.value(Metric::Files),
    ]
}
fn column_metric(i: usize) -> Metric {
    match i {
        4 | 8 | 9 => Metric::Hit,
        5 | 6 => Metric::Duration,
        _ => Metric::Tokens,
    }
}
impl App {
    fn distribution<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, d: Dim, x: f32, y: f32, w: f32) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let metric_id = if self.stats.metric.additive() { self.stats.metric } else { Metric::Turns };
        let total = r.total.value(metric_id).unwrap_or_default();
        let mut list = if d == Dim::Provider { r.providers.iter().collect::<Vec<_>>() } else { r.distribution.iter().collect() };
        list.sort_unstable_by(|a, b| b.1.totals.value(metric_id).partial_cmp(&a.1.totals.value(metric_id)).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(b.0)));
        let mut pos = y;
        self.stats_heading(ui, Rect::new(x, y, w, 26. * k), &format!("{}  ·  {}", dimension(d, ru), metric(metric_id, ru)));
        pos += 31. * k;
        for (key, g) in list.into_iter().take(6) {
            let key = key.as_str();
            let name = self.stats_name(d, key);
            let value = g.totals.value(metric_id);
            let fraction = if total > 0. { value.unwrap_or_default() / total } else { 0. };
            let row = Rect::new(x, pos, w, 26. * k);
            if ui.hovered(row) {
                ui.gfx.dl.round_rect(row, p.hover, 5. * k);
                self.stats.tooltip = Some(format!("{}   {}", name, display(metric_id, value, ru, true)));
            }
            let label = (w * 0.36).min(186. * k);
            ui.label(Rect::new(x, pos, label - 6. * k, row.h), &name, Style::Control, p.text);
            let bar = (w - label - 125. * k).max(0.);
            let track = Rect::new(x + label, pos + 10. * k, bar, 6. * k);
            ui.gfx.dl.round_rect(track, p.hover, 3. * k);
            ui.gfx.dl.round_rect(Rect::new(track.x, track.y, bar * fraction as f32, track.h), chart::tint(key, p), 3. * k);
            let text = if total > 0. && value.is_some() { format!("{:.0}%    {}", fraction * 100., display(metric_id, value, ru, false)) } else { "—".to_string() };
            ui.label(Rect::new(track.right() + 10. * k, pos, w - label - bar - 10. * k, row.h), &text, Style::Caption, p.secondary);
            self.surface.put(row, Action::Stats(Op::Filter(d, key.into())), Role::Button, &name);
            pos += 27. * k;
        }
        pos + 18. * k
    }
    fn model_table<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, y: f32) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let x = area.x;
        let w = area.w;
        self.stats_heading(ui, Rect::new(x, y, (w - 255. * k).max(0.), 32. * k), ui.say("Model comparison", "Сравнение моделей"));
        self.stats_button(ui, Rect::new(area.right() - 242. * k, y, 132. * k, 28. * k), Op::Variants, if self.stats.query.split_models { ui.say("Join variants", "Объединить") } else { ui.say("Effort + Fast", "Усилие + Fast") });
        self.stats_button(ui, Rect::new(area.right() - 102. * k, y, 96. * k, 28. * k), Op::Menu(Menu::Columns), ui.say("Columns", "Столбцы"));
        let mut items = r.models.iter().collect::<Vec<_>>();
        let i = self.stats.sort;
        items.sort_by(|a, b| {
            let aa = metrics(a.1)[i];
            let bb = metrics(b.1)[i];
            match (aa, bb) {
                (Some(a), Some(b)) => {
                    if self.stats.ascending {
                        a.total_cmp(&b)
                    } else {
                        b.total_cmp(&a)
                    }
                }
                _ => bb.is_some().cmp(&aa.is_some()),
            }
        });
        let start = y + 37. * k;
        let n = if self.stats.expanded[0] { items.len() } else { items.len().min(7) };
        let bottom = start + (n + 1) as f32 * 30. * k;
        let height = bottom - start;
        self.stats.table = Rect::new(x, start, w, height);
        let name_width = (w * 0.32).min(if self.stats.query.split_models { 335. } else { 245. } * k);
        let fields = columns(ru).into_iter().enumerate().filter(|(i, _)| !self.stats.columns.contains(i)).collect::<Vec<_>>();
        let cell = 92. * k;
        self.stats.pan_max = (cell * fields.len() as f32 + name_width - w).max(0.);
        self.stats.pan = self.stats.pan.min(self.stats.pan_max);
        let fixed_y = start.max(area.y).min(bottom - 30. * k);
        let row = |app: &mut App, ui: &mut Ui<'_, B>, top: f32, label: &str, g: Option<&Group>| {
            if top + 30. * k < area.y || top > area.bottom() {
                return;
            }
            let rect = Rect::new(x, top, w, 30. * k);
            if g.is_none() {
                ui.gfx.dl.rect(rect, p.input);
            } else if ui.hovered(rect) {
                ui.gfx.dl.rect(rect, p.hover);
            }
            ui.label(Rect::new(x + 5. * k, top, name_width - 10. * k, 30. * k), label, Style::Control, p.text);
            let clip = overlap(Rect::new(x + name_width, top, w - name_width, 30. * k), area);
            app.surface.clip(Some(clip));
            let first = ui.gfx.dl.instances.len();
            let values = g.map(metrics);
            for (j, &(index, title)) in fields.iter().enumerate() {
                let left = x + name_width + j as f32 * cell - app.stats.pan;
                if left + cell <= clip.x || left >= clip.right() {
                    continue;
                }
                let r = Rect::new(left, top, cell, 30. * k);
                if let Some(v) = values {
                    let m = column_metric(index);
                    let text = display(m, v[index], ru, false);
                    ui.label(r.inset(3. * k, 0.), &text, Style::Caption, p.text);
                    if ui.hovered(r) {
                        app.stats.tooltip = Some(format!("{label}\n{title}   {}", display(m, v[index], ru, true)));
                    }
                } else {
                    let text = if index == i { format!("{title} {}", if app.stats.ascending { "↑" } else { "↓" }) } else { title.into() };
                    ui.label(r.inset(3. * k, 0.), &text, Style::Caption, if i == index { p.text } else { p.secondary });
                    app.surface.put(r, Action::Stats(Op::Sort(index)), Role::Button, title);
                }
            }
            ui.gfx.dl.confine(first, clip);
            app.surface.clip(Some(area));
            ui.gfx.dl.rect(Rect::new(x, top + 29. * k, w, k), p.border);
        };
        for (j, (label, g)) in items.iter().take(n).enumerate() {
            row(self, ui, start + 30. * k * (j + 1) as f32, label, Some(g));
        }
        row(self, ui, fixed_y, ui.say("Provider / model", "Провайдер / модель"), None);
        if self.stats.pan_max > 0. {
            let thumb = w * w / (w + self.stats.pan_max);
            ui.gfx.dl.round_rect(Rect::new(x + self.stats.pan / self.stats.pan_max * (w - thumb), bottom + 2. * k, thumb, 3. * k), p.track, 2. * k);
        }
        let mut pos = bottom + 12. * k;
        if items.len() > 7 {
            self.stats_button(ui, Rect::new(x, pos, 125. * k, 25. * k), Op::More(false), if n == items.len() { ui.say("Show less", "Свернуть") } else { ui.say("Show all", "Показать все") });
            pos += 32. * k;
        }
        pos + 13. * k
    }
    pub(super) fn stats_tables<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let (x, w) = (area.x, area.w);
        let two = w > 740. * k;
        let col = if two { (w - 30. * k) / 2. } else { w };
        let a = self.distribution(ui, r, Dim::Provider, x, y, col);
        let b = self.distribution(ui, r, Dim::Model, if two { x + col + 30. * k } else { x }, if two { y } else { a }, col);
        y = self.model_table(ui, r, area, a.max(b) + 6. * k);
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Token usage and cache efficiency", "Токены и эффективность кеша"));
        y += 32. * k;
        let cols = if two { 4 } else { 2 };
        let slot = w / cols as f32;
        for (i, m) in [Metric::Cached, Metric::Written, Metric::Reasoning, Metric::Hit, Metric::Tools, Metric::Waiting, Metric::Agents, Metric::Duration].into_iter().enumerate() {
            let left = x + (i % cols) as f32 * slot;
            let top = y + (i / cols) as f32 * 42. * k;
            ui.label(Rect::new(left, top, slot, 18. * k), metric(m, ru), Style::Caption, p.secondary);
            ui.label(Rect::new(left, top + 18. * k, slot, 20. * k), &display(m, r.total.value(m), ru, false), Style::Control, p.text);
        }
        y += 42. * k * (8 / cols) as f32 + 8. * k;
        let max = r.chart.iter().filter_map(|b| b.totals.tokens).max().unwrap_or(1).max(1);
        let step = w / r.chart.len().max(1) as f32;
        let mut prev = None;
        for (i, b) in r.chart.iter().enumerate() {
            let t = &b.totals;
            let left = x + i as f32 * step;
            let mut bot = y + 61. * k;
            let unknown = t.input.map(|a| a.saturating_sub(t.cache_base.unwrap_or_default()));
            let uncached = t.cache_base.zip(t.cached).map(|(a, b)| a.saturating_sub(b));
            for (v, c) in [(t.cached, p.blue), (uncached, p.green), (unknown, p.secondary), (t.output, p.amber)] {
                let h = v.unwrap_or_default() as f32 / max as f32 * 60. * k;
                bot -= h;
                ui.gfx.dl.rect(Rect::new(left, bot, (step - 1.).max(1.), h), c.alpha(172));
            }
            if let Some(hit) = t.value(Metric::Hit) {
                let pt = (left + step / 2., y + 61. * k - hit as f32 * 0.6 * k);
                if let Some(last) = prev {
                    ui.gfx.dl.polyline(&[last, pt], 1.3 * k, p.text);
                }
                prev = Some(pt);
            } else {
                prev = None;
            }
            if ui.hovered(Rect::new(left, y, step, 62. * k)) {
                self.stats.tooltip = Some(format!("{}\n{}  {}\n{}  {}", b.label, metric(Metric::Tokens, ru), display(Metric::Tokens, t.value(Metric::Tokens), ru, true), metric(Metric::Hit, ru), display(Metric::Hit, t.value(Metric::Hit), ru, true)));
            }
        }
        y += 68. * k;
        let mut legends = vec![(ui.say("Cached", "Кеш"), p.blue), (ui.say("Cache miss", "Вне кеша"), p.green), (ui.say("Output", "Выход"), p.amber), (ui.say("Hit rate", "Попадания"), p.text)];
        if r.total.input > r.total.cache_base {
            legends.push((ui.say("Unknown", "Нет данных"), p.secondary));
        }
        let slot = w / legends.len() as f32;
        for (i, (name, c)) in legends.into_iter().enumerate() {
            ui.label(Rect::new(x + i as f32 * slot, y, slot, 22. * k), name, Style::Caption, c);
        }
        y += 41. * k;
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Projects", "Проекты"));
        y += 32. * k;
        let mut projects = r.projects.iter().collect::<Vec<_>>();
        projects.sort_unstable_by_key(|(_, g)| std::cmp::Reverse(g.totals.turns));
        let n = if self.stats.expanded[1] { projects.len() } else { projects.len().min(8) };
        for (key, g) in projects.iter().take(n) {
            let row = Rect::new(x, y, w, 32. * k);
            y += 32. * k;
            if row.bottom() < area.y || row.y > area.bottom() {
                continue;
            }
            let name = self.stats_name(Dim::Project, key);
            if ui.hovered(row) {
                ui.gfx.dl.round_rect(row, p.hover, 4. * k);
                self.stats.tooltip = Some(format!("{name}\n{} {}  ·  {} {}\n{}", ui.say("Chats", "Чаты"), g.conversations, metric(Metric::Commands, ru), display(Metric::Commands, g.totals.value(Metric::Commands), ru, true), g.dominant));
            }
            let pid = ProjectId(key.parse().unwrap_or_default());
            let art = Rect::new(x + 4. * k, row.y + 8. * k, 16. * k, 16. * k);
            if pid.0 == 0 {
                sidebar::chat_icon(ui, art);
            } else {
                self.icon(ui, pid, art);
            }
            ui.label(Rect::new(x + 28. * k, row.y, w * 0.25, 32. * k), &name, Style::Control, p.text);
            let mut left = x + w * 0.29 + 12. * k;
            for m in [Metric::Completed, Metric::Tokens, Metric::Time, Metric::Commands, Metric::Files, Metric::Added, Metric::Removed] {
                if left + 72. * k > area.right() {
                    break;
                }
                let label = format!(
                    "{} {}",
                    match m {
                        Metric::Added => "+",
                        Metric::Removed => "−",
                        _ => metric(m, ru),
                    },
                    display(m, g.totals.value(m), ru, false)
                );
                let width = ui.measure(&label, Style::Caption) + 17. * k;
                if left + width > area.right() - 20. * k {
                    break;
                }
                ui.label(
                    Rect::new(left, row.y, width, 32. * k),
                    &label,
                    Style::Caption,
                    match m {
                        Metric::Added => p.green,
                        Metric::Removed => p.red,
                        _ => p.secondary,
                    },
                );
                left += width;
            }
            self.surface.put(row, Action::Stats(Op::Filter(Dim::Project, (*key).clone())), Role::Button, &name);
            if let Some(c) = self.chats.values().filter(|c| c.persisted && c.meta.project == pid).max_by_key(|c| c.meta.active_ms) {
                self.surface.button(ui, Rect::new(area.right() - 30. * k, row.y, 28. * k, row.h), Action::Reveal(c.meta.id, None), if pid.0 == 0 { ui.say("Open chat", "Открыть чат") } else { ui.say("Open project", "Открыть проект") }, "↗");
            }
        }
        if projects.len() > 8 {
            self.stats_button(ui, Rect::new(x, y, 125. * k, 26. * k), Op::More(true), if n == projects.len() { ui.say("Show less", "Свернуть") } else { ui.say("Show all", "Показать все") });
            y += 31. * k;
        }
        y += 18. * k;
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Activity calendar", "Календарь активности"));
        y += 36. * k;
        let unit = ((w - 34. * k) / ((r.days.len() + r.weekday).div_ceil(7).max(1) as f32)).clamp(4. * k, 16. * k);
        for (i, label) in if ru { [(0, "Пн"), (2, "Ср"), (4, "Пт")] } else { [(0, "Mo"), (2, "We"), (4, "Fr")] } {
            ui.label(Rect::new(x, y + 21. * k + unit * i as f32, 30. * k, unit), label, Style::Caption, p.secondary);
        }
        let m = self.stats.metric;
        let max = r.days.values().filter_map(|t| t.value(m)).fold(1., f64::max);
        let mut last_month = "";
        let same_month = |a: &str, b: &str| a.get(..7) == b.get(..7);
        let short_first = r.days.keys().next().zip(r.days.keys().nth(12)).is_some_and(|(first, next)| !same_month(first, next));
        let compact = (r.days.len() + r.weekday).div_ceil(7) as f32 * unit + 300. * k < w;
        if compact {
            let left = x + ((r.days.len() + r.weekday).div_ceil(7) as f32 * unit) + 66. * k;
            let days = r.days.values().filter(|t| t.turns > 0).count();
            let peak = r.days.iter().filter_map(|(date, t)| t.value(m).map(|v| (date, v))).max_by(|a, b| a.1.total_cmp(&b.1));
            ui.label(Rect::new(left, y + 18. * k, (area.right() - left).max(0.), 20. * k), ui.say("Active days", "Активные дни"), Style::Caption, p.secondary);
            ui.label(Rect::new(left, y + 40. * k, (area.right() - left).max(0.), 23. * k), &format!("{days} / {}", r.days.len()), Style::Strong, p.text);
            if let Some((date, value)) = peak.filter(|(_, v)| *v > 0.) {
                ui.label(Rect::new(left, y + 76. * k, (area.right() - left).max(0.), 20. * k), &format!("{} · {}", ui.say("Peak", "Максимум"), metric(m, ru)), Style::Caption, p.secondary);
                ui.label(Rect::new(left, y + 98. * k, (area.right() - left).max(0.), 23. * k), &format!("{date}   ·   {}", display(m, Some(value), ru, false)), Style::Control, p.text);
            }
        }
        let mut last_x = x - 45. * k;
        for (i, (date, t)) in r.days.iter().enumerate() {
            let i = i + r.weekday;
            let left = x + 32. * k + (i / 7) as f32 * unit;
            let top = y + 21. * k + (i % 7) as f32 * unit;
            if left + unit > area.right() {
                break;
            }
            let month = date.get(5..7).unwrap_or("");
            if month != last_month {
                let names = if ru { ["Янв", "Фев", "Мар", "Апр", "Май", "Июн", "Июл", "Авг", "Сен", "Окт", "Ноя", "Дек"] } else { ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] };
                if left - last_x >= 34. * k && (!last_month.is_empty() || !short_first) {
                    last_x = left;
                    ui.label(Rect::new(left, y, 33. * k, 18. * k), names.get(month.parse::<usize>().unwrap_or_default().saturating_sub(1)).copied().unwrap_or(month), Style::Caption, p.secondary);
                }
                last_month = month;
            }
            let cell = Rect::new(left, top, unit - 2. * k, unit - 2. * k);
            let v = t.value(m);
            ui.gfx.dl.round_rect(cell, v.map_or(p.track, |v| p.blue.alpha((45. + 210. * (v / max).sqrt()) as u8)), 2. * k);
            if ui.hovered(cell) {
                let mut tip = date.clone();
                let mut metrics = vec![m];
                for extra in [Metric::Prompts, Metric::Tokens, Metric::Time] {
                    if m != extra {
                        metrics.push(extra);
                    }
                }
                for item in metrics {
                    tip.push_str(&format!("\n{}   {}", metric(item, ru), display(item, t.value(item), ru, true)));
                }
                self.stats.tooltip = Some(tip);
            }
            if let Some(node) = self.surface.put(cell, Action::Stats(Op::Date(Period::Custom(date.clone(), date.clone()))), Role::Button, date) {
                for part in [" · ", metric(m, ru), " ", &display(m, v, ru, true)] {
                    node.name.push_str(part);
                }
            }
        }
        y += unit * 7. + 43. * k;
        self.stats_heading(ui, Rect::new(x, y, w - 144. * k, 30. * k), ui.say("Turn history", "История ходов"));
        let page = self.stats.query.page;
        if page > 0 {
            self.stats_button(ui, Rect::new(area.right() - 128. * k, y, 28. * k, 28. * k), Op::Page(-1), "‹");
        }
        let last = (r.total.turns as usize).div_ceil(PAGE);
        paint::center(ui, Rect::new(area.right() - 100. * k, y, 70. * k, 28. * k), &format!("{} / {}", page + 1, last), Style::Caption, p.secondary);
        if page + 1 < last {
            self.stats_button(ui, Rect::new(area.right() - 30. * k, y, 28. * k, 28. * k), Op::Page(1), "›");
        }
        y += 36. * k;
        for (i, e) in r.history.iter().enumerate() {
            let row = Rect::new(x, y, w, 36. * k);
            y += 36. * k;
            if row.bottom() < area.y || row.y > area.bottom() {
                continue;
            }
            let name = self.stats_name(Dim::Conversation, &e.session.to_string());
            let project = self.stats_name(Dim::Project, &e.project.to_string());
            let status = self.stats_name(Dim::Status, &e.status);
            let text = format!("{}   ·   {}   ·   {}", e.date.get(..16).unwrap_or(&e.date), project, name);
            if ui.hovered(row) {
                ui.gfx.dl.round_rect(row, p.hover, 4. * k);
                self.stats.tooltip = Some(format!("{text}\n{}   ·   {}   ·   {}   ·   {status}", e.provider.label(), e.summary.model.as_deref().unwrap_or("—"), e.environment));
            }
            let label = if two { w * 0.45 } else { w - 95. * k };
            ui.gfx.dl.circle(
                Rect::new(x + 3. * k, row.y + 15. * k, 6. * k, 6. * k),
                match e.status.as_str() {
                    "completed" => p.green,
                    "failed" => p.red,
                    _ => p.decoration,
                },
            );
            ui.label(Rect::new(x + 16. * k, row.y, label - 17. * k, row.h), &text, Style::Control, p.text);
            if two {
                ui.label(Rect::new(x + label, row.y, w * 0.23, row.h), e.summary.model.as_deref().unwrap_or(e.provider.label()), Style::Caption, p.secondary);
                ui.label(Rect::new(x + w * 0.7, row.y, w * 0.17, row.h), &display(Metric::Tokens, e.summary.usage.and_then(|u| u.token_count()).map(|n| n as f64), ru, false), Style::Caption, p.secondary);
            }
            self.surface.put(row, Action::Reveal(SessionId(e.session), Some(BlockId(e.block))), Role::Button, &name);
            if e.activity_known {
                self.stats_button(ui, Rect::new(area.right() - 84. * k, row.y + 3. * k, 80. * k, 28. * k), Op::Detail(i), ui.say("Metrics", "Метрики"));
            }
        }
        y
    }
}
