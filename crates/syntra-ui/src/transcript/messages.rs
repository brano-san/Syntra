use super::*;
use syntra_core::transcript::Delivery;

pub(super) fn original(doc: &Document, id: BlockId, codex: bool, ru: bool) -> CopyResult {
    match doc.block(id).map(|b| &b.body) {
        Some(Body::User { text, .. }) if !text.is_empty() => CopyResult::Ready(text.to_string()),
        Some(Body::Assistant { text, .. }) if !text.is_empty() => CopyResult::Ready(if codex { syntra_core::directives::readable_localized(text, ru).into_owned() } else { text.clone() }),
        _ => CopyResult::Empty,
    }
}

pub(super) fn source(doc: &Document, from: TextPosition, to: TextPosition) -> Option<CopyResult> {
    if from.block != to.block || from.leaf != Leaf::Text || to.leaf != Leaf::Text {
        return None;
    }
    let Body::Assistant { text, .. } = &doc.block(from.block)?.body else { return None };
    Some(CopyResult::Ready(text.get(from.byte as usize..to.byte as usize)?.to_owned()))
}

pub(crate) fn stamp(ms: i64, offset: i64, ru: bool) -> (String, String) {
    let (mut time, mut full) = (String::new(), String::new());
    write_stamp(ms, offset, ru, &mut time, &mut full);
    (time, full)
}

