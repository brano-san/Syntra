use super::*;
use cache::Format;
use unicode_segmentation::UnicodeSegmentation;

const PAGE: usize = 2048;

#[derive(Default)]
pub(super) struct Pages {
    base: usize,
    estimate: f64,
    deltas: Vec<f64>,
    pub tail: f32,
}

impl Pages {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn bytes(&self) -> usize {
        self.deltas.capacity() * size_of::<f64>()
    }

    fn resize(&mut self, base: usize, count: usize, estimate: f32) {
        if self.base != base || self.estimate != estimate as f64 {
            self.clear();
            self.base = base;
            self.estimate = estimate as f64;
        }
        self.deltas.truncate(count);
        while self.deltas.len() < count {
            let i = self.deltas.len();
            let from = i & (i + 1);
            let sum = self.delta(i) - self.delta(from);
            self.deltas.push(sum);
        }
    }

    fn delta(&self, mut i: usize) -> f64 {
        let mut sum = 0.;
        while i > 0 {
            sum += self.deltas[i - 1];
            i &= i - 1;
        }
        sum
    }

    fn top(&self, i: usize) -> f32 {
        (i as f64 * self.estimate + self.delta(i)) as f32
    }

    fn set(&mut self, mut i: usize, h: f32) {
        let diff = h as f64 - self.estimate - self.delta(i + 1) + self.delta(i);
        if diff != 0. {
            while i < self.deltas.len() {
                self.deltas[i] += diff;
                i |= i + 1;
            }
        }
    }

    fn at(&self, y: f32) -> usize {
        let mut i = 0;
        let mut delta = 0.;
        let mut bit = self.deltas.len().next_power_of_two();
        while bit != 0 {
            let n = i + bit;
            if n < self.deltas.len() && n as f64 * self.estimate + delta + self.deltas[n - 1] <= y as f64 {
                delta += self.deltas[n - 1];
                i = n;
            }
            bit >>= 1;
        }
        i
    }
}

pub(super) struct Coverage {
    pub span: Range<f32>,
    drawn: Range<f32>,
}

impl Coverage {
    pub fn offset(&mut self, d: f32) {
        self.span = self.span.start + d..self.span.end + d;
        self.drawn = self.drawn.start + d..self.drawn.end + d;
    }

    pub fn misses(&self, viewport: &Range<f32>) -> bool {
        let start = viewport.start.max(self.span.start);
        let end = viewport.end.min(self.span.end);
        end > start && (start + 0.5 < self.drawn.start || end > self.drawn.end + 0.5)
    }
}

struct Page {
    items: smallvec::SmallVec<[Item; 1]>,
    height: f32,
}

impl Page {
    fn caret(&self, at: TextPosition) -> f32 {
        let byte = at.byte as usize;
        self.items
            .iter()
            .rev()
            .find_map(|item| {
                let Draw::Text(_, laid) = &item.draw else { return None };
                (laid.rich.origin()? <= byte).then(|| item.rect.y + laid.layout.caret(laid.rich.visible(byte), at.after).y)
            })
            .unwrap_or(0.)
    }
}

fn edge(text: &str, i: usize, presentation: Option<&syntra_core::directives::Presentation>) -> usize {
    let edge = raw_edge(text, i);
    let Some(presentation) = presentation else { return edge };
    presentation.page_boundary(edge)
}

