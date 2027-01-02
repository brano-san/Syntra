pub mod copy;
pub mod pictures;
mod heights;
mod scroll;
mod navigator;
mod cache;
mod pages;
mod math;
mod mermaid;
mod scene;
mod table;
mod expanded;
pub(crate) use expanded::{Content, ContentType};
mod code;
mod frame;
pub(crate) use frame::Search;
mod progress;
pub(crate) use progress::SidebarOperation;
mod input;
pub(crate) mod selection;
mod work;
mod activity;
mod cards;
pub(crate) use cards::visible_controls;
mod prompts;
mod messages;
pub(crate) mod metrics;
pub(crate) use messages::stamp;
pub(crate) use work::{relative, input as operation_input};
pub(crate) mod icons;

use crate::effect::{Effect, GalleryImage, ImageLocation};
use crate::markdown::{Markdown, Rich, Kind};
use crate::model::{Expanded, Leaf, OperationField, Scroll, TextPosition, ViewState};
use crate::ui::{Ui, TextRole};
use crate::strings::Label;
use syntra_core::document::{Applied, Document};
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, SessionId};

use syntra_core::phrase::pick;
use syntra_core::session::SessionStatus;
use syntra_core::target::TargetPath;
use syntra_core::transcript::{Block, BlockId, BlockKind, Body};
use syntra_gfx::a11y::{Node, Role, SetPosition};
use syntra_gfx::input::{CursorIcon, Event};
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::text::TextBackend;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use copy::{first, last, operation, pos, selected};
use cache::LayoutText;
use scene::{Scene, Action, Item, Draw, Hit, TextHit, Builder};

thread_local! {
    static FRAME_OBSERVER: Cell<Option<fn(SessionId)>> = const {Cell::new(None)};
}

pub fn observe_frames(observer: Option<fn(SessionId)>) {
    FRAME_OBSERVER.set(observer);
}

pub struct LayoutBudget {
    used: Cell<Duration>,
    frame: Cell<Option<Instant>>,
}

impl Default for LayoutBudget {
    fn default() -> Self {
        Self { used: Cell::new(Duration::ZERO), frame: Cell::new(None) }
    }
}

impl LayoutBudget {
    fn begin(&self, now: Instant) {
        if self.frame.replace(Some(now)) != Some(now) {
            self.used.set(Duration::ZERO)
        }
    }
    fn available(&self) -> bool {
        self.used.get() < Duration::from_micros(1580)
    }
    fn charge(&self, start: Instant) {
        self.used.set(self.used.get() + start.elapsed())
    }
    pub fn elapsed(&self) -> Duration {
        self.used.get()
    }
}

pub struct DocContext<'a> {
    pub root: &'a TargetPath,
    pub status: &'a SessionStatus,
    pub find: &'a str,
    pub budget: &'a LayoutBudget,
    pub leaves: &'a [LeafPage],
    pub images: &'a [ImageInfo],
    pub wheel: syntra_gfx::input::WheelStep,
}

impl DocContext<'_> {
    fn page(&self, block: BlockId, leaf: Leaf, revision: u32, from: u64) -> Option<&LeafPage> {
        self.leaves.iter().rev().find(|p| p.block == block && p.leaf == leaf && p.revision == revision && p.from.wrapping_sub(from) <= 3)
    }
}

pub struct LeafPage {
    pub block: BlockId,
    pub leaf: Leaf,
    pub revision: u32,
    pub from: u64,
    pub text: Arc<str>,
    pub total: u64,
}

pub struct ImageInfo {
    pub key: u64,
    pub width: u32,
    pub height: u32,
    pub error: Option<String>,
}

#[derive(Default, Debug)]
pub struct FrameStats {
    pub visible: Range<u32>,
    pub keep: Range<u32>,
    pub measured: usize,
    pub code_lines: usize,
    pub layout_bytes: usize,
    pub layout_hits: usize,
    pub layout_misses: usize,
    pub missing_text: usize,
    pub visible_text: usize,
    pub pending: bool,
    pub cursor: CursorIcon,
}

