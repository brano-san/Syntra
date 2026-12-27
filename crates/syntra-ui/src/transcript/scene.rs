use super::*;
use cache::{Laid, Format};
use crate::markdown::Part;

#[derive(Clone, PartialEq)]
pub(super) enum Action {
    Navigate(navigator::Command),
    Expand(Expanded),
    Agent(syntra_core::ids::NativeId),
    More(BlockId, u32),
    Diff(Region),
    FoldFile(BlockId, Leaf),
    CodeOption(Region, code::OptionKind),
    Page(BlockId, Leaf, u64),
    Link(String, Option<String>),
    Picture(Rc<Picture>),
    Reply(BlockId, ApprovalId, usize),
    Choice(BlockId, usize, usize),
    Edit(BlockId, usize),
    CopyPath(String),
    RawInput(BlockId, u32),
    Copy(TextPosition, TextPosition),
    CopyMessage(BlockId),
    Timestamp(BlockId),
    Retry(BlockId),
}

#[derive(Clone, PartialEq)]
pub(super) struct Picture {
    pub key: u64,
    pub image: GalleryImage,
    pub alt: String,
}

pub(super) struct TextHit {
    pub local_y: f32,
    pub rect: Rect,
    pub clip: Rect,
    pub block: BlockId,
    pub leaf: Leaf,
    pub laid: Rc<Laid>,
}

pub(super) struct Hit {
    pub rect: Rect,
    pub action: Action,
    pub id: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Bar {
    pub area: Rect,
    pub region: Option<Region>,
    pub thumb: Rect,
    pub max: f64,
    pub position: f64,
    pub horizontal: bool,
}

pub(super) enum Draw {
    Area,
    Text(Leaf, Rc<Laid>),
    Control(Rc<Laid>),
    Target(String, Option<String>, Option<bool>),
    Label(String, TextRole, Color),
    Time(i64),
    Description(String),
    Fill(Color, f32),
    Border(Color, f32),
    Toggle(bool, Color),
    Task(bool),
    Button(String, Color),
    Glyph(icons::Glyph, Color),
    Picture(Rc<Picture>, f32, f32),
    Diagram(Rc<mermaid::Diagram>),
}

pub(super) struct Item {
    pub rect: Rect,
    pub draw: Draw,
    pub action: Option<Action>,
    pub clip: Option<Rect>,
}

#[derive(Default)]
pub(super) struct Scene {
    pub items: Vec<Item>,
    pub bars: Vec<Bar>,
    pub height: f32,
}

pub(super) struct Builder<'a, 'd, 'g, B: TextBackend> {
    pub ui: &'a mut Ui<'g, B>,
    pub context: &'a DocContext<'d>,
    pub block: &'d Block,
    pub meta: syntra_core::document::BlockMeta,
    pub state: &'a ViewState,
    pub session: SessionId,
    pub interact: &'a Interactions,
    pub cache: &'a mut cache::Cache,
    pub stats: &'a mut FrameStats,
    pub scene: Scene,
    pub w: f32,
    pub y: f32,
    pub window: Range<f32>,
    pub before_work: bool,
    pub follow_end: bool,
}

pub(super) fn gap(body: &Body, before_work: bool) -> f32 {
    if before_work || matches!(body, Body::Work(_) | Body::Approval { resolution: Some(_), .. }) {
        7.
    } else {
        16.
    }
}

impl<'d, B: TextBackend> Builder<'_, 'd, '_, B> {
    pub fn px(&self, n: f32) -> f32 {
        self.ui.px(n)
    }
    pub fn say<'t>(&self, en: &'t str, ru: &'t str) -> &'t str {
        self.ui.say(en, ru)
    }
    pub fn rect(&self, h: f32) -> Rect {
        Rect::new(0., self.y, self.w, self.px(h))
    }
    pub fn item(&mut self, rect: Rect, draw: Draw, action: Option<Action>) {
        self.scene.items.push(Item { rect, draw, action, clip: None })
    }
    pub fn label(&mut self, rect: Rect, s: impl Into<String>, role: TextRole, c: Color) {
        self.item(rect, Draw::Label(s.into(), role, c), None)
    }
    pub fn button(&mut self, rect: Rect, s: impl Into<String>, action: Action) {
        self.item(rect, Draw::Button(s.into(), self.ui.palette.text), Some(action))
    }
    pub fn icon(&mut self, rect: Rect, icon: icons::Glyph, action: Action) {
        self.item(rect, Draw::Glyph(icon, self.ui.palette.secondary), Some(action))
    }
    pub fn text(&mut self, rich: LayoutText<'_>, role: TextRole, c: Color, x: f32, w: f32, leaf: Leaf) {
        let laid = self.cache.layout(self.ui, rich, Format { role, width: w, color: c, wrap: true }, None, self.stats);
        let h = laid.layout.height();
        self.item(Rect::new(x, self.y, w, h), Draw::Text(leaf, laid), None);
        self.y += h;
    }
    pub fn plain(&mut self, text: &str, role: TextRole, c: Color, x: f32, w: f32, base: usize) {
        if text.len() > 16384 {
            self.window_text(text, role, c, x, w, base);
        } else {
            self.text(LayoutText::Plain(text, base), role, c, x, w, Leaf::Text)
        }
    }

