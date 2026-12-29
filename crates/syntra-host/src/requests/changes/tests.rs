#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn continuously_changed_roots_take_turns() {
    let cache = Cache::default();
    let paths = (0..4).map(|n| (format!("project-{n}"), Some(0))).collect::<Vec<_>>();
    let checked = Instant::now();
    {
        let mut state = cache.0.lock().unwrap();
        for (i, (path, _)) in paths.iter().enumerate() {
            let root = PathBuf::from(path);
            state.locations.insert(path.clone(), (Some(root.clone()), checked + RESCAN));
            let schedule = Schedule::after(Duration::from_millis(350), true, false, None);
            state.trees.insert(root, Entry { watch: None, extra: None, checked, schedule, include_untracked: true, revision: i as u64 + 1, stats: Some(GitStats::default()) });
        }
    }
    for expected in [0, 1, 2, 3, 0, 1, 2, 3] {
        let reply = cache.poll(paths.clone(), true, &AtomicBool::new(false)).unwrap();
        assert!(matches!(reply, Reply::GitChanges { index, stats: Some(_), .. } if index == expected));
    }
}

#[test]
fn slow_scans_and_errors_throttle_dirty_notifications() {
    let cost = Duration::from_secs(2);
    let schedule = Schedule::after(cost, true, false, None);
    assert!(!schedule.due(Duration::from_secs(3), true, || true));
    assert!(schedule.due(Duration::from_secs(4), true, || true));
    let failed = Schedule::after(Duration::from_secs(10), false, false, None);
    assert!(!failed.due(Duration::from_secs(29), false, || true));
    assert!(failed.due(Duration::from_secs(30), false, || false));
}

#[test]
fn unchanged_unwatched_trees_back_off_until_a_change() {
    let mut previous = None;
    for seconds in [6, 12, 24, 48, 90, 90] {
        let schedule = Schedule::after(Duration::ZERO, true, true, previous);
        assert_eq!(schedule.retry, Duration::from_secs(seconds));
        previous = Some(schedule);
    }
    assert_eq!(Schedule::after(Duration::ZERO, true, true, None).retry, FALLBACK);
}

#[test]
fn no_work_for_unwatched_or_cancelled_roots() {
    let cache = Cache::default();
    let idle = AtomicBool::new(false);
    assert_eq!(cache.poll(Vec::new(), true, &idle).unwrap(), Reply::GitIdle);
    let invalid = vec![("relative".into(), None)];
    assert!(matches!(cache.poll(invalid.clone(), true, &idle), Ok(Reply::GitChanges { stats: None, .. })));
    assert_eq!(cache.poll(invalid, true, &AtomicBool::new(true)).unwrap_err().kind, HostErrorKind::Cancelled);
}
