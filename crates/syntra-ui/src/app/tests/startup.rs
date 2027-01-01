use super::*;
use availability::Step;
use syntra_core::target::TargetFacts;

fn fresh(provider: ProviderKind, target: &Target) -> (App, SessionId) {
    let mut a = scene(0);
    if let ProviderKind::Acp(agent) = provider {
        a.settings.acp.insert(agent);
    }
    a.settings.zcode = provider == ProviderKind::ZCode;
    a.settings.antigravity = provider == ProviderKind::Antigravity;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = provider;
    c.meta.root.target = target.clone();
    c.meta.settings = ProviderSettings { model: Some("id1".into()), ..ProviderSettings::default() };
    c.editor.insert("keep this draft", false);
    (a, id)
}

fn ready(registration: &str) -> HostStatus {
    HostStatus::Ready(TargetFacts { os: "linux".into(), registration: Some(registration.into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() })
}

#[test]
fn preparation_waits_for_the_selected_wsl_registration() {
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let (mut app, _) = fresh(ProviderKind::Codex, &target);
    for registration in ["other", "guid"] {
        app.update(Update::Host { target: target.clone(), status: ready(registration) });
        frame(&mut app, 1280.);
        let effects = app.take_effects();
        assert_eq!(effects.contains(&Effect::PrepareCodex { target: target.clone() }), registration == "guid");
        app.event(Event::Text("x".into()), &mut Window::default());
        assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::PrepareCodex { .. })));
    }
}

fn inspect(a: &mut App, id: SessionId, reason: L) {
    frame(a, 1280.);
    let node = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name.contains(a.lang().t(reason))).unwrap();
    assert!(node.name.contains(a.chats[&id].meta.provider.label()));
    assert!(node.name.contains(&a.lang().target(&a.chats[&id].meta.root.target)));
    let button = node.id;
    a.take_effects();
    a.event(Event::A11yInvoke(button), &mut Window::default());
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Setup(id));
    assert!(a.take_effects().is_empty());
}

fn action(a: &App, step: Step) -> Action {
    a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::Diagnose(_, s) if s == step)).unwrap().action.clone()
}

fn draft(a: &App, id: SessionId) {
    let c = &a.chats[&id];
    assert_eq!(c.editor.draft.text, "keep this draft");
    assert_eq!(c.meta.settings.model.as_deref(), Some("id1"));
    assert!(!c.started);
}

#[test]
fn invoking_diagnostics_in_another_visible_pane_focuses_that_chat_only() {
    let provider = ProviderKind::Codex;
    let (mut a, id) = fresh(provider, &Target::Local);
    let mut cx = Window::default();
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    let other = a.current().unwrap();
    assert_ne!(other, id);
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into(), tools: None } });
    frame(&mut a, 1800.);
    let node = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Diagnose(review, Step::Inspect) if review.id == id)).unwrap().0;
    a.take_effects();
    a.event(Event::A11yInvoke(node), &mut cx);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Setup(id));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ConnectTarget { .. } | Effect::RefreshSetup { .. } | Effect::Submit(_) | Effect::Agent(_))));
    assert!(a.chats[&other].editor.draft.text.is_empty());
    draft(&a, id);
}

