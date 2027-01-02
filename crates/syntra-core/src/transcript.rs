use crate::command::Attachment;
use crate::records::QuestionReply;
use crate::document::BlockMeta;
use crate::event::*;
use crate::failure::{CYBER_WARNING, CYBER_BLOCKED, CYBER_RESOLVED};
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
        answers: Option<Arc<QuestionReply>>,
    },
    Assistant {
        key: NativeId,
        text: String,
        complete: bool,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        summary: Option<Arc<TurnSummary>>,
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
        answers: Option<Arc<QuestionReply>>,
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
    Cybersecurity {
        severity: Severity,
        text: String,
        detail: Option<String>,
        prompt: Option<BlockId>,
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
    #[serde(default)]
    pub order: Vec<WorkItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkItem {
    Operation,
    Reasoning,
    Agent,
    Image,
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
                ImageSource::Stored { key, path, .. } => key.as_str().len() + path.as_ref().map_or(0, String::len),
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

    pub(crate) fn receive(&mut self, generation: u32, at: u64, chunk: &str) -> bool {
        let current = if generation == self.generation { self.end() } else { 0 };
        let Some(known) = current.checked_sub(at) else { return false };
        if generation > self.generation {
            *self = Self { generation, ..Self::default() };
        }
        self.push(suffix_from(chunk, known as usize));
        true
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

    pub fn summary_for(&self, count: impl FnMut(&OperationRecord) -> bool) -> WorkSummary {
        self.summary_at("", count)
    }

    pub fn summary_at(&self, root: &str, mut count: impl FnMut(&OperationRecord) -> bool) -> WorkSummary {
        let mut summary = WorkSummary::default();
        let mut edited = hashbrown::HashSet::new();
        let mut operations = hashbrown::HashSet::new();
        for (index, record) in self.operations.iter().enumerate() {
            if !operations.insert(&record.key) {
                continue;
            }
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
            let mut kind = record.operation.kind;
            let mut weight = 1;
            for change in &record.result.changes {
                summary.added = summary.added.saturating_add(change.added);
                summary.removed = summary.removed.saturating_add(change.removed);
            }
            if matches!(kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete) {
                let base = record.operation.cwd.as_deref().unwrap_or(root);
                let paths = record.operation.paths.iter().map(String::as_str);
                let changes = record.result.changes.iter().map(|c| c.moved_to.as_deref().unwrap_or(&c.path));
                let unique = |path: &&str| edited.insert(activity_path(base, path));
                if !record.result.changes.is_empty() {
                    weight = changes.filter(unique).count() as u32;
                } else if !record.operation.paths.is_empty() {
                    weight = paths.filter(unique).count() as u32;
                }
                kind = OperationKind::Edit;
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

pub fn activity_path(base: &str, path: &str) -> String {
    let windows = |s: &str| s.as_bytes().get(1) == Some(&b':') || s.starts_with("\\\\");
    let win = windows(base) || windows(path);
    let mut full = if base.is_empty() || path.starts_with('/') || windows(path) || win && path.starts_with('\\') { path.to_owned() } else { format!("{base}/{path}") };
    if win {
        full = full.replace('\\', "/").to_ascii_lowercase();
    }
    let mut normalized = String::new();
    for part in full.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if !normalized.is_empty() || full.starts_with('/') {
            normalized.push('/');
        }
        normalized.push_str(part);
    }
    normalized
}

impl OperationResult {
    pub fn running() -> Self {
        Self { status: OperationStatus::Running, streams: None, exit_code: None, duration_ms: None, output: None, changes: Vec::new(), error: None }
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

impl Body {
    pub fn confirm_delivery(&mut self, message: &NativeId) -> bool {
        let Self::User { key, delivery: delivery @ Delivery::Unconfirmed, answers, .. } = self else { return false };
        if key != message {
            return false;
        }
        *delivery = Delivery::Accepted;
        if let Some(reply) = answers {
            Arc::make_mut(reply).delivery = Delivery::Accepted;
        }
        true
    }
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
            Body::Notice { .. } | Body::Cybersecurity { .. } => BlockKind::Notice,
            Body::Boundary { .. } => BlockKind::Boundary,
        }
    }

    pub fn is_settled(&self) -> bool {
        match &self.body {
            Body::Assistant { complete, .. } => *complete,
            Body::Work(group) => group.is_settled(),
            Body::Approval { resolution, answers, .. } => resolution.is_some() && answers.as_ref().is_none_or(|a| a.delivery != Delivery::Queued),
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
                Body::User { text, attachments, answers, .. } => answers.as_deref().map_or(0, QuestionReply::weight) + text.len() + attachments.len() * size_of::<Attachment>(),
                Body::Assistant { text, summary, .. } => text.capacity() + summary.as_deref().map_or(0, TurnSummary::weight),
                Body::Work(group) => {
                    group.operations.iter().map(|record| record.weight()).sum::<usize>()
                        + group.reasoning.iter().map(|text| text.len()).sum::<usize>()
                        + group.images.iter().map(ViewedImage::weight).sum::<usize>()
                        + group.agents.iter().map(|agent| size_of::<AgentActivity>() + agent.name.len()).sum::<usize>()
                        + group.order.capacity() * size_of::<WorkItem>()
                }
                Body::Plan { steps, proposal, .. } => steps.iter().map(|step| step.text.len() + size_of::<PlanStep>()).sum::<usize>() + proposal.as_ref().map_or(0, |text| text.len()),
                Body::Approval { answers, .. } => 1024 + answers.as_deref().map_or(0, QuestionReply::weight),
                Body::Image { image: ImageSource::Encoded { bytes, .. }, .. } => bytes.len(),
                Body::Image { image: ImageSource::Stored { key, path, .. }, alt, .. } => alt.len() + key.as_str().len() + path.as_ref().map_or(0, String::len),
                Body::Image { alt, .. } => alt.len(),
                Body::Notice { text, detail, .. } | Body::Cybersecurity { text, detail, .. } => text.len() + detail.as_ref().map_or(0, String::len),
                Body::Boundary { .. } => 0,
            }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    Put { block: Arc<Block>, meta: BlockMeta },
    ConfirmDelivery { block: BlockId, revision: u32, key: NativeId },
    FinishReply { block: BlockId, revision: u32, duration: u64, summary: Arc<TurnSummary> },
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
            Self::ConfirmDelivery { block, .. } | Self::FinishReply { block, .. } | Self::AppendText { block, .. } | Self::Output { block, .. } => *block,
        }
    }

    pub fn weight(&self) -> usize {
        match self {
            Self::Put { block, .. } => block.weight(),
            Self::ConfirmDelivery { key, .. } => key.as_str().len(),
            Self::FinishReply { summary, .. } => summary.weight(),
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
struct TurnActivity {
    cyber: Option<BlockId>,
    prompt: Option<BlockId>,
    cwd: String,
    agent_group: Option<BlockId>,
    evicted_reply: Option<(BlockId, u32)>,
    evicted_content: Option<BTreeMap<BlockId, (i64, u32)>>,
    start: u32,
    totals: TurnSummary,
    paths: hashbrown::HashSet<u64>,
    workers: hashbrown::HashSet<u64>,
    done: hashbrown::HashSet<u64>,
    reads: hashbrown::HashSet<u64>,
    tools: Intervals,
    requests: Intervals,
    first_text: Option<i64>,
}

#[derive(Debug, Default)]
struct Intervals {
    open: u32,
    start: i64,
    elapsed: Option<u64>,
    invalid: bool,
}

impl Intervals {
    fn enter(&mut self, now: i64) {
        if self.open == 0 {
            self.start = now;
        }
        self.open = self.open.saturating_add(1);
    }

    fn leave(&mut self, now: i64) {
        if self.open == 0 {
            self.invalid = true;
            return;
        }
        self.open -= 1;
        if self.open == 0 {
            let duration = now.checked_sub(self.start).and_then(|n| u64::try_from(n).ok());
            self.elapsed = duration.and_then(|ms| self.elapsed.unwrap_or(0).checked_add(ms));
            self.invalid |= self.elapsed.is_none();
        }
    }

    fn total(&self, duration: u64) -> Option<u64> {
        self.elapsed.filter(|ms| self.open == 0 && !self.invalid && *ms <= duration)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnSummary<U = TurnUsage> {
    pub started_ms: i64,
    pub ended_ms: i64,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub usage: Option<U>,
    pub commands: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub files: Option<u32>,
    pub added: u64,
    pub removed: u64,
    pub agents: Option<u32>,
    pub fast: Option<bool>,
    pub tools: Option<u32>,
    pub images: Option<u32>,
    pub tool_ms: Option<u64>,
    pub wait_ms: Option<u64>,
    pub reads: Option<u32>,
    pub completed_agents: Option<u32>,
    pub first_text_ms: Option<u64>,
}

impl TurnSummary {
    pub fn weight(&self) -> usize {
        size_of::<Self>() + self.model.as_ref().map_or(0, String::capacity) + self.effort.as_ref().map_or(0, String::capacity)
    }
}

fn distinct_count(keys: &mut hashbrown::HashSet<u64>, key: impl Hash) -> Option<u32> {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    if keys.len() <= SETTLED_KEY_LIMIT {
        keys.insert(hasher.finish());
    }
    (keys.len() <= SETTLED_KEY_LIMIT).then_some(keys.len() as u32)
}

impl TurnActivity {
    fn finished(&mut self, at_ms: i64, record: &OperationRecord) {
        let op = &record.operation;
        let result = &record.result;
        if !op.background {
            self.tools.leave(at_ms);
            if op.kind == OperationKind::Read && result.status == OperationStatus::Succeeded {
                for file in &op.paths {
                    let path = activity_path(op.cwd.as_deref().unwrap_or(&self.cwd), file);
                    if !path.is_empty() {
                        self.totals.reads = distinct_count(&mut self.reads, path);
                    }
                }
            }
        }
        if op.kind == OperationKind::Command || op.invocation.is_some() {
            match result.status {
                OperationStatus::Succeeded => self.totals.succeeded += 1,
                OperationStatus::Failed | OperationStatus::Denied => self.totals.failed += 1,
                _ => {}
            }
        }
        self.changed(record);
    }

    fn changed(&mut self, record: &OperationRecord) {
        let op = &record.operation;
        let result = &record.result;
        if !op.background && result.status == OperationStatus::Succeeded && matches!(op.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete) {
            for change in &result.changes {
                let path = activity_path(op.cwd.as_deref().unwrap_or(&self.cwd), change.moved_to.as_deref().unwrap_or(&change.path));
                if !path.is_empty() {
                    self.totals.files = distinct_count(&mut self.paths, path);
                }
                self.totals.added += u64::from(change.added);
                self.totals.removed += u64::from(change.removed);
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Transcript {
    activity: TurnActivity,
    replies: Vec<Patch>,
    next: u32,
    live: BTreeMap<u32, Arc<Block>>,
    index: HashMap<u64, BlockId>,
    settled_keys: VecDeque<u64>,
    evicted_unconfirmed: VecDeque<(NativeId, BlockId, u32)>,
    pending_text: HashMap<u64, String>,
    early: HashMap<u64, OperationResult>,
    open_work: Option<BlockId>,
    turn_plan: Option<BlockId>,
    dirty: BTreeMap<u32, Dirty>,
    spooled: usize,
    closed_through: u32,
    cut: BTreeMap<u32, Option<(i64, u32)>>,
}

fn cyber_details(previous: Option<&str>, incoming: Option<&str>) -> Option<String> {
    let mut lines = Vec::new();
    for line in incoming.into_iter().chain(previous).flat_map(str::lines).map(str::trim).filter(|s| !s.is_empty()) {
        if lines.len() == 6 {
            break;
        }
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

const EARLY_LIMIT: usize = 64;
const CUT_LIMIT: usize = 16;
const SETTLED_KEY_LIMIT: usize = 4096;
pub const LATE_PROMPT_LIMIT: usize = 32;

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
        !self.dirty.is_empty() || !self.replies.is_empty()
    }

    pub fn spooled_bytes(&self) -> usize {
        self.spooled
    }

    pub fn take_patches(&mut self) -> Vec<Patch> {
        self.spooled = 0;
        let mut patches = std::mem::take(&mut self.replies);
        patches.reserve(self.dirty.len());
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
        self.activity.cyber = None;
        self.activity.prompt = None;
        self.closed_through = self.next;
        self.evicted_unconfirmed.clear();
        self.open_work = None;
        self.early.clear();
    }

    pub fn release(&mut self) {
        self.early.clear();
        self.turn_plan = None;
        self.evict(0, 0);
    }

    pub fn evict(&mut self, keep: usize, keep_bytes: usize) {
        let retained = self.activity.agent_group.and_then(|id| self.block(id)).filter(|b| keep > 1 && b.weight() <= keep_bytes / 2);
        let (mut blocks, mut bytes, mut gone) = (usize::from(retained.is_some()), retained.map_or(0, |b| b.weight()), Vec::new());
        for (id, block) in self.live.iter().rev() {
            let correctable = *id >= self.closed_through && block.is_correctable();
            if !block.is_settled() || correctable || self.turn_plan == Some(block.id) || self.activity.cyber == Some(block.id) || retained.is_some_and(|b| b.id == block.id) || self.dirty.contains_key(id) {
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
            if let (Some(stored), Body::Assistant { summary: None, .. }) = (self.cut.get_mut(&id), &block.body) {
                *stored = Some((block.at_ms, block.revision));
            }
            if let Body::User { key, delivery: Delivery::Unconfirmed, .. } = &block.body {
                if id >= self.closed_through {
                    if self.evicted_unconfirmed.len() == LATE_PROMPT_LIMIT {
                        self.evicted_unconfirmed.pop_front();
                    }
                    self.evicted_unconfirmed.push_back((key.clone(), block.id, block.revision));
                }
            }
            if let Some(history) = self.activity.evicted_content.as_mut().filter(|_| id >= self.activity.start && matches!(block.body, Body::Assistant { .. } | Body::Image { .. })) {
                history.insert(block.id, (block.at_ms, block.revision));
                if history.len() > SETTLED_KEY_LIMIT {
                    history.pop_first();
                }
            }
            if id >= self.activity.start && self.activity.evicted_reply.is_none_or(|(last, _)| block.id > last) && matches!(&block.body,Body::Assistant{text,complete:true,..} if !text.trim().is_empty()) {
                self.activity.evicted_reply = Some((block.id, block.revision));
            }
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
        if matches!(body, Body::Work(_)) {
            self.open_work = Some(id);
        } else {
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
        let id = self.append(at_ms, Body::User { answers: None, key, text, attachments, steering, delivery });
        self.index.insert(at, id);
    }

    pub(crate) fn message_id(&self, key: &NativeId) -> Option<BlockId> {
        self.known(Domain::Message, key)
    }

    pub fn is_sent_prompt(&self, key: &NativeId) -> bool {
        self.message_id(key).and_then(|id| self.block(id)).is_some_and(|block| matches!(&block.body, Body::User { key: k, delivery: Delivery::Sent, steering: false, .. } if k == key))
    }

    pub(crate) fn defer_prompt(&mut self, key: &NativeId, first: u32) -> Option<BlockId> {
        let id = self.message_id(key).filter(|id| id.0 >= first)?;
        let block = self.block(id)?;
        if !matches!(&block.body, Body::User { key: k, delivery: Delivery::Queued | Delivery::Sent, steering: false, .. } if k == key) {
            return None;
        }
        let at_ms = block.at_ms;
        let prompt = block.body.clone();
        self.change(id, |body| {
            *body = Body::Notice { severity: Severity::Info, text: crate::phrase!("Background turn", "Фоновый ход").into(), detail: None };
            true
        });
        let next = self.append(at_ms, prompt);
        self.index.insert(slot(Domain::Message, key), next);
        Some(id)
    }

    pub(crate) fn question_message(&mut self, message: &NativeId, reply: Arc<QuestionReply>) {
        let Some(id) = self.known(Domain::Message, message) else { return };
        self.change(id, |body| match body {
            Body::User { answers, text, delivery: Delivery::Queued, .. } if !reply.pairs.is_empty() && reply.follow_up() == text.as_ref() => {
                *answers = Some(reply);
                true
            }
            _ => false,
        });
    }

    pub(crate) fn question_reply(&mut self, id: BlockId, reply: Arc<QuestionReply>) {
        self.change(id, |body| match body {
            Body::Approval { answers, resolution: None, .. } => {
                *answers = Some(reply);
                true
            }
            _ => false,
        });
    }

    pub(crate) fn question_delivery(&mut self, approval: ApprovalId, delivery: Delivery) {
        let Some(id) = self.known(Domain::Approval, approval) else { return };
        self.change(id, |body| match body {
            Body::Approval { answers: Some(reply), request, .. } => {
                let local = !request.options.iter().any(|o| o.id == "codex-input");
                Arc::make_mut(reply).delivery = if local && delivery == Delivery::Accepted { Delivery::Sent } else { delivery };
                true
            }
            _ => false,
        });
    }

    pub fn delivered(&mut self, key: &NativeId, next: Delivery) {
        if next == Delivery::Accepted {
            if let Some(i) = self.evicted_unconfirmed.iter().position(|(k, ..)| k == key) {
                if let Some((key, block, revision)) = self.evicted_unconfirmed.remove(i) {
                    self.replies.push(Patch::ConfirmDelivery { block, revision: revision.wrapping_add(1), key });
                    return;
                }
            }
        }
        let Some(id) = self.known(Domain::Message, key) else { return };
        self.change(id, |body| match body {
            Body::User { key: k, delivery, answers, .. } if k == key && next.follows(*delivery) => {
                *delivery = next;
                if let Some(reply) = answers {
                    Arc::make_mut(reply).delivery = next;
                }
                true
            }
            _ => false,
        });
    }

    pub fn begin_turn(&mut self) {
        self.close_turn();
        self.activity = TurnActivity { start: self.next, evicted_content: Some(BTreeMap::new()), ..Default::default() };
    }

    pub(crate) fn turn_prompt(&mut self, prompt: Option<BlockId>) {
        self.activity.prompt = prompt;
        if let Some(id) = self.activity.cyber {
            self.change(id, |body| match body {
                Body::Cybersecurity { prompt: previous, .. } if *previous != prompt => {
                    *previous = prompt;
                    true
                }
                _ => false,
            });
        }
    }

    pub(crate) fn turn_cwd(&mut self, cwd: &str) {
        cwd.clone_into(&mut self.activity.cwd);
    }

    pub(crate) fn close_turn(&mut self) {
        self.activity.evicted_content = None;
        self.activity.agent_group = None;
        self.turn_plan = None;
        self.open_work = None;
    }

    pub(crate) fn request_interval(&mut self, at_ms: i64, open: bool) {
        if open {
            self.activity.requests.enter(at_ms);
        } else {
            self.activity.requests.leave(at_ms);
        }
    }

    pub(crate) fn turn_summary(&mut self, duration: u64, meta: TurnSummary) -> Arc<TurnSummary> {
        Arc::new(TurnSummary {
            started_ms: meta.started_ms,
            ended_ms: meta.ended_ms,
            model: meta.model,
            effort: meta.effort,
            usage: meta.usage,
            fast: meta.fast,
            tool_ms: self.activity.tools.total(duration),
            wait_ms: self.activity.requests.total(duration),
            first_text_ms: self.activity.first_text.and_then(|t| t.checked_sub(meta.started_ms)).and_then(|v| u64::try_from(v).ok()).filter(|v| *v <= duration),
            ..std::mem::take(&mut self.activity.totals)
        })
    }

    pub(crate) fn finish_reply(&mut self, first: u32, duration: u64, summary: Arc<TurnSummary>) {
        let last = self.live.range(first..).rev().find_map(|(_, block)| match &block.body {
            Body::Assistant { text, complete: true, .. } if !text.trim().is_empty() => Some(block.id),
            _ => None,
        });
        if let Some((block, revision)) = self.activity.evicted_reply.take().filter(|(id, _)| id.0 >= first && last.is_none_or(|held| held < *id)) {
            self.replies.push(Patch::FinishReply { block, revision: revision + 1, duration, summary });
        } else if let Some(id) = last {
            self.change(id, |body| {
                let Body::Assistant { duration_ms, summary: slot, .. } = body else { return false };
                *slot = Some(summary);
                *duration_ms = Some(duration);
                true
            });
        }
    }

    pub(crate) fn late_usage(&mut self, first: u32, end: u32, usage: crate::event::TurnUsage) {
        let reply = self.live.range(first..end).rev().find_map(|(_, block)| matches!(&block.body, Body::Assistant { summary: Some(summary), .. } if summary.usage.is_none()).then_some(block.id));
        if let Some(id) = reply {
            self.change(id, |body| {
                let Body::Assistant { summary: Some(summary), .. } = body else { return false };
                Arc::make_mut(summary).usage = Some(usage);
                true
            });
        }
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
        self.activity.first_text.get_or_insert(at_ms);
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text, complete: false, summary: None, duration_ms: None });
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

    pub(crate) fn supersede(&mut self, key: &NativeId) {
        let Some(id) = self.message_id(key).or_else(|| self.known(Domain::Other, key)).filter(|id| id.0 >= self.activity.start) else { return };
        let empty = || Body::Assistant { key: key.clone(), text: String::new(), complete: true, duration_ms: None, summary: None };
        if let Some((at_ms, revision)) = self.activity.evicted_content.as_mut().and_then(|history| history.remove(&id)) {
            if self.activity.evicted_reply.is_some_and(|(last, _)| last == id) {
                self.activity.evicted_reply = None;
            }
            self.replies.push(Patch::put(&Arc::new(Block { id, at_ms, revision: revision.wrapping_add(1), body: empty() })));
        } else {
            self.change(id, |body| {
                if !matches!(body, Body::Assistant { key: k, .. } | Body::Image { key: k, .. } if k == key) {
                    return false;
                }
                *body = empty();
                true
            });
        }
    }

    pub(crate) fn index_interrupted_reply(&mut self, reply: &crate::records::OpenCodeReply) {
        if reply.block.0 >= self.next || self.index.contains_key(&slot(Domain::Message, &reply.key)) || self.live.contains_key(&reply.block.0) {
            return;
        }
        self.index.insert(slot(Domain::Message, &reply.key), reply.block);
        self.settled_keys.push_back(slot(Domain::Message, &reply.key));
        if !reply.complete {
            self.cut.insert(reply.block.0, Some((reply.at_ms, reply.revision)));
        }
    }

    pub fn text_finished(&mut self, at_ms: i64, key: &NativeId, full: &str) {
        let at = slot(Domain::Message, key);
        self.pending_text.remove(&at);
        if let Some(id) = self.known(Domain::Message, key) {
            if let Some((at_ms, revision)) = self.cut.remove(&id.0).flatten() {
                self.live.insert(id.0, Arc::new(Block { id, at_ms, revision, body: Body::Assistant { key: key.clone(), text: String::new(), complete: false, summary: None, duration_ms: None } }));
            }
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
        self.activity.first_text.get_or_insert(at_ms);
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text: full.to_owned(), complete: true, summary: None, duration_ms: None });
        self.index.insert(at, id);
    }

    fn open_group(&mut self, at_ms: i64) -> BlockId {
        match self.open_work.filter(|&id| self.block(id).is_some_and(|b| matches!(&b.body, Body::Work(group) if group.order.len() < 4096 && group.images.len() < 32) && b.weight() < 4 << 20)) {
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
                group.order.push(WorkItem::Reasoning);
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
        let routine = matches!(worker.status, WorkerStatus::Running | WorkerStatus::Completed);
        let id = self.activity.agent_group.filter(|&id| routine && self.block(id).is_some_and(|b| matches!(&b.body, Body::Work(group) if group.order.len() < 4096) && b.weight() < 4 << 20)).unwrap_or_else(|| self.open_group(at_ms));
        if routine {
            self.activity.agent_group = Some(id);
        }
        self.activity.totals.agents = distinct_count(&mut self.activity.workers, &worker.id);
        if worker.status == WorkerStatus::Completed {
            self.activity.totals.completed_agents = distinct_count(&mut self.activity.done, &worker.id);
        }
        let name = if worker.title.trim().is_empty() { worker.id.as_str() } else { &worker.title };
        let event = AgentActivity { id: worker.id.clone(), run: worker.run, operation: worker.operation.clone(), at_ms, name: name.to_owned(), status: worker.status };
        self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            group.agents.push(event);
            group.order.push(WorkItem::Agent);
            true
        });
    }

    pub fn viewed(&mut self, at_ms: i64, key: NativeId, image: ImageSource, alt: String, operation: Option<NativeId>) {
        if self.known(Domain::Other, &key).is_some() {
            return;
        }
        let id = self.open_group(at_ms);
        self.activity.totals.images = Some(self.activity.totals.images.unwrap_or(0).saturating_add(1));
        self.index.insert(slot(Domain::Other, &key), id);
        self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            group.images.push(ViewedImage { at_ms, key, image, alt, operation });
            group.order.push(WorkItem::Image);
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
        self.activity.totals.tools = Some(self.activity.totals.tools.unwrap_or(0).saturating_add(1));
        if !operation.background {
            self.activity.tools.enter(at_ms);
        }
        if operation.kind == OperationKind::Command || operation.invocation.is_some() {
            self.activity.totals.commands += 1;
        }
        let early = self.early.remove(&at);
        let id = self.open_group(at_ms);
        self.index.insert(at, id);
        let record = OperationRecord { key: key.clone(), operation, started_ms: at_ms, result: OperationResult::running(), output: OutputTail::default() };
        self.change(id, |body| match body {
            Body::Work(group) => {
                group.operations.push(Arc::new(record));
                group.order.push(WorkItem::Operation);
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
        self.edit(key, OperationStatus::Running)
    }

    pub(crate) fn undescribed_edit(&self, key: &NativeId) -> Option<(BlockId, Option<&str>)> {
        self.edit(key, OperationStatus::Succeeded)
    }

    fn edit(&self, key: &NativeId, status: OperationStatus) -> Option<(BlockId, Option<&str>)> {
        let id = self.known(Domain::Operation, key)?;
        let Body::Work(group) = &self.block(id)?.body else { return None };
        let record = group.operations.iter().rev().find(|r| r.key == *key)?;
        (record.result.status == status && record.result.changes.is_empty() && !record.operation.background && matches!(record.operation.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete)).then_some((id, record.operation.cwd.as_deref()))
    }

    pub(crate) fn foreground_operation(&self, key: &NativeId) -> bool {
        let Some(id) = self.known(Domain::Operation, key).filter(|id| id.0 >= self.activity.start) else { return false };
        let Some(Body::Work(group)) = self.block(id).map(|block| &block.body) else { return false };
        group.operations.iter().any(|r| r.key == *key && !r.operation.background && r.result.status == OperationStatus::Running)
    }

    pub fn operation_finished(&mut self, at_ms: i64, key: &NativeId, mut result: OperationResult) {
        let Some(id) = self.known(Domain::Operation, key) else {
            if self.early.len() < EARLY_LIMIT {
                self.early.insert(slot(Domain::Operation, key), result);
            }
            return;
        };
        let snapshot = result.output.take();
        let mut replaced = None;
        let mut finished = None;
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
            if record.result.status != OperationStatus::Unknown {
                finished = Some(group.operations[at].clone());
            }
            true
        });
        if let Some(record) = finished.filter(|_| id.0 >= self.activity.start) {
            self.activity.finished(at_ms, &record);
        }
        if let (true, Some((at, generation)), Some(full)) = (changed, replaced, snapshot) {
            self.dirty.entry(id.0).or_default().spool(at, key, (generation, 0), &full);
            self.spooled += full.len();
        }
    }

    pub fn edit_changes(&mut self, key: &NativeId, changes: Vec<FileChange>) {
        let Some((id, _)) = self.undescribed_edit(key).filter(|_| !changes.is_empty()) else { return };
        let mut described = None;
        self.change(id, |body| {
            let Body::Work(group) = body else { return false };
            let Some(record) = group.operations.iter_mut().rfind(|record| record.key == *key) else { return false };
            Arc::make_mut(record).result.changes = changes;
            described = Some(record.clone());
            true
        });
        if let Some(record) = described.filter(|_| id.0 >= self.activity.start) {
            self.activity.changed(&record);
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
        let id = self.append(at_ms, Body::Approval { answers: None, request, worker, resolution: None });
        self.index.insert(at, id);
        Some(id)
    }

    pub fn approval_resolved(&mut self, approval: ApprovalId, outcome: ApprovalResolution) {
        let Some(id) = self.known(Domain::Approval, approval) else { return };
        self.change(id, |body| match body {
            Body::Approval { resolution, answers, .. } if resolution.is_none() || outcome == ApprovalResolution::Withdrawn => {
                if let Some(reply) = answers.as_mut().filter(|_| outcome == ApprovalResolution::Withdrawn) {
                    Arc::make_mut(reply).delivery = Delivery::Rejected;
                }
                *resolution = Some(outcome);
                true
            }
            _ => false,
        });
    }

    pub fn notice(&mut self, at_ms: i64, severity: Severity, text: String, detail: Option<String>) {
        if severity == Severity::Warning && text == CYBER_WARNING {
            self.cyber_notice(at_ms, severity, detail);
        } else {
            self.append(at_ms, Body::Notice { severity, text, detail });
        }
    }

    pub(crate) fn rejected_cyber(&mut self, at_ms: i64, prompt: Option<BlockId>, detail: &str) {
        self.append(at_ms, Body::Cybersecurity { severity: Severity::Error, text: CYBER_BLOCKED.into(), detail: cyber_details(None, Some(detail)), prompt });
    }

    pub(crate) fn resolve_cyber_warning(&mut self) {
        if let Some(id) = self.activity.cyber.take() {
            self.change(id, |body| {
                let Body::Cybersecurity { severity: severity @ Severity::Warning, text, .. } = body else { return false };
                *severity = Severity::Info;
                *text = CYBER_RESOLVED.into();
                true
            });
        }
    }

    fn cyber_notice(&mut self, at_ms: i64, severity: Severity, detail: Option<String>) -> BlockId {
        let title = if severity == Severity::Error { CYBER_BLOCKED } else { CYBER_WARNING };
        if let Some(id) = self.activity.cyber {
            self.change(id, |body| {
                let Body::Cybersecurity { severity: old, text, detail: previous, .. } = body else { return false };
                if *old == Severity::Error && severity != Severity::Error {
                    return false;
                }
                let merged = cyber_details(previous.as_deref(), detail.as_deref());
                if *old == severity && *previous == merged {
                    return false;
                }
                *old = severity;
                *text = title.into();
                *previous = merged;
                true
            });
            return id;
        }
        let id = self.append(at_ms, Body::Cybersecurity { severity, text: title.into(), detail: cyber_details(None, detail.as_deref()), prompt: self.activity.prompt });
        self.activity.cyber = Some(id);
        id
    }

    pub(crate) fn failure(&mut self, at_ms: i64, errors: &mut Vec<BlockId>, text: String, detail: Option<String>) -> String {
        use crate::failure::{FailureKind, generic};
        if let Some(extra) = text.strip_prefix(CYBER_BLOCKED) {
            let id = self.cyber_notice(at_ms, Severity::Error, cyber_details(detail.as_deref(), Some(extra)));
            if !errors.contains(&id) {
                if errors.len() == 16 {
                    errors.remove(0);
                }
                errors.push(id);
            }
            return CYBER_BLOCKED.into();
        }
        let kind = FailureKind::classify(&text);
        for &id in errors.iter().rev() {
            if self.activity.cyber == Some(id) && generic(&text) {
                return CYBER_BLOCKED.into();
            }
            let Some(Body::Notice { text: old, detail: previous, .. }) = self.block(id).map(|b| &b.body) else { continue };
            let old_kind = FailureKind::classify(old);
            let explains = |cause, fallback, message: &str| match (cause, fallback) {
                (FailureKind::Quota, FailureKind::RateLimit) => true,
                (FailureKind::Region, _) => message.contains("HTTP 403"),
                _ => false,
            };
            let replace = generic(old) && !generic(&text) || explains(kind, old_kind, old);
            let same_cause = matches!(kind, FailureKind::Quota | FailureKind::Region) && kind == old_kind;
            if old != &text && !same_cause && !replace && !generic(&text) && !explains(old_kind, kind, &text) {
                continue;
            }
            let mut message = if replace || (same_cause && !old.contains("HTTP ") && text.contains("HTTP ")) { text.clone() } else { old.clone() };
            for status in ["HTTP 429", "HTTP 403"] {
                if !message.contains("HTTP ") && (old.contains(status) || text.contains(status)) {
                    message = format!("{status}. {message}");
                }
            }
            let detail = detail.or_else(|| previous.clone());
            if &message != old || &detail != previous {
                self.change(id, |body| {
                    *body = Body::Notice { severity: Severity::Error, text: message.clone(), detail };
                    true
                });
            }
            return message;
        }
        if errors.len() == 16 {
            errors.remove(0);
        }
        errors.push(self.append(at_ms, Body::Notice { severity: Severity::Error, text: text.clone(), detail }));
        text
    }

    pub fn boundary(&mut self, at_ms: i64, compacted: bool, automatic: bool) {
        self.append(at_ms, Body::Boundary { compacted, automatic });
    }

    pub fn settle(&mut self, foreground: OperationStatus, background: Option<OperationStatus>) {
        let open: Vec<BlockId> = self.live.values().filter(|block| !block.is_settled()).map(|block| block.id).collect();
        for id in open {
            if self.block(id).is_some_and(|block| matches!(block.body, Body::Assistant { .. })) {
                self.cut.insert(id.0, None);
            }
            self.change(id, |body| settle_body(body, foreground, background));
        }
        while self.cut.len() > CUT_LIMIT {
            self.cut.pop_first();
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
        Body::Approval { answers: Some(reply), .. } if reply.delivery == Delivery::Queued && background.is_some() => {
            Arc::make_mut(reply).delivery = Delivery::Unconfirmed;
            true
        }
        Body::User { delivery: delivery @ (Delivery::Queued | Delivery::Sent), answers, .. } if background.is_some() => {
            if let Some(reply) = answers {
                Arc::make_mut(reply).delivery = Delivery::Unconfirmed;
            }
            *delivery = Delivery::Unconfirmed;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
