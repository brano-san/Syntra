use super::*;
use syntra_gfx::paragraph::{TextLayout, Span};
use std::cell::RefCell;
use std::borrow::Cow;
use std::hash::{Hash, Hasher, DefaultHasher};

const LIMIT: usize = 24 << 20;

#[derive(Default)]
struct Store {
    bytes: usize,
    clock: u64,
    order: BTreeMap<u64, (u64, BlockId)>,
    entries: HashMap<(u64, BlockId), (u64, usize, Cache)>,
}

thread_local! {static STORE:RefCell<Store>=RefCell::new(Store::default())}

impl Store {
    fn take(&mut self, key: (u64, BlockId)) -> Option<Cache> {
        let (stamp, bytes, entry) = self.entries.remove(&key)?;
        self.order.remove(&stamp);
        self.bytes -= bytes;
        Some(entry)
    }
}

pub(super) fn take(id: u64, block: &Block) -> Cache {
    let mut cache = STORE.with_borrow_mut(|s| s.take((id, block.id))).unwrap_or_default();
    if cache.revision != block.revision && !cache.growing {
        cache = Cache::default()
    }
    cache.revision = block.revision;
    if let Body::Assistant { text, .. } = &block.body {
        if text.len() > 65536 && !cache.large_table(text) {
            cache.length = text.len();
            cache.md = None;
            cache.md_bytes = 0;
            cache.tables.clear();
        }
    }
    cache.tick += 1;
    cache
}
pub(super) fn put(id: u64, block: BlockId, mut cache: Cache) {
    cache.growing = false;
    let keep = if cache.pages.bytes() > 0 { 2 } else { 0 };
    cache.text.retain(|_, (stamp, _)| cache.tick - *stamp <= keep);
    if cache.text.capacity() > cache.text.len() * 4 + 128 {
        cache.text.shrink_to_fit()
    }
    let weight = cache.weight();
    if weight > LIMIT {
        return;
    }
    STORE.with_borrow_mut(|s| {
        while s.bytes + weight > LIMIT {
            let Some((_, key)) = s.order.pop_first() else { break };
            s.take(key);
        }
        let stamp = s.clock;
        s.clock += 1;
        s.bytes += weight;
        s.order.insert(stamp, (id, block));
        s.entries.insert((id, block), (stamp, weight, cache));
    })
}
pub(super) fn rewrap(id: u64) {
    STORE.with_borrow_mut(|s| {
        for ((view, _), (_, _, entry)) in &mut s.entries {
            if *view == id {
                entry.pages.clear();
            }
        }
    })
}
pub(super) fn table_geometry(id: u64) -> Option<Rc<table::Geometry>> {
    STORE.with_borrow(|store| store.entries.get(&(id, BlockId(0)))?.2.tables.values().next().cloned())
}
pub(super) fn parsed(id: u64, block: &Block) -> Option<Rc<Markdown>> {
    STORE.with_borrow(|store| {
        let cache = &store.entries.get(&(id, block.id))?.2;
        if cache.revision != block.revision {
            return None;
        }
        cache.md.clone()
    })
}
pub(super) fn timeline(id: u64, block: BlockId) -> Option<Rc<work::Timeline>> {
    STORE.with_borrow(|store| store.entries.get(&(id, block))?.2.summary.clone())
}
pub(super) fn release(id: u64) {
    let _ = STORE.try_with(|store| {
        let mut s = store.borrow_mut();
        let keys = s.entries.keys().filter(|(k, _)| *k == id).copied().collect::<Vec<_>>();
        for key in keys {
            s.take(key);
        }
        if s.entries.is_empty() {
            *s = Store::default()
        }
    });
}
pub(super) fn discard(id: u64, block: BlockId) {
    STORE.with_borrow_mut(|s| {
        s.take((id, block));
    })
}
pub(super) fn output_changed(id: u64, block: BlockId, index: u32) {
    STORE.with_borrow_mut(|s| {
        if let Some((_, _, cache)) = s.entries.get_mut(&(id, block)) {
            cache.lines.retain(|(leaf, _), _| !matches!(leaf, Leaf::Operation { index: at, field: OperationField::Output, .. } if *at == index));
        }
    })
}
pub(super) fn grow(id: u64, block: BlockId, from: u64) {
    STORE.with_borrow_mut(|s| {
        if let Some((_, _, cache)) = s.entries.get_mut(&(id, block)) {
            cache.growing = cache.growing || cache.presentation.as_deref().map_or(cache.length, |p| p.scanned()) as u64 == from;
        }
    })
}
pub(super) fn bytes(id: u64) -> usize {
    STORE.with_borrow(|s| s.entries.iter().filter(|((k, _), _)| *k == id).map(|(_, (_, w, _))| w).sum())
}
pub(super) fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

