use crate::process::Tree;
use crate::proto::ProcessId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(unix)]
#[path = "usage/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "usage/windows.rs"]
mod platform;
pub use platform::{current, processors};

const LIMIT: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub pid: u32,
    pub started: u64,
    pub cpu_ns: u64,
    pub resident: Option<u64>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub helper: Option<Counters>,
    pub members: Vec<(ProcessId, Counters)>,
    pub partial: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Registry(Arc<Mutex<BTreeMap<ProcessId, Arc<platform::Root>>>>);

pub(crate) struct Registration {
    registry: Registry,
    process: ProcessId,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.registry.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.process);
    }
}

impl Registry {
    pub fn register(&self, process: ProcessId, tree: &Tree) -> Option<Registration> {
        let root = platform::Root::new(tree)?;
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(process, Arc::new(root));
        Some(Registration { registry: self.clone(), process })
    }

    pub fn snapshot(&self, stop: &AtomicBool) -> Snapshot {
        let roots = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut sample = Sample { snapshot: Snapshot::default(), seen: HashSet::new(), deadline: Instant::now() + Duration::from_millis(40), stop };
        #[cfg(unix)]
        {
            sample.snapshot.helper = current();
            sample.snapshot.partial = sample.snapshot.helper.is_none();
        }
        for (process, root) in roots {
            if !sample.available() {
                break;
            }
            if root.collect(process, &mut sample).is_none() {
                sample.snapshot.partial = true;
            }
        }
        sample.snapshot
    }
}

struct Sample<'a> {
    snapshot: Snapshot,
    seen: HashSet<u32>,
    deadline: Instant,
    stop: &'a AtomicBool,
}

impl Sample<'_> {
    fn available(&mut self) -> bool {
        if self.seen.len() >= LIMIT || self.stop.load(Ordering::Relaxed) || Instant::now() >= self.deadline {
            self.snapshot.partial = true;
            return false;
        }
        true
    }

    fn add(&mut self, process: ProcessId, counters: Counters) -> bool {
        if !self.seen.insert(counters.pid) {
            return false;
        }
        self.snapshot.partial |= counters.resident.is_none();
        self.snapshot.members.push((process, counters));
        true
    }
}
