use super::*;
use cache::{Laid, Format};
use crate::markdown::Part;

#[derive(Clone, PartialEq)]
pub(super) enum Action {
    CopyTable(BlockId, u32, Range<usize>, bool),
    Enlarge(BlockId, u32, expanded::Source),
    Navigate(navigator::Command),
    Expand(Expanded),
    Agent(syntra_core::ids::NativeId),
    More(BlockId, u32),
    Diff(Region),
    FoldFile(BlockId, Leaf),
    CodeOption(Region, code::OptionKind),
    Page(BlockId, Leaf, u64),
    RetryLoad(BlockId),
    Link(String, Option<String>),
    Picture(Rc<Picture>),
    RetryImage(Rc<Picture>),
    ImageDetails((BlockId, usize)),
    LocateImage(syntra_core::ids::NativeId),
    Reply(BlockId, ApprovalId, usize),
    ConfirmRule(BlockId, ApprovalId, usize),
    BackToOptions(BlockId, ApprovalId),
    CopyPreview(Region, usize),
    ApprovalMode(ApprovalId),
    Grant(ApprovalId),
    Choice(BlockId, usize, Option<usize>),
    Edit(BlockId, usize),
    CopyPath(String),
    RawInput(BlockId, u32),
    Copy(TextPosition, TextPosition),
    CopyMessage(BlockId),
    Timestamp(BlockId),
    TurnDetails(BlockId),
    Metrics(BlockId),
    Quota,
    Retry(BlockId),
    EditPrompt(BlockId),
}

impl Action {
    pub fn key(&self, parent: u64, index: usize) -> u64 {
        let place = (parent, index, std::mem::discriminant(self));
        match self {
            Self::CopyTable(block, _, range, tsv) => cache::hash((place, block, range.start, tsv)),
            Self::Enlarge(block, _, source) => {
                let start = match source {
                    expanded::Source::Table(range) | expanded::Source::Formula(range) | expanded::Source::Code(range, _) => Some(range.start),
                    expanded::Source::Field(_, range) => range.as_ref().map(|r| r.start),
                };
                cache::hash((place, block, start))
            }
            Self::Navigate(command) => cache::hash((place, command)),
            Self::Expand(e) => cache::hash((place, e.block, e.operation, e.section)),
            Self::Agent(id) | Self::LocateImage(id) => cache::hash((place, id)),
            Self::More(block, index) | Self::RawInput(block, index) => cache::hash((place, block, index)),
            Self::Diff(region) => cache::hash((place, region)),
            Self::FoldFile(block, leaf) => cache::hash((place, block, leaf)),
            Self::CodeOption(region, option) => cache::hash((place, region, option)),
            Self::Page(block, leaf, from) => cache::hash((place, block, leaf, from)),
            Self::Link(url, cwd) => cache::hash((place, url, cwd)),
            Self::Picture(picture) | Self::RetryImage(picture) => cache::hash((place, picture.key)),
            Self::ImageDetails(image) => cache::hash((place, image)),
            Self::Reply(block, approval, option) | Self::ConfirmRule(block, approval, option) => cache::hash((parent, std::mem::discriminant(self), block, approval, option)),
            Self::BackToOptions(block, approval) => cache::hash((parent, std::mem::discriminant(self), block, approval)),
            Self::CopyPreview(region, at) => cache::hash((place, region, at)),
            Self::ApprovalMode(approval) | Self::Grant(approval) => cache::hash((place, approval)),
            Self::Choice(block, question, option) => cache::hash((place, block, question, option)),
            Self::Edit(block, question) => cache::hash((parent, std::mem::discriminant(self), block, question)),
            Self::CopyPath(path) => cache::hash((place, path)),
            Self::Copy(from, _) => cache::hash((place, from.block, from.leaf, from.byte)),
            Self::EditPrompt(block) | Self::RetryLoad(block) | Self::CopyMessage(block) | Self::Timestamp(block) | Self::TurnDetails(block) | Self::Metrics(block) | Self::Retry(block) => cache::hash((place, block)),
            Self::Quota => cache::hash(place),
        }
    }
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
    pub reach: Rect,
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
    Prompt(bool, f32),
    Fade(f32),
    TurnSummary(String, bool),
    ChangeSummary(String),
    Area,
    Text(Leaf, Rc<Laid>),
    Control(Rc<Laid>),
    Target(String, Option<String>, Option<bool>),
    Label(String, TextRole, Color),
    Signed(String, Color),
    Time(i64),
    Description(String),
    Fill(Color, f32),
    Border(Color, f32),
    Toggle(bool, Color),
    Disclosure(bool, f32, Color),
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
    pub work_selection: Option<Vec<copy::Span>>,
    pub bars: Vec<Bar>,
    pub outputs: Vec<(Leaf, OutputPosition, f32)>,
    pub height: f32,
    pub operation_anchor: Option<f32>,
    pub expand_prompt: bool,
    pub paged: Vec<super::pages::Coverage>,
    pub shift: f32,
}

