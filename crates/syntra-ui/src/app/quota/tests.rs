use super::*;

fn reading(reset: i64, percent: f32) -> QuotaCache {
    let mut q = QuotaCache::default();
    let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: Target::Local };
    let bucket = QuotaBucket { id: "main".into(), name: None, window_minutes: Some(300), used_percent: Some(percent), status: BucketStatus::Normal, resets_at_ms: Some(reset) };
    q.observe(scope, 1000, QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], coverage: QuotaCoverage::Patch, blocked: None });
    q
}

#[test]
fn antigravity_counts_and_reset_times_are_distinct_from_percentages() {
    let mut app = App::new(false);
    app.settings.acp.insert(AcpAgent::Antigravity);
    let mut cache = QuotaCache::default();
    let scope = QuotaScope { login: None, provider: ProviderKind::ANTIGRAVITY, target: Target::Local };
    let count = QuotaBucket { id: "3p-weekly".into(), name: Some("Claude and GPT".into()), window_minutes: Some(10080), used_percent: None, status: BucketStatus::Remaining(7), resets_at_ms: Some(20000) };
    let fraction = QuotaBucket { id: "gemini-5h".into(), name: Some("Gemini Models".into()), window_minutes: Some(300), used_percent: Some(30.), status: BucketStatus::Normal, resets_at_ms: None };
    cache.observe(scope.clone(), 1000, QuotaObservation { account: Some("agy:1".into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![count, fraction], coverage: QuotaCoverage::Full { asked_ms: 900 }, blocked: Some(false) });
    app.replace_quota(cache);
    let q = app.quota.entry(&scope).unwrap();
    let m = q.buckets.iter().find(|m| m.bucket.id == "3p-weekly").unwrap();
    let reading = q.reading(m, 2000);
    assert_eq!(reading, Reading::Remaining { count: 7, stale: false });
    assert!(q.pin().is_some());
    assert_eq!(effective_reading(reading, true), Reading::Remaining { count: 7, stale: true });
    assert_eq!(q.reading(m, 20000), Reading::AwaitingReset);
    for l in [Lang(true), Lang(false)] {
        assert!(!percent(l, reading).contains('%'));
        let bar = Toolbar::new(&app, l, 2000);
        assert!(bar.help.contains("Gemini Models") && bar.help.contains("Claude and GPT"), "{}", bar.help);
    }
}

#[test]
fn toolbar_refreshes_at_displayed_minute_and_reading_boundaries() {
    let mut app = App::new(false);
    let lang = Lang(false);
    app.replace_quota(reading(90_500, 35.));
    let before = Toolbar::new(&app, lang, 29_000);
    assert!(before.current(&app, lang, 30_499));
    assert!(!before.current(&app, lang, 30_500));
    let later = Toolbar::new(&app, lang, 30_500);
    assert_ne!(before.help, later.help);
    assert!(later.current(&app, lang, 60_999));
    assert!(!later.current(&app, lang, 61_000));
    assert!(!Toolbar::new(&app, lang, 90_499).current(&app, lang, 90_500));
    app.replace_quota(reading(86_500_000, 35.));
    let threshold = STALE_AFTER_MS + 1000;
    assert!(!Toolbar::new(&app, lang, threshold).current(&app, lang, threshold + 1));
    assert!(!Toolbar::new(&app, lang, 86_399_999).current(&app, lang, 86_400_000));
}

#[test]
fn toolbar_tracks_source_locale_and_provider_changes() {
    let mut app = App::new(false);
    let lang = Lang(false);
    let old = Toolbar::new(&app, lang, 2000);
    assert!(old.current(&app, lang, 2000));
    assert!(!old.current(&app, Lang(true), 2000));
    app.setup.insert((ProviderKind::Codex, Target::Local, None), ProviderSetup::Checking);
    assert!(!old.current(&app, lang, 2000));
    app.replace_quota(reading(80_000, 35.));
    let bar = Toolbar::new(&app, lang, 2000);
    assert!(bar.help.contains("35%"));
    app.settings.codex = false;
    assert!(!bar.current(&app, lang, 2000));
    app.settings.codex = true;
    app.zone = Zone::fixed(3600000);
    assert!(!bar.current(&app, lang, 2000));
    app.limits_bar = Some(bar);
    app.replace_quota(reading(80_000, 45.));
    assert!(app.limits_bar.is_none());
    assert!(Toolbar::new(&app, lang, 2000).help.contains("45%"));
}

#[test]
fn feedback31_confirmed_shared_pool_pins_offline_dual_and_account_change() {
    let mut app = App::new(false);
    app.settings.claude = false;
    let lang = Lang(false);
    let provider = ProviderKind::Codex;
    let local = QuotaScope { login: None, provider, target: Target::Local };
    let linux = QuotaScope { login: None, provider, target: Target::wsl("guid", "Ubuntu", "dev") };
    app.targets = vec![Target::Local, linux.target.clone()];
    let observation = |user, pct| QuotaObservation {
        account: verified_scope(user, "org", "plus"),
        plan: Some("plus".into()),
        availability: QuotaAvailability::Reported,
        buckets: [("short", 300, pct), ("week", 10080, 11.)].map(|(id, window, used)| QuotaBucket { id: id.into(), name: None, window_minutes: Some(window), used_percent: Some(used), status: BucketStatus::Normal, resets_at_ms: None }).into(),
        coverage: QuotaCoverage::Patch,
        blocked: None,
    };
    let mut cache = QuotaCache::default();
    cache.observe(local.clone(), 1, observation("private-A", 20.));
    cache.observe(linux.clone(), 2, observation("private-A", 25.));
    app.replace_quota(cache.clone());
    let linux_pin = cache.entry(&linux).unwrap().pin().unwrap();
    assert_eq!(app.usage_groups(provider).len(), 1);
    assert_eq!(app.bar_scope(provider, Some(&linux_pin)), (local.clone(), true));
    app.refresh_group(Some(provider));
    assert_eq!(app.usage_batch.as_ref().unwrap().total, 1);
    app.toggle_quota_pin(Some(linux_pin));
    let one = Toolbar::new(&app, lang, 100);
    assert_eq!(one.groups.len(), 1);
    assert_eq!(one.groups[0].gauges.len(), 2);
    assert!(one.help.contains("25%"));
    assert!(!one.help.contains("private-A"));
    cache.observe(local.clone(), 3, observation("private-B", 39.));
    app.replace_quota(cache.clone());
    assert_eq!(app.usage_groups(provider).len(), 2);
    app.toggle_quota_pin(cache.entry(&local).unwrap().pin());
    let dual = Toolbar::new(&app, lang, 100);
    assert_eq!(dual.groups.len(), 2);
    assert_ne!(dual.groups[0].alias, dual.groups[1].alias);
    assert!(dual.groups[0].offline);
    assert!(matches!(dual.groups[0].gauges[0].reading, Reading::Percent { stale: true, .. }));
    assert!(!dual.groups[1].offline);
    let settings = serde_json::to_string(&app.settings).unwrap();
    assert!(!settings.contains("private-"));
    app.settings = serde_json::from_str(&settings).unwrap();
    assert!(dual.current(&app, lang, 100));
    cache.observe(linux.clone(), 10, observation("private-C", 66.));
    assert!(!cache.observe(linux, 9, observation("private-A", 84.)));
    app.replace_quota(cache);
    assert!(!dual.current(&app, lang, 100));
    let changed = Toolbar::new(&app, lang, 100);
    assert!(changed.groups[0].gauges.is_empty());
    assert!(!changed.help.contains("66%"));
    assert!(changed.help.contains("39%"));
    app.toggle_quota_pin(None);
    assert!(app.settings.quota_pins.is_empty());
    assert_eq!(Toolbar::new(&app, lang, 100).groups.len(), 1);
}

#[test]
fn feedback31_ambiguous_names_do_not_bind_across_targets_or_reuse_pins() {
    let mut app = App::new(false);
    let provider = ProviderKind::Codex;
    let mut cache = QuotaCache::default();
    for target in [Target::Local, Target::wsl("guid", "Ubuntu", "dev")] {
        cache.observe(
            QuotaScope { login: None, provider, target },
            1,
            QuotaObservation {
                account: Some("same@example.test".into()),
                plan: None,
                availability: QuotaAvailability::Reported,
                buckets: vec![QuotaBucket { id: "main".into(), name: None, window_minutes: Some(300), used_percent: Some(33.), status: BucketStatus::Normal, resets_at_ms: None }],
                coverage: QuotaCoverage::Patch,
                blocked: None,
            },
        );
    }
    assert_ne!(cache.entries()[0].pin().unwrap().identity, cache.entries()[1].pin().unwrap().identity);
    app.replace_quota(cache);
    assert_eq!(app.usage_groups(provider).len(), 2);
    app.toggle_quota_pin(app.quota.entries()[0].pin());
    app.setup.insert((provider, Target::Local, None), ProviderSetup::SignedOut { version: None, executable: "codex".into(), command: "login".into() });
    let signed_out = Toolbar::new(&app, Lang(false), 100);
    assert!(signed_out.groups[0].gauges.is_empty());
    assert!(!signed_out.help.contains("example.test"));
}

#[test]
fn a_blocked_account_shows_its_reset_and_waits_for_a_check_afterwards() {
    let mut app = App::new(false);
    let lang = Lang(false);
    let mut cache = reading(3_600_000, 99.);
    let scope = cache.entries()[0].scope.clone();
    cache.observe(scope.clone(), 2000, QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: vec![], coverage: QuotaCoverage::Patch, blocked: Some(true) });
    app.replace_quota(cache);
    let before = Toolbar::new(&app, lang, 3000);
    let gauge = |bar: &Toolbar| bar.groups.iter().find(|g| g.provider == ProviderKind::Codex).unwrap().gauges[0].reading;
    assert_eq!(gauge(&before), Reading::Threshold(BucketStatus::Exhausted));
    assert!(before.help.contains(lang.t(L::Blocked)));
    assert!(before.help.contains(lang.t(L::ResetsIn)), "{}", before.help);
    assert!(before.ticking);
    let after = Toolbar::new(&app, lang, 7_200_000);
    assert_eq!(gauge(&after), Reading::AwaitingReset);
    assert!(!after.help.contains(lang.t(L::Blocked)));
    assert!(!app.quota_rows(Some(&scope)).iter().any(|row| row.name == lang.t(L::Blocked)));
}

