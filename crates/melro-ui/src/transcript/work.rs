use super::*;
use code::Listing;
use melro_core::transcript::{WorkGroup, OperationRecord};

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

fn parts(g: &WorkGroup, ru: bool) -> (Vec<String>, u32, u32, u32) {
    let s = g.summary();
    let mut list = Vec::new();
    for item in s.parts {
        let n = item.count.saturating_sub(u32::from(s.active.is_some_and(|i| g.operations[i].operation.kind == item.kind)));
        if n > 0 {
            list.push(part(item.kind, n, ru))
        }
    }
    if let Some(i) = s.active {
        let op = &g.operations[i].operation;
        list.push(if !op.title.is_empty() {
            short(&op.title, 128)
        } else if ru {
            "выполняется".into()
        } else {
            "running".into()
        });
    }
    if list.is_empty() {
        list.push(if ru { "рассуждение".into() } else { "reasoning".into() })
    }
    (list, s.added, s.removed, s.failed)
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
        let (parts, added, removed, failed) = parts(group, self.ui.russian);
        let mut tail = Vec::new();
        if added > 0 || removed > 0 {
            tail.push((format!("+{added}"), p.green));
            tail.push((format!("−{removed}"), p.red))
        }
        if failed > 0 {
            tail.push((format!("{failed} {}", self.say("failed", "с ошибкой")), p.red))
        }
        let active = group.operations.iter().any(|r| r.result.status == OperationStatus::Running && !r.operation.background);
        let row = self.rect(26.);
        let gap = self.px(7.);
        let role = TextRole::Control;
        let mut x = 0.;
        if failed > 0 || active {
            self.item(Rect::new(0., row.y + row.h / 2. - self.px(3.), self.px(6.), self.px(6.)), Draw::Fill(if failed > 0 { p.red } else { p.blue }, self.px(3.)), None);
            x = self.px(12.);
        }
        let mut suffix = tail.iter().map(|(s, _)| self.ui.measure(s, role) + gap).sum::<f32>();
        while !tail.is_empty() && suffix > self.w * 0.58 {
            suffix -= self.ui.measure(&tail.remove(0).0, role) + gap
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
            self.plain(text, role, p.secondary, gap, self.w - gap, offset);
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
                self.item(Rect::new(gap, self.y, self.px(12.), area.h), Draw::Toggle(open, c), None);
                let mut right = self.w;
                let duration = record.result.duration_ms.map(|n| format!("{} {}", n, self.say("ms", "мс")));
                let exit = record.result.exit_code.map(|n| format!("{} {n}", self.say("exit", "код")));
                for field in [duration, exit].into_iter().flatten() {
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
                    OperationStatus::Failed => "!",
                    OperationStatus::Denied => "×",
                    OperationStatus::Cancelled => "–",
                    OperationStatus::Unknown => "?",
                    OperationStatus::Succeeded => "✓",
                };
                self.label(Rect::new(self.px(22.), self.y, self.px(13.), area.h), mark, TextRole::Caption, c);
                let x = self.px(36.);
                let title = short(&record.operation.title, 512);
                let l = self.cache.layout(self.ui, &Rich::plain(&title, 0), cache::Format { width: right - x, role, color: c, wrap: false }, None, self.stats);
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
        if let Some(cwd) = &op.cwd {
            let area = self.rect(20.);
            self.item(area, Draw::Label(cwd.clone(), TextRole::Caption, p.secondary), Some(Action::Link(cwd.clone(), None)));
            self.y += area.h;
        }
        if let Some(input) = op.input.as_deref() {
            self.field(input, operation(index, Input, 0), 0, if op.kind == OperationKind::Command { "sh" } else { "json" });
        }
        let output = &record.output;
        if output.end() > 0 {
            self.field(&output.text, operation(index, Output, 0), output.dropped, "")
        }
        if let Some(err) = &record.result.error {
            if err.len() >= 65533 {
                self.field(err, operation(index, Error, 0), 0, "")
            } else {
                self.text(&Rich::plain(err, 0), TextRole::Control, p.red, 0., self.w, operation(index, Error, 0));
            }
        }
        let changes = &record.result.changes;
        let limit = if self.interact.more.contains(&(block, index)) { changes.len() } else { 6 };
        for (part, change) in changes.iter().take(limit).enumerate() {
            let row = self.rect(24.);
            let mut x = self.w;
            for (s, c) in [(format!("−{}", change.removed), p.red), (format!("+{}", change.added), p.green)] {
                let w = self.ui.measure(&s, TextRole::Caption) + gap;
                x -= w;
                self.label(Rect::new(x, self.y, w, row.h), s, TextRole::Caption, c);
            }
            let path = change.moved_to.as_ref().unwrap_or(&change.path);
            self.item(Rect::new(0., self.y, x, row.h), Draw::Label(path.clone(), TextRole::Control, p.blue), Some(Action::Link(path.clone(), op.cwd.clone())));
            self.y += row.h;
            if let Some(diff) = &change.diff {
                self.field(diff, operation(index, Diff, part as u16), 0, "diff")
            }
        }
        if changes.len() > limit {
            self.button(self.rect(24.), format!("{} {}", self.say("Show more", "Показать ещё"), changes.len() - limit), Action::More(block, index));
            self.y += self.px(24.);
        }
        self.y += gap;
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
        let w = self.px(90.);
        self.button(Rect::new(self.w - w, self.y, w, row.h), self.say("Copy", "Копировать"), Action::Copy(pos(block, leaf, 0), pos(block, leaf, u64::MAX)));
        self.y += row.h;
        let page = self.interact.pages.get(&(block, leaf)).copied();
        let loaded = page.and_then(|from| self.context.page(block, leaf, self.block.revision, from));
        let (shown, offset) = loaded.map_or((text, base), |p| (p.text.as_ref(), p.from));
        self.listing(Listing { text: shown, leaf, base: offset as usize, language, lines: None, max_height: Some(self.px(240.)) });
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
    let (list, ..) = parts(g, ui.russian);
    fit(ui, list, width)
}