#[derive(Default, Debug, PartialEq)]
pub struct Response {
    pub handled: bool,
    pub redraw: bool,
    pub capture: bool,
    pub cursor: CursorIcon,
    pub clipboard: Option<String>,
    pub(crate) quote: Option<Result<String, Label>>,
    pub pending: Option<u64>,
    pub retry: Option<BlockId>,
    pub(crate) edit_prompt: Option<BlockId>,
    pub(crate) refused: Option<BlockId>,
    pub(crate) approval_mode: bool,
    pub(crate) grant: Option<ApprovalId>,
    pub(crate) metrics: Option<(BlockId, Arc<syntra_core::transcript::TurnSummary>)>,
    pub(crate) content: Option<Content>,
    pub gallery: Option<GalleryImage>,
    pub locate_image: Option<syntra_core::ids::NativeId>,
    pub worker: Option<syntra_core::ids::NativeId>,
    pub(crate) quota: bool,
}

#[derive(Debug, PartialEq)]
pub enum CopyResult {
    Empty,
    Ready(String),
    Pending(u64),
}

const LOCAL_COPY_BYTES: usize = 64 << 10;
const LOCAL_COPY_BLOCKS: u32 = 128;

#[derive(Clone, Debug)]
pub(crate) struct Quote(Arc<QuoteSelection>);

#[derive(Debug)]
struct QuoteSelection {
    range: (TextPosition, TextPosition),
    activity: copy::ActivityView,
    russian: bool,
    draft_revision: u64,
    blocks: Result<Vec<std::sync::Weak<Block>>, Label>,
}

impl PartialEq for Quote {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Quote {
    pub(crate) fn draft_revision(&self) -> u64 {
        self.0.draft_revision
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TextCommand {
    Copy,
    Quote(Quote),
    CopyMessage(BlockId),
    SelectAll,
}

fn next() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

type Region = (BlockId, Leaf, usize);

enum PageSource {
    Output(u32),
    Input(Arc<str>),
    Diff(Arc<str>),
    Error(String),
}

struct OpenPage {
    from: u64,
    revision: u32,
    source: PageSource,
    failed: bool,
}

fn output_generation(block: &Block, leaf: Leaf) -> Option<u32> {
    let (Body::Work(group), Leaf::Operation { index, field: OperationField::Output, .. }) = (&block.body, leaf) else { return None };
    Some(group.operations.get(index as usize)?.output.generation)
}

impl OpenPage {
    fn new(block: &Block, leaf: Leaf, from: u64) -> Option<Self> {
        let (Body::Work(group), Leaf::Operation { index, field, part }) = (&block.body, leaf) else { return None };
        let record = group.operations.get(index as usize)?;
        let source = match field {
            OperationField::Output => PageSource::Output(record.output.generation),
            OperationField::Input => PageSource::Input(record.operation.input.clone()?),
            OperationField::Diff => PageSource::Diff(record.result.changes.get(part as usize)?.diff.clone()?),
            OperationField::Error => PageSource::Error(record.result.error.clone()?),
            OperationField::Title => return None,
        };
        Some(Self { from, revision: block.revision, source, failed: false })
    }

    fn matches(&self, block: &Block, leaf: Leaf) -> bool {
        let (Body::Work(group), Leaf::Operation { index, part, .. }) = (&block.body, leaf) else { return false };
        let Some(record) = group.operations.get(index as usize) else { return false };
        match &self.source {
            PageSource::Output(generation) => record.output.generation == *generation,
            PageSource::Input(input) => record.operation.input.as_ref() == Some(input),
            PageSource::Diff(diff) => record.result.changes.get(part as usize).and_then(|change| change.diff.as_ref()) == Some(diff),
            PageSource::Error(error) => record.result.error.as_ref() == Some(error),
        }
    }

    fn resolve<'a>(&self, context: &'a DocContext, block: &Block, leaf: Leaf) -> Option<&'a LeafPage> {
        if !self.matches(block, leaf) {
            return None;
        }
        context.page(block.id, leaf, block.revision, self.from).or_else(|| context.page(block.id, leaf, self.revision, self.from))
    }
}

#[derive(Clone, Copy)]
struct OutputPosition {
    generation: u32,
    base: usize,
    byte: usize,
    inset: f32,
}

#[derive(Default)]
struct Interactions {
    dismissed_questions: Vec<BlockId>,
    codex: bool,
    provider: Option<ProviderKind>,
    can_grant: bool,
    pane_height: f32,
    disclosure: Option<(Expanded, Instant)>,
    arrows: HashMap<u64, (Instant, crate::app::Tween)>,
    prompt_motion: Option<prompts::Motion>,
    prompt_search: Option<prompts::Search>,
    hits: Vec<Hit>,
    approval_reveal: Vec<(u64, Region, f32)>,
    missing: Vec<(Rect, BlockId)>,
    texts: Vec<TextHit>,
    nodes: Vec<Node>,
    written_nodes: usize,
    bars: Vec<scene::Bar>,
    drag: Option<input::Drag>,
    pressed: Option<(Action, f32, f32)>,
    hover: Option<u64>,
    hint: Option<(u64, Instant)>,
    keyboard: Option<Action>,
    assisted: Option<u64>,
    pan: HashMap<Region, (f32, f32)>,
    outputs: HashMap<(BlockId, Leaf), OutputPosition>,
    diffs: HashSet<Region>,
    folded_files: HashSet<(BlockId, Leaf)>,
    code_options: HashSet<(Region, code::OptionKind)>,
    more: HashSet<(BlockId, u32)>,
    pages: HashMap<(BlockId, Leaf), OpenPage>,
    questions: cards::Questions,
    returning: u8,
    images: HashSet<u64>,
    image_details: Option<(BlockId, usize)>,
    expanded_content: Option<expanded::Layout>,
    turn_details: Option<BlockId>,
    metrics: Option<metrics::Preview>,
    loading: HashSet<(BlockId, Leaf, u64, u32)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum ReplyMode {
    Send,
    Queue,
}

mod delivery;
pub(crate) use delivery::Flight;

pub struct TranscriptView {
    pub(crate) flights: Vec<Flight>,
    pub(crate) airborne: Vec<syntra_gfx::render::Instance>,
    session: SessionId,
    id: u64,
    provider: Option<ProviderKind>,
    file: bool,
    state: ViewState,
    heights: heights::Heights,
    metrics: [f32; 7],
    detail: syntra_core::records::ActivityDetail,
    count: usize,
    unread: (Range<usize>, usize),
    root: Arc<str>,
    russian: bool,
    pub(crate) zone: crate::zone::Zone,
    tab_focus: Option<u64>,
    idle: Option<frame::Idle>,
    idle_instances: Vec<syntra_gfx::render::Instance>,
    progress: Option<progress::Progress>,
    pub(crate) hidden: bool,
    scroll: scroll::Controller,
    navigator: navigator::Navigator,
    requests: HashSet<u32>,
    failed_blocks: HashSet<u32>,
    queued: Option<Effect>,
    interact: Interactions,
}

impl TranscriptView {
    pub(crate) fn animate_submission(&mut self, message: syntra_core::ids::NativeId, revision: u64, source: Rect, queued: bool) {
        self.flights.clear();
        self.idle = None;
        self.flights.push(Flight::new(message, revision, source, queued));
    }

