use super::*;
use code::Listing;
use syntra_core::phrase;
use syntra_core::transcript::{WorkGroup, OperationRecord, WorkSummary, SummaryPart};

pub(super) fn relative<'a>(path: &'a str, root: &str) -> &'a str {
    let win = root.as_bytes().get(1) == Some(&b':') || root.starts_with("\\\\");
    let base = if win { root.trim_end_matches(['\\', '/']) } else { root.trim_end_matches('/') };
    let Some(prefix) = path.get(..base.len()) else { return path };
    if root.is_empty() || !(prefix == base || win && prefix.replace('/', "\\").eq_ignore_ascii_case(&base.replace('/', "\\"))) {
        return path;
    }
    let rest = &path[base.len()..];
    if rest.is_empty() {
        return ".";
    }
    rest.strip_prefix('/').or_else(|| if win { rest.strip_prefix('\\') } else { None }).unwrap_or(path)
}

pub(super) fn full(path: &str, base: &str) -> String {
    if path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':') || base.is_empty() {
        return path.to_string();
    }
    let sep = if base.contains('\\') { "\\" } else { "/" };
    format!("{}{sep}{path}", base.trim_end_matches(['/', '\\']))
}

pub(super) fn input<'a>(op: &'a Operation, root: &str, ru: bool) -> std::borrow::Cow<'a, str> {
    let raw = op.input.as_deref().unwrap_or_default();
    if raw.len() <= 65536 && raw.trim_start().starts_with('{') {
        if let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(raw) {
            if op.kind == OperationKind::Command {
                if let Some(command) = fields.get("command").and_then(|v| v.as_str()) {
                    return command.to_owned().into();
                }
            } else {
                let mut lines = Vec::new();
                for (key, value) in fields.iter().take(16) {
                    let text = match value {
                        serde_json::Value::String(s) => short(relative(s, root), 160),
                        other => short(&other.to_string(), 160),
                    };
                    let end = if value.as_str().is_some_and(|s| s.len() > 160) { "…" } else { "" };
                    lines.push(format!("{}: {}{end}", pick(key, ru), pick(&text, ru)));
                }
                if fields.len() > 16 {
                    lines.push("…".into())
                }
                if !lines.is_empty() {
                    return lines.join("\n").into();
                }
            }
        }
    }
    pick(raw, ru)
}

fn plural(n: u32) -> usize {
    match (n % 100, n % 10) {
        (11..=14, _) => 2,
        (_, 1) => 0,
        (_, 2..=4) => 1,
        _ => 2,
    }
}

fn part(kind: OperationKind, n: u32, ru: bool) -> String {
    use OperationKind::*;
    let (verb, noun, one, many, forms) = match kind {
        Command => ("ran", "command", "выполнена", "выполнено", ["команда", "команды", "команд"]),
        Read => ("read", "file", "прочитан", "прочитано", ["файл", "файла", "файлов"]),
        Search => ("ran", "search", "выполнен", "выполнено", ["поиск", "поиска", "поисков"]),
        List => ("listed", "folder", "просмотрена", "просмотрено", ["папка", "папки", "папок"]),
        Edit => ("edited", "file", "изменён", "изменено", ["файл", "файла", "файлов"]),
        Create => ("created", "file", "создан", "создано", ["файл", "файла", "файлов"]),
        Delete => ("deleted", "file", "удалён", "удалено", ["файл", "файла", "файлов"]),
        WebSearch => ("ran", "web search", "выполнен", "выполнено", ["поиск в сети", "поиска в сети", "поисков в сети"]),
        WebFetch => ("fetched", "page", "загружена", "загружено", ["страница", "страницы", "страниц"]),
        SpawnAgent => ("started", "agent", "запущен", "запущено", ["агент", "агента", "агентов"]),
        AgentMessage => ("sent", "message", "отправлено", "отправлено", ["сообщение", "сообщения", "сообщений"]),
        TaskControl => ("created", "task", "создана", "создано", ["задача", "задачи", "задач"]),
        Tool => ("used", "tool", "использован", "использовано", ["инструмент", "инструмента", "инструментов"]),
    };
    if ru {
        if n == 1 && kind == TaskControl {
            return "создана задача".into();
        }
        let i = plural(n);
        format!("{} {n} {}", if i == 0 { one } else { many }, forms[i])
    } else {
        format!(
            "{verb} {n} {noun}{}",
            if n == 1 {
                ""
            } else if noun.ends_with("ch") {
                "es"
            } else {
                "s"
            }
        )
    }
}

