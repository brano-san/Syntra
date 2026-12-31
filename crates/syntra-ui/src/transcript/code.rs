use super::*;
use crate::markdown::{
    Style,
    syntax::{self, Tone},
};
use crate::theme::Palette;
use unicode_segmentation::UnicodeSegmentation;

fn append_tokens(rich: &mut Rich, line: &str, start: usize, tokens: &[(u32, u32, Tone)]) {
    for &(l, r, tone) in tokens {
        let (l, r) = (l as usize, r as usize);
        rich.push(&line[l..r], start + l..start + r, &Style { tone: Some(tone), ..Style::default() });
    }
}

pub(super) fn styled_line(line: &str, start: usize, tokens: &[(u32, u32, Tone)], links: bool) -> Rich {
    if tokens.is_empty() && !links {
        return Rich::plain(line, start);
    }
    let mut rich = Rich { text: String::with_capacity(line.len()), runs: Vec::with_capacity(tokens.len().max(1)) };
    if tokens.is_empty() {
        rich.inline(line, start..start + line.len(), &Style::default());
    } else {
        append_tokens(&mut rich, line, start, tokens);
    }
    rich
}

pub(super) fn styled_listing(text: &str, base: usize, language: &str, cache: &mut crate::markdown::tokens::Tokens) -> Rich {
    let Some(source) = syntax::language(language.split_whitespace().next().unwrap_or_default()) else { return Rich::plain(text, base) };
    let mut rich = Rich { text: String::with_capacity(text.len()), runs: Vec::new() };
    let mut offset = base;
    let mut tokens = Vec::new();
    let mut state = None;
    for line in text.split_inclusive('\n') {
        tokens.clear();
        cache.line(source, line, &mut state, &mut tokens);
        if tokens.is_empty() {
            rich.push(line, offset..offset + line.len(), &Style::default());
        } else {
            append_tokens(&mut rich, line, offset, &tokens);
        }
        offset += line.len();
    }
    rich.runs.shrink_to_fit();
    rich
}

pub(super) fn tone(p: Palette, tone: Option<Tone>, default: Color) -> Color {
    match tone {
        Some(Tone::Keyword) => p.blue,
        Some(Tone::Type) => Color::rgb(if p.dark { 0x85d7ce } else { 0x006864 }),
        Some(Tone::Function) => Color::rgb(if p.dark { 0xd6b4ff } else { 0x6a359b }),
        Some(Tone::Attribute | Tone::Macro) => Color::rgb(if p.dark { 0xffb67d } else { 0x894307 }),
        Some(Tone::Field) => Color::rgb(if p.dark { 0xadd7f7 } else { 0x125380 }),
        Some(Tone::Value | Tone::Escape) => Color::rgb(if p.dark { 0xf6abc7 } else { 0x943159 }),
        Some(Tone::Punctuation) => Color::rgb(if p.dark { 0xbcbcc4 } else { 0x555561 }),
        Some(Tone::String) => {
            if p.dark {
                p.green
            } else {
                Color::rgb(0x287650)
            }
        }
        Some(Tone::Added) => {
            if p.dark {
                Color::rgb(0x91dfb6)
            } else {
                Color::rgb(0x194f35)
            }
        }
        Some(Tone::Removed) => {
            if p.dark {
                Color::rgb(0xf3847d)
            } else {
                Color::rgb(0xa32e2a)
            }
        }
        Some(Tone::Comment) => p.secondary,
        Some(Tone::Number) => p.amber,
        _ => default,
    }
}

pub(super) struct LargeFence {
    pub language: String,
    pub content: Range<usize>,
    pub prefix: usize,
    pub suffix: usize,
    pub lines: usize,
}

