pub(crate) const INLINE_APPROVALS: bool = true;
pub(crate) use crate::transcript::{DocContext, ImageInfo, LayoutBudget, LeafPage, TranscriptView};
use syntra_gfx::paragraph::{Line, Span, TextLayout};
use syntra_gfx::render::Rect;
use syntra_gfx::text::{Gfx, TextBackend};
use std::ops::Range;

pub(crate) struct Paragraph<'a> {
    layout: TextLayout,
    text: &'a str,
    spans: &'a [Span],
    line: f32,
}
impl<'a> Paragraph<'a> {
    pub fn new(text: &'a str, spans: &'a [Span], width: f32, line: f32, tab: f32, wrap: bool) -> Self {
        Self { layout: TextLayout::new(width, line, tab, wrap), text, spans, line }
    }
    pub fn layout<B: TextBackend>(&mut self, gfx: &mut Gfx<B>) {
        self.layout.step(gfx, self.text, self.spans, usize::MAX);
    }
    pub fn caret(&self, at: usize) -> Rect {
        self.layout.caret(at, false)
    }
    pub fn lines(&self) -> &[Line] {
        self.layout.lines()
    }
    pub fn height(&self) -> f32 {
        self.layout.height()
    }
    pub fn selection_rects(&self, r: Range<usize>) -> Vec<Rect> {
        self.layout.selection(r)
    }
    pub fn draw<B: TextBackend>(&self, gfx: &mut Gfx<B>, x: f32, y: f32, lines: Range<usize>, clip: Rect) {
        let start = ((clip.y - y) / self.line).floor() as usize;
        let end = ((clip.bottom() - y) / self.line).ceil() as usize;
        self.layout.draw(gfx, self.text, self.spans, x, y, start.max(lines.start)..end.min(lines.end))
    }
}
