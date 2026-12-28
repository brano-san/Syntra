use super::*;
use availability::Step;
use syntra_core::target::TargetFacts;

fn fresh(provider: ProviderKind, target: &Target) -> (App, SessionId) {
    let mut a = scene(0);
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
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into() } });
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
        let command = if provider == ProviderKind::Claude { "claude auth login" } else { "codex login" };
        let setup = ProviderSetup::SignedOut { executable: "cli".into(), command: command.into() };
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup: setup.clone() });
        inspect(&mut a, id, L::LoginRequired);
        let login = a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::CopyCommand(_))).unwrap();
        assert_eq!(login.action, Action::CopyCommand(command.into()));
        let mut cx = Window::default();
        let check = action(&a, Step::Check);
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup });
        frame(&mut a, 1280.);
        a.run(check, Rect::default(), &mut cx);
        assert!(a.take_effects().is_empty());
        a.run(action(&a, Step::Check), Rect::default(), &mut cx);
        assert!(matches!(a.take_effects().as_slice(), [Effect::RefreshSetup { target: Target::Local }]));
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
    for (setup, reason, detail) in [(ProviderSetup::Missing { searched: "/bin".into() }, L::CliMissing, L::Install), (ProviderSetup::Foreign { found: "codex.exe".into() }, L::CliForeign, L::Foreign)] {
        let (mut a, id) = fresh(provider, &target);
        a.update(Update::Host { target: target.clone(), status: ready("guid") });
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup: model_setup("Other") });
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup });
        inspect(&mut a, id, reason);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.name == a.lang().t(detail)));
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
fn narrow_new_chat_shows_both_folder_and_setup_actions_without_overlap() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.settings.sidebar_open = false;
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let id = a.current().unwrap();
    let provider = a.chats[&id].meta.provider;
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into() } });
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
        for setup in [ProviderSetup::Missing { searched: message.into() }, ProviderSetup::Foreign { found: message.into() }, ProviderSetup::Failed { reason: message.into() }] {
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
