use crate::render::{DrawList, Rect};
use hashbrown::HashMap;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct TextureId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureError {
    InvalidDimensions,
    Budget,
    InUse,
    Exhausted,
}

pub struct Upload {
    pub id: TextureId,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

struct Entry {
    id: TextureId,
    stamp: u64,
    bytes: usize,
    pending: Option<Upload>,
}

pub struct TexturePool {
    entries: HashMap<u64, Entry>,
    order: BTreeSet<(u64, u64)>,
    pending: BTreeSet<u64>,
    evicted: Vec<TextureId>,
    missing: Vec<u64>,
    serial: u32,
    stamp: u64,
    pinned: BTreeSet<u64>,
    first_visible_stamp: u64,
    pinned_bytes: usize,
    budget: usize,
    used: usize,
}

impl Default for TexturePool {
    fn default() -> Self {
        Self::new(96 << 20)
    }
}

impl TexturePool {
    pub fn new(budget: usize) -> Self {
        Self { entries: HashMap::new(), order: BTreeSet::new(), pending: BTreeSet::new(), evicted: Vec::new(), missing: Vec::new(), serial: 0, stamp: 0, pinned: BTreeSet::new(), first_visible_stamp: 1, pinned_bytes: 0, budget, used: 0 }
    }

    pub fn bytes(&self) -> usize {
        self.used
    }

    pub fn has_changes(&self) -> bool {
        !self.pending.is_empty() || !self.evicted.is_empty()
    }

    pub fn get(&self, key: u64) -> Option<TextureId> {
        self.entries.get(&key).map(|e| e.id)
    }

    pub fn visible_keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.pinned.iter().copied()
    }

    pub fn begin_frame(&mut self) {
        self.first_visible_stamp = self.stamp + 1;
        self.pinned_bytes = 0;
        while let Some(key) = self.pinned.pop_first() {
            let stamp = self.entries[&key].stamp;
            self.first_visible_stamp = self.first_visible_stamp.min(stamp);
            self.order.insert((stamp, key));
        }
        self.trim(0);
    }

    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        self.trim(0);
    }

    pub fn release(&mut self, key: u64) {
        if !self.pinned.contains(&key) {
            self.remove(key);
        }
    }

    fn remove(&mut self, key: u64) {
        if let Some(e) = self.entries.remove(&key) {
            self.used -= e.bytes;
            self.order.remove(&(e.stamp, key));
            if !self.pending.remove(&key) {
                self.evicted.push(e.id);
            }
        }
    }

    fn trim(&mut self, needed: usize) {
        while self.used > self.budget.saturating_sub(needed) {
            let Some(&(_, key)) = self.order.first() else { break };
            self.remove(key);
        }
    }

    pub fn insert_preview(&mut self, key: u64, w: u32, h: u32, rgba: Vec<u8>) -> Result<TextureId, TextureError> {
        let mut available = self.budget.saturating_sub(self.used) + self.entries.get(&key).map_or(0, |entry| entry.bytes);
        if available < rgba.len() {
            for &(stamp, candidate) in &self.order {
                if stamp >= self.first_visible_stamp {
                    break;
                }
                if candidate != key {
                    available += self.entries[&candidate].bytes;
                    if available >= rgba.len() {
                        break;
                    }
                }
            }
            if available < rgba.len() {
                return Err(TextureError::Budget);
            }
        }
        self.insert(key, w, h, rgba)
    }

    pub fn insert(&mut self, key: u64, w: u32, h: u32, rgba: Vec<u8>) -> Result<TextureId, TextureError> {
        let bytes = rgba.len();
        if bytes == 0 || (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)) != Some(bytes) {
            return Err(TextureError::InvalidDimensions);
        }
        if self.pinned.contains(&key) {
            return Err(TextureError::InUse);
        }
        if bytes > self.budget.saturating_sub(self.pinned_bytes) {
            return Err(TextureError::Budget);
        }
        let id = TextureId(self.serial.checked_add(1).ok_or(TextureError::Exhausted)?);
        self.remove(key);
        self.trim(bytes);
        self.serial = id.0;
        self.stamp += 1;
        self.used += bytes;
        self.order.insert((self.stamp, key));
        self.pending.insert(key);
        self.entries.insert(key, Entry { id, stamp: self.stamp, bytes, pending: Some(Upload { id, w, h, rgba }) });
        Ok(id)
    }

    pub fn touch(&mut self, key: u64) -> Option<TextureId> {
        let e = self.entries.get_mut(&key)?;
        self.order.remove(&(e.stamp, key));
        self.stamp += 1;
        e.stamp = self.stamp;
        if self.pinned.insert(key) {
            self.pinned_bytes += e.bytes;
        }
        Some(e.id)
    }

    pub fn draw(&mut self, dl: &mut DrawList, key: u64, r: Rect, alpha: u8) -> bool {
        let Some(id) = self.touch(key) else {
            return false;
        };
        dl.texture(r, id, alpha);
        true
    }

    pub fn evictions(&mut self) -> impl Iterator<Item = TextureId> + '_ {
        self.evicted.drain(..)
    }

    pub fn upload<E>(&mut self, mut consume: impl FnMut(&Upload) -> Result<(), E>) -> Result<(), E> {
        while let Some(&key) = self.pending.first() {
            if let Some(e) = self.entries.get_mut(&key) {
                if let Some(u) = &e.pending {
                    consume(u)?;
                }
                e.pending = None;
            }
            self.pending.remove(&key);
        }
        Ok(())
    }

    pub fn device_lost(&mut self) -> &[u64] {
        self.missing.clear();
        self.missing.extend(self.entries.keys().copied());
        self.entries.clear();
        self.pending.clear();
        self.order.clear();
        self.pinned.clear();
        self.pinned_bytes = 0;
        self.evicted.clear();
        self.used = 0;
        &self.missing
    }

    pub fn miss(&mut self, key: u64) {
        if !self.missing.contains(&key) {
            self.missing.push(key);
        }
    }

    pub fn take_missing(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.missing)
    }
}