    pub(crate) fn approval_not_sent(&mut self, id: ApprovalId) {
        if let Some(block) = self.interact.questions.not_sent(id) {
            self.scroll.invalidate(block);
            self.idle = None;
        }
    }

    pub(crate) fn set_dismissed_questions(&mut self, dismissed: &[BlockId]) {
        if self.interact.dismissed_questions != dismissed {
            for id in self.interact.dismissed_questions.iter().chain(dismissed) {
                self.scroll.invalidate(*id);
            }
            self.interact.dismissed_questions.clear();
            self.interact.dismissed_questions.extend_from_slice(dismissed);
            self.idle = None;
        }
    }

    pub(crate) fn set_pane_height(&mut self, height: f32) -> bool {
        if self.interact.pane_height == height {
            return false;
        }
        self.interact.pane_height = height;
        true
    }

    pub fn set_provider(&mut self, provider: ProviderKind) -> bool {
        if self.provider.replace(provider) != Some(provider) {
            self.idle = None;
        }
        let codex = provider == ProviderKind::Codex;
        let can_grant = provider.supports_permission(syntra_core::command::PermissionMode::Full);
        if self.interact.codex == codex && self.interact.provider == Some(provider) && self.interact.can_grant == can_grant {
            return false;
        }
        self.release_layout();
        self.interact.codex = codex;
        self.interact.provider = Some(provider);
        self.interact.can_grant = can_grant;
        true
    }

    pub(crate) fn set_tab_focus(&mut self, focus: Option<u64>) -> bool {
        if self.tab_focus == focus {
            return false;
        }
        if let Some(action @ Action::CopyPreview(..)) = &self.interact.keyboard {
            if !self.interact.hits.iter().any(|h| Some(h.id) == focus && &h.action == action) {
                self.interact.keyboard = None;
            }
        }
        self.tab_focus = focus;
        self.idle = None;
        true
    }