#[test]
fn login_is_provider_specific_and_check_is_explicit() {
    for provider in ProviderKind::ALL {
        let target = Target::Local;
        let (mut a, id) = fresh(provider, &target);
        let command = match provider {
            ProviderKind::Claude => "claude auth login",
            ProviderKind::ZCode => "zcode login",
            ProviderKind::Antigravity => "agy login",
            p if p.is_opencode() => "opencode auth login",
            ProviderKind::Qwen => "qwen",
            ProviderKind::Kimi => "kimi login",
            _ => "codex login",
        };
        let setup = ProviderSetup::SignedOut { version: None, executable: "cli".into(), command: command.into() };
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup: setup.clone() });
        inspect(&mut a, id, L::LoginRequired);
        let entries = &a.popup.as_ref().unwrap().entries;
        if provider == ProviderKind::ZCode {
            assert!(entries.iter().any(|i| matches!(&i.action, Action::Authenticate(scope, AuthMethod::Terminal) if scope.provider == provider && scope.target == target)));
            assert!(!entries.iter().any(|i| matches!(i.action, Action::CopyCommand(_))));
        } else if provider.device_login() {
            assert!(entries.iter().any(|i| matches!(&i.action, Action::Authenticate(scope, AuthMethod::Device) if scope.provider == provider && scope.target == target)));
            assert!(!entries.iter().any(|i| matches!(i.action, Action::CopyCommand(_))));
        } else {
            assert!(entries.iter().any(|i| i.action == Action::CopyCommand(command.into())));
        }
        let mut cx = Window::default();
        let check = action(&a, Step::Check);
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup });
        frame(&mut a, 1280.);
        a.run(check, Rect::default(), &mut cx);
        assert!(a.take_effects().is_empty());
        a.run(action(&a, Step::Check), Rect::default(), &mut cx);
        if provider == ProviderKind::Antigravity || provider.starts_on_demand() {
            assert!(matches!(a.take_effects().as_slice(), [Effect::CheckProfile(scope)] if scope == &a.chats[&id].meta.quota_scope()));
        } else {
            assert!(matches!(a.take_effects().as_slice(), [Effect::RefreshSetup { target: Target::Local }]));
        }
        draft(&a, id);
    }
}

#[test]
fn host_loss_takes_priority_over_stale_models_and_old_actions_cannot_reconnect() {
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let provider = ProviderKind::Codex;
    let (mut a, id) = fresh(provider, &target);
    let host = |status| Update::Host { target: target.clone(), status };
    let setup = |setup| Update::Setup { login: None, provider, target: target.clone(), setup };
    a.update(host(ready("guid")));
    a.update(setup(model_setup("Lab")));
    frame(&mut a, 1280.);
    assert!(a.before_send(&a.chats[&id]).is_none());
    a.update(host(HostStatus::Lost { reason: "WSL offline".into() }));
    let mut stale = model_setup("Old");
    if let ProviderSetup::Ready { models, .. } = &mut stale {
        let model = models.iter_mut().find(|m| m.id == "id1").unwrap();
        model.id = "replacement".into();
        model.aliases.push("id1".into());
    }
    a.update(setup(stale));
    inspect(&mut a, id, L::HostUnavailable);
    draft(&a, id);
    let mut cx = Window::default();
    let connect = action(&a, Step::Connect);
    a.run(connect.clone(), Rect::default(), &mut cx);
    assert!(matches!(a.take_effects().as_slice(), [Effect::ConnectTarget { target: t }] if *t == target));
    a.update(host(ready("guid")));
    frame(&mut a, 1280.);
    a.run(connect.clone(), Rect::default(), &mut cx);
    assert!(a.take_effects().is_empty());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.name == a.lang().t(L::StaleCatalogue)));
    let check = action(&a, Step::Check);
    a.update(Update::Targets(vec![Target::Local]));
    frame(&mut a, 1280.);
    a.run(check, Rect::default(), &mut cx);
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::Diagnose(..) | Action::Check(_) | Action::Connect(_))));
    a.update(Update::Targets(vec![Target::Local, target.clone()]));
    a.update(host(ready("other")));
    frame(&mut a, 1280.);
    a.run(connect, Rect::default(), &mut cx);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.name == a.lang().t(L::HostMismatch)));
    assert!(a.take_effects().is_empty());
    a.update(host(ready("guid")));
    a.update(setup(model_setup("Lab")));
    frame(&mut a, 1280.);
    assert!(a.before_send(&a.chats[&id]).is_none());
    draft(&a, id);
}

