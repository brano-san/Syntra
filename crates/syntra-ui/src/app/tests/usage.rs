use super::*;
use preferences::Select;
use quota::Check;
use syntra_core::target::TargetFacts;

fn click(a: &mut App, cx: &mut Window, action: Action) {
    let r = button(a, &action);
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
    frame(a, 1280.);
}

fn calls(a: &mut App) -> Vec<(ProviderKind, Target, u64)> {
    a.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::RefreshQuota { provider, target, request, .. } => Some((provider, target, request)),
            Effect::RefreshSetup { .. } | Effect::ConnectTarget { .. } => panic!("a row must not start discovery"),
            _ => None,
        })
        .collect()
}

#[test]
fn turn_usage_ignores_stale_replies_formats_complete_api_estimates_and_marks_missing_data() {
    for (provider, partial, priced) in [(ProviderKind::Claude, false, true), (ProviderKind::Claude, true, false), (ProviderKind::Codex, false, false)] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.settings.language = Language::Russian;
        a.chats.get_mut(&id).unwrap().meta.provider = provider;
        let usage = TurnUsage { input: Some(1_234_567), output: (!partial).then_some(20), cached_input: Some(500), cache_write: Some(10), api_list_usd_micros: Some(1234), partial, ..Default::default() };
        a.show(Panel::TurnUsage(id, BlockId(1), turn_usage::Report::Loading), Rect::default());
        let request = a.popup.as_ref().unwrap().field;
        a.update(Update::TurnUsage { request: request + 1, usage: None });
        a.update(Update::TurnUsage { request, usage: Some(usage) });
        a.update(Update::TurnUsage { request, usage: None });
        frame(&mut a, 410.);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|i| i.value.as_deref() == Some("1\u{202f}234\u{202f}567")));
        assert_eq!(rows.iter().any(|i| i.value.as_deref() == Some("0,001234 USD")), priced);
        assert_eq!(rows.iter().any(|i| i.value.as_deref() == Some("—")), partial);
        assert_eq!(rows.iter().any(|i| i.name.contains("недоступна")), partial);
    }
}

#[test]
fn metrics_are_available_for_closed_chats_and_copy_exact_counts_without_prompt_content() {
    let mut a = scene(0);
    a.settings.language = Language::Russian;
    let usage = TurnUsage { input: Some(60_213_487), output: Some(76_502), cached_input: Some(59_700_010), reasoning: Some(12_402), ..Default::default() };
    let summary = syntra_core::transcript::TurnSummary { usage: Some(usage), commands: 20, succeeded: 19, failed: 1, started_ms: 1000, ended_ms: 100500, tool_ms: Some(30400), fast: Some(true), ..Default::default() };
    let id = SessionId(700);
    a.show_turn_metrics(id, BlockId(77), ProviderKind::Codex, &Target::Local, Arc::new(summary), Rect::default());
    frame(&mut a, 410.);
    let rows = &a.popup.as_ref().unwrap().entries;
    let input = rows.iter().find(|row| row.name == "Входящие").unwrap();
    assert_eq!(input.value.as_deref(), Some("60,2 млн"));
    assert!(input.detail.contains("60\u{202f}213\u{202f}487"));
    assert!(rows.iter().any(|r| r.name == "Попадание в кеш" && r.value.as_deref() == Some("99,1%")));
    assert!(rows.iter().any(|r| r.name == "Выход за весь ход"));
    assert!(!rows.iter().any(|r| r.name.contains("генерации") || r.name.contains("USD")));
    let copies = rows
        .iter()
        .filter_map(|row| match &row.action {
            Action::CopyCommand(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(copies.len(), 2);
    for text in copies {
        assert!(text.contains("Входящие\t60213487"));
        assert!(text.contains("Всего\t60289989"));
    }
}

#[test]
fn usage_clicks_join_only_requested_rows_and_keep_partial_results() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let wsl = Target::wsl("guid", "Ubuntu", "dev");
    let facts = TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() };
    a.hosts.insert(wsl.clone(), HostStatus::Ready(facts));
    a.targets.push(Target::wsl("sleeping", "Debian", "dev"));
    frame(&mut a, 1280.);
    a.take_effects();
    click(&mut a, &mut cx, Action::Open(Panel::Quota));
    assert!(calls(&mut a).is_empty());
    click(&mut a, &mut cx, Action::Refresh(ProviderKind::Claude, wsl.clone()));
    let first = calls(&mut a);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0], (ProviderKind::Claude, wsl.clone(), first[0].2));
    click(&mut a, &mut cx, Action::RefreshGroup(Some(ProviderKind::Claude)));
    let second = calls(&mut a);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0], (ProviderKind::Claude, Target::Local, second[0].2));
    click(&mut a, &mut cx, Action::RefreshGroup(None));
    let rest = calls(&mut a);
    assert_eq!(rest.len(), 2);
    assert!(rest.iter().all(|(p, _, _)| *p == ProviderKind::Codex));
    assert_eq!(rest.iter().map(|(_, t, _)| t.clone()).collect::<HashSet<_>>(), HashSet::from([Target::Local, wsl.clone()]));
    assert!(a.surface.tree.nodes.iter().any(|node| node.name.contains("0/4")));
    for (provider, target, request) in first.into_iter().chain(second).chain(rest) {
        let success = target.is_local() || provider == ProviderKind::Claude;
        a.update(Update::QuotaChecked { request, success });
    }
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|node| node.name.contains("4/4") && node.name.contains("Failed 1")));
    assert_eq!(a.checks.values().filter(|s| matches!(s, Check::Done(_))).count(), 3);
    assert_eq!(a.checks[&QuotaScope { login: None, provider: ProviderKind::Codex, target: wsl }], Check::Failed);
    assert!(a.surface.tree.nodes.iter().any(|node| node.name.contains("Stale data")));
    assert!(calls(&mut a).is_empty());
}

