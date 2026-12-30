use super::*;

fn bucket(minutes: u32, used: Option<f32>, resets_at_ms: Option<i64>) -> QuotaBucket {
    QuotaBucket { id: "main".into(), name: None, window_minutes: Some(minutes), used_percent: used, status: BucketStatus::Normal, resets_at_ms }
}

fn seen(account: Option<&str>, coverage: QuotaCoverage, buckets: Vec<QuotaBucket>) -> QuotaObservation {
    QuotaObservation { account: account.map(Into::into), plan: None, availability: QuotaAvailability::Reported, buckets, coverage, blocked: None }
}

fn full(asked_ms: i64) -> QuotaCoverage {
    QuotaCoverage::Full { asked_ms }
}

fn scope(target: Target) -> QuotaScope {
    QuotaScope { login: None, provider: ProviderKind::Codex, target }
}

fn used(cache: &QuotaCache) -> Vec<(Option<f32>, Option<i64>)> {
    cache.entry(&scope(Target::Local)).unwrap().ordered().iter().map(|m| (m.bucket.used_percent, m.bucket.resets_at_ms)).collect()
}

#[test]
fn sparse_update_keeps_the_other_window_and_known_reset() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), full(0), vec![bucket(300, Some(10.0), Some(900)), bucket(10080, Some(40.0), Some(9000))]));
    cache.observe(scope(Target::Local), 2, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(12.0), None)]));
    assert_eq!(used(&cache), [(Some(12.0), Some(900)), (Some(40.0), Some(9000))]);
}

#[test]
fn a_slow_full_read_does_not_undo_a_newer_update() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 20, seen(Some("a"), QuotaCoverage::Patch, vec![bucket(300, Some(55.0), None)]));
    cache.observe(scope(Target::Local), 30, seen(Some("a"), full(10), vec![bucket(300, Some(50.0), None), bucket(10080, Some(7.0), None)]));
    assert_eq!(used(&cache), [(Some(55.0), None), (Some(7.0), None)]);
    cache.observe(scope(Target::Local), 40, seen(Some("a"), full(35), vec![bucket(300, Some(56.0), None)]));
    assert_eq!(used(&cache), [(Some(56.0), None)]);
}

#[test]
fn one_fresh_window_does_not_refresh_the_other() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 0, seen(None, full(0), vec![bucket(300, Some(1.0), None), bucket(10080, Some(2.0), None)]));
    let later = STALE_AFTER_MS + 1;
    cache.observe(scope(Target::Local), later, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(3.0), None)]));
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    let readings: Vec<_> = entry.ordered().iter().map(|m| entry.reading(m, later)).collect();
    assert_eq!(readings, [Reading::Percent { used: 3.0, stale: false }, Reading::Percent { used: 2.0, stale: true }]);
}

#[test]
fn another_account_replaces_and_targets_never_merge() {
    let mut cache = QuotaCache::default();
    let wsl = scope(Target::wsl("{1}", "Ubuntu", "ann"));
    cache.observe(scope(Target::Local), 1, seen(Some("a"), full(0), vec![bucket(300, Some(90.0), None)]));
    cache.observe(wsl, 2, seen(Some("b"), full(1), vec![bucket(300, Some(5.0), None)]));
    assert_eq!(used(&cache), [(Some(90.0), None)]);
    cache.observe(scope(Target::Local), 3, seen(Some("c"), QuotaCoverage::Patch, vec![bucket(10080, Some(1.0), None)]));
    assert_eq!(used(&cache), [(Some(1.0), None)]);
    assert_eq!(cache.entry(&scope(Target::Local)).unwrap().account.as_deref(), Some("c"));
}

#[test]
fn signing_out_drops_the_numbers() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), full(0), vec![bucket(300, Some(90.0), None)]));
    cache.observe(scope(Target::Local), 2, QuotaObservation { availability: QuotaAvailability::SignedOut, ..seen(None, full(1), vec![]) });
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert!(entry.buckets.is_empty() && entry.account.is_none());
}

