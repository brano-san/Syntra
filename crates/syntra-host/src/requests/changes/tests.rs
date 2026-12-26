#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn no_work_for_unwatched_or_cancelled_roots() {
    let cache = Cache::default();
    let idle = AtomicBool::new(false);
    assert_eq!(cache.poll(Vec::new(), true, &idle).unwrap(), Reply::GitIdle);
    let invalid = vec![("relative".into(), None)];
    assert!(matches!(cache.poll(invalid.clone(), true, &idle), Ok(Reply::GitChanges { stats: None, .. })));
    assert_eq!(cache.poll(invalid, true, &AtomicBool::new(true)).unwrap_err().kind, HostErrorKind::Cancelled);
}
