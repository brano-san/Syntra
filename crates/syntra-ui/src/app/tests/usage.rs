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
    for (provider, partial, priced) in [(ProviderKind::Claude, false, true), (ProviderKind::Claude, true, false), (ProviderKind::Codex, false, false), (ProviderKind::ZCode, true, false), (ProviderKind::ZCode, false, false)] {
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
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::SignedOut { version: None, executable: "cli".into(), command: "login".into() });
    a.refresh_group(None);
    let calls_local = calls(&mut a);
    assert_eq!(calls_local.len(), 1);
    assert_eq!(calls_local[0], (ProviderKind::Codex, Target::Local, calls_local[0].2));
    a.settings.codex = false;
    a.usage_tick(Instant::now());
    assert!(a.checks.is_empty());
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::Missing { searched: "cli".into(), tools: None });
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
    apply_all(&mut a);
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
    apply_all(&mut a);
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

#[test]
fn memory_in_gigabytes_uses_the_selected_decimal_separator() {
    let mut a = scene(1);
    a.set_process_usage(Some(ProcessUsage { total: Resources { ram_mb: Some(10500), ..Default::default() }, ..Default::default() }));
    for (language, expected) in [(Language::Russian, "10,5 ГБ"), (Language::English, "10.5 GB")] {
        a.settings.language = language;
        assert!(a.process_rows().last().unwrap().value.as_ref().unwrap().ends_with(expected));
    }
}

#[test]
fn process_usage_keeps_caption_hits_and_details_at_all_scales() {
    let mut a = scene(3);
    let mut g = Gfx::new(TestText, 1024);
    let action = Action::Open(Panel::ProcessUsage);
    let row = Resources { cpu_percent: Some(4), ram_mb: Some(612) };
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        for width in [320., 324., 344., 360., 386., 405., 418., 480., 640., 1366., 1920.] {
            let frame = FrameInfo { scale, ..info(width * scale, 720. * scale) };
            a.set_process_usage(None);
            a.frame(&mut g, frame);
            let initial = button(&a, &action);
            a.set_process_usage(Some(ProcessUsage { total: row, syntra: row, agents: vec![(ProviderKind::Claude, row), (ProviderKind::Codex, row)], processes: vec![], partial: false }));
            a.frame(&mut g, frame);
            let usage = button(&a, &action);
            let close = button(&a, &Action::Window(HitArea::Close));
            let maximize = button(&a, &Action::Window(HitArea::Maximize));
            let minimize = button(&a, &Action::Window(HitArea::Minimize));
            let quota = button(&a, &Action::Open(Panel::Quota));
            let tools = button(&a, &Action::Open(Panel::PaneTools(a.layout.focused())));
            assert!(tools.right() < minimize.x && tools.x > quota.right());
            assert_eq!(initial, usage);
            assert!(usage.right() <= tools.x && usage.x >= quota.right() && close.right() == frame.width && close.x >= maximize.right() && maximize.x >= minimize.right() && quota.right() < minimize.x);
            assert_eq!(a.hit_area(usage.x + 2. * scale, usage.y + 8. * scale), HitArea::Client);
            assert_eq!(a.hit_area(maximize.x + 10. * scale, maximize.y + 8. * scale), HitArea::Maximize);
            assert_eq!(a.hit_area(quota.x - scale, 18. * scale), HitArea::Caption);
            assert_eq!(usage.w <= 36. * scale, width <= 640.);
            if width >= 1366. {
                assert!((quota.x * 2. + quota.w - frame.width).abs() <= 1.);
                let search = button(&a, &Action::Open(Panel::Find(a.current().unwrap())));
                assert!(usage.right() <= search.x && search.right() <= tools.x);
                assert!(!a.surface.actions.iter().any(|(_, action, region)| *region == Region::Title && matches!(action, Action::ZoomPane(_) | Action::Split(_) | Action::Open(Panel::Changes(_)))));
                assert!(button(&a, &Action::ZoomPane(a.layout.focused())).y >= 36. * scale);
            }
        }
    }
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    click(&mut a, &mut cx, action.clone());
    assert!(a.popup.as_ref().is_some_and(|p| p.kind == Panel::ProcessUsage));
    for label in ["Syntra", "Claude Code", "Codex", "Всего"] {
        assert!(a.surface.tree.nodes.iter().any(|node| node.name == label && node.value.as_deref().is_some_and(|v| v.contains("612 МБ"))));
    }
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
    a.focused = Some(action);
    a.tabbed = true;
    a.focus = Region::Title;
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.popup.as_ref().is_some_and(|p| p.kind == Panel::ProcessUsage));
    frame(&mut a, 1280.);
    a.event(Event::MouseDown { x: 100., y: 460., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x: 100., y: 460., button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(a.popup.is_none());
}

#[test]
fn process_usage_info_handles_hover_focus_click_and_escape_without_moving_rows() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(0);
        let mut cx = Window::default();
        a.settings.language = language;
        let zero = Resources { cpu_percent: Some(0), ram_mb: Some(0) };
        a.set_process_usage(Some(ProcessUsage { total: zero, syntra: Resources::default(), agents: Vec::new(), processes: Vec::new(), partial: false }));
        a.show(Panel::ProcessUsage, Rect::default());
        frame(&mut a, 1280.);
        let info_button = button(&a, &Action::ProcessInfo);
        assert_eq!((info_button.w, info_button.h), (24., 24.));
        let expanded = |a: &App| a.surface.tree.nodes.iter().find(|n| n.bounds == info_button && n.role == Role::Button).unwrap().expanded.unwrap();
        assert!(!expanded(&a));
        let p = a.popup.as_ref().unwrap();
        assert_eq!(p.entries.len(), 3);
        assert!(p.entries[1].value.as_ref().unwrap().contains('—'));
        assert!(p.entries[2].value.as_ref().unwrap().contains("0%"));
        let total = p.entries[2].name.clone();
        let bounds = |a: &App| a.surface.tree.nodes.iter().find(|n| n.name == total && n.value.is_some()).unwrap().bounds;
        let initial = bounds(&a);
        let (x, y) = (info_button.x + 10., info_button.y + 10.);
        a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
        let start = a.hover_since;
        let mut g = Gfx::new(TestText, 65536);
        for ms in [349, 350] {
            a.frame(&mut g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
            assert_eq!(expanded(&a), ms == 350);
        }
        a.event(Event::MouseLeave, &mut cx);
        frame(&mut a, 1280.);
        assert!(!expanded(&a));
        key(&mut a, &mut cx, Key::Tab, Mods::NONE);
        frame(&mut a, 1280.);
        assert!(expanded(&a));
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        frame(&mut a, 1280.);
        assert!(!expanded(&a));
        click(&mut a, &mut cx, Action::ProcessInfo);
        assert!(expanded(&a));
        click(&mut a, &mut cx, Action::ProcessInfo);
        assert!(!expanded(&a));
        assert_eq!(bounds(&a), initial);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert!(a.popup.is_none());
    }
}

