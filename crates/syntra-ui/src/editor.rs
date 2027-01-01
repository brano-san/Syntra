use crate::model::Draft;
use crate::scroll::{Feel, Glide, Wheel};
use crate::ui::{TextRole, Ui};
use syntra_gfx::input::{Key, Mods, Preedit};
use smallvec::SmallVec;
use syntra_gfx::paragraph::{Span, TextLayout};
use syntra_gfx::render::Rect;
use syntra_gfx::shell::WindowCx;
use syntra_gfx::text::{FontStyle, TextBackend};
use std::borrow::Cow;
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Default, PartialEq, Clone, Copy)]
enum Run {
    Typing,
    Erasing,
    #[default]
    Break,
}
struct Edit {
    at: usize,
    old: String,
    new: String,
    before: (usize, usize),
    after: usize,
}
#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    area: Rect,
    style: FontStyle,
    line: f32,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct EditorId(u64);
impl Default for EditorId {
    fn default() -> Self {
        Self(syntra_core::ids::WindowId::fresh().0)
    }
}
#[derive(PartialEq)]
struct Wrap {
    revision: u64,
    window: Range<usize>,
    style: FontStyle,
    line: f32,
    area: Rect,
    corner: Option<Rect>,
}
#[derive(Default)]
pub(crate) struct Editor {
    pub id: EditorId,
    pub draft: Draft,
    pub expanded: bool,
    pub corner: Option<Rect>,
    original_position: Option<(u64, usize, f32, Option<usize>)>,
    pub preedit: Preedit,
    pub due: Option<Instant>,
    anchor: usize,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    run: Run,
    stops: Vec<(usize, Rect)>,
    pub(crate) viewport: Rect,
    pub(crate) glyphs: Range<usize>,
    font: Option<(FontStyle, f32)>,
    scroll: f32,
    maximum: f32,
    glide: Glide,
    reveal: bool,
    page: Option<usize>,
    far: Vec<(usize, Rect)>,
    page_height: f32,
    page_rows: usize,
    scroll_target: Option<(usize, bool, f32)>,
    kept: Option<(Wrap, TextLayout)>,
}
fn floor(s: &str, at: usize) -> usize {
    if at >= s.len() {
        return s.len();
    }
    let at = s.floor_char_boundary(at);
    let mut cursor = GraphemeCursor::new(at, s.len(), true);
    if cursor.is_boundary(s, 0) == Ok(true) {
        at
    } else {
        cursor.prev_boundary(s, 0).ok().flatten().unwrap_or(0)
    }
}
fn nearest<'a>(stops: impl IntoIterator<Item = &'a (usize, Rect)>, x: f32, y: f32) -> Option<&'a (usize, Rect)> {
    stops.into_iter().min_by(|(_, a), (_, b)| {
        let dist = |r: &Rect| ((y - r.y - r.h * 0.5).abs(), (x - r.x).abs());
        dist(a).partial_cmp(&dist(b)).unwrap_or(std::cmp::Ordering::Equal)
    })
}
impl Editor {
    pub fn describe(&self, node: &mut syntra_gfx::a11y::Node, limit: usize) {
        let text = &self.draft.text;
        let end = text.floor_char_boundary(limit.min(text.len()));
        node.value = Some(text[..end].into());
        node.read_only = end < text.len();
        node.text_selection = Some(syntra_gfx::a11y::TextSelection { anchor_byte: self.anchor.min(end), caret_byte: self.draft.cursor.min(end) });
        if cfg!(windows) && self.preedit.text.is_empty() {
            node.text_carets.extend(self.stops.iter().copied().filter(|(at, r)| *at <= end && r.y < self.viewport.bottom() && r.bottom() > self.viewport.y).take(4097));
        }
    }

