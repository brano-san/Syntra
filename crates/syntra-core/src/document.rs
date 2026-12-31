use crate::ids::NativeId;
use crate::transcript::{Block, BlockId, BlockKind, Body, Delivery, Patch};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockMeta {
    pub kind: BlockKind,
    pub bytes: u32,
    pub lines: u32,
}

impl BlockMeta {
    pub fn of(block: &Block) -> Self {
        let text = match &block.body {
            Body::User { text, .. } => text,
            Body::Assistant { text, .. } => text.as_str(),
            Body::Notice { text, .. } | Body::Cybersecurity { text, .. } => text,
            Body::Plan { steps, proposal, .. } => {
                let proposed = proposal.as_deref().unwrap_or_default();
                let bytes = steps.iter().map(|step| step.text.len()).sum::<usize>() + proposed.len();
                return Self { kind: BlockKind::Plan, bytes: clamp(bytes), lines: clamp(steps.len() + line_count(proposed)) };
            }
            Body::Work(group) => return Self { kind: BlockKind::Work, bytes: 0, lines: clamp(group.operations.len()) },
            Body::Approval { .. } | Body::Image { .. } | Body::Boundary { .. } => "",
        };
        Self { kind: block.kind(), bytes: clamp(text.len()), lines: clamp(line_count(text)) }
    }
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.bytes().filter(|byte| *byte == b'\n').count() + 1
    }
}

