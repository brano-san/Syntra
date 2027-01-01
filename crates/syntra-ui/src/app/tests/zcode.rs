use super::*;
use preferences::Page;
use syntra_core::session::{PendingApproval, QuestionChange};

const Z: ProviderKind = ProviderKind::ZCode;
const MODEL: &str = "test-provider/glm-fixture";

#[test]
fn import_is_scoped_to_the_chosen_runtime_and_cancels_the_old_listing() {
    use super::super::import::Choice as Pick;
    let mut a = scene(0);
    a.settings.zcode = true;
    a.open_import(None);
    a.take_effects();
    a.choose_import(Pick::Provider(Z));
    let request = a
        .take_effects()
        .into_iter()
        .find_map(|e| match e {
            Effect::BrowseImport { request, provider: Z, target: Target::Local } => Some(request),
            _ => None,
        })
        .unwrap();
    let wsl = Target::wsl("guid", "Ubuntu", "dev");
    a.choose_import(Pick::Source(wsl.clone()));
    let effects = a.take_effects();
    assert!(effects.contains(&Effect::CancelImport { request }));
    assert!(effects.iter().any(|e| matches!(e, Effect::BrowseImport {provider: Z, target,..} if *target == wsl)));
    assert!(!effects.iter().any(|e| matches!(e, Effect::ImportOne { .. })));
}

#[test]
fn rechecking_uses_the_preferred_profile_and_hidden_profiles_cannot_offer_login() {
    let mut a = scene(0);
    a.settings.zcode = true;
    let scope = QuotaScope { provider: Z, target: Target::Local, login: Some(73) };
    a.settings.logins.push(syntra_core::quota::SavedLogin { scope: scope.clone(), preferred: true, name: "fixture".into() });
    a.recheck_provider(Z, Target::Local);
    assert!(a.take_effects().contains(&Effect::CheckProfile(scope.clone())));
    a.settings.hidden_logins.push(scope.clone());
    assert!(a.sign_in_rows(&scope).is_empty());
}

fn setup() -> ProviderSetup {
    let mut setup = model_setup("GLM");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models.truncate(1);
        models[0].id = MODEL.into();
        models[0].efforts.clear();
        models[0].default_effort = None;
    }
    setup
}

fn unconfigured() -> [ProviderSetup; 3] {
    let ready = |models| ProviderSetup::Ready { executable: "/opt/zcode".into(), version: None, models, capabilities: Default::default() };
    let ProviderSetup::Ready { mut models, .. } = setup() else { panic!("ready setup expected") };
    models[0].unavailable = true;
    [ready(Vec::new()), ready(models), ProviderSetup::SignedOut { version: None, executable: "/opt/zcode".into(), command: String::new() }]
}

fn offers_sign_in(rows: &[Item]) -> bool {
    rows.iter().any(|r| {
        let text = format!("{} {} {}", r.name, r.detail, r.value.as_deref().unwrap_or_default());
        matches!(r.action, Action::Authenticate(..)) || ["Sign in with", "sign-in required", "zcode login", "Войдите", "Войти", "Требуется вход"].iter().any(|part| text.contains(part))
    })
}

