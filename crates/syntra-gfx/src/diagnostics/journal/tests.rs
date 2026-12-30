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
    log.event("app.shutdown", false, 0, 0, 0, 0).unwrap();
    drop(log);
    assert!(!Journal::interrupted(&dir));
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn feedback_10_launches_rotation_concurrent_redaction_and_disk_failure() {
    let dir = std::env::temp_dir().join(format!("syntra-logs-{}-{}", std::process::id(), now()));
    let mut active = Journal::open(&dir).unwrap();
    active.event("storage.read", true, 1, 345, 100, 11).unwrap();
    active.event("token=SECRET", true, 2, 0, 0, 0).unwrap();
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
        assert_eq!(fs::read_to_string(&writer.path).unwrap(), "active\n");
    }
    drop((next, writers));
    fs::remove_dir_all(dir).unwrap();
}
