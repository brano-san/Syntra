use super::*;
#[test]
fn capture_is_opt_in_redacted_and_preserves_a_mark_across_stop_and_rotation() {
    use crate::input::Event;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    scroll(9, 8, || panic!("inactive trace"));
    let folder = std::env::temp_dir().join(format!("syntra-trace-test-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&folder).unwrap();
    for name in ["warnings.jsonl", "warnings.old.jsonl"] {
        fs::write(folder.join(name), vec![b' '; 256 * 1024]).unwrap();
    }
    fs::write(folder.join("trace-not-mine.jsonl"), "keep").unwrap();
    let recorder = Recorder::start(folder.clone()).unwrap();
    assert!(LOG.get().unwrap().writer.get().is_some());
    assert!(!command(Command::Incident));
    assert!(LOG.get().unwrap().writer.get().is_some());
    warn("offline");
    count("provider.unknown", 7, 3);
    event("provider.spawned", 5);
    warn_about("host.lost", 5);
    assert!(LOG.get().unwrap().writer.get().unwrap().is_some());
    assert!(!command(Command::Incident));
    assert!(command(Command::Start));
    input(&Event::Text("private-payload".to_owned()), 42);
    frame(1.25, 144., "test");
    input(&Event::CaptureLost, 2);
    for _ in 0..2 {
        scroll(9, 8, || Scroll { sequence: 1, source: "wheel", reason: "delta", ..Scroll::default() });
    }
    submit();
    for _ in 0..6 {
        assert!(command(Command::Export));
    }
    assert!(command(Command::Incident));
    drop(span("after"));
    assert!(command(Command::Stop));
    assert!(command(Command::Folder));
    scroll(9, 8, || panic!("stopped"));
    recorder.finish();
    assert!(!journal_failed());
    FAILED.store(true, Ordering::Release);
    assert_eq!(status(), Status::Saved);
    assert!(journal_failed());
    folder_opened(false);
    assert!(folder_failed());
    assert_eq!(status(), Status::Saved);
    folder_opened(true);
    assert!(!folder_failed());
    assert!(!folder.join("warnings.jsonl").exists() && !folder.join("warnings.old.jsonl").exists());
    let path = fs::read_dir(&folder).unwrap().filter_map(Result::ok).find(|f| f.path().extension().is_some_and(|e| e == "log")).unwrap();
    let data = fs::read_to_string(path.path()).unwrap();
    assert!(data.lines().any(|line| line.contains("INFO provider provider.unknown ") && line.ends_with("units_le=4")));
    assert!(data.contains("offline") && data.contains("app.start") && data.contains("app.shutdown") && !data.contains("private-payload"));
    let id = |code: &str| data.lines().find(|line| line.contains(code)).and_then(|line| line.split(' ').find(|part| part.starts_with("id="))).map(str::to_owned);
    assert!(id("host.lost").is_some());
    assert_eq!(id("host.lost"), id("provider.spawned"));
    assert_eq!(id("offline"), None);
    let mut files = fs::read_dir(&folder).unwrap().map(|f| f.unwrap().path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("trace-")).collect::<Vec<_>>();
    files.sort();
    assert_eq!(files.len(), 6);
    assert_eq!(fs::read_to_string(files.pop().unwrap()).unwrap(), "keep");
    let text = fs::read_to_string(files.pop().unwrap()).unwrap();
    assert!(!text.contains("private-payload"));
    assert!(!text.contains(&*folder.to_string_lossy()));
    let rows = text.lines().map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()).collect::<Vec<_>>();
    assert_eq!(rows[0]["frames"], 1);
    assert_eq!(rows[0]["scrolls"], 2);
    assert_eq!(rows[0]["dropped"], 0);
    assert!(rows.iter().any(|e| e["kind"] == "incident"));
    assert_eq!(rows.last().unwrap()["stage"], "after");
    let mut movements = rows.iter().filter(|v| v["kind"] == "scroll");
    let first = movements.next().unwrap();
    assert_ne!(first["session"], 8);
    assert_ne!(first["view"], 9);
    assert_eq!(first["view"], movements.next().unwrap()["view"]);
    fs::remove_dir_all(folder).unwrap();
}