#[test]
fn readings_are_honest() {
    let mut cache = QuotaCache::default();
    let exhausted = QuotaBucket { status: BucketStatus::Exhausted, ..bucket(60, None, None) };
    cache.observe(scope(Target::Local), 1_000, seen(None, full(0), vec![bucket(300, Some(0.0), Some(10_000)), bucket(10080, Some(100.0), Some(i64::MAX)), bucket(1, None, None), exhausted]));
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    let read = |n: usize, now| entry.reading(&entry.buckets[n], now);
    assert_eq!(read(0, 2_000), Reading::Percent { used: 0.0, stale: false });
    assert_eq!(read(0, 10_000), Reading::AwaitingReset);
    assert_eq!(read(1, 2_000), Reading::Percent { used: 100.0, stale: false });
    assert_eq!(read(1, 2_000 + STALE_AFTER_MS), Reading::Percent { used: 100.0, stale: true });
    assert_eq!(read(2, 2_000), Reading::Unavailable);
    assert_eq!(read(3, 2_000), Reading::Threshold(BucketStatus::Exhausted));
}

#[test]
fn a_failed_refresh_keeps_the_last_numbers_marked_stale() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(None, full(0), vec![bucket(300, Some(10.0), None)]));
    cache.observe(scope(Target::Local), 2, QuotaObservation { availability: QuotaAvailability::Failed { reason: "offline".into() }, ..seen(None, full(1), vec![]) });
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert_eq!(entry.reading(&entry.buckets[0], 3), Reading::Percent { used: 10.0, stale: true });
    assert_eq!(entry.observed_at_ms, 1);
}

#[test]
fn an_answer_asked_before_an_account_switch_is_dropped() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), full(0), vec![bucket(300, Some(90.0), None)]));
    cache.observe(scope(Target::Local), 3, seen(Some("b"), QuotaCoverage::Patch, vec![bucket(300, Some(4.0), None)]));
    cache.observe(scope(Target::Local), 4, seen(Some("a"), full(2), vec![bucket(300, Some(91.0), None)]));
    assert_eq!(used(&cache), [(Some(4.0), None)]);
    assert_eq!(cache.entry(&scope(Target::Local)).unwrap().account.as_deref(), Some("b"));
}

#[test]
fn a_late_full_read_does_not_lift_a_newer_block() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), full(0), vec![]));
    cache.observe(scope(Target::Local), 3, QuotaObservation { blocked: Some(true), ..seen(None, QuotaCoverage::Patch, vec![]) });
    cache.observe(scope(Target::Local), 4, QuotaObservation { blocked: Some(false), ..seen(Some("a"), full(2), vec![bucket(300, Some(10.), None)]) });
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert_eq!(entry.blocked, Some(true));
    assert!(matches!(entry.reading(&entry.buckets[0], 4), Reading::Percent { stale: true, .. }));
}

#[test]
fn review_sparse_new_windows_cannot_accumulate_forever() {
    let mut cache = QuotaCache::default();
    let local = scope(Target::Local);
    cache.observe(local.clone(), 1, seen(None, full(0), vec![bucket(300, Some(12.0), None)]));
    for n in 2..=1024 {
        let mut other = bucket(60, Some(1.0), None);
        other.id = format!("extra-{n}");
        other.name = Some(other.id.clone());
        cache.observe(local.clone(), n, seen(None, QuotaCoverage::Patch, vec![other]));
    }
    let windows = &cache.entry(&local).unwrap().buckets;
    assert!(windows.len() <= 64);
    assert!(windows.iter().any(|w| w.bucket.id == "main"));
    assert!(windows.iter().any(|w| w.bucket.id == "extra-1024"));
}

