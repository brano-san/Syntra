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
pub(super) fn number<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, text: &str, color: Color) {
    let shift = (r.w - ui.measure(text, Style::Control) - 6. * ui.scale).max(0.);
    ui.label(Rect::new(r.x + shift, r.y, r.w - shift, r.h), text, Style::Control, color);
}

fn project_metrics(g: &Group) -> [Option<f64>; 8] {
    let t = &g.totals;
    [t.value(Metric::Completed), t.value(Metric::Tokens), t.value(Metric::Time), t.value(Metric::Commands), t.value(Metric::Files), t.value(Metric::Added), t.value(Metric::Removed), Some(g.conversations as f64)]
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
            ui.gfx.dl.round_rect(Rect::new(track.x, track.y, bar * fraction as f32, track.h), chart::tint(r, d, key, p), 3. * k);
            if total > 0. && value.is_some() {
                number(ui, Rect::new(track.right(), pos, 50. * k, row.h), &format!("{:.0}%", 100. * fraction), p.secondary);
            }
            number(ui, Rect::new(track.right() + 50. * k, pos, 75. * k, row.h), &display(metric_id, value, ru, false), p.text);
            self.surface.put(row, Action::Stats(Op::Filter(d, key.into())), Role::Button, &name);
            pos += 27. * k;
        }
        pos
    }

    pub(super) fn stats_table<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32, projects: bool) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let x = area.x;
        let w = area.w;
        let id = usize::from(projects);
        let mut items = if projects { &r.projects } else { &r.models }.iter().collect::<Vec<_>>();
        let names = if projects {
            if ru {
                vec!["Завершено", "Токены", "Агенты", "Команды", "Файлы", "+ строк", "− строк", "Чаты"]
            } else {
                vec!["Completed", "Tokens", "Agent time", "Commands", "Files", "+ lines", "− lines", "Chats"]
            }
        } else {
            columns(ru).to_vec()
        };
        let fields = names.into_iter().enumerate().filter(|(i, _)| projects || !self.stats.columns.contains(i)).collect::<Vec<_>>();
        let name_w = (w * 0.32).min(if self.stats.query.split_models && !projects { 335. } else { 248. } * k).max((124. * k).min(w * 0.52));
        let cell = ((w - name_w) / fields.len().max(1) as f32).clamp(99. * k, 142. * k);
        let max = (99. * k * fields.len() as f32 + name_w - w).max(0.);
        self.stats.pan_max[id] = max;
        self.stats.pan[id] = self.stats.pan[id].min(max);
        let title = if projects { ui.say("Projects", "Проекты") } else { ui.say("Model comparison", "Сравнение моделей") };
        let needed = ui.measure(title, Style::Strong) + if projects { 80. } else { 320. } * k;
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), title);
        if w < needed {
            y += 32. * k;
        }
        let mut right = area.right();
        if !projects {
            self.stats_button(ui, Rect::new(right - 116. * k, y, 116. * k, 30. * k), Op::Menu(Menu::Columns), ui.say("Columns", "Столбцы"));
            right -= 122. * k;
            self.stats_button(ui, Rect::new(right - 118. * k, y, 118. * k, 30. * k), Op::Variants, if self.stats.query.split_models { ui.say("Join variants", "Объединить") } else { ui.say("Effort + Fast", "Усилие + Fast") });
            right -= 124. * k;
        }
        if max > 0. {
            if right < x + 62. * k {
                right = area.right();
                y += 32. * k;
            }
            self.stats_button(ui, Rect::new(right - 62. * k, y, 28. * k, 28. * k), Op::Pan(id, -1), "‹");
            self.stats_button(ui, Rect::new(right - 28. * k, y, 28. * k, 28. * k), Op::Pan(id, 1), "›");
        }
        let (sort, asc) = if projects { (self.stats.project_sort, self.stats.project_asc) } else { (self.stats.sort, self.stats.ascending) };
        let value = |g: &Group, i| if projects { project_metrics(g)[i] } else { metrics(g)[i] };
        items.sort_by(|a, b| {
            let (aa, bb) = (value(a.1, sort), value(b.1, sort));
            match (aa, bb) {
                (Some(a), Some(b)) => {
                    if asc {
                        a.total_cmp(&b)
                    } else {
                        b.total_cmp(&a)
                    }
                }
                _ => bb.is_some().cmp(&aa.is_some()),
            }
        });
        y += 35. * k;
        let n = if self.stats.expanded[id] { items.len() } else { items.len().min(7) };
        let h = 32. * k;
        let bottom = y + (n + 1) as f32 * h;
        self.stats.tables[id] = Rect::new(x, y, w, bottom - y);
        let fixed = y.max(area.y).min((bottom - 2. * h).max(y));
        for j in (1..=n).chain(std::iter::once(0)) {
            let top = if j == 0 { fixed } else { y + j as f32 * h };
            if top + h < area.y || top > area.bottom() {
                continue;
            }
            let row = Rect::new(x, top, w, h);
            let item = j.checked_sub(1).map(|i| items[i]);
            let label = if let Some((key, g)) = item {
                if ui.hovered(row) {
                    ui.gfx.dl.rect(row, p.hover);
                }
                if projects {
                    let name = self.stats_name(Dim::Project, key);
                    let pid = ProjectId(key.parse().unwrap_or_default());
                    let art = Rect::new(x + 4. * k, top + 8. * k, 16. * k, 16. * k);
                    if pid.0 == 0 {
                        sidebar::chat_icon(ui, art);
                    } else {
                        self.icon(ui, pid, art);
                    }
                    if ui.hovered(row) {
                        self.stats.tooltip = Some(format!("{name}\n{} {}  ·  {}", ui.say("Chats", "Чаты"), g.conversations, g.dominant));
                    }
                    self.surface.put(row, Action::Stats(Op::Filter(Dim::Project, key.clone())), Role::Button, &name);
                    if let Some(c) = self.chats.values().filter(|c| c.persisted && c.meta.project == pid).max_by_key(|c| c.meta.active_ms) {
                        self.surface.button(ui, Rect::new(x + name_w - 30. * k, top, 28. * k, h), Action::Reveal(c.meta.id, None), ui.say("Open chat", "Открыть чат"), "↗");
                    }
                    name
                } else {
                    let name = key.replacen(" / —", &format!(" / {}", self.stats_name(Dim::Model, "")), 1);
                    if ui.hovered(row) {
                        self.stats.tooltip = Some(name.clone());
                    }
                    name
                }
            } else {
                ui.gfx.dl.rect(row, p.input);
                self.surface.put(row, Action::Disabled, Role::Heading, if projects { ui.say("Projects", "Проекты") } else { ui.say("Models", "Модели") });
                if ui.hovered(row) {
                    self.stats.tooltip = None;
                }
                if projects {
                    ui.say("Project", "Проект")
                } else if name_w < 150. * k {
                    dimension(Dim::Model, ru)
                } else {
                    ui.say("Provider / model", "Провайдер / модель")
                }
                .to_string()
            };
            let inset = if projects && j > 0 { 26. } else { 5. } * k;
            ui.label(Rect::new(x + inset, top, (name_w - inset * 2.).max(0.), h), &label, Style::Control, p.text);
            let clip = overlap(Rect::new(x + name_w, top, w - name_w, h), area);
            self.surface.clip(Some(clip));
            let first = ui.gfx.dl.instances.len();
            for (col, &(idx, title)) in fields.iter().enumerate() {
                let left = x + name_w + col as f32 * cell - self.stats.pan[id];
                if left + cell <= clip.x || left >= clip.right() {
                    continue;
                }
                let rect = Rect::new(left, top, cell, h);
                if let Some((_, g)) = item {
                    let m = if projects {
                        if idx == 2 {
                            Metric::Time
                        } else {
                            Metric::Tokens
                        }
                    } else {
                        column_metric(idx)
                    };
                    let v = value(g, idx);
                    let color = match (projects, idx) {
                        (true, 5) => p.green,
                        (true, 6) => p.red,
                        _ => p.text,
                    };
                    number(ui, rect, &display(m, v, ru, false), color);
                    if ui.hovered(rect) && ui.hovered(clip) {
                        self.stats.tooltip = Some(format!("{label}\n{title}   {}", display(m, v, ru, true)));
                    }
                } else {
                    let text = if sort == idx { format!("{title} {}", if asc { "↑" } else { "↓" }) } else { title.into() };
                    number(ui, rect, &text, if sort == idx { p.text } else { p.secondary });
                    let action = Action::Stats(if projects { Op::ProjectSort(idx) } else { Op::Sort(idx) });
                    if self.focused.as_ref() == Some(&action) {
                        ui.gfx.dl.outline(rect, p.focus, 4. * k, k);
                    }
                    self.surface.put(rect, action, Role::Button, title);
                }
            }
            ui.gfx.dl.confine(first, clip);
            self.surface.clip(Some(area));
            ui.gfx.dl.rect(Rect::new(x, top + h - k, w, k), p.border);
        }
        if max > 0. {
            self.stats.tracks[id] = Rect::new(x + name_w, bottom, w - name_w, 14. * k);
            self.stats.paint_bar(ui, id + 1);
        }
        y = bottom + if max > 0. || items.len() > 7 { 16. * k } else { 0. };
        if items.len() > 7 {
            self.stats_button(ui, Rect::new(x, y, 126. * k, 26. * k), Op::More(projects), if n == items.len() { ui.say("Show less", "Свернуть") } else { ui.say("Show all", "Показать все") });
            y += 32. * k;
        }
        y
    }

    pub(super) fn stats_distribution<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, y: f32) -> f32 {
        let k = ui.scale;
        let (x, w) = (area.x, area.w);
        let two = self.stats.area.w >= 800. * k;
        let col = if two { (w - 30. * k) / 2. } else { w };
        let a = self.distribution(ui, r, Dim::Provider, x, y, col);
        let b = self.distribution(ui, r, Dim::Model, if two { x + col + 30. * k } else { x }, if two { y } else { a + 16. * k }, col);
        a.max(b)
    }
    pub(super) fn stats_tokens<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let (x, w) = (area.x, area.w);
        let two = self.stats.area.w >= 800. * k;
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Tokens and cache", "Токены и кеш"));
        y += 30. * k;
        let fields = [
            (metric(Metric::Cached, ru), Metric::Cached, r.total.value(Metric::Cached)),
            (metric(Metric::Written, ru), Metric::Written, r.total.value(Metric::Written)),
            (ui.say("Cache misses", "Мимо кеша"), Metric::Input, chart::volumes(&r.total)[1].map(|n| n as f64)),
            (metric(Metric::Output, ru), Metric::Output, r.total.value(Metric::Output)),
            (metric(Metric::Reasoning, ru), Metric::Reasoning, r.total.value(Metric::Reasoning)),
        ];
        let cols = if two { 5 } else { 2 };
        let slot = w / cols as f32;
        for (i, (label, m, v)) in fields.into_iter().enumerate() {
            let left = x + (i % cols) as f32 * slot;
            let top = y + (i / cols) as f32 * 53. * k;
            ui.label(Rect::new(left, top, slot, 20. * k), label, Style::Control, p.secondary);
            Self::stats_type(ui, Rect::new(left, top + 20. * k, slot, 26. * k), &display(m, v, ru, false), true);
            let definition = [
                ui.say("Input tokens read from cache.", "Входные токены, прочитанные из кеша."),
                ui.say("Tokens written to cache. May overlap input.", "Записанные в кеш токены. Могут входить во входные."),
                ui.say("Known cache inputs minus cached reads.", "Вход с данными о кеше за вычетом чтений."),
                ui.say("Generated tokens. May include reasoning.", "Созданные токены. Могут включать рассуждения."),
                ui.say("Reasoning tokens reported by the provider.", "Токены рассуждений по данным провайдера."),
            ][i];
            self.token_info(ui, Rect::new(left, top, slot, 46. * k), i, label, format!("{label}   {}\n{definition}", display(m, v, ru, true)));
        }
        y += 53. * k * fields.len().div_ceil(cols) as f32;
        self.stats_cache(ui, r, area, y + 8. * k)
    }

    pub(super) fn stats_activity<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let (x, w) = (area.x, area.w);
        let two = self.stats.area.w >= 800. * k;
        self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Activity per turn", "Активность за ход"));
        y += 30. * k;
        let cols = if two { 4 } else { 2 };
        let slot = w / cols as f32;
        for (i, m) in [Metric::Tools, Metric::Waiting, Metric::Agents, Metric::Duration].into_iter().enumerate() {
            let left = x + (i % cols) as f32 * slot;
            let top = y + (i / cols) as f32 * 53. * k;
            ui.label(Rect::new(left, top, slot, 20. * k), metric(m, ru), Style::Control, p.secondary);
            Self::stats_type(ui, Rect::new(left, top + 20. * k, slot, 26. * k), &display(m, r.total.value(m), ru, false), true);
        }
        y + 53. * k * (4 / cols) as f32
    }
}