#[test]
fn zcode_without_models_offers_the_account_sign_in_only_outside_wsl() {
    for language in [Language::Russian, Language::English] {
        for target in [Target::Local, Target::wsl("guid", "Ubuntu", "dev")] {
            for state in unconfigured() {
                let mut a = scene(0);
                a.settings.language = language;
                a.settings.zcode = true;
                let l = a.lang();
                let local = target.is_local();
                let help = l.t(if local { L::ModelProviderHelp } else { L::ModelProviderHelpWsl });
                let scope = QuotaScope { provider: Z, target: target.clone(), login: None };
                let index = a.targets.iter().position(|t| t == &target).unwrap();
                a.show(Panel::Settings, Rect::default());
                a.category(Page::Providers);
                a.setting(Setting::InspectHost(Z, index));
                let facts = syntra_core::target::TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() };
                a.update(Update::Host { target: target.clone(), status: HostStatus::Ready(facts) });
                a.update(Update::Setup { provider: Z, target: target.clone(), login: None, setup: state });
                frame(&mut a, 1060.);
                let page = a.popup.as_ref().unwrap().entries.clone();
                assert!(page.iter().any(|r| matches!(r.decor, Decor::ProviderStatus(false)) && r.name.contains(l.t(L::ModelProviderNeeded)) && r.detail == help));
                assert!(page.iter().any(|r| matches!(r.action, Action::AuthGuide(url) if url.starts_with("https://zcode.z.ai/"))));
                assert_eq!(offers_sign_in(&page), local);
                let account = a.login_rows(&scope);
                assert!(account.iter().any(|r| r.name == help));
                assert!(account.iter().any(|r| r.name == l.t(L::CheckAgain) && r.action == Action::LoginRefresh(scope.clone())));
                assert_eq!(offers_sign_in(&account), local);
                assert!(!offers_sign_in(&a.account_rows(None).into_iter().filter(|r| matches!(&r.action, Action::Open(Panel::Login(s)) if *s == scope)).collect::<Vec<_>>()));
                a.setting(Setting::Page(Page::Hosts));
                assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.detail.contains(l.t(L::ModelProviderNeeded))));
                let id = a.current().unwrap();
                let c = a.chats.get_mut(&id).unwrap();
                c.meta.provider = Z;
                c.meta.root.target = target.clone();
                c.meta.settings = ProviderSettings::default();
                let popup = a.setup_items(&a.chats[&id]);
                assert!(popup.iter().any(|r| r.name == help) && popup.iter().any(|r| r.name == l.t(L::CheckAgain) && r.action != Action::Disabled));
                assert_eq!(offers_sign_in(&popup), local);
                assert_eq!(a.sign_in_title(id), None);
                let models = a.model_choices(&a.chats[&id], Selector::Model);
                assert!(models.iter().any(|r| r.name == l.t(L::ModelProviderNeeded)));
                assert_eq!(offers_sign_in(&models), local);
                a.take_effects();
                a.authenticate(scope.clone(), AuthMethod::Terminal);
                assert!(a.take_effects().is_empty());
                a.authenticate(scope.clone(), AuthMethod::Browser);
                let started = a.take_effects();
                assert_eq!(started.len(), usize::from(local));
                assert!(started.iter().all(|e| matches!(e, Effect::Authenticate { scope: s, method: AuthMethod::Browser, .. } if *s == scope)));
            }
        }
    }
}

#[test]
fn a_signed_in_zcode_account_is_shown_with_its_plan_and_can_be_changed() {
    let mut a = scene(0);
    a.settings.zcode = true;
    let scope = QuotaScope { provider: Z, target: Target::Local, login: None };
    let mut state = setup();
    let ProviderSetup::Ready { models, .. } = &mut state else { panic!("ready setup expected") };
    models[0].id = "account:zai-start-plan/GLM-5.3-Flash".into();
    models[0].label = "GLM-5.3-Flash".into();
    let model = models[0].clone();
    a.setup.insert((Z, Target::Local, None), state);
    assert_eq!(super::super::models::choice_label(a.lang(), Z, &model), "GLM-5.3-Flash · Start Plan");
    let rows = a.sign_in_rows(&scope);
    assert_eq!(rows.len(), 1);
    assert!(matches!(rows[0].action, Action::Account(super::super::accounts::Edit::ChangeSignIn(_))));
    a.sign_in.toggle_change(scope.clone());
    let rows = a.sign_in_rows(&scope);
    assert!(rows.iter().any(|r| r.action == Action::Authenticate(Box::new(scope.clone()), AuthMethod::Browser)));
    assert!(rows.iter().any(|r| r.name.contains("/logout")));
}

