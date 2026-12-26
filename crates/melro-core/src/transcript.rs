use crate::command::Attachment;
use crate::event::*;
use crate::ids::NativeId;
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::hash_map::DefaultHasher;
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
    User { key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool, delivery: Delivery },
    Assistant { key: NativeId, text: String, complete: bool },
    Work(WorkGroup),
    Plan { key: NativeId, steps: Vec<PlanStep> },
    Approval { request: ApprovalRequest, resolution: Option<ApprovalResolution> },
    Image { key: NativeId, image: ImageSource, alt: String },
    Notice { severity: Severity, text: String, detail: Option<String> },
    Boundary { compacted: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Sending,
    Accepted,
    Unconfirmed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkGroup {
    pub operations: Vec<OperationRecord>,
    pub reasoning: Vec<Arc<str>>,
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
}

pub const OUTPUT_TAIL_LIMIT: usize = 256 << 10;

impl OutputTail {
    pub fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        if self.text.len() > OUTPUT_TAIL_LIMIT * 2 {
            let mut cut = self.text.len() - OUTPUT_TAIL_LIMIT;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
            self.dropped += cut as u64;
        }
    }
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
        let mut summary = WorkSummary::default();
        let mut edited: Vec<&str> = Vec::new();
        for (index, record) in self.operations.iter().enumerate() {
            let running = record.result.status == OperationStatus::Running && !record.operation.background;
            if running {
                summary.active = Some(index);
            }
            if record.result.status == OperationStatus::Failed {
                summary.failed += 1;
            }
            summary.elapsed_ms += record.result.duration_ms.unwrap_or(0);
            let mut weight = 1;
            if !record.result.changes.is_empty() {
                weight = 0;
                for change in &record.result.changes {
                    summary.added += change.added;
                    summary.removed += change.removed;
                    if !edited.contains(&change.path.as_str()) {
                        edited.push(&change.path);
                        weight += 1;
                    }
                }
            }
            let kind = record.operation.kind;
            match summary.parts.iter().position(|part| part.kind == kind) {
                Some(at) => {
                    let mut part = summary.parts.remove(at);
                    part.count += weight;
                    part.running |= running;
                    summary.parts.push(part);
                }
                None => summary.parts.push(SummaryPart { kind, count: weight.max(1), running }),
            }
        }
        summary
    }

    pub fn is_settled(&self) -> bool {
        self.operations.iter().all(|record| record.result.status != OperationStatus::Running)
    }
}

impl Block {
    pub fn is_settled(&self) -> bool {
        match &self.body {
            Body::Assistant { complete, .. } => *complete,
            Body::Work(group) => group.is_settled(),
            Body::Approval { resolution, .. } => resolution.is_some(),
            Body::User { delivery, .. } => *delivery != Delivery::Sending,
            _ => true,
        }
    }

