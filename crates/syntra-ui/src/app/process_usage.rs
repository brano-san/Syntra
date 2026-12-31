use super::*;

fn cpu(resources: Resources) -> String {
    resources.cpu_percent.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

fn memory(resources: Resources, ru: bool) -> String {
    match resources.ram_mb {
        None => "—".into(),
        Some(mb) if mb < 10_000 => format!("{mb} {}", if ru { "МБ" } else { "MB" }),
        Some(mb) => format!("{} {}", Lang(ru).fixed_decimal(mb as f64 / 1000.), if ru { "ГБ" } else { "GB" }),
    }
}

fn description(resources: Resources, ru: bool) -> String {
    format!("CPU {}   RAM {}", cpu(resources), memory(resources, ru))
}

fn shared(name: &str, chats: usize, l: Lang) -> String {
    if chats == 0 {
        return name.into();
    }
    let noun = if l.0 { ["чат", "чата", "чатов"][l.plural(chats)] } else { ["chat", "chats", "chats"][l.plural(chats)] };
    format!("{name} · {chats} {noun}")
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

    fn connected_chats(&self, connection: ConnectionId) -> impl Iterator<Item = &Chat> {
        self.chats.values().filter(move |c| c.status.connection == Some(connection))
    }

    fn process_row(&self, provider: ProviderKind, connection: ConnectionId, data: Resources) -> Item {
        let l = self.lang();
        let (name, help) = match self.connected_chats(connection).next() {
            Some(chat) => {
                let target = &chat.meta.root.target;
                let title = chat.title(l);
                let environment = l.target(target);
                if provider == ProviderKind::Codex {
                    let name = shared(&environment, self.connected_chats(connection).count(), l);
                    (name, environment)
                } else if target.is_local() {
                    (title.to_string(), format!("{title}\n{environment}"))
                } else {
                    (format!("{title} · {environment}"), format!("{title}\n{environment}"))
                }
            }
            None if l.0 => ("Без чата".into(), "Проверка аккаунта, вопрос вне чата или чат, который ещё подключается".into()),
            None => ("No chat".into(), "Account check, side question or a chat that is still connecting".into()),
        };
        let mut row = Item::new(name, Action::Disabled).decor(Decor::Process(data)).value(&description(data, l.0)).tip(help);
        row.indent = 1;
        row
    }

    pub(super) fn process_rows(&self) -> Vec<Item> {
        let ru = self.lang().0;
        let usage = self.process_usage.as_ref();
        let entry = |name: &str, data: Resources| Item::new(name, Action::Disabled).decor(Decor::Process(data)).value(&description(data, ru));
        let mut rows = vec![
            Item::new(if ru { "Процесс" } else { "Process" }, Action::Disabled).decor(Decor::Process(Resources::default())),
            entry(if ru { "Всего" } else { "Total" }, usage.map(|data| data.total).unwrap_or_default()),
            entry("Syntra", usage.map(|data| data.syntra).unwrap_or_default()),
        ];
        if let Some(usage) = usage {
            for &(provider, data) in &usage.agents {
                let name = if provider == ProviderKind::Claude { "Claude Code" } else { provider.label() };
                let processes: Vec<_> = usage.processes.iter().filter(|p| p.0 == provider).collect();
                if let (ProviderKind::Codex, [(_, connection, _)]) = (provider, processes.as_slice()) {
                    rows.push(entry(&shared(name, self.connected_chats(*connection).count(), self.lang()), data));
                    continue;
                }
                rows.push(entry(name, data));
                rows.extend(processes.into_iter().map(|&(provider, connection, data)| self.process_row(provider, connection, data)));
            }
        }
        if let Some(text) = status(usage, ru) {
            rows.push(Item::new(text, Action::Disabled).decor(Decor::Footnote));
        }
        rows.push(Item::new(if ru { "— нет данных · память ≈ RSS" } else { "— unavailable · memory ≈ RSS" }, Action::Disabled).decor(Decor::Footnote));
        rows
    }
}

pub(super) fn row<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, name: &str, resources: Resources, header: bool, indent: usize) {
    let (p, k) = (ui.palette, ui.scale);
    let r = r.inset(10. * k, 0.);
    let color = if header { p.secondary } else { p.text };
    let label_style = if header { Style::Caption } else { Style::Control };
    let number_style = if header { Style::Caption } else { Style::Code };
    let mem_width = (ui.measure("9999 MB", Style::Code).ceil() + 6. * k).min(0.39 * r.w);
    let cpu_width = (ui.measure("100%", Style::Code).ceil() + 6. * k).min(0.24 * r.w);
    let label_width = (r.w - mem_width - cpu_width - 18. * k).max(0.);
    let inset = indent as f32 * 12. * k;
    let label_width = (label_width - inset).max(0.);
    let label = rows::middle(ui, name, label_width, label_style);
    ui.label(Rect { x: r.x + inset, w: label_width, ..r }, &label, label_style, if indent > 0 { p.secondary } else { color });
    if header {
        ui.gfx.dl.rect(Rect::new(r.x, r.bottom() - k, r.w, k), p.border);
    }
    let percent = if header { "CPU".into() } else { cpu(resources) };
    let ram = if header { "RAM".into() } else { memory(resources, ui.russian) };
    for (text, end, room) in [(percent, r.right() - mem_width - 10. * k, cpu_width), (ram, r.right(), mem_width)] {
        let width = ui.measure(&text, number_style).ceil().min(room);
        ui.label(Rect::new(end - width, r.y, width + 1., r.h), &text, number_style, color);
    }
}