#[derive(Default)]
pub(super) struct Summary {
    totals: WorkSummary,
    denied: u32,
    cancelled: u32,
    unknown: u32,
    running: u32,
}

impl Summary {
    fn new(g: &WorkGroup) -> Self {
        use OperationStatus::*;
        let mut summary = Self { totals: g.summary(), ..Self::default() };
        if g.operations.iter().all(|r| r.result.status == Succeeded) {
            return summary;
        }
        for item in &mut summary.totals.parts {
            item.count = 0;
        }
        let mut edited = HashSet::new();
        for r in &g.operations {
            match r.result.status {
                Succeeded => {
                    if let Some(item) = summary.totals.parts.iter_mut().find(|item| item.kind == r.operation.kind) {
                        let changes = &r.result.changes;
                        item.count += if changes.is_empty() { 1 } else { changes.iter().filter(|c| edited.insert(c.path.as_str())).count() as u32 };
                    }
                }
                Denied => summary.denied += 1,
                Cancelled => summary.cancelled += 1,
                Unknown => summary.unknown += 1,
                Running => summary.running += 1,
                Failed => {}
            }
        }
        summary
    }

    pub fn weight(&self) -> usize {
        let parts = &self.totals.parts;
        size_of::<Self>() + 16 + if parts.spilled() { parts.capacity() * size_of::<SummaryPart>() } else { 0 }
    }
}

fn parts(g: &WorkGroup, summary: &Summary, ru: bool, root: &str) -> Vec<String> {
    let Summary { ref totals, denied, cancelled, unknown, running } = *summary;
    let mut list = Vec::new();
    for item in &totals.parts {
        let n = item.count;
        if n > 0 {
            list.push(part(item.kind, n, ru))
        }
    }
    for (count, en, rus) in [(unknown, "unknown", "без результата"), (cancelled, "cancelled", "отменено"), (denied, "denied", "отклонено")] {
        if count > 0 {
            list.push(if ru { format!("{rus} {count}") } else { format!("{count} {en}") })
        }
    }
    if let Some(i) = totals.active {
        let op = &g.operations[i].operation;
        let mut current = if op.kind == OperationKind::Command {
            let cmd = input(op, "", ru);
            let name = if cmd.is_empty() { pick(&op.title, ru) } else { cmd };
            format!("{} {}", if ru { "выполняется" } else { "running" }, short(&name, 128)).trim_end().to_string()
        } else if !op.title.is_empty() {
            use OperationKind::*;
            let verb = match op.kind {
                Edit => phrase!("editing ", "изменяется "),
                Create => phrase!("creating ", "создаётся "),
                Delete => phrase!("deleting ", "удаляется "),
                Read => phrase!("reading ", "читается "),
                Search => phrase!("searching ", "поиск "),
                _ => "",
            };
            format!("{}{}", pick(verb, ru), short(relative(&pick(&op.title, ru), root), 128))
        } else if ru {
            "выполняется".into()
        } else {
            "running".into()
        };
        if running > 1 {
            current.push_str(&format!(" (+{})", running - 1));
        }
        list.push(current);
    } else if running > 0 {
        list.push(if ru { format!("в работе {running}") } else { format!("{running} running") });
    }
    if list.is_empty() && totals.failed > 0 {
        if let Some(record) = g.operations.last() {
            let title = pick(&record.operation.title, ru);
            let title = short(relative(&title, root), 128);
            list.push(if ru { format!("Действие · {title}") } else { format!("Action · {title}") });
        }
    }
    if list.is_empty() {
        list.push(if ru { "рассуждение".into() } else { "reasoning".into() })
    }
    list
}

fn short(s: &str, limit: usize) -> String {
    s[..s.floor_char_boundary(limit.min(s.len()))].replace(['\n', '\r'], " ")
}

