pub mod copy;
mod heights;
mod cache;
mod scene;
mod code;
mod frame;
mod input;
mod work;
mod cards;
mod icons;

use crate::effect::{Effect, OpenAction};
use crate::markdown::{Markdown, Rich, Kind};
use crate::model::{Expanded, Leaf, OperationField, Scroll, TextPosition, ViewState};
use crate::ui::{Ui, TextRole};
use syntra_core::document::{Applied, Document};
use syntra_core::event::*;
use syntra_core::ids::{ApprovalId, SessionId};

use syntra_core::phrase::pick;
use syntra_core::session::SessionStatus;
use syntra_core::target::TargetPath;
use syntra_core::transcript::{Block, BlockId, Body};
use syntra_gfx::a11y::{Node, Role};
use syntra_gfx::input::{CursorIcon, Event};
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::text::TextBackend;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use copy::{first, last, operation, pos, selected};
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
    pub pending: Option<u64>,
    pub retry: Option<BlockId>,
}

#[derive(Debug, PartialEq)]
pub enum CopyResult {
    Empty,
    Ready(String),
    Pending(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TextCommand {
    Copy,
    CopyMessage(BlockId),
    SelectAll,
}

fn next() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

type Region = (BlockId, Leaf, usize);

#[derive(Default)]
struct Interactions {
    hits: Vec<Hit>,
    missing: Vec<(Rect, BlockId)>,
    texts: Vec<TextHit>,
    nodes: Vec<Node>,
    bars: Vec<scene::Bar>,
    drag: Option<input::Drag>,
    pressed: Option<(Action, f32, f32)>,
    hover: Option<u64>,
    hint: Option<(u64, Instant)>,
    keyboard: Option<Action>,
    zoom: Option<scene::Picture>,
    magnification: f32,
    image_center: (f32, f32),
    pan: HashMap<Region, (f32, f32)>,
    diffs: HashSet<Region>,
    folded_files: HashSet<(BlockId, Leaf)>,
    code_options: HashSet<(Region, code::OptionKind)>,
    more: HashSet<(BlockId, u32)>,
    pages: HashMap<(BlockId, Leaf), u64>,
    questions: cards::Questions,
    images: HashSet<u64>,
    loading: HashSet<(BlockId, Leaf, u64, u32)>,
}

pub struct TranscriptView {
    session: SessionId,
    id: u64,
    state: ViewState,
    heights: heights::Heights,
    metrics: [f32; 5],
    count: usize,
    root: Arc<str>,
    russian: bool,
    idle: Option<frame::Idle>,
    last_output: Option<Instant>,
    pinned: bool,
    end_visible: bool,
    top: f64,
    max: f64,
    motion: f64,
    last_tick: Option<Instant>,
    requests: HashSet<u32>,
    queued: Option<Effect>,
    interact: Interactions,
}

impl TranscriptView {
    pub fn new(session: SessionId, view: ViewState) -> Self {
        Self {
            session,
            id: next(),
            state: view,
            heights: heights::Heights::default(),
            metrics: [0.; 5],
            count: 0,
            root: "".into(),
            russian: false,
            idle: None,
            last_output: None,
            pinned: false,
            end_visible: false,
            top: 0.,
            max: 0.,
            motion: 0.,
            last_tick: None,
            requests: HashSet::new(),
            queued: None,
            interact: Interactions::default(),
        }
    }

    fn scope(&self) -> Scope {
        self.state.stream.clone().map_or(Scope::Foreground, Scope::Worker)
    }

    pub fn sync(&mut self, applied: Applied, document: &Document) {
        self.idle = None;
        self.last_output = matches!(applied, Applied::Output { .. }).then(Instant::now);
        if self.end_visible && !matches!(self.state.scroll, Scroll::Follow) && !matches!(applied, Applied::Nothing) {
            self.jump_to_latest()
        }
        self.count = document.len();
        match applied {
            Applied::Missing(id) | Applied::Appended(id) | Applied::Changed(id) => {
                self.heights.invalidate(id.0 as usize, document.metas());
                self.requests.remove(&id.0);
                cache::discard(self.id, id);
                self.interact.loading.retain(|(b, ..)| *b != id);
                self.interact.pages.retain(|(b, _), _| *b != id);
                if let Some(b) = document.block(id) {
                    if matches!(b.body, Body::Approval { resolution: Some(_), .. }) {
                        self.interact.questions.clear(id)
                    }
                }
            }
            Applied::Grown { block, from } => {
                self.heights.invalidate(block.0 as usize, document.metas());
                cache::grow(self.id, block, from);
            }
            Applied::Output { block, .. } => cache::discard(self.id, block),
            Applied::Nothing => {}
        }
    }

    pub fn loaded(&mut self, requested: Range<u32>) {
        self.idle = None;
        self.requests.retain(|id| !requested.contains(id));
    }

    pub fn state(&self) -> ViewState {
        self.state.clone()
    }
    pub fn following(&self) -> bool {
        self.end_visible || matches!(self.state.scroll, Scroll::Follow)
    }
    pub fn unread_below(&self) -> usize {
        if self.following() {
            0
        } else {
            self.count.saturating_sub(self.state.read_until.map_or(0, |b| b.0 as usize + 1))
        }
    }
    pub fn takes_text(&self) -> bool {
        self.interact.questions.editing().is_some()
    }
    pub fn jump_to_latest(&mut self) {
        self.motion = 0.;
        self.idle = None;
        self.pinned = false;
        self.end_visible = false;
        self.state.scroll = Scroll::Follow;
        self.top = self.max;
        self.state.read_until = self.count.checked_sub(1).map(|i| BlockId(i as u32));
    }
    pub fn reveal(&mut self, block: BlockId) {
        self.motion = 0.;
        self.idle = None;
        self.pinned = false;
        self.end_visible = false;
        self.state.scroll = Scroll::Reading { at: first(block), offset: 0. };
    }

    pub fn release_layout(&mut self) {
        self.idle = None;
        cache::release(self.id);
        self.heights = heights::Heights::default();
        self.metrics = [0.; 5];
        self.requests = HashSet::new();
        self.motion = 0.;
        let questions = std::mem::take(&mut self.interact.questions);
        self.interact = Interactions { questions, ..Interactions::default() };
    }

    pub fn heap_bytes(&self) -> usize {
        self.idle.as_ref().map_or(0, frame::Idle::bytes) + self.heights.bytes() + cache::bytes(self.id) + self.interact.bytes() + self.state.expanded.capacity() * size_of::<Expanded>() + self.requests.capacity() * 8
    }

    pub fn accessibility(&self, parent: u64, out: &mut Vec<Node>) {
        out.extend(self.interact.nodes.iter().cloned().map(|mut n| {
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
        self.copy_range(document, a.min(b), a.max(b))
    }

    fn copy_range(&mut self, document: &Document, from: TextPosition, to: TextPosition) -> CopyResult {
        if from == to {
            return CopyResult::Empty;
        }
        let mut blocks = Vec::new();
        let mut bytes = 0;
        for i in from.block.0..=to.block.0 {
            let Some(b) = document.block(BlockId(i)) else { break };
            bytes += b.weight();
            if bytes > 64 << 10 || blocks.len() >= 128 {
                break;
            }
            if let Body::Work(g) = &b.body {
                if g.operations.iter().enumerate().any(|(i, r)| {
                    let span = selected(b.id, operation(i as u32, OperationField::Output, 0), (from, to));
                    !span.is_empty() && span.start < r.output.dropped
                }) {
                    break;
                }
            }
            blocks.push(b.clone());
        }
        if blocks.last().is_some_and(|b| b.id == to.block) {
            let mut out = String::new();
            copy::copy_text(&blocks, from, to, &mut out, self.russian, &self.root);
            return CopyResult::Ready(out);
        }
        let request = next();
        self.queued = Some(Effect::CopyRange { request, session: self.session, stream: self.scope(), from, to, russian: self.russian, root: self.root.clone() });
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
