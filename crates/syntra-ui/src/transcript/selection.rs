use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Hash)]
pub(super) enum Unit {
    Block,
    Lines,
    Line(usize, usize),
}

#[derive(Clone, Copy)]
pub(crate) struct Drag<T> {
    anchor: (T, T),
    pub clicks: u8,
    pub x: f32,
    pub y: f32,
    moved: bool,
}

impl<T: Copy + Ord> Drag<T> {
    pub fn new(anchor: (T, T), clicks: u8, x: f32, y: f32) -> Self {
        Self { anchor, clicks, x, y, moved: false }
    }

    pub fn update(&mut self, x: f32, y: f32) -> bool {
        let changed = (self.x, self.y) != (x, y);
        self.moved |= changed;
        (self.x, self.y) = (x, y);
        changed
    }

    pub fn extend(&self, range: (T, T)) -> (T, T) {
        self.extend_by(range, |a, b| a.cmp(&b))
    }

    pub fn extend_by(&self, (start, end): (T, T), compare: impl FnOnce(T, T) -> std::cmp::Ordering) -> (T, T) {
        use std::cmp::Ordering;
        match compare(start, self.anchor.0) {
            Ordering::Less => (self.anchor.1, start),
            Ordering::Equal => (self.anchor.0, end.max(self.anchor.1)),
            Ordering::Greater => (self.anchor.0, end),
        }
    }

    pub fn speed(&self, top: f32, height: f32, scale: f32) -> f32 {
        self.edge_speed(self.y, top, height, scale)
    }

    pub fn edge_speed(&self, at: f32, start: f32, length: f32, scale: f32) -> f32 {
        if !self.moved {
            return 0.;
        }
        let margin = (12. * scale).min(length * 0.25);
        let delta = (at - (start + length - margin)).max(0.) - (start + margin - at).max(0.);
        (delta / scale.max(0.1)).clamp(-90., 90.) * 14.
    }
}

pub(crate) fn word(text: &str, byte: usize, after: bool) -> Range<usize> {
    let at = text.floor_char_boundary(byte.saturating_sub(usize::from(after)));
    let Some(c) = text[at..].chars().next() else { return at..at };
    let space = c.is_whitespace();
    let boundary = |c: char| c.is_whitespace() != space || matches!(c, '\r' | '\n');
    let left = text[..at].trim_end_matches(|c| !boundary(c)).len();
    let right = text[at..].find(boundary).map_or(text.len(), |i| at + i);
    let Some((offset, chunk)) = text[left..right].split_word_bound_indices().find(|(i, s)| i + s.len() > at - left) else { return at..at };
    let mut start = left + offset;
    let mut end = start + chunk.len();
    for (i, _) in chunk.match_indices(['.', ':']) {
        if chunk[i..].graphemes(true).next().is_some_and(|g| g.len() > 1) {
            continue;
        }
        if chunk.as_bytes().get(i.wrapping_sub(1)).is_some_and(u8::is_ascii_digit) && chunk.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        let dot = left + offset + i;
        if dot == at {
            return dot..dot + 1;
        }
        if dot > at {
            end = dot;
            break;
        }
        start = dot + 1;
    }
    start..end
}

pub(crate) fn line(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    start..start + text[start..end].trim_end_matches('\r').len()
}
