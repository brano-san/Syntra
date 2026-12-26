use std::ops::Range;
use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;
use unicode_bidi::{BidiInfo, Level};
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
    pub link: Option<u32>,
}

impl Span {
    pub fn new(range: Range<usize>, style: FontStyle, color: Color) -> Self {
        Self { range, style, color, underline: false, strike: false, background: None, link: None }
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

pub struct Paragraph<'a> {
    text: &'a str,
    spans: &'a [Span],
    fallback: Span,
    width: f32,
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
    x: f32,
    complete: bool,
}

fn hard(g: &str) -> bool {
    matches!(g, "\n" | "\r" | "\r\n" | "\u{b}" | "\u{c}" | "\u{85}" | "\u{2028}" | "\u{2029}")
}

pub struct Layout<'p, 'a, B: TextBackend> {
    paragraph: &'p mut Paragraph<'a>,
    gfx: &'p mut Gfx<B>,
}

impl<B: TextBackend> Layout<'_, '_, B> {
    pub fn layout_step(&mut self, max_bytes: usize) -> bool {
        self.paragraph.layout_step(self.gfx, max_bytes)
    }
}

impl<'a> Paragraph<'a> {
    pub fn new(text: &'a str, spans: &'a [Span], width: f32, line_height: f32, tab_width: f32, wrap: bool) -> Self {
        Self {
            text,
            spans,
            width: width.max(0.),
            line_height: line_height.max(1.),
            tab_width: tab_width.max(1.),
            wrap,
            fallback: Span::new(0..text.len(), FontStyle::new(FontFamily::Ui, 14., false), Color::rgb(0)),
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
            x: 0.,
            complete: false,
        }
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

    fn span(&self, i: usize) -> &Span {
        self.spans.get(i).unwrap_or(&self.fallback)
    }
    fn style_at(&self, i: usize) -> usize {
        let k = self.spans.partition_point(|s| s.range.end <= i);
        if self.spans.get(k).is_some_and(|s| s.range.contains(&i)) {
            k
        } else {
            self.spans.len()
        }
    }
    fn tab(&self, x: f32) -> f32 {
        self.tab_width - x.rem_euclid(self.tab_width)
    }

    pub fn layout<B: TextBackend>(&mut self, gfx: &mut Gfx<B>) {
        let mut layout = self.resume(gfx);
        while !layout.layout_step(8192) {}
    }

    pub fn resume<'p, B: TextBackend>(&'p mut self, gfx: &'p mut Gfx<B>) -> Layout<'p, 'a, B> {
        Layout { paragraph: self, gfx }
    }

    pub fn layout_step<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, max_bytes: usize) -> bool {
        if self.complete || max_bytes == 0 {
            return self.complete;
        }
        let goal = self.cursor.saturating_add(max_bytes).min(self.text.len());
        while self.cursor < goal {
            let from = self.cursor;
            let limit = (from + 2048).min(goal);
            let mut end = from;
            for g in self.text[from..].graphemes(true) {
                if end > from && end + g.len() > limit {
                    break;
                }
                end += g.len();
                if end >= limit {
                    break;
                }
            }
            if self.wrap {
                self.measure_chunk(gfx, from, end);
            } else {
                for (i, g) in self.text[from..end].grapheme_indices(true) {
                    let a = from + i;
                    if hard(g) {
                        self.finish(gfx, a, a + g.len());
                    } else if a + g.len() - self.fragment >= 4096 {
                        self.emit(gfx, a + g.len());
                    }
                }
            }
            self.cursor = end;
        }
        if self.cursor == self.text.len() {
            self.finish(gfx, self.cursor, self.cursor);
            self.complete = true;
        }
        self.complete
    }

