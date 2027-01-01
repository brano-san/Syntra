use super::*;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

const ENTRIES: usize = 32;
const OUTPUT: usize = 64 << 10;
const FRESH: Duration = Duration::from_secs(600);

static DESCRIBED: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
}

struct Entry {
    exe: String,
    args: &'static [&'static str],
    stamp: Stamp,
    at: Instant,
    capture: Capture,
}

impl Stamp {
    fn of(exe: &str) -> Option<Self> {
        let mut magic = [0; 2];
        std::fs::File::open(exe).and_then(|mut file| file.read_exact(&mut magic)).ok()?;
        if magic == *b"#!" {
            return None;
        }
        let info = std::fs::metadata(exe).ok()?;
        Some(Self { size: info.len(), modified: info.modified().ok()? })
    }
}

fn recall(entries: &mut Vec<Entry>, exe: &str, args: &[&str], stamp: Stamp) -> Option<Capture> {
    entries.retain(|entry| entry.at.elapsed() < FRESH && (entry.exe != exe || entry.stamp == stamp));
    entries.iter().find(|entry| entry.exe == exe && entry.args == args).map(|entry| entry.capture.clone())
}

fn remember(entries: &mut Vec<Entry>, entry: Entry) {
    if entry.capture.code != Some(0) || entry.capture.output.len() + entry.capture.error.len() > OUTPUT {
        return;
    }
    entries.retain(|old| old.exe != entry.exe || old.args != entry.args);
    if entries.len() >= ENTRIES {
        entries.remove(0);
    }
    entries.push(entry);
}

pub(super) fn describe(exe: &str, launch: &Launch, args: &'static [&'static str], timeout: Duration, stop: &AtomicBool, isolated: bool) -> Result<Capture, HostError> {
    let stamp = Stamp::of(exe);
    if let Some(known) = stamp.and_then(|stamp| recall(&mut DESCRIBED.lock().unwrap_or_else(PoisonError::into_inner), exe, args, stamp)) {
        return Ok(known);
    }
    let capture = capture(exe, launch, args, timeout, stop, isolated)?;
    if let Some(stamp) = stamp {
        remember(&mut DESCRIBED.lock().unwrap_or_else(PoisonError::into_inner), Entry { exe: exe.into(), args, stamp, at: Instant::now(), capture: capture.clone() });
    }
    Ok(capture)
}

#[cfg(test)]
mod tests;
