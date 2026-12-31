pub(crate) mod syntax;
pub(crate) mod tokens;

use pulldown_cmark::{BrokenLink, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;
use std::sync::Arc;

#[derive(Default, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Style {
    pub tone: Option<syntax::Tone>,
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
    pub math: Option<bool>,
    pub link: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Run {
    pub source: Range<usize>,
    pub shown: Range<usize>,
    pub style: Style,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Rich {
    pub text: String,
    pub runs: Vec<Run>,
}

fn drive_uri(drive: &str) -> String {
    let mut uri = String::from("file:///");
    for (i, c) in drive.char_indices() {
        uri.push(c);
        if c == '%' && !drive.as_bytes().get(i + 1..i + 3).is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit)) {
            uri.push_str("25");
        }
    }
    uri
}

pub(crate) fn decoded(link: &str) -> String {
    let mut bytes = vec![];
    let mut remaining = link.as_bytes();
    while let Some((&b, tail)) = remaining.split_first() {
        if let [b'%', a, b, suffix @ ..] = remaining {
            if let (Some(a), Some(b)) = ((*a as char).to_digit(16), (*b as char).to_digit(16)) {
                bytes.push((a * 16 + b) as u8);
                remaining = suffix;
                continue;
            }
        }
        bytes.push(b);
        remaining = tail;
    }
    String::from_utf8(bytes).unwrap_or_else(|_| link.into())
}

impl Rich {
    pub fn plain(text: &str, start: usize) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        Self { text: text.to_owned(), runs: vec![Run { source: start..start + text.len(), shown: 0..text.len(), style: Style::default() }] }
    }

    pub fn origin(&self) -> Option<usize> {
        self.runs.first().map(|run| run.source.start)
    }

    pub fn shared_prefix(&self, next: &Self) -> usize {
        let mut shared = 0;
        for (a, b) in self.runs.iter().zip(&next.runs) {
            if a.style != b.style || a.shown.start != b.shown.start {
                break;
            }
            shared = a.shown.end.min(b.shown.end);
            if a.shown.end != b.shown.end {
                break;
            }
        }
        self.text.as_bytes()[..shared].iter().zip(next.text.as_bytes()).take_while(|(a, b)| a == b).count()
    }

    pub fn push(&mut self, text: &str, source: Range<usize>, style: &Style) {
        if text.is_empty() {
            return;
        }
        let at = self.text.len();
        self.text.push_str(text);
        if let Some(last) = self.runs.last_mut().filter(|r| style.math.is_none() && r.source.end == source.start && r.source.len() == r.shown.len() && source.len() == text.len() && &r.style == style) {
            last.source.end = source.end;
            last.shown.end = self.text.len();
        } else {
            self.runs.push(Run { source, shown: at..self.text.len(), style: style.clone() });
        }
    }

    pub fn source(&self, byte: usize, after: bool) -> usize {
        let i = self.runs.partition_point(|r| r.shown.end < byte || !after && r.shown.end == byte);
        self.runs.get(i).map_or_else(
            || self.runs.last().map_or(0, |r| r.source.end),
            |r| {
                if byte >= r.shown.end {
                    r.source.end
                } else {
                    r.source.start + (byte - r.shown.start).min(r.source.len())
                }
            },
        )
    }

    pub fn visible(&self, source: usize) -> usize {
        let i = self.runs.partition_point(|r| r.source.end <= source);
        self.runs.get(i).map_or(self.text.len(), |r| self.text.floor_char_boundary(r.shown.start + source.saturating_sub(r.source.start).min(r.shown.len())))
    }

    pub fn heap(&self) -> usize {
        self.text.capacity() + self.runs.capacity() * size_of::<Run>() + self.runs.iter().filter_map(|r| r.style.link.as_ref()).map(|x| x.len() + 16).sum::<usize>()
    }

    pub(crate) fn inline(&mut self, text: &str, range: Range<usize>, style: &Style) {
        if style.link.is_some() || range.len() != text.len() {
            self.push(text, range, style);
            return;
        }
        if style.code && text.contains(' ') && text.split_once(' ').is_some_and(|(first, _)| first.contains(['/', '\\'])) && !text.contains(['=', ';', '"', '\n']) && is_link(text, true) {
            self.push(text, range, &Style { link: Some(text.into()), ..style.clone() });
            return;
        }
        let mut first = 0;
        let mut offset = 0;
        for token in text.split_inclusive(char::is_whitespace) {
            let t = token.trim_end().trim_start_matches(['(', '<', '"', '\'']);
            let mut link = t.trim_end_matches(['.', ',', ';', ':', '!', '>', '"', '\'', '?']);
            if link.ends_with(')') {
                let extra = link.matches(')').count().saturating_sub(link.matches('(').count());
                let trim = extra.min(link.len() - link.trim_end_matches(')').len());
                link = &link[..link.len() - trim];
            }
            if is_link(link, style.code) {
                let i = offset + token.trim_end().len() - t.len();
                self.push(&text[first..i], range.start + first..range.start + i, style);
                first = i + link.len();
                self.push(link, range.start + i..range.start + first, &Style { link: Some(link.into()), ..style.clone() });
            }
            offset += token.len();
        }
        self.push(&text[first..], range.start + first..range.end, style);
    }
}

