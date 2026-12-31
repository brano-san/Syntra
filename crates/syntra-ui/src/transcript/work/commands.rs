use super::*;
use syntra_core::target::Target;

pub(super) struct Reveal {
    first: usize,
    bars: usize,
    y: f32,
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub(super) fn fraction(&mut self, expand: Expanded, open: bool) -> f32 {
        let Some((_, since)) = self.interact.disclosure.filter(|(e, _)| *e == expand) else { return f32::from(open) };
        let progress = (self.ui.now.saturating_duration_since(since).as_secs_f32() / 0.16).min(1.);
        self.ui.animate();
        let k = 1. - (1. - progress).powi(3);
        if open {
            k
        } else {
            1. - k
        }
    }

    pub(super) fn reveal_start(&self) -> Reveal {
        Reveal { y: self.y, first: self.scene.items.len(), bars: self.scene.bars.len() }
    }

    pub(super) fn reveal_end(&mut self, start: Reveal, amount: f32) {
        if amount >= 1. {
            return;
        }
        self.y = start.y + (self.y - start.y) * amount;
        for item in &mut self.scene.items[start.first..] {
            let clip = item.clip.get_or_insert(Rect::new(0., start.y, self.w, self.y - start.y));
            clip.h = clip.h.min((self.y - clip.y).max(0.));
        }
        self.scene.bars.truncate(start.bars);
    }

    pub(super) fn open_details(&mut self, index: u32, record: &OperationRecord, file: bool, amount: f32) {
        let start = self.reveal_start();
        self.details(index, record, file);
        self.reveal_end(start, amount);
    }

    pub(super) fn duration(&mut self, record: &OperationRecord) -> Option<String> {
        if record.result.status == OperationStatus::Running {
            if record.started_ms <= 0 {
                return None;
            }
            let ms = u64::try_from(self.ui.now_ms.saturating_sub(record.started_ms)).ok()?;
            self.ui.wake_in(Duration::from_millis(1000 - ms % 1000));
            return Some(progress::elapsed(ms, self.ui.russian));
        }
        let ms = record.result.duration_ms?;
        if ms >= 60_000 {
            return Some(progress::elapsed(ms, self.ui.russian));
        }
        if ms < 1000 {
            return is_command(&record.operation).then(|| self.say("<1s", "<1 с").to_owned());
        }
        let seconds = format!("{:.1}", ms as f64 / 1000.);
        Some(if self.ui.russian { format!("{} с", seconds.replace('.', ",")) } else { format!("{seconds} s") })
    }

    pub(super) fn command_row(&mut self, record: &OperationRecord, expand: Expanded, open: bool, amount: f32) {
        use OperationStatus::*;
        let p = self.ui.palette;
        let (verb, color) = match record.result.status {
            Running => (self.say("Running", "Выполняет"), p.blue),
            Failed if open => (self.say("Failed", "Ошибка"), p.secondary),
            Succeeded | Failed => (self.say("Ran", "Выполнил"), p.secondary),
            Denied => (self.say("Denied", "Отклонено"), p.red),
            Cancelled => (self.say("Cancelled", "Отменено"), p.neutral),
            Unknown => (self.say("No result", "Без результата"), p.neutral),
        };
        let command = visible_controls(title(&record.operation, &self.context.root.path, self.ui.russian));
        let row = self.rect(26.);
        let gap = self.px(6.);
        let duration = self.duration(record).map(|d| format!(" · {d}")).unwrap_or_default();
        let clock = self.ui.measure(&duration, TextRole::Code).ceil();
        let mut x = self.px(22.);
        let toggle = self.px(12.);
        let label = self.ui.measure(verb, TextRole::Control).ceil().min((self.w - x - gap - toggle).max(0.));
        self.item(Rect::new(0., row.y, self.px(16.), row.h), Draw::Glyph(Glyph::Terminal, color), None);
        self.label(Rect::new(x, row.y, label, row.h), verb, TextRole::Control, if color == p.red { color } else { p.secondary });
        x += label + gap;
        let room = (self.w - toggle - gap - x).max(0.);
        let show_time = clock > 0. && room - clock > self.px(60.);
        let available = room - if show_time { clock } else { 0. };
        let shown = truncate_role(self.ui, command.clone(), available, TextRole::Code);
        let width = self.ui.measure(&shown, TextRole::Code).ceil().min(available);
        self.label(Rect::new(x, row.y, width, row.h), shown, TextRole::Code, p.secondary);
        x += width;
        let name = format!("{verb} {command}{duration}");
        if show_time {
            self.label(Rect::new(x, row.y, clock, row.h), duration, TextRole::Code, p.secondary);
            x += clock;
        }
        self.item(Rect::new(x + gap, row.y, toggle, row.h), Draw::Disclosure(open, amount, p.secondary), None);
        self.item(row, Draw::Target(name, None, None), Some(Action::Expand(expand)));
        self.y = row.bottom();
        if amount > 0. {
            self.open_details(expand.operation.unwrap_or_default(), record, false, amount);
        }
    }