fn raw_edge(text: &str, i: usize) -> usize {
    let at = text.floor_char_boundary((i * PAGE).min(text.len()));
    if at == text.len() {
        return at;
    }
    if text[..at].ends_with('\r') && text[at..].starts_with('\n') {
        return at + 1;
    }
    let lines = text.ceil_char_boundary(at.saturating_sub(256));
    if let Some(pos) = text[lines..at].rfind('\n') {
        return lines + pos + 1;
    }
    let left = text.ceil_char_boundary(at.saturating_sub(96));
    text[left..at].rfind(char::is_whitespace).map_or_else(|| text[left..].grapheme_indices(true).find(|(i, _)| left + i >= at).map_or(text.len(), |(i, _)| left + i), |n| left + n + text[left + n..].chars().next().map_or(0, char::len_utf8))
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    fn page_layout(&mut self, text: &str, base: usize, i: usize, format: Format) -> Page {
        let start = Instant::now();
        let presentation = self.cache.presentation.as_deref();
        let a = edge(text, i, presentation);
        let b = edge(text, i + 1, presentation);
        if a == b {
            return Page { items: smallvec::SmallVec::new(), height: 0. };
        }
        if presentation.is_some_and(|p| p.rows(a..b).next().is_some()) {
            let doc = self.cache.assistant_range(text, a..b);
            let first = self.scene.items.len();
            let y = std::mem::take(&mut self.y);
            for part in &doc.parts {
                match &part.kind {
                    Kind::Activity(kind) => self.activity_row(*kind, &part.rich),
                    Kind::Code { content, .. } if part.rich.text.is_empty() => self.text(LayoutText::Plain(&text[content.clone()], content.start), TextRole::Code, format.color, 0., format.width, Leaf::Text),
                    _ => self.text(LayoutText::Styled(&part.rich), format.role, format.color, 0., format.width, Leaf::Text),
                }
            }
            self.context.budget.charge(start);
            return Page { items: self.scene.items.drain(first..).collect(), height: std::mem::replace(&mut self.y, y) };
        }
        let fragment;
        let rich = if matches!(self.block.body, Body::Assistant { .. }) {
            fragment = self.cache.fragment(text, a..b);
            LayoutText::Styled(&fragment)
        } else {
            let part = &text[a..b];
            let line = if b < text.len() { part.strip_suffix("\r\n").or_else(|| part.strip_suffix('\n')).unwrap_or(part) } else { part };
            if matches!(self.block.body, Body::Approval { .. }) {
                LayoutText::Approval(line, base + a)
            } else {
                LayoutText::Plain(line, base + a)
            }
        };
        let laid = self.cache.layout(self.ui, rich, format, None, self.stats);
        self.context.budget.charge(start);
        let height = laid.layout.height();
        let item = Item { rect: Rect::new(0., 0., format.width, height), draw: Draw::Text(Leaf::Text, laid), clip: None, action: None };
        Page { items: smallvec::smallvec![item], height }
    }

    pub fn window_text(&mut self, text: &str, role: TextRole, color: Color, x: f32, w: f32, base: usize) {
        let _span = syntra_gfx::diagnostics::span("layout.visible_pages");
        let count = text.len().div_ceil(PAGE);
        let line = self.ui.line_height(role);
        let columns = (w / (self.ui.style(role).px() * 0.55)).max(1.);
        let explicit = if matches!(self.block.body, Body::User { .. }) { self.meta.lines.saturating_sub(1) as f32 / count as f32 } else { 0. };
        let estimate = (PAGE as f32 / columns).ceil().max(explicit) * line;
        let format = Format { role, width: w, color, wrap: true };
        let origin = self.y;
        let h = (self.window.end - self.window.start) / 3.;
        let pages = &mut self.cache.pages;
        pages.resize(base, count, estimate);
        let total = pages.top(count);
        let requested = self.window.start + h - origin;
        let from_end = self.distance_to_end.map(|d| d - pages.tail);
        let target = from_end.map_or(requested, |d| total - d);
        let anchor = match self.state.scroll {
            Scroll::Reading { at, offset } if at.block == self.block.id && at.leaf == Leaf::Text && (base..=base + text.len()).contains(&(at.byte as usize)) && at != first(at.block) => Some((at, offset as f32 * self.ui.scale)),
            _ => None,
        };
        let pivot = if let Some((at, _)) = anchor {
            let byte = at.byte as usize - base;
            let mut i = (byte / PAGE).min(count - 1);
            if i > 0 && byte < edge(text, i, self.cache.presentation.as_deref()) {
                i -= 1;
            }
            while i + 1 < count && edge(text, i + 1, self.cache.presentation.as_deref()) <= byte {
                i += 1;
            }
            i
        } else if from_end.is_some() {
            count - 1
        } else {
            pages.at(target)
        };
        let top = pages.top(pivot);
        let end = pages.top(pivot + 1);
        let middle = self.page_layout(text, base, pivot, format);
        let height = middle.height;
        self.cache.pages.set(pivot, height);
        let local = if let Some((at, offset)) = anchor {
            middle.caret(at) + offset
        } else if let Some(distance) = from_end {
            height - distance
        } else if target < 0. {
            target
        } else if self.movement < 0. && requested > 0. {
            (height - (end - target)).max(0.)
        } else {
            (target - top).min((height - 1.).max(0.))
        };
        let mut laid = vec![(pivot, middle)];
        let mut a = pivot;
        let mut b = pivot + 1;
        let mut upper = local;
        let mut lower = height - local;
        let margin = line * 2.;
        while lower < h + margin + (-local).clamp(0., h) && b < count {
            let l = self.page_layout(text, base, b, format);
            lower += l.height;
            self.cache.pages.set(b, l.height);
            laid.push((b, l));
            b += 1;
        }
        while upper < margin + (h - lower).clamp(0., h) && a > 0 {
            a -= 1;
            let l = self.page_layout(text, base, a, format);
            upper += l.height;
            self.cache.pages.set(a, l.height);
            laid.push((a, l));
        }
        let pages = &self.cache.pages;
        if anchor.is_none() && from_end.is_none() && requested > 0. && matches!(self.state.scroll,Scroll::Reading{at,..} if at.block==self.block.id && at==first(at.block)) {
            self.scene.shift = pages.top(pivot) + local - requested;
        }
        self.y = origin + pages.top(count);
        self.scene.paged.push(Coverage { span: origin..self.y, drawn: origin + pages.top(a)..origin + pages.top(b) });
        laid.sort_unstable_by_key(|(i, _)| *i);
        for (i, l) in laid {
            for mut item in l.items {
                item.rect.x += x;
                item.rect.y += origin + self.cache.pages.top(i);
                self.scene.items.push(item);
            }
        }
        let ahead = (h * 0.25 + self.movement.abs() * 1.5).min(h);
        let next = if self.movement < 0. && upper < ahead {
            a.checked_sub(1)
        } else if self.movement > 0. && lower < h + ahead && b < count {
            Some(b)
        } else {
            None
        };
        if let Some(i) = next.filter(|_| self.context.budget.available()) {
            self.page_layout(text, base, i, format);
        }
    }
}