    fn is_anchor(&self) -> bool {
        !matches!(self.body, Body::Work(_) | Body::Plan { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touched {
    pub blocks: SmallVec<[BlockId; 2]>,
}

impl Touched {
    fn one(id: BlockId) -> Self {
        Self { blocks: SmallVec::from_slice(&[id]) }
    }
}

#[derive(Debug, Default)]
pub struct Transcript {
    base: u32,
    tail: Vec<Block>,
    index: HashMap<u64, BlockId>,
    pending_text: HashMap<u64, String>,
    early: HashMap<u64, OperationResult>,
    turn_plan: Option<BlockId>,
}

const EARLY_LIMIT: usize = 1024;

fn slot(domain: u8, key: &NativeId) -> u64 {
    let mut hasher = DefaultHasher::new();
    (domain, key).hash(&mut hasher);
    hasher.finish()
}

const MESSAGE: u8 = 0;
const OPERATION: u8 = 1;
const APPROVAL: u8 = 2;
const OTHER: u8 = 3;

impl Transcript {
    pub fn resume(next: BlockId, index: impl IntoIterator<Item = (u64, BlockId)>, tail: Vec<Block>) -> Self {
        let base = tail.first().map_or(next.0, |block| block.id.0);
        Self { base, tail, index: index.into_iter().collect(), ..Self::default() }
    }

    pub fn len(&self) -> usize {
        self.base as usize + self.tail.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn tail(&self) -> &[Block] {
        &self.tail
    }

    pub fn first_in_memory(&self) -> BlockId {
        BlockId(self.base)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.tail.get(id.0.checked_sub(self.base)? as usize)
    }

    fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        self.tail.get_mut(id.0.checked_sub(self.base)? as usize)
    }

    pub fn index(&self) -> impl Iterator<Item = (u64, BlockId)> + '_ {
        self.index.iter().map(|(key, id)| (*key, *id))
    }

    pub fn seal(&mut self, keep: usize) -> Vec<Block> {
        let limit = self.tail.len().saturating_sub(keep);
        let settled = self.tail.iter().take(limit).take_while(|block| block.is_settled()).count();
        let sealed: Vec<Block> = self.tail.drain(..settled).collect();
        self.base += sealed.len() as u32;
        sealed
    }

    pub fn restore(&mut self, block: Block) -> bool {
        if block.id.0 + 1 != self.base {
            return false;
        }
        self.base = block.id.0;
        self.tail.insert(0, block);
        true
    }

    fn append(&mut self, at_ms: i64, body: Body) -> BlockId {
        let id = BlockId(self.base + self.tail.len() as u32);
        self.tail.push(Block { id, at_ms, revision: 0, body });
        id
    }

    fn touch(&mut self, id: BlockId) -> Touched {
        if let Some(block) = self.block_mut(id) {
            block.revision = block.revision.wrapping_add(1);
        }
        Touched::one(id)
    }

    fn known(&self, domain: u8, key: &NativeId) -> Option<BlockId> {
        self.index.get(&slot(domain, key)).copied()
    }

    pub fn evicted_owner(&self, event: &AgentEvent) -> Option<BlockId> {
        let id = match event {
            AgentEvent::OperationStarted { key, .. } | AgentEvent::OperationUpdated { key, .. } | AgentEvent::OperationOutput { key, .. } | AgentEvent::OperationFinished { key, .. } => self.known(OPERATION, key),
            AgentEvent::TextFinished { key, .. } | AgentEvent::TextDelta { key, .. } => self.known(MESSAGE, key),
            AgentEvent::ApprovalResolved { id, .. } => self.known(APPROVAL, id),
            _ => None,
        }?;
        (id.0 < self.base).then_some(id)
    }

    pub fn user_message(&mut self, at_ms: i64, key: NativeId, text: Arc<str>, attachments: Vec<Attachment>, steering: bool, delivery: Delivery) -> Touched {
        if let Some(id) = self.known(MESSAGE, &key) {
            return match self.block_mut(id) {
                Some(Block { body: Body::User { delivery: current, .. }, .. }) if *current != delivery && delivery != Delivery::Sending => {
                    *current = delivery;
                    self.touch(id)
                }
                _ => Touched::default(),
            };
        }
        let at = slot(MESSAGE, &key);
        let id = self.append(at_ms, Body::User { key, text, attachments, steering, delivery });
        self.index.insert(at, id);
        Touched::one(id)
    }

    pub fn begin_turn(&mut self) {
        self.turn_plan = None;
    }

    pub fn text_delta(&mut self, at_ms: i64, key: &NativeId, chunk: &str) -> Touched {
        if let Some(id) = self.known(MESSAGE, key) {
            return match self.block_mut(id) {
                Some(Block { body: Body::Assistant { text, complete: false, .. }, .. }) => {
                    text.push_str(chunk);
                    self.touch(id)
                }
                _ => Touched::default(),
            };
        }
        let at = slot(MESSAGE, key);
        let mut text = self.pending_text.remove(&at).unwrap_or_default();
        text.push_str(chunk);
        if text.trim().is_empty() {
            self.pending_text.insert(at, text);
            return Touched::default();
        }
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text, complete: false });
        self.index.insert(at, id);
        Touched::one(id)
    }

    pub fn text_finished(&mut self, at_ms: i64, key: &NativeId, full: &str) -> Touched {
        let at = slot(MESSAGE, key);
        self.pending_text.remove(&at);
        if let Some(id) = self.known(MESSAGE, key) {
            let Some(Block { body: Body::Assistant { text, complete, .. }, .. }) = self.block_mut(id) else { return Touched::default() };
            if *complete && text == full {
                return Touched::default();
            }
            *complete = true;
            if !full.is_empty() && text != full {
                full.clone_into(text);
            }
            text.shrink_to_fit();
            return self.touch(id);
        }
        if full.trim().is_empty() {
            return Touched::default();
        }
        let id = self.append(at_ms, Body::Assistant { key: key.clone(), text: full.to_owned(), complete: true });
        self.index.insert(at, id);
        Touched::one(id)
    }

    fn open_group(&mut self, at_ms: i64) -> BlockId {
        for block in self.tail.iter().rev() {
            if matches!(block.body, Body::Work(_)) {
                return block.id;
            }
            if block.is_anchor() {
                break;
            }
        }
        self.append(at_ms, Body::Work(WorkGroup::default()))
    }

    pub fn reasoning(&mut self, at_ms: i64, key: &NativeId, text: Arc<str>) -> Touched {
        if text.trim().is_empty() || self.known(OTHER, key).is_some() {
            return Touched::default();
        }
        let id = self.open_group(at_ms);
        self.index.insert(slot(OTHER, key), id);
        if let Some(Block { body: Body::Work(group), .. }) = self.block_mut(id) {
            group.reasoning.push(text);
        }
        self.touch(id)
    }

    fn record_mut(&mut self, id: BlockId, key: &NativeId) -> Option<&mut OperationRecord> {
        match &mut self.block_mut(id)?.body {
            Body::Work(group) => group.operations.iter_mut().rev().find(|record| record.key == *key),
            _ => None,
        }
    }

    pub fn operation_started(&mut self, at_ms: i64, key: &NativeId, operation: Operation) -> Touched {
        if let Some(id) = self.known(OPERATION, key) {
            let Some(record) = self.record_mut(id, key) else { return Touched::default() };
            if record.operation == operation {
                return Touched::default();
            }
            record.operation = operation;
            return self.touch(id);
        }
        let at = slot(OPERATION, key);
        let running = OperationResult { status: OperationStatus::Running, exit_code: None, duration_ms: None, output: None, changes: Vec::new(), error: None };
        let result = self.early.remove(&at).unwrap_or(running);
        let id = self.open_group(at_ms);
        if let Some(Block { body: Body::Work(group), .. }) = self.block_mut(id) {
            group.operations.push(OperationRecord { key: key.clone(), operation, started_ms: at_ms, result, output: OutputTail::default() });
        }
        self.index.insert(at, id);
        self.touch(id)
    }

    pub fn operation_output(&mut self, key: &NativeId, chunk: &str) -> Touched {
        let Some(id) = self.known(OPERATION, key) else { return Touched::default() };
        match self.record_mut(id, key) {
            Some(record) if record.result.status == OperationStatus::Running => {
                record.output.push(chunk);
                self.touch(id)
            }
            _ => Touched::default(),
        }
    }

    pub fn operation_finished(&mut self, at_ms: i64, key: &NativeId, mut result: OperationResult) -> Touched {
        let Some(id) = self.known(OPERATION, key) else {
            if self.early.len() < EARLY_LIMIT {
                self.early.insert(slot(OPERATION, key), result);
            }
            return Touched::default();
        };
        let Some(record) = self.record_mut(id, key) else { return Touched::default() };
        if !matches!(record.result.status, OperationStatus::Running | OperationStatus::Unknown) {
            return Touched::default();
        }
        if result.duration_ms.is_none() {
            result.duration_ms = u64::try_from(at_ms - record.started_ms).ok();
        }
        if let Some(output) = result.output.take() {
            record.output = OutputTail::default();
            record.output.push(&output);
        }
        record.result = result;
        self.touch(id)
    }

    pub fn plan(&mut self, at_ms: i64, key: NativeId, steps: Vec<PlanStep>) -> Touched {
        if let Some(id) = self.turn_plan {
            return match self.block_mut(id) {
                Some(Block { body: Body::Plan { steps: current, .. }, .. }) if *current != steps => {
                    *current = steps;
                    self.touch(id)
                }
                _ => Touched::default(),
            };
        }
        if steps.is_empty() {
            return Touched::default();
        }
        let id = self.append(at_ms, Body::Plan { key, steps });
        self.turn_plan = Some(id);
        Touched::one(id)
    }

    pub fn image(&mut self, at_ms: i64, key: NativeId, image: ImageSource, alt: String) -> Touched {
        if self.known(OTHER, &key).is_some() {
            return Touched::default();
        }
        let at = slot(OTHER, &key);
        let id = self.append(at_ms, Body::Image { key, image, alt });
        self.index.insert(at, id);
        Touched::one(id)
    }

    pub fn approval(&mut self, at_ms: i64, request: ApprovalRequest) -> Touched {
        if self.known(APPROVAL, &request.id).is_some() {
            return Touched::default();
        }
        let at = slot(APPROVAL, &request.id);
        let id = self.append(at_ms, Body::Approval { request, resolution: None });
        self.index.insert(at, id);
        Touched::one(id)
    }

    pub fn approval_resolved(&mut self, approval: &NativeId, outcome: ApprovalResolution) -> Touched {
        let Some(id) = self.known(APPROVAL, approval) else { return Touched::default() };
        match self.block_mut(id) {
            Some(Block { body: Body::Approval { resolution: resolution @ None, .. }, .. }) => {
                *resolution = Some(outcome);
                self.touch(id)
            }
            _ => Touched::default(),
        }
    }

    pub fn notice(&mut self, at_ms: i64, severity: Severity, text: String, detail: Option<String>) -> Touched {
        Touched::one(self.append(at_ms, Body::Notice { severity, text, detail }))
    }

    pub fn boundary(&mut self, at_ms: i64, compacted: bool) -> Touched {
        Touched::one(self.append(at_ms, Body::Boundary { compacted }))
    }

    pub fn settle(&mut self, foreground: OperationStatus, background: Option<OperationStatus>) -> Touched {
        let mut touched = Touched::default();
        for block in &mut self.tail {
            let mut changed = false;
            match &mut block.body {
                Body::Assistant { complete, .. } if !*complete => {
                    *complete = true;
                    changed = true;
                }
                Body::Work(group) => {
                    for record in &mut group.operations {
                        let next = if record.operation.background { background } else { Some(foreground) };
                        if let (OperationStatus::Running, Some(next)) = (record.result.status, next) {
                            record.result.status = next;
                            changed = true;
                        }
                    }
                }
                Body::Approval { resolution: resolution @ None, .. } => {
                    *resolution = Some(ApprovalResolution::Withdrawn);
                    changed = true;
                }
                Body::User { delivery: delivery @ Delivery::Sending, .. } if background.is_some() => {
                    *delivery = Delivery::Unconfirmed;
                    changed = true;
                }
                _ => {}
            }
            if changed {
                block.revision = block.revision.wrapping_add(1);
                touched.blocks.push(block.id);
            }
        }
        self.pending_text.clear();
        touched
    }
}

#[cfg(test)]
mod tests;
