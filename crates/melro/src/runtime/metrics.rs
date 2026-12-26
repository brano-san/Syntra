use std::sync::atomic::{AtomicUsize, AtomicBool, Ordering::Relaxed};
use super::storage::Storage;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static PEAKS: [AtomicUsize; 14] = [const { AtomicUsize::new(0) }; 14];
static DELTAS: AtomicUsize = AtomicUsize::new(0);
static ENDED: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicUsize = AtomicUsize::new(0);

pub fn enable() {
    ACTIVE.store(true, Relaxed);
}

pub(super) fn enabled() -> bool {
    ACTIVE.load(Relaxed)
}

pub(super) fn observe(channels: [usize; 4], storage: &Storage, pool: &super::work::Pool) {
    for (counter, value) in PEAKS.iter().zip(channels.into_iter().chain(storage.depths()).chain(pool.depths())) {
        if value > counter.load(Relaxed) {
            counter.fetch_max(value, Relaxed);
        }
    }
}

pub(super) fn event(event: &super::AgentEvent) {
    if enabled() {
        let counter = match event {
            super::AgentEvent::TextDelta { text, .. } if !text.is_empty() => &DELTAS,
            super::AgentEvent::TurnStarted { .. } => &STARTED,
            super::AgentEvent::TurnEnded { .. } => &ENDED,
            _ => return,
        };
        counter.fetch_add(1, Relaxed);
    }
}

pub fn counts() -> (usize, usize, usize) {
    (STARTED.load(Relaxed), DELTAS.load(Relaxed), ENDED.load(Relaxed))
}
pub fn peaks() -> [usize; 14] {
    std::array::from_fn(|i| PEAKS[i].load(Relaxed))
}