pub(super) struct Builder<'a, 'd, 'g, B: TextBackend> {
    pub ui: &'a mut Ui<'g, B>,
    pub context: &'a DocContext<'d>,
    pub block: &'d Block,
    pub meta: syntra_core::document::BlockMeta,
    pub answered: Option<&'d syntra_core::records::QuestionPair>,
    pub state: &'a ViewState,
    pub session: SessionId,
    pub interact: &'a Interactions,
    pub zone: &'a crate::zone::Zone,
    pub cache: &'a mut cache::Cache,
    pub stats: &'a mut FrameStats,
    pub scene: Scene,
    pub w: f32,
    pub y: f32,
    pub window: Range<f32>,
    pub viewport_height: f32,
    pub before_work: bool,
    pub follow_end: bool,
    pub distance_to_end: Option<f32>,
    pub movement: f32,
}

pub(super) fn gap(body: &Body, before_work: bool) -> f32 {
    if before_work && matches!(body, Body::User { .. } | Body::Assistant { duration_ms: Some(_), .. } | Body::Assistant { summary: Some(_), .. }) {
        12.
    } else if before_work || matches!(body, Body::Work(_) | Body::Approval { resolution: Some(_), .. }) {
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
        } else if matches!(self.block.body, Body::Approval { .. }) {
            self.text(LayoutText::Approval(text, base), role, c, x, w, Leaf::Text)
        } else {
            self.text(LayoutText::Plain(text, base), role, c, x, w, Leaf::Text)
        }
    }

    pub fn build(&mut self) {
        let p = self.ui.palette;
        match &self.block.body {
            Body::Plan { steps, proposal: Some(text), .. } if steps.is_empty() => {
                if let Some(layout) = &self.interact.expanded_content {
                    self.expanded_body(text, layout);
                } else {
                    let plan = self.cache.markdown(text);
                    self.markdown(&plan, text);
                }
            }
            Body::Approval { resolution: Some(ApprovalResolution::Withdrawn), answers: None, .. } if self.answered.is_some() => {
                self.scene.height = self.px(1.);
                return;
            }
            Body::Assistant { text, complete, .. } => {
                if self.interact.dismissed_questions.contains(&self.block.id) {
                    self.label(self.rect(22.), self.say("Question dismissed", "Вопрос скрыт"), TextRole::Caption, p.secondary);
                    self.y += self.px(22.);
                }
                let text = self.answered.map_or(text.as_str(), |q| q.surrounding_text(text));
                if text.is_empty() && self.answered.is_some() {
                    self.scene.height = self.px(1.);
                    return;
                }
                if text.is_empty() && *complete && !self.interact.dismissed_questions.contains(&self.block.id) {
                    self.scene.height = 0.;
                    return;
                }
                let text = self.cache.assistant(text, self.interact.codex, !complete, self.ui.russian);
                if text.len() > 65536 && !self.cache.large_table(text) {
                    self.cache.fences.scan(text);
                    if let Some(f) = code::large_fence(text, self.meta.lines, &self.cache.fences) {
                        if f.prefix > 0 {
                            self.markdown(&self.cache.assistant_range(text, 0..f.prefix), text);
                            self.y += self.px(12.);
                        }
                        self.fence(&text[f.content.clone()], f.content.start, &f.language, Some(f.lines), None);
                        if f.suffix < text.len() {
                            self.y += self.px(12.);
                            self.markdown(&self.cache.assistant_range(text, f.suffix..text.len()), text);
                        }
                    } else {
                        self.window_text(text, TextRole::Prose, p.text, 0., self.w, 0);
                    }
                } else {
                    let md = self.cache.markdown(text);
                    self.markdown(&md, text);
                    if !md.parts.is_empty() && md.parts.iter().all(|p| matches!(p.kind, Kind::Activity(_))) && matches!(self.block.body, Body::Assistant { duration_ms: None, summary: None, .. }) {
                        self.scene.height = self.y + self.px(7.);
                        return;
                    }
                }
            }
            Body::Work(group) => self.work(group),
            body => self.card(body),
        }
        self.message_actions();
        self.scene.height = self.y + self.px(gap(&self.block.body, self.before_work));
    }

    pub(super) fn markdown(&mut self, md: &Markdown, text: &'d str) {
        let p = self.ui.palette;
        let mut i = 0;
        while i < md.parts.len() {
            let part = &md.parts[i];
            if i > 0 {
                let prev = &md.parts[i - 1];
                self.y += self.px(if matches!(prev.kind, Kind::Activity(_) | Kind::Heading(_)) || matches!(part.kind, Kind::Activity(_)) {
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
                    let n = self.cache.tables.get(table).map_or_else(|| md.parts[i..].iter().take_while(|part| matches!(part.kind,Kind::Cell{table:t,..} if t==*table)).count(), |geo| geo.cells());
                    let end = (i + n).min(md.parts.len());
                    self.table(&md.parts[i..end], *table);
                    i = end;
                    continue;
                }
                Kind::Activity(kind) => self.activity_row(*kind, &part.rich),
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
                Kind::Code { language, content } => {
                    let _span = syntra_gfx::diagnostics::span("code.fence");
                    let mapping = (!part.rich.text.is_empty()).then_some(&part.rich);
                    self.fence(mapping.map_or(&text[content.clone()], |r| r.text.as_str()), content.start, language, None, mapping)
                }
                _ => {
                    let role = match part.kind {
                        Kind::Heading(n) => TextRole::Heading(n),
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
        let button = if self.interact.expanded_content.is_none() { self.px(28.) } else { 0. };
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
        let scroll = self.interact.pan.get(&region).map_or(0., |p| p.0.min(max).round());
        let height = laid.layout.height().max(button);
        let view = Rect::new(x + button, self.y, width, height);
        let rect = Rect::new(view.x + (width - total).max(0.) * 0.5 - scroll, view.y, total, height);
        self.scene.items.push(Item { rect, draw: Draw::Text(Leaf::Text, laid), clip: Some(view), action: None });
        let at = |b| pos(self.block.id, Leaf::Text, b as u64);
        if self.interact.expanded_content.is_none() {
            self.expand_icon(Rect::new(x, self.y + (height - button) * 0.5, button, button), icons::Glyph::ExpandFormula, expanded::Source::Formula(start..part.rich.source(part.rich.text.len(), true)));
            self.icon(Rect::new(self.w - button, self.y + (height - button) * 0.5, button, button), icons::Glyph::Copy, Action::Copy(at(start), at(part.rich.source(part.rich.text.len(), true))));
        }
        self.y += height;
        if max > 0. {
            self.y += self.px(7.);
            self.bar(Rect::new(view.x, view.y, width, self.y - view.y), Some(region), true, scroll as f64, max as f64);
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
