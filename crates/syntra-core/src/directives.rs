use std::borrow::Cow;
use std::ops::Range;

const DIRECTIVES: &[(&str, Kind)] = &[
    ("::browser-complete{", Kind::BrowserComplete),
    ("::artifact-template{", Kind::ArtifactTemplate),
    ("::code-comment{", Kind::CodeComment),
    (":::code-comment{", Kind::CodeComment),
    ("::git-stage{", Kind::GitStage),
    ("::git-commit{", Kind::GitCommit),
    ("::git-create-branch{", Kind::GitCreateBranch),
    ("::git-push{", Kind::GitPush),
    ("::git-create-pr{", Kind::GitCreatePr),
    (":codex-file-citation{", Kind::FileCitation),
    ("::codex-file-citation{", Kind::FileCitation),
    (":::codex-file-citation{", Kind::FileCitation),
    (":codex-followup[", Kind::Followup),
];
const GENUI: &str = "\u{e200}genui\u{e202}";
const GENUI_END: char = '\u{e201}';
const MAX_LINE: usize = 4096;
const MAX_REFERENCE: usize = 32 << 10;
const MAX_ACTIVITIES: usize = 256;
const MAX_ATTRIBUTES: usize = 32;

pub const AUTOMATION: &str = crate::phrase!("Automation", "Автоматизация");

fn interrupted_reference(ru: bool) -> &'static str {
    if ru {
        "Содержимое не получено"
    } else {
        "Content not received"
    }
}

type Fields = std::collections::BTreeMap<String, serde::de::IgnoredAny>;

fn private_end(window: &str) -> Option<usize> {
    let body = window.split('\u{e200}').next()?.split("\n\n").next()?;
    let at = body.rfind("jawbone_id")?;
    Some(at + body[at..].find('\n').unwrap_or(body.len() - at))
}

fn automation_reference(body: &str, ru: bool) -> Option<&'static str> {
    if !body.contains("display_automation") && !body.contains("jawbone_id") && !body.contains("list_automations") {
        return None;
    }
    if let Some(json) = (body.len() <= MAX_LINE).then(|| serde_json::from_str::<serde_json::Value>(body).ok()).flatten() {
        if json.get("list_automations").is_some() {
            return Some(if ru { "Список автоматизаций недоступен" } else { "Automation list unavailable" });
        }
        let known = json.get("display_automation").is_some() || json.get("jawbone_id").is_some() || ["name", "command", "type"].iter().any(|key| json[*key] == "display_automation");
        if !known {
            return None;
        }
    }
    Some(if ru { "Автоматизация · нет данных" } else { "Automation · details unavailable" })
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    Automation,
    BrowserComplete,
    ArtifactTemplate,
    CodeComment,
    GitStage,
    GitCommit,
    GitCreateBranch,
    GitPush,
    GitCreatePr,
    FileCitation,
    Followup,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Activity {
    pub kind: Kind,
    pub source: Range<usize>,
    pub title_start: usize,
    pub title: String,
}

#[derive(Default, Debug)]
pub struct Presentation {
    pub activities: Vec<Activity>,
    pub visible_end: usize,
    pub unknown: u16,
    literals: Vec<Range<usize>>,
    plain_tail: Option<usize>,
    scanned: usize,
    line_start: usize,
    streaming: bool,
    held: bool,
    literal: Literal,
}

enum Break {
    Line,
    Inside(usize),
    Held,
}

#[derive(Default, Debug, Clone)]
struct Literal {
    fence: Option<(u8, usize)>,
    code_span: usize,
    quote: bool,
    example: bool,
    closing: Option<&'static str>,
}

fn example_label(line: &str) -> bool {
    if line.len() > 96 {
        return false;
    }
    let heading = line.starts_with('#');
    let label = line.trim_matches([' ', '#', '*', '_']);
    if !heading && !label.ends_with(':') {
        return false;
    }
    let label = label.trim_end_matches(':').trim_matches([' ', '*', '_']);
    matches!(label.to_lowercase().as_str(), "example" | "examples" | "for example" | "syntax" | "directive example" | "directive syntax" | "пример" | "примеры" | "например" | "синтаксис" | "пример директивы" | "синтаксис директивы")
}