    fn measure_chunk<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, from: usize, end: usize) {
        let s = self.text;
        let look = s.ceil_char_boundary(from.saturating_sub(256));
        let next = s[end..].chars().next().map_or(end, |c| end + c.len_utf8());
        let mut breaks = linebreaks(&s[look..next]).map(|(i, _)| i + look).peekable();
        let mut indices = s[from..end].grapheme_indices(true).peekable();
        while let Some((i, g)) = indices.next() {
            let i = from + i;
            if hard(g) {
                self.finish(gfx, i, i + g.len());
                continue;
            }
            if g == "\t" {
                self.add(gfx, Unit { end: i + 1, width: 0., tab: true, allowed: true });
                continue;
            }
            let span = self.style_at(i);
            let mut j = i + g.len();
            while let Some(&(offset, g)) = indices.peek() {
                if hard(g) || g == "\t" || self.style_at(from + offset) != span {
                    break;
                }
                indices.next();
                j += g.len();
            }
            let slice = &s[i..j];
            let shaped = gfx.shape(slice, self.span(span).style);
            for c in text::cells(slice, shaped) {
                let end = i + c.end;
                while breaks.peek().is_some_and(|&b| b < end) {
                    breaks.next();
                }
                self.add(gfx, Unit { end, width: c.width(), tab: false, allowed: breaks.peek() == Some(&end) });
            }
        }
    }

    fn add<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, mut unit: Unit) {
        loop {
            let x = self.x + self.pending_width;
            if unit.tab {
                unit.width = self.tab(x);
            }
            if x + unit.width <= self.width + 0.001 {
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
            self.emit(gfx, end);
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
            self.emit(gfx, end);
            self.pending.clear();
            self.pending_width = 0.;
            self.last_break = 0;
        }
    }

    fn finish<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, end: usize, next: usize) {
        self.emit(gfx, end);
        self.end_line(end, next);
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

    fn emit<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, end: usize) {
        let start = self.fragment;
        if start >= end {
            return;
        }
        self.fragment = end;
        let s = &self.text[start..end];
        let info = BidiInfo::new(s, None);
        for p in &info.paragraphs {
            let (levels, visual) = info.visual_runs(p, p.range.clone());
            for v in visual {
                let rtl = levels.get(v.start).is_some_and(Level::is_rtl);
                let mut pieces = Vec::new();
                let mut it = s[v.clone()].grapheme_indices(true).peekable();
                while let Some((offset, g)) = it.next() {
                    let a = start + v.start + offset;
                    let span = self.style_at(a);
                    let mut b = a + g.len();
                    if g != "\t" {
                        while let Some(&(j, g)) = it.peek() {
                            if g == "\t" || span != self.style_at(start + v.start + j) {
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
                    let part = &self.text[range.clone()];
                    let first = self.steps.len();
                    let width = if part == "\t" {
                        let w = self.tab(self.x);
                        self.steps.push(Step { end: range.end as u32, bytes: 1, dx: w });
                        w
                    } else {
                        let shaped = gfx.shape(part, self.span(span).style);
                        for c in text::cells(part, shaped) {
                            let step = Step { end: (range.start + c.end) as u32, bytes: (c.end - c.start) as u32, dx: c.width() };
                            if let Some(last) = self.steps[first..].last_mut().filter(|l| l.dx == step.dx && l.bytes == step.bytes) {
                                last.end = step.end;
                            } else {
                                self.steps.push(step);
                            }
                        }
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

    pub fn hit(&self, x: f32, y: f32) -> usize {
        let Some(line) = self.lines.get(((y / self.line_height) as usize).min(self.lines.len().saturating_sub(1))) else {
            return 0;
        };
        let runs = &self.runs[line.runs.clone()];
        let i = runs.partition_point(|r| r.x + r.width <= x).min(runs.len().saturating_sub(1));
        let Some(run) = runs.get(i) else {
            return line.range.start;
        };
        let mut best = (run.range.start, f32::INFINITY);
        self.stops(run, |range, a, b| {
            for (p, i) in [(a, range.start), (b, range.end)] {
                if (p - x).abs() < best.1 {
                    best = (i, (p - x).abs());
                }
            }
            false
        });
        best.0
    }

    pub fn caret(&self, byte: usize) -> Rect {
        let i = self.lines.partition_point(|l| l.range.start <= byte).saturating_sub(1);
        let mut x = 0.;
        if let Some(line) = self.lines.get(i) {
            for run in &self.runs[line.runs.clone()] {
                if run.range.contains(&byte) || byte >= line.range.end && run.range.end == line.range.end {
                    self.stops(run, |r, a, b| {
                        x = if byte >= r.end { b } else { a };
                        byte < r.end
                    });
                    break;
                }
            }
        }
        Rect::new(x, i as f32 * self.line_height, 1., self.line_height)
    }

    pub fn selection_rects(&self, range: Range<usize>) -> Vec<Rect> {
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

    pub fn link_at(&self, x: f32, y: f32) -> Option<u32> {
        if y < 0. {
            return None;
        }
        let line = self.lines.get((y / self.line_height) as usize)?;
        let run = self.runs[line.runs.clone()].iter().find(|r| r.x <= x && x < r.x + r.width)?;
        self.span(run.span).link
    }

    pub fn draw<B: TextBackend>(&self, gfx: &mut Gfx<B>, x: f32, y: f32, lines: Range<usize>, clip: Rect) {
        let first = gfx.dl.instances.len();
        let start = lines.start.max(((clip.y - y) / self.line_height).floor() as usize);
        let end = lines.end.min(self.lines.len()).min(((clip.bottom() - y) / self.line_height).ceil() as usize);
        for i in start..end {
            let line = &self.lines[i];
            let top = y + i as f32 * self.line_height;
            let runs = &self.runs[line.runs.clone()];
            let start = runs.partition_point(|r| x + r.x + r.width <= clip.x);
            for r in runs[start..].iter().take_while(|r| x + r.x < clip.right()) {
                let span = self.span(r.span);
                let left = x + r.x;
                if let Some(bg) = span.background {
                    gfx.dl.rect(Rect::new(left, top, r.width, self.line_height), bg);
                }
                let metrics = gfx.metrics(span.style);
                let baseline = top + (self.line_height + metrics.ascent - metrics.descent) * 0.5;
                let part = &self.text[r.range.clone()];
                if part != "\t" {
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
        gfx.dl.confine(first, clip);
    }
}
