use crate::command::Attachment;
use crate::document::BlockMeta;
use crate::event::*;
use crate::ids::{ApprovalId, NativeId};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlockId(pub u32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: BlockId,
    pub at_ms: i64,
    pub revision: u32,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Body {
    User {
        key: NativeId,
        text: Arc<str>,
        attachments: Vec<Attachment>,
        steering: bool,
        delivery: Delivery,
    },
    Assistant {
        key: NativeId,
        text: String,
        complete: bool,
    },
    Work(WorkGroup),
    Plan {
        key: NativeId,
        steps: Vec<PlanStep>,
        proposal: Option<Arc<str>>,
    },
    Approval {
        request: ApprovalRequest,
        worker: Option<NativeId>,
        resolution: Option<ApprovalResolution>,
    },
    Image {
        key: NativeId,
        image: ImageSource,
        alt: String,
    },
    Notice {
        severity: Severity,
        text: String,
        detail: Option<String>,
    },
    Boundary {
        compacted: bool,
        #[serde(default)]
        automatic: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Queued,
    Sent,
    Accepted,
    Unconfirmed,
    Rejected,
}

impl Delivery {
    fn follows(self, before: Self) -> bool {
        match before {
            Self::Queued => self != Self::Queued,
            Self::Sent => !matches!(self, Self::Queued | Self::Sent),
            Self::Unconfirmed => self == Self::Accepted,
            Self::Accepted | Self::Rejected => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkGroup {
    pub operations: Vec<Arc<OperationRecord>>,
    pub reasoning: Vec<Arc<str>>,
    #[serde(default)]
    pub agents: Vec<AgentActivity>,
    #[serde(default)]
    pub images: Vec<ViewedImage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentActivity {
    pub id: NativeId,
    pub run: u32,
    pub operation: Option<NativeId>,
    pub at_ms: i64,
    pub name: String,
    pub status: WorkerStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewedImage {
    pub key: NativeId,
    pub at_ms: i64,
    pub operation: Option<NativeId>,
    pub image: ImageSource,
    pub alt: String,
}

impl ViewedImage {
    fn weight(&self) -> usize {
        size_of::<Self>()
            + self.alt.len()
            + match &self.image {
                ImageSource::Encoded { bytes, .. } => bytes.len(),
                ImageSource::Path(path) | ImageSource::Remote(path) => path.len(),
            }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationRecord {
    pub key: NativeId,
    pub operation: Operation,
    pub started_ms: i64,
    pub result: OperationResult,
    pub output: OutputTail,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OutputTail {
    pub text: String,
    pub dropped: u64,
    pub generation: u32,
}

pub const OUTPUT_TAIL_LIMIT: usize = 64 << 10;
pub const FINISHED_TAIL_LIMIT: usize = 4 << 10;

impl OutputTail {
    pub fn push(&mut self, chunk: &str) {
        let page = OUTPUT_TAIL_LIMIT as u64;
        let end = self.end() + chunk.len() as u64;
        let start = (end / page).saturating_sub(1) * page;
        let fresh = if start <= self.dropped {
            chunk
        } else if start >= self.end() {
            let skip = (start - self.end()) as usize;
            self.text.clear();
            suffix_from(chunk, skip)
        } else {
            let cut = self.text.ceil_char_boundary((start - self.dropped) as usize);
            self.text.drain(..cut);
            chunk
        };
        if self.text.len() + fresh.len() > self.text.capacity() && self.text.capacity() > OUTPUT_TAIL_LIMIT {
            self.text.reserve_exact(2 * OUTPUT_TAIL_LIMIT - self.text.len());
        }
        self.text.push_str(fresh);
        self.dropped = end - self.text.len() as u64;
    }

    pub fn end(&self) -> u64 {
        self.dropped + self.text.len() as u64
    }

    fn shorten(&mut self, limit: usize) {
        if self.text.len() > limit {
            let kept = suffix_from(&self.text, self.text.len() - limit).to_owned();
            self.dropped = self.end() - kept.len() as u64;
            self.text = kept;
        } else {
            self.text.shrink_to_fit();
        }
    }

    fn continues_to(&self, full: &str) -> bool {
        self.end() == full.len() as u64 && full.ends_with(&self.text)
    }

    pub(crate) fn receive(&mut self, generation: u32, at: u64, chunk: &str) {
        let end = at + chunk.len() as u64;
        if generation < self.generation || (generation == self.generation && end <= self.end()) {
            return;
        }
        if generation > self.generation {
            *self = Self { generation, ..Self::default() };
        }
        match self.end().checked_sub(at) {
            Some(known) => self.push(suffix_from(chunk, known as usize)),
            None => {
                self.text.clear();
                self.dropped = at;
                self.push(chunk);
            }
        }
    }
}

fn suffix_from(text: &str, mut start: usize) -> &str {
    start = start.min(text.len());
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkSummary {
    pub parts: SmallVec<[SummaryPart; 4]>,
    pub added: u32,
    pub removed: u32,
    pub failed: u32,
    pub active: Option<usize>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SummaryPart {
    pub kind: OperationKind,
    pub count: u32,
    pub running: bool,
}

impl WorkGroup {
    pub fn summary(&self) -> WorkSummary {
        self.summary_for(|_| true)
    }

    pub fn summary_for(&self, mut count: impl FnMut(&OperationRecord) -> bool) -> WorkSummary {
        let mut summary = WorkSummary::default();
        let mut edited = hashbrown::HashSet::new();
        for (index, record) in self.operations.iter().enumerate() {
            let running = record.result.status == OperationStatus::Running && !record.operation.background;
            if running {
                summary.active = Some(index);
            }
            if record.result.status == OperationStatus::Failed {
                summary.failed += 1;
            }
            summary.elapsed_ms = summary.elapsed_ms.saturating_add(record.result.duration_ms.unwrap_or(0));
            if !count(record) {
                continue;
            }
            let kind = record.operation.kind;
            let mut weight = 1;
            for change in &record.result.changes {
                summary.added = summary.added.saturating_add(change.added);
                summary.removed = summary.removed.saturating_add(change.removed);
            }
            if matches!(kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete) {
                let paths = record.operation.paths.iter().map(String::as_str);
                let changes = record.result.changes.iter().map(|c| c.path.as_str());
                if !record.result.changes.is_empty() {
                    weight = changes.filter(|path| edited.insert(*path)).count() as u32;
                } else if !record.operation.paths.is_empty() {
                    weight = paths.filter(|path| edited.insert(*path)).count() as u32;
                }
            }
            match summary.parts.iter().position(|part| part.kind == kind) {
                Some(at) => {
                    let mut part = summary.parts.remove(at);
                    part.count += weight;
                    part.running |= running;
                    summary.parts.push(part);
                }
                None => summary.parts.push(SummaryPart { kind, count: weight, running }),
            }
        }
        summary
    }

    pub fn is_settled(&self) -> bool {
        self.operations.iter().all(|record| record.result.status != OperationStatus::Running)
    }
}

impl OperationResult {
    pub fn running() -> Self {
        Self { status: OperationStatus::Running, exit_code: None, duration_ms: None, output: None, changes: Vec::new(), error: None }
    }

    fn weight(&self) -> usize {
        let diffs: usize = self.changes.iter().map(|change| change.path.len() + change.diff.as_ref().map_or(0, |diff| diff.len()) + size_of::<FileChange>()).sum();
        diffs + self.error.as_ref().map_or(0, String::len) + self.output.as_ref().map_or(0, |output| output.len())
    }
}

impl OperationRecord {
    fn weight(&self) -> usize {
        size_of::<Self>() + self.operation.title.len() + self.operation.input.as_ref().map_or(0, |input| input.len()) + self.output.text.capacity() + self.result.weight()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    User,
    Assistant,
    Work,
    Plan,
    Approval,
    Image,
    Notice,
    Boundary,
}

impl Block {
    pub fn kind(&self) -> BlockKind {
        match self.body {
            Body::User { .. } => BlockKind::User,
            Body::Assistant { .. } => BlockKind::Assistant,
            Body::Work(_) => BlockKind::Work,
            Body::Plan { .. } => BlockKind::Plan,
            Body::Approval { .. } => BlockKind::Approval,
            Body::Image { .. } => BlockKind::Image,
            Body::Notice { .. } => BlockKind::Notice,
            Body::Boundary { .. } => BlockKind::Boundary,
        }
    }

    pub fn is_settled(&self) -> bool {
        match &self.body {
            Body::Assistant { complete, .. } => *complete,
            Body::Work(group) => group.is_settled(),
            Body::Approval { resolution, .. } => resolution.is_some(),
            Body::User { delivery, .. } => !matches!(delivery, Delivery::Queued | Delivery::Sent),
            _ => true,
        }
    }

    fn is_correctable(&self) -> bool {
        matches!(&self.body, Body::Work(group) if group.operations.iter().any(|record| record.result.status == OperationStatus::Unknown))
    }

    pub fn weight(&self) -> usize {
        size_of::<Self>()
            + match &self.body {
                Body::User { text, attachments, .. } => text.len() + attachments.len() * size_of::<Attachment>(),
                Body::Assistant { text, .. } => text.capacity(),
                Body::Work(group) => {
                    group.operations.iter().map(|record| record.weight()).sum::<usize>()
                        + group.reasoning.iter().map(|text| text.len()).sum::<usize>()
                        + group.images.iter().map(ViewedImage::weight).sum::<usize>()
                        + group.agents.iter().map(|agent| size_of::<AgentActivity>() + agent.name.len()).sum::<usize>()
                }
                Body::Plan { steps, proposal, .. } => steps.iter().map(|step| step.text.len() + size_of::<PlanStep>()).sum::<usize>() + proposal.as_ref().map_or(0, |text| text.len()),
                Body::Approval { .. } => 1024,
                Body::Image { image: ImageSource::Encoded { bytes, .. }, .. } => bytes.len(),
                Body::Image { alt, .. } => alt.len(),
                Body::Notice { text, detail, .. } => text.len() + detail.as_ref().map_or(0, String::len),
                Body::Boundary { .. } => 0,
            }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    Put { block: Arc<Block>, meta: BlockMeta },
    AppendText { block: BlockId, revision: u32, at: u64, text: Arc<str>, lines: u32 },
    Output { block: BlockId, index: u32, operation: NativeId, generation: u32, at: u64, text: Arc<str> },
}

impl Patch {
    fn put(block: &Arc<Block>) -> Self {
        Self::Put { block: block.clone(), meta: BlockMeta::of(block) }
    }

    pub fn block(&self) -> BlockId {
        match self {
            Self::Put { block, .. } => block.id,
            Self::AppendText { block, .. } | Self::Output { block, .. } => *block,
        }
    }

    pub fn weight(&self) -> usize {
        match self {
            Self::Put { block, .. } => block.weight(),
            Self::AppendText { text, .. } | Self::Output { text, .. } => text.len(),
        }
    }
}

#[derive(Debug, Default)]
struct Dirty {
    whole: bool,
    text: Option<u64>,
    outputs: SmallVec<[Spooled; 1]>,
}

#[derive(Debug)]
struct Spooled {
    index: u32,
    operation: NativeId,
    generation: u32,
    at: u64,
    text: String,
}

impl Dirty {
    fn spool(&mut self, index: usize, operation: &NativeId, output: (u32, u64), chunk: &str) {
        let (generation, at) = output;
        let index = index as u32;
        match self.outputs.iter_mut().find(|spooled| spooled.index == index) {
            Some(spooled) if spooled.generation == generation => spooled.text.push_str(chunk),
            Some(spooled) => *spooled = Spooled { index, operation: operation.clone(), generation, at, text: chunk.to_owned() },
            None => self.outputs.push(Spooled { index, operation: operation.clone(), generation, at, text: chunk.to_owned() }),
        }
    }
}

#[derive(Debug, Default)]
pub struct Transcript {
    next: u32,
    live: BTreeMap<u32, Arc<Block>>,
    index: HashMap<u64, BlockId>,
    settled_keys: VecDeque<u64>,
    pending_text: HashMap<u64, String>,
    early: HashMap<u64, OperationResult>,
    open_work: Option<BlockId>,
    turn_plan: Option<BlockId>,
    dirty: BTreeMap<u32, Dirty>,
    spooled: usize,
    closed_through: u32,
}

const EARLY_LIMIT: usize = 64;
const SETTLED_KEY_LIMIT: usize = 4096;

#[derive(Clone, Copy, Hash)]
enum Domain {
    Message,
    Operation,
    Approval,
    Other,
}

fn slot(domain: Domain, key: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    (domain, key).hash(&mut hasher);
    hasher.finish()
}

impl Transcript {
    pub fn resume(next: BlockId) -> Self {
        Self { next: next.0, ..Self::default() }
    }

    pub fn len(&self) -> usize {
        self.next as usize
    }

    pub fn is_empty(&self) -> bool {
        self.next == 0
    }

    pub fn live(&self) -> impl Iterator<Item = &Block> {
        self.live.values().map(|block| &**block)
    }

    pub fn block(&self, id: BlockId) -> Option<&Arc<Block>> {
        self.live.get(&id.0)
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty.is_empty()
    }

    pub fn spooled_bytes(&self) -> usize {
        self.spooled
    }

    pub fn take_patches(&mut self) -> Vec<Patch> {
        self.spooled = 0;
        let mut patches = Vec::with_capacity(self.dirty.len());
        for (id, dirty) in std::mem::take(&mut self.dirty) {
            let Some(block) = self.live.get(&id) else { continue };
            match (&block.body, dirty.text) {
                (Body::Assistant { text, .. }, Some(from)) if !dirty.whole => {
                    let added = text.get(from as usize..).unwrap_or_default();
                    let lines = added.bytes().filter(|byte| *byte == b'\n').count() as u32;
                    patches.push(Patch::AppendText { block: block.id, revision: block.revision, at: from, text: added.into(), lines });
                }
                _ if dirty.whole => patches.push(Patch::put(block)),
                _ => {}
            }
            let outputs = dirty.outputs.into_iter();
            patches.extend(outputs.map(|Spooled { index, operation, generation, at, text }| Patch::Output { block: block.id, index, operation, generation, at, text: text.into() }));
        }
        patches
    }

    pub fn close(&mut self) {
        self.closed_through = self.next;
        self.open_work = None;
        self.early.clear();
    }

    pub fn evict(&mut self, keep: usize, keep_bytes: usize) {
        let (mut blocks, mut bytes, mut gone) = (0, 0, Vec::new());
        for (id, block) in self.live.iter().rev() {
            let correctable = *id >= self.closed_through && block.is_correctable();
            if !block.is_settled() || correctable || self.turn_plan == Some(block.id) || self.dirty.contains_key(id) {
                continue;
            }
            blocks += 1;
            bytes += block.weight();
            if blocks > keep || bytes > keep_bytes {
                gone.push(*id);
            }
        }
        for id in gone {
            let Some(block) = self.live.remove(&id) else { continue };
            match &block.body {
                Body::Work(group) => {
                    let operations = group.operations.iter().map(|record| slot(Domain::Operation, &record.key));
                    self.settled_keys.extend(operations);
                    self.settled_keys.extend(group.images.iter().map(|v| slot(Domain::Other, &v.key)));
                }
                Body::User { key, .. } | Body::Assistant { key, .. } => self.settled_keys.push_back(slot(Domain::Message, key)),
                Body::Image { key, .. } => self.settled_keys.push_back(slot(Domain::Other, key)),
                Body::Approval { request, .. } => self.settled_keys.push_back(slot(Domain::Approval, request.id)),
                _ => {}
            }
        }
        while self.settled_keys.len() > SETTLED_KEY_LIMIT {
            if let Some(key) = self.settled_keys.pop_front() {
                self.index.remove(&key);
            }
        }
    }

    fn append(&mut self, at_ms: i64, body: Body) -> BlockId {
        let id = BlockId(self.next);
        self.next += 1;
        let quiet = matches!(body, Body::Work(_) | Body::Plan { .. });
        if matches!(body, Body::Work(_)) {
            self.open_work = Some(id);
        } else if !quiet {
            self.open_work = None;
        }
        self.live.insert(id.0, Arc::new(Block { id, at_ms, revision: 0, body }));
        self.dirty.entry(id.0).or_default().whole = true;
        id
    }

    fn known(&self, domain: Domain, key: impl Hash) -> Option<BlockId> {
        self.index.get(&slot(domain, key)).copied()
    }

    fn change(&mut self, id: BlockId, edit: impl FnOnce(&mut Body) -> bool) -> bool {
        let Some(block) = self.live.get_mut(&id.0) else { return false };
        let block = Arc::make_mut(block);
        let changed = edit(&mut block.body);
        if changed {
            block.revision = block.revision.wrapping_add(1);
            self.dirty.entry(id.0).or_default().whole = true;
        }
        changed
    }

    pub fn user_message(&mut self, at_ms: i64, key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool, delivery: Delivery) {
        if self.known(Domain::Message, &key).is_some() {
            self.delivered(&key, delivery);
            return;
        }
        let at = slot(Domain::Message, &key);
        let id = self.append(at_ms, Body::User { key, text, attachments, steering, delivery });
        self.index.insert(at, id);
    }

    pub(crate) fn message_id(&self, key: &NativeId) -> Option<BlockId> {
        self.known(Domain::Message, key)
    }

    pub fn delivered(&mut self, key: &NativeId, next: Delivery) {
        let Some(id) = self.known(Domain::Message, key) else { return };
        self.change(id, |body| match body {
            Body::User { delivery, .. } if next.follows(*delivery) => {
                *delivery = next;
                true
            }
            _ => false,
        });
    }

    pub fn begin_turn(&mut self) {
        self.turn_plan = None;
        self.open_work = None;
    }

    pub fn text_delta(&mut self, at_ms: i64, key: &NativeId, chunk: &str) {
        if let Some(id) = self.known(Domain::Message, key) {
            let Some(block) = self.live.get_mut(&id.0) else { return };
            if !matches!(block.body, Body::Assistant { complete: false, .. }) || chunk.is_empty() {
                return;
            }
            let block = Arc::make_mut(block);
            block.revision = block.revision.wrapping_add(1);
            if let Body::Assistant { text, .. } = &mut block.body {
                let from = text.len() as u64;
                text.push_str(chunk);
                self.dirty.entry(id.0).or_default().text.get_or_insert(from);
            }
            return;
        }
        let at = slot(Domain::Message, key);
        let mut text = self.pending_text.remove(&at).unwrap_or_default();
        text.push_str(chunk);
        if text.trim().is_empty() {
            self.pending_text.insert(at, text);
            return;
        }
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text, complete: false });
        self.index.insert(at, id);
    }

    pub fn text_closed(&mut self, key: &NativeId) {
        self.pending_text.remove(&slot(Domain::Message, key));
        let Some(id) = self.known(Domain::Message, key) else { return };
        self.change(id, |body| match body {
            Body::Assistant { complete: complete @ false, .. } => {
                *complete = true;
                true
            }
            _ => false,
        });
    }

    pub fn text_finished(&mut self, at_ms: i64, key: &NativeId, full: &str) {
        let at = slot(Domain::Message, key);
        self.pending_text.remove(&at);
        if let Some(id) = self.known(Domain::Message, key) {
            self.change(id, |body| match body {
                Body::Assistant { text, complete, .. } if !*complete || text != full => {
                    *complete = true;
                    if text != full {
                        full.clone_into(text);
                    }
                    text.shrink_to_fit();
                    true
                }
                _ => false,
            });
            return;
        }
        if full.trim().is_empty() {
            return;
        }
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text: full.to_owned(), complete: true });
        self.index.insert(at, id);
    }

    fn open_group(&mut self, at_ms: i64) -> BlockId {
        match self.open_work.filter(|id| self.live.contains_key(&id.0)) {
            Some(id) => id,
            None => self.append(at_ms, Body::Work(WorkGroup::default())),
        }
    }

    pub fn reasoning(&mut self, at_ms: i64, key: &NativeId, text: Arc<str>) {
        if text.trim().is_empty() || self.known(Domain::Other, key).is_some() {
            return;
        }
        let id = self.open_group(at_ms);
        self.index.insert(slot(Domain::Other, key), id);
        self.settled_keys.push_back(slot(Domain::Other, key));
        self.change(id, |body| match body {
            Body::Work(group) => {
                group.reasoning.push(text);
                true
            }
            _ => false,
        });
    }

    fn change_record(&mut self, key: &NativeId, edit: impl FnOnce(&mut OperationRecord) -> bool) -> bool {
        let Some(id) = self.known(Domain::Operation, key) else { return false };
        self.change(id, |body| match body {
            Body::Work(group) => group.operations.iter_mut().rev().find(|record| record.key == *key).is_some_and(|record| edit(Arc::make_mut(record))),
            _ => false,
        })
    }

    fn separate_activity(&mut self, agents: bool, images: bool) {
        let Some(block) = self.open_work.and_then(|id| self.block(id)) else { return };
        let Body::Work(group) = &block.body else { return };
        let agent_group = !group.agents.is_empty() || group.operations.first().is_some_and(|o| matches!(o.operation.kind, OperationKind::SpawnAgent | OperationKind::AgentMessage | OperationKind::TaskControl));
        if (agents != agent_group && (!group.operations.is_empty() || !group.agents.is_empty())) || (!images && !group.images.is_empty()) {
            self.open_work = None;
        }
    }

    pub(crate) fn name_agent(&mut self, worker: &Worker) {
        let matches = |a: &AgentActivity| a.id == worker.id && a.run == worker.run && a.name != worker.title;
        let found = self.live.iter().rev().take(32).find_map(|(&id, block)| matches!(&block.body,Body::Work(group) if group.agents.iter().any(matches)).then_some(BlockId(id)));
        if let Some(id) = found {
            self.change(id, |body| {
                let Body::Work(group) = body else { return false };
                for a in group.agents.iter_mut().filter(|a| matches(a)) {
                    a.name.clone_from(&worker.title);
                }
                true
            });
        }
    }

    pub fn agent_activity(&mut self, at_ms: i64, worker: &Worker) {
        self.separate_activity(true, false);
        let id = self.open_group(at_ms);
        let name = if worker.title.trim().is_empty() { worker.id.as_str() } else { &worker.title };
        let event = AgentActivity { id: worker.id.clone(), run: worker.run, operation: worker.operation.clone(), at_ms, name: name.to_owned(), status: worker.status };
        self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            group.agents.push(event);
            true
        });
    }

    pub fn viewed(&mut self, at_ms: i64, key: NativeId, image: ImageSource, alt: String, operation: Option<NativeId>) {
        if self.known(Domain::Other, &key).is_some() {
            return;
        }
        let linked = operation.as_ref().and_then(|op| self.known(Domain::Operation, op));
        if let Some(block) = self.open_work.and_then(|id| self.block(id)) {
            if let Body::Work(group) = &block.body {
                if linked != Some(block.id) && group.images.is_empty() || group.images.len() >= 32 || block.weight() > 4 << 20 {
                    self.open_work = None;
                }
            }
        }
        let id = self.open_group(at_ms);
        self.index.insert(slot(Domain::Other, &key), id);
        self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            group.images.push(ViewedImage { at_ms, key, image, alt, operation });
            true
        });
    }

    pub fn operation_started(&mut self, at_ms: i64, key: &NativeId, operation: Operation) {
        if self.known(Domain::Operation, key).is_some() {
            self.change_record(key, |record| {
                let changed = record.operation != operation;
                record.operation = operation;
                changed
            });
            return;
        }
        let at = slot(Domain::Operation, key);
        let early = self.early.remove(&at);
        self.separate_activity(matches!(operation.kind, OperationKind::SpawnAgent | OperationKind::AgentMessage | OperationKind::TaskControl), operation.kind == OperationKind::Read);
        let id = self.open_group(at_ms);
        self.index.insert(at, id);
        let record = OperationRecord { key: key.clone(), operation, started_ms: at_ms, result: OperationResult::running(), output: OutputTail::default() };
        self.change(id, |body| match body {
            Body::Work(group) => {
                group.operations.push(Arc::new(record));
                true
            }
            _ => false,
        });
        if let Some(result) = early {
            self.operation_finished(at_ms, key, result);
        }
    }

    pub fn operation_output(&mut self, key: &NativeId, chunk: &str) {
        let Some(id) = self.known(Domain::Operation, key) else { return };
        let Some(block) = self.live.get_mut(&id.0) else { return };
        let Body::Work(group) = &block.body else { return };
        let Some(at) = group.operations.iter().rposition(|record| record.key == *key && record.result.status == OperationStatus::Running) else { return };
        let Body::Work(group) = &mut Arc::make_mut(block).body else { return };
        let output = &mut Arc::make_mut(&mut group.operations[at]).output;
        let start = (output.generation, output.end());
        output.push(chunk);
        self.dirty.entry(id.0).or_default().spool(at, key, start, chunk);
        self.spooled += chunk.len();
    }

    pub(crate) fn active_edit(&self, key: &NativeId) -> Option<(BlockId, Option<&str>)> {
        let id = self.known(Domain::Operation, key)?;
        let Body::Work(group) = &self.block(id)?.body else { return None };
        let record = group.operations.iter().rev().find(|r| r.key == *key)?;
        (record.result.status == OperationStatus::Running && !record.operation.background && matches!(record.operation.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete)).then_some((id, record.operation.cwd.as_deref()))
    }

    pub fn operation_finished(&mut self, at_ms: i64, key: &NativeId, mut result: OperationResult) {
        let Some(id) = self.known(Domain::Operation, key) else {
            if self.early.len() < EARLY_LIMIT {
                self.early.insert(slot(Domain::Operation, key), result);
            }
            return;
        };
        let failed = matches!(result.status, OperationStatus::Failed | OperationStatus::Denied);
        let snapshot = result.output.take();
        let mut replaced = None;
        let changed = self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            let Some(at) = group.operations.iter().rposition(|record| record.key == *key) else { return false };
            if !matches!(group.operations[at].result.status, OperationStatus::Running | OperationStatus::Unknown) {
                return false;
            }
            let record = Arc::make_mut(&mut group.operations[at]);
            if result.duration_ms.is_none() {
                result.duration_ms = u64::try_from(at_ms - record.started_ms).ok();
            }
            if let Some(full) = snapshot.as_deref().filter(|full| !record.output.continues_to(full)) {
                record.output = OutputTail { generation: record.output.generation + 1, ..OutputTail::default() };
                record.output.push(full);
                replaced = Some((at, record.output.generation));
            }
            record.output.shorten(FINISHED_TAIL_LIMIT);
            record.result = result;
            true
        });
        if changed && failed && self.open_work == Some(id) {
            self.open_work = None;
        }
        if let (true, Some((at, generation)), Some(full)) = (changed, replaced, snapshot) {
            self.dirty.entry(id.0).or_default().spool(at, key, (generation, 0), &full);
            self.spooled += full.len();
        }
    }

    pub fn plan(&mut self, at_ms: i64, key: NativeId, steps: Vec<PlanStep>) {
        self.edit_plan(at_ms, key, |current, _| {
            let changed = *current != steps;
            *current = steps;
            changed
        });
    }

    pub fn plan_proposed(&mut self, at_ms: i64, key: NativeId, text: Arc<str>) {
        self.edit_plan(at_ms, key, |_, proposal| {
            let changed = proposal.as_ref() != Some(&text);
            *proposal = Some(text);
            changed
        });
    }

    fn edit_plan(&mut self, at_ms: i64, key: NativeId, edit: impl FnOnce(&mut Vec<PlanStep>, &mut Option<Arc<str>>) -> bool) {
        if let Some(id) = self.turn_plan.filter(|id| self.live.contains_key(&id.0)) {
            self.change(id, |body| match body {
                Body::Plan { steps, proposal, .. } => edit(steps, proposal),
                _ => false,
            });
            return;
        }
        let (mut steps, mut proposal) = (Vec::new(), None);
        if edit(&mut steps, &mut proposal) {
            self.turn_plan = Some(self.append(at_ms, Body::Plan { key, steps, proposal }));
        }
    }

    pub fn image(&mut self, at_ms: i64, key: NativeId, image: ImageSource, alt: String) {
        if self.known(Domain::Other, &key).is_some() {
            return;
        }
        let at = slot(Domain::Other, &key);
        let id = self.append(at_ms, Body::Image { key, image, alt });
        self.index.insert(at, id);
    }

    pub fn approval(&mut self, at_ms: i64, request: ApprovalRequest, worker: Option<NativeId>) -> Option<BlockId> {
        if self.known(Domain::Approval, request.id).is_some() {
            return None;
        }
        let at = slot(Domain::Approval, request.id);
        let id = self.append(at_ms, Body::Approval { request, worker, resolution: None });
        self.index.insert(at, id);
        Some(id)
    }

    pub fn approval_resolved(&mut self, approval: ApprovalId, outcome: ApprovalResolution) {
        let Some(id) = self.known(Domain::Approval, approval) else { return };
        self.change(id, |body| match body {
            Body::Approval { resolution, .. } if resolution.is_none() || outcome == ApprovalResolution::Withdrawn => {
                *resolution = Some(outcome);
                true
            }
            _ => false,
        });
    }

    pub fn notice(&mut self, at_ms: i64, severity: Severity, text: String, detail: Option<String>) {
        self.append(at_ms, Body::Notice { severity, text, detail });
    }

    pub fn boundary(&mut self, at_ms: i64, compacted: bool, automatic: bool) {
        self.append(at_ms, Body::Boundary { compacted, automatic });
    }

    pub fn settle(&mut self, foreground: OperationStatus, background: Option<OperationStatus>) {
        let open: Vec<BlockId> = self.live.values().filter(|block| !block.is_settled()).map(|block| block.id).collect();
        for id in open {
            self.change(id, |body| settle_body(body, foreground, background));
        }
        self.pending_text.clear();
    }
}

pub fn settle_body(body: &mut Body, foreground: OperationStatus, background: Option<OperationStatus>) -> bool {
    match body {
        Body::Assistant { complete: complete @ false, .. } => {
            *complete = true;
            true
        }
        Body::Work(group) => {
            let mut changed = false;
            for record in &mut group.operations {
                let next = if record.operation.background { background } else { Some(foreground) };
                if let (OperationStatus::Running, Some(next)) = (record.result.status, next) {
                    Arc::make_mut(record).result.status = next;
                    changed = true;
                }
            }
            changed
        }
        Body::Approval { worker, resolution: resolution @ None, .. } if worker.is_none() || background.is_some() => {
            *resolution = Some(ApprovalResolution::Withdrawn);
            true
        }
        Body::User { delivery: delivery @ (Delivery::Queued | Delivery::Sent), .. } if background.is_some() => {
            *delivery = Delivery::Unconfirmed;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