    pub(super) fn command_metadata(&mut self, record: &OperationRecord) {
        let p = self.ui.palette;
        let op = &record.operation;
        let gap = self.px(7.);
        let role = TextRole::Caption;
        let row = self.rect(23.);
        let mut x = 0.;
        let mut fields = Vec::new();
        let mut shell = match op.invocation {
            Some(Invocation::Bash) => String::from("Bash"),
            Some(Invocation::PowerShell) => String::from("PowerShell"),
            _ => String::new(),
        };
        let nested = describe(&input(op, "", self.ui.russian)).shell;
        if !nested.is_empty() {
            if !shell.is_empty() {
                shell.push_str(" → ");
            }
            shell.push_str(&nested);
        }
        if !shell.is_empty() {
            fields.push((shell, p.secondary));
        }
        let environment = match &self.context.root.target {
            Target::Local => self.say("Local", "Локально").to_string(),
            Target::Wsl(target) => format!("WSL · {}", target.distro),
        };
        fields.push((environment, p.secondary));
        if let Some(ms) = record.result.duration_ms.filter(|ms| *ms >= 60_000) {
            let clock = progress::elapsed(ms, self.ui.russian);
            let units = self.say("ms", "мс");
            fields.push((format!("{clock} ({ms} {units})"), p.secondary));
        }
        if let Some(code) = record.result.exit_code {
            fields.push((format!("{} {code}", self.say("Exit code", "Код выхода")), p.secondary));
        }
        for (text, color) in fields {
            let width = self.ui.measure(&text, role).ceil().min(self.w);
            if x + width > self.w {
                x = 0.;
                self.y += row.h;
            }
            self.label(Rect::new(x, self.y, width, row.h), text, role, color);
            x += width + 2. * gap;
        }
        if record.started_ms > 0 {
            let label = self.say("Started", "Начало");
            let width = self.ui.measure(label, role).ceil() + gap;
            let clock = self.ui.measure("00:00", role).ceil() + gap;
            if x + width + clock > self.w {
                x = 0.;
                self.y += row.h;
            }
            self.label(Rect::new(x, self.y, width, row.h), label, role, p.secondary);
            self.item(Rect::new(x + width, self.y, clock, row.h), Draw::Time(record.started_ms), Some(Action::Timestamp(self.block.id)));
        }
        self.y += row.h;
        let cwd = op.cwd.as_deref().unwrap_or(&self.context.root.path);
        let label = if op.cwd.is_some() { self.say("Folder", "Папка") } else { self.say("Project", "Проект") };
        self.item(Rect::new(0., self.y, self.w, row.h), Draw::Label(format!("{label} · {cwd}"), role, p.secondary), Some(Action::Link(cwd.into(), None)));
        self.y += row.h;
    }

    pub(super) fn streams(&mut self, record: &OperationRecord, leaf: Leaf) -> bool {
        let Some(streams) = record.result.streams else { return false };
        let output = &record.output;
        if output.dropped != 0 {
            return false;
        }
        let (Some(stdout), Some(stderr)) = (output.text.get(..streams.stdout_end as usize), output.text.get(streams.stderr_start as usize..)) else { return false };
        let block = self.block.id;
        for (base, text, label) in [(0, stdout, "stdout"), (streams.stderr_start, stderr, "stderr")] {
            if text.is_empty() {
                continue;
            }
            let row = self.rect(26.);
            let action = Action::Copy(pos(block, leaf, base), pos(block, leaf, base + text.len() as u64));
            self.label(row, label, TextRole::Caption, self.ui.palette.secondary);
            self.expand_icon(Rect::new(self.w - row.h * 2., self.y, row.h, row.h), Glyph::ExpandOutput, expanded::Source::Field(leaf, Some(base as usize..base as usize + text.len())));
            self.icon(Rect::new(self.w - row.h, self.y, row.h, row.h), Glyph::Copy, action);
            self.y += row.h;
            self.listing(Listing { text, base: base as usize, leaf, language: "", file: None, lines: None, max_height: Some(self.px(240.)), fold: false });
        }
        true
    }
}
