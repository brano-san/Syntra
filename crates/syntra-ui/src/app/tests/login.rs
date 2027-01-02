use super::*;
use syntra_core::target::TargetFacts;

fn ready_host(app: &mut App, target: &Target, distro: &str) {
    let facts = TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some(distro.into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() };
    app.update(Update::Host { target: target.clone(), status: HostStatus::Ready(facts) });
}

fn signed_out(app: &mut App, target: &Target, provider: ProviderKind, executable: &str) {
    let command = match provider {
        ProviderKind::Claude => "claude auth login",
        _ => "codex login",
    };
    app.update(Update::Setup { login: None, provider, target: target.clone(), setup: ProviderSetup::SignedOut { version: None, executable: executable.into(), command: command.into() } });
}

#[test]
fn local_sign_in_guidance_matches_the_action_in_each_surface() {
    for (language, reconnect, check) in [(Language::Russian, "переподключитесь", "проверьте вход"), (Language::English, "reconnect", "check sign-in")] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.status.turn = None;
        c.status.connection = None;
        c.status.link = Link::Lost { reason: DisconnectReason::SignedOut, detail: String::new(), resumable: true };
        signed_out(&mut a, &Target::Local, ProviderKind::Claude, "cli");
        frame(&mut a, 1280.);
        let button = button(&a, &Action::Reconnect(id));
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.bounds == button && n.name == a.lang().t(L::Reconnect)));
        let alert = a.surface.tree.nodes.iter().find(|n| n.role == Role::Alert && n.name.contains("claude auth login")).unwrap();
        assert!(alert.name.contains(reconnect) && !alert.name.contains(check), "{}", alert.name);
        a.show(Panel::Setup(id), Rect::default());
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|i| i.name == a.lang().t(L::CheckLogin) && i.action != Action::Disabled));
        assert!(rows.iter().any(|i| i.name.contains(check) && !i.name.contains(reconnect)));
    }
}

#[test]
fn wsl_sign_in_copies_only_the_selected_provider_command_and_keeps_the_draft() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let id = *a.chats.iter().find(|(_, c)| c.status.connection.is_some() && !c.meta.root.target.is_local()).unwrap().0;
    let target = Target::wsl("guid", "Ubuntu Test's", "dev");
    a.update(Update::Targets(vec![Target::Local, target.clone()]));
    ready_host(&mut a, &target, "Ubuntu Test's");
    signed_out(&mut a, &target, ProviderKind::Claude, "/home/dev/cli tools/claude");
    signed_out(&mut a, &target, ProviderKind::Codex, "/home/dev/bin/codex");
    let c = a.chats.get_mut(&id).unwrap();
    c.status.turn = None;
    c.status.link = Link::Lost { reason: DisconnectReason::SignedOut, detail: "old failure".into(), resumable: true };
    c.editor.draft.text = "keep me".into();
    frame(&mut a, 1280.);
    let sign_in = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Войти").unwrap().id;
    a.event(Event::A11yInvoke(sign_in), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Setup(id));
    for (panel, cmd, path) in [(Panel::Setup(id), "claude auth login", "'/home/dev/cli tools/claude' auth login"), (Panel::Settings, "codex login", "'/home/dev/bin/codex' login")] {
        a.show(panel, Rect::default());
        if a.popup.as_ref().unwrap().kind == Panel::Settings {
            a.setting(Setting::Page(preferences::Page::Hosts));
            frame(&mut a, 1280.);
            assert!(!a.surface.tree.nodes.iter().any(|n| n.name == cmd || n.help.as_deref().is_some_and(|s| s.contains("/home/dev/"))));
            let details = a.surface.tree.nodes.iter().find(|n| n.value.as_deref() == Some("Как войти")).unwrap().id;
            a.event(Event::A11yInvoke(details), &mut cx);
        }
        let mut gfx = Gfx::new(TestText, 1024);
        a.frame(&mut gfx, info(1280., 1080.));
        let item = a.surface.tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name == cmd).unwrap();
        let expected = format!("wsl.exe -d 'Ubuntu Test''s' -u 'dev' --exec {path}");
        assert_eq!(item.help.as_deref(), Some(expected.as_str()));
        a.event(Event::A11yInvoke(item.id), &mut cx);
        assert_eq!(cx.copied, expected);
    }
    let check = a.surface.tree.nodes.iter().find(|n| n.name == "Проверить вход").unwrap().id;
    a.event(Event::A11yInvoke(check), &mut cx);
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::RefreshSetup { target: t } if *t == target)).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Reconnect { .. } | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Agent(_))));
    for provider in ProviderKind::ALL {
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup: ProviderSetup::Ready { executable: "/bin/cli".into(), models: Vec::new(), version: None, capabilities: Default::default() } });
    }
    frame(&mut a, 940.);
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::CopyCommand(_))));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 940.);
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains("old failure") || n.name.contains("claude auth login")));
    assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Reconnect(id)));
    assert_eq!(a.chats[&id].editor.draft.text, "keep me");
}

