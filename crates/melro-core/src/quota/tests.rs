use super::*;

fn bucket(minutes: u32, used: Option<f32>, resets_at: Option<i64>) -> QuotaBucket {
    QuotaBucket { id: "main".into(), name: None, window_minutes: Some(minutes), used_percent: used, status: BucketStatus::Normal, resets_at }
}

fn seen(account: Option<&str>, partial: bool, buckets: Vec<QuotaBucket>) -> QuotaObservation {
    QuotaObservation { account: account.map(Into::into), plan: None, availability: QuotaAvailability::Reported, buckets, partial }
}

fn scope(target: Target) -> QuotaScope {
    QuotaScope { provider: ProviderKind::Codex, target }
}

#[test]
fn sparse_update_keeps_the_other_window_and_known_reset() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), false, vec![bucket(300, Some(10.0), Some(900)), bucket(10080, Some(40.0), Some(9000))]));
    cache.observe(scope(Target::Local), 2, seen(None, true, vec![bucket(300, Some(12.0), None)]));
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert_eq!(entry.ordered().iter().map(|b| (b.used_percent, b.resets_at)).collect::<Vec<_>>(), [(Some(12.0), Some(900)), (Some(40.0), Some(9000))]);
}

#[test]
fn another_account_replaces_and_targets_never_merge() {
    let mut cache = QuotaCache::default();
    cache.observe(scope(Target::Local), 1, seen(Some("a"), false, vec![bucket(300, Some(90.0), None)]));
    cache.observe(scope(Target::wsl("Ubuntu")), 2, seen(Some("b"), false, vec![bucket(300, Some(5.0), None)]));
    assert_eq!(cache.entry(&scope(Target::Local)).unwrap().buckets[0].used_percent, Some(90.0));
    cache.observe(scope(Target::Local), 3, seen(Some("c"), true, vec![bucket(10080, Some(1.0), None)]));
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert_eq!((entry.buckets.len(), entry.account.as_deref()), (1, Some("c")));
}

#[test]
fn readings_are_honest() {
    let mut cache = QuotaCache::default();
    let exhausted = QuotaBucket { status: BucketStatus::Exhausted, ..bucket(60, None, None) };
    cache.observe(scope(Target::Local), 1_000, seen(None, false, vec![bucket(300, Some(0.0), Some(10)), bucket(10080, Some(100.0), Some(9_999_999)), bucket(1, None, None), exhausted]));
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
    cache.observe(scope(Target::Local), 1, seen(None, false, vec![bucket(300, Some(10.0), None)]));
    cache.observe(scope(Target::Local), 2, QuotaObservation { availability: QuotaAvailability::Failed { reason: "offline".into() }, ..seen(None, false, vec![]) });
    let entry = cache.entry(&scope(Target::Local)).unwrap();
    assert_eq!(entry.reading(&entry.buckets[0], 3), Reading::Percent { used: 10.0, stale: true });
    assert_eq!(entry.observed_at, 1);
}