#[derive(Default)]
pub(super) struct Cache {
    tick: u64,
    revision: u32,
    growing: bool,
    length: usize,
    pub md: Option<Rc<Markdown>>,
    pub presentation: Option<Box<syntra_core::directives::Presentation>>,
    projected: bool,
    md_bytes: usize,
    pub tables: HashMap<usize, Rc<table::Geometry>>,
    pub large_table_len: Option<(usize, bool)>,
    pub summary: Option<Rc<work::Timeline>>,
    text: HashMap<u64, (u64, Rc<Laid>)>,
    pub lines: HashMap<(Leaf, usize), code::Index>,
    pub tokens: crate::markdown::tokens::Tokens,
    pub pages: super::pages::Pages,
    pub fences: code::Fences,
    windows: HashMap<usize, (usize, Rc<Rich>)>,
    diagrams: HashMap<usize, (u64, Option<Rc<mermaid::Diagram>>)>,
}

pub(super) struct Laid {
    format: u64,
    pub unit: selection::Unit,
    pub rich: Rich,
    pub layout: TextLayout,
    pub spans: Vec<Span>,
    pub formulas: Vec<math::Formula>,
}

#[derive(Clone, Copy, Hash)]
pub(super) enum LayoutText<'a> {
    Styled(&'a Rich),
    AlignedCell { rich: &'a Rich, centered: bool },
    Plain(&'a str, usize),
    Approval(&'a str, usize),
    Title(&'a str, usize),
    Code { line: &'a str, start: usize, bounds: (usize, usize), tokens: &'a [(u32, u32, crate::markdown::syntax::Tone)], links: bool, review: bool },
    Wrapped { text: &'a str, base: usize, language: &'a str, mapping: Option<&'a Rich> },
}

impl<'a> LayoutText<'a> {
    fn rich(self, syntax: &mut crate::markdown::tokens::Tokens) -> Cow<'a, Rich> {
        Cow::Owned(match self {
            Self::Styled(rich) | Self::AlignedCell { rich, .. } => return Cow::Borrowed(rich),
            Self::Title(text, _) => cards::review_text(text, 0),
            Self::Approval(text, start) => cards::review_text(text, start),
            Self::Plain(text, start) => Rich::plain(text, start),
            Self::Code { line, start, review: true, .. } if line.contains(cards::direction_control) => cards::review_text(line, start),
            Self::Code { line, start, tokens, links, .. } => code::styled_line(line, start, tokens, links),
            Self::Wrapped { text, base, language, mapping } => {
                let styled = code::styled_listing(text, base, language, syntax);
                let Some(map) = mapping else { return Cow::Owned(styled) };
                let mut rich = Rich::default();
                for run in styled.runs {
                    let mut at = run.shown.start;
                    while at < run.shown.end {
                        let end = map.runs[map.runs.partition_point(|r| r.shown.end <= at)].shown.end.min(run.shown.end);
                        rich.push(&text[at..end], map.source(at, false)..map.source(end, true), &run.style);
                        at = end;
                    }
                }
                rich
            }
        })
    }
}

pub(super) fn code_font<B: TextBackend>(ui: &Ui<'_, B>) -> syntra_gfx::text::FontStyle {
    ui.style(TextRole::Code)
}

pub(super) fn run_font<B: TextBackend>(ui: &Ui<'_, B>, role: TextRole, style: &crate::markdown::Style) -> syntra_gfx::text::FontStyle {
    let mut font = if style.code { code_font(ui) } else { ui.style(role) };
    font.bold |= style.strong;
    font.italic = style.emphasis;
    font
}

fn spans<B: TextBackend>(ui: &Ui<'_, B>, rich: &Rich, role: TextRole, color: Color) -> Vec<Span> {
    rich.runs
        .iter()
        .map(|r| {
            let font = run_font(ui, role, &r.style);
            let mut span = Span::new(r.shown.clone(), font, if r.style.link.is_some() { ui.palette.blue } else { code::tone(ui.palette, r.style.tone, color) });
            span.strike = r.style.strike;
            span
        })
        .collect()
}

impl Cache {
    pub fn diagram<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, base: usize, source: &str) -> Option<Rc<mermaid::Diagram>> {
        if source.len() > 4096 || self.diagrams.len() >= 8 && !self.diagrams.contains_key(&base) {
            return None;
        }
        let key = hash((source, ui.style(TextRole::Control), ui.style(TextRole::Caption), ui.scale.to_bits()));
        if let Some((cached, result)) = self.diagrams.get(&base) {
            if *cached == key {
                return result.clone();
            }
        }
        let result = mermaid::Diagram::layout(ui, source).map(Rc::new);
        self.diagrams.insert(base, (key, result.clone()));
        result
    }

    pub fn assistant<'a>(&mut self, src: &'a str, codex: bool, streaming: bool, ru: bool) -> &'a str {
        if !codex {
            return src;
        }
        let presentation = self.presentation.get_or_insert_with(Default::default);
        presentation.append_localized(src, streaming, ru);
        &src[..presentation.visible_end]
    }

    pub fn assistant_range(&self, src: &str, range: Range<usize>) -> Markdown {
        let mut start = range.start;
        let mut body = None;
        if let Some(closing) = self.fences.continuation(start) {
            body = Some(start..closing.start.min(range.end));
            start = closing.end.min(range.end);
        }
        let mut doc = match self.presentation.as_deref() {
            Some(presentation) => Markdown::with_activities(src, start..range.end, presentation),
            None => Markdown::fragment(&src[start..range.end], start),
        };
        if let Some(content) = body.filter(|r| !r.is_empty()) {
            doc.parts.insert(0, crate::markdown::Part { kind: Kind::Code { language: String::new(), content }, ..Default::default() });
        }
        doc
    }

    pub fn markdown(&mut self, src: &str) -> Rc<Markdown> {
        let presentation = self.presentation.as_deref().filter(|p| p.has_rows());
        let projected = presentation.is_some();
        if self.projected != projected {
            self.md = None;
            self.projected = projected;
        }
        let parse = self.length != src.len() || self.md.is_none();
        let md = self.md.get_or_insert_with(Default::default);
        if parse {
            self.tables.clear();
            let _span = syntra_gfx::diagnostics::span("markdown");
            let append = |doc: &mut Markdown| {
                if let Some(presentation) = presentation {
                    doc.append_activities(src, presentation);
                } else {
                    doc.append(src);
                }
            };
            if let Some(doc) = Rc::get_mut(md) {
                append(doc);
            } else {
                let mut doc = Markdown::default();
                append(&mut doc);
                *md = Rc::new(doc);
            }
            self.length = src.len();
            self.md_bytes = md.heap();
        }
        md.clone()
    }
    pub fn fragment(&mut self, text: &str, range: Range<usize>) -> Rc<Rich> {
        if let Some((end, rich)) = self.windows.get(&range.start) {
            if *end == range.end {
                return rich.clone();
            }
        }
        if self.windows.len() >= 32 {
            self.windows.clear()
        }
        let _span = syntra_gfx::diagnostics::span("markdown.fragment");
        let s = &text[range.clone()];
        let rich = Rc::new(if self.fences.continuation(range.start).is_some() || s.contains(['$', '*', '_', '[', '`', '~', '<', '&', '\n', ':', '/', '.']) { self.assistant_range(text, range.clone()).flatten(text) } else { Rich::plain(s, range.start) });
        self.windows.insert(range.start, (range.end, rich.clone()));
        rich
    }
    fn weight(&self) -> usize {
        size_of::<Self>()
            + 160
            + self.tables.capacity() * 24
            + self.tables.values().map(|t| t.weight()).sum::<usize>()
            + self.windows.values().map(|(_, r)| r.heap() + 128).sum::<usize>()
            + self.diagrams.capacity() * 48
            + self.diagrams.values().filter_map(|(_, d)| d.as_ref()).map(|d| d.heap() + 16).sum::<usize>()
            + self.md_bytes
            + self.presentation.as_deref().map_or(0, |p| size_of_val(p) + p.heap())
            + self.summary.as_ref().map_or(0, |s| s.weight())
            + self.text.capacity() * 32
            + self.text.values().map(|(_, l)| l.formulas.capacity() * size_of::<math::Formula>() + l.formulas.iter().map(math::Formula::heap).sum::<usize>()).sum::<usize>()
            + self.text.values().map(|(_, l)| l.layout.heap_bytes() + l.rich.heap() + l.spans.capacity() * size_of::<Span>() + size_of::<Laid>() + 16).sum::<usize>()
            + self.lines.values().map(code::Index::weight).sum::<usize>()
            + self.tokens.weight()
            + self.lines.capacity() * (size_of::<code::Index>() + 48)
            + self.pages.bytes()
            + self.fences.bytes()
    }

    pub fn layout<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, source: LayoutText<'_>, format: Format, budget: Option<&LayoutBudget>, stats: &mut FrameStats) -> Rc<Laid> {
        let Format { role, width, color, wrap } = format;
        let unit = match source {
            LayoutText::Code { bounds: (start, end), .. } => selection::Unit::Line(start, end),
            LayoutText::Title(_, end) => selection::Unit::Line(0, end),
            _ if role == TextRole::Code => selection::Unit::Lines,
            _ => selection::Unit::Block,
        };
        let alignment = match source {
            LayoutText::AlignedCell { centered, .. } => Some(centered),
            _ => None,
        };
        let format = hash((width.to_bits(), color.0, ui.style(role), ui.line_height(role).to_bits(), ui.palette.dark, ui.russian, wrap, unit, alignment));
        let key = hash((source, format));
        if self.text.contains_key(&key) {
            stats.layout_hits += 1;
        } else {
            stats.layout_misses += 1;
        }
        let growing = (self.growing && !self.text.contains_key(&key)).then(|| source.rich(&mut self.tokens));
        if let Some(rich) = growing.as_deref().filter(|r| !r.runs.iter().any(|r| r.style.math.is_some())) {
            let previous = self.text.iter().find_map(|(&k, (_, l))| (l.format == format && l.formulas.is_empty() && l.rich.origin() == rich.origin()).then_some(k));
            if let Some((_, mut cached)) = previous.and_then(|k| self.text.remove(&k)) {
                let shared = cached.rich.shared_prefix(rich);
                if let Some(l) = Rc::get_mut(&mut cached).and_then(|l| l.layout.resume(shared, &rich.text).then_some(l)) {
                    l.rich.clone_from(rich);
                    l.spans = spans(ui, rich, role, color);
                    if role != TextRole::Code && rich.runs.iter().any(|r| r.style.code) {
                        l.layout.align_to(ui.gfx.metrics(ui.style(role)));
                    }
                    self.text.insert(key, (self.tick, cached));
                }
            }
        }
        let (tick, cached) = self.text.entry(key).or_insert_with(|| {
            let _span = syntra_gfx::diagnostics::span("layout.cache_miss");
            let tab = if role == TextRole::Code { (ui.gfx.measure("0", code_font(ui)) * 256.).round() / 64. } else { code_font(ui).px() * 2.4 };
            let rich = growing.unwrap_or_else(|| source.rich(&mut self.tokens));
            let (rich, formulas, height) = math::prepare(ui, rich, role, width);
            let mut layout = TextLayout::new(width, height, tab, wrap);
            if role != TextRole::Code && rich.runs.iter().any(|r| r.style.code) {
                layout.align_to(ui.gfx.metrics(ui.style(role)));
            }
            let mut spans = spans(ui, &rich, role, color);
            for formula in &formulas {
                spans[formula.span].object_width = Some(formula.width());
            }
            (self.tick, Rc::new(Laid { format, unit, rich, layout, spans, formulas }))
        });
        *tick = self.tick;
        if !cached.layout.is_complete() {
            let _span = syntra_gfx::diagnostics::span("layout.shaping");
            if let Some(laid) = Rc::get_mut(cached) {
                let before = laid.layout.processed_bytes();
                while budget.is_none_or(LayoutBudget::available) {
                    let start = Instant::now();
                    let done = laid.layout.step(ui.gfx, &laid.rich.text, &laid.spans, if budget.is_some() { 128 } else { 4096 });
                    if let Some(b) = budget {
                        b.charge(start)
                    }
                    if done {
                        break;
                    }
                }
                stats.layout_bytes += laid.layout.processed_bytes() - before;
                if let Some(centered) = alignment {
                    laid.layout.align_wrapped_lines(&laid.rich.text, if centered { 0.5 } else { 1. });
                }
            }
            if !cached.layout.is_complete() {
                stats.pending = true
            }
        }
        cached.clone()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub width: f32,
    pub color: Color,
    pub role: TextRole,
    pub wrap: bool,
}
