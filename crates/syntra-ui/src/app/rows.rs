use super::*;
use super::paint::center;

impl Popup {
    pub(super) fn row_index(&self, index: usize) -> usize {
        self.entries.iter().take(index + 1).filter(|i| !matches!(i.decor, Decor::Stop)).count().saturating_sub(1)
    }
}

pub(super) fn refresh<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, check: Option<quota::Check>) {
    let k = ui.scale;
    let x = r.x + r.w / 2.;
    let y = r.y + r.h / 2.;
    let p = ui.palette;
    let (angle, color) = match check {
        Some(quota::Check::Done(since)) => {
            let elapsed = ui.now.saturating_duration_since(since);
            let t = if ui.animate { (elapsed.as_secs_f32() / 0.14).min(1.) } else { 1. };
            if t < 1. {
                ui.animate()
            } else {
                ui.wake_in(Duration::from_millis(1200).saturating_sub(elapsed))
            }
            let size = (10. + 6. * t) * k;
            ui.gfx.dl.check(Rect::new(x - size / 2., y - size / 2., size, size), p.green);
            return;
        }
        Some(quota::Check::Pending(_, since)) => {
            let elapsed = ui.now.saturating_duration_since(since);
            if !ui.animate {
                ui.wake_in(Duration::from_secs(16).saturating_sub(elapsed));
                center(ui, r, "…", Style::Strong, p.accent);
                return;
            }
            ui.animate();
            (elapsed.as_secs_f32() * 8., p.accent)
        }
        Some(quota::Check::Failed | quota::Check::Cooldown(_)) => (0., p.amber),
        None => (0., p.secondary),
    };
    let arc: [_; 23] = std::array::from_fn(|i| {
        let (s, c) = (angle + 0.2 + i as f32 * 0.24).sin_cos();
        (x + c * 5.5 * k, y + s * 5.5 * k)
    });
    ui.gfx.dl.polyline(&arc, 1.35 * k, color);
    let (s, c) = angle.sin_cos();
    ui.gfx.dl.polyline(&[(5., -7.), (5., -3.), (1., -3.)].map(|(a, b)| (x + (a * c - b * s) * k, y + (a * s + b * c) * k)), 1.35 * k, color);
}

