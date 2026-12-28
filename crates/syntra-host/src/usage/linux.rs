use super::*;
use std::fs;
use std::io::Read;

fn parameter(key: i32) -> Option<u64> {
    // SAFETY: sysconf takes a numeric configuration key and no pointers.
    let value = unsafe { libc::sysconf(key) };
    (value > 0).then_some(value as u64)
}

pub fn processors() -> Option<u32> {
    u32::try_from(parameter(libc::_SC_NPROCESSORS_ONLN)?).ok()
}

pub fn current() -> Option<Counters> {
    Some(read(std::process::id())?.1)
}

fn read(pid: u32) -> Option<(u32, Counters)> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let tail = bytes.rsplit(|&b| b == b')').next()?;
    let mut fields = std::str::from_utf8(tail).ok()?.split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    let parent = fields.next()?.parse().ok()?;
    let user: u64 = fields.nth(9)?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    let started = fields.nth(6)?.parse().ok()?;
    let pages: u64 = fields.nth(1)?.parse().ok()?;
    let cpu_ns = (u128::from(user.checked_add(system)?) * 1_000_000_000 / u128::from(parameter(libc::_SC_CLK_TCK)?)) as u64;
    let resident = pages.checked_mul(parameter(libc::_SC_PAGESIZE)?);
    Some((parent, Counters { pid, started, cpu_ns, resident }))
}

pub(super) struct Root {
    pid: u32,
    started: u64,
}

impl Root {
    pub fn new(tree: &Tree) -> Option<Self> {
        let pid = tree.child.id();
        Some(Self { pid, started: read(pid)?.1.started })
    }

    pub fn collect(&self, process: ProcessId, sample: &mut Sample<'_>) -> Option<()> {
        let (owner, reaper) = read(self.pid)?;
        if owner != std::process::id() || reaper.started != self.started {
            return None;
        }
        let base = sample.snapshot.members.len();
        let mut pending = vec![reaper];
        let mut children = String::new();
        while let Some(parent) = pending.pop() {
            if !sample.available() || !sample.add(process, parent) {
                continue;
            }
            let Ok(tasks) = fs::read_dir(format!("/proc/{}/task", parent.pid)) else {
                sample.snapshot.partial = true;
                continue;
            };
            let before = pending.len();
            for task in tasks {
                if !sample.available() {
                    break;
                }
                children.clear();
                let result = task.and_then(|t| fs::File::open(t.path().join("children"))).and_then(|f| f.take(32768).read_to_string(&mut children));
                if !matches!(result, Ok(n) if n < 32768) {
                    sample.snapshot.partial = true;
                    continue;
                }
                for pid in children.split_ascii_whitespace().filter_map(|s| s.parse().ok()) {
                    if pending.len() >= LIMIT || !sample.available() {
                        sample.snapshot.partial = true;
                        break;
                    }
                    match read(pid) {
                        Some((ppid, child)) if ppid == parent.pid && child.started >= parent.started => pending.push(child),
                        _ => sample.snapshot.partial = true,
                    }
                }
            }
            if pending.len() != before && read(parent.pid).is_none_or(|(_, end)| end.started != parent.started) {
                pending.truncate(before);
                sample.snapshot.partial = true;
            }
        }
        if read(self.pid).is_none_or(|(_, end)| end.started != self.started) {
            sample.snapshot.members.truncate(base);
            return None;
        }
        Some(())
    }
}