#[test]
fn cli_diagnosis_is_scoped_to_the_active_new_chat_and_enabled_provider() {
    let provider = ProviderKind::Codex;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    for (setup, reason) in [
        (ProviderSetup::Desktop { reason: "Desktop".into() }, L::DesktopDetected),
        (ProviderSetup::Incompatible { reason: "invalid".into() }, L::IncompatibleCli),
        (ProviderSetup::Missing { searched: "/bin".into(), tools: None }, L::CliMissing),
        (ProviderSetup::Foreign { found: "codex.exe".into(), tools: None }, L::CliForeign),
    ] {
        let (mut a, id) = fresh(provider, &target);
        a.update(Update::Host { target: target.clone(), status: ready("guid") });
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup: model_setup("Other") });
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup });
        inspect(&mut a, id, reason);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|row| matches!(row.decor, Decor::Diagnostic) && row.action == Action::Disabled));
        assert!(rows.iter().any(|row| row.action == Action::Setting(Setting::Inspect(provider))));
        let check = action(&a, Step::Check);
        let mut cx = Window::default();
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        frame(&mut a, 1280.);
        let inspect = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Diagnose(_, Step::Inspect))).unwrap().1.clone();
        a.setting(Setting::Provider(provider));
        a.take_effects();
        a.run(check, Rect::default(), &mut cx);
        a.run(inspect.clone(), Rect::default(), &mut cx);
        assert!(a.popup.is_none());
        assert!(a.take_effects().is_empty());
        frame(&mut a, 1280.);
        assert!(a.surface.actions.iter().any(|(_, act, _)| matches!(act, Action::ManageProviders)));
        assert!(!a.surface.actions.iter().any(|(_, act, _)| matches!(act, Action::Diagnose(..))));
        draft(&a, id);
        a.setting(Setting::Provider(provider));
        a.chats.get_mut(&id).unwrap().started = true;
        frame(&mut a, 1280.);
        assert!(a.before_send(&a.chats[&id]).is_none());
        a.run(inspect, Rect::default(), &mut cx);
        assert!(a.popup.is_none());
    }
}

#[test]
fn missing_cli_offers_installation_environments_and_a_deliberate_switch() {
    use syntra_core::maintenance::InstallTools;
    for language in [Language::Russian, Language::English] {
        let provider = ProviderKind::Claude;
        let (mut a, id) = fresh(provider, &Target::Local);
        a.settings.language = language;
        let mut cx = Window::default();
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into(), tools: Some(InstallTools { npm: true, winget: false }) } });
        a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: model_setup("Codex") });
        inspect(&mut a, id, L::CliMissing);
        let switch = action(&a, Step::Switch(ProviderKind::Codex));
        let command = provider.install_command().unwrap();
        for w in [400., 1280.] {
            frame(&mut a, w);
            let copy = a.surface.tree.nodes.iter().find(|n| n.name == command).unwrap();
            assert!(copy.bounds.x >= 0. && copy.bounds.right() <= w);
            a.event(Event::A11yInvoke(copy.id), &mut cx);
            assert_eq!(cx.copied, command);
        }
        assert_eq!(a.chats[&id].meta.provider, provider);
        a.run(action(&a, Step::Environments), Rect::default(), &mut cx);
        frame(&mut a, 1280.);
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.action == Action::CopyCommand(command.into())));
        a.popup = None;
        a.show(Panel::Setup(id), Rect::default());
        a.run(switch, Rect::default(), &mut cx);
        let c = &a.chats[&a.current().unwrap()];
        assert_eq!(c.meta.provider, ProviderKind::Codex);
        assert_eq!(c.meta.root.target, Target::Local);
        assert_eq!(c.editor.draft.text, "keep this draft");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Maintain { .. } | Effect::Utility { .. })));
    }
}

#[test]
fn followup_missing_cli_and_environment_offer_the_saved_repair_only_for_its_target() {
    use syntra_core::maintenance::{InstallTools, NpmRepair};
    let provider = ProviderKind::Claude;
    let (mut a, id) = fresh(provider, &Target::Local);
    let tools = Some(InstallTools { npm: true, winget: true });
    a.settings.npm_repairs.push(NpmRepair { provider, target: Target::Local, version: "2.1.0".into(), prefix: "CLI Tools".into() });
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into(), tools } });
    inspect(&mut a, id, L::CliMissing);
    let repair = "npm install -g @anthropic-ai/claude-code@2.1.0 --prefix 'CLI Tools'";
    let has_repair = |rows: &[Item]| rows.iter().any(|r| r.action == Action::CopyCommand(repair.into()));
    let dialog = has_repair(&a.popup.as_ref().unwrap().entries);
    a.run(action(&a, Step::Environments), Rect::default(), &mut Window::default());
    frame(&mut a, 1280.);
    let environments = has_repair(&a.popup.as_ref().unwrap().entries);
    assert_eq!((dialog, environments), (true, true));
    for detected in [tools, None, Some(InstallTools::default())] {
        let mut rows = vec![];
        a.install_rows(&mut rows, provider, &Target::Local, detected);
        assert!(has_repair(&rows));
        assert!(!rows.iter().any(|r| r.action == Action::CopyCommand(provider.install_command().unwrap().into())));
    }
    let mut rows = vec![];
    a.install_rows(&mut rows, provider, &Target::wsl("guid", "Ubuntu", "dev"), tools);
    assert!(!has_repair(&rows));
    assert!(rows.iter().any(|r| r.action == Action::CopyCommand(provider.install_command().unwrap().into())));
}