#[test]
fn zcode_is_labelled_as_a_preview_in_the_provider_list() {
    for (language, label) in [(Language::Russian, "Пробная версия"), (Language::English, "Preview")] {
        let mut a = scene(0);
        a.settings.language = language;
        a.settings.zcode = true;
        a.setup.insert((Z, Target::Local, None), setup());
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Providers);
        frame(&mut a, 1120.);
        let previews: Vec<_> = a.popup.as_ref().unwrap().entries.iter().filter(|r| r.detail.contains(label)).map(|r| r.action.clone()).collect();
        assert!(previews.contains(&Action::Setting(Setting::Inspect(Z))) && previews.contains(&Action::Setting(Setting::Inspect(ProviderKind::ANTIGRAVITY))));
        assert!(!previews.contains(&Action::Setting(Setting::Inspect(ProviderKind::Claude))));
        a.setting(Setting::Inspect(Z));
        frame(&mut a, 1120.);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| matches!(r.decor, Decor::ProviderStatus(true)) && r.detail.contains(label)));
    }
}

#[test]
fn a_zcode_message_with_a_saved_model_is_handed_over_once_while_the_catalogue_loads() {
    for (state, awaiting_catalog) in [None, Some(ProviderSetup::Checking), Some(ProviderSetup::Unknown)].into_iter().flat_map(|state| [(state.clone(), false), (state, true)]) {
        let mut a = scene(0);
        a.settings.zcode = true;
        let mut cx = Window::default();
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = Z;
        c.meta.settings = ProviderSettings { model: Some(MODEL.into()), awaiting_catalog, ..Default::default() };
        a.setup.remove(&(Z, Target::Local, None));
        if let Some(state) = state {
            a.setup.insert((Z, Target::Local, None), state);
        }
        a.event(Event::Text("once".into()), &mut cx);
        a.take_effects();
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        a.update(Update::Setup { provider: Z, target: Target::Local, login: None, setup: setup() });
        frame(&mut a, 1060.);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(a.popup.is_none());
        let sent = a.take_effects().into_iter().filter(|e| matches!(e, Effect::Submit(s) if s.session == id && s.text.as_ref() == "once" && s.settings.model.as_deref() == Some(MODEL) && !s.settings.awaiting_catalog)).count();
        assert_eq!(sent, 1);
        assert!(!a.chats[&id].meta.settings.awaiting_catalog);
    }
}

#[test]
fn a_zcode_message_without_a_usable_model_keeps_its_text_and_explains_why() {
    let loading = std::iter::once((ProviderSetup::Checking, false));
    for (state, dialog) in loading.chain(unconfigured().map(|setup| (setup, true))) {
        let mut a = scene(0);
        a.settings.zcode = true;
        let mut cx = Window::default();
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = Z;
        c.meta.settings = ProviderSettings { model: dialog.then(|| MODEL.into()), ..Default::default() };
        a.setup.insert((Z, Target::Local, None), state);
        a.event(Event::Text("keep".into()), &mut cx);
        a.take_effects();
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
        assert_eq!(a.chats[&id].editor.draft.text, "keep");
        assert_eq!(a.popup.as_ref().map(|p| &p.kind), dialog.then_some(&Panel::Setup(id)));
    }
}

#[test]
fn an_unselected_zcode_model_is_named_without_an_effort() {
    for (language, name) in [(Language::Russian, "Выбрать модель"), (Language::English, "Choose model")] {
        let mut a = scene(0);
        a.settings.language = language;
        a.settings.zcode = true;
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = Z;
        c.meta.settings = ProviderSettings::default();
        let mut ready = setup();
        if let ProviderSetup::Ready { models, .. } = &mut ready {
            models[0].efforts = vec!["max".into()];
            models[0].default_effort = Some("max".into());
        }
        a.setup.insert((Z, Target::Local, None), ready);
        assert_eq!(a.model_names(&a.chats[&id]), (name.to_owned(), a.lang().t(L::DefaultEffort).to_owned()));
        frame(&mut a, 1280.);
        let footer = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name.ends_with(name)).unwrap();
        assert!(!footer.name.contains("Max"));
    }
}

