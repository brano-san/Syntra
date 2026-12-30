use super::*;
use std::collections::VecDeque;
use std::io::{self, Write, BufWriter};
use std::fs::{self, File};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 24576;
const WINDOW: u64 = 15_000_000;
const AFTER: Duration = Duration::from_secs(3);
const MAX_FILES: usize = 5;

#[derive(Default)]
struct Ring {
    entries: VecDeque<Entry>,
    discarded: u64,
}

impl Ring {
    fn add(&mut self, entry: Entry) {
        while self.entries.front().is_some_and(|e| entry.us.saturating_sub(e.us) > WINDOW) || self.entries.len() >= LIMIT {
            self.discarded += 1;
            self.entries.pop_front();
        }
        self.entries.push_back(entry)
    }
    fn snapshot(&self) -> Self {
        let start = self.entries.len().saturating_sub(LIMIT / 2);
        Self { entries: self.entries.range(start..).copied().collect(), discarded: self.discarded + start as u64 }
    }
    fn append_after(&mut self, entry: Entry) {
        if self.entries.len() >= LIMIT {
            self.discarded += 1;
        } else {
            self.entries.push_back(entry)
        }
    }
    fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let mut files = fs::read_dir(folder)?
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_str().is_some_and(|s| s.strip_prefix("trace-").and_then(|s| s.strip_suffix(".jsonl")).is_some_and(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))))
            .map(|e| e.path())
            .collect::<Vec<_>>();
        files.sort();
        while files.len() >= MAX_FILES {
            fs::remove_file(files.remove(0))?;
        }
        let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let file = File::create_new(folder.join(format!("trace-{epoch}.jsonl")))?;
        let mut w = BufWriter::new(file);
        self.write(&mut w)?;
        w.flush()
    }
    fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let mut frames = 0usize;
        let mut scrolls = 0usize;
        let mut anomalies = 0usize;
        let mut last = None;
        let mut missing_text = 0;
        let mut longest = 0;
        let mut missed = 0;
        let mut budget = 0.;
        let mut gaps = Vec::new();
        for entry in &self.entries {
            match entry.event {
                Kind::Transcript { stats, .. } => missing_text += stats.missing_text,
                Kind::Scroll { data, .. } => {
                    scrolls += 1;
                    anomalies += usize::from(data.reversal || data.reset || data.large_correction);
                }
                Kind::Frame { hz, .. } if hz > 0. => budget = 1_000_000. / hz,
                Kind::Submit => {
                    frames += 1;
                    if let Some(t) = last.replace(entry.us) {
                        let dt = entry.us.saturating_sub(t);
                        if dt < 250_000 {
                            longest = longest.max(dt);
                            gaps.push(dt);
                            if budget > 0. && dt as f64 > budget * 1.5 {
                                missed += 1
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        gaps.sort_unstable();
        let p = |pct| gaps.get(gaps.len() * pct / 100usize).copied();
        let summary = serde_json::json!({"kind":"summary","format":1,"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"build":if cfg!(debug_assertions){"debug"}else{"release"},"dropped":dropped(),"evicted":self.discarded,"events":self.entries.len(),"frames":frames,"scrolls":scrolls,"missing_text":missing_text,"anomalies":anomalies,"submit_interval_us":{"p50":p(50),"p95":p(95),"p99":p(99),"max":longest,"over_budget":missed,"exclude_gaps_us":250000}});
        writeln!(w, "{summary}")?;
        for entry in &self.entries {
            serde_json::to_writer(&mut *w, entry)?;
            writeln!(w)?;
        }
        Ok(())
    }
}
fn journal_event(log: &mut Option<journal::Journal>, code: &'static str, warning: bool, id: u64, elapsed: u64, threshold: u64, size: usize) {
    if log.as_mut().is_some_and(|j| j.event(code, warning, id, elapsed, threshold, size).is_err()) {
        *log = None;
        FAILED.store(true, Ordering::Release);
    }
}
fn result(out: io::Result<()>) {
    STATE.store(if out.is_ok() { 2 } else { 3 }, Ordering::Release)
}
pub(super) fn run(folder: PathBuf, rx: Receiver<Work>) {
    #[cfg(windows)]
    if journal::Journal::interrupted(&folder) {
        INTERRUPTED.store(true, Ordering::Release);
        if let Some(waker) = WAKER.get() {
            waker.wake();
        }
    }
    let mut log = journal::Journal::open(&folder).ok();
    FAILED.store(log.is_none(), Ordering::Release);
    let mut ring = Ring::default();
    let mut incident: Option<(Instant, Ring)> = None;
    loop {
        let next = if let Some((due, snapshot)) = &incident {
            let time = due.saturating_duration_since(Instant::now());
            if time.is_zero() {
                result(snapshot.save(&folder));
                incident = None;
                if let Some(w) = WAKER.get() {
                    w.wake()
                }
                continue;
            }
            match rx.recv_timeout(time) {
                Ok(work) => work,
                Err(RecvTimeoutError::Disconnected) => Work::Quit,
                Err(RecvTimeoutError::Timeout) => continue,
            }
        } else {
            rx.recv().unwrap_or(Work::Quit)
        };
        match next {
            #[cfg(windows)]
            Work::WindowFailed(hresult) => {
                if log.as_mut().is_some_and(|j| j.window_failed(hresult).is_err()) {
                    log = None;
                    FAILED.store(true, Ordering::Release);
                }
            }
            Work::Log(code, id, elapsed, threshold, size) => {
                journal_event(&mut log, code, threshold > 0, id, elapsed, threshold, size);
                continue;
            }
            #[cfg(windows)]
            Work::SessionEnding(done) => {
                journal_event(&mut log, "app.shutdown", false, 0, 0, 0, 0);
                log = None;
                let _ = done.try_send(());
                continue;
            }
            Work::Quit => {
                journal_event(&mut log, "app.shutdown", false, 0, 0, 0, 0);
                if let Some((_, snapshot)) = incident {
                    result(snapshot.save(&folder))
                }
                break;
            }
            Work::Entry(entry) => {
                if let Kind::Warning { code } = entry.event {
                    journal_event(&mut log, code, true, entry.frame, 0, 0, 0);
                }
                if let Some((_, snapshot)) = &mut incident {
                    snapshot.append_after(entry)
                }
                ring.add(entry);
                continue;
            }
            Work::Control(cmd) => match cmd {
                Command::Start => {
                    if let Some((_, snapshot)) = incident.take() {
                        result(snapshot.save(&folder))
                    }
                    ring = Ring::default();
                    STATE.store(0, Ordering::Release)
                }
                Command::Incident => {
                    if let Some(log) = LOG.get() {
                        ring.add(Entry { us: log.start.elapsed().as_micros() as u64, frame: FRAME.load(Ordering::Relaxed), seq: INPUT.load(Ordering::Relaxed), event: Kind::Incident });
                    }
                    incident.get_or_insert_with(|| (Instant::now() + AFTER, ring.snapshot()));
                }
                Command::Export => result(ring.save(&folder)),
                Command::Stop => {
                    if let Some((_, snapshot)) = incident.take() {
                        result(snapshot.save(&folder))
                    }
                }
                Command::Folder => match fs::create_dir_all(&folder) {
                    Ok(()) => {
                        OPEN.store(true, Ordering::Release);
                        STATE.store(0, Ordering::Release)
                    }
                    Err(_) => STATE.store(3, Ordering::Release),
                },
            },
        }
        if let Some(w) = WAKER.get() {
            w.wake()
        }
    }
}

#[cfg(test)]
mod tests;
