use super::*;

fn cpu(resources: Resources) -> String {
    resources.cpu_percent.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

fn memory(resources: Resources, ru: bool) -> String {
    match resources.ram_mb {
        None => "—".into(),
        Some(mb) if mb < 10_000 => format!("{mb} {}", if ru { "МБ" } else { "MB" }),
        Some(mb) => format!("{:.1} {}", mb as f64 / 1000., if ru { "ГБ" } else { "GB" }),
    }
}

fn description(resources: Resources, ru: bool) -> String {
    format!("CPU {}   RAM {}", cpu(resources), memory(resources, ru))
}

fn status(usage: Option<&ProcessUsage>, ru: bool) -> Option<&'static str> {
    match usage {
        None => Some(if ru { "Собираем данные…" } else { "Measuring…" }),
        Some(data) if data.total == Resources::default() => Some(if ru { "Данные недоступны" } else { "Measurements unavailable" }),
        Some(data) if data.total.cpu_percent.is_none() => Some(if ru { "CPU пока недоступен" } else { "CPU not yet available" }),
        Some(data) if data.partial => Some(if ru { "Учтены не все данные" } else { "Partial measurements" }),
        _ => None,
    }
}

impl App {
    pub fn set_process_usage(&mut self, usage: Option<ProcessUsage>) {
        self.process_usage = usage;
    }

    pub fn show_process_usage(&self) -> bool {
        self.settings.show_process_usage
    }

    pub(super) fn process_toolbar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, width: f32, bar: f32) -> f32 {
        if self.held.is_some() || !self.show_process_usage() || self.gallery.visible() {
            return width;
        }
        let (k, p, ru) = (ui.scale, ui.palette, ui.russian);
        let full = ui.measure("CPU 100%   RAM 9999 MB", Style::Code).ceil() + 22. * k;
        let compact = width - full < 530. * k || ui.line_height(Style::Code) > bar - 4. * k;
        let slot = if compact { 36. * k } else { full };
        let r = Rect::new(width - slot + 2. * k, 3. * k, slot - 6. * k, bar - 6. * k);
        let open = self.popup.as_ref().is_some_and(|p| p.kind == Panel::ProcessUsage);
        let usage = self.process_usage.as_ref();
        let total = usage.map(|data| data.total).unwrap_or_default();
        let label = description(total, ru);
        let title = self.lang().t(L::ProcessUsage);
        let mut help = format!("{title}\n{label}");
        if let Some(message) = status(usage, ru) {
            help.push('\n');
            help.push_str(message);
        }
        if open {
            ui.gfx.dl.round_rect(r, p.pressed, 6. * k);
        } else if let Some(color) = self.surface.feedback.hover(ui, r, ui.hovered(r)) {
            ui.gfx.dl.round_rect(r, color, 6. * k);
        }
        ui.gfx.dl.outline(r, p.border, 6. * k, k);
        let ink = if ui.hovered(r) || open { p.text } else { p.secondary };
        if compact {
            let pt = |(x, y): (f32, f32)| (r.x + r.w / 2. + x * k, r.y + r.h / 2. + y * k);
            ui.gfx.dl.polyline(&[(-9., 0.), (-5., 0.), (-2., -7.), (2., 7.), (5., 0.), (9., 0.)].map(pt), 1.6 * k, ink);
        } else {
            let line = format!("CPU {:>4}   RAM {:>7}", cpu(total), memory(total, ru));
            paint::center(ui, r, &line, Style::Code, ink);
        }
        if usage.is_some_and(|data| data.partial && data.total.cpu_percent.is_some()) {
            ui.gfx.dl.circle(Rect::new(r.right() - 5. * k, r.y + 3. * k, 4. * k, 4. * k), p.amber);
        }
        if let Some(node) = self.surface.put(r, Action::Open(Panel::ProcessUsage), Role::Button, title) {
            node.value = Some(label);
            node.show_help = true;
            node.help = Some(help);
            node.expanded = Some(open);
        }
        width - slot
    }

    pub(super) fn process_rows(&self) -> Vec<Item> {
        let ru = self.lang().0;
        let usage = self.process_usage.as_ref();
        let entry = |name: &str, data: Resources| Item::new(name, Action::Disabled).decor(Decor::Process(data)).value(&description(data, ru));
        let mut rows = vec![Item::new(if ru { "Процесс" } else { "Process" }, Action::Disabled).decor(Decor::Process(Resources::default())), entry("Syntra", usage.map(|data| data.syntra).unwrap_or_default())];
        if let Some(usage) = usage {
            for &(provider, data) in &usage.agents {
                rows.push(entry(if provider == ProviderKind::Claude { "Claude Code" } else { provider.label() }, data));
            }
        }
        rows.push(entry(if ru { "Всего" } else { "Total" }, usage.map(|data| data.total).unwrap_or_default()));
        if let Some(text) = status(usage, ru) {
            rows.push(Item::new(text, Action::Disabled).decor(Decor::Footnote));
        }
        for note in if ru { ["Прочерк означает, что данных нет.", "RAM — примерный объём памяти в ОЗУ."] } else { ["A dash means no data is available.", "RAM estimates resident memory."] } {
            rows.push(Item::new(note, Action::Disabled).decor(Decor::Footnote));
        }
        rows
    }
}

pub(super) fn row<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, name: &str, resources: Resources, header: bool) {
    let (p, k) = (ui.palette, ui.scale);
    let total = matches!(name, "Всего" | "Total");
    if total {
        ui.gfx.dl.round_rect(r, p.selected, 5. * k);
    }
    let r = r.inset(10. * k, 0.);
    let color = if header { p.secondary } else { p.text };
    let label_style = if header {
        Style::Caption
    } else if total {
        Style::Strong
    } else {
        Style::Control
    };
    let number_style = if header { Style::Caption } else { Style::Code };
    let mem_width = (ui.measure("9999 MB", Style::Code).ceil() + 6. * k).min(0.39 * r.w);
    let cpu_width = (ui.measure("100%", Style::Code).ceil() + 6. * k).min(0.24 * r.w);
    let label_width = (r.w - mem_width - cpu_width - 18. * k).max(0.);
    let label = rows::middle(ui, name, label_width, label_style);
    ui.label(Rect { w: label_width, ..r }, &label, label_style, color);
    if !total {
        ui.gfx.dl.rect(Rect::new(r.x, r.bottom() - k, r.w, k), p.border);
    }
    let percent = if header { "CPU".into() } else { cpu(resources) };
    let ram = if header { "RAM".into() } else { memory(resources, ui.russian) };
    for (text, end, room) in [(percent, r.right() - mem_width - 10. * k, cpu_width), (ram, r.right(), mem_width)] {
        let width = ui.measure(&text, number_style).ceil().min(room);
        ui.label(Rect::new(end - width, r.y, width + 1., r.h), &text, number_style, color);
    }
}