fn prose_file(file: &str, ext: &str) -> bool {
    if ["node.js", "next.js", "vue.js", "nuxt.js", "react.js", "express.js", "console.log"].iter().any(|name| file.eq_ignore_ascii_case(name)) {
        return false;
    }
    if matches!(file.as_bytes(), [b'A'..=b'Z', b'.', b'A'..=b'Z']) {
        return false;
    }
    let ext = ext.to_ascii_lowercase();
    if ext == "sum" {
        return file.eq_ignore_ascii_case("go.sum");
    }
    if ext == "map" {
        return file.rsplit('.').nth(1).is_some_and(|source| matches!(source.to_ascii_lowercase().as_str(), "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "css"));
    }
    syntax::language(&ext).is_some()
        || matches!(ext.as_str(), "java" | "kt" | "kts" | "swift" | "rb" | "php" | "lua" | "zig" | "dart" | "scala" | "ex" | "exs" | "erl" | "hs" | "r" | "jl" | "pl" | "asm" | "s" | "wgsl")
        || matches!(ext.as_str(), "bat" | "cmd" | "proto" | "graphql" | "tf" | "gradle" | "sln" | "mod" | "cmake" | "snap" | "iml" | "dockerignore")
        || matches!(ext.as_str(), "txt" | "csv" | "tsv" | "log" | "ini" | "conf" | "cfg" | "properties" | "env" | "service" | "pem" | "crt" | "db" | "sqlite" | "sqlite3" | "rst" | "tex" | "pdf" | "docx" | "xlsx" | "pptx")
        || matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" | "mp4" | "mp3" | "wav" | "woff2" | "ttf" | "zip" | "gz" | "tar" | "tgz" | "7z" | "msi" | "deb" | "rpm" | "exe" | "dll" | "lnk" | "so" | "dylib" | "bin" | "wasm" | "out")
}

fn is_link(link: &str, code: bool) -> bool {
    if ["https://", "http://", "file:///", "file://wsl.localhost/", "file://wsl$/", "file://localhost/"].iter().any(|scheme| link.get(..scheme.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))) {
        return true;
    }
    if let Some((prefix, suffix)) = link.split_once(':') {
        if prefix.len() > 1 && prefix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) && !suffix.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let path = link.rsplitn(3, ':').find(|s| s.parse::<u32>().is_err()).unwrap_or_default();
    let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let extension = file.rsplit_once('.').is_some_and(|(stem, ext)| {
        (1..=12).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic()) && (code || path != file || stem.bytes().any(|b| !b.is_ascii_digit() && b != b'.') && prose_file(file, ext))
    });
    let nested = path.matches('/').count() > usize::from(!code) && path.chars().any(char::is_alphabetic) && path.split('/').all(|part| !part.is_empty());
    link.len() <= 4096
        && !link.contains("://")
        && (extension || ["./", "../"].iter().any(|p| path.starts_with(p)) || path.strip_prefix('/').is_some_and(|rest| rest.trim_end_matches('/').contains('/')) || link.trim_start_matches('\\').contains('\\') || path.contains('/') && (path != link || nested))
}