#[test]
fn usage_refresh_all_skips_disconnected_signed_out_missing_and_disabled() {
    let mut a = scene(0);
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::SignedOut { executable: "cli".into(), command: "login".into() });
    a.refresh_group(None);
    let calls_local = calls(&mut a);
    assert_eq!(calls_local.len(), 1);
    assert_eq!(calls_local[0], (ProviderKind::Codex, Target::Local, calls_local[0].2));
    a.settings.codex = false;
    a.usage_tick(Instant::now());
    assert!(a.checks.is_empty());
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::Missing { searched: "cli".into() });
    a.refresh_group(None);
    assert!(calls(&mut a).is_empty());
    assert_eq!(a.usage_header().action, Action::Disabled);
}

#[test]
fn usage_backs_off_only_the_failed_row_and_drops_indicators_on_account_change() {
    let mut a = scene(0);
    let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: Target::Local };
    let end = Instant::now() + Duration::from_secs(60);
    a.update(Update::QuotaPolling { scope: scope.clone(), request: 91 });
    a.drain();
    a.request_usage(scope.provider, scope.target.clone());
    assert!(calls(&mut a).is_empty());
    a.update(Update::QuotaChecked { request: 91, success: false });
    a.update(Update::QuotaCooldown { scope: scope.clone(), until: end });
    a.drain();
    a.refresh_group(None);
    let requested = calls(&mut a);
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].0, ProviderKind::Claude);
    a.usage_tick(end);
    a.request_usage(scope.provider, scope.target.clone());
    let retried = calls(&mut a);
    assert_eq!(retried.len(), 1);
    let mut replacement = a.quota.clone();
    replacement.observe(scope.clone(), now_ms() + 1, QuotaObservation { account: Some("acct_private".into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![], coverage: QuotaCoverage::Patch, blocked: None });
    a.update(Update::Quota(replacement));
    a.update(Update::QuotaChecked { request: retried[0].2, success: true });
    a.drain();
    assert!(!a.checks.contains_key(&scope));
    assert!(!a.quotas().iter().any(|i| matches!(&i.decor, Decor::Usage(_, title) if title.contains("acct_private"))));
}

#[test]
fn usage_preferences_restore_interval_after_off_and_restart() {
    let mut a = scene(0);
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert!(legacy.auto_refresh);
    assert_eq!(legacy.refresh_interval(), 15);
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Usage);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    click(&mut a, &mut cx, Action::Setting(Setting::Menu(Select::RefreshInterval)));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.refresh_interval(), 30);
    a.setting(Setting::Pick(Select::RefreshInterval, 0));
    let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveSettings(s) = e { Some(s) } else { None }).unwrap();
    assert!(!saved.auto_refresh);
    a.settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    a.setting(Setting::AutoRefresh);
    assert!(a.settings.auto_refresh);
    assert_eq!(a.settings.refresh_interval(), 30);
    assert!(calls(&mut a).is_empty());
}