pub(super) fn large_fence(text: &str, lines: u32) -> Option<LargeFence> {
    let sample = &text[..text.floor_char_boundary(4096.min(text.len()))];
    let mut prefix = 0;
    for (before, head) in sample.split_inclusive('\n').enumerate() {
        let marker = *head.as_bytes().first()?;
        let n = head.bytes().take_while(|b| *b == marker).count();
        if n < 3 || !matches!(marker, b'`' | b'~') || !head.ends_with('\n') {
            prefix += head.len();
            continue;
        }
        let mut end = text.len();
        let mut suffix = end;
        let mut count = (lines as usize).saturating_sub(before + 1 + usize::from(text.ends_with('\n')));
        let tail = &text[text.ceil_char_boundary(text.len().saturating_sub(4096))..];
        for line in tail.split_inclusive('\n').rev() {
            let start = end - line.len();
            if text.as_bytes().get(start.wrapping_sub(1)) == Some(&b'\n') && line.trim().len() >= n && line.trim().bytes().all(|b| b == marker) {
                suffix = end;
                count = count.saturating_sub(text[start..].lines().count());
                end = start;
                break;
            }
            end = start;
        }
        if suffix == text.len() && end == text.len() - tail.len() {
            end = text.len()
        }
        return Some(LargeFence { prefix, suffix, content: prefix + head.len()..end, language: head[n..].trim().to_owned(), lines: count });
    }
    None
}

#[derive(Default)]
struct Columns {
    checkpoints: Vec<(usize, usize)>,
    length: usize,
    complete: bool,
}

impl Columns {
    fn page(&mut self, raw: &str, column: usize, width: usize, review: bool, budget: &LayoutBudget) -> Option<(Range<usize>, usize)> {
        if self.length != raw.len() {
            *self = Self { length: raw.len(), ..Self::default() }
        }
        let start = Instant::now();
        let k = self.checkpoints.partition_point(|&(_, x)| x <= column);
        let (mut at, mut x) = self.checkpoints.get(k.wrapping_sub(1)).copied().unwrap_or_default();
        let mut checkpoint = at;
        let mut first = (at, x);
        let mut next = k;
        for g in raw[at..].graphemes(true) {
            if x <= column {
                first = (at, x)
            }
            if x >= column + width || at - first.0 >= 4096 {
                break;
            }
            at += g.len();
            x += match g {
                "\t" => 4 - x % 4,
                _ if review && g.starts_with(cards::direction_control) => 8,
                _ => 1,
            };
            if at - checkpoint >= 512 {
                if next == self.checkpoints.len() {
                    self.checkpoints.push((at, x))
                }
                checkpoint = at;
                next += 1;
                if x < column && (!budget.available() || budget.elapsed() + start.elapsed() > Duration::from_micros(1580)) {
                    budget.charge(start);
                    return None;
                }
            }
        }
        if at == raw.len() && !self.complete {
            self.checkpoints.push((at, x));
            self.complete = true;
        }
        budget.charge(start);
        Some((first.0..at, first.1))
    }

    fn extent(&self) -> usize {
        let (at, x) = self.checkpoints.last().copied().unwrap_or_default();
        x + self.length.saturating_sub(at)
    }
}

#[derive(Default)]
pub(super) struct Index {
    columns: BTreeMap<usize, Columns>,
    offsets: Vec<u32>,
    breaks: Vec<u32>,
    cursor: Option<(usize, usize)>,
    diff_lines: Vec<DiffLines>,
    back: Vec<u32>,
    states: BTreeMap<usize, Option<u8>>,
    len: usize,
    longest: usize,
}