impl Literal {
    fn consume(&mut self, line: &str) {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let line = &line[indent..];
        let first = line.as_bytes().first().copied();
        if let Some((marker, width)) = self.fence {
            let count = line.bytes().take_while(|&b| b == marker).count();
            if indent <= 3 && count >= width && line[count..].trim().is_empty() {
                self.fence = None;
            }
            return;
        }
        if let Some(close) = self.closing {
            if line.as_bytes().windows(close.len()).any(|s| s.eq_ignore_ascii_case(close.as_bytes())) {
                self.closing = None;
            }
            return;
        }
        if indent <= 3 && first == Some(b'<') && self.code_span == 0 {
            for (open, close) in [("<pre", "</pre>"), ("<script", "</script>"), ("<textarea", "</textarea>"), ("<style", "</style>"), ("<!--", "-->")] {
                if line.get(..open.len()).is_some_and(|s| s.eq_ignore_ascii_case(open)) && (open == "<!--" || line[open.len()..].starts_with(['>', ' ', '\t'])) {
                    if !line.as_bytes().windows(close.len()).any(|s| s.eq_ignore_ascii_case(close.as_bytes())) {
                        self.closing = Some(close);
                    }
                    return;
                }
            }
        }
        if line.trim() == "$$" {
            self.closing = Some("$$");
            return;
        }
        if line.trim().is_empty() {
            self.code_span = 0;
            self.quote = false;
            return;
        }
        self.example = example_label(line);
        if indent > 3 || first == Some(b'\t') {
            return;
        }
        if first == Some(b'>') {
            self.quote = true;
            return;
        }
        if let Some(marker @ (b'~' | b'`')) = first {
            let count = line.bytes().take_while(|&b| b == marker).count();
            if count >= 3 && (marker != b'`' || !line[count..].contains('`')) {
                self.fence = Some((marker, count));
                self.code_span = 0;
                self.quote = false;
                return;
            }
        }
        if !line.contains('`') {
            return;
        }
        let mut bytes = line.bytes().peekable();
        while let Some(b) = bytes.next() {
            if b == b'\\' && self.code_span == 0 {
                bytes.next();
            } else if b == b'`' {
                let mut count = 1;
                while bytes.next_if_eq(&b).is_some() {
                    count += 1;
                }
                if self.code_span == 0 {
                    self.code_span = count;
                } else if self.code_span == count {
                    self.code_span = 0;
                }
            }
        }
    }

    fn active(&self) -> bool {
        self.closing.is_some() || self.fence.is_some() || self.code_span > 0 || self.quote
    }
}

fn next_reference(line: &str, cursor: &mut usize, context: &mut Literal) -> Option<usize> {
    loop {
        let at = *cursor + line[*cursor..].find('\u{e200}')?;
        let prefix = &line[*cursor..at];
        if prefix.trim_start().starts_with('>') || prefix.starts_with("    ") || prefix.starts_with('\t') {
            return None;
        }
        if !prefix.is_empty() {
            context.consume(prefix);
        }
        *cursor = at + '\u{e200}'.len_utf8();
        if !context.active() && !prefix.ends_with('\\') {
            return Some(at);
        }
    }
}

impl Presentation {
    pub fn has_rows(&self) -> bool {
        !self.activities.is_empty() || !self.literals.is_empty()
    }

    pub fn page_boundary(&self, byte: usize) -> usize {
        let i = self.activities.partition_point(|a| a.source.end <= byte);
        if let Some(activity) = self.activities.get(i).filter(|a| a.source.start < byte) {
            return activity.source.start;
        }
        let i = self.literals.partition_point(|r| r.end <= byte);
        self.literals.get(i).filter(|r| r.start < byte && r.len() <= MAX_LINE).map_or(byte, |r| r.start)
    }

