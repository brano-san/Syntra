use super::*;

fn manual(e: &mut Engine, scope: &QuotaScope, request: u64) {
    e.effect(Effect::RefreshQuota { login: scope.login, provider: scope.provider, target: scope.target.clone(), profile: e.quota.profile(scope), request });
}

fn observation(account: &str, coverage: QuotaCoverage, percent: f32) -> AgentEvent {
    let bucket = QuotaBucket { id: "5h".into(), name: None, window_minutes: Some(300), used_percent: Some(percent), status: BucketStatus::Normal, resets_at_ms: None };
    AgentEvent::Quota(QuotaObservation { account: Some(account.into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], coverage, blocked: None })
}

#[test]
fn one_row_calls_exactly_one_adapter_on_the_requested_target() {
    let (mut e, log) = engine();
    let local = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Claude);
    let remote = Target::wsl("guid", "Ubuntu", "user");
    let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: remote.clone() };
    let before = log.host.lock().unwrap().len();
    manual(&mut e, &scope, 1);
    assert_eq!(log.host.lock().unwrap().len(), before);
    assert!(!e.hosts.contains_key(&remote));

    e.connect(remote.clone());
    let generation = e.hosts[&remote].generation;
    e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), ..facts() } });
    log.refresh_connections.lock().unwrap().clear();
    manual(&mut e, &scope, 2);
    manual(&mut e, &scope, 3);
    let probes: Vec<_> = e.processes.iter().filter(|(_, p)| p.probe_until.is_some()).collect();
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].1.scope, scope);
    let connection = *probes[0].0;
    e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    assert_eq!(*log.refresh_connections.lock().unwrap(), [connection]);
    assert!(e.checks.is_empty());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaChecked { request: 2, success: true })));
    let local_scope = e.sessions[&A].scope();
    manual(&mut e, &local_scope, 4);
    assert_eq!(*log.refresh_connections.lock().unwrap(), [connection, local]);
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn removing_a_list_entry_stops_polling_without_detaching_the_chat() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    e.window = true;
    assert!(e.quota_deadline().is_some());
    let calls = log.refresh.load(Ordering::Acquire);
    e.settings.hidden_logins.push(scope.clone());
    e.disable_usage();
    assert!(e.quota_deadline().is_none());
    e.read_usage(scope.clone(), true);
    assert_eq!(log.refresh.load(Ordering::Acquire), calls);
    assert_eq!(e.sessions[&A].scope(), scope);
    e.settings.hidden_logins.clear();
    assert!(e.quota_deadline().is_some());
}

#[test]
fn timer_prefers_push_and_merges_manual_refresh_on_resume() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    e.window = true;
    assert_eq!(e.settings.refresh_interval(), 15);
    for minutes in Settings::REFRESH_INTERVALS {
        e.settings.refresh_minutes = minutes;
        let delta = e.quota_deadline().unwrap().duration_since(e.now).as_secs();
        let base = u64::from(minutes) * 60;
        assert!((base..base + 15).contains(&delta));
    }
    e.settings.refresh_minutes = 5;
    advance(&mut e, 280_000);
    event(&mut e, A, observation("first", QuotaCoverage::Patch, 52.));
    advance(&mut e, 40_000);
    assert_eq!(log.refresh.load(Ordering::Acquire), 1);
    e.settings.auto_refresh = false;
    assert_eq!(e.quota_deadline(), None);
    advance(&mut e, 3_600_000);
    e.window = false;
    e.settings.auto_refresh = true;
    advance(&mut e, 3_600_000);
    assert_eq!(log.refresh.load(Ordering::Acquire), 1);
    log.hold_refresh.store(true, Ordering::Release);
    e.window = true;
    e.tick();
    let asked_ms = e.ms;
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaPolling { scope: polled, .. } if polled == &scope)));
    manual(&mut e, &scope, 5);
    e.tick();
    assert_eq!(*log.refresh_connections.lock().unwrap(), [conn, conn]);
    advance(&mut e, 10);
    event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 52.));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaChecked { request: 5, success: true })));
    assert_eq!(e.quota.entry(&scope).unwrap().observed_at_ms, e.ms);
    assert!(e.checks.is_empty());
}

#[test]
fn usage_is_not_polled_when_the_cli_does_not_offer_it() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for unsupported in [false, true] {
            let (mut e, log) = engine();
            log.usage_unsupported.store(unsupported, Ordering::Release);
            start(&mut e, &log, A, provider);
            e.window = true;
            let before = log.refresh.load(Ordering::Acquire);
            assert_eq!(e.quota_deadline().is_none(), unsupported, "{provider:?}");
            advance(&mut e, 3_600_000);
            assert_eq!(log.refresh.load(Ordering::Acquire) == before, unsupported, "{provider:?}");
        }
    }
}