#[test]
fn keep_awake_is_opt_in_and_survives_reload() {
    let mut a = scene(0);
    a.settings = serde_json::from_str("{}").unwrap();
    assert!(!a.settings.keep_awake);
    a.show(Panel::Settings, Rect::default());
    for enabled in [true, false] {
        a.setting(Setting::KeepAwake);
        let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveSettings(s) = e { Some(s) } else { None }).unwrap();
        a.settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(a.settings.keep_awake, enabled);
    }
}

#[test]
fn process_usage_names_claude_chats_and_counts_chats_of_shared_codex() {
    let mut a = scene(4);
    let ids: Vec<_> = a.chats.keys().copied().take(5).collect();
    let wsl = Target::wsl("guid", "Ubuntu", "dev");
    for (&id, (provider, title, connection)) in ids.iter().zip([(ProviderKind::Claude, "Build", 21), (ProviderKind::Claude, "Review", 22), (ProviderKind::Codex, "One", 23), (ProviderKind::Codex, "Two", 23)]) {
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = provider;
        c.meta.title = title.into();
        c.status.connection = Some(ConnectionId(connection));
        c.meta.root.target = if title == "Review" { wsl.clone() } else { Target::Local };
    }
    let row = |ram| Resources { cpu_percent: Some(4), ram_mb: Some(ram) };
    let claude = |connection, ram| (ProviderKind::Claude, ConnectionId(connection), row(ram));
    a.set_process_usage(Some(ProcessUsage {
        total: row(700),
        syntra: row(100),
        agents: vec![(ProviderKind::Claude, row(400)), (ProviderKind::Codex, row(200))],
        processes: vec![claude(21, 150), claude(22, 200), claude(24, 50), (ProviderKind::Codex, ConnectionId(23), row(200))],
        partial: false,
    }));
    for (russian, names) in [(false, ["Syntra", "Claude Code", "Build", "Review · WSL · dev@Ubuntu", "No chat", "Codex · 2 chats", "Total"]), (true, ["Syntra", "Claude Code", "Build", "Review · WSL · dev@Ubuntu", "Без чата", "Codex · 2 чата", "Всего"])]
    {
        a.settings.language = if russian { Language::Russian } else { Language::English };
        let rows = a.process_rows();
        assert_eq!(rows[1..8].iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), names);
        assert!(rows[3].value.as_deref().unwrap().contains("150") && rows[4].value.as_deref().unwrap().contains("200"));
        assert!(rows[3].detail.ends_with(a.lang().target(&Target::Local).as_str()));
    }
}