fn fit<B: TextBackend>(ui: &mut Ui<'_, B>, mut parts: Vec<String>, width: f32) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let role = TextRole::Control;
    while parts.len() > 1 && ui.measure(&parts.join(", "), role) > width {
        parts.remove(0);
    }
    let mut joined = parts.join(", ");
    if let Some(c) = joined.chars().next() {
        joined.replace_range(..c.len_utf8(), &c.to_uppercase().to_string())
    }
    if ui.measure(&joined, role) <= width {
        return joined;
    }
    let mut end = 0;
    let mut w = ui.measure("…", role);
    for g in joined.graphemes(true) {
        w += ui.measure(g, role);
        if w > width {
            break;
        }
        end += g.len();
    }
    joined.truncate(end);
    joined.push('…');
    joined
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn work(&mut self, group: &WorkGroup) {
        let p = self.ui.palette;
        let block = self.block.id;
        let expand = Expanded { block, operation: None };
        let expanded = self.state.expanded.contains(&expand);
        let summary = self.cache.summary.get_or_insert_with(|| Rc::new(Summary::new(group)));
        let parts = parts(group, summary, self.ui.russian, &self.context.root.path);
        let WorkSummary { added, removed, failed, .. } = summary.totals;
        let active = summary.running > 0;
        let mut tail = Vec::new();
        if added > 0 || removed > 0 {
            tail.push((format!("+{added}"), p.green));
            tail.push((format!("−{removed}"), p.red))
        }
        if failed > 0 {
            tail.push((format!("{failed} {}", self.say("failed", "с ошибкой")), p.red))
        }
        let row = self.rect(26.);
        let gap = self.px(7.);
        let role = TextRole::Control;
        let mut x = 0.;
        if failed > 0 || active {
            self.item(Rect::new(0., row.y + row.h / 2. - self.px(3.), self.px(6.), self.px(6.)), Draw::Fill(if failed > 0 { p.red } else { p.blue }, self.px(3.)), None);
            x = self.px(12.);
        }
        let mut suffix = tail.iter().map(|(s, _)| self.ui.measure(s, role) + gap).sum::<f32>();
        if (added > 0 || removed > 0) && suffix > self.w * 0.58 {
            for (s, _) in tail.drain(..2) {
                suffix -= self.ui.measure(&s, role) + gap
            }
        }
        let text = fit(self.ui, parts, self.w - suffix - self.px(20.) - x);
        let width = self.ui.measure(&text, role);
        self.item(Rect::new(x, self.y, width + 1., row.h), Draw::Label(text, role, p.secondary), Some(Action::Expand(expand)));
        x += width + gap;
        for (text, c) in tail {
            let w = self.ui.measure(&text, role);
            self.label(Rect::new(x, self.y, w + 1., row.h), text, role, c);
            x += w + gap;
        }
        self.item(Rect::new(x, self.y, self.px(12.), row.h), Draw::Toggle(expanded, p.secondary), None);
        self.item(row, Draw::Area, Some(Action::Expand(expand)));
        self.y = row.bottom();
        if !expanded {
            return;
        }
        let mut offset = 0;
        for text in &group.reasoning {
            let text = pick(text, self.ui.russian);
            self.plain(&text, role, p.secondary, gap, self.w - gap, offset);
            offset += text.len() + 1;
        }
        for (i, record) in group.operations.iter().enumerate() {
            let index = i as u32;
            let expand = Expanded { block, operation: Some(index) };
            let open = self.state.expanded.contains(&expand);
            let area = self.rect(24.);
            if area.bottom() > self.window.start && area.y < self.window.end {
                let c = match record.result.status {
                    OperationStatus::Running => p.blue,
                    OperationStatus::Succeeded => p.green,
                    OperationStatus::Failed | OperationStatus::Denied => p.red,
                    _ => p.secondary,
                };
                self.item(Rect::new(gap, self.y, self.px(12.), area.h), Draw::Toggle(open, p.secondary), None);
                let mut right = self.w - gap;
                let duration = record.result.duration_ms.filter(|n| *n >= 1000).map(|n| {
                    let seconds = format!("{:.1}", n as f64 / 1000.);
                    if self.ui.russian {
                        format!("{} с", seconds.replace('.', ","))
                    } else {
                        format!("{seconds} s")
                    }
                });
                let status = match record.result.status {
                    OperationStatus::Denied => Some(self.say("Denied", "Отклонено").to_owned()),
                    OperationStatus::Cancelled => Some(self.say("Cancelled", "Отменено").to_owned()),
                    _ => None,
                };
                let exit = record.result.exit_code.filter(|_| !open || record.operation.kind != OperationKind::Command).map(|n| format!("{} {n}", self.say("exit", "код")));
                for field in [status, exit, duration].into_iter().flatten() {
                    let w = self.ui.measure(&field, TextRole::Caption);
                    if right - w < self.px(90.) {
                        continue;
                    }
                    right -= w;
                    self.label(Rect::new(right, self.y, w + 1., area.h), field, TextRole::Caption, p.secondary);
                    right -= gap;
                }
                let mark = match record.result.status {
                    OperationStatus::Running => "●",
                    OperationStatus::Failed => "×",
                    OperationStatus::Denied => "×",
                    OperationStatus::Cancelled => "–",
                    OperationStatus::Unknown => "?",
                    OperationStatus::Succeeded => "✓",
                };
                self.label(Rect::new(self.px(22.), self.y, self.px(13.), area.h), mark, TextRole::Caption, c);
                let x = self.px(36.);
                let color = if matches!(record.result.status, OperationStatus::Failed | OperationStatus::Denied) { p.red } else { p.text };
                let title = pick(&record.operation.title, self.ui.russian);
                let title = short(relative(&title, &self.context.root.path), 512);
                let l = self.cache.layout(self.ui, &Rich::plain(&title, 0), cache::Format { width: right - x, role, color, wrap: false }, None, self.stats);
                self.item(Rect::new(x, self.y + (area.h - l.layout.height()) / 2., right - x, l.layout.height()), Draw::Text(operation(index, OperationField::Title, 0), l), None);
                self.item(area, Draw::Area, Some(Action::Expand(expand)));
            }
            self.y += area.h;
            if open {
                self.details(index, record)
            }
        }
    }

    fn details(&mut self, index: u32, record: &OperationRecord) {
        use OperationField::*;
        let p = self.ui.palette;
        let block = self.block.id;
        let op = &record.operation;
        let gap = self.px(6.);
        if op.input.is_some() {
            let shown = input(op, &self.context.root.path, self.ui.russian);
            self.field(&shown, operation(index, Input, 0), 0, if op.kind == OperationKind::Command { "sh" } else { "tool" });
        }
        if op.kind == OperationKind::Command || op.cwd.is_some() {
            let cwd = op.cwd.as_deref().unwrap_or(&self.context.root.path);
            let name = match relative(cwd, &self.context.root.path) {
                "." => cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(cwd),
                other => other,
            };
            let label = if op.cwd.is_some() { self.say("Folder", "Папка") } else { self.say("Project", "Проект") };
            let exit = record.result.exit_code.filter(|_| op.kind == OperationKind::Command).map_or_else(String::new, |code| format!("{} {code}", self.say("Exit code", "Код выхода")));
            let row = self.rect(24.);
            let w = self.ui.measure(&exit, TextRole::Caption) + gap;
            self.item(Rect::new(0., row.y, self.w - w, row.h), Draw::Label(format!("{label} · {name}"), TextRole::Caption, p.secondary), Some(Action::Link(cwd.into(), None)));
            self.label(Rect::new(self.w - w, row.y, w, row.h), exit, TextRole::Caption, p.secondary);
            self.y += row.h;
        }
        for path in op.paths.iter().filter(|path| !record.result.changes.iter().any(|change| change.path == **path)).take(6) {
            self.path_row(path, op.cwd.as_deref(), None);
        }
        let output = &record.output;
        if output.end() > 0 {
            self.field(&pick(&output.text, self.ui.russian), operation(index, Output, 0), output.dropped, "")
        }
        let changes = &record.result.changes;
        let limit = if self.interact.more.contains(&(block, index)) { changes.len() } else { 6 };
        for (part, change) in changes.iter().take(limit).enumerate() {
            let path = change.moved_to.as_ref().unwrap_or(&change.path);
            self.path_row(path, op.cwd.as_deref(), Some(change));
            if let Some(diff) = &change.diff {
                self.y += self.px(3.);
                self.field(diff, operation(index, Diff, part as u16), 0, "diff")
            }
        }
        if changes.len() > limit {
            self.button(self.rect(24.), format!("{} {}", self.say("Show more", "Показать ещё"), changes.len() - limit), Action::More(block, index));
            self.y += self.px(24.);
        }
        if let Some(err) = &record.result.error {
            let err = pick(err, self.ui.russian);
            if err.len() >= 65533 {
                self.field(&err, operation(index, Error, 0), 0, "")
            } else {
                self.text(&Rich::plain(&err, 0), TextRole::Control, p.red, 0., self.w, operation(index, Error, 0));
            }
        }
        self.y += gap;
    }

    fn path_row(&mut self, path: &str, cwd: Option<&str>, change: Option<&FileChange>) {
        let root = &self.context.root.path;
        let path = full(path, cwd.unwrap_or(root));
        let copy = self.say("Copy path", "Копировать путь");
        let w = self.ui.measure(copy, TextRole::Caption) + self.px(16.);
        let row = self.rect(24.);
        let label = relative(&path, root);
        let gap = self.px(6.);
        let counts = change.filter(|c| c.added > 0 || c.removed > 0).map(|c| {
            [(format!("+{}", c.added), self.ui.palette.green), (format!("−{}", c.removed), self.ui.palette.red)].map(|(s, color)| {
                let width = self.ui.measure(&s, TextRole::Caption) + gap;
                (s, color, width)
            })
        });
        let suffix = counts.iter().flatten().map(|(_, _, w)| w).sum::<f32>();
        let width = self.w - suffix - gap;
        let stacked = width - w - gap < self.px(64.);
        let room = if stacked { self.w } else { width - w - gap };
        let name = if self.ui.measure(label, TextRole::Control) > room { label.rsplit(['/', '\\']).next().unwrap_or(label) } else { label };
        let mut name = name.to_owned();
        if let Some(c) = change.filter(|c| c.moved_to.is_some()) {
            let moved = format!("{} → {name}", relative(&c.path, root));
            if self.ui.measure(&moved, TextRole::Control) <= room {
                name = moved
            }
        }
        self.item(Rect::new(0., self.y, room, row.h), Draw::Label(name, TextRole::Control, self.ui.palette.blue), Some(Action::Link(path.clone(), None)));
        if stacked {
            self.y += row.h;
        }
        let mut x = if stacked { 0. } else { width + gap };
        for (s, color, amount) in counts.into_iter().flatten() {
            self.label(Rect::new(x, self.y, amount, row.h), s, TextRole::Caption, color);
            x += amount;
        }
        let right = if stacked { self.w } else { width };
        self.button(Rect::new(right - w, self.y, w, row.h), copy, Action::CopyPath(path));
        self.y += row.h;
    }

    fn field(&mut self, text: &str, leaf: Leaf, base: u64, language: &str) {
        let p = self.ui.palette;
        let block = self.block.id;
        let name = match leaf {
            Leaf::Operation { field: OperationField::Input, .. } => self.say("Input", "Ввод"),
            Leaf::Operation { field: OperationField::Diff, .. } => self.say("Changes", "Изменения"),
            Leaf::Operation { field: OperationField::Error, .. } => self.say("Error", "Ошибка"),
            _ => self.say("Output", "Вывод"),
        };
        let row = self.rect(24.);
        self.label(row, name, TextRole::Caption, p.secondary);
        let copy = self.say("Copy", "Копировать");
        let w = self.ui.measure(copy, TextRole::Caption) + self.px(16.);
        let action = match leaf {
            Leaf::Operation { index, field: OperationField::Input, .. } if language == "tool" => Action::RawInput(block, index),
            _ => Action::Copy(pos(block, leaf, 0), pos(block, leaf, u64::MAX)),
        };
        self.button(Rect::new(self.w - w, self.y, w, row.h), copy, action);
        self.y += row.h;
        let page = self.interact.pages.get(&(block, leaf)).copied();
        let loaded = page.and_then(|from| self.context.page(block, leaf, self.block.revision, from));
        let (shown, offset) = loaded.map_or((text, base), |p| (p.text.as_ref(), p.from));
        let content = if language == "diff" { copy::changed_lines(shown) } else { shown };
        self.listing(Listing { text: content, leaf, base: offset as usize + shown.len() - content.len(), language, lines: None, max_height: Some(self.px(240.)), fold: true });
        let partial = match leaf {
            Leaf::Operation { field: OperationField::Output, .. } => base > 0,
            _ => (65533..=65536).contains(&text.len()),
        };
        if !partial {
            return;
        }
        let row = self.rect(24.);
        let gap = self.px(6.);
        if page.is_none() {
            self.button(row, self.say("Show all", "Показать полностью"), Action::Page(block, leaf, 0));
        } else if let Some(page) = loaded {
            let w = (row.w - 2. * gap) / 3.;
            if offset > 0 {
                self.button(Rect::new(0., self.y, w, row.h), self.say("Back", "Назад"), Action::Page(block, leaf, offset.saturating_sub(65536)))
            }
            if offset + (shown.len() as u64) < page.total && !shown.is_empty() {
                self.button(Rect::new(w + gap, self.y, w, row.h), self.say("Next", "Далее"), Action::Page(block, leaf, offset + shown.len() as u64));
            }
            self.button(Rect::new(2. * (w + gap), self.y, w, row.h), if base > 0 { self.say("Tail", "Конец") } else { self.say("Close", "Закрыть") }, Action::Page(block, leaf, u64::MAX));
        } else {
            self.label(row, self.say("Loading…", "Загрузка…"), TextRole::Caption, p.secondary)
        }
        self.y += row.h;
    }
}

#[cfg(test)]
pub(super) fn summary<B: TextBackend>(ui: &mut Ui<'_, B>, g: &WorkGroup, width: f32) -> String {
    let list = parts(g, &Summary::new(g), ui.russian, "");
    fit(ui, list, width)
}
