use super::*;
use std::collections::BTreeMap;

pub(super) const LINE_LIMIT: usize = 32 << 20;
const POOL_LIMIT: usize = 64 << 20;
const GROWTH: usize = 4 << 20;

#[derive(Default)]
struct LineAssembler {
    bytes: Vec<u8>,
    failed: bool,
    stderr: VecDeque<u8>,
}

#[derive(Default)]
pub(super) struct Lines {
    pipes: BTreeMap<ProcessId, LineAssembler>,
    pub(super) used: usize,
}

impl Lines {
    pub fn open(&mut self, process: ProcessId) {
        self.pipes.entry(process).or_default();
    }

    fn trim(&mut self) {
        for line in self.pipes.values_mut() {
            let before = line.bytes.capacity();
            line.bytes.shrink_to_fit();
            self.used -= before - line.bytes.capacity();
        }
    }

    fn reject(&mut self, process: ProcessId, shared: bool, emit: &mut impl FnMut(HostEvent)) {
        if let Some(line) = self.pipes.get_mut(&process) {
            self.used -= line.bytes.capacity();
            line.bytes = Vec::new();
            line.failed = true;
            emit(HostEvent::LineTooLong { process, shared });
        }
    }

    pub fn output(&mut self, process: ProcessId, pipe: Pipe, bytes: &[u8], mut emit: impl FnMut(HostEvent)) {
        let Some(line) = self.pipes.get_mut(&process) else { return };
        if pipe == Pipe::Stderr {
            let size = STDERR_WINDOW as usize;
            let part = &bytes[bytes.len().saturating_sub(size)..];
            line.stderr.drain(..(line.stderr.len() + part.len()).saturating_sub(size));
            line.stderr.extend(part);
            return;
        }
        if line.failed {
            return;
        }
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', bytes).chain([bytes.len()]) {
            if start >= bytes.len() {
                break;
            }
            let fragment = &bytes[start..end];
            let final_part = end < bytes.len();
            start = end + 1;
            let line = &self.pipes[&process].bytes;
            let len = line.len() + fragment.len();
            if len > LINE_LIMIT {
                self.reject(process, false, &mut emit);
                return;
            }
            let mut extra = len.saturating_sub(line.capacity());
            if self.used + extra > POOL_LIMIT {
                self.trim();
                extra = len.saturating_sub(self.pipes[&process].bytes.capacity());
            }
            while self.used + extra > POOL_LIMIT {
                let Some((&largest, _)) = self.pipes.iter().max_by_key(|(_, p)| p.bytes.len()) else { return };
                self.reject(largest, true, &mut emit);
                if largest == process {
                    return;
                }
            }
            let Some(line) = self.pipes.get_mut(&process) else { return };
            let before = line.bytes.capacity();
            if extra > 0 {
                let free = POOL_LIMIT - self.used;
                let spare = before.min(GROWTH).min(free / 8);
                let capacity = if final_part { len } else { len.next_multiple_of(4096).max(before + spare).min(before + free) };
                line.bytes.reserve_exact(capacity - line.bytes.len());
            }
            line.bytes.extend_from_slice(fragment);
            self.used += line.bytes.capacity() - before;
            if final_part {
                self.used -= line.bytes.capacity();
                let mut bytes = std::mem::take(&mut line.bytes);
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                emit(HostEvent::Line { process, bytes });
            }
        }
    }
    pub fn finish(&mut self, process: ProcessId, cut: bool, emit: impl FnOnce(HostEvent)) -> Vec<u8> {
        let Some(line) = self.pipes.remove(&process) else { return Vec::new() };
        self.used -= line.bytes.capacity();
        if !line.bytes.is_empty() && !cut {
            emit(HostEvent::Line { process, bytes: line.bytes });
        }
        line.stderr.into()
    }
}