#[test]
fn process_usage_separates_independent_codex_processes() {
    let mut a = scene(4);
    a.settings.language = Language::English;
    let ids: Vec<_> = a.chats.keys().copied().take(3).collect();
    let wsl = Target::wsl("guid", "Ubuntu", "dev");
    for (&id, (target, connection)) in ids.iter().zip([(Target::Local, 31), (Target::Local, 31), (wsl, 32)]) {
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Codex;
        c.meta.root.target = target;
        c.status.connection = Some(ConnectionId(connection));
    }
    let row = |ram| Resources { cpu_percent: Some(4), ram_mb: Some(ram) };
    let codex = |connection, ram| (ProviderKind::Codex, ConnectionId(connection), row(ram));
    a.set_process_usage(Some(ProcessUsage { total: row(800), syntra: row(50), agents: vec![(ProviderKind::Codex, row(750))], processes: vec![codex(31, 100), codex(32, 600), codex(33, 50)], partial: false }));
    let rows = a.process_rows();
    let shown: Vec<_> = rows[2..6].iter().map(|item| (item.name.as_str(), item.value.as_deref().unwrap().rsplit("RAM ").next().unwrap(), item.indent)).collect();
    assert_eq!(shown, [("Codex", "750 MB", 0), ("Local · 2 chats", "100 MB", 1), ("WSL · dev@Ubuntu · 1 chat", "600 MB", 1), ("No chat", "50 MB", 1)]);
}

#[test]
fn process_usage_appearance_setting_survives_reload_independently_of_quota() {
    let mut a = scene(0);
    a.settings = serde_json::from_str("{}").unwrap();
    assert!(a.show_process_usage());
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Appearance);
    a.setting(Setting::ProcessUsage);
    let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveSettings(s) = e { Some(s) } else { None }).unwrap();
    a.settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(a.settings.show_limits && !a.show_process_usage());
    a.popup = None;
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|v| v.1 == Action::Open(Panel::ProcessUsage)));
    assert!(a.surface.actions.iter().any(|v| v.1 == Action::Open(Panel::Quota)));
}

#[test]
fn unavailable_settings_cannot_mutate_saved_preferences() {
    let mut a = scene(0);
    a.settings.show_limits = false;
    a.settings.auto_refresh = false;
    let reset = a.settings.reset_times;
    let interval = a.settings.refresh_interval();
    a.setting(Setting::Countdown);
    a.setting(Setting::Pick(Select::RefreshInterval, 30));
    assert_eq!(a.settings.reset_times, reset);
    assert_eq!(a.settings.refresh_interval(), interval);
    assert!(!a.settings.auto_refresh);
    a.settings.show_limits = true;
    a.setting(Setting::Countdown);
    assert_ne!(a.settings.reset_times, reset);
    for (desktop, window) in [(false, false), (true, false), (false, true), (true, true)] {
        a.settings.window_attention = window;
        a.settings.notifications.desktop = desktop;
        a.settings.notifications.questions = false;
        a.settings.notifications.tasks = false;
        a.setting(Setting::NotifyQuestions);
        a.setting(Setting::NotifyWorker(syntra_core::event::WorkerKind::Task));
        assert_eq!(a.settings.notifications.questions, window || desktop);
        assert_eq!(a.settings.notifications.tasks, window || desktop);
    }
}

