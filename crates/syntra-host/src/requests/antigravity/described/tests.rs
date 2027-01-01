#![allow(clippy::unwrap_used)]
use super::*;

const SEEN: Stamp = Stamp { size: 1, modified: SystemTime::UNIX_EPOCH };

fn entry(exe: &str, code: i32, size: usize) -> Entry {
    Entry { exe: exe.into(), args: &["--version"], stamp: SEEN, at: Instant::now(), capture: Capture { code: Some(code), output: vec![b'1'; size], error: Vec::new() } }
}

#[test]
fn antigravity_descriptions_are_bounded_and_dropped_when_the_executable_changes() {
    let mut entries = Vec::new();
    for i in 0..ENTRIES + 3 {
        remember(&mut entries, entry(&format!("agy-{i}"), 0, 8));
    }
    assert_eq!(entries.len(), ENTRIES);
    assert!(recall(&mut entries, "agy-0", &["--version"], SEEN).is_none());
    remember(&mut entries, entry("large", 0, OUTPUT + 1));
    remember(&mut entries, entry("failed", 1, 8));
    assert!(recall(&mut entries, "large", &["--version"], SEEN).is_none());
    assert!(recall(&mut entries, "failed", &["--version"], SEEN).is_none());
    assert!(recall(&mut entries, "agy-9", &["--version"], SEEN).is_some());
    assert!(recall(&mut entries, "agy-9", &["acp", "--help"], SEEN).is_none());
    for changed in [Stamp { size: 2, ..SEEN }, Stamp { modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1), ..SEEN }] {
        remember(&mut entries, entry("agy-9", 0, 8));
        assert!(recall(&mut entries, "agy-9", &["--version"], changed).is_none());
        assert!(recall(&mut entries, "agy-9", &["--version"], SEEN).is_none());
    }
}