    pub(crate) fn image_changed(&mut self, key: u64) {
        if self.interact.images.remove(&key) || self.interact.hits.iter().any(|hit| matches!(&hit.action, Action::RetryImage(pic) if pic.key == key)) {
            self.idle = None;
        }
    }

    pub fn new(session: SessionId, view: ViewState) -> Self {
        Self {
            session,
            id: next(),
            provider: None,
            file: false,
            state: view,
            heights: heights::Heights::default(),
            metrics: [0.; 7],
            detail: Default::default(),
            count: 0,
            unread: (0..0, 0),
            root: "".into(),
            russian: false,
            zone: Default::default(),
            tab_focus: None,
            idle: None,
            idle_instances: vec![],
            progress: None,
            flights: vec![],
            airborne: vec![],
            hidden: false,
            scroll: scroll::Controller::default(),
            navigator: navigator::Navigator::default(),
            requests: HashSet::new(),
            failed_blocks: HashSet::new(),
            queued: None,
            interact: Interactions::default(),
        }
    }

    pub(crate) fn of_file(session: SessionId, view: ViewState) -> Self {
        let mut it = Self::new(session, view);
        it.file = true;
        it
    }

    fn scope(&self) -> Scope {
        self.state.stream.clone().map_or(Scope::Foreground, Scope::Worker)
    }

    pub fn sync(&mut self, applied: Applied, document: &Document) {
        if self.scroll.returned_to_end && self.scroll.glide.rest() >= 0. && !matches!(applied, Applied::Nothing | Applied::Missing(_)) {
            self.jump_to_latest();
        }
        self.idle = None;
        self.count = document.len();
        if let Applied::Missing(id) | Applied::Appended(id) | Applied::Changed(id) | Applied::Output { block: id, .. } = applied {
            let current = document.block(id).map(Arc::as_ref);
            self.interact.pages.retain(|&(b, leaf), page| b != id || current.is_some_and(|block| page.matches(block, leaf)));
            let it = &mut self.interact;
            it.outputs.retain(|&(b, leaf), position| {
                if b != id || current.and_then(|block| output_generation(block, leaf)) == Some(position.generation) {
                    return true;
                }
                it.pan.remove(&(b, leaf, 0));
                false
            });
        }
        match applied {
            Applied::Missing(id) | Applied::Appended(id) | Applied::Changed(id) => {
                if self.unread.0.contains(&(id.0 as usize)) {
                    self.unread = (0..0, 0);
                }
                self.navigator.invalidate(id);
                if (id.0 as usize) < self.heights.len() {
                    self.scroll.invalidate(id);
                }
                if !matches!(applied, Applied::Missing(_)) {
                    self.requests.remove(&id.0);
                }
                self.failed_blocks.remove(&id.0);
                cache::discard(self.id, id);
                self.interact.loading.retain(|(b, ..)| *b != id);
                if let Some(b) = document.block(id) {
                    if let Body::User { answers: Some(reply), .. } = &b.body {
                        for pair in &reply.pairs {
                            cache::discard(self.id, pair.source);
                            self.scroll.invalidate(pair.source);
                        }
                    }
                    if matches!(b.body, Body::Approval { resolution: Some(_), .. }) {
                        self.interact.questions.clear(id)
                    }
                }
            }
            Applied::Grown { block, from } => {
                self.navigator.invalidate(block);
                self.scroll.invalidate(block);
                cache::grow(self.id, block, from);
            }
            Applied::Output { block, index } => cache::output_changed(self.id, block, index),
            Applied::Nothing => {}
        }
    }

    pub fn loaded(&mut self, requested: Range<u32>) {
        self.idle = None;
        self.requests.retain(|id| !requested.contains(id));
        self.failed_blocks.retain(|id| !requested.contains(id));
    }

    pub(crate) fn blocks_failed(&mut self, requested: Range<u32>) {
        self.idle = None;
        if self.failed_blocks.len() + self.requests.len() > 4096 {
            let visible: HashSet<_> = self.interact.missing.iter().map(|(_, id)| id.0).collect();
            self.failed_blocks.retain(|b| visible.contains(b));
        }
        self.requests.retain(|id| {
            if !requested.contains(id) {
                return true;
            }
            self.failed_blocks.insert(*id);
            false
        });
    }