#[test]
fn setup_does_not_offer_a_stale_or_other_environment_provider() {
    let (mut a, id) = fresh(ProviderKind::Claude, &Target::Local);
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::Missing { searched: "PATH".into(), tools: None });
    a.setup.insert((ProviderKind::Codex, Target::wsl("guid", "Ubuntu", "dev"), None), model_setup("Codex"));
    let has_switch = |a: &App| a.setup_items(&a.chats[&id]).iter().any(|r| matches!(r.action, Action::Diagnose(_, Step::Switch(_))));
    assert!(!has_switch(&a));
    a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("Codex"));
    assert!(has_switch(&a));
    a.show(Panel::Setup(id), Rect::default());
    let switch = action(&a, Step::Switch(ProviderKind::Codex));
    a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: ProviderSetup::Checking });
    frame(&mut a, 1280.);
    assert!(!has_switch(&a));
    a.run(switch, Rect::default(), &mut Window::default());
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Claude);
}

#[test]
fn installation_commands_follow_target_tools_and_never_clear_the_clipboard_for_acp() {
    use syntra_core::maintenance::InstallTools;
    let (mut a, _) = fresh(ProviderKind::Claude, &Target::Local);
    for &agent in syntra_core::event::AcpAgent::ALL.iter().filter(|&&agent| ProviderKind::Acp(agent).uses_acp()) {
        a.settings.acp.insert(agent);
        let provider = ProviderKind::Acp(agent);
        assert!(provider.install_command().is_none());
        let tools = Some(InstallTools { npm: true, winget: true });
        for setup in [ProviderSetup::Missing { searched: "PATH".into(), tools }, ProviderSetup::Foreign { found: "Windows".into(), tools }] {
            a.setup.insert((provider, Target::Local, None), setup);
            a.show(Panel::Settings, Rect::default());
            a.category(preferences::Page::Hosts);
            a.setting(Setting::Details(0));
            frame(&mut a, 1280.);
            assert!(a.popup.as_ref().unwrap().entries.iter().all(|row| !matches!(&row.action, Action::CopyCommand(s) if s.is_empty() || s.starts_with("npm ") || s.starts_with("winget "))));
        }
    }
    for provider in ProviderKind::ALL {
        for (npm, winget) in [(false, false), (true, false), (false, true), (true, true)] {
            for target in [Target::Local, Target::wsl("guid", "Ubuntu", "dev")] {
                let mut rows = Vec::new();
                a.install_rows(&mut rows, provider, &target, Some(InstallTools { npm, winget }));
                let has = |prefix| rows.iter().any(|r| matches!(&r.action, Action::CopyCommand(s) if s.starts_with(prefix)));
                if provider == ProviderKind::Antigravity {
                    assert!(rows.iter().any(|row| row.action == Action::Setting(Setting::Inspect(provider))));
                    assert!(!has("npm ") && !has("winget "));
                    continue;
                }
                if provider == ProviderKind::ZCode {
                    assert!(rows.iter().any(|r| r.name.contains("app-server")));
                    assert!(!has("npm ") && !has("winget "));
                    continue;
                }
                if provider.is_opencode() {
                    assert!(has("https://github.com/anomalyco/opencode/releases"));
                    assert!(rows.iter().any(|row| row.name.contains(provider.cli_support().minimum)));
                    assert!(!has("npm ") && !has("winget "));
                    continue;
                }
                assert_eq!(has("npm "), npm);
                assert_eq!(has("winget "), winget && target.is_local() && cfg!(windows) && (provider.winget_command().is_some() || provider == ProviderKind::Kimi));
                assert_eq!(rows.iter().any(|r| r.action == Action::Disabled && r.name.contains("npm")), !npm);
                assert!(npm || has("winget ") || has("https://"));
                if !target.is_local() {
                    assert!(rows.iter().any(|r| r.name.contains("~/.local/bin")));
                }
            }
        }
    }
}