#[derive(Default, Debug, PartialEq)]
pub(crate) enum Kind {
    #[default]
    Prose,
    Heading(u8),
    Formula,
    Activity(syntra_core::directives::Kind),
    Cell {
        row: usize,
        column: usize,
        table: usize,
        at: usize,
        end: usize,
        alignment: pulldown_cmark::Alignment,
    },
    Code {
        language: String,
        content: Range<usize>,
    },
    Image(Arc<str>),
    Rule,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Part {
    pub kind: Kind,
    pub quote: u8,
    pub depth: u8,
    pub task: Option<bool>,
    pub rich: Rich,
}

impl Part {
    pub fn marker_display(&self) -> Option<(Rich, Rich)> {
        if self.depth == 0 || matches!(self.kind, Kind::Code { .. }) {
            return None;
        }
        let (prefix, len) = if let Some(done) = self.task {
            (if done { "[x]" } else { "[ ]" }, 5)
        } else if self.rich.text.starts_with("- ") {
            ("•", 1)
        } else if let Some((number, _)) = self.rich.text.split_once(". ").filter(|(s, _)| s.parse::<u64>().is_ok()) {
            (&self.rich.text[..number.len() + 1], number.len() + 1)
        } else {
            return None;
        };
        let mut rich = Rich::default();
        let marker = self.rich.source(0, false)..self.rich.source(len, true);
        rich.push(prefix, marker, &Style { tone: Some(syntax::Tone::Comment), ..Style::default() });
        let symbol = rich;
        let mut rich = Rich::default();
        let len = len + 1;
        for r in &self.rich.runs {
            if r.shown.end <= len {
                continue;
            }
            let start = len.max(r.shown.start);
            rich.push(&self.rich.text[start..r.shown.end], self.rich.source(start, false)..r.source.end, &r.style);
        }
        Some((symbol, rich))
    }
}

struct Fence {
    marker: u8,
    width: usize,
    line: usize,
    indent: usize,
    seen: usize,
    trailing: bool,
    possible: bool,
}

impl Fence {
    fn new(marker: u8, width: usize, line: usize) -> Self {
        Self { marker, width, line, indent: 0, seen: 0, trailing: false, possible: true }
    }

    fn closed(&self) -> bool {
        self.possible && self.seen >= self.width
    }

    fn advance(&mut self, src: &str, from: usize) -> Option<usize> {
        for (i, c) in src.as_bytes()[from..].iter().copied().enumerate() {
            if c == b'\n' {
                if self.closed() {
                    return Some(from + i + 1);
                }
                *self = Self::new(self.marker, self.width, from + i + 1);
            } else if self.possible {
                if c == self.marker && !self.trailing {
                    self.seen += 1
                } else if c == b' ' && self.seen == 0 && self.indent < 3 {
                    self.indent += 1
                } else if matches!(c, b' ' | b'\t' | b'\r') && self.seen >= self.width {
                    self.trailing = true
                } else {
                    self.possible = false
                }
            }
        }
        None
    }
}

#[derive(Default)]
pub(crate) struct Markdown {
    pub parts: Vec<Part>,
    committed: usize,
    tail: usize,
    unresolved: Vec<String>,
    length: usize,
    fence: Option<Fence>,
    definitions: std::collections::HashMap<String, (usize, String)>,
}

impl Markdown {
    pub fn parse(src: &str) -> Self {
        let _parse = syntra_gfx::diagnostics::span("markdown");
        let mut doc = Self::default();
        doc.append(src);
        doc
    }