pub(super) fn write_stamp(ms: i64, offset: i64, ru: bool, time: &mut String, full: &mut String) {
    time.clear();
    full.clear();
    let local = ms.saturating_add(offset);
    let minutes = local.div_euclid(60_000).rem_euclid(1440);
    let _ = write!(time, "{:02}:{:02}", minutes / 60, minutes % 60);
    let day = local.div_euclid(86_400_000) + 719468;
    let era = day.div_euclid(146097);
    let days = day.rem_euclid(146097);
    let y = (days - days / 1460 + days / 36524 - days / 146096) / 365;
    let doy = days - (365 * y + y / 4 - y / 100);
    let m = (5 * doy + 2) / 153;
    let d = doy - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = y + era * 400 + i64::from(month < 3);
    let _ = if ru { write!(full, "{d:02}.{month:02}.{year}") } else { write!(full, "{year}-{month:02}-{d:02}") };
    let sign = if offset < 0 { '-' } else { '+' };
    let delta = offset.unsigned_abs() / 60000;
    let _ = write!(full, " · {time} UTC{sign}{:02}:{:02}", delta / 60, delta % 60);
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub(super) fn activity_row(&mut self, kind: syntra_core::directives::Kind, title: &Rich) {
        use syntra_core::directives::Kind;
        let glyph = match kind {
            Kind::BrowserComplete => icons::Glyph::Globe,
            Kind::ArtifactTemplate => icons::Glyph::Template,
            Kind::CodeComment => icons::Glyph::Source,
            Kind::GitStage | Kind::GitCommit | Kind::GitCreateBranch | Kind::GitPush | Kind::GitCreatePr => icons::Glyph::Terminal,
            Kind::FileCitation => icons::Glyph::Document,
            Kind::Automation | Kind::Followup => icons::Glyph::Context,
        };
        let role = TextRole::Control;
        let color = self.ui.palette.secondary;
        let left = self.px(22.);
        self.item(Rect::new(0., self.y, self.px(16.), self.ui.line_height(role)), Draw::Glyph(glyph, color), None);
        self.text(LayoutText::Styled(title), role, color, left, (self.w - left).max(1.), Leaf::Text);
    }

    pub(super) fn message_actions(&mut self) {
        let (user, resend, copy) = match &self.block.body {
            Body::User { delivery, text, steering, .. } => (true, !steering && *delivery == Delivery::Accepted && self.state.stream.is_none(), !text.is_empty()),
            Body::Assistant { complete: true, text, .. } => (false, false, !text.is_empty()),
            _ => return,
        };
        let h = self.px(28.);
        let width = (self.ui.measure("00:00", TextRole::Caption) + self.px(8.)).ceil();
        let show_time = self.block.at_ms > 0 && self.w >= width + h * 2.;
        let metrics = matches!(&self.block.body, Body::Assistant { summary: Some(_), duration_ms: Some(_), .. });
        let tools = h * (u8::from(resend) + u8::from(copy) + u8::from(metrics)) as f32;
        self.y += self.px(2.);
        let mut x = if user { (self.w - tools - if show_time { width } else { 0. }).max(0.) } else { 0. };
        if show_time {
            self.item(Rect::new(x, self.y, width, h), Draw::Time(self.block.at_ms), Some(Action::Timestamp(self.block.id)));
            x += width;
        }
        if let Body::Assistant { duration_ms: Some(ms), ref summary, .. } = self.block.body {
            let time = if ms < 1000 { self.say("<1s", "<1 с").to_owned() } else { progress::elapsed(ms, self.ui.russian) };
            let label = format!("{} {time}", self.say("Worked for", "Время работы"));
            let mut line = label.clone();
            if let Some(stats) = summary {
                if let Some(n) = stats.files {
                    let unit = if self.ui.russian {
                        match (n % 100, n % 10) {
                            (11..=14, _) => "файлов",
                            (_, 1) => "файл",
                            (_, 2..=4) => "файла",
                            _ => "файлов",
                        }
                    } else if n == 1 {
                        "file"
                    } else {
                        "files"
                    };
                    let _ = write!(line, " · {n} {unit}");
                }
                if stats.added > 0 || stats.removed > 0 {
                    let _ = write!(line, " · +{} −{}", stats.added, stats.removed);
                }
            }
            let available = (self.w - x - tools).max(0.);
            let muted = self.ui.palette.secondary;
            let arrow = if summary.is_some() { self.px(18.) } else { 0. };
            let text = [line, label].into_iter().find(|line| self.ui.measure(line, TextRole::Caption) + arrow + 2. <= available).unwrap_or(time);
            let width = (self.ui.measure(&text, TextRole::Caption) + 2. + arrow).ceil().min(available);
            let area = Rect::new(x, self.y, width, h);
            if summary.is_some() {
                self.item(area, Draw::TurnSummary(text, self.interact.turn_details == Some(self.block.id)), Some(Action::TurnDetails(self.block.id)));
            } else {
                self.label(area, text, TextRole::Caption, muted);
            }
            x += width;
        }
        if copy {
            self.icon(Rect::new(x, self.y, h, h), icons::Glyph::CopyMessage, Action::CopyMessage(self.block.id));
            x += h;
        }
        if resend {
            self.icon(Rect::new(x, self.y, h, h), icons::Glyph::SendAgain, Action::Retry(self.block.id));
        }
        if metrics {
            self.icon(Rect::new(x, self.y, h, h), icons::Glyph::Metrics, Action::Metrics(self.block.id));
        }
        self.y += h;
        if self.interact.turn_details == Some(self.block.id) {
            if let Body::Assistant { summary: Some(stats), duration_ms: Some(ms), .. } = &self.block.body {
                self.turn_stats(stats, *ms);
            }
        }
    }

    fn turn_stats(&mut self, stats: &syntra_core::transcript::TurnSummary, ms: u64) {
        let at = |ms: i64| {
            let (time, date) = stamp(ms, self.utc_offset_ms, self.ui.russian);
            let (day, zone) = date.split_once(" · ").and_then(|(d, x)| x.split_once(' ').map(|(_, z)| (d, z))).unwrap_or((&date, ""));
            format!("{day} {time}:{:02}.{:03} {zone}", ms.div_euclid(1000).rem_euclid(60), ms.rem_euclid(1000))
        };
        let mut lines = vec![
            format!("{} · {}", self.say("Started", "Начало"), at(stats.started_ms)),
            format!("{} · {}", self.say("Finished", "Окончание"), at(stats.ended_ms)),
            format!("{} · {}.{:03} {}", self.say("Duration", "Длительность"), ms / 1000, ms % 1000, self.say("s", "с")),
        ];
        let target = match &self.context.root.target {
            syntra_core::target::Target::Local => self.say("Local", "Локально").to_string(),
            syntra_core::target::Target::Wsl(w) => format!("WSL · {}", w.distro),
        };
        lines.push([stats.model.as_deref(), stats.effort.as_deref(), Some(&target)].into_iter().flatten().collect::<Vec<_>>().join(" · "));
        if stats.commands > 0 {
            lines.push(format!("{} {} · {} {} · {} {}", self.say("Commands", "Команд"), stats.commands, self.say("Succeeded", "Успешно"), stats.succeeded, self.say("Errors", "Ошибок"), stats.failed));
        }
        if let Some(n) = stats.files {
            let mut text = format!("{} {n}", self.say("Modified files", "Изменено файлов"));
            if stats.added > 0 || stats.removed > 0 {
                let _ = write!(text, " · +{} −{} ({})", stats.added, stats.removed, self.say("sum of edits", "сумма правок"));
            }
            lines.push(text);
        }
        if let Some(n) = stats.agents {
            lines.push(format!("{} {n}", self.say("Subagents", "Подагентов")));
        }
        if let Some(tokens) = stats.usage.filter(|t| !t.partial) {
            if let Some(n) = tokens.input {
                lines.push(format!("{} {n}", self.say("Input tokens", "Входных токенов")));
            }
            if let Some(n) = tokens.output {
                lines.push(format!("{} {n}", self.say("Output tokens", "Выходных токенов")));
            }
        }
        let pad = self.px(12.);
        let y = self.y;
        for text in lines {
            self.descriptive_text(&text, TextRole::Caption, self.ui.palette.secondary, pad, (self.w - pad).max(1.));
        }
        self.item(Rect::new(0., y, self.px(1.), self.y - y), Draw::Fill(self.ui.palette.border, 0.), None);
    }
}