    pub fn from_draft(mut draft: Draft) -> Self {
        draft.cursor = floor(&draft.text, draft.cursor);
        Self { anchor: draft.cursor, draft, reveal: true, ..Self::default() }
    }
    pub fn toggle_expansion(&mut self) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.original_position = Some((self.draft.revision, self.draft.cursor, self.scroll, self.page));
        } else if let Some((_, _, scroll, page)) = self.original_position.take().filter(|(rev, pos, ..)| (*rev, *pos) == (self.draft.revision, self.draft.cursor)) {
            self.glide.stop();
            self.scroll = scroll;
            self.page = page;
            self.reveal = false;
        }
    }

    pub fn recorded(&mut self, revision: u64, text: &str, attachments: &[syntra_core::command::Attachment]) {
        if self.draft.revision == revision {
            *self = Self::from_draft(Draft { revision, ..Default::default() });
        } else if revision != 0 && self.draft.text.starts_with(text) && self.draft.attachments.starts_with(attachments) {
            let mut next = std::mem::take(&mut self.draft);
            next.text.drain(..text.len());
            next.cursor = next.cursor.saturating_sub(text.len());
            next.attachments.drain(..attachments.len());
            *self = Self::from_draft(next);
            self.changed();
        }
    }
    pub fn changed(&mut self) {
        let text = &mut self.draft.text;
        if text.capacity() > 64 * 1024 && text.len() < text.capacity() / 4 {
            text.shrink_to(text.len() * 2);
        }
        self.draft.revision = self.draft.revision.saturating_add(1);
        self.due.get_or_insert_with(|| Instant::now() + Duration::from_millis(350));
        self.reveal = true;
        self.stops.clear();
        self.far.clear();
    }
    pub fn can_edit(&self, key: char) -> bool {
        match key {
            'z' => !self.undo.is_empty(),
            'y' => !self.redo.is_empty(),
            'c' | 'x' => !self.selection().is_empty(),
            'a' => !self.draft.text.is_empty(),
            _ => true,
        }
    }
    pub fn selection(&self) -> Range<usize> {
        let c = self.draft.cursor;
        c.min(self.anchor)..c.max(self.anchor)
    }
    pub fn select(&mut self, at: usize, extend: bool) {
        let c = floor(&self.draft.text, at);
        self.draft.cursor = c;
        if !extend {
            self.anchor = c
        }
        self.reveal = true;
        self.run = Run::Break;
        self.preedit = Preedit::default();
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.select(self.draft.text.len(), true)
    }
    pub fn pointer(&mut self, x: f32, y: f32, extend: bool, clicks: u8) {
        let at = nearest(&self.stops, x, y).map_or(0, |p| p.0);
        if clicks >= 3 {
            self.select_all()
        } else if clicks == 2 {
            if let Some((i, w)) = self.draft.text.split_word_bound_indices().find(|(i, w)| at < *i + w.len()) {
                let end = i + w.len();
                self.select(i, false);
                self.select(end, true)
            }
        } else {
            self.select(at, extend)
        }
    }
    fn caret_row(&self) -> Option<Rect> {
        self.stops.iter().find(|p| p.0 == self.draft.cursor).map(|p| p.1)
    }
    fn needs_layout(&self, k: Key, m: Mods) -> bool {
        match k {
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => self.vertical(k).is_none(),
            Key::Home | Key::End => !m.ctrl && self.caret_row().is_none(),
            _ => false,
        }
    }
    pub fn metrics(&self) -> Option<Metrics> {
        self.font.map(|(style, line)| Metrics { area: self.viewport, style, line })
    }
    pub fn arrange(&mut self, k: Key, m: Mods, nearby: Option<Metrics>, cx: &mut dyn WindowCx) {
        if self.draft.text.is_empty() || !self.preedit.text.is_empty() || !self.needs_layout(k, m) {
            return;
        }
        let Some(Metrics { area, style, line }) = self.metrics().or(nearby) else { return };
        let window = self.window(self.draft.cursor);
        (self.reveal, self.page) = (true, None);
        let cursor = self.draft.cursor - window.start;
        let Some(layout) = self.wrapped(area, |cut| cx.text_layout(&self.draft.text[window.clone()], style, area.w, line, cut)) else { return };
        self.place(&layout, area, line, window, cursor, false);
    }
    fn window(&self, origin: usize) -> Range<usize> {
        let full = &self.draft.text;
        if full.len() <= 32768 {
            0..full.len()
        } else {
            floor(full, origin.saturating_sub(8192))..floor(full, origin.saturating_add(8192))
        }
    }
    fn wrapped(&self, area: Rect, mut build: impl FnMut(Option<(f32, f32, f32)>) -> Option<TextLayout>) -> Option<TextLayout> {
        let Some(corner) = self.corner else { return build(None) };
        let width = (area.right() - corner.x).max(0.);
        let column = build(Some((0., f32::INFINITY, width)))?;
        if column.height() > area.h {
            return Some(column);
        }
        build(Some((corner.y - area.y, corner.h, width)))
    }
    fn target_scroll(&self, p: &TextLayout, area: Rect, window: &Range<usize>, cursor: usize, composing: bool, scroll: f32) -> f32 {
        let maximum = (p.height() - area.h).max(0.);
        let point = |at: usize| p.caret(at.clamp(window.start, window.end) - window.start, false);
        let target = if let Some((at, top, shift)) = self.scroll_target {
            let point = point(at);
            shift + if top { point.y } else { point.bottom() - area.h }
        } else if self.page.is_some() {
            scroll
        } else if self.viewport != area || self.reveal || composing {
            let caret = p.caret(cursor, false);
            scroll.min(caret.y).max(caret.bottom() - area.h)
        } else {
            scroll
        };
        target.clamp(0., maximum)
    }
    fn place(&mut self, p: &TextLayout, area: Rect, h: f32, window: Range<usize>, cursor: usize, composing: bool) -> Rect {
        let base = window.start;
        let caret = p.caret(cursor, false);
        self.maximum = (p.height() - area.h).max(0.);
        self.scroll = self.target_scroll(p, area, &window, cursor, composing, self.scroll);
        if self.scroll_target.take().is_none() && self.page.is_none() {
            self.reveal = false;
        }
        self.viewport = area;
        let absolute = |r: Rect| Rect::new(area.x + r.x, area.y - self.scroll.round() + r.y, r.w, r.h);
        let top = (self.scroll.round() / h) as usize;
        self.stops.clear();
        self.far.clear();
        let cached = top.saturating_sub(1)..(top + (area.h / h).ceil() as usize + 2).min(p.lines().len());
        for row in cached.clone() {
            let start = self.stops.len();
            p.line_carets(row, |byte, caret| self.stops.push((base + byte, absolute(caret))));
            if p.lines()[row].runs.len() > 1 {
                self.stops[start..].sort_unstable_by_key(|&(byte, _)| byte);
            }
        }
        self.page_rows = ((area.h / h) as usize).max(1);
        self.page_height = self.page_rows as f32 * h;
        let row = (caret.y / h).round() as usize;
        for row in [row.saturating_sub(self.page_rows), (row + self.page_rows).min(p.lines().len().saturating_sub(1))] {
            if !cached.contains(&row) {
                p.line_carets(row, |byte, caret| self.far.push((base + byte, absolute(caret))));
            }
        }
        absolute(caret)
    }
    fn vertical(&self, k: Key) -> Option<usize> {
        let caret = self.caret_row()?;
        let up = matches!(k, Key::Up | Key::PageUp);
        let step = if matches!(k, Key::Up | Key::Down) { caret.h } else { self.page_height };
        let y = caret.y + 0.5 * caret.h + if up { -step } else { step };
        let known = || self.stops.iter().chain(&self.far);
        let &(at, row) = nearest(known(), caret.x, y)?;
        let edge = if up { 0 } else { self.draft.text.len() };
        let reached = (row.y + 0.5 * row.h - y).abs() < 0.5 * caret.h || known().any(|(byte, r)| *byte == edge && r.y == row.y);
        reached.then_some(at)
    }
    fn logical_vertical(&self, k: Key) -> usize {
        let (s, c) = (&self.draft.text, self.draft.cursor);
        let start = s[..c].rfind('\n').map_or(0, |i| i + 1);
        let column = s[start..c].graphemes(true).count();
        let rows = if matches!(k, Key::Up | Key::Down) { 1 } else { self.page_rows.max(1) };
        let mut line = start;
        for _ in 0..rows {
            if matches!(k, Key::Up | Key::PageUp) {
                line = s[..line.saturating_sub(1)].rfind('\n').map_or(0, |i| i + 1);
            } else if let Some(i) = s[line..].find('\n') {
                line += i + 1;
            }
        }
        if line == start {
            return c;
        }
        let end = s[line..].find('\n').map_or(s.len(), |i| line + i);
        s[line..end].grapheme_indices(true).nth(column).map_or(end, |(i, _)| line + i)
    }
    pub fn insert(&mut self, text: &str, typing: bool) {
        let run = if typing && self.selection().is_empty() && !text.contains('\n') { Run::Typing } else { Run::Break };
        self.replace(self.selection(), text, run)
    }
    pub fn prepend_context(&mut self, text: &str) {
        let prefix = format!("{text}\n\n");
        if !self.draft.text.starts_with(&prefix) {
            self.replace(0..0, &prefix, Run::Break);
        }
    }
    pub fn append_quote(&mut self, text: &str) {
        let end = self.draft.text.len();
        let mut quote = String::new();
        if end > 0 && !self.draft.text.ends_with("\n\n") {
            if !self.draft.text.ends_with('\n') {
                quote.push('\n');
            }
            quote.push('\n');
        }
        for line in text.lines() {
            quote.push_str("> ");
            quote.push_str(line);
            quote.push('\n');
        }
        quote.push('\n');
        self.replace(end..end, &quote, Run::Break);
    }
    pub fn complete(&mut self, start: usize, text: &str) {
        self.replace(start..self.draft.cursor, text, Run::Break)
    }
    fn replace(&mut self, r: Range<usize>, s: &str, run: Run) {
        if r.is_empty() && s.is_empty() {
            return;
        }
        let before = (self.anchor, self.draft.cursor);
        let record = r.len().saturating_add(s.len()) <= 2 << 20;
        let old = if record { self.draft.text[r.clone()].to_owned() } else { String::new() };
        let at = r.start;
        self.draft.text.replace_range(r, s);
        let end = at + s.len();
        let next = if end == self.draft.text.len() {
            end
        } else {
            let mut cursor = GraphemeCursor::new(end, self.draft.text.len(), true);
            if cursor.is_boundary(&self.draft.text, 0) == Ok(true) {
                end
            } else {
                cursor.next_boundary(&self.draft.text, 0).ok().flatten().unwrap_or(self.draft.text.len())
            }
        };
        self.redo.clear();
        let join = self.run == run && self.due.is_some_and(|t| t > Instant::now());
        if !record {
            self.undo.clear()
        } else if let Some(last) = self.undo.last_mut().filter(|e| join && ((run == Run::Typing && e.at + e.new.len() == at) || (run == Run::Erasing && at + old.len() == e.at))) {
            last.new.push_str(s);
            last.old.insert_str(0, &old);
            last.at = last.at.min(at);
            last.after = next;
        } else {
            self.undo.push(Edit { at, old, new: s.into(), before, after: next })
        }
        let mut bytes = 0;
        let keep = self
            .undo
            .iter()
            .rev()
            .take(200)
            .take_while(|e| {
                bytes += e.old.capacity() + e.new.capacity();
                bytes <= 2 << 20
            })
            .count();
        self.undo.drain(..self.undo.len() - keep);
        self.draft.cursor = next;
        self.anchor = next;
        self.preedit = Preedit::default();
        self.run = run;
        self.changed()
    }
    fn travel(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some(e) = from.pop() else { return };
        let (old, new, pos) = if forward { (&e.old, &e.new, (e.after, e.after)) } else { (&e.new, &e.old, e.before) };
        self.draft.text.replace_range(e.at..e.at + old.len(), new);
        (self.anchor, self.draft.cursor) = pos;
        to.push(e);
        self.run = Run::Break;
        self.changed()
    }
    pub fn key(&mut self, k: Key, m: Mods) -> bool {
        let c = self.draft.cursor;
        let s = &self.draft.text;
        let sel = self.selection();
        let prev = || if m.ctrl { s[..c].unicode_word_indices().next_back().map_or(0, |p| p.0) } else { s[..c].grapheme_indices(true).next_back().map_or(0, |p| p.0) };
        let next = || if m.ctrl { s[c..].unicode_word_indices().next().map_or(s.len(), |(i, w)| c + i + w.len()) } else { c + s[c..].graphemes(true).next().map_or(0, str::len) };
        let row = self.caret_row();
        match k {
            Key::Char('z') if m.ctrl => self.travel(m.shift),
            Key::Char('y') if m.ctrl => self.travel(true),
            Key::Char('a') if m.ctrl => self.select_all(),
            Key::Backspace | Key::Delete => {
                let (r, run) = if !sel.is_empty() {
                    (sel, Run::Break)
                } else if k == Key::Backspace {
                    (prev()..c, Run::Erasing)
                } else {
                    (c..next(), Run::Break)
                };
                self.replace(r, "", run)
            }
            Key::Left | Key::Right => {
                let left = k == Key::Left;
                let pos = if !m.shift && !sel.is_empty() {
                    if left {
                        sel.start
                    } else {
                        sel.end
                    }
                } else if left {
                    prev()
                } else {
                    next()
                };
                self.select(pos, m.shift)
            }
            Key::Home | Key::End => {
                let home = k == Key::Home;
                let mut line = self.stops.iter().filter(|(_, r)| row.is_some_and(|u| u.y == r.y));
                let pos = if home { line.next() } else { line.next_back() };
                let at = match pos {
                    _ if m.ctrl => {
                        if home {
                            0
                        } else {
                            s.len()
                        }
                    }
                    Some((at, _)) => *at,
                    None if home => s[..c].rfind('\n').map_or(0, |i| i + 1),
                    None => s[c..].find('\n').map_or(s.len(), |i| c + i),
                };
                self.select(at, m.shift)
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let at = self.vertical(k).unwrap_or_else(|| self.logical_vertical(k));
                self.select(at, m.shift)
            }
            _ => return false,
        }
        true
    }
    pub fn wheel(&mut self, wheel: Wheel) -> bool {
        self.push(wheel.vertical(self.viewport.h), wheel.feel)
    }
    pub fn nudge(&mut self, delta: f32) -> bool {
        self.push(f64::from(delta), Feel::Notch)
    }
    pub fn push(&mut self, delta: f64, feel: Feel) -> bool {
        let (before, after) = self.room();
        if delta == 0. || (if delta < 0. { before } else { after }) <= 0. {
            return self.glide.oppose(delta);
        }
        self.reveal = false;
        if feel == Feel::Direct {
            self.glide.oppose(delta);
            self.shift(delta as f32);
        } else {
            self.glide.push(delta, feel);
        }
        true
    }
    fn room(&self) -> (f64, f64) {
        let Range { start, end } = self.window(self.page.unwrap_or(self.draft.cursor));
        let before = if start > 0 { f64::INFINITY } else { f64::from(self.scroll) };
        let after = if end < self.draft.text.len() { f64::INFINITY } else { f64::from(self.maximum - self.scroll) };
        (before, after)
    }
    fn shift(&mut self, by: f32) {
        if let Some((_, _, offset)) = &mut self.scroll_target {
            *offset += by;
            return;
        }
        let (before, after) = self.room();
        let next = self.scroll + by;
        if (next <= 0. && before.is_infinite()) || (next >= self.maximum && after.is_infinite()) {
            let top = self.viewport.y;
            if let Some((at, row)) = self.stops.iter().find(|(_, row)| row.bottom() > top) {
                self.page = Some(*at);
                self.scroll_target = Some((*at, true, top - row.y + by));
                return;
            }
        }
        self.scroll = next.clamp(0., self.maximum);
    }
    fn advance<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, held: bool) {
        if held {
            self.glide.stop();
        }
        if !self.glide.moving() {
            return;
        }
        let (before, after) = self.room();
        let travel = self.glide.step(ui.now, ui.animate, before, after);
        self.shift(travel as f32);
        if self.glide.moving() {
            ui.animate();
        } else if self.scroll_target.is_none() {
            self.scroll = self.scroll.round();
        }
    }
    pub fn scroll_to(&mut self, at: usize, top: bool) {
        let at = floor(&self.draft.text, at);
        self.glide.stop();
        self.page = Some(at);
        self.reveal = false;
        self.scroll_target = Some((at, top, 0.));
    }
    fn layout<B: TextBackend>(ui: &mut Ui<'_, B>, text: &str, spans: &[Span], width: f32, line: f32, spare: Option<TextLayout>) -> TextLayout {
        let mut layout = match spare {
            Some(layout) => layout.restart(width.max(1.), line, line * 2., true),
            None => TextLayout::new(width.max(1.), line, line * 2., true),
        };
        layout.step(ui.gfx, text, spans, usize::MAX);
        layout
    }

    pub fn measure<B: TextBackend>(&self, ui: &mut Ui<'_, B>, width: f32, limit: f32, spare: &mut Option<TextLayout>) -> (f32, Option<TextLayout>) {
        let line = ui.line_height(TextRole::Prose);
        if self.draft.text.is_empty() && self.preedit.text.is_empty() {
            return (line, None);
        }
        if self.draft.text.len() > 8192 || self.draft.text.lines().take(32).count() as f32 * line > limit {
            return (limit, None);
        }
        let mut text = Cow::Borrowed(self.draft.text.as_str());
        if !self.preedit.text.is_empty() {
            text.to_mut().replace_range(self.selection(), &self.preedit.text);
        }
        let spans = [Span::new(0..text.len(), ui.style(TextRole::Prose), ui.palette.text)];
        let layout = Self::layout(ui, &text, &spans, width, line, spare.take());
        (layout.height().min(limit), Some(layout))
    }

    pub fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, focus: bool, hint: &str) -> Option<Rect> {
        self.draw_measured(ui, area, focus, hint, None)
    }

    pub fn draw_measured<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, focus: bool, hint: &str, measured: Option<&TextLayout>) -> Option<Rect> {
        self.glyphs = 0..0;
        let role = TextRole::Prose;
        let composing = focus && !self.preedit.text.is_empty();
        if self.reveal || composing {
            self.scroll_target = None;
            self.page = None
        }
        self.advance(ui, self.reveal || composing);
        let origin = self.page.unwrap_or(self.draft.cursor);
        let window = self.window(origin);
        let Range { start: base, end } = window;
        let mut composed = None;
        let visible = |at: usize| at.clamp(base, end) - base;
        let mut cursor = visible(self.draft.cursor);
        let selected = self.selection();
        let sel = visible(selected.start)..visible(selected.end);
        let mut spans = SmallVec::<[Span; 3]>::new();
        let style = ui.style(role);
        if composing {
            let mut text = self.draft.text[window.clone()].to_owned();
            text.replace_range(sel.clone(), &self.preedit.text);
            let end = sel.start + self.preedit.text.len();
            cursor = sel.start + self.preedit.cursor.unwrap_or(self.preedit.text.len()).min(self.preedit.text.len());
            if sel.start > 0 {
                spans.push(Span::new(0..sel.start, style, ui.palette.text))
            }
            let mut span = Span::new(sel.start..end, style, ui.palette.text);
            span.underline = true;
            spans.push(span);
            if end < text.len() {
                spans.push(Span::new(end..text.len(), style, ui.palette.text))
            }
            composed = Some(text);
        } else {
            spans.push(Span::new(0..window.len(), style, ui.palette.text))
        }
        let h = ui.line_height(role);
        self.font = Some((style, h));
        if self.draft.text.is_empty() && !composing {
            self.viewport = area;
            self.maximum = 0.;
            self.scroll = 0.;
            self.glide.stop();
            self.reveal = false;
            self.page = None;
            let caret = Rect::new(area.x, area.y, 1., h);
            self.stops.clear();
            self.far.clear();
            self.stops.push((0, caret));
            let first = ui.gfx.dl.instances.len();
            ui.label(Rect::new(area.x, area.y, area.w, h), hint, role, ui.palette.secondary);
            if focus {
                ui.gfx.dl.rect(caret, ui.palette.text)
            }
            ui.gfx.dl.confine(first, area);
            return focus.then_some(caret);
        }
        let measured = measured.filter(|_| self.preedit.text.is_empty());
        let key = Wrap { revision: self.draft.revision, window: window.clone(), style, line: h, area, corner: self.corner };
        let built = if measured.is_some() {
            None
        } else if let Some((_, layout)) = self.kept.take().filter(|(kept, _)| !composing && *kept == key) {
            Some(layout)
        } else {
            let text = composed.as_deref().unwrap_or(&self.draft.text[window.clone()]);
            Some(self.wrapped(area, |cut| {
                let mut layout = TextLayout::new(area.w.max(1.), h, h * 2., true);
                if let Some((top, height, width)) = cut {
                    layout.exclude_right(top, height, width);
                }
                layout.step(ui.gfx, text, &spans, usize::MAX);
                Some(layout)
            })?)
        };
        let p = measured.or(built.as_ref())?;
        let caret = self.place(p, area, h, window.clone(), cursor, composing);
        let y = area.y - self.scroll.round();
        let absolute = |r: Rect| Rect::new(area.x + r.x, y + r.y, r.w, r.h);
        let first = ui.gfx.dl.instances.len();
        if focus && !composing {
            for r in p.selection(sel) {
                ui.gfx.dl.rect(absolute(r), ui.palette.selection)
            }
        }
        let top = (self.scroll.round() / h) as usize;
        let bottom = ((area.bottom() - y) / h).ceil() as usize;
        let text = composed.as_deref().unwrap_or(&self.draft.text[window.clone()]);
        let start = ui.gfx.dl.instances.len();
        let rows = top..bottom.min(p.lines().len());
        p.draw(ui.gfx, text, &spans, area.x, y, rows);
        self.glyphs = start..ui.gfx.dl.instances.len();
        let focus = focus && (base..=end).contains(&self.draft.cursor);
        if focus {
            ui.gfx.dl.rect(caret, ui.palette.text)
        }
        ui.gfx.dl.confine(first, area);
        self.kept = built.filter(|_| self.glide.moving()).map(|layout| (key, layout));
        focus.then_some(caret)
    }
}