#[test]
fn switched_profile_disabled_provider_and_signed_out_never_accept_old_replies() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    event(&mut e, A, observation("first", QuotaCoverage::Patch, 52.));
    let old = e.quota.profile(&scope);
    log.hold_refresh.store(true, Ordering::Release);
    let asked_ms = e.ms;
    manual(&mut e, &scope, 6);
    advance(&mut e, 5);
    event(&mut e, A, observation("second", QuotaCoverage::Patch, 52.));
    assert_ne!(old, e.quota.profile(&scope));
    e.check_usage(scope.clone(), old, 7);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 92.));
    assert_eq!(e.quota.entry(&scope).unwrap().account.as_deref(), Some("second"));
    let asked_ms = e.ms;
    manual(&mut e, &scope, 8);
    let mut settings = e.settings.clone();
    settings.codex = false;
    e.effect(Effect::SaveSettings(Box::new(settings.clone())));
    event(&mut e, A, observation("second", QuotaCoverage::Patch, 1.));
    settings.codex = true;
    e.effect(Effect::SaveSettings(Box::new(settings)));
    event(&mut e, A, observation("second", QuotaCoverage::Full { asked_ms }, 99.));
    assert_eq!(e.quota.entry(&scope).unwrap().buckets[0].bucket.used_percent, Some(52.));
    for id in [6, 7, 8] {
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaChecked { request, success: false } if *request == id)));
    }
    event(&mut e, A, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None }));
    e.window = true;
    advance(&mut e, 3_600_000);
    manual(&mut e, &scope, 9);
    assert_eq!(log.refresh.load(Ordering::Acquire), 3);
    assert!(e.quota_deadline().is_none());
    assert!(e.quota.entry(&scope).unwrap().buckets.is_empty());
}

#[test]
fn timeout_enforces_backoff_and_ignores_a_late_result() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    let asked_ms = e.ms;
    log.hold_refresh.store(true, Ordering::Release);
    manual(&mut e, &scope, 10);
    advance(&mut e, 16_000);
    assert!(e.checks.is_empty());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaCooldown { scope: key, until } if key == &scope && *until == e.now + Duration::from_secs(60))));
    event(&mut e, A, observation("old", QuotaCoverage::Full { asked_ms }, 99.));
    assert!(e.quota.entry(&scope).unwrap().buckets.is_empty());
    manual(&mut e, &scope, 11);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    advance(&mut e, 60_001);
    manual(&mut e, &scope, 12);
    assert_eq!(log.refresh.load(Ordering::Acquire), 3);
    advance(&mut e, 76_001);
    manual(&mut e, &scope, 13);
    assert_eq!(log.refresh.load(Ordering::Acquire), 3);
}

fn with_reset(reset: i64, coverage: QuotaCoverage) -> AgentEvent {
    let mut event = observation("verified:user:org:plan", coverage, 55.);
    if let AgentEvent::Quota(q) = &mut event {
        q.buckets[0].resets_at_ms = Some(reset);
    }
    event
}

#[test]
fn reset_is_checked_once_on_resume_even_when_provider_repeats_the_old_deadline() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    let reset = e.ms + 80_000;
    e.window = true;
    event(&mut e, A, with_reset(reset, QuotaCoverage::Patch));
    assert_eq!(e.quota_deadline(), Some(e.now + Duration::from_secs(80)));
    e.window = false;
    assert_eq!(e.quota_deadline(), None);
    advance(&mut e, 90_000);
    assert_eq!(log.refresh.load(Ordering::Acquire), 1);
    e.window = true;
    e.settings.auto_refresh = false;
    e.tick();
    assert_eq!(e.quota_deadline(), None);
    log.hold_refresh.store(true, Ordering::Release);
    e.settings.auto_refresh = true;
    e.tick();
    let asked_ms = e.ms;
    let scope = e.sessions[&A].scope();
    manual(&mut e, &scope, 42);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    advance(&mut e, 100);
    event(&mut e, A, with_reset(reset, QuotaCoverage::Full { asked_ms }));
    assert!(e.checks.is_empty());
    advance(&mut e, 60_001);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    e.processes.get_mut(&conn).unwrap().members.clear();
    assert_eq!(e.quota_deadline(), None);
}