    pub fn rows(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, Option<&Activity>)> {
        let first = self.activities.partition_point(|a| a.source.start < range.start);
        let mut activities = self.activities[first..].iter().peekable();
        let first = self.literals.partition_point(|r| r.end <= range.start);
        let tail = self.plain_tail.map(|at| at..self.visible_end);
        let mut literals = self.literals[first..].iter().cloned().chain(tail).map(move |r| r.start.max(range.start)..r.end.min(range.end)).filter(|r| !r.is_empty()).peekable();
        std::iter::from_fn(move || {
            let item = match (activities.peek(), literals.peek()) {
                (Some(a), literal) if literal.is_none_or(|r| a.source.start < r.start) => (a.source.clone(), activities.next()),
                _ => (literals.next()?, None),
            };
            (item.0.end <= range.end).then_some(item)
        })
    }

    pub fn scanned(&self) -> usize {
        self.scanned
    }

    pub fn heap(&self) -> usize {
        self.activities.capacity() * size_of::<Activity>() + self.literals.capacity() * size_of::<Range<usize>>() + self.activities.iter().map(|a| a.title.capacity()).sum::<usize>()
    }

    pub fn append(&mut self, text: &str, streaming: bool) {
        self.append_localized(text, streaming, false);
    }

    pub fn append_localized(&mut self, text: &str, streaming: bool, ru: bool) {
        if self.scanned == text.len() && self.streaming == streaming {
            return;
        }
        if self.scanned > text.len() || !self.streaming || !text.is_char_boundary(self.scanned) {
            *self = Self::default();
        }
        let added = &text[self.scanned..];
        if streaming && !self.held && text.len() - self.line_start > MAX_LINE && !text[self.line_start..].starts_with(':') && !added.contains(['\n', '\u{e200}', '\u{e201}']) {
            if self.visible_end == self.scanned {
                self.visible_end = text.len();
            }
            self.scanned = text.len();
            self.streaming = true;
            return;
        }
        while self.activities.last().is_some_and(|a| a.source.start >= self.line_start) {
            self.activities.pop();
        }
        if self.literals.last().is_some_and(|r| r.start == self.line_start) {
            self.literals.pop();
        }
        self.visible_end = text.len();
        let mut from = if std::mem::take(&mut self.held) { self.line_start } else { self.scanned };
        while let Some(i) = text[from..].find('\n') {
            let end = from + i;
            match self.line_break(text, end, streaming) {
                Break::Line => {
                    self.line(text, &text[self.line_start..end], false, ru);
                    self.line_start = end + 1;
                    from = self.line_start;
                }
                Break::Inside(next) => from = next,
                Break::Held => {
                    self.held = true;
                    break;
                }
            }
        }
        let tail = &text[self.line_start..];
        if tail.len() <= MAX_LINE || tail.starts_with(':') || tail.contains('\u{e200}') || !streaming {
            self.line(text, tail, streaming, ru);
        }
        self.scanned = text.len();
        self.streaming = streaming;
    }

    fn literal_row(&mut self, line: &str) {
        if self.literals.len() < MAX_ACTIVITIES {
            self.literals.push(self.line_start..self.line_start + line.len());
        } else {
            self.plain_tail = Some(self.line_start);
        }
    }

