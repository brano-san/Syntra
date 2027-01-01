use super::*;
use code::Listing;
use icons::Glyph;
use syntra_core::phrase;
use syntra_core::command_display::describe;
use syntra_core::transcript::{WorkGroup, OperationRecord, WorkSummary};
mod commands;
mod timeline;
pub(super) use timeline::{Entry, Timeline};

pub(super) fn solo(g: &WorkGroup) -> Option<&OperationRecord> {
    let [record] = g.operations.as_slice() else { return None };
    (record.operation.kind == OperationKind::Command && !record.operation.background && record.result.changes.is_empty() && g.agents.is_empty() && g.images.is_empty() && g.reasoning.is_empty()).then_some(record)
}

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

pub(crate) fn input<'a>(op: &'a Operation, root: &str, ru: bool) -> std::borrow::Cow<'a, str> {
    let raw = op.input.as_deref().unwrap_or_default();
    if op.invocation == Some(Invocation::CommandLine) && !(op.kind == OperationKind::Command && raw.starts_with('{')) {
        return raw.into();
    }
    if raw.len() <= 65536 && raw.trim_start().starts_with('{') {
        if let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(raw) {
            if op.kind == OperationKind::Command {
                if let Some(command) = fields.get("command").or_else(|| fields.get("cmd")).and_then(|v| v.as_str()) {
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
    if is_command(op) {
        raw.into()
    } else {
        pick(raw, ru)
    }
}

pub(super) fn is_command(op: &Operation) -> bool {
    op.kind == OperationKind::Command || op.invocation.is_some()
}

pub(super) fn separate_error(record: &OperationRecord) -> Option<&str> {
    let error = record.result.error.as_deref()?;
    if let Some(streams) = record.result.streams {
        let output = &record.output;
        if output.dropped == 0 && (output.text.get(..streams.stdout_end as usize) == Some(error) || output.text.get(streams.stderr_start as usize..) == Some(error)) {
            return None;
        }
    }
    Some(error)
}

pub(super) fn title(op: &Operation, root: &str, ru: bool) -> String {
    if let Some(path) = op.paths.first().filter(|_| matches!(op.kind, OperationKind::Read | OperationKind::List)) {
        let label = match (op.kind, ru) {
            (OperationKind::Read, true) => "Чтение",
            (OperationKind::Read, false) => "Read",
            (_, true) => "Обзор папки",
            (_, false) => "List files",
        };
        let path = full(path, op.cwd.as_deref().unwrap_or(root));
        let path = relative(&path, root);
        let other = op.paths.len() - 1;
        return if other == 0 { format!("{label} · {path}") } else { format!("{label} · {path} +{other}") };
    }
    if is_command(op) && op.input.is_some() {
        let line = input(op, root, ru);
        let display = describe(&line);
        if !line.is_empty() && (!display.shell.is_empty() || op.invocation.is_some()) {
            let raw = &display.command;
            let mut shown = raw[..raw.floor_char_boundary(512.min(raw.len()))].replace("\r\n", "\n").replace(['\n', '\r'], " ↵ ");
            if raw.len() > 512 {
                shown.push('…');
            }
            return shown;
        }
    }
    relative(&pick(&op.title, ru), root).to_string()
}

pub(super) fn plural(n: u32) -> usize {
    crate::strings::Lang(true).plural(n as usize)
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
        Browser => ("Ran", "browser action", "Выполнил", ["действие в браузере", "действия в браузере", "действий в браузере"]),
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
    waited: bool,
    services: Vec<(String, u32)>,
}

pub(super) fn is_automation(op: &Operation) -> bool {
    op.kind == OperationKind::Tool && op.title.strip_prefix(syntra_core::directives::AUTOMATION).is_some_and(|suffix| suffix.starts_with(" · "))
}

pub(super) fn is_sleep(op: &Operation) -> bool {
    op.kind == OperationKind::Tool && op.title == phrase!("Wait", "Пауза")
}

pub(super) fn waits_for_agents(op: &Operation) -> bool {
    op.kind == OperationKind::TaskControl && matches!(op.title.as_str(), "wait" | "wait_agent" | "waitAgent" | phrase!("waiting for agents", "ожидание агентов"))
}

impl Summary {
    fn new(g: &WorkGroup, root: &str) -> Self {
        use OperationStatus::*;
        let mut summary = Self::default();
        let inspected: HashSet<_> = g.images.iter().filter_map(|i| i.operation.as_ref()).collect();
        summary.totals = g.summary_at(root, |r| {
            if r.operation.background && r.operation.kind == OperationKind::Command && matches!(r.result.status, Running | Succeeded) {
                if r.result.status == Succeeded && r.result.exit_code.is_some() {
                    summary.background_finishes += 1;
                } else {
                    summary.background_starts += 1;
                }
                return false;
            }
            match r.result.status {
                Succeeded if waits_for_agents(&r.operation) => summary.waited = true,
                Succeeded if r.operation.kind == OperationKind::Tool => {
                    let Some(name) = service(&r.operation.title) else { return true };
                    if let Some((_, count)) = summary.services.iter_mut().find(|(service, _)| service == &name) {
                        *count += 1;
                    } else if summary.services.len() < 3 {
                        summary.services.push((name, 1));
                    } else {
                        return true;
                    }
                }
                Succeeded if r.operation.kind == OperationKind::Read && inspected.contains(&r.key) => {}
                Succeeded => return true,
                Denied => summary.denied += 1,
                Cancelled => summary.cancelled += 1,
                Unknown if r.key.as_str().starts_with("archive/tool/") => return true,
                Unknown => summary.unknown += 1,
                Running => summary.running += 1,
                Failed => return r.operation.kind == OperationKind::Command && !r.operation.background,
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
}

fn parts(g: &WorkGroup, summary: &Summary, ru: bool, root: &str) -> Vec<String> {
    let Summary { ref totals, denied, cancelled, unknown, running, background_starts, background_finishes, .. } = *summary;
    let mut list = Vec::new();
    for (name, count) in &summary.services {
        let mut label = if ru { format!("Использовал {name}") } else { format!("Used {name}") };
        if *count > 1 {
            let _ = write!(label, " × {count}");
        }
        list.push(label);
    }
    let mut changes = None;
    for item in &totals.parts {
        let n = item.count;
        if n > 0 && item.kind == OperationKind::Edit {
            changes = Some(part(item.kind, n, ru));
        } else if n > 0 {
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
            visible_controls(format!("{} {}", if ru { "выполняет" } else { "running" }, short(&describe(&name).command, 128)).trim_end().to_string())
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
            format!("Просмотрел {count} {}", ["изображение", "изображения", "изображений"][form])
        } else {
            format!("Viewed {count} image{}", if count == 1 { "" } else { "s" })
        });
    }
    list.extend(changes);
    if summary.waited && list.is_empty() {
        list.push(if ru { "ожидание агентов завершено" } else { "finished waiting for agents" }.into());
    }
    if list.is_empty() && totals.failed > 0 {
        if let Some(record) = g.operations.last() {
            let title = title(&record.operation, root, ru);
            let title = visible_controls(short(relative(&title, root), 128));
            list.push(if ru { format!("Действие · {title}") } else { format!("Action · {title}") });
        }
    }
    if list.is_empty() {
        list.push(if ru { "Рассуждение".into() } else { "Reasoning".into() })
    }
    list
}

fn short(s: &str, limit: usize) -> String {
    s[..s.floor_char_boundary(limit.min(s.len()))].replace(['\n', '\r'], " ")
}

#[cfg(test)]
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

pub(super) fn truncate<B: TextBackend>(ui: &mut Ui<'_, B>, joined: String, width: f32) -> String {
    truncate_role(ui, joined, width, TextRole::Control)
}

fn truncate_role<B: TextBackend>(ui: &mut Ui<'_, B>, mut joined: String, width: f32, role: TextRole) -> String {
    use unicode_segmentation::UnicodeSegmentation;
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
    fn operation_row(&mut self, record: &OperationRecord, index: u32, in_group: bool) {
        let block = self.block.id;
        if matches!(self.state.scroll, Scroll::Reading { at: TextPosition { block: id, leaf: Leaf::Operation { index: at, .. }, .. }, .. } if id == block && at == index) {
            self.scene.operation_anchor = Some(self.y);
        }
        let p = self.ui.palette;
        let gap = self.px(7.);
        let role = TextRole::Control;
        if is_automation(&record.operation) && record.result.status == OperationStatus::Succeeded && record.output.end() == 0 && record.result.error.is_none() {
            let text = pick(&record.operation.title, self.ui.russian);
            let left = self.px(22.);
            self.item(Rect::new(0., self.y, self.px(16.), self.ui.line_height(role)), Draw::Glyph(Glyph::Context, p.secondary), None);
            self.text(LayoutText::Plain(&text, 0), role, p.secondary, left, (self.w - left).max(1.), operation(index, OperationField::Title, 0));
            return;
        }
        let expand = Expanded::new(block, Some(index));
        let open = self.state.expanded.contains(&expand);
        let amount = self.fraction(expand, open);
        let failed = record.result.status == OperationStatus::Failed;
        let show_failure = failed && (in_group || open);
        let single_file = is_edit(record) && record.result.changes.len() == 1;
        if single_file {
            let change = &record.result.changes[0];
            let leaf = operation(index, OperationField::Diff, 0);
            self.file_header(change, record.operation.cwd.as_deref(), leaf, Some((expand, record.result.status, show_failure)));
            if amount > 0. {
                self.open_details(index, record, true, amount);
            }
            return;
        }
        let details = failed || is_command(&record.operation) || record.operation.input.is_some() || record.operation.cwd.is_some() || !record.operation.paths.is_empty() || record.result.error.is_some() || !record.result.changes.is_empty() || record.output.end() > 0;
        let area = self.rect(26.);
        if area.bottom() > self.window.start && area.y < self.window.end {
            let c = match record.result.status {
                OperationStatus::Running => p.blue,
                OperationStatus::Succeeded => p.green,
                OperationStatus::Failed | OperationStatus::Denied => p.red,
                _ => p.secondary,
            };
            if details {
                self.item(Rect::new(gap, self.y, self.px(12.), area.h), Draw::Disclosure(open, amount, p.secondary), None);
            }
            let mut right = self.w - gap;
            let duration = if is_sleep(&record.operation) && record.result.status == OperationStatus::Succeeded { None } else { self.duration(record) };
            let status = match record.result.status {
                OperationStatus::Failed if show_failure => Some(self.say("Failed", "Ошибка").to_owned()),
                OperationStatus::Denied => Some(self.say("Denied", "Отклонено").to_owned()),
                OperationStatus::Cancelled => Some(self.say("Cancelled", "Отменено").to_owned()),
                _ => None,
            };
            let exit = record.result.exit_code.filter(|_| !open && (!failed || in_group)).map(|n| format!("{} {n}", self.say("exit", "код")));
            let fields = if show_failure && open { [duration, status, exit] } else { [status, exit, duration] };
            for field in fields.into_iter().flatten() {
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
            let icon = Rect::new(self.px(22.), self.y, self.px(13.), area.h);
            if !show_failure && browser_label(record, self.ui.russian).is_some() {
                self.item(icon, Draw::Glyph(Glyph::Globe, p.secondary), None);
            } else if failed && !show_failure {
                self.item(icon, Draw::Glyph(timeline::operation_icon(record.operation.kind), p.secondary), None);
            } else {
                self.label(icon, mark, TextRole::Caption, c);
            }
            let x = self.px(if browser_label(record, self.ui.russian).is_some() { 41. } else { 36. });
            let color = if record.result.status == OperationStatus::Denied { p.red } else { p.secondary };
            let title = row_title(record, &self.context.root.path, self.ui.russian);
            let role = if is_command(&record.operation) { TextRole::Code } else { role };
            let original_len = title.len();
            let title = truncate_role(self.ui, title, right - x, role);
            let l = self.cache.layout(self.ui, LayoutText::Title(&title, original_len), cache::Format { width: right - x, role, color, wrap: false }, None, self.stats);
            self.item(Rect::new(x, self.y + (area.h - l.layout.height()) / 2., right - x, l.layout.height()), Draw::Text(operation(index, OperationField::Title, 0), l), None);
            if details {
                self.item(area, Draw::Area, Some(Action::Expand(expand)));
            }
        }
        self.y += area.h;
        if amount > 0. && details {
            self.open_details(index, record, false, amount)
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
            self.field(&shown, operation(index, Input, 0), 0, if is_command(op) { "sh" } else { "tool" });
        }
        if is_command(op) {
            self.command_metadata(record);
        } else if let Some(code) = record.result.exit_code {
            let row = self.rect(23.);
            self.label(row, format!("{} {code}", self.say("Exit code", "Код выхода")), TextRole::Caption, p.secondary);
            self.y += row.h;
        }
        if !is_command(op) && op.cwd.is_some() {
            let cwd = op.cwd.as_deref().unwrap_or(&self.context.root.path);
            let name = match relative(cwd, &self.context.root.path) {
                "." => cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(cwd),
                other => other,
            };
            let label = if op.cwd.is_some() { self.say("Folder", "Папка") } else { self.say("Project", "Проект") };
            let row = self.rect(24.);
            self.item(row, Draw::Label(format!("{label} · {name}"), TextRole::Caption, p.secondary), Some(Action::Link(cwd.into(), None)));
            self.y += row.h;
        }
        for path in op.paths.iter().filter(|path| !record.result.changes.iter().any(|change| change.path == **path || change.moved_to.as_ref() == Some(*path))).take(6) {
            self.path_row(path, op.cwd.as_deref());
        }
        let output = &record.output;
        if output.end() > 0 && !self.streams(record, operation(index, Output, 0)) {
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
        let wrapped = is_command(op) && op.invocation == Some(Invocation::CommandLine) && op.input.as_deref().is_some_and(|raw| raw.starts_with('{') && raw != input(op, &self.context.root.path, self.ui.russian));
        if (has_diff || wrapped) && op.input.is_some() {
            let name = self.say("Copy tool input", "Копировать входные данные");
            let width = (self.ui.measure(name, TextRole::Caption) + self.px(16.)).min(self.w);
            self.button(Rect::new(0., self.y, width, self.px(24.)), name, Action::RawInput(block, index));
            self.y += self.px(24.);
        }
        if let Some(err) = separate_error(record) {
            let err = pick(err, self.ui.russian);
            if err.len() >= 65533 {
                self.field(&err, operation(index, Error, 0), 0, "")
            } else {
                self.text(LayoutText::Plain(&err, 0), TextRole::Control, p.text, 0., self.w, operation(index, Error, 0));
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

    fn file_header(&mut self, change: &FileChange, cwd: Option<&str>, leaf: Leaf, unified: Option<(Expanded, OperationStatus, bool)>) -> bool {
        let block = self.block.id;
        let p = self.ui.palette;
        let root = &self.context.root.path;
        let name = change.moved_to.as_deref().unwrap_or(&change.path);
        let path = full(name, cwd.unwrap_or(root));
        let (action, open) = match unified {
            Some((expand, ..)) => (Some(Action::Expand(expand)), self.state.expanded.contains(&expand)),
            None if change.diff.is_some() => (Some(Action::FoldFile(block, leaf)), !self.interact.folded_files.contains(&(block, leaf))),
            None => (None, true),
        };
        let row = self.rect(28.);
        let gap = self.px(6.);
        let w = self.px(26.);
        let label = relative(&path, root);
        let mut title = file_title(change, label, root);
        let counts = [(format!("+{}", change.added), p.green), (format!("−{}", change.removed), p.red)].map(|(s, c)| {
            let width = self.ui.signed_width(&s) + gap;
            (s, c, width)
        });
        let suffix = counts.iter().map(|(_, _, width)| width).sum::<f32>();
        let count = if change.diff.is_some() { 4. } else { 2. };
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
        let color = match unified.map(|(_, status, _)| status) {
            Some(OperationStatus::Denied) => p.red,
            Some(OperationStatus::Running) => p.blue,
            Some(OperationStatus::Succeeded) => p.green,
            _ => p.secondary,
        };
        let room = ((if stacked { self.w } else { buttons - suffix }) - start - gap).max(1.);
        let mut short = if self.ui.measure(&title, TextRole::Control) <= room { title.clone() } else { label.rsplit(['/', '\\']).next().unwrap_or(label).to_owned() };
        if let Some((_, _, true)) = unified {
            let prefix = self.say("Failed · ", "Ошибка · ");
            title.insert_str(0, prefix);
            short.insert_str(0, prefix);
        }
        let header_width = if stacked { self.w } else { buttons };
        let hit = Rect::new(0., self.y, header_width, row.h);
        if action.is_some() {
            self.item(Rect::new(0., self.y, x, row.h), Draw::Toggle(open, p.secondary), None);
        }
        self.item(Rect::new(x, self.y, self.px(16.), row.h), Draw::Glyph(icon, color), None);
        let text = if matches!(unified, Some((_, OperationStatus::Failed, false))) { p.secondary } else { p.text };
        self.label(Rect::new(start, self.y, room, row.h), short, TextRole::Control, text);
        self.item(hit, Draw::Target(title, Some(path.clone()), None), action.or_else(|| Some(Action::Link(path.clone(), None))));
        if stacked {
            self.y += row.h;
        }
        x = if stacked { gap } else { buttons - suffix };
        for (text, c, width) in counts {
            self.item(Rect::new(x, self.y, width, row.h), Draw::Signed(text, c), None);
            x += width;
        }
        let y = self.y;
        let button = |n: f32| Rect::new(row.w - n * w, y, w, row.h);
        if change.diff.is_some() {
            self.expand_icon(button(4.), Glyph::ExpandDiff, expanded::Source::Field(leaf, None));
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
            self.expand_icon(Rect::new(self.w - row.h * 2., self.y, row.h, row.h), if language == "sh" { Glyph::ExpandCode } else { Glyph::ExpandOutput }, expanded::Source::Field(leaf, None));
            self.icon(Rect::new(self.w - row.h, self.y, row.h, row.h), Glyph::Copy, action);
            self.y += row.h;
        }
        let page = self.interact.pages.get(&(block, leaf));
        let loaded = page.and_then(|page| page.resolve(self.context, self.block, leaf));
        let (shown, offset) = loaded.map_or((text, base), |p| (p.text.as_ref(), p.from));
        let content = if language == "diff" && offset == 0 { copy::changed_lines(shown) } else { shown };
        let file = match (&self.block.body, leaf) {
            (Body::Work(group), Leaf::Operation { index, field: OperationField::Diff, part }) => group.operations.get(index as usize).and_then(|r| r.result.changes.get(part as usize)).map(|c| c.moved_to.as_deref().unwrap_or(&c.path)),
            _ => None,
        };
        self.mapped_listing(Listing { text: content, leaf, base: offset as usize + shown.len() - content.len(), language, file, lines: None, max_height: Some(self.px(240.)), fold: true }, None, offset != 0);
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
        } else if let Some(failed) = page.filter(|p| p.failed) {
            let w = (row.w - gap) / 2.;
            self.button(Rect { w, ..row }, self.say("Retry loading", "Повторить загрузку"), Action::Page(block, leaf, failed.from));
            self.button(Rect { x: row.x + w + gap, w, ..row }, self.say("Close", "Закрыть"), Action::Page(block, leaf, u64::MAX));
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

pub(super) fn is_edit(record: &OperationRecord) -> bool {
    matches!(record.operation.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete)
}

fn file_title(change: &FileChange, label: &str, root: &str) -> String {
    if change.moved_to.is_some() {
        format!("{} → {label}", relative(&change.path, root))
    } else {
        label.to_owned()
    }
}

const BROWSER_HOST: &str = phrase!("Browser access host unavailable", "Хост доступа к браузеру недоступен");
fn browser_label(record: &OperationRecord, ru: bool) -> Option<&'static str> {
    if !matches!(record.operation.kind, OperationKind::Tool | OperationKind::Browser) {
        return None;
    }
    let (server, tool) = record.operation.title.split_once('/')?;
    let (en, ru_label) = match (server, tool) {
        ("cua_repl" | "mcp__cua_repl", "js") if record.output.text.lines().any(|line| line.trim() == "The browser access host is unavailable") || record.result.error.as_deref() == Some(BROWSER_HOST) => {
            ("Browser access host unavailable", "Хост доступа к браузеру недоступен")
        }
        ("syntra_playwright" | "playwright", tool) => match tool {
            "browser_navigate" => ("Open page", "Открытие страницы"),
            "browser_snapshot" => ("Inspect page", "Просмотр страницы"),
            "browser_take_screenshot" => ("Capture screenshot", "Снимок страницы"),
            "browser_type" => ("Enter text", "Ввод текста"),
            "browser_click" => ("Click on page", "Нажатие на странице"),
            "browser_close" => ("Close browser", "Закрытие браузера"),
            _ if tool.starts_with("browser_") => ("Browser action", "Действие в браузере"),
            _ => return None,
        },
        _ if record.operation.kind == OperationKind::Browser => ("Browser action", "Действие в браузере"),
        _ => return None,
    };
    Some(if ru { ru_label } else { en })
}

pub(super) fn row_title(record: &OperationRecord, root: &str, ru: bool) -> String {
    if is_sleep(&record.operation) {
        if record.result.status == OperationStatus::Succeeded {
            if let Some(ms) = record.result.duration_ms {
                return format!("{} {}", if ru { "Ожидание заняло" } else { "Wait lasted" }, progress::elapsed(ms, ru));
            }
            return if ru { "Ожидание завершено" } else { "Wait finished" }.into();
        }
        if matches!(record.result.status, OperationStatus::Cancelled | OperationStatus::Denied) {
            return if ru { "Ожидание отменено" } else { "Wait cancelled" }.into();
        }
        if record.result.status == OperationStatus::Failed {
            return if ru { "Ожидание прервано" } else { "Wait interrupted" }.into();
        }
        return if ru { "Ожидание по таймеру" } else { "Timed wait" }.into();
    }
    if let Some(label) = browser_label(record, ru) {
        return label.into();
    }
    if let [change] = record.result.changes.as_slice() {
        if is_edit(record) {
            let path = full(change.moved_to.as_deref().unwrap_or(&change.path), record.operation.cwd.as_deref().unwrap_or(root));
            return file_title(change, relative(&path, root), root);
        }
    }
    let n = record.result.changes.len();
    if n > 1 && is_edit(record) {
        return format!("{} · {n}", if ru { "Файлы" } else { "Files" });
    }
    short(&title(&record.operation, root, ru), 512)
}

#[cfg(test)]
pub(super) fn summary<B: TextBackend>(ui: &mut Ui<'_, B>, g: &WorkGroup, width: f32) -> String {
    let list = parts(g, &Summary::new(g, ""), ui.russian, "");
    fit(ui, list, width)
}