#[test]
fn equivalent_logins_reconcile_each_window_by_request_time_and_split_on_sign_out() {
    let mut cache = QuotaCache::default();
    let local = scope(Target::Local);
    let remote = QuotaScope { login: Some(5), ..scope(Target::wsl("id", "Ubuntu", "user")) };
    let account = verified_scope("user", "workspace", "plan").unwrap();
    cache.observe(local.clone(), 10, seen(Some(&account), full(5), vec![bucket(300, Some(10.), None), bucket(10080, Some(20.), None)]));
    let profile = cache.profile(&local);
    cache.observe(local.clone(), 25, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(45.), None)]));
    cache.observe(remote.clone(), 30, seen(Some(&account), full(20), vec![bucket(300, Some(15.), None), bucket(10080, Some(30.), None)]));
    assert_eq!(used(&cache), [(Some(45.), None), (Some(30.), None)]);
    let synced = |cache: &QuotaCache| assert_eq!(cache.entry(&local).unwrap().buckets, cache.entry(&remote).unwrap().buckets);
    synced(&cache);
    assert_eq!(profile, cache.profile(&local));
    cache.observe(local.clone(), 32, QuotaObservation { availability: QuotaAvailability::Failed { reason: "offline".into() }, ..seen(None, full(31), vec![]) });
    for entry in cache.entries() {
        assert!(matches!(entry.reading(&entry.buckets[0], 32), Reading::Percent { stale: true, .. }));
    }
    cache.observe(remote.clone(), 35, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(50.), None)]));
    synced(&cache);
    for entry in cache.entries() {
        assert!(matches!(entry.reading(&entry.buckets[0], 35), Reading::Percent { stale: false, .. }));
        assert!(matches!(entry.reading(&entry.buckets[1], 35), Reading::Percent { stale: true, .. }));
    }
    assert_eq!(used(&cache)[0].0, Some(50.));
    cache.observe(remote.clone(), 40, QuotaObservation { availability: QuotaAvailability::SignedOut, ..seen(None, QuotaCoverage::Patch, vec![]) });
    assert!(!cache.observe(remote.clone(), 50, seen(Some(&account), full(39), vec![bucket(300, Some(75.), None)])));
    assert!(!cache.observe(remote.clone(), 51, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(75.), None)])));
    assert!(cache.entry(&remote).unwrap().buckets.is_empty());
    assert_eq!(used(&cache)[0].0, Some(50.));
}

#[test]
fn restore_reconciles_verified_measurements_without_requiring_new_fields() {
    let mut stored = Vec::new();
    for (n, target) in [Target::Local, Target::wsl("id", "Ubuntu", "user")].into_iter().enumerate() {
        let mut cache = QuotaCache::default();
        cache.observe(scope(target), n as i64 + 2, seen(Some("verified:id:workspace:plan"), full(n as i64), vec![bucket(300, Some(n as f32), None)]));
        let mut entry = serde_json::to_value(&cache.entries()[0]).unwrap();
        for field in ["full_since_ms", "failed_at_ms", "blocked_at_ms"] {
            entry.as_object_mut().unwrap().remove(field);
        }
        entry["buckets"][0].as_object_mut().unwrap().remove("ordered_at_ms");
        stored.push(entry);
    }
    let cache: QuotaCache = serde_json::from_value(serde_json::json!({"entries": stored})).unwrap();
    assert_eq!(used(&cache), [(Some(1.), None)]);
    assert_eq!(cache.entries()[0].buckets, cache.entries()[1].buckets);
    let restored: QuotaCache = serde_json::from_slice(&serde_json::to_vec(&cache).unwrap()).unwrap();
    assert_eq!(cache, restored);
}

#[test]
fn identities_plans_providers_and_windows_must_all_match() {
    let local = scope(Target::Local);
    let account = "verified:id:workspace:plan";
    for (owner, other, provider, plan, duration) in [
        ("same", "same", ProviderKind::Codex, None, 300),
        (account, account, ProviderKind::Claude, None, 300),
        (account, account, ProviderKind::Codex, Some("different"), 300),
        (account, account, ProviderKind::Codex, None, 60),
        (account, "verified:id:another:plan", ProviderKind::Codex, None, 300),
    ] {
        let mut cache = QuotaCache::default();
        let alternate = QuotaScope { login: Some(1), provider, ..local.clone() };
        cache.observe(local.clone(), 1, seen(Some(owner), full(0), vec![bucket(300, Some(5.), None)]));
        cache.observe(alternate, 10, QuotaObservation { plan: plan.map(str::to_owned), ..seen(Some(other), full(9), vec![bucket(duration, Some(60.), None)]) });
        assert_eq!(used(&cache)[0].0, Some(5.));
    }
}

#[test]
fn stale_replies_cannot_restore_removed_windows_or_an_earlier_login() {
    let mut cache = QuotaCache::default();
    let key = scope(Target::Local);
    cache.observe(key.clone(), 1, seen(Some("a"), full(0), vec![bucket(60, Some(45.), None)]));
    cache.observe(key.clone(), 3, seen(Some("b"), QuotaCoverage::Patch, vec![]));
    cache.observe(key.clone(), 5, seen(Some("a"), QuotaCoverage::Patch, vec![]));
    assert!(!cache.observe(key.clone(), 6, seen(Some("a"), full(2), vec![bucket(60, Some(80.), None)])));
    cache.observe(key.clone(), 8, seen(Some("a"), full(7), vec![bucket(300, Some(25.), None)]));
    assert!(!cache.observe(key.clone(), 9, seen(Some("a"), full(6), vec![bucket(60, Some(80.), None)])));
    assert!(!cache.observe(key.clone(), 6, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(99.), None)])));
    assert!(!cache.observe(key.clone(), 10, QuotaObservation { availability: QuotaAvailability::SignedOut, ..seen(None, full(6), vec![]) }));
    assert_eq!(used(&cache), [(Some(25.), None)]);
}

