#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn suspend_requires_fresh_matching_pong() {
    let shared = Shared { generation: AtomicU64::new(7), waiting: Mutex::default(), sink: Box::new(|_| {}), suspended: AtomicBool::new(false), paused: AtomicBool::new(false) };
    let start = Instant::now();
    let mut beat = Heartbeat::new(start);
    assert!(matches!(beat.tick(start + PERIOD, &shared), Ok(Some(ToHost::Ping { nonce: 1 }))));
    beat.tick(start + PERIOD * 2, &shared).unwrap();
    beat.tick(start + PERIOD * 3, &shared).unwrap();
    let resume = start + Duration::from_secs(3600);
    assert!(matches!(beat.tick(resume, &shared), Ok(Some(ToHost::Ping { nonce: 4 }))));
    beat.pong(3, &shared);
    assert!(shared.suspended.load(Ordering::Acquire));
    beat.tick(resume + PERIOD, &shared).unwrap();
    beat.pong(4, &shared);
    assert!(shared.suspended.load(Ordering::Acquire));
    beat.pong(5, &shared);
    assert!(!shared.suspended.load(Ordering::Acquire));
    assert!(beat.waiting.is_none());
}