#[test]
fn settings_follow_the_active_wsl_check_until_the_user_scrolls() {
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let mut a = scene(0);
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let draw = |app: &mut App, gfx: &mut Gfx<TestText>| {
        app.frame(gfx, info(1050., 700.));
    };
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::Page(preferences::Page::Hosts));
    a.setting(Setting::Details(1));
    draw(&mut a, &mut gfx);
    let check = a.surface.tree.nodes.iter().find(|n| n.name == "Check installation" && n.value.as_deref() == Some("WSL · dev@Ubuntu")).unwrap().id;
    a.event(Event::A11yInvoke(check), &mut cx);
    ready_host(&mut a, &target, "Ubuntu");
    draw(&mut a, &mut gfx);
    signed_out(&mut a, &target, ProviderKind::Claude, "/bin/claude");
    draw(&mut a, &mut gfx);
    signed_out(&mut a, &target, ProviderKind::Codex, "/bin/codex");
    draw(&mut a, &mut gfx);
    let row = a.surface.tree.nodes.iter().find(|n| n.name == "Check sign-in").unwrap();
    assert_eq!(row.selected, Some(true));
    assert!(row.bounds.h >= 32.);
    assert!(a.popup.as_ref().unwrap().scroll.offset() > 0.);
    a.event(Event::Wheel { x: 600., y: 680., dx: 0., dy: 20., precise: false, mods: Mods::NONE }, &mut cx);
    for setup in [ProviderSetup::Checking, ProviderSetup::SignedOut { version: None, executable: "/bin/codex".into(), command: "codex login".into() }] {
        a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: target.clone(), setup });
        draw(&mut a, &mut gfx);
        assert_eq!(a.popup.as_ref().unwrap().scroll.offset(), 0.);
    }
}

#[test]
fn wsl_sign_in_rejects_stale_destinations_and_unsafe_powershell_fragments() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let show = |app: &mut App, target: &Target, path: &str| {
        signed_out(app, target, ProviderKind::Claude, path);
        app.drain();
        app.show(Panel::Settings, Rect::default());
        app.setting(Setting::Page(preferences::Page::Hosts));
        app.setting(Setting::Details(app.targets.iter().position(|t| t == target).unwrap()));
        app.refresh_choices();
        app.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::CopyCommand(_))).map(|i| i.action.clone())
    };
    assert!(show(&mut a, &target, "/bin/claude").is_none());
    ready_host(&mut a, &target, "Other");
    assert!(show(&mut a, &target, "/bin/claude").is_none());
    ready_host(&mut a, &target, "Ubuntu");
    for path in ["claude", "/bin/../claude", "/bin/claude.exe", "/bin/cli\nwhoami", "/bin/cli’", "/bin/$(cmd)", "/bin/cli\""] {
        assert!(show(&mut a, &target, path).is_none());
    }
    let stale = show(&mut a, &target, "/bin/claude").unwrap();
    a.update(Update::Host { target: target.clone(), status: HostStatus::Lost { reason: "gone".into() } });
    a.drain();
    a.run(stale, Rect::default(), &mut cx);
    assert!(cx.copied.is_empty());
    for name in ["-bad", "Ubuntu\rnext", "Ubuntu”; echo", "Ubuntu \u{1e}"] {
        let renamed = Target::wsl("guid", name, "dev");
        a.update(Update::Targets(vec![renamed.clone()]));
        ready_host(&mut a, &renamed, name);
        assert!(show(&mut a, &renamed, "/bin/claude").is_none());
    }
}

