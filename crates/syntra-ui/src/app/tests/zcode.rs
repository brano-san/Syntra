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

#[test]
fn zcode_setup_accounts_and_authentication_stay_on_the_selected_target() {
    for (language, scale, label) in [(Language::Russian, 1.5, "Войти в ZCode"), (Language::English, 1., "Sign in to ZCode")] {
        let mut a = scene(0);
        a.settings.language = language;
        let mut gfx = Gfx::new(TestText, 1024);
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Providers);
        a.frame(&mut gfx, FrameInfo { scale, ..info(1120., 800.) });
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.name == "ZCode (GLM)" && r.action == Action::Setting(Setting::Inspect(Z))));
        assert!(!a.settings.enabled(Z));
        a.setting(Setting::Inspect(Z));
        a.setting(Setting::Provider(Z));
        assert!(!a.settings.quota_providers().any(|p| p == Z));
        let target = Target::wsl("guid", "Ubuntu", "dev");
        let scope = QuotaScope { provider: Z, target: target.clone(), login: None };
        let index = a.targets.iter().position(|t| t == &target).unwrap();
        a.setting(Setting::InspectHost(Z, index));
        a.update(Update::Setup { provider: Z, target: target.clone(), login: None, setup: ProviderSetup::SignedOut { version: None, executable: "/opt/zcode".into(), command: "zcode login".into() } });
        frame(&mut a, 1060.);
        let auth = Action::Authenticate(Box::new(scope.clone()), AuthMethod::Terminal);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.name == label && r.action == auth));
        assert!(a.account_rows(None).iter().any(|r| r.action == Action::Open(Panel::Login(scope.clone()))));
        assert!(a.login_rows(&scope).iter().any(|r| r.action == auth));
        a.take_effects();
        a.run(auth, Rect::default(), &mut Window::default());
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Authenticate {scope: s, method:AuthMethod::Terminal, executable, ..} if s == &scope && executable == "/opt/zcode")));
    }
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
    for cmd in ["/logout", "/unsafe", "/btw", "/fast", "/usage", "/fork"] {
        assert!(!help.iter().any(|i| i.name == cmd));
    }
    for cmd in ["/compact", "/plan", "/context", "/resume", "/clear", "/agents", "/tasks"] {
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
