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
    QuotaScope { provider: ProviderKind::Codex, target }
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
    cache.observe(scope(Target::Local), 4, QuotaObservation { blocked: Some(false), ..seen(Some("a"), full(2), vec![]) });
    assert_eq!(cache.entry(&scope(Target::Local)).unwrap().blocked, Some(true));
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