    fn line_break(&self, text: &str, end: usize, streaming: bool) -> Break {
        let line = &text[self.line_start..end];
        if self.plain_tail.is_some() || self.literal.active() || self.literal.example || !line.contains(GENUI) {
            return Break::Line;
        }
        let (mut cursor, mut context) = (0, self.literal.clone());
        while let Some(at) = next_reference(line, &mut cursor, &mut context) {
            let Some(payload) = line[at..].strip_prefix(GENUI) else { continue };
            if let Some(size) = payload.find(GENUI_END) {
                cursor = at + GENUI.len() + size + GENUI_END.len_utf8();
                continue;
            }
            let start = self.line_start + at + GENUI.len();
            let limit = text.floor_char_boundary((start + MAX_REFERENCE).min(text.len()));
            let window = &text[start..limit];
            let whole = limit == text.len();
            let mut values = serde_json::Deserializer::from_str(window).into_iter::<Fields>();
            let open = match values.next() {
                Some(Ok(_)) => {
                    let stop = start + values.byte_offset();
                    let rest = text[stop..limit].trim_start();
                    return if rest.starts_with(GENUI_END) {
                        Break::Inside(limit - rest.len() + GENUI_END.len_utf8())
                    } else if rest.is_empty() && whole && streaming {
                        Break::Held
                    } else if stop <= end {
                        Break::Line
                    } else {
                        Break::Inside(stop)
                    };
                }
                value => value.is_none_or(|value| value.is_err_and(|error| error.is_eof())),
            };
            let closed = window.find(GENUI_END).filter(|&size| !window[..size].contains('\u{e200}')).map(|size| start + size);
            let closed = closed.or_else(|| {
                let from = limit.max(self.scanned);
                text[from..].find(GENUI_END).filter(|_| open && !whole).map(|size| from + size)
            });
            return match closed {
                Some(at) => Break::Inside(at + GENUI_END.len_utf8()),
                None if open && whole && streaming => Break::Held,
                None if open => Break::Inside(text.len()),
                None => private_end(window).map(|size| start + size).filter(|stop| *stop > end).map_or(Break::Line, Break::Inside),
            };
        }
        Break::Line
    }

    fn reference(&mut self, text: &str, source: Range<usize>, label: &str) {
        let same = self.activities.last().is_some_and(|a| a.kind == Kind::Automation && text[a.source.end..source.start].trim().is_empty() && text[a.source.clone()] == text[source.clone()]);
        let title = if same { "" } else { label };
        self.activities.push(Activity { kind: Kind::Automation, title_start: source.start, source, title: title.to_owned() });
    }

    fn automation(&mut self, text: &str, line: &str, pending: bool, ru: bool) {
        let (mut cursor, mut context) = (0, self.literal.clone());
        while let Some(at) = next_reference(line, &mut cursor, &mut context) {
            let rest = &line[at..];
            let start = self.line_start + at;
            let last = text[self.line_start + line.len()..].trim().is_empty();
            let Some(payload) = rest.strip_prefix(GENUI) else {
                if GENUI.starts_with(rest) && pending {
                    self.visible_end = start;
                    return;
                }
                if GENUI.starts_with(rest) && last && self.activities.len() < MAX_ACTIVITIES {
                    self.reference(text, start..start + rest.len(), interrupted_reference(ru));
                }
                continue;
            };
            let mut interrupted = false;
            let (body, size) = if let Some((body, _)) = payload.split_once(GENUI_END) {
                (body, GENUI.len() + body.len() + GENUI_END.len_utf8())
            } else if pending {
                self.visible_end = start;
                return;
            } else {
                let bounded = &payload[..payload.floor_char_boundary(MAX_REFERENCE.min(payload.len()))];
                let mut values = serde_json::Deserializer::from_str(bounded).into_iter::<Fields>();
                let len = match values.next() {
                    Some(Ok(_)) => {
                        interrupted = last && payload[values.byte_offset()..].trim().is_empty();
                        values.byte_offset()
                    }
                    value => {
                        interrupted = last && value.is_none_or(|value| value.is_err_and(|error| error.is_eof()));
                        payload.len()
                    }
                };
                (&payload[..len], GENUI.len() + len)
            };
            let Some(label) = automation_reference(body, ru).or_else(|| interrupted.then(|| interrupted_reference(ru))) else {
                continue;
            };
            cursor = at + size;
            if self.activities.len() >= MAX_ACTIVITIES {
                return;
            }
            self.reference(text, start..start + size, label);
        }
    }