impl Index {
    pub fn weight(&self) -> usize {
        (self.offsets.capacity() + self.back.capacity() + self.breaks.capacity()) * 4 + self.diff_lines.capacity() * size_of::<DiffLines>() + self.states.len() * 48 + self.columns.values().map(|c| c.checkpoints.capacity() * 16 + 96).sum::<usize>()
    }
    fn update(&mut self, s: &str, count: Option<usize>) -> usize {
        if self.len != s.len() {
            self.back.clear();
            self.cursor = None;
            if s.len() < self.len {
                self.breaks.clear();
            }
            if s.len() < self.len {
                self.offsets.clear();
                self.diff_lines.clear();
                self.states.clear();
                self.longest = 0
            }
            if self.len > 0 && self.offsets.last() == Some(&(self.len as u32)) && !s[..s.floor_char_boundary(self.len.min(s.len()))].ends_with('\n') {
                self.offsets.pop();
            }
            self.len = s.len();
            self.states.pop_last();
        }
        if self.offsets.is_empty() {
            self.offsets.push(0)
        }
        if let Some(count) = count {
            return count;
        }
        let at = self.offsets.last().copied().unwrap_or_default() as usize;
        for (i, _) in s[at..].match_indices('\n') {
            let end = at + i + 1;

            self.offsets.push(end as u32);
        }
        self.offsets.len().saturating_sub(usize::from(s.ends_with('\n') || s.is_empty()))
    }

    fn sparse_line(&mut self, s: &str, i: usize) -> Option<Range<usize>> {
        const STEP: usize = 16 * 1024;
        let start = if i == 0 {
            0
        } else if let Some((_, pos)) = self.cursor.filter(|(row, _)| *row == i) {
            pos
        } else {
            let bytes = s.as_bytes();
            while self.breaks.last().is_none_or(|&n| n < i as u32) && self.breaks.len() * STEP + STEP <= bytes.len() {
                let pos = self.breaks.len() * STEP;
                let n = memchr::memchr_iter(b'\n', &bytes[pos..pos + STEP]).count();
                self.breaks.push(self.breaks.last().copied().unwrap_or(0) + n as u32);
            }
            let chunk = self.breaks.partition_point(|&n| n < i as u32);
            let skipped = if chunk > 0 { self.breaks[chunk - 1] as usize } else { 0 };
            let pos = chunk * STEP;
            pos + memchr::memchr_iter(b'\n', &bytes[pos..]).nth(i - skipped - 1)? + 1
        };
        let end = s[start..].find('\n').map_or(s.len(), |offset| start + offset + 1);
        self.cursor = Some((i + 1, end));
        Some(start..end)
    }

    fn line(&mut self, s: &str, count: usize, i: usize, budget: &LayoutBudget) -> Option<Range<usize>> {
        if i >= count {
            return None;
        }
        if count == 1 {
            return Some(0..s.len());
        }
        let before = Instant::now();
        if self.back.is_empty() {
            self.back.push(s.len() as u32)
        }
        let mut steps = 0;
        if count > 4096 && i >= 512 && count - i >= 512 && self.offsets.len() < count {
            let range = self.sparse_line(s, i);
            budget.charge(before);
            return range;
        }
        let range = if i.saturating_sub(self.offsets.len()) <= (count - i).saturating_sub(self.back.len()) {
            while self.offsets.len() <= i + 1 {
                let start = *self.offsets.last()? as usize;
                if start >= s.len() {
                    break;
                }
                let Some(end) = s[start..].find('\n').map(|j| start + j + 1) else { break };
                self.offsets.push(end as u32);
                steps += 1;
                if steps % 128 == 0 && before.elapsed() + budget.elapsed() >= Duration::from_millis(2) {
                    budget.charge(before);
                    return None;
                }
            }
            *self.offsets.get(i)? as usize..self.offsets.get(i + 1).map_or(s.len(), |v| *v as usize)
        } else {
            let k = count - i;
            while self.back.len() <= k {
                let end = *self.back.last()? as usize;
                let start = s[..end].strip_suffix('\n').unwrap_or(&s[..end]).rfind('\n').map_or(0, |j| j + 1);
                self.back.push(start as u32);
                steps += 1;
                if steps % 128 == 0 && before.elapsed() + budget.elapsed() >= Duration::from_millis(2) {
                    budget.charge(before);
                    return None;
                }
            }
            self.back[k] as usize..self.back[k - 1] as usize
        };
        budget.charge(before);

        Some(range)
    }
    fn row_at(&mut self, text: &str, count: usize, byte: usize, budget: &LayoutBudget) -> Option<usize> {
        if self.offsets.len() >= count || self.offsets.last().is_some_and(|&end| byte <= end as usize) {
            return self.offsets.partition_point(|&start| start as usize <= byte).checked_sub(1);
        }
        if self.back.last().is_some_and(|&start| byte >= start as usize) {
            return count.checked_sub(self.back.partition_point(|&end| end as usize > byte));
        }
        let mut rows = self.offsets.len().saturating_sub(1)..count.saturating_sub(self.back.len().saturating_sub(1));
        let mut estimate = (byte as u64 * count as u64 / text.len() as u64) as usize;
        while !rows.is_empty() {
            let row = estimate.clamp(rows.start, rows.end - 1);
            let range = self.line(text, count, row, budget)?;
            if byte < range.start {
                rows.end = row;
            } else if byte >= range.end {
                rows.start = row + 1;
            } else {
                return Some(row);
            }
            estimate = rows.start + rows.len() / 2;
        }
        None
    }