pub(super) fn interruption(meta: &SessionMeta, phase: LimitPhase, resets_at_ms: Option<i64>, resumable: bool) -> Interruption {
    Interruption {
        session: meta.id,
        generation: "wait".into(),
        limit: syntra_core::event::UsageLimit { turn: "one".into(), account: Some("fixture".into()), limit_id: "five_hour".into(), resets_at_ms, resumable, windows: vec![], blocking_ids: vec![] },
        phase,
        scope: meta.quota_scope(),
        account: Some(1),
        external: "thread".into(),
        workspace: meta.workspace,
        root: meta.root.clone(),
        facts: meta.facts.clone(),
        settings: meta.settings.clone(),
        applied: meta.settings.clone(),
        model: None,
        version: None,
        executable: None,
        interrupted_ms: 1,
        blocks: 0,
        mark: None,
        busy: false,
    }
}

#[test]
fn a_narrow_limit_card_shows_the_whole_message() {
    use syntra_gfx::render::kind;
    for language in [Language::English, Language::Russian] {
        for (phase, reset) in [(LimitPhase::Question, 1000), (LimitPhase::Automatic, now_ms() + 3_600_000), (LimitPhase::Review, 1000)] {
            let mut a = scene(0);
            a.settings.language = language;
            let id = a.current().unwrap();
            let c = a.chats.get_mut(&id).unwrap();
            c.started = true;
            c.status = SessionStatus::default();
            let wait = interruption(&c.meta.clone(), phase, Some(reset), true);
            let mut next = a.quota.clone();
            next.continuations = vec![wait];
            a.replace_quota(next);
            frame(&mut a, 420.);
            let g = frame(&mut a, 420.);
            let card = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status && n.name.contains(CONTINUE_INSTRUCTION)).unwrap();
            let ink = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
            let expected = card.name.split(" · ").map(ink).sum::<usize>();
            let drawn = g.dl.instances.iter().filter(|i| matches!(i.kind, kind::GLYPH | kind::LCD_GLYPH) && card.bounds.contains(i.rect[0], i.rect[1])).count();
            assert!(drawn >= expected, "{phase:?}: {drawn} of {expected}");
        }
    }
}

#[test]
fn a_cramped_limit_card_keeps_its_buttons_and_scrolls_the_whole_text() {
    use syntra_gfx::render::kind;
    for language in [Language::English, Language::Russian] {
        for (width, height, scale) in [(640., 480., 1.), (640., 480., 1.25), (640., 480., 1.5), (640., 480., 2.), (380., 300., 1.), (380., 250., 1.)] {
            for (phase, reset, choices) in [(LimitPhase::Question, 1000, 2), (LimitPhase::Automatic, now_ms() + 3_600_000, 1), (LimitPhase::Review, 1000, 2)] {
                let mut a = scene(0);
                a.motion = false;
                a.settings.language = language;
                a.settings.text_scale = scale;
                let id = a.current().unwrap();
                let c = a.chats.get_mut(&id).unwrap();
                c.started = true;
                c.status = SessionStatus::default();
                let wait = interruption(&c.meta.clone(), phase, Some(reset), true);
                let mut next = a.quota.clone();
                next.continuations = vec![wait];
                a.replace_quota(next);
                let draw = |a: &mut App| {
                    let mut g = Gfx::new(TestText, 1024);
                    a.frame(&mut g, info(width, height));
                    g
                };
                draw(&mut a);
                let name = format!("{language:?} {width}x{height} {scale} {phase:?}");
                let mut seen: std::collections::BTreeMap<i32, usize> = Default::default();
                let mut expected = 0;
                for step in 0.. {
                    assert!(step < 200, "{name}");
                    let g = draw(&mut a);
                    let card = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status && n.name.contains(CONTINUE_INSTRUCTION)).unwrap_or_else(|| panic!("{name}"));
                    let ink = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
                    expected = card.name.split(" · ").map(ink).sum::<usize>();
                    let buttons: Vec<_> = a.surface.hits.iter().filter(|h| matches!(a.surface.actions[h.action].1, Action::LimitChoice(..))).map(|h| h.area).collect();
                    assert_eq!(buttons.len(), choices, "{name}");
                    assert!(buttons.iter().all(|b| card.bounds.contains(b.x, b.y) && b.right() <= card.bounds.right() && b.bottom() <= card.bounds.bottom() && b.w >= 24. && b.h >= 18.), "{name}: {buttons:?} in {:?}", card.bounds);
                    let text = &a.chats[&id].limit_text;
                    let top = buttons.iter().map(|b| b.y).fold(f32::MAX, f32::min);
                    let scrolled = text.scroll.offset();
                    let whole = |y: f32| scrolled == 0. || y > text.area.y;
                    let rows: std::collections::BTreeMap<i32, usize> =
                        g.dl.instances.iter().filter(|i| matches!(i.kind, kind::GLYPH | kind::LCD_GLYPH) && card.bounds.contains(i.rect[0], i.rect[1]) && i.rect[1] < top && whole(i.rect[1])).fold(Default::default(), |mut rows, i| {
                            *rows.entry((i.rect[1] + scrolled) as i32).or_default() += 1;
                            rows
                        });
                    for (row, ink) in rows {
                        let seen = seen.entry(row).or_default();
                        *seen = ink.max(*seen);
                    }
                    if text.scroll.at_end() {
                        break;
                    }
                    let (x, y) = (text.area.x + 5., text.area.y + 2.);
                    let dy = -(text.area.h / 2.).max(3.) / 66.;
                    a.event(Event::Wheel { x, y, dx: 0., dy, precise: true, mods: Mods::NONE }, &mut Window::default());
                }
                let seen = seen.values().sum::<usize>();
                assert!(seen >= expected, "{name}: {seen} of {expected}");
                if a.chats[&id].limit_text.scroll.max() > 0. {
                    a.run(Action::LimitText(id), Rect::default(), &mut Window::default());
                    draw(&mut a);
                    assert_eq!(a.chats[&id].limit_text.scroll.offset(), 0., "{name}");
                }
            }
        }
    }
}