#[test]
fn a_ready_zcode_account_says_that_usage_is_not_provided() {
    for (language, text) in [(Language::Russian, "Готов, лимиты не передаются"), (Language::English, "Ready, usage not provided")] {
        let mut a = scene(0);
        a.settings.language = language;
        a.settings.zcode = true;
        let scope = QuotaScope { provider: Z, target: Target::Local, login: None };
        a.setup.insert((Z, Target::Local, None), setup());
        let observed = syntra_core::event::QuotaObservation { account: None, plan: None, availability: syntra_core::event::QuotaAvailability::Unsupported, buckets: vec![], coverage: syntra_core::event::QuotaCoverage::Full { asked_ms: 1 }, blocked: None };
        a.quota.observe(scope.clone(), 1, observed);
        assert_eq!(quota::usage_status(&a, &scope, a.quota.entry(&scope), a.lang()), text);
        assert!(a.login_rows(&scope).iter().any(|r| r.name == text));
    }
}

#[test]
fn a_missing_zcode_offers_its_website_and_an_executable_side_by_side() {
    let mut a = scene(0);
    a.settings.language = Language::English;
    a.settings.zcode = true;
    a.setup.insert((Z, Target::Local, None), ProviderSetup::Missing { searched: "PATH".into(), tools: None });
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::InspectHost(Z, 0));
    a.setting(Setting::ProviderDiagnostics);
    frame(&mut a, 1060.);
    let rows = &a.popup.as_ref().unwrap().entries;
    let site = Action::ConfigureProvider(Z, true);
    let at = rows.iter().position(|r| r.action == site).unwrap();
    assert_eq!(rows[at].name, "Get ZCode…");
    assert_eq!(rows[at + 1].name, "Choose executable…");
    assert_eq!(rows.iter().filter(|r| r.action == Action::ConfigureProvider(Z, false)).count(), 1);
    assert!(!rows.iter().any(|r| r.action == Action::Setting(Setting::ExpandInstall)));
    a.take_effects();
    a.run(site, Rect::default(), &mut Window::default());
    assert_eq!(a.take_effects(), [Effect::OpenUrl { url: "https://zcode.z.ai/en/docs/install".into() }]);
    a.setup.insert((Z, Target::Local, None), ProviderSetup::Failed { reason: "timeout".into() });
    a.refresh_choices();
    frame(&mut a, 1060.);
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(!rows.iter().any(|r| r.name == "Get ZCode…"));
    assert_eq!(rows.iter().filter(|r| r.action == Action::ConfigureProvider(Z, false)).count(), 1);
}

#[test]
fn wsl_executable_is_validated_and_rechecked_in_exactly_one_distribution() {
    let mut a = scene(0);
    a.settings.zcode = true;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let index = a.targets.iter().position(|t| t == &target).unwrap();
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::InspectHost(Z, index));
    a.setting(Setting::ProviderDiagnostics);
    let mut cx = Window::default();
    frame(&mut a, 1024.);
    let panel = Panel::WslProgram(Z, target.clone());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.action == Action::Open(panel.clone())));
    a.take_effects();
    for path in ["C:/zcode.exe", "/opt/zcode.exe", "/opt/../bin/zcode", "relative"] {
        a.provider_path(Z, target.clone(), Some(Path::new(path)));
        assert!(a.settings.provider_path(Z, &target).is_none());
    }
    a.run(Action::Open(panel.clone()), Rect::default(), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().kind, panel);
    a.event(Event::Text("/opt/bin/zcode".into()), &mut cx);
    frame(&mut a, 1024.);
    a.run(Action::Save, Rect::default(), &mut cx);
    assert_eq!(a.settings.provider_path(Z, &target), Some("/opt/bin/zcode"));
    assert!(a.settings.provider_path(Z, &Target::Local).is_none());
    let checks: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::RecheckProvider { provider, target } = e { Some((provider, target)) } else { None }).collect();
    assert_eq!(checks, [(Z, target)]);
}

