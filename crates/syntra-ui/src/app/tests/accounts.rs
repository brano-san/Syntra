use super::*;

#[test]
fn selecting_a_profile_keeps_the_draft_and_never_switches_a_started_chat() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut scope = a.chats[&id].meta.quota_scope();
    scope.login = Some(54);
    a.settings.logins.push(SavedLogin { scope: scope.clone(), preferred: false, name: "Studio".into() });
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.insert("private draft", false);
    c.started = false;
    a.choose(id, Choice::Login(scope.login));
    let current = a.current().unwrap();
    let chat = a.chats.get_mut(&current).unwrap();
    assert_eq!(chat.editor.draft.text, "private draft");
    assert_eq!(chat.meta.quota_scope(), scope);
    chat.started = true;
    a.choose(current, Choice::Login(None));
    assert_eq!(a.chats[&current].meta.quota_scope(), scope);
    a.edit_account(crate::app::accounts::Edit::Remove(scope.clone()));
    assert!(a.settings.accepts_login(&scope));
    assert_eq!(a.settings.default_login(scope.provider, &scope.target), None);
}

#[test]
fn usage_keeps_unknown_profiles_separate_and_groups_confirmed_owner_and_workspace() {
    let mut a = scene(0);
    let provider = ProviderKind::Codex;
    let local = QuotaScope { provider, target: Target::Local, login: None };
    let mut second = local.clone();
    second.login = Some(3);
    a.settings.logins.push(SavedLogin { scope: second.clone(), preferred: false, name: "Studio".into() });
    let stamp = now_ms();
    let seen = |workspace: &str| QuotaObservation {
        account: verified_scope("user", workspace, "pro"),
        plan: Some("pro".into()),
        coverage: QuotaCoverage::Full { asked_ms: stamp + 1 },
        availability: QuotaAvailability::Reported,
        blocked: None,
        buckets: vec![QuotaBucket { id: "primary".into(), name: None, status: BucketStatus::Normal, window_minutes: Some(300), resets_at_ms: None, used_percent: Some(34.) }],
    };
    let count = |a: &App| a.quotas().iter().filter(|row| matches!(row.decor, Decor::Usage(ProviderKind::Codex, _))).count();
    let distinct = count(&a);
    a.quota.observe(local, stamp + 2, seen("work"));
    a.quota.observe(second.clone(), stamp + 2, seen("private"));
    assert_eq!(count(&a), distinct);
    let mut same = seen("work");
    same.coverage = QuotaCoverage::Full { asked_ms: stamp + 3 };
    a.quota.observe(second, stamp + 4, same);
    assert_eq!(count(&a), distinct - 1);
}
