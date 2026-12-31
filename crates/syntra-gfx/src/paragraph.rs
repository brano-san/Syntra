use std::ops::Range;
use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;
use unicode_bidi::{BidiInfo, Direction, Level, get_base_direction};
use crate::{
    render::{Color, Rect},
    text::{self, FontFamily, FontStyle, Gfx, TextBackend},
};

#[derive(Clone, Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub style: FontStyle,
    pub color: Color,
    pub underline: bool,
    pub strike: bool,
    pub background: Option<Color>,
    pub object_width: Option<f32>,
    pub link: Option<u32>,
}

impl Span {
    pub fn new(range: Range<usize>, style: FontStyle, color: Color) -> Self {
        Self { range, style, color, underline: false, strike: false, background: None, object_width: None, link: None }
    }
}
#[derive(Clone, Debug)]
pub struct Line {
    pub range: Range<usize>,
    pub width: f32,
    pub runs: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub range: Range<usize>,
    pub x: f32,
    pub width: f32,
    pub span: usize,
    steps: Range<usize>,
}

#[derive(Clone, Copy)]
struct Step {
    end: u32,
    bytes: u32,
    dx: f32,
}

struct Unit {
    end: usize,
    width: f32,
    allowed: bool,
    tab: bool,
}

pub struct TextLayout {
    baseline: Option<f32>,
    fallback: Span,
    width: f32,
    exclusion: (f32, f32, f32),
    line_height: f32,
    tab_width: f32,
    wrap: bool,
    lines: Vec<Line>,
    runs: Vec<Run>,
    steps: Vec<Step>,
    cursor: usize,
    pending: Vec<Unit>,
    pending_width: f32,
    last_break: usize,
    start: usize,
    fragment: usize,
    first_run: usize,
    paragraph_level: Option<Level>,
    x: f32,
    complete: bool,
}

fn base_level(text: &str) -> Level {
    if get_base_direction(text) == Direction::Rtl {
        Level::rtl()
    } else {
        Level::ltr()
    }
}

fn hard(g: &str) -> bool {
    matches!(g, "\n" | "\r" | "\r\n" | "\u{b}" | "\u{c}" | "\u{85}" | "\u{2028}" | "\u{2029}")
}

impl TextLayout {
    pub fn align_to(&mut self, metrics: crate::text::FontMetrics) {
        self.baseline = Some((self.line_height + metrics.ascent - metrics.descent) * 0.5);
    }

    pub fn baseline(&self, metrics: crate::text::FontMetrics) -> f32 {
        self.baseline.unwrap_or((self.line_height + metrics.ascent - metrics.descent) * 0.5)
    }

    pub fn new(width: f32, line_height: f32, tab_width: f32, wrap: bool) -> Self {
        Self {
            width: width.max(0.),
            exclusion: (0., 0., 0.),
            line_height: line_height.max(1.),
            tab_width: tab_width.max(1.),
            wrap,
            baseline: None,
            fallback: Span::new(0..usize::MAX, FontStyle::new(FontFamily::Ui, 14., false), Color::rgb(0)),
            lines: Vec::new(),
            runs: Vec::new(),
            steps: Vec::new(),
            cursor: 0,
            pending: Vec::new(),
            pending_width: 0.,
            last_break: 0,
            start: 0,
            fragment: 0,
            first_run: 0,
            paragraph_level: None,
            x: 0.,
            complete: false,
        }
    }

    pub fn exclude_right(&mut self, y: f32, height: f32, width: f32) {
        self.exclusion = (y, y + height, width);
    }