    fn numbers(&mut self, text: &str, at: usize) -> DiffLines {
        const PAGE: usize = 128;
        if self.diff_lines.is_empty() {
            self.diff_lines.push(DiffLines { old: 1, new: 1 });
        }
        let page = (at / PAGE).min(self.diff_lines.len() - 1);
        let mut numbers = self.diff_lines[page];
        for i in page * PAGE..at {
            let Some(&offset) = self.offsets.get(i) else { return DiffLines { old: at as u64 + 1, new: at as u64 + 1 } };
            let line = &text[offset as usize..];
            numbers.advance(line[..line.floor_char_boundary(line.len().min(96))].lines().next().unwrap_or_default());
            if (i + 1).is_multiple_of(PAGE) && self.offsets.get(i + 1).is_some() {
                self.diff_lines.push(numbers);
            }
        }
        numbers
    }
}

fn strip_newline(line: &str) -> &str {
    let s = line.strip_suffix('\n').unwrap_or(line);
    s.strip_suffix('\r').unwrap_or(s)
}

fn token(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else if "+-*/%=!<>&|^~?:".contains(c) {
        2
    } else {
        3
    }
}

fn changed(a: &str, b: &str) -> Range<usize> {
    let visible = |c: &char| !c.is_whitespace();
    if a.chars().filter(visible).eq(b.chars().filter(visible)) {
        return 0..a.len();
    }
    let mut left = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let right = a[left..].chars().rev().zip(b[left..].chars().rev()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let mut end = a.len() - right;
    if let Some(c) = a[left..].chars().next() {
        left -= a[..left].chars().rev().take_while(|v| token(*v) == token(c)).map(char::len_utf8).sum::<usize>()
    }
    if let Some(c) = a[..end].chars().next_back() {
        end += a[end..].chars().take_while(|v| token(*v) == token(c)).map(char::len_utf8).sum::<usize>()
    }
    left..end
}

#[derive(Clone, Copy)]
struct DiffLines {
    old: u64,
    new: u64,
}

impl DiffLines {
    fn advance(&mut self, line: &str) -> Option<u64> {
        if let Some(header) = line.strip_prefix("@@ -") {
            let number = |s: &str| s.split([',', ' ']).next()?.parse().ok();
            if let Some((old, new)) = header.split_once(" +") {
                self.old = number(old).unwrap_or(1);
                self.new = number(new).unwrap_or(1);
            }
            return None;
        }
        if line.starts_with('\\') || line.starts_with("--- ") || line.starts_with("+++ ") || line.starts_with("Binary files ") || line.starts_with("diff --git ") || line.starts_with("index ") {
            return None;
        }
        let shown = if line.starts_with('-') { self.old } else { self.new };
        if !line.starts_with('+') {
            self.old = self.old.saturating_add(1)
        }
        if !line.starts_with('-') {
            self.new = self.new.saturating_add(1)
        }
        Some(shown)
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum OptionKind {
    Numbers,
    Wrap,
    Source,
}

pub(super) struct Listing<'a> {
    pub text: &'a str,
    pub base: usize,
    pub leaf: Leaf,
    pub language: &'a str,
    pub file: Option<&'a str>,
    pub lines: Option<usize>,
    pub max_height: Option<f32>,
    pub fold: bool,
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn fence(&mut self, text: &str, base: usize, lang: &str, lines: Option<usize>) {
        let p = self.ui.palette;
        let header = self.rect(28.);
        self.item(header, Draw::Fill(p.input, self.px(5.)), None);
        let w = header.h;
        let region = (self.block.id, Leaf::Text, base);
        let inline = self.interact.expanded_content.is_none();
        let mut right = if inline { self.w - w } else { self.w };
        if inline && self.w >= 2. * w {
            right -= w;
            let icon = match lang {
                "diff" | "patch" => icons::Glyph::ExpandDiff,
                "mermaid" => icons::Glyph::ExpandDiagram,
                _ => icons::Glyph::ExpandCode,
            };
            self.expand_icon(Rect::new(right, self.y, w, w), icon, expanded::Source::Code(base..base + text.len(), lang.to_owned()));
        }
        let mut wrap = false;
        let graph = if lang.eq_ignore_ascii_case("mermaid") && lines.is_none() { self.cache.diagram(self.ui, base, text) } else { None };
        let source = self.interact.code_options.contains(&(region, OptionKind::Source));
        if graph.is_some() {
            let label = if source { self.say("Diagram", "Схема") } else { self.say("Source", "Исходник") };
            let width = (self.ui.measure(label, TextRole::Caption) + self.px(16.)).min(right.max(0.));
            right -= width;
            self.button(Rect::new(right, self.y, width, w), label, Action::CodeOption(region, OptionKind::Source));
        }
        if !matches!(lang, "diff" | "patch") && (graph.is_none() || source) {
            for (option, icon) in [(OptionKind::Numbers, icons::Glyph::Numbers), (OptionKind::Wrap, icons::Glyph::Wrap)] {
                if right < w + self.px(24.) {
                    break;
                }
                if option == OptionKind::Wrap && (text.len() > 16384 || lines.is_some()) {
                    continue;
                }
                right -= w;
                let active = self.interact.code_options.contains(&(region, option));
                let color = if active { p.accent } else { p.secondary };
                self.item(Rect::new(right, self.y, w, w), Draw::Glyph(icon, color), Some(Action::CodeOption(region, option)));
                wrap |= active && option == OptionKind::Wrap;
            }
        }
        self.label(Rect::new(self.px(9.), self.y, (right - self.px(12.)).max(0.), header.h), lang, TextRole::Caption, p.secondary);
        if inline {
            let at = |b| pos(self.block.id, Leaf::Text, b as u64);
            self.icon(Rect::new(self.w - w, self.y, w, header.h), icons::Glyph::Copy, Action::Copy(at(base), at(base + text.len())));
        }
        self.y = header.bottom();
        if let Some(graph) = graph.filter(|_| !source) {
            let viewport = Rect::new(0., self.y, self.w, graph.height);
            let max = (graph.width - viewport.w).max(0.);
            let pan = self.interact.pan.get(&region).map_or(0., |p| p.0.min(max));
            let rect = Rect::new((self.w - graph.width).max(0.) * 0.5 - pan, self.y, graph.width, graph.height);
            self.item(viewport, Draw::Fill(p.code, 0.), None);
            self.scene.items.push(Item { rect, draw: Draw::Diagram(graph), action: None, clip: Some(viewport) });
            self.y = viewport.bottom();
            if max > 0. {
                self.y += self.px(7.);
                self.bar(Rect::new(0., viewport.y, self.w, self.y - viewport.y), Some(region), true, pan as f64, max as f64);
            }
            return;
        }
        if wrap {
            self.wrapped_code(text, base, lang, self.interact.code_options.contains(&(region, OptionKind::Numbers)));
            return;
        }
        self.listing(Listing { text, base, leaf: Leaf::Text, language: lang, file: None, lines, max_height: None, fold: true });
    }

    pub(super) fn wrapped_code(&mut self, text: &str, base: usize, lang: &str, numbered: bool) {
        let p = self.ui.palette;
        let text = text.strip_suffix('\n').unwrap_or(text);
        let rich = LayoutText::Wrapped { text, base, language: lang };
        let pad = self.px(7.);
        let gutter = if numbered { self.px(41. * self.ui.text_scale) } else { 0. };
        let width = (self.w - 2. * pad - gutter).max(1.);
        let layout = self.cache.layout(self.ui, rich, cache::Format { role: TextRole::Code, width, color: p.text, wrap: true }, Some(self.context.budget), self.stats);
        let height = layout.layout.height();
        self.item(Rect::new(0., self.y, self.w, height + 2. * pad), Draw::Fill(p.code, 0.), None);
        self.y += pad;
        if numbered {
            let h = self.ui.line_height(TextRole::Code);
            let mut n = 0;
            for (i, line) in layout.layout.lines().iter().enumerate() {
                if line.range.start == 0 || text.as_bytes().get(line.range.start - 1) == Some(&b'\n') {
                    n += 1;
                    let y = self.y + i as f32 * h;
                    if y + h >= self.window.start && y <= self.window.end {
                        self.line_number(n, gutter, y, h);
                    }
                }
            }
        }
        self.item(Rect::new(gutter + pad, self.y, width, height), Draw::Text(Leaf::Text, layout), None);
        self.y += height + pad;
    }

    fn line_number(&mut self, n: u64, right: f32, y: f32, h: f32) {
        let text = n.to_string();
        let width = self.ui.measure(&text, TextRole::Caption).ceil().min(right);
        let p = self.ui.palette;
        self.label(Rect::new(right - width, y, width + 1., h), text, TextRole::Caption, if p.dark { p.secondary } else { Color::rgb(0x605d58) });
    }

    pub fn listing(&mut self, list: Listing<'_>) {
        let Listing { text, base, leaf, language, file, lines, max_height, fold } = list;
        let p = self.ui.palette;
        let region = (self.block.id, leaf, base);
        let line_h = self.ui.line_height(TextRole::Code);
        let em = self.ui.gfx.measure("0", cache::code_font(self.ui)).max(1.);
        let pad = self.px(7.);
        let index = self.cache.lines.entry((leaf, base)).or_default();
        let count = index.update(text, lines);
        let diff = matches!(language, "diff" | "patch");
        let review = diff || matches!(leaf, Leaf::Operation { field: OperationField::Input, .. });
        let numbered = self.interact.code_options.contains(&(region, OptionKind::Numbers));
        let fold = fold && diff && count > 10;
        let open = self.interact.diffs.contains(&region);
        let visible_count = if fold && !open { 8 } else { count };
        let anchor = match self.state.scroll {
            Scroll::Reading { at, offset } if at.block == self.block.id && at.leaf == leaf && max_height.is_none() && (!fold || open) && (base..base + text.len()).contains(&(at.byte as usize)) => {
                let row = index.row_at(text, count, at.byte as usize - base, self.context.budget);
                self.stats.pending |= row.is_none();
                row.map(|row| (row, offset))
            }
            _ => None,
        };
        let full_h = visible_count as f32 * line_h + pad * 2.;
        let height = full_h.min(max_height.unwrap_or(f32::MAX));
        let max_y = full_h - height;
        let tail = matches!(leaf, Leaf::Operation { field: OperationField::Output, .. }) && !self.interact.pages.contains_key(&(self.block.id, leaf));
        let (sx, sy) = self.interact.pan.get(&region).copied().unwrap_or((0., if tail { max_y } else { 0. }));
        let sy = sy.min(max_y);
        let area = Rect::new(0., self.y, self.w, height);
        self.item(area, Draw::Fill(p.code, 0.), None);
        self.y += height;
        let top = area.y + pad - sy;
        let dual = diff && self.w >= self.px(380.);
        let column_width = self.px(41. * self.ui.text_scale);
        let gutter = if dual {
            column_width * 2.
        } else if diff || numbered {
            column_width
        } else {
            0.
        };
        let clip = Rect::new(pad + gutter, area.y, (self.w - 2. * pad - gutter).max(1.), height);
        let mut a = ((self.window.start.max(area.y) - top) / line_h) as usize;
        let mut b = (((self.window.end.min(area.bottom()) - top) / line_h).ceil() as usize).min(count);
        if lines.is_some() && (!fold || open) {
            let radius = ((self.window.end - self.window.start) / 3. / line_h).ceil() as usize + 1;
            if self.follow_end {
                a = count.saturating_sub(radius);
                b = count
            } else {
                let viewport = (self.window.end - self.window.start) / 3.;
                a = ((self.window.start + viewport - top) / line_h) as usize;
                b = (((self.window.end - viewport - top) / line_h).ceil() as usize).min(count);
            }
        }
        if let Some((row, offset)) = anchor {
            let viewport = (self.window.end - self.window.start) / 3.;
            let relative = row as f32 * line_h + (offset as f32 * self.ui.scale).clamp(-viewport, viewport);
            let margin = if lines.is_some() { line_h } else { viewport * 0.5 };
            a = (((relative - margin) / line_h) as usize).min(row);
            b = (((relative + viewport + margin) / line_h).ceil() as usize).max(row + 1);
        }
        let syntax = syntax::language(language.split_whitespace().next().unwrap_or_default());
        let source = file.and_then(|path| path.rsplit_once('.')).and_then(|(_, ext)| syntax::language(ext));
        b = b.min(visible_count);
        let mut numbers = DiffLines { old: 1, new: 1 };
        if diff && a > 0 && a < b {
            let idx = self.cache.lines.entry((leaf, base)).or_default();
            numbers = idx.numbers(text, a);
        }
        let mut tokens = Vec::new();
        let mut prev = None;
        for i in a..b {
            let idx = self.cache.lines.entry((leaf, base)).or_default();
            let Some(range) = idx.line(text, count, i, self.context.budget) else {
                self.stats.pending = true;
                break;
            };
            let raw = strip_newline(&text[range.clone()]);
            let (span, columns) = if raw.len() > 4096 {
                if idx.columns.len() >= 64 && !idx.columns.contains_key(&i) {
                    idx.columns.pop_first();
                }
                let page = idx.columns.entry(i).or_default();
                let result = page.page(raw, ((sx / em) as usize).saturating_sub(8), ((clip.w / em) as usize + 20).clamp(16, 2048), review, self.context.budget);
                let Some(result) = result else {
                    self.stats.pending = true;
                    break;
                };
                result
            } else {
                (0..raw.len(), 0)
            };
            let column = span.start;
            let line = &raw[span];
            let y = top + i as f32 * line_h;
            let x = clip.x + columns as f32 * em - sx;
            let mut state = idx.states.get(&i).copied().flatten();
            tokens.clear();
            let before = numbers;
            let number = if diff { numbers.advance(raw) } else { None };
            if let Some(s) = source.filter(|_| number.is_some() && column == 0 && line.starts_with(['+', '-', ' '])) {
                self.cache.tokens.line(s, &line[1..], &mut state, &mut tokens);
                for (start, end, _) in &mut tokens {
                    *start += 1;
                    *end += 1;
                }
                let tone = match line.as_bytes()[0] {
                    b'+' => Tone::Added,
                    b'-' => Tone::Removed,
                    _ => Tone::Plain,
                };
                tokens.insert(0, (0, 1, tone));
            } else if let Some(s) = syntax {
                if diff {
                    state = None;
                }
                self.cache.tokens.line(s, line, &mut state, &mut tokens)
            }
            if idx.states.len() > 1024 {
                idx.states.clear()
            }
            idx.states.insert(i + 1, state);
            let start = base + range.start + column;
            let links = matches!(leaf, Leaf::Operation { field: OperationField::Output | OperationField::Error, .. });
            let bounds = (base + range.start, base + range.start + raw.len());
            let rich = LayoutText::Code { line, start, bounds, tokens: &tokens, links, review };
            if diff {
                let first = self.scene.items.len();
                if raw.starts_with("@@ ") {
                    self.item(Rect::new(0., y, self.w, line_h), Draw::Fill(p.blue.alpha(15), 0.), None);
                    self.item(Rect::new(0., y, self.w, 1.), Draw::Fill(p.border, 0.), None);
                }
                if number.is_some() && raw.starts_with(['+', '-']) {
                    let bg = if raw.starts_with('+') { p.added } else { p.removed };
                    self.item(Rect::new(0., y, self.w, line_h), Draw::Fill(bg, 0.), None);
                    if let Some(old) = prev.take().filter(|_: &&str| line.starts_with('+') && column == 0) {
                        let change = changed(&line[1..], &old[1..]);
                        let left = x + (1 + line[1..][..change.start].chars().count()) as f32 * em;
                        let w = line[1..][change].chars().count() as f32 * em;
                        self.scene.items.push(Item { rect: Rect::new(left, y, w, line_h), draw: Draw::Fill(bg.alpha(70), 0.), action: None, clip: Some(clip) });
                    }
                }
                if let Some(n) = number {
                    if dual {
                        if !raw.starts_with('+') {
                            self.line_number(before.old, column_width, y, line_h);
                        }
                        if !raw.starts_with('-') {
                            self.line_number(before.new, gutter, y, line_h);
                        }
                    } else {
                        self.line_number(n, gutter, y, line_h);
                    }
                }
                for item in &mut self.scene.items[first..] {
                    item.clip.get_or_insert(area);
                }
                prev = (column == 0 && line.starts_with('-')).then_some(line);
            } else if numbered {
                self.line_number(i as u64 + 1, gutter, y, line_h);
            }
            let format = cache::Format { role: TextRole::Code, width: clip.w, color: p.text, wrap: false };
            let laid = self.cache.layout(self.ui, rich, format, None, self.stats);
            if raw.len() <= 4096 {
                if let Some(line) = laid.layout.lines().first() {
                    if let Some(index) = self.cache.lines.get_mut(&(leaf, base)) {
                        index.longest = index.longest.max((line.width / em).ceil() as usize);
                    }
                }
            }
            self.scene.items.push(Item { rect: Rect::new(x, y, (clip.w + sx).max(em), line_h), draw: Draw::Text(leaf, laid), action: None, clip: Some(clip) });
            self.stats.code_lines += 1;
        }
        if let Some(index) = self.cache.lines.get(&(leaf, base)) {
            let longest = index.columns.values().map(Columns::extent).max().unwrap_or_default().max(index.longest);
            let max_x = (longest as f32 * em - clip.w).max(0.);
            self.bar(area, Some(region), true, sx.min(max_x) as f64, max_x as f64);
        }
        self.bar(area, Some(region), false, sy as f64, max_y as f64);
        if fold {
            let label = if open { self.say("Show less", "Свернуть") } else { self.say("Show more", "Показать ещё") };
            let w = self.ui.measure(label, TextRole::Caption) + self.px(16.);
            let rect = Rect::new(0., self.y, w, self.px(25.));
            self.button(rect, label, Action::Diff(region));
            self.y += rect.h;
        }
    }
}