#[test]
fn the_limit_card_shows_the_message_and_asks_once_the_reset_has_passed() {
    let mut a = scene(0);
    a.settings.language = Language::English;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.started = true;
    c.status = SessionStatus::default();
    let meta = c.meta.clone();
    let wait = |phase, reset, resumable| interruption(&meta, phase, reset, resumable);
    let mut show = |phase, reset, resumable| {
        let mut next = a.quota.clone();
        next.continuations = vec![wait(phase, reset, resumable)];
        a.replace_quota(next);
        frame(&mut a, 1280.);
        frame(&mut a, 1280.);
        let status = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status && n.name.contains("5 hours")).map(|n| n.name.clone()).unwrap_or_default();
        let choices: Vec<_> = a.surface.actions.iter().filter_map(|(_, action, _)| if let Action::LimitChoice(_, _, choice) = action { Some(*choice) } else { None }).collect();
        (status, choices)
    };
    let sent = format!("Syntra will send: “{CONTINUE_INSTRUCTION}”");
    let future = now_ms() + 3_600_000;
    for (phase, reset) in [(LimitPhase::Question, future), (LimitPhase::Automatic, future), (LimitPhase::Automatic, 1000)] {
        let (status, _) = show(phase, Some(reset), true);
        assert!(status.contains(&sent), "{status}");
    }
    let (status, choices) = show(LimitPhase::Question, Some(1000), true);
    assert!(!status.contains('?'), "{status}");
    assert_eq!(choices, [LimitChoice::Refresh, LimitChoice::Resume]);
    let (status, choices) = show(LimitPhase::Automatic, Some(1000), true);
    assert!(!status.contains('?') && status.starts_with("Reset at"), "{status}");
    assert_eq!(choices, [LimitChoice::Cancel]);
    let (_, choices) = show(LimitPhase::Review, Some(1000), true);
    assert_eq!(choices, [LimitChoice::Refresh, LimitChoice::Resume]);
    let (status, choices) = show(LimitPhase::Paused, Some(1000), false);
    assert!(!status.contains("Syntra will send"));
    assert_eq!(choices, [LimitChoice::Refresh]);
    let mut next = a.quota.clone();
    next.continuations = vec![Interruption { busy: true, ..interruption(&meta, LimitPhase::Automatic, Some(1000), true) }];
    a.replace_quota(next);
    frame(&mut a, 1280.);
    let card = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status && n.name.starts_with("Waiting for another program")).map(|n| n.name.clone()).unwrap();
    assert!(card.contains("Reset at") && card.contains("sends nothing until it is free"), "{card}");
}