    pub fn plain<B: TextBackend>(gfx: &mut Gfx<B>, text: &str, style: FontStyle, width: f32, line_height: f32, cut: Option<(f32, f32, f32)>) -> Self {
        let mut layout = Self::new(width.max(1.), line_height, line_height * 2., true);
        if let Some((top, height, width)) = cut {
            layout.exclude_right(top, height, width);
        }
        layout.step(gfx, text, &[Span::new(0..text.len(), style, Color::default())], usize::MAX);
        layout
    }
    pub fn restart(mut self, width: f32, line_height: f32, tab_width: f32, wrap: bool) -> Self {
        self.lines.clear();
        self.runs.clear();
        self.steps.clear();
        self.pending.clear();
        Self { lines: self.lines, runs: self.runs, steps: self.steps, pending: self.pending, ..Self::new(width, line_height, tab_width, wrap) }
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }
    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }
    pub fn processed_bytes(&self) -> usize {
        self.cursor
    }
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    pub fn resume(&mut self, common: usize, text: &str) -> bool {
        if !self.complete || !self.wrap {
            return false;
        }
        let Some(keep) = self.lines.partition_point(|line| line.range.end <= common).checked_sub(2).filter(|keep| *keep > 0) else { return false };
        let line = &self.lines[keep];
        if !text.get(..line.range.start).is_some_and(|kept| kept.ends_with([' ', '\n'])) {
            return false;
        }
        self.cursor = line.range.start;
        let paragraph = text[..self.cursor].rfind(['\n', '\r', '\u{85}', '\u{2029}']).map_or(0, |i| text.ceil_char_boundary(i + 1));
        self.paragraph_level = Some(base_level(&text[paragraph..]));
        self.start = self.cursor;
        self.fragment = self.cursor;
        self.first_run = line.runs.start;
        self.lines.truncate(keep);
        self.runs.truncate(self.first_run);
        self.steps.truncate(self.runs.last().map_or(0, |run| run.steps.end));
        self.complete = false;
        true
    }

    pub fn heap_bytes(&self) -> usize {
        self.lines.capacity() * size_of::<Line>() + self.runs.capacity() * size_of::<Run>() + self.steps.capacity() * size_of::<Step>() + self.pending.capacity() * size_of::<Unit>()
    }

    fn span<'a>(&'a self, spans: &'a [Span], i: usize) -> &'a Span {
        spans.get(i).unwrap_or(&self.fallback)
    }
    fn style_at(spans: &[Span], i: usize) -> usize {
        let k = spans.partition_point(|s| s.range.end <= i);
        if spans.get(k).is_some_and(|s| s.range.contains(&i)) {
            k
        } else {
            spans.len()
        }
    }
    fn tab(&self, x: f32) -> f32 {
        self.tab_width - x.rem_euclid(self.tab_width)
    }

    pub fn step<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], max_bytes: usize) -> bool {
        if self.complete || max_bytes == 0 {
            return self.complete;
        }
        let goal = self.cursor.saturating_add(max_bytes).min(text.len());
        while self.cursor < goal {
            let from = self.cursor;
            let limit = (from + 2048).min(goal);
            let mut end = from;
            for g in text[from..].graphemes(true) {
                if end > from && end + g.len() > limit {
                    break;
                }
                end += g.len();
                if end >= limit {
                    break;
                }
            }
            if self.wrap {
                self.measure_chunk(gfx, text, spans, from, end);
            } else {
                for (i, g) in text[from..end].grapheme_indices(true) {
                    let a = from + i;
                    if hard(g) {
                        self.finish(gfx, text, spans, a, a + g.len());
                    } else if a + g.len() - self.fragment >= 4096 {
                        self.emit(gfx, text, spans, a + g.len());
                    }
                }
            }
            self.cursor = end;
        }
        if self.cursor == text.len() {
            self.finish(gfx, text, spans, self.cursor, self.cursor);
            self.complete = true;
        }
        self.complete
    }

    fn measure_chunk<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], from: usize, end: usize) {
        let s = text;
        let look = s.ceil_char_boundary(from.saturating_sub(256));
        let next = s[end..].chars().next().map_or(end, |c| end + c.len_utf8());
        let mut breaks = linebreaks(&s[look..next]).map(|(i, _)| i + look).peekable();
        let part = &s[from..end];
        let span = Self::style_at(spans, from);
        if spans.get(span).is_some_and(|s| s.range.end >= end) && part.bytes().all(|b| (32..127).contains(&b)) {
            let shaped = gfx.shape(part, spans[span].style);
            for c in text::cells(part, shaped) {
                let end = from + c.end;
                while breaks.peek().is_some_and(|&b| b < end) {
                    breaks.next();
                }
                self.add(gfx, text, spans, Unit { end, width: c.width(), tab: false, allowed: breaks.peek() == Some(&end) });
            }
            return;
        }
        let mut indices = s[from..end].grapheme_indices(true).peekable();
        while let Some((i, g)) = indices.next() {
            let i = from + i;
            if hard(g) {
                self.finish(gfx, text, spans, i, i + g.len());
                continue;
            }
            if g == "\t" {
                self.add(gfx, text, spans, Unit { end: i + 1, width: 0., tab: true, allowed: true });
                continue;
            }
            let span = Self::style_at(spans, i);
            let mut j = i + g.len();
            while let Some(&(offset, g)) = indices.peek() {
                if hard(g) || g == "\t" || Self::style_at(spans, from + offset) != span {
                    break;
                }
                indices.next();
                j += g.len();
            }
            let slice = &s[i..j];
            if let Some(width) = self.span(spans, span).object_width {
                self.add(gfx, text, spans, Unit { end: j, width, tab: false, allowed: true });
                continue;
            }
            let shaped = gfx.shape(slice, self.span(spans, span).style);
            for c in text::cells(slice, shaped) {
                let end = i + c.end;
                while breaks.peek().is_some_and(|&b| b < end) {
                    breaks.next();
                }
                self.add(gfx, text, spans, Unit { end, width: c.width(), tab: false, allowed: breaks.peek() == Some(&end) });
            }
        }
    }

    fn add<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], mut unit: Unit) {
        loop {
            let x = self.x + self.pending_width;
            if unit.tab {
                unit.width = self.tab(x);
            }
            let top = self.lines.len() as f32 * self.line_height;
            let (start, end, inset) = self.exclusion;
            let width = if top < end && top + self.line_height > start { (self.width - inset).max(1.) } else { self.width };
            if x + unit.width <= width + 0.001 {
                break;
            }
            if self.pending.is_empty() {
                if self.fragment > self.start {
                    self.end_line(self.fragment, self.fragment);
                }
                break;
            }
            let count = if self.last_break == 0 { self.pending.len() } else { self.last_break };
            let end = self.pending[count - 1].end;
            self.pending.drain(..count);
            self.emit(gfx, text, spans, end);
            self.end_line(end, end);
            self.pending_width = 0.;
            self.last_break = 0;
            for i in 0..self.pending.len() {
                if self.pending[i].tab {
                    self.pending[i].width = self.tab(self.pending_width);
                }
                self.pending_width += self.pending[i].width;
                if self.pending[i].allowed {
                    self.last_break = i + 1;
                }
            }
        }
        self.pending_width += unit.width;
        if unit.allowed {
            self.last_break = self.pending.len() + 1;
        }
        let end = unit.end;
        self.pending.push(unit);
        if end - self.fragment >= 4096 {
            self.emit(gfx, text, spans, end);
            self.pending.clear();
            self.pending_width = 0.;
            self.last_break = 0;
        }
    }

    fn finish<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], end: usize, next: usize) {
        self.emit(gfx, text, spans, end);
        self.end_line(end, next);
        if text[end..next].contains(['\n', '\r', '\u{85}', '\u{2029}']) {
            self.paragraph_level = None;
        }
        self.pending.clear();
        self.pending_width = 0.;
        self.last_break = 0;
    }

    fn end_line(&mut self, end: usize, next: usize) {
        self.lines.push(Line { range: self.start..end, width: self.x, runs: self.first_run..self.runs.len() });
        self.first_run = self.runs.len();
        self.x = 0.;
        self.start = next;
        self.fragment = next;
    }

    fn emit_run<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], range: Range<usize>, span: usize, rtl: bool) {
        let part = &text[range.clone()];
        let first = self.steps.len();
        let width = if let Some(w) = self.span(spans, span).object_width {
            self.steps.push(Step { end: range.end as u32, bytes: range.len() as u32, dx: w });
            w
        } else if part == "\t" {
            let w = self.tab(self.x);
            self.steps.push(Step { end: range.end as u32, bytes: 1, dx: w });
            w
        } else {
            let shaped = gfx.shape(part, self.span(spans, span).style);
            text::visit_cells(part, shaped, |c| {
                let step = Step { end: (range.start + c.end) as u32, bytes: (c.end - c.start) as u32, dx: c.width() };
                if let Some(last) = self.steps[first..].last_mut().filter(|l| l.dx == step.dx && l.bytes == step.bytes) {
                    last.end = step.end;
                } else {
                    self.steps.push(step);
                }
            });
            shaped.width
        };
        let run = Run { range, span, width, x: self.x, steps: first..self.steps.len() };
        if rtl {
            for step in &mut self.steps[run.steps.clone()] {
                step.dx = -step.dx;
            }
        }
        self.runs.push(run);
        self.x += width;
    }

    fn emit<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], end: usize) {
        let start = self.fragment;
        if start >= end {
            return;
        }
        self.fragment = end;
        let s = &text[start..end];
        let level = *self.paragraph_level.get_or_insert_with(|| base_level(&text[start..]));
        let span = Self::style_at(spans, start);
        if level.is_ltr() && spans.get(span).is_some_and(|s| s.range.end >= end) && s.chars().all(text::simple_character) {
            self.emit_run(gfx, text, spans, start..end, span, false);
            return;
        }
        let info = BidiInfo::new(s, Some(level));
        for p in &info.paragraphs {
            let (levels, visual) = info.visual_runs(p, p.range.clone());
            for v in visual {
                let rtl = levels.get(v.start).is_some_and(Level::is_rtl);
                let mut pieces = Vec::new();
                let mut it = s[v.clone()].grapheme_indices(true).peekable();
                while let Some((offset, g)) = it.next() {
                    let a = start + v.start + offset;
                    let span = Self::style_at(spans, a);
                    let mut b = a + g.len();
                    if g != "\t" {
                        while let Some(&(j, g)) = it.peek() {
                            if g == "\t" || span != Self::style_at(spans, start + v.start + j) {
                                break;
                            }
                            it.next();
                            b += g.len();
                        }
                    }
                    pieces.push((a..b, span));
                }
                if rtl {
                    pieces.reverse();
                }
                for (range, span) in pieces {
                    self.emit_run(gfx, text, spans, range, span, rtl);
                }
            }
        }
    }

    fn stops(&self, run: &Run, mut visit: impl FnMut(Range<usize>, f32, f32) -> bool) {
        let mut byte = run.range.start;
        let mut x = run.x + if self.steps[run.steps.start].dx.is_sign_negative() { run.width } else { 0. };
        for step in &self.steps[run.steps.clone()] {
            while byte < step.end as usize {
                let end = byte + step.bytes as usize;
                if visit(byte..end, x, x + step.dx) {
                    return;
                }
                byte = end;
                x += step.dx;
            }
        }
    }

    pub fn align_wrapped_lines(&mut self, text: &str, factor: f32) {
        for line in &self.lines {
            let Some(first) = self.runs[line.runs.clone()].first() else { continue };
            let trimmed = line.range.start + text[line.range.clone()].trim_end().len();
            let width = if trimmed < line.range.end && trimmed > line.range.start && self.runs[line.runs.end - 1].range.end == line.range.end { self.caret(trimmed, true).x - first.x } else { line.width };
            let shift = ((self.width - width).max(0.) * factor).floor() - first.x;
            for run in &mut self.runs[line.runs.clone()] {
                run.x += shift;
            }
        }
    }

    pub fn hit(&self, text: &str, x: f32, y: f32) -> (usize, bool) {
        let Some(line) = self.lines.get(((y / self.line_height) as usize).min(self.lines.len().saturating_sub(1))) else {
            return (0, false);
        };
        let runs = &self.runs[line.runs.clone()];
        let i = runs.partition_point(|r| r.x + r.width <= x).min(runs.len().saturating_sub(1));
        let Some(run) = runs.get(i) else {
            return (line.range.start, false);
        };
        let mut best = (run.range.start, false);
        let mut distance = f32::INFINITY;
        self.stops(run, |range, a, b| {
            if (a.min(b)..a.max(b)).contains(&x) {
                best = if (x - a).abs() <= (x - b).abs() { (range.start, false) } else { (range.end, true) };
                return true;
            }
            for (p, i) in [(a, (range.start, false)), (b, (range.end, true))] {
                if (p - x).abs() < distance {
                    distance = (p - x).abs();
                    best = i;
                }
            }
            false
        });
        (text.floor_char_boundary(best.0), best.1)
    }

    pub fn row_of(&self, byte: usize) -> usize {
        self.lines.partition_point(|l| l.range.start <= byte).saturating_sub(1)
    }

    pub fn caret(&self, byte: usize, after: bool) -> Rect {
        let mut i = self.row_of(byte);
        if after && i > 0 && self.lines[i - 1].range.end == byte {
            i -= 1;
        }
        let mut x = 0.;
        if let Some(line) = self.lines.get(i) {
            for run in &self.runs[line.runs.clone()] {
                let probe = if after && byte > line.range.start { byte - 1 } else { byte };
                if run.range.contains(&probe) || byte >= line.range.end && run.range.end == line.range.end {
                    self.stops(run, |r, a, b| {
                        x = if byte >= r.end { b } else { a };
                        probe < r.end
                    });
                    break;
                }
            }
        }
        Rect::new(x, i as f32 * self.line_height, 1., self.line_height)
    }

    pub fn line_carets(&self, row: usize, mut visit: impl FnMut(usize, Rect)) {
        let Some(line) = self.lines.get(row) else { return };
        let y = row as f32 * self.line_height;
        for run in &self.runs[line.runs.clone()] {
            self.stops(run, |r, x, _| {
                visit(r.start, Rect::new(x, y, 1., self.line_height));
                false
            });
        }
        visit(line.range.end, self.caret(line.range.end, false));
    }

    pub fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        let mut rects: Vec<Rect> = Vec::new();
        if range.is_empty() {
            return rects;
        }
        let first = self.lines.partition_point(|l| l.range.end <= range.start);
        for (i, line) in self.lines.iter().enumerate().skip(first).take_while(|(_, l)| l.range.start < range.end) {
            let y = i as f32 * self.line_height;
            for run in &self.runs[line.runs.clone()] {
                if range.end <= run.range.start || range.start >= run.range.end {
                    continue;
                }
                let (mut l, mut r) = (run.x, run.x + run.width);
                if range.start > run.range.start || range.end < run.range.end {
                    l = f32::INFINITY;
                    r = f32::NEG_INFINITY;
                    self.stops(run, |c, a, b| {
                        if c.start < range.end && c.end > range.start {
                            l = l.min(a.min(b));
                            r = r.max(a.max(b));
                        }
                        c.start >= range.end
                    });
                }
                if l < r {
                    if let Some(last) = rects.last_mut().filter(|q| q.y == y && (q.right() - l).abs() < 0.01) {
                        last.w = r - last.x;
                    } else {
                        rects.push(Rect::new(l, y, r - l, self.line_height));
                    }
                }
            }
        }
        rects
    }

    pub fn link_at(&self, spans: &[Span], x: f32, y: f32) -> Option<u32> {
        if y < 0. {
            return None;
        }
        let line = self.lines.get((y / self.line_height) as usize)?;
        let run = self.runs[line.runs.clone()].iter().find(|r| r.x <= x && x < r.x + r.width)?;
        self.span(spans, run.span).link
    }

    pub fn draw<B: TextBackend>(&self, gfx: &mut Gfx<B>, text: &str, spans: &[Span], x: f32, y: f32, lines: Range<usize>) {
        let clip = gfx.dl.clip_bounds();
        let start = lines.start.max(((clip.y - y) / self.line_height).floor() as usize);
        let end = lines.end.min(self.lines.len()).min(((clip.bottom() - y) / self.line_height).ceil() as usize);
        for i in start..end {
            let line = &self.lines[i];
            let top = y + i as f32 * self.line_height;
            let runs = &self.runs[line.runs.clone()];
            let start = runs.partition_point(|r| x + r.x + r.width <= clip.x);
            for r in runs[start..].iter().take_while(|r| x + r.x < clip.right()) {
                let span = self.span(spans, r.span);
                let left = x + r.x;
                if let Some(bg) = span.background {
                    gfx.dl.rect(Rect::new(left, top, r.width, self.line_height), bg);
                }
                let metrics = gfx.metrics(span.style);
                let baseline = top + self.baseline(metrics);
                let part = &text[r.range.clone()];
                if span.object_width.is_none() && part != "\t" {
                    gfx.text(left, baseline, part, span.style, span.color, f32::INFINITY);
                }
                let thickness = (span.style.px() / 16.).max(1.);
                if span.underline {
                    gfx.dl.rect(Rect::new(left, baseline + thickness, r.width, thickness), span.color);
                }
                if span.strike {
                    gfx.dl.rect(Rect::new(left, baseline - metrics.ascent * 0.35, r.width, thickness), span.color);
                }
            }
        }
    }
}
