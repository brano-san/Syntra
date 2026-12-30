use crate::model::Draft;
use crate::ui::{TextRole, Ui};
use syntra_gfx::input::{Key, Mods, Preedit};
use smallvec::SmallVec;
use syntra_gfx::paragraph::{Span, TextLayout};
use syntra_gfx::render::Rect;
use syntra_gfx::text::TextBackend;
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
#[derive(Default)]
pub(crate) struct Editor {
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
    scroll: f32,
    maximum: f32,
    reveal: bool,
    page: Option<usize>,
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
impl Editor {
    pub fn describe(&self, node: &mut syntra_gfx::a11y::Node, limit: usize) {
        let text = &self.draft.text;
        let end = text.floor_char_boundary(limit.min(text.len()));
        node.value = Some(text[..end].into());
        node.text_selection = Some(syntra_gfx::a11y::TextSelection { anchor_byte: self.anchor.min(end), caret_byte: self.draft.cursor.min(end) });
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
        let at = self.nearest(x, y);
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
    fn nearest(&self, x: f32, y: f32) -> usize {
        self.stops
            .iter()
            .min_by(|(_, a), (_, b)| {
                let dist = |r: &Rect| ((y - r.y - r.h * 0.5).abs(), (x - r.x).abs());
                dist(a).partial_cmp(&dist(b)).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(0, |p| p.0)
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
        let row = self.stops.iter().find(|p| p.0 == c).map(|p| p.1);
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
                self.select(pos.filter(|_| !m.ctrl).map_or(if home { 0 } else { s.len() }, |p| p.0), m.shift)
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                if let Some(r) = row {
                    let dy = if matches!(k, Key::Up | Key::Down) { r.h } else { self.viewport.h };
                    self.select(self.nearest(r.x, r.y + 0.5 * r.h + if matches!(k, Key::Up | Key::PageUp) { -dy } else { dy }), m.shift)
                }
            }
            _ => return false,
        }
        true
    }
    pub fn can_scroll(&self, by: f32) -> bool {
        (self.scroll + by).clamp(0., self.maximum) != self.scroll
    }
    pub fn scroll(&mut self, by: f32) {
        if self.draft.text.len() > 32768 && (self.scroll + by < 0. || self.scroll + by > self.maximum) {
            let edge = if by < 0. { self.stops.first() } else { self.stops.last() };
            if let Some((at, _)) = edge {
                self.page = Some(*at)
            }
        }
        self.scroll = (self.scroll + by).clamp(0., self.maximum);
        self.reveal = false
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
        if self.draft.text.len() > 8192 || self.draft.text.lines().take(32).count() as f32 * line >= limit {
            return (limit, None);
        }
        let mut text = Cow::Borrowed(self.draft.text.as_str());
        if !self.preedit.text.is_empty() {
            text.to_mut().replace_range(self.selection(), &self.preedit.text);
        }
        let spans = [Span::new(0..text.len(), ui.style(TextRole::Prose), ui.palette.text)];
        let layout = Self::layout(ui, &text, &spans, width, line, spare.take());
        (layout.height().min(limit), self.preedit.text.is_empty().then_some(layout))
    }

    pub fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, focus: bool, hint: &str) -> Option<Rect> {
        self.draw_measured(ui, area, focus, hint, None, 0.)
    }

