use super::*;

fn reading(reset: i64, percent: f32) -> QuotaCache {
    let mut q = QuotaCache::default();
    let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: Target::Local };
    let bucket = QuotaBucket { id: "main".into(), name: None, window_minutes: Some(300), used_percent: Some(percent), status: BucketStatus::Normal, resets_at_ms: Some(reset) };
    q.observe(scope, 1000, QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], coverage: QuotaCoverage::Patch, blocked: None });
    q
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
    app.utc_offset_ms = 3600000;
    assert!(!bar.current(&app, lang, 2000));
    app.limits_bar = Some(bar);
    app.replace_quota(reading(80_000, 45.));
    assert!(app.limits_bar.is_none());
    assert!(Toolbar::new(&app, lang, 2000).help.contains("45%"));
}