    pub(crate) fn leaf_failed(&mut self, block: BlockId, leaf: Leaf, from: u64) {
        self.idle = None;
        let it = &mut self.interact;
        it.loading.retain(|&(b, l, offset, _)| (b, l, offset) != (block, leaf, from));
        if let Some(page) = it.pages.get_mut(&(block, leaf)).filter(|page| page.from == from) {
            page.failed = true;
        }
    }

    pub(crate) fn document_anchor(&mut self, scroll: Scroll) {
        self.idle = None;
        self.scroll = scroll::Controller::default();
        self.state.scroll = scroll;
        self.state.selection = None;
    }

    pub fn state(&self) -> ViewState {
        self.state.clone()
    }
    pub fn following(&self) -> bool {
        self.scroll.end_visible || matches!(self.state.scroll, Scroll::Follow)
    }
    pub fn unread_below(&self) -> usize {
        if self.following() {
            0
        } else {
            self.unread.1
        }
    }
    pub(crate) fn remaining(&self) -> f64 {
        self.scroll.max - self.scroll.top
    }

    fn count_replies(&mut self, doc: &Document) {
        let start = self.state.read_until.map_or(0, |b| b.0 as usize + 1).min(doc.len());
        let next = start..doc.len();
        let (old, n) = &mut self.unread;
        let replies = |range: Range<usize>| doc.metas()[range].iter().filter(|m| m.kind == BlockKind::Assistant && m.bytes > 0).count();
        if start < old.start || start >= old.end || old.end > next.end || start - old.start > next.len() {
            *n = replies(next.clone());
        } else {
            *n = n.saturating_sub(replies(old.start..start)) + replies(old.end..next.end);
        }
        *old = next;
    }
    #[cfg(test)]
    pub(crate) fn typed_answers(&self) -> impl Iterator<Item = ((BlockId, usize), &str)> {
        self.interact.questions.typed()
    }
    #[cfg(test)]
    pub(crate) fn typed_answer(&self) -> String {
        self.typed_answers().map(|(_, text)| text).collect()
    }
    pub(crate) fn answering(&self) -> Option<(BlockId, usize)> {
        self.interact.questions.editing()
    }
    pub fn takes_text(&self) -> bool {
        self.interact.questions.editing().is_some()
    }
    pub fn release_layout(&mut self) {
        self.idle = None;
        self.idle_instances = Vec::new();
        self.flights.clear();
        self.airborne.clear();
        cache::release(self.id);
        self.heights = heights::Heights::default();
        self.metrics = [0.; 7];
        self.requests = HashSet::new();
        self.failed_blocks = HashSet::new();
        self.scroll.clear_layout();
        self.navigator = navigator::Navigator::default();
        let questions = std::mem::take(&mut self.interact.questions);
        self.interact = Interactions { codex: self.interact.codex, provider: self.interact.provider, can_grant: self.interact.can_grant, questions, ..Interactions::default() };
    }

    pub fn heap_bytes(&self) -> usize {
        let animation = self.flights.iter().map(Flight::bytes).sum::<usize>() + (self.airborne.capacity() + self.idle_instances.capacity()) * size_of::<syntra_gfx::render::Instance>();
        animation + self.heights.bytes() + self.navigator.bytes() + self.scroll.bytes() + cache::bytes(self.id) + self.interact.bytes() + self.state.expanded.capacity() * size_of::<Expanded>() + (self.requests.capacity() + self.failed_blocks.capacity()) * 8
    }

    pub(crate) fn nodes(&self) -> &[Node] {
        &self.interact.nodes
    }

    pub fn accessibility(&self, parent: u64, out: &mut Vec<Node>) {
        out.extend(self.nodes().iter().cloned().map(|mut n| {
            n.parent.get_or_insert(parent);
            n
        }));
    }

    pub(crate) fn selection(&self) -> Option<(TextPosition, TextPosition)> {
        self.state.selection.filter(|(a, b)| (a.block, a.leaf, a.byte) != (b.block, b.leaf, b.byte))
    }

    pub fn copy(&mut self, document: &mut Document) -> CopyResult {
        self.queued = None;
        let Some((a, b)) = self.selection() else { return CopyResult::Empty };
        if self.interact.expanded_content.as_ref().is_some_and(|layout| layout.kind != ContentType::Table) {
            if let Some(Body::Plan { proposal: Some(text), .. }) = document.block(BlockId(0)).map(|block| &block.body) {
                let range = selected(BlockId(0), Leaf::Text, (a.min(b), a.max(b)));
                return CopyResult::Ready(copy::cut(text, 0, &range).to_owned());
            }
        }
        let activity = self.activity_view(a.min(b), a.max(b));
        self.copy_range(document, a.min(b), a.max(b), Some(activity))
    }

