#![allow(clippy::unwrap_used)]
use super::*;

#[cfg(windows)]
#[test]
fn previous_log_detects_an_interruption_but_skips_live_and_clean_runs() {
    let dir = std::env::temp_dir().join(format!("syntra-previous-{}-{}", std::process::id(), now()));
    assert!(!Journal::interrupted(&dir));
    let mut log = Journal::open(&dir).unwrap();
    log.window_failed(0x887A0005u32 as i32).unwrap();
    assert!(fs::read_to_string(&log.path).unwrap().contains("window_failed hresult=0x887A0005"));
    assert!(!Journal::interrupted(&dir));
    drop(log);
    assert!(Journal::interrupted(&dir));
    let mut log = Journal::open(&dir).unwrap();
    log.event(Line { code: "app.shutdown", ..Line::default() }, Instant::now()).unwrap();
    drop(log);
    assert!(!Journal::interrupted(&dir));
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn feedback_10_launches_rotation_concurrent_redaction_and_disk_failure() {
    let dir = std::env::temp_dir().join(format!("syntra-logs-{}-{}", std::process::id(), now()));
    let mut active = Journal::open(&dir).unwrap();
    active.event(Line { code: "storage.read", warning: true, id: Some(1), elapsed: 345, threshold: 100, size: 11, ..Line::default() }, Instant::now()).unwrap();
    active.event(Line { code: "token=SECRET", warning: true, id: Some(2), ..Line::default() }, Instant::now()).unwrap();
    let trace = dir.join("trace-123.jsonl");
    fs::write(&trace, "keep").unwrap();
    for _ in 0..6 {
        Journal::open(&dir).unwrap();
    }
    let mut rotating = Journal::open(&dir).unwrap();
    let chunk = "x".repeat(1_000_000);
    for _ in 0..24 {
        rotating.append(&chunk).unwrap();
    }
    let paths = files(&dir).unwrap();
    assert_eq!(paths.len(), 5);
    assert!(paths.iter().all(|p| p.metadata().unwrap().len() <= LIMIT));
    let text = fs::read_to_string(&active.path).unwrap();
    assert!(!text.contains("SECRET") && text.contains("elapsed_ms=345 threshold_ms=100 units_le=16"));
    assert!(Journal::open(&trace).is_err());
    assert_eq!(fs::read_to_string(&trace).unwrap(), "keep");
    println!("six launches; 24 MB, 5 logs: {:?}; active: {text}", paths.iter().map(|p| p.metadata().unwrap().len()).collect::<Vec<_>>());
    drop((active, rotating));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn feedback_10_simultaneous_launches_protect_all_five_writers() {
    let dir = std::env::temp_dir().join(format!("syntra-logs-concurrent-{}-{}", std::process::id(), now()));
    let start = std::sync::Barrier::new(KEEP);
    let mut writers = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..KEEP)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    Journal::open(&dir).unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
    });
    assert!(matches!(Journal::open(&dir), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    let released = writers.pop().unwrap().path;
    let next = Journal::open(&dir).unwrap();
    assert_eq!(files(&dir).unwrap().len(), KEEP);
    assert!(!released.exists() || released == next.path);
    for writer in &mut writers {
        writer.append("active\n").unwrap();
        assert_eq!(fs::read_to_string(&writer.path).unwrap().lines().last(), Some("active"));
    }
    drop((next, writers));
    fs::remove_dir_all(dir).unwrap();
}

fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("syntra-{name}-{}-{}", std::process::id(), now()))
}