#[test]
fn providers_and_accounts_share_one_pending_sign_in_across_navigation() {
    for (provider, method) in [(ProviderKind::Claude, AuthMethod::Terminal), (ProviderKind::Codex, AuthMethod::Browser), (ProviderKind::Codex, AuthMethod::Device)] {
        let mut a = scene(0);
        let scope = QuotaScope { provider, login: None, target: Target::Local };
        signed_out(&mut a, &Target::Local, provider, "fixture");
        a.drain();
        a.show(Panel::Settings, Rect::default());
        a.setting(Setting::Inspect(provider));
        a.take_effects();
        a.authenticate(scope.clone(), method.clone());
        a.authenticate(scope.clone(), method.clone());
        let effects = a.take_effects();
        let [Effect::Authenticate { request, scope: actual, executable, .. }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!(actual, &scope);
        assert_eq!(executable, "fixture");
        assert!(a.update_busy());
        assert!(a.login_rows(&scope).iter().any(|i| i.action == Action::CancelAuthentication(*request)));
        a.cancel_authentication(*request);
        assert_eq!(a.take_effects(), [Effect::CancelAuthentication { request: *request }]);
        a.authenticate(scope.clone(), method);
        a.update(Update::Authentication { request: *request, result: AuthResult::Recheck });
        a.drain();
        assert!(a.sign_in.running(&scope));
    }
}

#[test]
fn a_sign_in_without_a_window_ends_with_its_page_and_a_terminal_one_continues() {
    for (provider, method, ends) in [(ProviderKind::Codex, AuthMethod::Browser, true), (ProviderKind::Codex, AuthMethod::Device, false), (ProviderKind::Claude, AuthMethod::Terminal, false)] {
        let mut a = scene(0);
        let scope = QuotaScope { provider, login: None, target: Target::Local };
        signed_out(&mut a, &Target::Local, provider, "fixture");
        a.drain();
        a.show(Panel::Settings, Rect::default());
        a.setting(Setting::Inspect(provider));
        a.take_effects();
        a.authenticate(scope.clone(), method.clone());
        assert!(matches!(a.take_effects().as_slice(), [Effect::Authenticate { .. }]));
        a.popup = None;
        assert_eq!(a.take_effects().iter().any(|effect| matches!(effect, Effect::CancelAuthentication { .. })), ends, "{provider:?} {method:?}");
        assert_ne!(a.sign_in.running(&scope), ends);
    }
}

fn antigravity(language: Language, setup: ProviderSetup) -> (App, QuotaScope) {
    let provider = ProviderKind::Antigravity;
    let mut a = scene(0);
    a.settings.language = language;
    a.settings.antigravity = true;
    let scope = QuotaScope { provider, login: None, target: Target::Local };
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
    let methods = ["gemini-api-key", "oauth-personal", "agent-platform"].map(|id| (id.to_owned(), id.to_owned())).to_vec();
    a.update(Update::AuthMethods { scope: scope.clone(), executable: "agy".into(), methods });
    a.drain();
    (a, scope)
}

fn methods(rows: &[Item]) -> Vec<&Item> {
    rows.iter().filter(|r| matches!(r.action, Action::Authenticate(..))).collect()
}

#[test]
fn a_ready_account_hides_sign_in_methods_until_the_user_asks_to_change_them() {
    for (language, signed_in, change) in [(Language::Russian, "Вход выполнен", "Сменить вход…"), (Language::English, "Signed in", "Change sign-in…")] {
        let ready = || ProviderSetup::Ready { executable: "agy".into(), version: None, models: vec![], capabilities: Default::default() };
        let (mut a, scope) = antigravity(language, ready());
        a.show(Panel::Settings, Rect::default());
        a.category(preferences::Page::Providers);
        a.setting(Setting::Inspect(scope.provider));
        frame(&mut a, 1120.);
        let rows = a.popup.as_ref().unwrap().entries.clone();
        assert!(methods(&rows).is_empty());
        let toggle = rows.iter().find(|r| r.name == signed_in).unwrap();
        assert_eq!(toggle.value.as_deref(), Some(change));
        a.take_effects();
        a.authenticate(scope.clone(), AuthMethod::Terminal);
        assert!(a.take_effects().is_empty());
        a.run(toggle.action.clone(), Rect::default(), &mut Window::default());
        let rows = a.popup.as_ref().unwrap().entries.clone();
        assert!(rows.iter().any(|r| matches!(r.decor, Decor::ProviderStatus(_))));
        assert!(methods(&rows).len() == 4 && methods(&rows).iter().all(|r| matches!(r.decor, Decor::Secondary)));
        a.authenticate(scope.clone(), AuthMethod::Terminal);
        assert!(matches!(a.take_effects().as_slice(), [Effect::Authenticate { .. }]));
        let request = a.sign_in_rows(&scope).iter().find_map(|r| if let Action::CancelAuthentication(id) = r.action { Some(id) } else { None }).unwrap();
        a.update(Update::Authentication { request, result: AuthResult::Recheck });
        a.update(Update::Setup { login: None, provider: scope.provider, target: Target::Local, setup: ready() });
        a.drain();
        assert!(methods(&a.sign_in_rows(&scope)).is_empty());
    }
}

#[test]
fn a_signed_out_account_has_one_accented_sign_in_method_and_a_titled_dialog() {
    use syntra_core::maintenance::AntigravityHealth as Health;
    for (language, title) in [(Language::Russian, "Вход в Antigravity"), (Language::English, "Sign in to Antigravity")] {
        let signed_out = ProviderSetup::SignedOut { version: None, executable: "agy".into(), command: "agy login".into() };
        let (mut a, scope) = antigravity(language, signed_out);
        let rows = a.sign_in_rows(&scope);
        let accents: Vec<_> = methods(&rows).iter().map(|r| !matches!(r.decor, Decor::Secondary)).collect();
        assert_eq!(accents, [true, false, false, false]);
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().meta.provider = scope.provider;
        a.show(Panel::Setup(id), Rect::default());
        frame(&mut a, 1120.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Dialog && n.name == title));
        for (health, shown) in [(Health::Expired, 4), (Health::Ready, 0)] {
            let ready = ProviderSetup::Ready { executable: "agy".into(), version: None, models: vec![], capabilities: Default::default() };
            a.update(Update::Setup { login: None, provider: scope.provider, target: Target::Local, setup: ready });
            a.update(Update::AntigravityHealth { scope: scope.clone(), health });
            a.drain();
            assert_eq!(methods(&a.sign_in_rows(&scope)).len(), shown);
        }
    }
}

#[test]
fn antigravity_has_one_name_in_the_provider_list_and_its_page() {
    let missing = ProviderSetup::Missing { searched: "PATH".into(), tools: None };
    let (mut a, scope) = antigravity(Language::English, missing);
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Providers);
    for inspect in [false, true] {
        if inspect {
            a.setting(Setting::Inspect(scope.provider));
            a.setting(Setting::ExpandInstall);
        }
        frame(&mut a, 1120.);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|r| r.name == "Antigravity"));
        assert!(rows.iter().all(|r| !format!("{} {}", r.name, r.detail).contains("Google Antigravity") && !r.name.contains("agy") && !r.detail.contains("agy ·")));
    }
}