#[test]
fn narrow_new_chat_shows_both_folder_and_setup_actions_without_overlap() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.settings.sidebar_open = false;
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let id = a.current().unwrap();
    let provider = a.chats[&id].meta.provider;
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into(), tools: None } });
    let mut gfx = Gfx::new(TestText, 1024);
    for (w, h) in [(280., 260.), (300., 320.), (720., 480.)] {
        a.frame(&mut gfx, info(w, h));
        let input = button(&a, &Action::Field(Field::Composer(id)));
        let alert = a.surface.tree.nodes.iter().find(|n| n.name.contains("В этой папке работает ещё один чат")).unwrap();
        let startup = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name.contains("CLI не найден")).unwrap();
        assert!(alert.bounds.bottom() <= input.y);
        assert!(input.bottom() <= startup.bounds.y && startup.bounds.bottom() <= h && startup.bounds.x >= 0. && startup.bounds.right() <= w);
    }
}

#[test]
fn account_change_invalidates_model_actions_until_target_check() {
    let target = Target::Local;
    let provider = ProviderKind::Claude;
    let (mut a, id) = fresh(provider, &target);
    let setup = |setup| Update::Setup { login: None, provider, target: target.clone(), setup };
    let mut denied = model_setup("Lab");
    if let ProviderSetup::Ready { models, .. } = &mut denied {
        models.iter_mut().find(|m| m.id == "id1").unwrap().unavailable = true;
    }
    a.update(setup(denied));
    inspect(&mut a, id, L::UnavailableModel);
    let old_model = action(&a, Step::Model);
    let old_check = action(&a, Step::Check);
    let mut cx = Window::default();
    let mut q = quotas();
    q.observe(QuotaScope { login: None, provider, target: target.clone() }, now_ms() + 1, QuotaObservation { account: Some("Other".into()), plan: None, availability: QuotaAvailability::Reported, buckets: vec![], coverage: QuotaCoverage::Patch, blocked: None });
    a.update(Update::Quota(q));
    frame(&mut a, 1280.);
    a.run(old_model, Rect::default(), &mut cx);
    a.run(old_check, Rect::default(), &mut cx);
    assert!(a.take_effects().is_empty());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.name == a.lang().t(L::AccountChanged)));
    let mut unknown = model_setup("New");
    if let ProviderSetup::Ready { models, .. } = &mut unknown {
        models.retain(|m| m.id != "id1");
    }
    a.update(setup(unknown));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    inspect(&mut a, id, L::UnverifiedModel);
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Dialog && n.name == a.lang().t(L::Model)));
    a.run(action(&a, Step::Model), Rect::default(), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Model));
    assert!(a.take_effects().is_empty());
    draft(&a, id);
}

#[test]
fn provider_and_host_details_follow_the_ui_language_in_setup_and_settings() {
    let message = syntra_core::phrase!("Fixture detail", "Тестовая причина");
    for language in [Language::Russian, Language::English] {
        let provider = ProviderKind::Codex;
        let (mut a, id) = fresh(provider, &Target::Local);
        a.settings.language = language;
        let expected = if a.lang().0 { "Тестовая причина" } else { "Fixture detail" };
        for setup in [ProviderSetup::Missing { searched: message.into(), tools: None }, ProviderSetup::Foreign { found: message.into(), tools: None }, ProviderSetup::Failed { reason: message.into() }] {
            a.setup.insert((provider, Target::Local, None), setup);
            let rows = a.setup_items(&a.chats[&id]);
            assert!(rows.iter().any(|row| row.name == expected || row.detail == expected));
            a.show(Panel::Settings, Rect::default());
            a.setting(Setting::Page(preferences::Page::Hosts));
            a.setting(Setting::Details(0));
            frame(&mut a, 1280.);
            let settings = &a.popup.as_ref().unwrap().entries;
            assert!(settings.iter().any(|row| row.name == provider.label() && row.detail == expected));
            a.popup = None;
        }
        a.hosts.insert(Target::Local, HostStatus::Lost { reason: message.into() });
        let rows = a.setup_items(&a.chats[&id]);
        assert!(rows.iter().any(|row| row.name == expected));
        draft(&a, id);
    }
}

