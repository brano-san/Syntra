#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;

fn cache(who: &str, observed: i64, deadline: Option<i64>) -> QuotaCache {
    let mut q = QuotaCache::default();
    let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: Target::Local };
    let bucket = QuotaBucket { id: "main".into(), name: None, window_minutes: Some(300), used_percent: Some(90.), status: BucketStatus::Warning, resets_at_ms: deadline };
    q.observe(scope, observed, QuotaObservation { account: Some(who.into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], coverage: QuotaCoverage::Patch, blocked: None });
    q
}

fn schedule() -> (App, Arc<Reset>) {
    let mut app = App::new(false);
    app.replace_quota(cache("first", 10, Some(10_000)));
    let e = &app.quota.entries()[0];
    let row = app.reminder_row(e, &e.buckets[0], String::new(), 20, false);
    let Action::QuotaReminder(key, true) = row.action else { panic!() };
    app.set_reminder(key.clone(), true, 20);
    (app, key)
}

#[test]
fn sleep_and_clock_changes_trigger_one_notice_and_no_automatic_request() {
    let (mut app, key) = schedule();
    let now = Instant::now();
    app.set_reminder(key.clone(), true, 20);
    assert_eq!(app.resets.pending.len(), 1);
    assert_eq!(app.poll_resets(9990, now, true), Some(Duration::from_millis(10)));
    app.notification_access(notifications::Access::Unavailable);
    app.attention.event(&Event::Focus(false));
    assert_eq!(app.poll_resets(20_000, now, true), None);
    assert!(app.resets.notice.is_none());
    assert_eq!(app.resets.pending.len(), 1);
    app.attention.event(&Event::Focus(true));
    assert_eq!(app.poll_resets(20_000, now, false), None);
    assert_eq!(app.poll_resets(20_000, now, true), Some(Duration::from_secs(12)));
    assert!(app.resets.pending.is_empty());
    assert!(app.take_effects().is_empty());
    app.checks.insert(key.scope.clone(), Check::Pending(3, now));
    app.check_reset(key.clone());
    assert!(app.resets.notice.is_some());
    assert!(app.take_effects().is_empty());
    app.checks.clear();
    app.check_reset(key.clone());
    app.check_reset(key.clone());
    let requests = app.take_effects();
    assert!(matches!(requests.as_slice(), [Effect::RefreshQuota { provider: ProviderKind::Codex, target: Target::Local, profile, .. }] if *profile == key.profile));
    app.set_reminder(key, true, 20);
    assert_eq!(app.poll_resets(10_001, now, true), None);
}

#[test]
fn cancelling_changing_profile_and_disabling_prevent_old_notifications() {
    let now = Instant::now();
    let (mut app, key) = schedule();
    app.set_reminder(key.clone(), false, 20);
    assert_eq!(app.poll_resets(12_000, now, true), None);
    app.set_reminder(key.clone(), true, 30);
    app.replace_quota(cache("second", 31, Some(10_000)));
    app.set_reminder(key, true, 32);
    assert_eq!(app.poll_resets(12_000, now, true), None);
    let (mut app, _) = schedule();
    app.settings.codex = false;
    assert_eq!(app.poll_resets(12_000, now, true), None);
    let (mut app, old) = schedule();
    app.poll_resets(12_000, now, true);
    app.replace_quota(cache("new", 40, Some(30_000)));
    app.check_reset(old);
    assert!(app.resets.notice.is_none());
    assert!(app.take_effects().is_empty());
}