fn clamp(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn reserve_index<T>(index: &mut Vec<T>, additional: usize) {
    if index.len() >= 1024 && additional > index.capacity() - index.len() {
        index.reserve_exact(additional.max(index.len() / 16));
    }
}

#[derive(Debug, Default)]
pub struct Document {
    metas: Vec<BlockMeta>,
    prompts: Vec<BlockId>,
    loaded: HashMap<u32, Loaded>,
    required: HashMap<u32, u32>,
    output: HashMap<u32, PendingOutput>,
    replies: HashMap<BlockId, (BlockId, usize)>,
    bytes: usize,
    clock: u64,
}

#[derive(Debug, Default)]
struct PendingOutput {
    operations: HashMap<u32, RequiredOutput>,
    stale_reads: u8,
    refresh: Option<Instant>,
}

#[derive(Debug)]
struct RequiredOutput {
    operation: NativeId,
    generation: u32,
    end: u64,
}

#[derive(Debug)]
struct Loaded {
    block: Arc<Block>,
    weight: usize,
    used: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Nothing,
    Appended(BlockId),
    Changed(BlockId),
    Grown { block: BlockId, from: u64 },
    Output { block: BlockId, index: u32 },
    Missing(BlockId),
}

impl Document {
    pub fn new(metas: Vec<BlockMeta>) -> Self {
        let count = metas.iter().filter(|m| m.kind == BlockKind::User).count();
        let mut prompts = Vec::with_capacity(count);
        prompts.extend(metas.iter().enumerate().filter(|(_, meta)| meta.kind == BlockKind::User).map(|(i, _)| BlockId(i as u32)));
        Self { metas, prompts, ..Self::default() }
    }

    pub fn prompts(&self) -> &[BlockId] {
        &self.prompts
    }

    fn set_meta(&mut self, id: BlockId, meta: BlockMeta) {
        let i = id.0 as usize;
        let user = meta.kind == BlockKind::User;
        if i >= self.metas.len() {
            let added = i + 1 - self.metas.len();
            reserve_index(&mut self.metas, added);
            if user {
                reserve_index(&mut self.prompts, added);
                self.prompts.extend((self.metas.len()..=i).map(|n| BlockId(n as u32)));
            }
            self.metas.resize(i + 1, meta);
        } else {
            if (self.metas[i].kind == BlockKind::User) != user {
                let at = self.prompts.partition_point(|p| *p < id);
                if user {
                    reserve_index(&mut self.prompts, 1);
                    self.prompts.insert(at, id);
                } else {
                    self.prompts.remove(at);
                }
            }
            self.metas[i] = meta;
        }
    }

    pub fn len(&self) -> usize {
        self.metas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.metas.is_empty()
    }

    pub fn metas(&self) -> &[BlockMeta] {
        &self.metas
    }

    pub fn loaded_bytes(&self) -> usize {
        self.bytes
    }

    pub fn loaded_blocks(&self) -> impl Iterator<Item = &Block> {
        self.loaded.values().map(|loaded| loaded.block.as_ref())
    }

    pub fn block(&self, id: BlockId) -> Option<&Arc<Block>> {
        self.loaded.get(&id.0).map(|loaded| &loaded.block)
    }

    pub fn supply(&mut self, blocks: impl IntoIterator<Item = Arc<Block>>) -> bool {
        let mut current = true;
        for block in blocks {
            let id = block.id.0;
            let required = self.required.get(&id).copied().unwrap_or(0);
            if block.revision < required {
                current = false;
                continue;
            }
            if !self.includes_output(&block) {
                current = false;
                self.preview_output(block);
                continue;
            }
            let newer = self.block(block.id).is_some_and(|known| known.revision > block.revision || known.revision == block.revision && !self.output.contains_key(&id));
            if !newer && (id as usize) < self.metas.len() {
                self.set_meta(block.id, BlockMeta::of(&block));
                self.insert(block);
            }
        }
        current
    }

    pub fn answered_question(&self, source: BlockId) -> Option<&crate::records::QuestionPair> {
        let &(block, index) = self.replies.get(&source)?;
        let Body::User { answers: Some(reply), .. } = &self.block(block)?.body else { return None };
        reply.pairs.get(index).filter(|p| p.source == source)
    }

    fn includes_output(&self, block: &Block) -> bool {
        let Some(required) = self.output.get(&block.id.0) else { return true };
        let Body::Work(group) = &block.body else { return false };
        required.operations.iter().all(|(&index, need)| group.operations.get(index as usize).is_some_and(|record| record.key == need.operation && (record.output.generation, record.output.end()) >= (need.generation, need.end)))
    }

    pub fn output_refresh(&self, id: BlockId) -> Option<Instant> {
        self.output.get(&id.0)?.refresh
    }

    fn preview_output(&mut self, block: Arc<Block>) {
        let id = block.id.0;
        let Some(pending) = self.output.get_mut(&id) else { return };
        pending.stale_reads = pending.stale_reads.saturating_add(1);
        if pending.stale_reads < 3 || id as usize >= self.metas.len() {
            return;
        }
        pending.refresh = Some(Instant::now() + Duration::from_millis(100));
        let Body::Work(group) = &block.body else { return };
        if !pending.operations.iter().all(|(&index, need)| group.operations.get(index as usize).is_some_and(|record| record.key == need.operation && record.output.generation >= need.generation)) {
            return;
        }
        if let Some(known) = self.block(block.id) {
            let Body::Work(previous) = &known.body else { return };
            if known.revision > block.revision || previous.operations.iter().enumerate().any(|(i, old)| group.operations.get(i).is_none_or(|new| old.key != new.key || (old.output.generation, old.output.end()) > (new.output.generation, new.output.end()))) {
                return;
            }
        }
        self.set_meta(block.id, BlockMeta::of(&block));
        self.required.insert(id, block.revision);
        self.cache(block);
    }

    fn missing_output(&mut self, block: BlockId, index: u32, operation: NativeId, generation: u32, end: u64) -> Applied {
        if let Some(known) = self.block(block).filter(|_| !self.output.contains_key(&block.0)) {
            self.required.insert(block.0, known.revision);
            self.forget(block);
        }
        let outputs = &mut self.output.entry(block.0).or_default().operations;
        if outputs.get(&index).is_none_or(|old| (old.generation, old.end) < (generation, end)) {
            outputs.insert(index, RequiredOutput { operation, generation, end });
        }
        Applied::Missing(block)
    }

    fn insert(&mut self, block: Arc<Block>) {
        self.required.remove(&block.id.0);
        self.output.remove(&block.id.0);
        self.cache(block);
    }

    fn index_answers(&mut self, block: &Block) {
        if let Body::User { answers: Some(reply), delivery: Delivery::Accepted, .. } = &block.body {
            for (index, pair) in reply.pairs.iter().enumerate() {
                if pair.source < block.id {
                    self.replies.insert(pair.source, (block.id, index));
                }
            }
        }
    }

    fn cache(&mut self, block: Arc<Block>) {
        self.index_answers(&block);
        let weight = block.weight();
        self.clock += 1;
        let id = block.id.0;
        if let Some(before) = self.loaded.insert(id, Loaded { block, weight, used: self.clock }) {
            self.bytes -= before.weight;
        }
        self.bytes += weight;
    }

    fn known_revision(&self, id: BlockId) -> Option<u32> {
        self.block(id).map(|block| block.revision).or_else(|| self.required.get(&id.0).copied())
    }

    pub fn apply(&mut self, patch: Patch) -> Applied {
        match patch {
            Patch::Put { block, meta } => {
                let id = block.id;
                let at = id.0 as usize;
                if self.known_revision(id).is_some_and(|known| known > block.revision) || !self.includes_output(&block) {
                    return Applied::Nothing;
                }
                let grown = at >= self.metas.len();
                self.set_meta(id, meta);
                self.insert(block);
                if grown {
                    Applied::Appended(id)
                } else {
                    Applied::Changed(id)
                }
            }
            Patch::ConfirmDelivery { block: id, revision, key } => {
                if self.known_revision(id).is_some_and(|known| known >= revision) {
                    return Applied::Nothing;
                }
                if let Some(loaded) = self.loaded.get_mut(&id.0) {
                    let block = Arc::make_mut(&mut loaded.block);
                    if block.body.confirm_delivery(&key) {
                        block.revision = revision;
                        let block = loaded.block.clone();
                        self.index_answers(&block);
                        return Applied::Changed(id);
                    }
                    self.forget(id);
                }
                self.required.insert(id.0, revision);
                Applied::Missing(id)
            }
            Patch::FinishReply { block: id, revision, duration, summary } => {
                if self.known_revision(id).is_some_and(|known| known >= revision) {
                    return Applied::Nothing;
                }
                let Some(loaded) = self.loaded.get_mut(&id.0) else {
                    self.required.insert(id.0, revision);
                    return Applied::Missing(id);
                };
                let block = Arc::make_mut(&mut loaded.block);
                let Body::Assistant { complete: true, duration_ms, summary: slot, .. } = &mut block.body else {
                    self.forget(id);
                    self.required.insert(id.0, revision);
                    return Applied::Missing(id);
                };
                *duration_ms = Some(duration);
                *slot = Some(summary);
                block.revision = revision;
                let weight = block.weight();
                self.bytes = self.bytes - loaded.weight + weight;
                loaded.weight = weight;
                Applied::Changed(id)
            }
            Patch::AppendText { block, revision, at, text, lines } => self.append_text(block, revision, at, &text, lines),
            Patch::Output { block, index, operation, generation, at, text } => {
                let end = at + text.len() as u64;
                if self.output.contains_key(&block.0) {
                    return self.missing_output(block, index, operation, generation, end);
                }
                let Some(loaded) = self.loaded.get_mut(&block.0) else {
                    return self.missing_output(block, index, operation, generation, end);
                };
                let Body::Work(group) = &mut Arc::make_mut(&mut loaded.block).body else { return Applied::Nothing };
                let Some(record) = group.operations.get_mut(index as usize) else {
                    return self.missing_output(block, index, operation, generation, end);
                };
                let output = &record.output;
                if record.key != operation || (generation, end) <= (output.generation, output.end()) {
                    return Applied::Nothing;
                }
                let output = &mut Arc::make_mut(record).output;
                let before = output.text.capacity();
                if !output.receive(generation, at, &text) {
                    return self.missing_output(block, index, operation, generation, end);
                }
                let after = output.text.capacity();
                loaded.weight = loaded.weight + after - before;
                self.bytes = self.bytes + after - before;
                Applied::Output { block, index }
            }
        }
    }

    fn append_text(&mut self, id: BlockId, revision: u32, at: u64, added: &str, lines: u32) -> Applied {
        if self.known_revision(id).is_some_and(|known| known >= revision) {
            return Applied::Nothing;
        }
        if let Some(meta) = self.metas.get_mut(id.0 as usize) {
            meta.bytes = clamp(at as usize + added.len());
            meta.lines = meta.lines.max(1) + lines;
        }
        if let Some(loaded) = self.loaded.get_mut(&id.0) {
            let block = Arc::make_mut(&mut loaded.block);
            if let Body::Assistant { text, .. } = &mut block.body {
                if text.len() as u64 == at {
                    let before = text.capacity();
                    text.push_str(added);
                    block.revision = revision;
                    let after = text.capacity();
                    loaded.weight = loaded.weight + after - before.min(loaded.weight);
                    self.bytes = self.bytes + after - before.min(self.bytes);
                    return Applied::Grown { block: id, from: at };
                }
            }
            self.forget(id);
        }
        self.required.insert(id.0, revision);
        Applied::Missing(id)
    }

    pub fn missing(&self, range: Range<u32>) -> Option<Range<u32>> {
        let end = range.end.min(clamp(self.metas.len()));
        let missing = |id: &u32| !self.loaded.contains_key(id) || self.output.contains_key(id);
        let first = (range.start..end).find(missing)?;
        let last = (first..end).rev().find(missing)?;
        Some(first..last + 1)
    }

    pub fn touch(&mut self, range: Range<u32>) {
        self.clock += 1;
        for id in range {
            if let Some(loaded) = self.loaded.get_mut(&id) {
                loaded.used = self.clock;
            }
        }
    }

    pub fn shed(&mut self, budget: usize, keep: Range<u32>) {
        if self.bytes <= budget {
            return;
        }
        let mut order: Vec<(u64, u32)> = self.loaded.iter().filter(|(id, _)| !keep.contains(id)).map(|(id, loaded)| (loaded.used, *id)).collect();
        order.sort_unstable();
        for (_, id) in order {
            if self.bytes <= budget {
                break;
            }
            if let Some(loaded) = self.loaded.get(&id) {
                self.required.insert(id, loaded.block.revision);
            }
            self.forget(BlockId(id));
        }
        self.loaded.shrink_to(self.loaded.len() * 2);
    }

    fn forget(&mut self, id: BlockId) {
        if let Some(gone) = self.loaded.remove(&id.0) {
            self.bytes -= gone.weight;
            if let Body::User { answers: Some(reply), .. } = &gone.block.body {
                for pair in &reply.pairs {
                    if self.replies.get(&pair.source).is_some_and(|(owner, _)| *owner == id) {
                        self.replies.remove(&pair.source);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