    pub fn build(&mut self) {
        let p = self.ui.palette;
        match &self.block.body {
            Body::Plan { steps, proposal: Some(text), .. } if steps.is_empty() => {
                let plan = self.cache.markdown(text);
                self.markdown(&plan, text);
            }
            Body::Assistant { text, .. } => {
                if text.len() > 65536 {
                    if let Some(f) = code::large_fence(text, self.meta.lines) {
                        if f.prefix > 0 {
                            self.markdown(&Markdown::parse(&text[..f.prefix]), text);
                            self.y += self.px(12.);
                        }
                        self.fence(&text[f.content.clone()], f.content.start, &f.language, Some(f.lines));
                        if f.suffix < text.len() {
                            self.y += self.px(12.);
                            self.markdown(&Markdown::fragment(&text[f.suffix..], f.suffix), text);
                        }
                    } else {
                        self.window_text(text, TextRole::Prose, p.text, 0., self.w, 0);
                    }
                } else {
                    let md = self.cache.markdown(text);
                    self.markdown(&md, text);
                }
            }
            Body::Work(group) => self.work(group),
            body => self.card(body),
        }
        self.message_actions();
        self.scene.height = self.y + self.px(gap(&self.block.body, self.before_work));
    }

    fn markdown(&mut self, md: &Markdown, text: &'d str) {
        let p = self.ui.palette;
        let mut i = 0;
        while i < md.parts.len() {
            let part = &md.parts[i];
            if i > 0 {
                let prev = &md.parts[i - 1];
                self.y += self.px(if matches!(prev.kind, Kind::Heading(_)) {
                    6.
                } else if part.depth > 0 && prev.depth > 0 {
                    4.
                } else if matches!(part.kind, Kind::Heading(_)) {
                    18.
                } else {
                    14.
                })
            }
            let x = self.px(14. * part.quote as f32 + 21. * part.depth.saturating_sub(1) as f32).min(self.w * 0.45);
            let start = self.y;
            match &part.kind {
                Kind::Cell { table, .. } => {
                    let end = i + md.parts[i..].iter().take_while(|part| matches!(part.kind,Kind::Cell{table:t,..} if t==*table)).count();
                    self.table(&md.parts[i..end], *table);
                    i = end;
                    continue;
                }
                Kind::Formula => self.display_math(part, x),
                Kind::Rule => {
                    self.y += self.px(3.);
                    self.item(self.rect(1.), Draw::Fill(p.border, 0.), None);
                    self.y += self.px(4.)
                }
                Kind::Image(url) => {
                    let image = pictures::markdown_source(url);
                    self.picture(image, &part.rich.text, x, self.w - x, i);
                }
                Kind::Code { language, content } if part.rich.text.is_empty() => {
                    let _span = syntra_gfx::diagnostics::span("code.fence");
                    self.fence(&text[content.clone()], content.start, language, None)
                }
                _ => {
                    let role = match part.kind {
                        Kind::Heading(n) => TextRole::Heading(n),
                        Kind::Code { .. } => TextRole::Code,
                        _ => TextRole::Prose,
                    };
                    let color = if part.quote > 0 { p.secondary } else { p.text };
                    if let Some((marker, body)) = part.marker_display() {
                        if let Some(done) = part.task {
                            let size = (self.ui.style(role).px() * 0.9).round().min(self.ui.line_height(role));
                            let indent = size + self.px(8.);
                            let width = (self.w - x - indent).max(1.);
                            let laid = self.cache.layout(self.ui, LayoutText::Styled(&body), Format { role, width, color, wrap: true }, None, self.stats);
                            let line = laid.layout.caret(0, false).h;
                            let height = laid.layout.height().max(line);
                            self.item(Rect::new(x, self.y + ((line - size) * 0.5).round(), size, size), Draw::Task(done), None);
                            self.item(Rect::new(x + indent, self.y, width, height), Draw::Text(Leaf::Text, laid), None);
                            self.y += height;
                        } else {
                            let indent = self.px(21.).max(self.ui.measure(&marker.text, role) + self.px(7.));
                            self.text(LayoutText::Styled(&marker), role, p.secondary, x, indent, Leaf::Text);
                            let marker_end = self.y;
                            self.y = start;
                            self.text(LayoutText::Styled(&body), role, color, x + indent, (self.w - x - indent).max(1.), Leaf::Text);
                            self.y = self.y.max(marker_end);
                        }
                    } else {
                        self.text(LayoutText::Styled(&part.rich), role, color, x, self.w - x, Leaf::Text);
                    }
                }
            }
            if part.quote > 0 {
                self.item(Rect::new(x - self.px(10.), start, self.px(2.), self.y - start), Draw::Fill(p.track, 1.), None)
            }
            i += 1;
        }
    }

