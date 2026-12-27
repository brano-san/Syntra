use super::*;
use code::Listing;
use icons::Glyph;
use syntra_core::phrase;
use syntra_core::transcript::{WorkGroup, OperationRecord, WorkSummary, SummaryPart};

pub(crate) fn relative<'a>(path: &'a str, root: &str) -> &'a str {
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
    let (verb, noun, action, forms) = match kind {
        Command => ("Ran", "command", "Выполнил", ["команду", "команды", "команд"]),
        Read => ("Read", "file", "Прочитал", ["файл", "файла", "файлов"]),
        Search => ("Ran", "search", "Выполнил", ["поиск", "поиска", "поисков"]),
        List => ("Listed", "folder", "Просмотрел", ["папку", "папки", "папок"]),
        Edit => ("Edited", "file", "Изменил", ["файл", "файла", "файлов"]),
        Create => ("Created", "file", "Создал", ["файл", "файла", "файлов"]),
        Delete => ("Deleted", "file", "Удалил", ["файл", "файла", "файлов"]),
        WebSearch => ("Ran", "web search", "Выполнил", ["поиск в сети", "поиска в сети", "поисков в сети"]),
        WebFetch => ("Fetched", "page", "Загрузил", ["страницу", "страницы", "страниц"]),
        SpawnAgent => ("Started", "agent", "Запустил", ["агента", "агентов", "агентов"]),
        AgentMessage => ("Sent", "message", "Отправил", ["сообщение", "сообщения", "сообщений"]),
        TaskControl => ("Managed", "task", "Обработал", ["задачу", "задачи", "задач"]),
        Tool => ("Used", "tool", "Использовал", ["инструмент", "инструмента", "инструментов"]),
    };
    if ru {
        let form = forms[plural(n)];
        if n == 1 {
            format!("{action} {form}")
        } else {
            format!("{action} {n} {form}")
        }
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

fn service(title: &str) -> Option<String> {
    let (server, _) = title.split_once('/')?;
    let words = server.trim().trim_start_matches("mcp__").trim_start_matches("codex_apps__");
    let name = words
        .split(['_', '-', ' '])
        .filter(|s| !s.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().into_iter().flat_map(char::to_uppercase).chain(chars).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!name.is_empty()).then_some(name)
}

#[derive(Default)]
pub(super) struct Summary {
    totals: WorkSummary,
    denied: u32,
    cancelled: u32,
    unknown: u32,
    running: u32,
    background_starts: u32,
    background_finishes: u32,
    background_running: bool,
    waited: bool,
    services: Vec<String>,
    icon: Option<Glyph>,
}

fn waits_for_agents(op: &Operation) -> bool {
    op.kind == OperationKind::TaskControl && matches!(op.title.as_str(), "wait" | "wait_agent" | "waitAgent" | phrase!("waiting for agents", "ожидание агентов"))
}

impl Summary {
    fn new(g: &WorkGroup) -> Self {
        use OperationStatus::*;
        let mut summary = Self { icon: Some(activity::icon(g)), ..Self::default() };
        summary.totals = g.summary_for(|r| {
            if r.operation.background && r.operation.kind == OperationKind::Command && matches!(r.result.status, Running | Succeeded) {
                if r.result.status == Succeeded && r.result.exit_code.is_some() {
                    summary.background_finishes += 1;
                } else {
                    summary.background_starts += 1;
                    summary.background_running |= r.result.status == Running;
                }
                return false;
            }
            match r.result.status {
                Succeeded if waits_for_agents(&r.operation) => summary.waited = true,
                Succeeded if r.operation.kind == OperationKind::Tool => {
                    let Some(name) = service(&r.operation.title) else { return true };
                    if !summary.services.contains(&name) && summary.services.len() < 3 {
                        summary.services.push(name);
                    }
                }
                Succeeded if r.operation.kind == OperationKind::Read && g.images.iter().any(|i| i.operation.as_ref() == Some(&r.key)) => {}
                Succeeded => return true,
                Denied => summary.denied += 1,
                Cancelled => summary.cancelled += 1,
                Unknown => summary.unknown += 1,
                Running => summary.running += 1,
                Failed => {}
            }
            false
        });
        summary.totals.parts.sort_by_key(|item| match item.kind {
            OperationKind::Tool | OperationKind::WebSearch => 0,
            OperationKind::Command => 2,
            _ => 1,
        });
        summary
    }

    pub fn weight(&self) -> usize {
        let parts = &self.totals.parts;
        size_of::<Self>() + 16 + self.services.iter().map(|name| size_of::<String>() + name.capacity()).sum::<usize>() + if parts.spilled() { parts.capacity() * size_of::<SummaryPart>() } else { 0 }
    }
}

fn parts(g: &WorkGroup, summary: &Summary, ru: bool, root: &str) -> Vec<String> {
    let Summary { ref totals, denied, cancelled, unknown, running, background_starts, background_finishes, .. } = *summary;
    let mut list = Vec::new();
    for name in &summary.services {
        list.push(if ru { format!("Использовал {name}") } else { format!("Used {name}") });
    }
    for item in &totals.parts {
        let n = item.count;
        if n > 0 {
            list.push(part(item.kind, n, ru))
        }
    }
    for (count, en, one, many) in [(background_starts, "started", "запущена", "запущено"), (background_finishes, "finished", "завершена", "завершено")] {
        if count == 0 {
            continue;
        }
        list.push(if ru {
            let form = plural(count);
            format!("{} {count} {}", if form == 0 { one } else { many }, ["фоновая команда", "фоновые команды", "фоновых команд"][form])
        } else {
            format!("{en} {count} background command{}", if count == 1 { "" } else { "s" })
        })
    }
    for (count, en, rus) in [(unknown, "unknown", "без результата"), (cancelled, "cancelled", "отменено"), (denied, "denied", "отклонено")] {
        if count > 0 {
            list.push(if ru { format!("{rus} {count}") } else { format!("{count} {en}") })
        }
    }
    if let Some(i) = totals.active {
        let op = &g.operations[i].operation;
        let mut current = if waits_for_agents(op) {
            if ru { "ожидание агентов" } else { "waiting for agents" }.into()
        } else if op.kind == OperationKind::Command {
            let cmd = input(op, "", ru);
            let name = if cmd.is_empty() { pick(&op.title, ru) } else { cmd };
            format!("{} {}", if ru { "выполняется" } else { "running" }, short(&name, 128)).trim_end().to_string()
        } else if op.kind == OperationKind::Tool {
            service(&op.title).map_or_else(|| if ru { "использует инструмент" } else { "using a tool" }.to_owned(), |name| if ru { format!("использует {name}") } else { format!("using {name}") })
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
    if !g.images.is_empty() {
        let count = g.images.len();
        list.push(if ru {
            let form = plural(count as u32);
            format!("Просмотрено {count} {}", ["изображение", "изображения", "изображений"][form])
        } else {
            format!("Viewed {count} image{}", if count == 1 { "" } else { "s" })
        });
    }
    if summary.waited && list.is_empty() {
        list.push(if ru { "ожидание агентов завершено" } else { "finished waiting for agents" }.into());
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
    let role = TextRole::Control;
    while parts.len() > 1 && ui.measure(&parts.join(" · "), role) > width {
        parts.remove(0);
    }
    let mut joined = parts.join(" · ");
    if let Some(c) = joined.chars().next() {
        joined.replace_range(..c.len_utf8(), &c.to_uppercase().to_string())
    }
    truncate(ui, joined, width)
}

pub(super) fn truncate<B: TextBackend>(ui: &mut Ui<'_, B>, mut joined: String, width: f32) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let role = TextRole::Control;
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
        let parts = if group.agents.is_empty() { parts(group, summary, self.ui.russian, &self.context.root.path) } else { Vec::new() };
        let WorkSummary { added, removed, failed, .. } = summary.totals;
        let active = summary.running > 0 || summary.background_running;
        let icon = summary.icon;
        let mut tail = Vec::new();
        let single = expanded
            && match group.operations.as_slice() {
                [op] if op.result.changes.len() == 1 => is_edit(op) || self.state.expanded.contains(&Expanded { block, operation: Some(0) }),
                _ => false,
            };
        let show_counts = (added > 0 || removed > 0) && !single;
        if show_counts {
            tail.push((format!("+{added}"), p.green));
            tail.push((format!("−{removed}"), p.red))
        }
        if failed > 0 {
            tail.push((format!("{failed} {}", self.say("failed", "с ошибкой")), p.red))
        }
        let row = self.rect(26.);
        let gap = self.px(7.);
        let role = TextRole::Control;
        let start = if group.agents.is_empty() {
            let color = if failed > 0 {
                p.red
            } else if active {
                p.blue
            } else {
                p.secondary
            };
            self.item(Rect::new(0., row.y, self.px(16.), row.h), Draw::Glyph(icon.unwrap_or(Glyph::Context), color), None);
            self.px(22.)
        } else {
            self.agent_icons(&group.agents, row)
        };
        let mut x = start;
        let mut suffix = tail.iter().map(|(s, _)| self.ui.measure(s, role) + gap).sum::<f32>();
        let room = self.w - self.px(20.) - x;
        if show_counts && (suffix > self.w * 0.58 || self.ui.measure(&parts.join(" · "), role) > room - suffix) {
            for (s, _) in tail.drain(..2) {
                suffix -= self.ui.measure(&s, role) + gap
            }
        }
        let line = activity::AgentLine::new(self.ui, &group.agents, room - suffix);
        let text = if group.agents.is_empty() { fit(self.ui, parts, room - suffix) } else { truncate(self.ui, line.text.clone(), room - suffix) };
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
        self.agent_links(&group.agents, line, Rect::new(start, row.y, width, row.h));
        self.y = row.bottom();
        if !expanded {
            return;
        }
        self.thumbnails(&group.images);
        self.agent_details(&group.agents);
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
            let single_file = is_edit(record) && record.result.changes.len() == 1;
            if single_file {
                let change = &record.result.changes[0];
                let leaf = operation(index, OperationField::Diff, 0);
                self.file_header(change, record.operation.cwd.as_deref(), leaf, Some((expand, record)));
                if open {
                    self.details(index, record, true);
                }
                continue;
            }
            let details =
                record.operation.kind == OperationKind::Command || record.operation.input.is_some() || record.operation.cwd.is_some() || !record.operation.paths.is_empty() || record.result.error.is_some() || !record.result.changes.is_empty() || record.output.end() > 0;
            let area = self.rect(26.);
            if area.bottom() > self.window.start && area.y < self.window.end {
                let c = match record.result.status {
                    OperationStatus::Running => p.blue,
                    OperationStatus::Succeeded => p.green,
                    OperationStatus::Failed | OperationStatus::Denied => p.red,
                    _ => p.secondary,
                };
                if details {
                    self.item(Rect::new(gap, self.y, self.px(12.), area.h), Draw::Toggle(open, p.secondary), None);
                }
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
                let title = if record.result.changes.len() > 1 && is_edit(record) {
                    let n = record.result.changes.len();
                    if self.ui.russian {
                        format!("Файлы · {n}")
                    } else {
                        format!("Files · {n}")
                    }
                } else {
                    short(relative(&title, &self.context.root.path), 512)
                };
                let l = self.cache.layout(self.ui, LayoutText::Plain(&title, 0), cache::Format { width: right - x, role, color, wrap: false }, None, self.stats);
                self.item(Rect::new(x, self.y + (area.h - l.layout.height()) / 2., right - x, l.layout.height()), Draw::Text(operation(index, OperationField::Title, 0), l), None);
                if details {
                    self.item(area, Draw::Area, Some(Action::Expand(expand)));
                }
            }
            self.y += area.h;
            if open && details {
                self.details(index, record, false)
            }
        }
    }

    fn details(&mut self, index: u32, record: &OperationRecord, single_file: bool) {
        use OperationField::*;
        let p = self.ui.palette;
        let block = self.block.id;
        let op = &record.operation;
        let gap = self.px(6.);
        let has_diff = is_edit(record) && record.result.changes.iter().any(|c| c.diff.is_some());
        if op.input.is_some() && !has_diff {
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
        for path in op.paths.iter().filter(|path| !record.result.changes.iter().any(|change| change.path == **path || change.moved_to.as_ref() == Some(*path))).take(6) {
            self.path_row(path, op.cwd.as_deref());
        }
        let output = &record.output;
        if output.end() > 0 {
            self.field(&pick(&output.text, self.ui.russian), operation(index, Output, 0), output.dropped, "")
        }
        let changes = &record.result.changes;
        let limit = if self.interact.more.contains(&(block, index)) { changes.len() } else { 6 };
        for (part, change) in changes.iter().take(limit).enumerate() {
            let leaf = operation(index, Diff, part as u16);
            if !single_file && !self.file_header(change, op.cwd.as_deref(), leaf, None) {
                continue;
            }
            if let Some(diff) = &change.diff {
                self.field(diff, leaf, 0, "diff");
                self.y += self.px(4.);
            }
        }
        if changes.len() > limit {
            self.button(self.rect(24.), format!("{} {}", self.say("Show more", "Показать ещё"), changes.len() - limit), Action::More(block, index));
            self.y += self.px(24.);
        }
        if has_diff && op.input.is_some() {
            let name = self.say("Copy tool input", "Копировать входные данные");
            let width = (self.ui.measure(name, TextRole::Caption) + self.px(16.)).min(self.w);
            self.button(Rect::new(0., self.y, width, self.px(24.)), name, Action::RawInput(block, index));
            self.y += self.px(24.);
        }
        if let Some(err) = &record.result.error {
            let err = pick(err, self.ui.russian);
            if err.len() >= 65533 {
                self.field(&err, operation(index, Error, 0), 0, "")
            } else {
                self.text(LayoutText::Plain(&err, 0), TextRole::Control, p.red, 0., self.w, operation(index, Error, 0));
            }
        }
        self.y += gap;
    }

    fn path_row(&mut self, path: &str, cwd: Option<&str>) {
        let root = &self.context.root.path;
        let path = full(path, cwd.unwrap_or(root));
        let row = self.rect(26.);
        let w = row.h;
        let name = relative(&path, root);
        self.item(Rect::new(0., self.y, (self.w - 2. * w).max(1.), row.h), Draw::Label(name.to_owned(), TextRole::Control, self.ui.palette.blue), Some(Action::Link(path.clone(), None)));
        self.icon(Rect::new(self.w - 2. * w, self.y, w, w), Glyph::CopyPath, Action::CopyPath(path.clone()));
        self.icon(Rect::new(self.w - w, self.y, w, w), Glyph::Menu, Action::Link(path, None));
        self.y += row.h;
    }

    fn file_header(&mut self, change: &FileChange, cwd: Option<&str>, leaf: Leaf, unified: Option<(Expanded, &OperationRecord)>) -> bool {
        let block = self.block.id;
        let p = self.ui.palette;
        let root = &self.context.root.path;
        let name = change.moved_to.as_deref().unwrap_or(&change.path);
        let path = full(name, cwd.unwrap_or(root));
        let (action, open) = match unified {
            Some((expand, _)) => (Some(Action::Expand(expand)), self.state.expanded.contains(&expand)),
            None if change.diff.is_some() => (Some(Action::FoldFile(block, leaf)), !self.interact.folded_files.contains(&(block, leaf))),
            None => (None, true),
        };
        let row = self.rect(28.);
        let gap = self.px(6.);
        let w = self.px(26.);
        let label = relative(&path, root);
        let title = if change.moved_to.is_some() { format!("{} → {label}", relative(&change.path, root)) } else { label.to_owned() };
        let counts = [(format!("+{}", change.added), p.green), (format!("−{}", change.removed), p.red)].map(|(s, c)| {
            let width = self.ui.measure(&s, TextRole::Caption).ceil() + gap;
            (s, c, width)
        });
        let suffix = counts.iter().map(|(_, _, width)| width).sum::<f32>();
        let count = if change.diff.is_some() { 3. } else { 2. };
        let buttons = self.w - count * w;
        let mut x = if action.is_some() { self.px(16.) } else { gap };
        let start = x + self.px(22.);
        let stacked = buttons - suffix - start < self.px(68.);
        let height = if stacked { row.h * 2. } else { row.h };
        if self.y + height < self.window.start || self.y > self.window.end {
            self.y += height;
            return open;
        }
        let icon = if name.rsplit_once('.').is_some_and(|(_, ext)| crate::markdown::syntax::language(ext).is_some()) { Glyph::Source } else { Glyph::Document };
        let color = match unified.map(|(_, r)| r.result.status) {
            Some(OperationStatus::Failed | OperationStatus::Denied) => p.red,
            Some(OperationStatus::Running) => p.blue,
            Some(OperationStatus::Succeeded) => p.green,
            _ => p.secondary,
        };
        let room = ((if stacked { self.w } else { buttons - suffix }) - start - gap).max(1.);
        let short = if self.ui.measure(&title, TextRole::Control) <= room { title.clone() } else { label.rsplit(['/', '\\']).next().unwrap_or(label).to_owned() };
        let header_width = if stacked { self.w } else { buttons };
        let hit = Rect::new(0., self.y, header_width, row.h);
        if action.is_some() {
            self.item(Rect::new(0., self.y, x, row.h), Draw::Toggle(open, p.secondary), None);
        }
        self.item(Rect::new(x, self.y, self.px(16.), row.h), Draw::Glyph(icon, color), None);
        self.label(Rect::new(start, self.y, room, row.h), short, TextRole::Control, p.text);
        self.item(hit, Draw::Target(title, Some(path.clone()), None), action.or_else(|| Some(Action::Link(path.clone(), None))));
        if stacked {
            self.y += row.h;
        }
        x = if stacked { gap } else { buttons - suffix };
        for (text, c, width) in counts {
            self.label(Rect::new(x, self.y, width, row.h), text, TextRole::Caption, c);
            x += width;
        }
        let y = self.y;
        let button = |n: f32| Rect::new(row.w - n * w, y, w, row.h);
        if change.diff.is_some() {
            self.icon(button(3.), Glyph::CopyDiff, Action::Copy(pos(block, leaf, 0), pos(block, leaf, u64::MAX)));
        }
        self.icon(button(2.), Glyph::CopyPath, Action::CopyPath(path.clone()));
        self.icon(button(1.), Glyph::Open, Action::Link(path, None));
        self.y += row.h;
        open
    }

    fn field(&mut self, text: &str, leaf: Leaf, base: u64, language: &str) {
        let p = self.ui.palette;
        let block = self.block.id;
        if language != "diff" {
            let name = match leaf {
                Leaf::Operation { field: OperationField::Input, .. } if language == "sh" => self.say("Command", "Команда"),
                Leaf::Operation { field: OperationField::Input, .. } => self.say("Input", "Ввод"),
                Leaf::Operation { field: OperationField::Error, .. } => self.say("Error", "Ошибка"),
                _ => self.say("Output", "Вывод"),
            };
            let row = self.rect(26.);
            self.label(row, name, TextRole::Caption, p.secondary);
            let action = match leaf {
                Leaf::Operation { index, field: OperationField::Input, .. } if language == "tool" => Action::RawInput(block, index),
                _ => Action::Copy(pos(block, leaf, 0), pos(block, leaf, u64::MAX)),
            };
            self.icon(Rect::new(self.w - row.h, self.y, row.h, row.h), Glyph::Copy, action);
            self.y += row.h;
        }
        let page = self.interact.pages.get(&(block, leaf)).copied();
        let loaded = page.and_then(|from| self.context.page(block, leaf, self.block.revision, from));
        let (shown, offset) = loaded.map_or((text, base), |p| (p.text.as_ref(), p.from));
        let content = if language == "diff" { copy::changed_lines(shown) } else { shown };
        let file = match (&self.block.body, leaf) {
            (Body::Work(group), Leaf::Operation { index, field: OperationField::Diff, part }) => group.operations.get(index as usize).and_then(|r| r.result.changes.get(part as usize)).map(|c| c.moved_to.as_deref().unwrap_or(&c.path)),
            _ => None,
        };
        self.listing(Listing { text: content, leaf, base: offset as usize + shown.len() - content.len(), language, file, lines: None, max_height: Some(self.px(240.)), fold: true });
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

fn is_edit(record: &OperationRecord) -> bool {
    matches!(record.operation.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete)
}

#[cfg(test)]
pub(super) fn summary<B: TextBackend>(ui: &mut Ui<'_, B>, g: &WorkGroup, width: f32) -> String {
    let list = parts(g, &Summary::new(g), ui.russian, "");
    fit(ui, list, width)
}