#[test]
fn confirmed_equivalents_share_one_reset_check_and_removed_profiles_cannot_poll() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    let other = start(&mut e, &log, B, ProviderKind::Claude);
    let scope = QuotaScope { login: Some(44), ..e.sessions[&A].scope() };
    e.settings.logins.push(syntra_core::quota::SavedLogin { scope: scope.clone(), name: "work".into(), preferred: false });
    e.processes.get_mut(&other).unwrap().scope = scope.clone();
    e.window = true;
    let reset = e.ms + 120_000;
    event(&mut e, A, with_reset(reset, QuotaCoverage::Patch));
    let AgentEvent::Quota(seen) = with_reset(reset, QuotaCoverage::Patch) else { unreachable!() };
    e.observe_usage(other, scope.clone(), seen);
    assert_eq!(e.quota.entries().len(), 2);
    log.hold_refresh.store(true, Ordering::Release);
    advance(&mut e, 120_000);
    let local = e.sessions[&A].scope();
    manual(&mut e, &local, 52);
    manual(&mut e, &scope, 53);
    e.tick();
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    advance(&mut e, 15_001);
    for id in [52, 53] {
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::QuotaChecked { request, success: false } if *request == id)));
    }
    for entry in e.quota.entries() {
        assert!(matches!(entry.reading(&entry.buckets[0], e.ms), syntra_core::quota::Reading::AwaitingReset));
    }
    e.settings.logins.clear();
    e.disable_usage();
    e.read_usage(scope.clone(), true);
    manual(&mut e, &scope, 54);
    assert_eq!(log.refresh.load(Ordering::Acquire), 2);
    assert!(e.checks.is_empty());
}

#[test]
fn timeout_marks_last_measurement_stale_in_the_saved_cache() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    event(&mut e, A, observation("first", QuotaCoverage::Patch, 45.));
    log.hold_refresh.store(true, Ordering::Release);
    advance(&mut e, 1000);
    manual(&mut e, &scope, 70);
    advance(&mut e, 15_001);
    let entry = e.quota.entry(&scope).unwrap();
    assert_eq!(entry.reading(&entry.buckets[0], e.ms), syntra_core::quota::Reading::Percent { used: 45., stale: true });
    assert!(log.store.lock().unwrap().iter().any(|(_, write)| matches!(write, Write::Quota(cache) if cache == &e.quota)));
}

#[test]
fn a_clock_moved_back_keeps_usage_fresh_without_repeated_checks() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    e.window = true;
    log.hold_refresh.store(true, Ordering::Release);
    manual(&mut e, &scope, 1);
    let asked_ms = e.ms;
    event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 40.));
    e.ms -= 3_600_000;
    let before = log.refresh.load(Ordering::Acquire);
    advance(&mut e, 16 * 60_000);
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
    let asked_ms = e.ms;
    advance(&mut e, 10);
    event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 70.));
    let entry = e.quota.entry(&scope).unwrap();
    assert_eq!(entry.buckets[0].bucket.used_percent, Some(70.));
    assert_eq!(entry.observed_at_ms, e.ms);
    for _ in 0..59 {
        advance(&mut e, 1000);
    }
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
}

#[test]
fn a_small_clock_step_back_accepts_the_reply_without_repeated_checks() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let scope = e.sessions[&A].scope();
    e.window = true;
    log.hold_refresh.store(true, Ordering::Release);
    let at = e.ms + 16 * 60_000;
    e.quota.observe(
        scope.clone(),
        at + 50_000,
        QuotaObservation {
            account: Some("first".into()),
            plan: None,
            availability: QuotaAvailability::Reported,
            buckets: vec![QuotaBucket { id: "5h".into(), name: None, window_minutes: Some(300), used_percent: Some(40.), status: BucketStatus::Normal, resets_at_ms: None }],
            coverage: QuotaCoverage::Full { asked_ms: at + 50_000 },
            blocked: None,
        },
    );
    let before = log.refresh.load(Ordering::Acquire);
    advance(&mut e, 16 * 60_000);
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
    let asked_ms = e.ms;
    event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 70.));
    assert_eq!(e.quota.entry(&scope).unwrap().buckets[0].bucket.used_percent, Some(70.));
    for _ in 0..55 {
        advance(&mut e, 1000);
    }
    assert_eq!(log.refresh.load(Ordering::Acquire), before + 1);
}

#[test]
fn a_reply_after_a_timeout_and_a_clock_moved_back_is_accepted() {
    for back in [30_000, 3_600_000] {
        let (mut e, log) = engine();
        start(&mut e, &log, A, ProviderKind::Codex);
        let scope = e.sessions[&A].scope();
        log.hold_refresh.store(true, Ordering::Release);
        let first = e.ms;
        event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms: first }, 40.));
        advance(&mut e, 61_000);
        manual(&mut e, &scope, 1);
        let late = e.ms;
        advance(&mut e, 16_000);
        advance(&mut e, 61_000);
        e.ms = late - back;
        manual(&mut e, &scope, 2);
        let asked_ms = e.ms;
        event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms: late }, 99.));
        advance(&mut e, 10);
        event(&mut e, A, observation("first", QuotaCoverage::Full { asked_ms }, 70.));
        assert_eq!(e.quota.entry(&scope).unwrap().buckets[0].bucket.used_percent, Some(70.), "{back}");
    }
}