#[test]
fn threshold_and_new_reset_without_a_percent_never_inherit_previous_usage() {
    let key = scope(Target::Local);
    let mut cache = QuotaCache::default();
    cache.observe(key.clone(), 10, seen(None, full(0), vec![bucket(300, Some(24.), Some(100)), bucket(10080, Some(10.), Some(500))]));
    let threshold = QuotaBucket { status: BucketStatus::Exhausted, ..bucket(10080, None, None) };
    cache.observe(key.clone(), 20, seen(None, QuotaCoverage::Patch, vec![bucket(300, None, Some(200)), threshold]));
    cache.observe(key.clone(), 30, seen(None, full(15), vec![bucket(300, Some(27.), Some(100))]));
    let entry = cache.entry(&key).unwrap();
    assert_eq!(used(&cache), [(None, Some(200)), (None, Some(500))]);
    assert_eq!(entry.reading(&entry.buckets[0], 30), Reading::Unavailable);
    assert_eq!(entry.reading(&entry.buckets[1], 30), Reading::Threshold(BucketStatus::Exhausted));
    cache.observe(key, 201, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(3.), None)]));
    assert_eq!(used(&cache)[0], (Some(3.), None));
}

#[test]
fn failed_read_then_partial_success_leaves_the_other_window_stale() {
    let key = scope(Target::Local);
    let mut cache = QuotaCache::default();
    cache.observe(key.clone(), 10, seen(None, full(0), vec![bucket(300, Some(24.), None), bucket(10080, Some(10.), None)]));
    cache.observe(key.clone(), 20, QuotaObservation { availability: QuotaAvailability::Failed { reason: "offline".into() }, ..seen(None, full(15), vec![]) });
    cache.observe(key.clone(), 25, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(32.), None)]));
    let entry = cache.entry(&key).unwrap();
    assert_eq!(entry.reading(&entry.buckets[0], 25), Reading::Percent { used: 32., stale: false });
    assert_eq!(entry.reading(&entry.buckets[1], 25), Reading::Percent { used: 10., stale: true });
    cache.observe(key.clone(), 30, QuotaObservation { blocked: Some(true), ..seen(None, QuotaCoverage::Patch, vec![]) });
    let entry = cache.entry(&key).unwrap();
    assert_eq!(entry.blocked, Some(true));
    assert_eq!(entry.reading(&entry.buckets[0], 30), Reading::Percent { used: 32., stale: true });
}

#[test]
fn feedback31_anonymous_full_read_splits_verified_pool_after_restart_and_drops_pin() {
    let local = scope(Target::Local);
    let wsl = scope(Target::wsl("guid", "Ubuntu", "dev"));
    let owner = verified_scope("user", "workspace", "plus").unwrap();
    let mut before = QuotaCache::default();
    let windows = |short, week| vec![bucket(300, Some(short), None), bucket(10080, Some(week), None)];
    for target in [&local, &wsl] {
        before.observe(target.clone(), 2, QuotaObservation { plan: Some("plus".into()), ..seen(Some(&owner), full(1), windows(12., 34.)) });
    }
    let old_pin = before.entry(&local).unwrap().pin().unwrap();
    let mut cache: QuotaCache = serde_json::from_slice(&serde_json::to_vec(&before).unwrap()).unwrap();
    assert!(cache.observe(local.clone(), 3, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(15.), None)])));
    assert_eq!(cache.entry(&local).unwrap().pin().as_ref(), Some(&old_pin));
    assert!(cache.observe(local.clone(), 5, QuotaObservation { availability: QuotaAvailability::Failed { reason: "offline".into() }, ..seen(None, full(4), vec![]) }));
    let entry = cache.entry(&local).unwrap();
    assert_eq!(entry.pin().as_ref(), Some(&old_pin));
    assert_eq!(entry.reading(&entry.buckets[0], 6), Reading::Percent { used: 15., stale: true });
    let prior = cache.entry(&wsl).unwrap().clone();
    assert!(cache.observe(local.clone(), 9, seen(None, full(8), windows(91., 78.))));
    let anonymous = cache.entry(&local).unwrap();
    assert!(anonymous.pin().is_none() && anonymous.plan.is_none());
    assert!(!anonymous.equivalent(&prior));
    assert_eq!(used(&cache), [(Some(91.), None), (Some(78.), None)]);
    assert_eq!(cache.entry(&wsl), Some(&prior));
    assert!(!cache.observe(local.clone(), 10, seen(Some(&owner), full(7), windows(55., 20.))));
    assert!(cache.observe(local.clone(), 11, seen(None, QuotaCoverage::Patch, vec![bucket(300, Some(95.), None)])));
    assert_eq!(cache.entry(&wsl), Some(&prior));
    assert_ne!(cache.entry(&local).unwrap().pin().as_ref(), Some(&old_pin));
}