    pub fn draw_measured<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, focus: bool, hint: &str, measured: Option<&TextLayout>, tail: f32) -> Option<Rect> {
        self.glyphs = 0..0;
        let role = TextRole::Prose;
        let composing = focus && !self.preedit.text.is_empty();
        if self.reveal || composing {
            self.page = None
        }
        let origin = self.page.unwrap_or(self.draft.cursor);
        let full = &self.draft.text;
        let (base, end) = if full.len() <= 32768 { (0, full.len()) } else { (floor(full, origin.saturating_sub(8192)), floor(full, origin.saturating_add(8192))) };
        let mut text = Cow::Borrowed(&full[base..end]);
        let visible = |at: usize| at.clamp(base, end) - base;
        let mut cursor = visible(self.draft.cursor);
        let selected = self.selection();
        let sel = visible(selected.start)..visible(selected.end);
        let mut spans = SmallVec::<[Span; 3]>::new();
        let style = ui.style(role);
        if composing {
            text.to_mut().replace_range(sel.clone(), &self.preedit.text);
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
        } else {
            spans.push(Span::new(0..text.len(), style, ui.palette.text))
        }
        let h = ui.line_height(role);
        if full.is_empty() && !composing {
            self.viewport = area;
            self.maximum = 0.;
            self.scroll = 0.;
            self.reveal = false;
            self.page = None;
            let caret = Rect::new(area.x, area.y, 1., h);
            self.stops.clear();
            self.stops.push((0, caret));
            let first = ui.gfx.dl.instances.len();
            ui.label(Rect::new(area.x, area.y, area.w, h), hint, role, ui.palette.secondary);
            if focus {
                ui.gfx.dl.rect(caret, ui.palette.text)
            }
            ui.gfx.dl.confine(first, area);
            return focus.then_some(caret);
        }
        let layout;
        let p = if let Some(measured) = measured {
            measured
        } else {
            layout = if let Some(corner) = self.corner {
                let build = |ui: &mut Ui<'_, B>, scroll: f32| {
                    let mut layout = TextLayout::new(area.w.max(1.), h, h * 2., true);
                    layout.exclude_right(corner.y - area.y + scroll, corner.h, (area.right() - corner.x).max(0.));
                    layout.step(ui.gfx, &text, &spans, usize::MAX);
                    layout
                };
                let mut layout = build(ui, self.scroll);
                let mut scroll = self.scroll;
                for _ in 0..3 {
                    let caret = layout.caret(cursor, false);
                    let next = if self.viewport != area || self.reveal || composing { scroll.min(caret.y).max(caret.bottom() - area.h) } else { scroll };
                    let next = next.clamp(0., (layout.height() - area.h).max(0.));
                    if next == scroll {
                        break;
                    }
                    scroll = next;
                    layout = build(ui, scroll);
                }
                self.scroll = scroll;
                layout
            } else {
                Self::layout(ui, &text, &spans, area.w, h, None)
            };
            &layout
        };
        let caret = p.caret(cursor, false);
        self.maximum = (p.height() - area.h).max(0.);
        if let Some(at) = self.page {
            if (self.scroll == 0. && base != 0) || (self.scroll >= self.maximum && end < full.len()) {
                self.scroll = p.caret(visible(at), false).y - area.h * 0.5
            }
        } else if self.viewport != area || self.reveal || composing {
            self.scroll = self.scroll.min(caret.y).max(caret.bottom() - area.h);
            self.reveal = false
        }
        self.viewport = area;
        self.scroll = self.scroll.clamp(0., self.maximum);
        let y = area.y - self.scroll;
        let last = p.lines().len().saturating_sub(1);
        let absolute = |r: Rect| Rect::new(area.x + r.x + if r.y >= last as f32 * h { tail } else { 0. }, y + r.y, r.w, r.h);
        let first = ui.gfx.dl.instances.len();
        if focus && !composing {
            for r in p.selection(sel) {
                ui.gfx.dl.rect(absolute(r), ui.palette.selection)
            }
        }
        let top = (self.scroll / h) as usize;
        let bottom = ((area.bottom() - y) / h).ceil() as usize;
        let start = ui.gfx.dl.instances.len();
        let rows = top..bottom.min(p.lines().len());
        if tail > 0. && rows.contains(&last) {
            p.draw(ui.gfx, &text, &spans, area.x, y, top..last);
            p.draw(ui.gfx, &text, &spans, area.x + tail, y, last..last + 1);
        } else {
            p.draw(ui.gfx, &text, &spans, area.x, y, rows);
        }
        self.glyphs = start..ui.gfx.dl.instances.len();
        self.stops.clear();
        for row in top..(top + (area.h / h).ceil() as usize + 2).min(p.lines().len()) {
            let start = self.stops.len();
            p.line_carets(row, |byte, caret| self.stops.push((base + byte, absolute(caret))));
            if p.lines()[row].runs.len() > 1 {
                self.stops[start..].sort_unstable_by_key(|&(byte, _)| byte);
            }
        }
        let caret = absolute(caret);
        let focus = focus && (base..=end).contains(&self.draft.cursor);
        if focus {
            ui.gfx.dl.rect(caret, ui.palette.text)
        }
        ui.gfx.dl.confine(first, area);
        focus.then_some(caret)
    }
}