    pub fn heap(&self) -> usize {
        self.parts.capacity() * size_of::<Part>()
            + self
                .parts
                .iter()
                .map(|p| {
                    p.rich.heap()
                        + match &p.kind {
                            Kind::Image(url) => url.len(),
                            Kind::Code { language, .. } => language.capacity(),
                            _ => 0,
                        }
                })
                .sum::<usize>()
            + self.definitions.iter().map(|(k, (_, v))| k.capacity() + v.capacity() + 64).sum::<usize>()
            + self.unresolved.capacity() * size_of::<String>()
            + self.unresolved.iter().map(String::capacity).sum::<usize>()
    }

    pub fn codex(src: &str, streaming: bool) -> Self {
        Self::codex_localized(src, streaming, false)
    }

    pub fn codex_localized(src: &str, streaming: bool, ru: bool) -> Self {
        let mut presentation = syntra_core::directives::Presentation::default();
        presentation.append_localized(src, streaming, ru);
        Self::with_activities(src, 0..presentation.visible_end, &presentation)
    }

    pub fn with_activities(src: &str, range: Range<usize>, presentation: &syntra_core::directives::Presentation) -> Self {
        let mut doc = Self { tail: range.start, ..Self::default() };
        doc.append_activities(&src[..range.end], presentation);
        doc
    }

    pub fn append_activities(&mut self, src: &str, presentation: &syntra_core::directives::Presentation) {
        if self.tail == 0 || (!self.unresolved.is_empty() && src[self.tail..].contains("]:")) || self.definitions.values().any(|(at, _)| *at >= self.tail) {
            self.tail = 0;
            self.committed = 0;
            self.fence = None;
            self.definitions.clear();
            self.unresolved.clear();
        }
        if self.tail == 0 && src.contains("]:") {
            let mut last = 0;
            for end in presentation.rows(0..src.len()).map(|(r, _)| r).chain(std::iter::once(src.len()..src.len())) {
                let fragment = &src[last..end.start];
                if fragment.contains("]:") {
                    let parser = Parser::new(fragment);
                    for (key, value) in parser.reference_definitions().iter() {
                        self.definitions.entry(key.to_lowercase()).or_insert_with(|| (last + value.span.start, value.dest.to_string()));
                    }
                }
                last = end.end;
            }
        }
        let mut start = self.tail;
        for (range, activity) in presentation.rows(start..src.len()) {
            self.append_segment(&src[..range.start], true);
            self.fence = None;
            let automation = activity.is_some_and(|a| a.kind == syntra_core::directives::Kind::Automation);
            if !activity.is_some_and(|a| a.title.is_empty()) {
                self.parts.push(match activity {
                    Some(activity) => Part { kind: Kind::Activity(activity.kind), rich: Rich::plain(&activity.title, activity.title_start), ..Part::default() },
                    None => Part { rich: Rich::plain(&src[range.clone()], range.start), ..Part::default() },
                });
            }
            start = range.end;
            if automation || src[start..].starts_with('\n') || src[start..].starts_with("\r\n") {
                self.committed = self.parts.len();
                self.tail = start;
            }
        }
        if start < src.len() || start == self.tail {
            self.append_segment(src, true);
        } else {
            self.length = src.len();
        }
    }

    pub fn fragment(src: &str, base: usize) -> Self {
        let mut doc = Self::parse(src);
        for p in &mut doc.parts {
            for run in &mut p.rich.runs {
                run.source.start += base;
                run.source.end += base;
            }
            if let Kind::Code { content, .. } = &mut p.kind {
                content.start += base;
                content.end += base;
            }
            if let Kind::Cell { table, at, end, .. } = &mut p.kind {
                *table += base;
                *at += base;
                *end += base;
            }
        }
        doc
    }