#[test]
fn readings_from_a_future_clock_are_settled_and_no_longer_block_new_ones() {
    const HOUR: i64 = 3_600_000;
    let key = scope(Target::Local);
    let mut cache = QuotaCache::default();
    cache.observe(key.clone(), 2 * HOUR, seen(Some("a"), full(2 * HOUR), vec![bucket(300, Some(10.0), Some(9 * HOUR))]));
    let near = cache.clone();
    assert!(!cache.settle(2 * HOUR - 30_000, REFRESH_FLOOR_MS));
    assert_eq!(cache, near);
    assert!(cache.settle(HOUR, REFRESH_FLOOR_MS));
    assert!(!cache.settle(HOUR, REFRESH_FLOOR_MS));
    let entry = cache.entry(&key).unwrap();
    assert!(matches!(entry.reading(&entry.buckets[0], HOUR), Reading::Percent { stale: true, .. }));
    assert!(cache.observe(key, HOUR + 5, seen(Some("a"), full(HOUR + 1), vec![bucket(300, Some(70.0), Some(9 * HOUR))])));
    assert_eq!(used(&cache), [(Some(70.0), Some(9 * HOUR))]);
}

#[test]
fn a_block_lapses_after_the_exhausted_window_or_every_known_reset() {
    let key = scope(Target::Local);
    let mut blocked = seen(Some("a"), full(10), vec![bucket(300, Some(99.0), Some(900)), bucket(10080, Some(40.0), Some(9000))]);
    blocked.blocked = Some(true);
    let mut cache = QuotaCache::default();
    cache.observe(key.clone(), 10, blocked.clone());
    let entry = cache.entry(&key).unwrap();
    assert!(!entry.block_lapsed(901));
    assert!(entry.block_lapsed(9000));
    let mut spent = blocked.clone();
    spent.buckets[0].status = BucketStatus::Exhausted;
    let mut exhausted = QuotaCache::default();
    exhausted.observe(key.clone(), 10, spent);
    let entry = exhausted.entry(&key).unwrap();
    assert!(!entry.block_lapsed(899));
    assert!(entry.block_lapsed(900));
    blocked.buckets.iter_mut().for_each(|b| b.resets_at_ms = None);
    let mut undated = QuotaCache::default();
    undated.observe(key.clone(), 10, blocked);
    assert!(!undated.entry(&key).unwrap().block_lapsed(i64::MAX));
}

#[test]
fn a_clock_moved_back_keeps_the_pinned_account() {
    const HOUR: i64 = 3_600_000;
    let key = scope(Target::Local);
    let mut cache = QuotaCache::default();
    cache.observe(key.clone(), 2 * HOUR, seen(Some("a"), full(2 * HOUR), vec![bucket(300, Some(10.0), None)]));
    let pin = cache.entry(&key).unwrap().pin().unwrap();
    let profile = cache.profile(&key);
    assert!(cache.settle(HOUR, REFRESH_FLOOR_MS));
    assert_eq!(cache.entry(&key).unwrap().pin(), Some(pin.clone()));
    assert_eq!(cache.profile(&key), profile);
    assert!(cache.observe(key.clone(), HOUR + 5, seen(Some("a"), full(HOUR + 1), vec![bucket(300, Some(70.0), None)])));
    assert_eq!(cache.entry(&key).unwrap().pin(), Some(pin.clone()));
    assert!(cache.observe(key.clone(), HOUR + 900, seen(Some("b"), full(HOUR + 8), vec![bucket(300, Some(5.0), None)])));
    assert_ne!(cache.entry(&key).unwrap().pin(), Some(pin));
}