    fn display_math(&mut self, part: &Part, x: f32) {
        let role = TextRole::Prose;
        let color = self.ui.palette.text;
        let button = self.px(28.);
        let width = (self.w - x - 2. * button).max(1.);
        let laid = self.cache.layout(self.ui, LayoutText::Styled(&part.rich), Format { role, width, color, wrap: true }, None, self.stats);
        let Some(formula) = laid.formulas.first() else {
            self.text(LayoutText::Styled(&part.rich), role, color, x, self.w - x, Leaf::Text);
            return;
        };
        let start = part.rich.origin().unwrap_or_default();
        let region = (self.block.id, Leaf::Text, start);
        let total = formula.width();
        let max = (total - width).max(0.);
        let scroll = self.interact.pan.get(&region).map_or(0., |p| p.0.min(max));
        let height = laid.layout.height().max(button);
        let view = Rect::new(x + button, self.y, width, height);
        let rect = Rect::new(view.x + (width - total).max(0.) * 0.5 - scroll, view.y, total, height);
        self.scene.items.push(Item { rect, draw: Draw::Text(Leaf::Text, laid), clip: Some(view), action: None });
        let at = |b| pos(self.block.id, Leaf::Text, b as u64);
        self.icon(Rect::new(self.w - button, self.y + (height - button) * 0.5, button, button), icons::Glyph::Copy, Action::Copy(at(start), at(part.rich.source(part.rich.text.len(), true))));
        self.y += height;
        if max > 0. {
            self.y += self.px(7.);
            self.bar(Rect::new(view.x, view.y, width, self.y - view.y), Some(region), true, scroll as f64, max as f64);
        }
    }