#[test]
fn an_exhausted_third_window_is_shown_before_the_usual_two() {
    let mut app = App::new(false);
    let lang = Lang(false);
    let mut cache = reading(20_000_000, 40.);
    let scope = cache.entries()[0].scope.clone();
    let bucket = |id: &str, name: Option<&str>, minutes, percent, reset| QuotaBucket {
        id: id.into(),
        name: name.map(Into::into),
        window_minutes: Some(minutes),
        used_percent: Some(percent),
        status: if percent >= 100. { BucketStatus::Exhausted } else { BucketStatus::Normal },
        resets_at_ms: Some(reset),
    };
    let buckets = vec![bucket("five", None, 300, 40., 20_000_000), bucket("week", None, 10080, 30., 30_000_000), bucket("opus", Some("Opus"), 10080, 100., 3_600_000)];
    cache.observe(scope, 2000, QuotaObservation { account: Some("other".into()), plan: None, availability: QuotaAvailability::Reported, buckets, coverage: QuotaCoverage::Full { asked_ms: 2000 }, blocked: Some(true) });
    app.replace_quota(cache);
    let bar = |now| {
        let bar = Toolbar::new(&app, lang, now);
        let group = bar.groups.into_iter().find(|g| g.provider == ProviderKind::Codex).unwrap();
        (group.gauges.iter().map(|g| (g.window.clone(), g.reading)).collect::<Vec<_>>(), bar.help)
    };
    let (gauges, help) = bar(3000);
    assert_eq!(gauges[0].1, Reading::Threshold(BucketStatus::Exhausted));
    assert!(help.contains("Opus"), "{help}");
    let (gauges, help) = bar(3_700_000);
    assert_eq!(gauges.len(), 2);
    assert!(gauges.iter().any(|(window, reading)| window.contains("Opus") && *reading == Reading::AwaitingReset), "{gauges:?}");
    assert!(help.contains("Opus"), "{help}");
}