#[test]
fn model_selection_is_explicit_and_unavailable_choices_do_not_dispatch() {
    let mut a = scene(0);
    a.settings.zcode = true;
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.setup.insert((Z, Target::Local, None), setup());
    a.show(Panel::ProviderList(Some(id)), Rect::default());
    a.event(Event::Text("glm".into()), &mut cx);
    frame(&mut a, 580.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Provider(id, Z)));
    a.run(Action::Provider(id, Z), Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].meta.provider, Z);
    assert!(!a.model_available(id));
    assert!(!a.can_attach(id, true));
    assert!(a.can_attach(id, false));
    let choice = Action::Pick(id, Choice::Model(Z, Some(MODEL.into())));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == choice && i.name.contains("test-provider")));
    a.run(choice, Rect::default(), &mut cx);
    assert!(a.model_available(id));
    a.event(Event::Text("Привет\nHello".into()), &mut cx);
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let sent: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].settings.model.as_deref(), Some(MODEL));
    assert_eq!(sent[0].settings.permissions, PermissionMode::Ask);
}

#[test]
fn only_advertised_compaction_reaches_the_agent_and_never_as_a_prompt() {
    let mut a = scene(1);
    a.settings.zcode = true;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = Z;
    c.status.turn = None;
    let conn = c.status.connection.unwrap();
    c.commands = Some((conn, vec!["compact".into(), "logout".into(), "unsafe".into()]));
    let help = a.command_entries(id, suggestions::Listing::Help);
    for cmd in ["/unsafe", "/btw", "/fast", "/usage", "/fork"] {
        assert!(!help.iter().any(|i| i.name == cmd));
    }
    for cmd in ["/logout", "/compact", "/plan", "/context", "/resume", "/clear", "/agents", "/tasks"] {
        assert!(help.iter().any(|i| i.name == cmd), "{cmd}");
    }
    for command in ["/logout", "/unsafe", "/compact bad", "/compact"] {
        let c = a.chats.get_mut(&id).unwrap();
        c.editor.select_all();
        c.editor.insert(command, false);
        assert!(a.dispatch_slash(id, &mut Window::default()));
        let sent = a.take_effects();
        if command == "/compact" {
            assert!(matches!(sent.as_slice(), [Effect::Agent(CommandEnvelope { session,connection,command:AgentCommand::Compact })] if *session==id && *connection==conn));
        } else {
            assert!(sent.is_empty());
        }
    }
}

#[test]
fn interactive_answers_use_the_original_request_and_expired_forms_never_become_prompts() {
    for expired in [false, true] {
        let mut a = scene(1);
        a.settings.zcode = true;
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = Z;
        let approval = ApprovalId { connection: c.status.connection.unwrap(), serial: 12 };
        let block = BlockId(3);
        let items: Vec<_> = ["one", "two"].into_iter().map(|name| Question { id: name.into(), header: String::new(), text: format!("{name}?"), choices: vec![], multiple: false, free_text: true, secret: false, optional: false }).collect();
        let request = ApprovalRequest { id: approval, operation: None, blocking: true, subject: ApprovalSubject::Questions(items.clone()), reason: None, options: vec![ApprovalOption { id: "zcode-input".into(), kind: ApprovalChoice::Answer, detail: None }] };
        assert!(request.pinned_question());
        c.questions.receive(&QuestionChange::Asked { block, key: request.question_key(), request: Some(approval), items: items.into(), form: !request.conversational() });
        c.status.approvals.push(PendingApproval { request, block, worker: None, answered: false, failures: 0 });
        for i in 0..2 {
            let q = &mut a.chats.get_mut(&id).unwrap().questions;
            q.editor(block, i).unwrap().insert("ok", false);
            q.edited(block, i);
            if i == 0 {
                a.submit_question(id, block);
            }
        }
        a.take_effects();
        if expired {
            let c = a.chats.get_mut(&id).unwrap();
            c.status.approvals.clear();
            c.questions.receive(&QuestionChange::Failed(approval));
        }
        for _ in 0..2 {
            frame(&mut a, 780.);
            a.submit_question(id, block);
        }
        let effects = a.take_effects();
        assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
        assert_eq!(
            effects.iter().filter(|e| matches!(e, Effect::Agent(CommandEnvelope{connection,command:AgentCommand::ResolveApproval{id:r,option,answers,..},..}) if *connection==approval.connection && *r==approval && option=="zcode-input" && answers.0.len()==2)).count(),
            usize::from(!expired)
        );
    }
}
