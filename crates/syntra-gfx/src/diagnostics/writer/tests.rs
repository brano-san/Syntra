use super::*;

fn entry(us: u64, event: Kind) -> Entry {
    Entry { us, frame: 1, seq: 2, event }
}

#[test]
fn overloaded_capture_keeps_mark_and_bounds_both_sides() {
    let mut ring = Ring::default();
    for i in 0..(LIMIT * 2) {
        ring.add(entry(i as u64, Kind::Submit));
    }
    assert_eq!(ring.entries.len(), LIMIT);
    ring.add(entry(50_000, Kind::Incident));
    let mut saved = ring.snapshot();
    for i in 0..LIMIT {
        saved.append_after(entry(50_001 + i as u64, Kind::Submit));
    }
    assert_eq!(saved.entries.len(), LIMIT);
    assert!(matches!(saved.entries[LIMIT / 2 - 1].event, Kind::Incident));
    assert_eq!(saved.discarded, LIMIT as u64 * 2 + 1);
    ring.add(entry(WINDOW + 50_001, Kind::Submit));
    assert_eq!(ring.entries.len(), 1);
}