#[test]
fn local_titles_keep_ordinary_words_and_omit_private_locations() {
    for prompt in ["Rename the task-list widget", "Check disk-usage of the build folder", "Add a password field", "Explain how a cookie banner works"] {
        assert_eq!(titles::local(prompt).as_deref(), Some(prompt));
    }
    for path in ["/home/mock/file", "/Users/mock/file", "/mnt/file", r"C:\Mock\file", "http://example.test/"] {
        assert_eq!(titles::local(&format!("Check the file {path}")).as_deref(), Some("Check the file"));
        assert!(titles::claude_excerpt(&format!("Check the file {path}")).is_none());
    }
    for value in ["password=synthetic", "Cookie: synthetic", "sk-synthetic", "Authorization: Bearer synthetic", "password = 'synthetic'", "tool -password synthetic", r#"{"name":"password","value":"synthetic"}"#, "cookies: synthetic"] {
        assert!(titles::local(value).is_none());
    }
}

#[test]
fn feedback_06_09_18_32_title_races_delete_target_and_installation_checks() {
    let mut a = scene(1);
    let id = a.chats.keys().copied().find(|s| Some(*s) != a.current()).unwrap();
    let first = titles::local("Работай в отдельном ворктри. Исправь рендеринг").unwrap();
    let second = titles::local("Работай в отдельном ворктри. Проверь счётчик").unwrap();
    assert_ne!(first, second);
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.titled_by_user = false;
    c.provisional = true;
    c.status.connection = Some(ConnectionId(9));
    a.apply_title(id, ConnectionId(9), "Заголовок");
    a.show(Panel::Delete(id), Rect::default());
    assert_eq!(a.popup.as_ref().unwrap().entries[0].name, "Заголовок");
    a.edit_meta(id, SessionEdit::Title("Вручную".into()));
    a.apply_title(id, ConnectionId(9), "Поздний ответ");
    frame(&mut a, 1280.);
    let pop = a.popup.as_ref().unwrap();
    assert_eq!(pop.entries[0].name, "Вручную");
    assert_eq!(pop.entries.last().unwrap().action, Action::Delete(id));
    a.popup = None;
    a.take_effects();
    a.check_install(Target::Local);
    a.check_install(Target::Local);
    assert!(a.checking_install(&Target::Local));
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::RefreshSetup { .. })).count(), 1);
    for provider in ProviderKind::ALL {
        a.update(Update::Setup { provider, target: Target::Local, login: None, setup: ProviderSetup::Missing { searched: "PATH".into(), tools: None } });
    }
    frame(&mut a, 1280.);
    assert!(!a.checking_install(&Target::Local));
    assert!(button(&a, &Action::Open(Panel::Settings)).y < 36.);
}

#[test]
fn feedback06_claude_title_is_separate_opt_in_and_only_uses_the_first_safe_prompt() {
    let mut app = scene(1);
    let id = app.current().unwrap();
    app.settings.model_titles = true;
    app.settings.claude_model_titles = false;
    let c = app.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.meta.titled_by_user = false;
    c.provisional = true;
    c.status.turn = None;
    c.status.connection = Some(ConnectionId(17));
    c.status.last_outcome = Some(TurnOutcome::Completed);
    c.status.finished_turns = 1;
    c.title_excerpt = titles::claude_excerpt("Почини запуск");
    assert!(!app.request_title(id));
    app.settings.claude_model_titles = true;
    assert!(titles::claude_excerpt("token=private").is_none());
    let c = app.chats.get_mut(&id).unwrap();
    c.title_excerpt = titles::claude_excerpt("Почини запуск");
    let status = c.status.clone();
    c.status.finished_turns = 0;
    c.hide(&mut app.effects);
    let update = Update::Session(Batch { session: id, from: c.revision, through: c.revision + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) });
    app.update(update);
    app.drain();
    assert!(!app.request_title(id));
    let request = app
        .take_effects()
        .into_iter()
        .find_map(|e| {
            if let Effect::SideAsk { session, request, prompt, .. } = e {
                assert_eq!(session, id);
                assert!(prompt.contains("Почини запуск") && !prompt.contains("foreign"));
                Some(request)
            } else {
                None
            }
        })
        .unwrap();
    app.edit_meta(id, SessionEdit::Title("Своё имя".into()));
    assert!(app.title_reply(id, request, "Поздний ответ", true, false));
    assert_eq!(app.chats[&id].meta.title, "Своё имя");
}
