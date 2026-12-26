use crate::transcript::{Block, BlockId, BlockKind, Body, Patch};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;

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
            Body::Notice { text, .. } => text,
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

#[derive(Debug, Default)]
pub struct Document {
    metas: Vec<BlockMeta>,
    loaded: HashMap<u32, Loaded>,
    bytes: usize,
    clock: u64,
}

#[derive(Debug)]
struct Loaded {
    block: Arc<Block>,
    weight: usize,
    used: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Appended(BlockId),
    Changed(BlockId),
    Grown { block: BlockId, from: u64 },
    Output { block: BlockId, operation: u32 },
    Missing(BlockId),
}

impl Document {
    pub fn new(metas: Vec<BlockMeta>) -> Self {
        Self { metas, ..Self::default() }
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

    pub fn block(&self, id: BlockId) -> Option<&Arc<Block>> {
        self.loaded.get(&id.0).map(|loaded| &loaded.block)
    }

    pub fn supply(&mut self, blocks: impl IntoIterator<Item = Arc<Block>>) {
        for block in blocks {
            let newer = self.block(block.id).is_some_and(|known| known.revision >= block.revision);
            if !newer && (block.id.0 as usize) < self.metas.len() {
                self.insert(block);
            }
        }
    }

    fn insert(&mut self, block: Arc<Block>) {
        let weight = block.weight();
        self.clock += 1;
        let id = block.id.0;
        if let Some(before) = self.loaded.insert(id, Loaded { block, weight, used: self.clock }) {
            self.bytes -= before.weight;
        }
        self.bytes += weight;
    }

    pub fn apply(&mut self, patch: Patch) -> Applied {
        let id = patch.block();
        match patch {
            Patch::Put(block) => {
                let at = id.0 as usize;
                let meta = BlockMeta::of(&block);
                let grown = at >= self.metas.len();
                if grown {
                    self.metas.resize(at + 1, meta);
                }
                self.metas[at] = meta;
                self.insert(block);
                if grown {
                    Applied::Appended(id)
                } else {
                    Applied::Changed(id)
                }
            }
            Patch::AppendText { revision, at, text, .. } => {
                let Some(loaded) = self.loaded.get_mut(&id.0) else { return Applied::Missing(id) };
                let block = Arc::make_mut(&mut loaded.block);
                let Body::Assistant { text: current, .. } = &mut block.body else { return Applied::Missing(id) };
                if current.len() as u64 != at {
                    self.forget(id);
                    return Applied::Missing(id);
                }
                current.push_str(&text);
                block.revision = revision;
                loaded.weight += text.len();
                self.bytes += text.len();
                if let Some(meta) = self.metas.get_mut(id.0 as usize) {
                    meta.lines += clamp(text.bytes().filter(|byte| *byte == b'\n').count());
                    meta.bytes = meta.bytes.saturating_add(clamp(text.len()));
                }
                Applied::Grown { block: id, from: at }
            }
            Patch::AppendOutput { revision, operation, at, text, .. } => {
                let Some(loaded) = self.loaded.get_mut(&id.0) else { return Applied::Missing(id) };
                let block = Arc::make_mut(&mut loaded.block);
                let Body::Work(group) = &mut block.body else { return Applied::Missing(id) };
                let Some(record) = group.operations.get_mut(operation as usize) else { return Applied::Missing(id) };
                let output = &mut Arc::make_mut(record).output;
                let before = output.text.len();
                output.append_at(at, &text);
                block.revision = revision;
                loaded.weight = loaded.weight + output.text.len() - before.min(loaded.weight);
                self.bytes = self.bytes + output.text.len() - before.min(self.bytes);
                Applied::Output { block: id, operation }
            }
        }
    }

    pub fn missing(&self, range: Range<u32>) -> Option<Range<u32>> {
        let end = range.end.min(clamp(self.metas.len()));
        let first = (range.start..end).find(|id| !self.loaded.contains_key(id))?;
        let last = (first..end).rev().find(|id| !self.loaded.contains_key(id))?;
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
            self.forget(BlockId(id));
        }
        self.loaded.shrink_to(self.loaded.len() * 2);
    }

    fn forget(&mut self, id: BlockId) {
        if let Some(gone) = self.loaded.remove(&id.0) {
            self.bytes -= gone.weight;
        }
    }
}

#[cfg(test)]
mod tests;