    fn activity_view(&self, from: TextPosition, to: TextPosition) -> copy::ActivityView {
        copy::ActivityView::capture(&self.state, &self.interact, self.detail, from.block..=to.block)
    }

    pub(crate) fn quote_request(&self, document: &Document, draft_revision: u64) -> Option<Quote> {
        let (a, b) = self.selection()?;
        let range = (a.min(b), a.max(b));
        let activity = self.activity_view(range.0, range.1);
        let blocks = self.copy_blocks(document, range.0, range.1, Some(&activity)).map(|blocks| blocks.iter().map(Arc::downgrade).collect());
        Some(Quote(Arc::new(QuoteSelection { range, activity, russian: self.russian, draft_revision, blocks })))
    }

    fn quote_text(&self, document: &Document, quote: Quote) -> Result<String, Label> {
        let (from, to) = quote.0.range;
        if self.scope() != Scope::Foreground || self.selection().is_none_or(|(a, b)| (a.min(b), a.max(b)) != (from, to)) {
            return Err(Label::QuoteChanged);
        }
        if self.russian != quote.0.russian || self.activity_view(from, to) != quote.0.activity {
            return Err(Label::QuoteChanged);
        }
        let captured = quote.0.blocks.as_ref().map_err(|e| *e)?;
        let blocks = self.copy_blocks(document, from, to, Some(&quote.0.activity))?;
        if captured.iter().zip(&blocks).any(|(before, now)| !std::ptr::eq(before.as_ptr(), Arc::as_ptr(now))) {
            return Err(Label::QuoteChanged);
        }
        let text = self.copy_loaded(&blocks, from, to, Some(&quote.0.activity));
        if text.trim().is_empty() {
            return Err(Label::QuoteEmpty);
        }
        if text.len() > LOCAL_COPY_BYTES {
            return Err(Label::QuoteLimit);
        }
        Ok(text)
    }

    fn copy_blocks(&self, document: &Document, from: TextPosition, to: TextPosition, activity: Option<&copy::ActivityView>) -> Result<Vec<Arc<Block>>, Label> {
        if to < from || to.block.0 - from.block.0 >= LOCAL_COPY_BLOCKS {
            return Err(Label::QuoteLimit);
        }
        let mut blocks = Vec::new();
        let mut bytes = 0;
        for i in from.block.0..=to.block.0 {
            let b = document.block(BlockId(i)).ok_or(Label::QuoteMissing)?;
            bytes += b.weight();
            if bytes > LOCAL_COPY_BYTES {
                return Err(Label::QuoteLimit);
            }
            if let Body::Work(g) = &b.body {
                if g.operations.iter().any(|r| r.output.dropped > 0)
                    && copy::work_ranges(g, b.id, (from, to), self.russian, &self.root, activity)
                        .iter()
                        .any(|span| matches!(span.leaf, Leaf::Operation { index, field: OperationField::Output, .. } if !span.range.is_empty() && span.range.start < g.operations[index as usize].output.dropped))
                {
                    return Err(Label::QuoteMissing);
                }
            }
            blocks.push(b.clone());
        }
        Ok(blocks)
    }

    fn copy_loaded(&self, blocks: &[Arc<Block>], from: TextPosition, to: TextPosition, activity: Option<&copy::ActivityView>) -> String {
        let mut out = String::new();
        copy::copy_text(blocks, from, to, &mut out, self.russian, &self.root, activity);
        out
    }

    fn copy_range(&mut self, document: &Document, from: TextPosition, to: TextPosition, activity: Option<copy::ActivityView>) -> CopyResult {
        if from == to {
            return CopyResult::Empty;
        }
        if let Ok(blocks) = self.copy_blocks(document, from, to, activity.as_ref()) {
            return CopyResult::Ready(self.copy_loaded(&blocks, from, to, activity.as_ref()));
        }
        let request = next();
        self.queued = Some(Effect::CopyRange { request, session: self.session, stream: self.scope(), from, to, russian: self.russian, root: self.root.clone(), activity: activity.map(Arc::new) });
        CopyResult::Pending(request)
    }
}

impl Drop for TranscriptView {
    fn drop(&mut self) {
        cache::release(self.id)
    }
}

#[cfg(test)]
mod tests;