impl Surface {
    pub(super) fn row<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, mut r: Rect, item: &Item, selected: bool, check: Option<quota::Check>) -> bool {
        let k = ui.scale;
        let l = Lang(ui.russian);
        let p = ui.palette;
        let enabled = item.action != Action::Disabled;
        let hot = |r: Rect, ui: &mut Ui<'_, B>| {
            if enabled && (selected || ui.hovered(r)) {
                ui.gfx.dl.round_rect(r.inset(0., k), if ui.hovered(r) { p.pressed } else { p.hover }, 6. * k)
            }
        };
        let name = item.name.as_str();
        let mut role = if enabled { Role::MenuItem } else { Role::Text };
        match &item.decor {
            Decor::Fold(_, _) => return false,
            Decor::Plain if matches!(item.action, Action::Open(Panel::Workers(..))) => {
                hot(r, ui);
                let open = matches!(item.action, Action::Open(Panel::Workers(_, None)));
                ui.gfx.dl.chevron((r.x + 13. * k, r.y + r.h / 2.), 8. * k, if open { 90. } else { 0. }, 1.3 * k, p.secondary);
                ui.label(Rect::new(r.x + 26. * k, r.y, r.w - 32. * k, r.h), name, Style::Control, p.secondary);
            }
            Decor::Plain | Decor::InstallRadio | Decor::InstallCommand | Decor::ProviderStatus(_) => return false,
            Decor::Process(resources) => process_usage::row(ui, r, name, *resources, item.value.is_none(), item.indent),
            Decor::Header(title) | Decor::Usage(_, title) => {
                let icon = matches!(item.decor, Decor::Usage(..));
                let width = if icon {
                    30. * k
                } else if name.is_empty() {
                    0.
                } else {
                    (ui.measure(name, Style::Caption) + 16. * k).min(r.w * 0.56)
                };
                let mut title_rect = Rect::new(r.x + 10. * k, r.y, r.w - width - 14. * k, r.h);
                if let Decor::Usage(provider, _) = &item.decor {
                    ui.gfx.dl.round_rect(r.inset(3. * k, 2. * k), p.sidebar, 6. * k);
                    composer::provider(ui, *provider, title_rect.x + 7. * k, r.y + r.h / 2.);
                    title_rect.x += 22. * k;
                    title_rect.w -= 22. * k;
                }
                let destructive = matches!(item.action, Action::Open(Panel::Confirm(..)));
                let style = if destructive || icon { Style::Strong } else { Style::Control };
                let compact = middle(ui, title, title_rect.w, style);
                ui.label(title_rect, &compact, style, p.text);
                self.put(title_rect, Action::Disabled, Role::Heading, title);
                if width == 0. {
                    return true;
                }
                r = Rect::new(r.right() - width, r.y, width, r.h);
                if destructive && (selected || ui.hovered(r)) {
                    ui.gfx.dl.round_rect(r.inset(0., 3. * k), p.red.alpha(if ui.hovered(r) { 36 } else { 22 }), 6. * k);
                    if selected {
                        ui.gfx.dl.outline(r.inset(0., 3. * k), p.red.alpha(150), 6. * k, k);
                    }
                } else {
                    hot(r, ui);
                }
                if icon {
                    if enabled {
                        refresh(ui, r, check)
                    }
                } else {
                    let color = if !enabled {
                        p.secondary
                    } else if matches!(item.action, Action::RefreshGroup(_)) {
                        p.blue
                    } else {
                        p.red
                    };
                    center(ui, r, name, Style::Caption, color)
                }
            }
            Decor::Meter { window, reading, reset } => {
                let mut t = r.inset(10. * k, 0.);
                if let Action::QuotaReminder(_, enable) = &item.action {
                    hot(r, ui);
                    let icon = Rect::new(t.right() - 18. * k, t.y, 18. * k, t.h);
                    t.w = (t.w - 24. * k).max(0.);
                    center(ui, icon, if *enable { "◷" } else { "✓" }, Style::Control, if *enable { p.secondary } else { p.accent });
                }
                let reset_w = (ui.measure(&format!("{} 00.00 00:00", l.t(L::Resets)), Style::Caption) + 6. * k).min(t.w * 0.38);
                let full = t.w > 440. * k * ui.text_scale;
                let used_w = (ui.measure("◷100%", Style::Caption) + 14. * k).min(t.w * 0.22);
                let left_w = if full { ui.measure(&format!("100% {}", l.t(L::Left)), Style::Caption) + 10. * k } else { 0. };
                let window_w = (t.w * 0.22).min(100. * k);
                let bar_x = t.x + window_w;
                let bar_w = (t.w - window_w - used_w - left_w - reset_w).max(0.);
                let value = quota::percent(l, *reading);
                if let Reading::Percent { used, .. } = reading {
                    if full {
                        let remaining = format!("{:.0}% {}", 100. - used, l.t(L::Left));
                        center(ui, Rect::new(t.right() - reset_w - left_w, t.y, left_w, t.h), &remaining, Style::Caption, p.secondary);
                    }
                }
                ui.label(Rect::new(t.x, t.y, window_w - 4. * k, t.h), window, Style::Control, p.text);
                quota::bar(ui, Rect::new(bar_x, t.y + t.h / 2. - 2.5 * k, bar_w, 5. * k), *reading);
                center(ui, Rect::new(bar_x + bar_w, t.y, used_w, t.h), &value, Style::Caption, p.text);
                let rw = ui.measure(reset, Style::Caption).min(reset_w);
                ui.label(Rect::new(t.right() - rw, t.y, rw + 1., t.h), reset, Style::Caption, p.secondary);
            }
            Decor::Footnote if matches!(item.action, Action::PinQuota(_)) => {
                let area = r.inset(10. * k, 0.);
                let value = item.value.as_deref().unwrap_or_default();
                let width = (ui.measure(value, Style::Caption) + 8. * k).min(area.w * 0.55);
                let status = Rect::new(area.x, area.y, area.w - width - 6. * k, area.h);
                ui.label(status, name, Style::Caption, p.secondary);
                self.put(status, Action::Disabled, Role::Text, name);
                r = Rect::new(area.right() - width, area.y, width, area.h);
                hot(r, ui);
                center(ui, r, value, Style::Caption, p.blue);
                if let Some(node) = self.put(r, item.action.clone(), Role::MenuItem, value) {
                    node.selected = Some(selected);
                    node.help = Some(item.detail.clone());
                    node.show_help = item.tip;
                }
                return true;
            }
            Decor::Footnote => {
                ui.label(r.inset(10. * k, 0.), name, Style::Caption, p.secondary);
            }
            Decor::Change { additions, deletions, binary, status } => {
                hot(r, ui);
                let area = r.inset(10. * k, 0.);
                let cell = (78. * k * ui.text_scale).min(area.w * 0.21);
                let gutter = (30. * k).min(area.w * 0.1);
                let text = Rect::new(area.x + gutter, area.y, (area.w - 2. * cell - 2. * gutter).max(0.), area.h);
                let path = middle(ui, name, text.w, Style::Control);
                ui.label(text, &path, Style::Control, if enabled { p.text } else { p.secondary });
                ui.label(Rect::new(area.x, area.y, gutter, area.h), status, Style::Code, p.secondary);
                if *binary {
                    center(ui, Rect::new(text.right(), r.y, 2. * cell, r.h), ui.say("Binary", "Двоичный"), Style::Caption, p.secondary);
                } else {
                    for (i, value, color) in [(0., format!("+{additions}"), p.green), (1., format!("−{deletions}"), p.red)] {
                        let width = (ui.signed_width(&value) + k).min(cell);
                        ui.signed_count(Rect::new(text.right() + (i + 1.) * cell - width, r.y, width, r.h), &value, color);
                    }
                }
                if enabled {
                    ui.gfx.dl.chevron((area.right() - 7. * k, area.y + area.h / 2.), 7. * k, 0., 1.3 * k, p.secondary);
                }
            }
            Decor::DiffLine => {
                let color = match name.as_bytes().first() {
                    Some(b'+') => p.green,
                    Some(b'-') => p.red,
                    _ => p.secondary,
                };
                if color != p.secondary {
                    ui.gfx.dl.rect(r, color.alpha(16));
                }
                hot(r, ui);
                let area = r.inset(10. * k, 0.);
                let label = middle(ui, name, area.w, Style::Code);
                ui.label(area, &label, Style::Code, if enabled || item.detail.is_empty() { color } else { p.decoration });
            }
            Decor::Worker { .. } => {
                self.worker_row(ui, r, item, selected, None);
                return true;
            }
            Decor::Stop => {
                r = Rect::new(r.right() - 30. * k, r.y, 30. * k, r.h);
                r = r.inset(0., (r.h - 30. * k) / 2.);
                if selected || ui.hovered(r) {
                    ui.gfx.dl.round_rect(r, p.red.alpha(32), 6. * k);
                }
                ui.gfx.dl.outline(r.inset(8. * k, 8. * k), p.red, 4. * k, 1.3 * k);
                ui.gfx.dl.round_rect(r.inset(12. * k, 12. * k), p.red, k);
            }
            Decor::Heading => {
                role = Role::Heading;
                ui.label(r.inset(10. * k, 0.), name, Style::Strong, p.text);
            }
            Decor::Metric => {
                hot(r, ui);
                let area = r.inset(10. * k, 0.);
                let value = item.value.as_deref().unwrap_or_default();
                let width = ui.change_width(value, Style::Code).ceil().min(area.w * 0.66);
                let label = Rect::new(area.x, area.y, (area.w - width - 8. * k).max(0.), area.h);
                let text = middle(ui, name, label.w, Style::Control);
                ui.change_label(label, &text, Style::Control, p.secondary);
                let right = Rect::new(area.right() - width, area.y, width + 1., area.h);
                let text = middle(ui, value, right.w, Style::Code);
                ui.change_label(right, &text, Style::Code, p.text);
            }
            Decor::Diagnostic | Decor::Command => {
                hot(r, ui);
                let command = matches!(item.decor, Decor::Command);
                let t = r.inset(10. * k, 0.);
                let value = item.value.as_deref().unwrap_or_default();
                let width = if command { (ui.measure(value, Style::Caption) + 10. * k).min(t.w * 0.33) } else { (t.w * 0.69).min(ui.measure(value, Style::Control) + k) };
                let left = Rect::new(t.x, t.y, t.w - width - 8. * k, t.h);
                let right = Rect::new(t.right() - width, t.y, width, t.h);
                if let Some(at) = name.find(" --prefix ").filter(|_| command && left.h >= 2. * ui.line_height(Style::Code) && ui.measure(name, Style::Code) > left.w) {
                    let line = Rect::new(left.x, left.y, left.w, left.h / 2.);
                    let install = middle(ui, &name[..at], line.w, Style::Code);
                    let prefix = middle(ui, &name[at + 1..], line.w, Style::Code);
                    ui.label(line, &install, Style::Code, p.secondary);
                    ui.label(Rect::new(line.x, line.bottom(), line.w, line.h), &prefix, Style::Code, p.secondary);
                } else {
                    ui.label(left, name, if command { Style::Code } else { Style::Control }, if command { p.secondary } else { p.text });
                }
                let style = if command { Style::Caption } else { Style::Control };
                let text = middle(ui, value, width, style);
                ui.label(right, &text, style, if command { p.blue } else { p.secondary });
            }
        }
        if let Some(n) = self.put(r, item.action.clone(), role, name) {
            if enabled {
                n.selected = Some(selected)
            }
            n.value.clone_from(&item.value);
            if !item.detail.is_empty() && item.detail != item.name {
                n.help = Some(item.detail.clone());
                n.show_help = item.tip;
            }
            if !n.show_help && ui.hovered(r) && ui.measure(name, Style::Control) > r.w - 20. * k {
                n.show_help = true;
                n.help = Some(name.to_string());
            }
        }
        true
    }
}

pub(super) fn middle<'a, B: TextBackend>(ui: &mut Ui<'_, B>, s: &'a str, width: f32, style: Style) -> std::borrow::Cow<'a, str> {
    use unicode_segmentation::UnicodeSegmentation;
    if ui.measure(s, style) <= width {
        return s.into();
    }
    let mut lo = 0;
    let mut hi = s.graphemes(true).take(256).count();
    let shortened = |n: usize| {
        let left = s.grapheme_indices(true).nth(n / 2).map_or(0, |(at, _)| at);
        let right = s.grapheme_indices(true).rev().nth(n.div_ceil(2)).map_or(s.len(), |(at, g)| at + g.len());
        format!("{}…{}", &s[..left], &s[right..])
    };
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if ui.measure(&shortened(mid), style) <= width {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    shortened(lo).into()
}