#[test]
fn every_log_starts_with_build_details_and_omits_missing_identifiers() {
    let dir = folder("logs-header");
    let mut journal = Journal::open(&dir).unwrap();
    for line in [Line { code: "provider.spawned", id: Some(7), ..Line::default() }, Line { code: "provider.exited", id: Some(7), ..Line::default() }, Line { code: "offline", warning: true, ..Line::default() }] {
        assert!(journal.event(line, Instant::now()).unwrap());
    }
    let text = fs::read_to_string(&journal.path).unwrap();
    let lines: Vec<_> = text.lines().collect();
    for part in ["app.build", concat!("version=", env!("CARGO_PKG_VERSION")), std::env::consts::OS, std::env::consts::ARCH] {
        assert!(lines[0].contains(part), "{text}");
    }
    assert!(lines[1].contains("provider.spawned id=0000000000000007 "));
    assert!(lines[2].contains("provider.exited id=0000000000000007 "));
    assert!(lines[3].contains("offline") && !lines[3].contains("id="));
    drop(journal);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_burst_keeps_warnings_and_accounts_for_every_event() {
    let dir = folder("logs-burst");
    let mut journal = Journal::open(&dir).unwrap();
    let start = Instant::now();
    let mut written = 0;
    let lines = std::iter::repeat_n(Line { code: "window.focus", ..Line::default() }, 200).chain([Line { code: "host.lost", warning: true, ..Line::default() }]);
    for line in lines {
        written += u64::from(journal.event(line, start).unwrap());
    }
    assert_eq!(written + journal.suppressed, 201);
    assert!(fs::read_to_string(&journal.path).unwrap().contains("WARN host host.lost"));
    let skipped = journal.suppressed;
    assert!(journal.event(Line { code: "window.focus", ..Line::default() }, start + Duration::from_secs(1)).unwrap());
    assert!(fs::read_to_string(&journal.path).unwrap().contains(&format!("journal.suppressed suppressed={skipped}\n")));
    assert_eq!(journal.suppressed, 0);
    drop(journal);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_blocked_log_reopens_after_a_pause() {
    let dir = folder("logs-retry");
    fs::create_dir_all(&dir).unwrap();
    let block = guard(&dir.join(".rotation")).unwrap();
    block.try_lock().unwrap();
    let mut log = Recovering::open(dir.clone());
    assert!(log.failed());
    drop(block);
    let line = Line { code: "app.start", ..Line::default() };
    assert!(!log.record(line, Instant::now()));
    assert!(log.failed() && files(&dir).unwrap().is_empty());
    assert!(log.record(line, Instant::now() + RETRY));
    assert!(!log.failed());
    let path = files(&dir).unwrap().pop().unwrap();
    assert!(fs::read_to_string(path).unwrap().contains("app.start"));
    drop(log);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_log_with_a_broken_handle_continues_in_a_new_file() {
    let dir = folder("logs-broken");
    let mut log = Recovering::open(dir.clone());
    let line = Line { code: "app.start", ..Line::default() };
    let journal = log.journal.as_mut().unwrap();
    let old = journal.path.clone();
    journal.file = File::open(&old).unwrap();
    let start = Instant::now();
    assert!(!log.record(line, start));
    assert!(log.failed());
    assert!(!log.record(line, start + RETRY / 2));
    assert!(log.record(line, start + RETRY));
    assert!(!log.failed());
    let paths = files(&dir).unwrap();
    assert_eq!(paths.len(), 2);
    let new = paths.into_iter().find(|path| *path != old).unwrap();
    assert!(fs::read_to_string(new).unwrap().contains("app.start"));
    drop(log);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_passing_write_error_keeps_the_same_file() {
    let dir = folder("logs-same");
    let mut log = Recovering::open(dir.clone());
    let line = Line { code: "app.start", ..Line::default() };
    let path = log.journal.as_ref().unwrap().path.clone();
    let broken = File::open(&path).unwrap();
    let working = std::mem::replace(&mut log.journal.as_mut().unwrap().file, broken);
    let start = Instant::now();
    assert!(!log.record(line, start));
    log.journal.as_mut().unwrap().file = working;
    assert!(log.record(line, start + RETRY));
    assert_eq!(files(&dir).unwrap(), [path]);
    drop(log);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn suppressed_events_are_reported_after_the_log_is_reopened() {
    let dir = folder("logs-suppressed");
    let mut log = Recovering::open(dir.clone());
    let line = Line { code: "window.focus", ..Line::default() };
    let start = Instant::now();
    for _ in 0..200 {
        log.record(line, start);
    }
    let journal = log.journal.as_mut().unwrap();
    let old = journal.path.clone();
    let skipped = journal.suppressed;
    assert!(skipped > 0);
    journal.file = File::open(&old).unwrap();
    let block = dir.join(".rotation");
    fs::remove_file(&block).unwrap();
    fs::create_dir(&block).unwrap();
    for attempt in [start + Duration::from_secs(1), start + RETRY * 2, start + RETRY * 3] {
        assert!(!log.record(line, attempt));
    }
    fs::remove_dir(&block).unwrap();
    assert!(log.record(line, start + RETRY * 4));
    let new = files(&dir).unwrap().into_iter().find(|path| *path != old).unwrap();
    assert!(fs::read_to_string(new).unwrap().contains(&format!("journal.suppressed suppressed={skipped}\n")));
    drop(log);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_rotation_is_not_followed_by_a_second_open() {
    let dir = folder("logs-rotation");
    let mut log = Recovering::open(dir.clone());
    let line = Line { code: "app.start", ..Line::default() };
    let journal = log.journal.as_mut().unwrap();
    let old = journal.path.clone();
    journal.bytes = LIMIT;
    let block = dir.join(".rotation");
    fs::remove_file(&block).unwrap();
    fs::create_dir(&block).unwrap();
    let start = Instant::now();
    for attempt in [start, start + RETRY, start + RETRY * 2] {
        assert!(!log.record(line, attempt));
        assert_eq!(log.journal.as_ref().map(|journal| &journal.path), Some(&old));
    }
    fs::remove_dir(&block).unwrap();
    assert!(log.record(line, start + RETRY * 3));
    assert_ne!(log.journal.as_ref().unwrap().path, old);
    assert_eq!(files(&dir).unwrap().len(), 2);
    drop(log);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_log_that_cannot_be_locked_is_not_left_behind() {
    let dir = folder("logs-lease");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("syntra-0000000000000001-0000000001-00000000000.log");
    fs::create_dir(path.with_extension("lease")).unwrap();
    let file = File::create_new(&path).unwrap();
    assert!(Journal::begin(path.clone(), file, 1).is_err() && !path.exists());
    drop(Journal::open(&dir).unwrap());
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn an_undeletable_old_log_does_not_stop_a_new_one() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = folder("logs-undeletable");
    for _ in 0..KEEP {
        drop(Journal::open(&dir).unwrap());
    }
    let oldest = files(&dir).unwrap().remove(0);
    let held = File::options().read(true).share_mode(1).open(&oldest).unwrap();
    let journal = Journal::open(&dir).unwrap();
    let paths = files(&dir).unwrap();
    assert!(paths.contains(&oldest) && paths.contains(&journal.path));
    assert_eq!(paths.len(), KEEP);
    drop((held, journal));
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn nothing_follows_the_shutdown_line_of_a_closed_log() {
    let dir = folder("logs-closed");
    let mut log = Recovering::open(dir.clone());
    let now = Instant::now();
    log.window_failed(0x887A0005u32 as i32, now);
    assert!(!log.failed());
    assert!(log.record(Line { code: "app.shutdown", ..Line::default() }, now));
    log.close();
    log.window_failed(1, now + RETRY);
    assert!(!log.record(Line { code: "window.focus", ..Line::default() }, now + RETRY) && !log.failed());
    let paths = files(&dir).unwrap();
    assert_eq!(paths.len(), 1);
    let text = fs::read_to_string(&paths[0]).unwrap();
    assert!(text.contains("window_failed hresult=0x887A0005"));
    assert!(text.lines().last().unwrap().contains(" app.shutdown "));
    drop(log);
    assert!(!Journal::interrupted(&dir));
    fs::remove_dir_all(dir).unwrap();
}
