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
            state.trees.insert(root, Entry { watch: None, extra: None, checked, schedule, include_untracked: true, revision: i as u64 + 1, stats: Some(GitStats::default()), refresh: false });
        }
    }
    for expected in [0, 1, 2, 3, 0, 1, 2, 3] {
        let reply = cache.poll(paths.clone(), true, &AtomicBool::new(false)).unwrap();
        assert!(matches!(reply, Reply::GitChanges { index, stats: Some(_), .. } if index == expected));
    }
}

#[test]
fn a_cancel_inside_git_does_not_hide_every_copy_of_the_repository() {
    let sandbox = std::env::temp_dir().join(format!("syntra-copies-{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let (root, copy) = (sandbox.join("main"), sandbox.join("main-copy"));
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| std::process::Command::new("git").current_dir(&root).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap().status.success();
    assert!(git(&["init", "--quiet"]) && git(&["commit", "--quiet", "--allow-empty", "-m", "base"]));
    assert!(git(&["worktree", "add", "--quiet", "--no-checkout", "-b", "copy", "../main-copy"]));
    let admin = root.join(".git/worktrees/main-copy");
    fs::write(admin.join("commondir"), "").unwrap();
    assert!(!git(&["worktree", "list"]));
    let error = copies::left_behind(root.to_str().unwrap(), &copy, Some("copy"), false, HostError::cancelled());
    assert_eq!(error.message, "Git worktree unfinished");
    assert!(git(&["worktree", "list"]));
    assert!(worktrees::unwritten(&copy) && !worktrees::unwritten(&root));
    fs::remove_dir_all(&sandbox).unwrap();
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
fn turn_activity_resets_idle_backoff_without_bypassing_throttling() {
    let cache = Cache::default();
    let dir = std::env::temp_dir().join(format!("syntra-git-refresh-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    let path = dir.to_str().unwrap().to_owned();
    let root = worktree(&path).unwrap();
    let schedule = Schedule { debounce: Duration::from_secs(4), retry: RESCAN };
    let entry = Entry { refresh: false, watch: None, extra: None, checked: Instant::now(), schedule, include_untracked: true, revision: 1, stats: Some(GitStats::default()) };
    cache.0.lock().unwrap().trees.insert(root.clone(), entry);
    let reply = cache.poll(vec![("missing".into(), None), (path, None)], true, &AtomicBool::new(false)).unwrap();
    std::fs::remove_dir(dir.join(".git")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert!(matches!(reply, Reply::GitChanges { index: 0, .. }));
    let mut entry = cache.0.lock().unwrap().trees.remove(&root).unwrap();
    assert!(!entry.stale(true));
    entry.checked -= Duration::from_secs(5);
    assert!(entry.stale(true));
    entry.stats = None;
    entry.schedule = Schedule::after(Duration::ZERO, false, true, None);
    assert!(!entry.stale(true));
    entry.checked -= Duration::from_secs(25);
    assert!(entry.stale(true));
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