    pub fn flatten(self, src: &str) -> Rich {
        let mut out = Rich::default();
        for part in self.parts {
            let end = out.source(out.text.len(), true);
            let start = match &part.kind {
                Kind::Code { content, .. } => content.start,
                _ => part.rich.source(0, false),
            };
            if !out.text.is_empty() && start > end && !out.text.ends_with('\n') {
                out.push(if matches!(part.kind,Kind::Cell{column,..} if column>0) { "\t" } else { "\n" }, end..start, &Style::default())
            }
            if part.rich.text.is_empty() {
                if let Kind::Code { content, .. } = part.kind {
                    out.push(&src[content.clone()], content, &Style { code: true, ..Style::default() })
                }
            } else {
                for mut r in part.rich.runs {
                    r.style.strong |= matches!(part.kind, Kind::Heading(_));
                    r.style.code |= matches!(part.kind, Kind::Code { .. });
                    out.push(&part.rich.text[r.shown], r.source, &r.style);
                }
            }
        }
        out
    }

    pub fn append(&mut self, src: &str) {
        self.append_segment(src, false);
    }

    fn append_segment(&mut self, src: &str, projected: bool) {
        if !projected && self.length > src.len() {
            *self = Self::default()
        }
        if let Some(mut fence) = self.fence.take() {
            if !src[self.length..].contains('\r') {
                let closed = fence.advance(src, self.length);
                if let Some(Part { kind: Kind::Code { content, .. }, .. }) = self.parts.last_mut() {
                    content.end = if closed.is_some() || fence.closed() { fence.line } else { src.len() };
                    if let Some(end) = closed {
                        self.tail = end;
                        self.committed = self.parts.len();
                    } else {
                        self.fence = Some(fence);
                        self.length = src.len();
                        return;
                    }
                }
            }
        }
        let mut start = self.tail;
        let options = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_GFM | Options::ENABLE_MATH;
        if !projected && (self.definitions.values().any(|(at, _)| *at >= start) || (!self.unresolved.is_empty() && src[start..].contains("]:"))) {
            self.committed = 0;
            self.tail = 0;
            start = 0;
        }
        if !projected && start == 0 {
            self.unresolved.clear();
            self.definitions.clear()
        }
        self.parts.truncate(self.committed);
        let mut missing = Vec::new();
        let parser = Parser::new_with_broken_link_callback(
            &src[start..],
            options,
            Some(|link: BrokenLink<'_>| {
                let key = link.reference.to_lowercase();
                if let Some((_, url)) = self.definitions.get(&key) {
                    return Some((url.clone().into(), "".into()));
                }
                missing.push(key);
                None
            }),
        );
        let definitions = parser.reference_definitions().iter().map(|(key, value)| (key.to_lowercase(), (start + value.span.start, value.dest.to_string()))).collect::<Vec<_>>();
        let mut builder = Builder::default();
        let mut depth = 0usize;
        let mut open = None;
        let mut events = parser.into_offset_iter().peekable();
        while let Some((mut event, mut span)) = events.next() {
            if matches!(&event,Event::Text(s) if s.as_ref()==&src[start+span.start..start+span.end]) {
                while let Some((Event::Text(s), next)) = events.peek() {
                    if next.start != span.end || s.as_ref() != &src[start + next.start..start + next.end] {
                        break;
                    }
                    span.end = next.end;
                    events.next();
                }
                event = Event::Text(src[start + span.start..start + span.end].into());
            }
            let range = start + span.start..start + span.end;
            if depth == 0 && (range.start == 0 || src[..range.start].ends_with("\n\n")) {
                self.committed = self.parts.len();
                self.tail = range.start;
                open = None;
            }
            match &event {
                Event::Start(tag) => {
                    if depth == 0 && matches!(tag, Tag::CodeBlock(CodeBlockKind::Fenced(_))) && range.end == src.len() {
                        let raw = &src[range.clone()];
                        if let Some((head, body)) = raw.split_once('\n') {
                            let marker = head.as_bytes()[0];
                            let count = head.bytes().take_while(|b| *b == marker).count();
                            if count >= 3 && !body.contains('\r') && (range.start == 0 || src.as_bytes()[range.start - 1] == b'\n') {
                                let at = src.len() - body.rsplit_once('\n').map_or(body.len(), |(_, s)| s.len());
                                let mut fence = Fence::new(marker, count, at);
                                fence.advance(src, at);
                                open = Some(fence);
                            }
                        }
                    }
                    depth += 1;
                }
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
            builder.event(event, range, src, &mut self.parts);
        }
        builder.finish(&mut self.parts);
        self.fence = open.filter(|_| self.parts.last().is_some_and(|p| p.rich.text.is_empty() && matches!(p.kind, Kind::Code { .. })));
        self.length = src.len();
        self.definitions.extend(definitions);
        self.unresolved.extend(missing);
        self.unresolved.sort_unstable();
        self.unresolved.dedup();
    }
}

#[derive(Default)]
struct Builder {
    part: Part,
    style: Style,
    lists: Vec<Option<u64>>,
    marker: Option<(String, Range<usize>)>,
    quotes: usize,
    table: usize,
    table_end: usize,
    alignment: Vec<pulldown_cmark::Alignment>,
    table_images: Vec<(Option<Arc<str>>, usize)>,
    row: usize,
    col: usize,
}

impl Builder {
    fn finish(&mut self, parts: &mut Vec<Part>) {
        if self.part.rich.text.is_empty() && matches!(self.part.kind, Kind::Prose | Kind::Heading(_)) {
            self.part = Part::default();
            return;
        }
        if matches!(self.part.kind, Kind::Cell { row: 0, .. }) {
            for run in &mut self.part.rich.runs {
                run.style.strong = true
            }
        }
        self.part.quote = self.quotes.min(6) as u8;
        self.part.depth = self.lists.len().min(6) as u8;
        parts.push(std::mem::take(&mut self.part));
    }

