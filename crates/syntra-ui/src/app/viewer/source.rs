use super::*;
use crate::transcript::selection::{self, Drag};
use syntra_gfx::paragraph::TextLayout;

pub(super) struct Row {
    pub bounds: Rect,
    pub shown: Range<usize>,
    pub line: Range<usize>,
    pub layout: TextLayout,
}

#[derive(Default)]
pub(super) struct Selection {
    pub rows: Vec<Row>,
    range: Option<(usize, usize)>,
    drag: Option<Drag<usize>>,
    tick: Option<Instant>,
}

impl Selection {
    pub fn selected(&self) -> Option<Range<usize>> {
        self.range.map(|(a, b)| a.min(b)..a.max(b)).filter(|r| !r.is_empty())
    }

    fn spot(&self, text: &str, x: f32, y: f32, clicks: u8) -> Option<(usize, usize)> {
        let row = self.rows.get(self.rows.partition_point(|r| r.bounds.bottom() <= y).min(self.rows.len().saturating_sub(1)))?;
        if clicks >= 3 {
            return Some((row.line.start, row.line.end));
        }
        let (byte, after) = row.layout.hit(text.get(row.shown.clone())?, x - row.bounds.x, 0.);
        let at = row.shown.start + byte;
        if clicks == 2 {
            let range = selection::word(text.get(row.line.clone())?, at - row.line.start, after);
            return Some((row.line.start + range.start, row.line.start + range.end));
        }
        Some((at, at))
    }

    pub fn extend(&mut self, text: &str) -> bool {
        let Some(drag) = self.drag else { return false };
        let Some(to) = self.spot(text, drag.x, drag.y, drag.clicks) else { return false };
        let selection = drag.extend(to);
        self.range.replace(selection) != Some(selection)
    }

    pub fn scroll<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, body: Rect, offset: &mut f32, max: f32) {
        let Some(drag) = self.drag else { return };
        let speed = drag.speed(body.y, body.h, ui.scale);
        let dt = self.tick.replace(ui.now).map_or(0.016, |t| ui.now.saturating_duration_since(t).as_secs_f32().min(0.04));
        let next = (*offset + dt * speed * ui.scale).clamp(0., max);
        if next != *offset {
            *offset = next;
            ui.animate();
        }
    }
}

impl Viewer {
    pub(super) fn source_event(&mut self, e: &Event, cx: &mut dyn WindowCx) -> Option<Result<(), L>> {
        let Some(FilePreview::Text { text, .. }) = &self.page.result else { return None };
        match *e {
            Event::Key { key: Key::Char('a' | 'A'), mods, pressed: true, .. } if mods.ctrl && !self.find => self.source.range = Some((0, text.len())),
            Event::Key { key: Key::Char('c' | 'C') | Key::Insert, mods, pressed: true, .. } if mods.ctrl && !self.find => {
                if let Some(selected) = self.source.selected().and_then(|r| text.get(r)) {
                    if !cx.set_clipboard_text(selected) {
                        return Some(Err(L::Clipboard));
                    }
                }
            }
            Event::MouseDown { x, y, clicks, mods, button: MouseButton::Left } if self.body.contains(x, y) => {
                let range = self.source.spot(text, x, y, clicks)?;
                let anchor = self.source.range.filter(|_| mods.shift).map_or(range, |(a, _)| (a, a));
                let drag = Drag::new(anchor, clicks, x, y);
                self.source.range = Some(drag.extend(range));
                self.source.drag = Some(drag);
                self.source.tick = None;
                cx.capture_pointer(true);
            }
            Event::MouseMove { x, y, .. } if self.source.drag.is_some() || self.body.contains(x, y) => {
                cx.set_cursor(CursorIcon::Text);
                if self.source.drag.as_mut().is_some_and(|drag| drag.update(x, y)) {
                    self.source.extend(text);
                }
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } if self.source.drag.is_some() => {
                if self.source.drag.as_mut().is_some_and(|drag| drag.update(x, y)) {
                    self.source.extend(text);
                }
                self.source.drag = None;
                cx.capture_pointer(false);
            }
            Event::CaptureLost | Event::Focus(false) | Event::Visible(false) | Event::Key { key: Key::Escape, pressed: true, .. } if self.source.drag.take().is_some() => {
                cx.capture_pointer(false);
                return None;
            }
            _ => return None,
        }
        Some(Ok(()))
    }
}