    fn line(&mut self, text: &str, line: &str, pending: bool, ru: bool) {
        if self.plain_tail.is_some() {
            if !pending && unknown(line) {
                self.unknown = self.unknown.saturating_add(1);
            }
            return;
        }
        if !self.literal.active() && line.starts_with(':') && (line.len() > MAX_LINE || self.activities.len() >= MAX_ACTIVITIES) {
            self.literal_row(line);
            return;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !self.literal.active() && !self.literal.example && line.contains('\u{e200}') {
            self.automation(text, line, pending, ru);
            if !pending {
                self.literal.consume(line);
            }
            return;
        }
        if !self.literal.active() && line.starts_with(':') && line.len() <= MAX_LINE && self.activities.len() < MAX_ACTIVITIES {
            if self.literal.example {
                self.literal_row(line);
                return;
            }
            let candidate = line.trim_end_matches([' ', '\t']);
            for &(prefix, kind) in DIRECTIVES {
                if let Some(body) = candidate.strip_prefix(prefix) {
                    if let Some((title_start, title)) = attributes(body, kind, prefix.len()) {
                        self.activities.push(Activity { kind, source: self.line_start..self.line_start + line.len(), title_start: self.line_start + title_start, title });
                        return;
                    }
                    if pending && !terminated(body, kind) {
                        self.visible_end = self.line_start;
                        return;
                    }
                    self.literal_row(line);
                    return;
                }
                if pending && prefix.starts_with(line) {
                    self.visible_end = self.line_start;
                    return;
                }
            }
            if unknown(candidate) {
                if !pending {
                    self.unknown = self.unknown.saturating_add(1);
                }
                self.literal_row(line);
                return;
            }
        }
        if !pending {
            self.literal.consume(line);
        }
    }
}

fn terminated(body: &str, kind: Kind) -> bool {
    if !body.contains('}') {
        return false;
    }
    let body = if kind == Kind::Followup { body.split_once("]{").map_or("", |(_, attrs)| attrs) } else { body };
    let mut quote = None;
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '}') => return true,
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (Some(_), '\\') => {
                chars.next();
            }
            _ => {}
        }
    }
    false
}

fn unknown(line: &str) -> bool {
    let Some((name, _)) = line.strip_prefix("::").and_then(|s| s.trim_start_matches(':').split_once('{')) else { return false };
    name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.trim_end().bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn quoted(value: &str, kind: Kind, key: &str) -> Option<(String, usize)> {
    let quote = value.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        if matches!(kind, Kind::BrowserComplete) && key == "title" {
            return None;
        }
        let end = value.find([' ', '\t', ',']).unwrap_or(value.len());
        let raw = &value[..end];
        return (!raw.is_empty() && !raw.contains(['{', '}', '"', '\'', '='])).then(|| (raw.to_owned(), end));
    }
    if kind == Kind::BrowserComplete && quote == '"' {
        let mut strings = serde_json::Deserializer::from_str(value).into_iter::<String>();
        let text = strings.next()?.ok()?;
        return Some((text, strings.byte_offset()));
    }
    let mut chars = value[1..].char_indices().peekable();
    let mut text = String::new();
    while let Some((i, ch)) = chars.next() {
        if ch == quote {
            return Some((text, i + 2));
        }
        if ch == '\\' && !matches!(key, "cwd" | "file" | "path" | "skill_directory") {
            if let Some((_, next)) = chars.next_if(|(_, c)| *c == quote || *c == '\\') {
                text.push(next);
                continue;
            }
        }
        text.push(ch);
    }
    None
}

