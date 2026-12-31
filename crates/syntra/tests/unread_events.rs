#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::diagnostics::Recorder;

#[test]
fn closing_a_connection_records_how_many_events_were_not_recognized() {
    let shop = Workshop::new();
    let logs = shop.0.join("logs");
    let recorder = Recorder::start(logs.clone()).unwrap();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "unknown 3");
    s.answer("done");
    s.close();
    recorder.finish();
    let journal: String = std::fs::read_dir(&logs).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "log")).map(|p| std::fs::read_to_string(p).unwrap()).collect();
    let counts: Vec<_> = journal.lines().filter(|line| line.contains(" provider.unknown ")).collect();
    assert_eq!(counts.len(), 1, "{journal}");
    assert!(counts[0].ends_with("units_le=4"), "{journal}");
    assert!(!journal.contains("lab_unknown"));
}