    fn table(&mut self, cells: &[Part], table: usize) {
        let mut widths = Vec::<f32>::new();
        let mut numeric = Vec::new();
        let role = TextRole::Control;
        let pad = self.px(11.);
        let h = self.ui.line_height(role) + pad;
        for cell in cells {
            if let Kind::Cell { column, row, .. } = cell.kind {
                if widths.len() <= column {
                    widths.resize(column + 1, self.px(60.));
                    numeric.resize(column + 1, true)
                }
                let text = cell.rich.text.trim();
                if row > 0 && !text.is_empty() {
                    let value = text.trim_end_matches(char::is_alphabetic).trim_end();
                    numeric[column] &= value.chars().any(|c| c.is_ascii_digit()) && value.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || "+-−,%.eE".contains(c));
                }
                let width = cell
                    .rich
                    .runs
                    .iter()
                    .map(|run| {
                        let font = cache::run_font(self.ui, role, &run.style);
                        self.ui.gfx.measure(&cell.rich.text[run.shown.clone()], font)
                    })
                    .sum::<f32>();
                widths[column] = widths[column].max(width.ceil() + 2. * pad + 1.);
            }
        }
        let total: f32 = widths.iter().sum();
        let extra = (self.w - total).max(0.) / widths.len().max(1) as f32;
        let region = (self.block.id, Leaf::Text, table);
        let max = (total - self.w).max(0.);
        let scroll = self.interact.pan.get(&region).map_or(0., |p| p.0.min(max));
        let y = self.y;
        let mut x = -scroll;
        for cell in cells {
            let Kind::Cell { row, column, .. } = cell.kind else { continue };
            if column == 0 {
                x = -scroll
            }
            let w = widths[column] + extra;
            let rect = Rect::new(x, y + row as f32 * h, w, h);
            self.y = rect.bottom();
            x += w;
            if rect.right() < 0. || rect.x > self.w || rect.bottom() < self.window.start || rect.y > self.window.end {
                continue;
            }
            let first = self.scene.items.len();
            if row == 0 {
                self.item(rect, Draw::Fill(self.ui.palette.input, 0.), None)
            }
            self.item(Rect::new(rect.x, rect.bottom() - 1., rect.w, 1.), Draw::Fill(self.ui.palette.border, 0.), None);
            if column != 0 {
                self.item(Rect::new(rect.x, rect.y, 1., rect.h), Draw::Fill(self.ui.palette.border, 0.), None);
            }
            let layout = self.cache.layout(self.ui, LayoutText::Styled(&cell.rich), Format { role, width: w, color: self.ui.palette.text, wrap: false }, None, self.stats);
            let mut cell_rect = rect.inset(pad, pad / 2.);
            if numeric[column] {
                let w = layout.layout.lines().first().map_or(0., |l| l.width);
                let shift = (cell_rect.w - w).max(0.);
                cell_rect.x += shift;
                cell_rect.w -= shift;
            }
            self.item(cell_rect, Draw::Text(Leaf::Text, layout), None);
            for item in &mut self.scene.items[first..] {
                item.clip = Some(Rect::new(0., rect.y, self.w, h))
            }
        }
        self.item(Rect::new(0., y, self.w, self.y - y), Draw::Border(self.ui.palette.border, self.px(5.)), None);
        if max > 0. {
            self.y += self.px(6.);
            self.bar(Rect::new(0., y, self.w, self.y - y), Some(region), true, scroll as f64, max as f64);
        }
    }

    fn window_text(&mut self, text: &str, role: TextRole, color: Color, x: f32, w: f32, base: usize) {
        let page = 2048;
        let count = text.len().div_ceil(page);
        let line = self.ui.line_height(role);
        let columns = (w / (self.ui.style(role).px() * 0.55)).max(1.);
        let estimate = (page as f32 / columns).ceil() * line;
        let origin = self.y;
        let anchor = match self.state.scroll {
            Scroll::Reading { at, .. } if at.block == self.block.id && at.leaf == Leaf::Text && at.byte > 0 => Some((at.byte as usize).saturating_sub(base) / page),
            Scroll::Follow if self.follow_end => Some(count - 1),
            _ => None,
        };
        let center = anchor.unwrap_or((((self.window.start + self.window.end) * 0.5 - origin) / estimate) as usize).min(count - 1);
        let radius = ((self.window.end - self.window.start) / estimate).ceil() as usize + 1;
        let start = center.saturating_sub(radius);
        let end = (center + radius + 1).min(count);
        if self.cache.pages.len() > 1024 {
            self.cache.pages.retain(|i, _| *i >= start && *i < end)
        }
        let edge = |i: usize| {
            let at = text.floor_char_boundary((i * page).min(text.len()));
            if at == text.len() {
                return at;
            }
            use unicode_segmentation::UnicodeSegmentation;
            let left = text.ceil_char_boundary(at.saturating_sub(96));
            text[left..at].rfind(char::is_whitespace).map_or_else(|| text[left..].grapheme_indices(true).find(|(i, _)| left + i >= at).map_or(text.len(), |(i, _)| left + i), |n| left + n + text[left + n..].chars().next().map_or(0, char::len_utf8))
        };
        let mut laid = Vec::new();
        for i in std::iter::once(center).chain((start..center).rev()).chain(center + 1..end) {
            if !self.context.budget.available() {
                self.stats.pending = true;
                break;
            }
            let a = edge(i);
            let b = edge(i + 1);
            let fragment;
            let rich = if matches!(self.block.body, Body::Assistant { .. }) {
                let before = std::time::Instant::now();
                fragment = self.cache.fragment(text, a..b);
                self.context.budget.charge(before);
                LayoutText::Styled(&fragment)
            } else {
                LayoutText::Plain(&text[a..b], base + a)
            };
            let l = self.cache.layout(self.ui, rich, Format { role, width: w, color, wrap: true }, Some(self.context.budget), self.stats);
            if l.layout.is_complete() {
                self.cache.pages.insert(i, l.layout.height());
            }
            laid.push((i, l));
        }
        let pages = &self.cache.pages;
        let top = |i: usize| origin + i as f32 * estimate + pages.range(..i).map(|(_, h)| *h - estimate).sum::<f32>();
        self.y = top(count);
        laid.sort_by_key(|(i, _)| *i);
        for (i, l) in laid {
            self.scene.items.push(Item { rect: Rect::new(x, top(i), w, l.layout.height()), draw: Draw::Text(Leaf::Text, l), clip: None, action: None });
        }
    }

    pub fn bar(&mut self, area: Rect, region: Option<Region>, horizontal: bool, pos: f64, max: f64) {
        if max <= 0. {
            return;
        }
        let thumb = thumb(area, horizontal, pos, max, self.ui.scale);
        self.scene.bars.push(Bar { area, region, thumb, max, horizontal, position: pos });
    }
}

pub(super) fn thumb(area: Rect, horizontal: bool, pos: f64, max: f64, scale: f32) -> Rect {
    let len = if horizontal { area.w } else { area.h };
    if len <= 0. || max <= 0. {
        return Rect::default();
    }
    let size = (len * len / (len + max as f32)).round().max(20. * scale).min(len);
    let offset = ((len - size) as f64 * pos / max).clamp(0., (len - size) as f64) as f32;
    if horizontal {
        Rect::new(area.x + offset, area.bottom() - 4. * scale, size, 4. * scale)
    } else {
        Rect::new(area.right() - 7. * scale, area.y + offset, 5. * scale, size)
    }
}