    fn marker(&mut self) {
        if let Some((text, range)) = self.marker.take() {
            self.part.rich.push(&text, range, &Style::default())
        }
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>, src: &str, parts: &mut Vec<Part>) {
        use Event::*;
        match event {
            Start(Tag::Heading { level, .. }) => self.part.kind = Kind::Heading(level as u8),
            Start(Tag::BlockQuote(_)) => {
                self.finish(parts);
                self.quotes += 1
            }
            End(TagEnd::BlockQuote(_)) => {
                self.finish(parts);
                self.quotes -= 1
            }
            Start(Tag::List(start)) => {
                self.marker();
                self.finish(parts);
                self.lists.push(start)
            }
            End(TagEnd::List(_)) => {
                self.finish(parts);
                self.lists.pop();
            }
            Start(Tag::Item) => {
                let text = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let label = format!("{n}. ");
                        *n += 1;
                        label
                    }
                    _ => "- ".into(),
                };
                let end = src[range.clone()].find(char::is_whitespace).map_or(range.start + 1, |i| range.start + i + 1);
                self.marker = Some((text, range.start..end));
            }
            TaskListMarker(done) => {
                self.part.task = Some(done);
                let start = self.marker.take().map_or(range.start, |(_, r)| r.start);
                self.marker = Some((if done { "- [x] " } else { "- [ ] " }.into(), start..(range.end + 1).min(src.len())));
            }
            End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::HtmlBlock) => {
                self.marker();
                self.finish(parts)
            }
            Start(Tag::Strong) => self.style.strong = true,
            End(TagEnd::Strong) => self.style.strong = false,
            Start(Tag::Emphasis) => self.style.emphasis = true,
            End(TagEnd::Emphasis) => self.style.emphasis = false,
            Start(Tag::Strikethrough) => self.style.strike = true,
            End(TagEnd::Strikethrough) => self.style.strike = false,
            Start(Tag::Link { dest_url, .. }) => {
                let drive = dest_url.strip_prefix('/').unwrap_or(&dest_url);
                self.style.link = Some(if cfg!(windows) && drive.contains('%') && matches!(drive.as_bytes(),[letter,b':',b'/',..] if letter.is_ascii_alphabetic()) { drive_uri(drive).into() } else { dest_url.as_ref().into() });
            }
            End(TagEnd::Link) => self.style.link = None,
            Start(Tag::Image { dest_url, .. }) if matches!(self.part.kind, Kind::Cell { .. }) => {
                self.table_images.push((self.style.link.clone(), self.part.rich.text.len()));
                self.style.link.get_or_insert_with(|| dest_url.as_ref().into());
            }
            End(TagEnd::Image) if matches!(self.part.kind, Kind::Cell { .. }) => {
                if let Some((parent, start)) = self.table_images.pop() {
                    if start == self.part.rich.text.len() {
                        self.part.rich.push("◩", range, &self.style);
                    }
                    self.style.link = parent;
                }
            }
            Start(Tag::Image { dest_url, .. }) => {
                self.finish(parts);
                self.part.kind = Kind::Image(dest_url.as_ref().into())
            }
            End(TagEnd::Image) => self.finish(parts),
            Start(Tag::Table(alignment)) => {
                self.alignment = alignment;
                self.table_end = range.end;
                self.finish(parts);
                self.table = range.start;
                self.row = 0;
                self.col = 0
            }
            Start(Tag::TableCell) => self.part.kind = Kind::Cell { row: self.row, column: self.col, table: self.table, at: range.start, end: self.table_end, alignment: self.alignment.get(self.col).copied().unwrap_or(pulldown_cmark::Alignment::None) },
            End(TagEnd::TableCell) => {
                self.finish(parts);
                self.col += 1
            }
            End(TagEnd::TableRow | TagEnd::TableHead) => {
                self.row += 1;
                self.col = 0
            }
            Start(Tag::CodeBlock(kind)) => {
                self.marker();
                self.finish(parts);
                let (language, at) = match kind {
                    CodeBlockKind::Fenced(info) => (info.split_whitespace().next().unwrap_or_default().to_owned(), src[range.clone()].find('\n').map_or(range.end, |i| range.start + i + 1)),
                    CodeBlockKind::Indented => (String::new(), range.start),
                };
                self.part.kind = Kind::Code { language, content: at..at };
            }
            End(TagEnd::CodeBlock) => self.finish(parts),
            Rule => {
                self.finish(parts);
                self.part.kind = Kind::Rule;
                self.finish(parts)
            }
            Text(t) if matches!(self.part.kind, Kind::Code { .. }) => {
                if let Kind::Code { content, .. } = &mut self.part.kind {
                    if content.start == content.end {
                        content.start = range.start;
                        content.end = range.start
                    }
                    if content.end != range.start || t.as_ref() != &src[range.clone()] || !self.part.rich.text.is_empty() {
                        if self.part.rich.text.is_empty() {
                            self.part.rich.push(&src[content.clone()], content.clone(), &Style::default())
                        }
                        self.part.rich.push(&t, range.clone(), &Style::default());
                    }
                    content.end = range.end;
                }
            }
            InlineMath(_) | DisplayMath(_) => {
                self.marker();
                let display = matches!(event, DisplayMath(_));
                let source = &src[range.clone()];
                let isolated = display && matches!(self.part.kind, Kind::Prose) && self.part.depth == 0 && self.lists.is_empty();
                if isolated {
                    self.finish(parts);
                    self.part.kind = Kind::Formula;
                }
                let expression = source.trim_end_matches('$').trim_end();
                let dangling = expression.strip_suffix(['/', ':', '-']).is_some_and(|prefix| !prefix.ends_with(['^', '_']));
                let inline = !display && !matches!(self.part.kind, Kind::Cell { .. }) && !src[range.end..].starts_with(char::is_alphanumeric) && !dangling;
                let math = (isolated || inline).then_some(display);
                self.part.rich.push(source, range, &Style { math, ..self.style.clone() });
                if isolated {
                    self.finish(parts);
                }
            }
            Text(t) | Html(t) | InlineHtml(t) => {
                self.marker();
                self.part.rich.inline(&t, range, &self.style)
            }
            Code(t) => {
                self.marker();
                let start = range.start + src[range.clone()].find(t.as_ref()).unwrap_or(1);
                let style = Style { code: true, ..self.style.clone() };
                self.part.rich.inline(&t, start..(start + t.len()).min(range.end), &style);
            }
            SoftBreak | HardBreak => self.part.rich.push("\n", range, &self.style),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