#[test]
fn refreshed_window_preserves_only_a_due_reminder_for_the_same_profile() {
    for update in [9999, 10_000, 10_001] {
        let (mut app, key) = schedule();
        let now = Instant::now();
        let mut next = app.quota.clone();
        let observation = |deadline| QuotaObservation {
            account: Some("first".into()),
            plan: None,
            availability: QuotaAvailability::Reported,
            buckets: vec![QuotaBucket { id: "main".into(), name: None, window_minutes: Some(300), used_percent: Some(0.), status: BucketStatus::Normal, resets_at_ms: Some(deadline) }],
            coverage: QuotaCoverage::Patch,
            blocked: None,
        };
        next.observe(key.scope.clone(), update, observation(30_000));
        app.replace_quota(next.clone());
        assert_eq!(app.poll_resets(11_000, now, false), None);
        app.poll_resets(12_000, now, true);
        assert_eq!(app.resets.notice.is_some(), update >= key.deadline);
        next.observe(key.scope.clone(), 13_000, observation(31_000));
        app.replace_quota(next);
        assert_eq!(app.resets.notice.is_some(), update >= key.deadline);
        assert!(app.take_effects().is_empty());
        assert_eq!(app.poll_resets(14_000, now + Duration::from_secs(13), true), None);
        app.set_reminder(key, true, 20);
        assert!(app.resets.pending.is_empty());
    }
}

#[test]
fn stale_and_undated_windows_cannot_start_a_reminder() {
    let mut app = App::new(false);
    for deadline in [Some(1), Some(2 * STALE_AFTER_MS), None] {
        app.replace_quota(cache("first", 0, deadline));
        let e = &app.quota.entries()[0];
        let row = app.reminder_row(e, &e.buckets[0], String::new(), STALE_AFTER_MS + 5, false);
        assert_eq!(row.action, Action::Disabled);
    }
}

#[test]
fn removing_a_profile_deletes_its_reminders() {
    let (mut app, key) = schedule();
    app.settings.logins.push(syntra_core::quota::SavedLogin { scope: key.scope.clone(), name: "Team".into(), preferred: false });
    app.edit_account(accounts::Edit::Confirm(key.scope.clone()));
    app.edit_account(accounts::Edit::Remove(key.scope.clone()));
    assert_eq!(app.settings.hidden_logins, std::slice::from_ref(&key.scope));
    assert!(app.resets.pending.is_empty());
    app.settings.hidden_logins.clear();
    app.attention.event(&Event::Focus(false));
    app.remind_resets(12_000);
    assert!(alerts(&mut app).is_empty());
}

fn alerts(app: &mut App) -> Vec<notifications::Alert> {
    std::iter::from_fn(|| app.next_notification()).filter_map(|request| if let notifications::Request::Show(alert) = request { Some(alert) } else { None }).collect()
}

#[test]
fn a_background_window_sends_one_system_notification_per_deadline() {
    let (mut app, _) = schedule();
    assert_eq!(app.remind_resets(9_000), Some(10_000));
    assert_eq!(app.remind_resets(10_000), None);
    assert!(alerts(&mut app).is_empty());
    app.attention.event(&Event::Visible(false));
    assert_eq!(app.remind_resets(9_999), Some(10_000));
    assert!(alerts(&mut app).is_empty());
    for now in [10_000, 10_001, 90_000] {
        assert_eq!(app.remind_resets(now), None);
        app.poll_resets(now, Instant::now(), true);
    }
    let sent = alerts(&mut app);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].destination.is_none());
    assert!(sent[0].title.starts_with("Codex · ") && sent[0].title.contains(Lang(false).t(L::Local)), "{sent:?}");
    assert!(sent[0].body.contains("estimated") && sent[0].body.contains("not been checked"));
    assert!(app.attention_pending());
    app.attention.event(&Event::Visible(true));
    assert!(app.poll_resets(90_001, Instant::now(), true).is_none());
    assert!(app.resets.notice.is_none());
    assert!(app.take_effects().is_empty());
}

#[test]
fn disabled_provider_changed_profile_and_disabled_notifications_send_nothing() {
    for case in 0..4 {
        let (mut app, key) = schedule();
        app.attention.event(&Event::Focus(false));
        match case {
            0 => app.settings.codex = false,
            1 => app.replace_quota(cache("second", 31, Some(10_000))),
            2 => app.settings.notifications.desktop = false,
            _ => app.settings.hidden_logins.push(key.scope.clone()),
        }
        app.remind_resets(12_000);
        assert!(alerts(&mut app).is_empty(), "{case}");
    }
}
