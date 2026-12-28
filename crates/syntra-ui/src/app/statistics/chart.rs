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
impl App {
    pub(super) fn stats_chart<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, x: f32, mut y: f32, w: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let metric_id = self.stats.metric;
        let dim = self.stats.query.group;
        let kind = self.stats.chart_type;
        let stacked = matches!(kind, 2 | 4);
        let mut left = x;
        for (label, m) in [(metric(metric_id, ru), Menu::Metric), (dimension(dim, ru), Menu::Group), (interval(r.interval, ru), Menu::Interval), (chart_name(kind, ru), Menu::Chart)] {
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
        for i in 0..=4 {
            let t = i as f32 * 0.25;
            let top = plot.bottom() - plot.h * t;
            ui.gfx.dl.rect(Rect::new(plot.x, top, plot.w, k), p.border);
            let text = display(metric_id, Some(high * t as f64), ru, false);
            ui.label(Rect::new(x, top - 10. * k, 83. * k, 20. * k), &text, Style::Caption, p.secondary);
        }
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
                    if let Some((lx, ly, lb)) = last {
                        if kind > 0 {
                            let pixels = step.ceil() as usize;
                            for a in 0..pixels {
                                let t = a as f32 / step;
                                let up = ly + (top - ly) * t;
                                let down = lb + (base - lb) * t;
                                ui.gfx.dl.rect(Rect::new(lx + a as f32, up, 1., down - up), color.alpha(47));
                            }
                        }
                        ui.gfx.dl.polyline(&[(lx, ly), (cx, top)], 1.65 * k, color);
                    }
                    if step >= 6. * k || last.is_none() {
                        ui.gfx.dl.circle(Rect::new(cx - 2. * k, top - 2. * k, 4. * k, 4. * k), color);
                    }
                    last = Some((cx, top, base));
                }
                if stacked {
                    stack[i] += h;
                }
            }
        }
        let every = ((92. * k / step).ceil() as usize).max(1);
        for (i, b) in r.chart.iter().enumerate().step_by(every) {
            let s = match r.interval {
                Interval::Hour => b.label.get(6..11),
                Interval::Month => Some(b.label.as_str()),
                _ => b.label.get(5..),
            }
            .unwrap_or(&b.label);
            paint::center(ui, Rect::new((tick(i) - 38. * k).min(x + w - 76. * k), plot.bottom() + 6. * k, 76. * k, 24. * k), s, Style::Caption, p.secondary);
        }
        if let Some((px, _)) = ui.pointer.filter(|(px, py)| plot.contains(*px, *py)) {
            let i = (((px - plot.x) / step) as usize).min(r.chart.len().saturating_sub(1));
            if let Some(b) = r.chart.get(i) {
                let mut text = b.label.clone();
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
}