fn valid(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn attributes(body: &str, kind: Kind, prefix: usize) -> Option<(usize, String)> {
    let raw = body.strip_suffix('}')?;
    let (label, mut rest) = if kind == Kind::Followup {
        let (label, rest) = raw.split_once("]{")?;
        if !valid(label) || label.contains(['[', ']']) {
            return None;
        }
        (label, rest.trim_start())
    } else {
        ("", raw.trim_start())
    };
    let mut values = smallvec::SmallVec::<[(&str, usize, String); 4]>::new();
    while !rest.is_empty() {
        let (key, value) = rest.split_once('=')?;
        let key = key.trim_end();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) || values.iter().any(|(k, ..)| k == &key) || values.len() == MAX_ATTRIBUTES {
            return None;
        }
        let value = value.trim_start();
        let (text, consumed) = quoted(value, kind, key)?;
        let offset = raw.len() - value.len() + usize::from(value.starts_with(['"', '\'']));
        values.push((key, offset, text));
        rest = &value[consumed..];
        if rest.trim().is_empty() {
            break;
        }
        if let Some(next) = rest.trim_start().strip_prefix(',') {
            rest = next.trim_start();
            if rest.is_empty() {
                return None;
            }
        } else if rest.starts_with([' ', '\t']) {
            rest = rest.trim_start();
        } else {
            return None;
        }
    }
    let field = |name| values.iter().find(|(k, _, text)| *k == name && valid(text)).map(|(_, _, v)| v.as_str());
    let title = match kind {
        Kind::Automation => return None,
        Kind::BrowserComplete => {
            let (_, offset, title) = values.iter().find(|(k, _, title)| *k == "title" && valid(title))?;
            return Some((prefix + *offset, title.clone()));
        }
        Kind::ArtifactTemplate => {
            field("skill_name")?;
            field("skill_directory")?;
            format!("{} · {}", field("display_name")?, field("artifact_kind")?)
        }
        Kind::CodeComment => {
            let title = field("title")?;
            let mut prefix = String::new();
            if !title.starts_with("[P") && !title.starts_with("[p") {
                if let Some(priority @ 0..=3) = field("priority").and_then(|v| v.trim_start_matches(['P', 'p']).parse::<u8>().ok()) {
                    prefix = format!("[P{priority}] ");
                }
            }
            let start = field("start").and_then(|n| n.parse::<u32>().ok()).unwrap_or(1).max(1);
            let end = field("end").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n > start).map_or_else(String::new, |n| format!("-{n}"));
            format!("{prefix}{title} · {}:{start}{end} — {}", field("file")?, field("body")?)
        }
        Kind::GitStage => format!("git stage · {}", field("cwd")?),
        Kind::GitCommit => format!("git commit · {}", field("cwd")?),
        Kind::GitCreateBranch => format!("git branch · {} · {}", field("branch")?, field("cwd")?),
        Kind::GitPush => format!("git push · {} · {}", field("branch")?, field("cwd")?),
        Kind::GitCreatePr => {
            let draft = if field("isDraft") == Some("true") { "Draft PR" } else { "PR" };
            let url = field("url").map_or_else(String::new, |url| format!(" · {url}"));
            format!("{draft} · {} · {}{url}", field("branch")?, field("cwd")?)
        }
        Kind::FileCitation => field("path")?.to_owned(),
        Kind::Followup => label.to_owned(),
    };
    (title.len() <= prefix + body.len()).then_some((0, title))
}

pub fn parse(text: &str, streaming: bool) -> Presentation {
    let mut result = Presentation::default();
    result.append(text, streaming);
    result
}

pub fn readable(text: &str) -> Cow<'_, str> {
    readable_localized(text, false)
}

pub fn readable_localized(text: &str, ru: bool) -> Cow<'_, str> {
    render(text, false, ru)
}

pub fn markdown(text: &str) -> Cow<'_, str> {
    render(text, true, false)
}

fn render(text: &str, escape_markdown: bool, ru: bool) -> Cow<'_, str> {
    if !text.contains([':', '\u{e200}']) {
        return Cow::Borrowed(text);
    }
    let mut parsed = Presentation::default();
    parsed.append_localized(text, false, ru);
    if parsed.activities.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for activity in parsed.activities {
        out.push_str(&text[last..activity.source.start]);
        if escape_markdown {
            for c in activity.title.chars() {
                if c.is_ascii_punctuation() {
                    out.push('\\');
                }
                out.push(c);
            }
        } else {
            out.push_str(&activity.title);
        }
        last = activity.source.end;
    }
    out.push_str(&text[last..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests;
