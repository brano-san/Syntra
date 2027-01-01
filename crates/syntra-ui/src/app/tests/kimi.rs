use super::*;
use preferences::Page;
use syntra_core::command::CommandHelp;
use syntra_core::history::{Lineage, Preview};
use syntra_core::records::HistorySource;
use syntra_core::maintenance::ProviderAccess;
use syntra_core::phrase;

const KIMI: ProviderKind = ProviderKind::Kimi;

fn local() -> QuotaScope {
    QuotaScope { provider: KIMI, target: Target::Local, login: None }
}

fn ready_setup() -> ProviderSetup {
    let ProviderSetup::Ready { models, .. } = model_setup("Kimi") else { panic!() };
    let model = |id: &str, label: &str, description: &str| ModelInfo { id: id.into(), label: label.into(), description: description.into(), efforts: vec!["low".into(), "high".into()], ..models[0].clone() };
    let models = vec![model("kimi-code/k3", "Kimi K3", ""), ModelInfo { is_default: false, ..model("example/large", "Example Large", phrase!("Other provider: example. May be charged separately.", "Другой поставщик: example. Может оплачиваться отдельно.")) }];
    ProviderSetup::Ready { executable: "C:/Tools/kimi.exe".into(), version: Some("2.13.0".into()), models, capabilities: Capabilities::default() }
}

fn signed_out() -> ProviderSetup {
    ProviderSetup::SignedOut { version: None, executable: "C:/Tools/kimi.exe".into(), command: "kimi login".into() }
}

fn setup(app: &mut App, setup: ProviderSetup) {
    app.update(Update::Setup { provider: KIMI, target: Target::Local, login: None, setup });
    apply_all(app);
}

fn app(index: usize, language: Language) -> App {
    let mut app = scene(index);
    app.settings.language = language;
    app.settings.reduce_motion = true;
    app.settings.acp.insert(AcpAgent::Kimi);
    app
}

fn chat(language: Language) -> (App, SessionId) {
    let mut app = app(1, language);
    let id = app.current().unwrap();
    let chat = app.chats.get_mut(&id).unwrap();
    chat.meta.provider = KIMI;
    chat.meta.settings.model = Some("kimi-code/k3".into());
    chat.status.turn = None;
    let settings = chat.meta.settings.clone();
    chat.status.ready.as_mut().unwrap().settings = settings;
    (app, id)
}

fn page(app: &mut App) {
    app.show(Panel::Settings, Rect::default());
    app.category(Page::Providers);
    app.setting(Setting::Inspect(KIMI));
    frame(app, 1280.);
}

fn rows(app: &App) -> &[Item] {
    &app.popup.as_ref().unwrap().entries
}

fn shows(app: &App, text: &str) -> bool {
    rows(app).iter().any(|row| [&*row.name, &*row.detail].iter().any(|s| s.contains(text))) || app.surface.tree.nodes.iter().any(|node| node.name.contains(text) || [node.help.as_deref(), node.value.as_deref()].into_iter().flatten().any(|s| s.contains(text)))
}

fn click(app: &mut App, name: &str) {
    let action = rows(app).iter().find(|row| row.name == name).unwrap_or_else(|| panic!("{name}: {:?}", rows(app).iter().map(|row| row.name.to_string()).collect::<Vec<_>>())).action.clone();
    app.run(action, Rect::default(), &mut Window::default());
    frame(app, 1280.);
}

fn login(app: &mut App) -> u64 {
    click(app, if app.lang().0 { "Войти в Kimi" } else { "Sign in to Kimi" });
    app.take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Authenticate { request, method: AuthMethod::Device, scope, .. } if scope == local() => Some(request),
            _ => None,
        })
        .unwrap()
}

fn cancelled(app: &mut App, request: u64) -> bool {
    app.take_effects().iter().any(|effect| *effect == Effect::CancelAuthentication { request })
}

#[test]
fn device_sign_in_shows_the_code_and_every_end_removes_it() {
    for (language, cancel, copy) in [(Language::English, "Waiting for sign-in", "Copy code"), (Language::Russian, "Ожидание входа", "Копировать код")] {
        let mut a = app(0, language);
        setup(&mut a, signed_out());
        page(&mut a);
        assert!(!shows(&a, "/login"));
        for end in 0..4 {
            let request = login(&mut a);
            a.update(Update::SignInCode { request: request + 1, url: "https://example.com/device".into(), code: "WRONG".into() });
            a.update(Update::SignInCode { request, url: "https://example.com/device".into(), code: "ABCD-EFGH".into() });
            frame(&mut a, 1280.);
            assert!(!shows(&a, "WRONG"));
            assert!(a.surface.tree.nodes.iter().any(|node| node.name.contains("ABCD-EFGH")));
            assert!(shows(&a, copy), "{language:?}");
            assert!(!a.take_effects().iter().any(|effect| matches!(effect, Effect::OpenUrl { .. })));
            a.run(Action::OpenSignIn(request), Rect::default(), &mut Window::default());
            assert!(a.take_effects().iter().any(|effect| matches!(effect, Effect::OpenUrl { url } if url == "https://example.com/device")));
            frame(&mut a, 1280.);
            match end {
                0 => {
                    click(&mut a, cancel);
                    assert!(cancelled(&mut a, request));
                    a.update(Update::Authentication { request, result: AuthResult::Cancelled });
                }
                1 => a.update(Update::Authentication { request, result: AuthResult::Denied }),
                2 => {
                    key(&mut a, &mut Window::default(), Key::Escape, Mods::NONE);
                    while a.popup.is_some() {
                        key(&mut a, &mut Window::default(), Key::Escape, Mods::NONE);
                    }
                    assert!(cancelled(&mut a, request));
                    a.update(Update::Authentication { request, result: AuthResult::Cancelled });
                    page(&mut a);
                }
                _ => {
                    a.settings.acp.clear();
                    frame(&mut a, 1280.);
                    assert!(cancelled(&mut a, request));
                    a.update(Update::Authentication { request, result: AuthResult::Cancelled });
                    a.settings.acp.insert(AcpAgent::Kimi);
                }
            }
            frame(&mut a, 1280.);
            assert!(!shows(&a, "ABCD-EFGH"), "{end}");
            assert!(a.sign_in.page(request).is_none());
            a.update(Update::SignInCode { request, url: "https://example.com/device".into(), code: "LATE".into() });
            frame(&mut a, 1280.);
            assert!(!shows(&a, "LATE"));
            a.take_effects();
        }
    }
}

#[test]
fn on_demand_check_runs_once_and_not_at_launch() {
    let checks = |a: &mut App| a.take_effects().into_iter().filter(|effect| *effect == Effect::CheckProfile(local())).count();
    let mut a = app(0, Language::English);
    frame(&mut a, 1280.);
    assert_eq!(checks(&mut a), 0);
    page(&mut a);
    assert_eq!(checks(&mut a), 1);
    frame(&mut a, 1280.);
    assert_eq!(checks(&mut a), 0);
    for outcome in [ProviderSetup::Checking, ProviderSetup::Missing { searched: "kimi".into(), tools: None }] {
        setup(&mut a, outcome);
        for _ in 0..3 {
            frame(&mut a, 1280.);
            assert_eq!(checks(&mut a), 0);
        }
    }
    let (mut a, _) = chat(Language::English);
    frame(&mut a, 1280.);
    assert_eq!(checks(&mut a), 1);
    a.settings.acp.clear();
    a.setup.clear();
    assert_eq!(checks(&mut a), 0);
    let mut a = app(0, Language::English);
    let id = a.current().unwrap();
    a.show(Panel::ProviderList(Some(id)), Rect::default());
    assert_eq!(checks(&mut a), 1);
}

#[test]
fn a_draft_warns_about_project_skills_before_the_first_message() {
    use syntra_core::records::ProjectSkills;
    for (language, expected) in [(Language::English, "This project adds its own skills: deploy. Kimi Code loads them"), (Language::Russian, "В проекте есть собственные навыки: deploy.")] {
        let (mut a, id) = chat(language);
        frame(&mut a, 1280.);
        let asked = |a: &mut App| a.take_effects().into_iter().filter(|effect| matches!(effect, Effect::ProjectSkills { session, .. } if *session == id)).count();
        assert_eq!(asked(&mut a), 0);
        let connection = a.chats.get_mut(&id).unwrap().status.connection.take();
        assert_eq!((asked(&mut a), asked(&mut a)), (1, 0));
        let found = |root: &str| ProjectSkills { root: TargetPath { target: Target::Local, path: root.into() }, names: vec!["deploy".into()] };
        let root = a.chats[&id].meta.root.path.to_string();
        let shown = |a: &mut App, width| {
            frame(a, width);
            a.surface.tree.nodes.iter().any(|node| node.name.starts_with(expected) && node.help.as_deref().is_some_and(|help| help.contains(".kimi-code/skills")))
        };
        a.update(Update::DraftSkills { session: id, found: found("Z:/elsewhere") });
        assert!(!shown(&mut a, 1280.));
        a.update(Update::DraftSkills { session: id, found: found(&root) });
        for started in [true, false] {
            a.chats.get_mut(&id).unwrap().started = started;
            assert!(shown(&mut a, 1280.) && shown(&mut a, 700.), "{started}");
        }
        a.chats.get_mut(&id).unwrap().status.connection = connection;
        assert!(!shown(&mut a, 1280.));
        assert_eq!(asked(&mut a), 0);
        a.chats.get_mut(&id).unwrap().status.connection = None;
        a.update(Update::ProjectSkills(found(&root)));
        assert_eq!(asked(&mut a), 1);
        a.update(Update::DraftSkills { session: id, found: found(&root) });
        assert!(!shown(&mut a, 1280.), "skills announced in a chat are not repeated");
    }
}

#[test]
fn payment_source_is_requested_once_and_described_honestly() {
    let asks = |a: &mut App| a.take_effects().into_iter().filter(|effect| *effect == Effect::InspectAccess { provider: KIMI, target: Target::Local }).count();
    let mut a = app(0, Language::English);
    setup(&mut a, ready_setup());
    assert_eq!(asks(&mut a), 0);
    page(&mut a);
    assert_eq!(asks(&mut a), 1);
    frame(&mut a, 1280.);
    assert_eq!(asks(&mut a), 0);
    assert!(shows(&a, "Checking the payment source"));
    let access = |access| Update::ProviderAccess { provider: KIMI, target: Target::Local, access };
    a.update(access(None));
    frame(&mut a, 1280.);
    assert!(shows(&a, "Payment source unknown"));
    a.update(access(Some(ProviderAccess { subscription: true, others: vec!["example".into()], overrides: vec!["KIMI_BASE_URL".into()] })));
    frame(&mut a, 1280.);
    for text in ["Kimi account", "example. Their models may be charged separately.", "KIMI_BASE_URL", "never switches to a paid source", "Limits are not provided by the CLI"] {
        assert!(shows(&a, text), "{text}");
    }
    setup(&mut a, signed_out());
    frame(&mut a, 1280.);
    assert!(!shows(&a, "KIMI_BASE_URL"));
    assert_eq!(asks(&mut a), 0);
    setup(&mut a, ready_setup());
    assert_eq!(asks(&mut a), 1);
}

#[test]
fn the_account_page_checks_the_payment_source_and_offers_a_sign_in_without_an_account() {
    let mut a = app(0, Language::English);
    setup(&mut a, ready_setup());
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Accounts);
    a.run(Action::Open(Panel::Login(local())), Rect::default(), &mut Window::default());
    frame(&mut a, 1280.);
    assert!(a.take_effects().contains(&Effect::InspectAccess { provider: KIMI, target: Target::Local }));
    a.update(Update::ProviderAccess { provider: KIMI, target: Target::Local, access: Some(ProviderAccess { subscription: false, others: vec!["example".into()], overrides: vec![] }) });
    frame(&mut a, 1280.);
    assert!(shows(&a, "Sign in to Kimi") && !shows(&a, "Sign out…"));
}

#[test]
fn sign_out_needs_confirmation_and_switching_signs_in_again() {
    for switch in [false, true] {
        let mut a = app(0, Language::English);
        setup(&mut a, ready_setup());
        a.take_effects();
        page(&mut a);
        click(&mut a, if switch { "Switch account…" } else { "Sign out…" });
        assert!(shows(&a, "signs out every Kimi app"));
        assert!(!a.take_effects().iter().any(|effect| matches!(effect, Effect::Utility { .. })));
        click(&mut a, if switch { "Sign out and switch" } else { "Sign out" });
        let effects = a.take_effects();
        let requests = effects.iter().filter_map(|effect| if let Effect::Utility { request, operation: Utility::Logout(KIMI), .. } = effect { Some(*request) } else { None }).collect::<Vec<_>>();
        let [request] = requests[..] else { panic!("{effects:?}") };
        frame(&mut a, 1280.);
        assert!(shows(&a, "Signing out…"));
        a.update(Update::Utility { request, result: Ok("".into()), logout: None });
        apply_all(&mut a);
        let effects = a.take_effects();
        assert!(effects.contains(&Effect::CheckProfile(local())));
        assert!(!effects.iter().any(|effect| matches!(effect, Effect::Authenticate { .. })));
        setup(&mut a, signed_out());
        frame(&mut a, 1280.);
        let started = a.take_effects().iter().filter(|effect| matches!(effect, Effect::Authenticate { method: AuthMethod::Device, .. })).count();
        assert_eq!(started, usize::from(switch));
    }
}

fn installers(app: &mut App) {
    use syntra_core::maintenance::{Installer, Inventory};
    let request = app.take_effects().into_iter().find_map(|effect| if let Effect::Maintain { request, provider: KIMI, .. } = effect { Some(request) } else { None }).unwrap();
    let commands = Installer::ALL.into_iter().filter_map(|method| Some((method, method.command(KIMI, cfg!(windows))?.to_owned()))).collect();
    app.update(Update::Inventory { request, inventory: Inventory { commands, ..Inventory::default() } });
    frame(app, 1280.);
    let install = if app.lang().0 { "Установить Kimi Code" } else { "Install Kimi Code" };
    click(app, install);
}

#[test]
fn an_outdated_cli_offers_installation_and_names_side_effects() {
    use syntra_core::maintenance::Installer;
    for (language, effect) in [(Language::English, "kimi-legacy"), (Language::Russian, "переименует")] {
        let mut a = app(0, language);
        setup(&mut a, ProviderSetup::Incompatible { reason: "Old CLI".into() });
        page(&mut a);
        installers(&mut a);
        frame(&mut a, 1280.);
        assert!(shows(&a, "24.15+") && shows(&a, "@moonshot-ai/kimi-code"));
        a.setting(Setting::SelectInstaller(Some(Installer::Official)));
        frame(&mut a, 1280.);
        assert_eq!(shows(&a, effect), cfg!(windows));
        a.setting(Setting::SelectInstaller(Some(Installer::Npm)));
        frame(&mut a, 1280.);
        assert!(!shows(&a, effect));
    }
}

#[test]
fn typed_account_commands_open_surfaces_and_keep_the_draft() {
    let (mut a, id) = chat(Language::English);
    setup(&mut a, ready_setup());
    let mut cx = Window::default();
    for command in ["/login", "/logout"] {
        frame(&mut a, 1280.);
        a.take_effects();
        a.chats.get_mut(&id).unwrap().editor.draft.text = command.into();
        a.run(Action::Submit(id, None), Rect::default(), &mut cx);
        frame(&mut a, 1280.);
        assert!(a.popup.is_some(), "{command}");
        assert_eq!(a.chats[&id].editor.draft.text, command);
        assert!(!a.take_effects().iter().any(|effect| matches!(effect, Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Utility { .. } | Effect::Authenticate { .. })), "{command}");
        a.popup = None;
    }
}

#[test]
fn limits_are_explicitly_unknown_and_never_a_percentage() {
    for (language, text) in [(Language::English, "limits are not provided by the CLI"), (Language::Russian, "CLI не сообщает лимиты")] {
        let (mut a, _) = chat(language);
        frame(&mut a, 1280.);
        let bar = a.surface.tree.nodes.iter().find(|node| node.name == a.lang().t(L::Quota)).unwrap();
        let help = [bar.value.as_deref(), bar.help.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("\n");
        let kimi = help.lines().find(|line| line.contains("Kimi")).unwrap_or_else(|| panic!("{help}"));
        assert!(kimi.contains(text) && !kimi.contains('%'), "{kimi}");
        a.show(Panel::Quota, Rect::default());
        frame(&mut a, 1280.);
        let links = rows(&a).iter().filter(|row| matches!(row.action, Action::AuthGuide(url) if url.starts_with("https://www.kimi."))).count();
        assert_eq!(links, 2);
        a.settings.acp.clear();
        frame(&mut a, 1280.);
        assert!(!rows(&a).iter().any(|row| row.name.contains("Kimi")));
    }
}

#[test]
fn modes_models_and_other_sources_are_named_plainly() {
    let (mut a, id) = chat(Language::English);
    setup(&mut a, ready_setup());
    a.show(Panel::Select(id, Selector::Permission), Rect::new(300., 600., 100., 26.));
    frame(&mut a, 1280.);
    let offered = [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::ReadOnly, PermissionMode::Auto, PermissionMode::Full].into_iter().filter(|mode| KIMI.supports_permission(*mode)).collect::<Vec<_>>();
    assert_eq!(offered.len(), 4);
    for mode in offered {
        assert!(rows(&a).iter().any(|row| row.name == a.lang().provider_permission(KIMI, mode)), "{mode:?}");
    }
    a.show(Panel::Select(id, Selector::Model), Rect::new(300., 600., 100., 26.));
    frame(&mut a, 1280.);
    assert!(shows(&a, "Kimi K3") && shows(&a, "Example Large") && shows(&a, "charged separately"));
    a.popup = None;
    let marker = |a: &App| a.surface.tree.nodes.iter().any(|node| node.name.contains("Other provider"));
    frame(&mut a, 1280.);
    assert!(!marker(&a));
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.settings.model = Some("example/large".into());
    chat.status.ready.as_mut().unwrap().settings.model = Some("example/large".into());
    for width in [1280., 620., 420.] {
        frame(&mut a, width);
        assert!(marker(&a), "{width}");
    }
}

fn help(name: &str, description: &str, hint: &str) -> CommandHelp {
    CommandHelp { name: name.into(), description: description.into(), hint: hint.into() }
}

#[test]
fn provider_commands_show_their_help_and_undo_warns_about_files() {
    let (mut a, id) = chat(Language::English);
    setup(&mut a, ready_setup());
    let connection = a.chats[&id].status.connection.unwrap();
    let help = vec![help("undo", "Remove the last turn", "[count]"), help("skill:release.notes", "Draft release notes", ""), help("compact", "Shorten the context", "")];
    a.update(Update::ProviderCommands { session: id, connection, revision: 1, names: help.iter().map(|h| h.name.clone()).collect(), help });
    frame(&mut a, 1280.);
    a.focus_field(Field::Composer(id));
    a.event(Event::Text("/rel".into()), &mut Window::default());
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|node| node.name.contains("/skill:release.notes") && node.name.contains("Draft release notes")), "{:?}", a.surface.tree.nodes.iter().map(|n| &n.name).collect::<Vec<_>>());
    a.chats.get_mut(&id).unwrap().editor.draft.text = "/undo 2".into();
    a.run(Action::Submit(id, None), Rect::default(), &mut Window::default());
    frame(&mut a, 1280.);
    assert!(shows(&a, "Changed files stay as they are"));
    assert!(!a.take_effects().iter().any(|effect| matches!(effect, Effect::Submit(_) | Effect::Enqueue { .. })));
    a.popup = None;
    a.chats.get_mut(&id).unwrap().editor.draft.text = "/nonsense".into();
    a.run(Action::Submit(id, None), Rect::default(), &mut Window::default());
    assert!(!a.take_effects().iter().any(|effect| matches!(effect, Effect::Submit(_) | Effect::Enqueue { .. })));
    assert_eq!(a.chats[&id].editor.draft.text, "/nonsense");
}

fn option(id: &str, kind: ApprovalChoice, detail: &str) -> ApprovalOption {
    ApprovalOption { id: id.into(), kind, detail: Some(detail.into()) }
}

const PLAN: &str = "## Release plan\n\n1. Update the changelog\n2. Run the tests\n\n```sh\ncargo test --workspace\n```\n\n| Step | Owner |\n| --- | --- |\n| Tests | Main agent |\n";

fn plan(connection: ConnectionId) -> ApprovalRequest {
    ApprovalRequest {
        id: ApprovalId { connection, serial: 9 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Tool { name: "ExitPlanMode".into(), input: PLAN.into() },
        reason: None,
        options: vec![
            option("plan_opt_0", ApprovalChoice::AllowOnce, "Keep the old format"),
            option("plan_opt_1", ApprovalChoice::AllowOnce, "Move to the new format"),
            option("plan_revise", ApprovalChoice::Deny, "Revise"),
            option("plan_reject_and_exit", ApprovalChoice::Deny, "Reject and Exit"),
        ],
    }
}

fn talk(app: &mut App, id: SessionId, events: impl FnOnce(ConnectionId) -> Vec<AgentEvent>) -> ConnectionId {
    let meta = app.chats[&id].meta.clone();
    let connection = ConnectionId::fresh();
    let mut state = SessionState::new(id, Resume::default());
    state.connecting(connection);
    let ready = AgentEvent::Ready(SessionReady { external_id: "demo".into(), cwd: meta.root.path.to_string(), settings: meta.settings.clone(), executable: None, provider_version: None, capabilities: Capabilities { interrupt: true, ..Capabilities::default() } });
    for event in std::iter::once(ready).chain(events(connection)) {
        state.apply(SessionEvent { session: id, connection, at_ms: 1000, scope: Scope::Foreground, event });
    }
    let chat = Chat::stored(StoredSession { meta, revision: 0, blocks: 0, draft: Draft::default(), workers: Workers::default(), view: ViewState::default() });
    app.chats.insert(id, chat);
    let (chats, effects) = (&mut app.chats, &mut app.effects);
    chats.get_mut(&id).unwrap().show(effects);
    app.update(Update::Session(state.take_batch().unwrap()));
    apply_all(app);
    app.take_effects();
    connection
}

#[test]
fn plan_options_stay_distinct_and_answer_by_id() {
    let (mut a, id) = chat(Language::English);
    setup(&mut a, ready_setup());
    talk(&mut a, id, |connection| vec![AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown }, AgentEvent::ApprovalRequested(plan(connection))]);
    let request = a.chats[&id].status.approvals[0].request.clone();
    let labels = request.options.iter().map(|option| Lang(false).offer_button(Some(KIMI), &request, option)).collect::<Vec<_>>();
    assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 4, "{labels:?}");
    a.show(Panel::Approval(id, request.id), Rect::default());
    frame(&mut a, 1280.);
    assert!(shows(&a, "Approve this plan?"));
    a.popup = None;
    a.take_effects();
    a.run(Action::Answer(id, request.id, "plan_opt_1".into()), Rect::default(), &mut Window::default());
    let effects = a.take_effects();
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Agent(CommandEnvelope { command: AgentCommand::ResolveApproval { .. }, .. }) if format!("{effect:?}").contains("plan_opt_1"))), "{effects:?}");
}

fn imported(language: Language) -> (App, SessionId) {
    let (mut a, id) = chat(language);
    setup(&mut a, ready_setup());
    let chat = a.chats.get_mut(&id).unwrap();
    chat.status.connection = None;
    chat.status.ready = None;
    chat.status.link = Link::Idle;
    chat.meta.external_id = None;
    let history = Arc::make_mut(&mut chat.meta.history);
    history.source = Some(HistorySource { session: "session_demo".into(), profile: 1, directory: "D:/Projects/Syntra".into(), agent: None });
    a.take_effects();
    (a, id)
}

#[test]
fn imported_chat_continues_as_a_copy_or_asks_before_using_the_original() {
    let sent = |a: &mut App| a.take_effects().into_iter().filter_map(|effect| if let Effect::ContinueImport { session, original } = effect { Some((session, original)) } else { None }).collect::<Vec<_>>();
    for width in [1280., 420.] {
        let (mut a, id) = imported(Language::English);
        frame(&mut a, width);
        button(&a, &Action::Open(Panel::ContinueOriginal(id)));
        let copy = Action::ContinueImport(id, false);
        button(&a, &copy);
        let mut cx = Window::default();
        for _ in 0..2 {
            a.run(copy.clone(), Rect::default(), &mut cx);
        }
        assert_eq!(sent(&mut a), [(id, false)]);
        let (mut a, id) = imported(Language::English);
        let original = Action::ContinueImport(id, true);
        a.run(original.clone(), Rect::default(), &mut cx);
        assert!(sent(&mut a).is_empty());
        a.run(Action::Open(Panel::ContinueOriginal(id)), Rect::default(), &mut cx);
        frame(&mut a, width);
        for text in ["cannot use this session", "leaves the Kimi archive", "may be rewritten"] {
            assert!(shows(&a, text), "{text}");
        }
        assert!(sent(&mut a).is_empty());
        a.run(original, Rect::default(), &mut cx);
        assert_eq!(sent(&mut a), [(id, true)]);
    }
}

fn history(app: &mut App) {
    let workspace = app.projects[0].workspaces[0].clone();
    let row = |i: usize, title: &str, archived: bool, client: Option<&str>| {
        Arc::new(Preview {
            lineage: Lineage { archived, client: client.map(Into::into), ..Lineage::default() },
            provider: KIMI,
            file: TargetPath { target: Target::Local, path: format!("session-{i}").into() },
            source: HistorySource { session: format!("session-{i}").into(), profile: 1, directory: workspace.root.path.to_string(), agent: None },
            size: 1200,
            title: title.into(),
            model: Some("kimi-code/k3".into()),
            date: None,
            at_ms: 0,
            last_activity_ms: 0,
            count: Some(4),
            damaged: false,
        })
    };
    let listing = syntra_core::history::Listing { rows: vec![row(0, "Release notes", true, Some("Kimi Desktop")), row(1, "Parser tests", false, None)], ..Default::default() };
    app.setting(Setting::DiscoverHistory);
    app.hosts.clear();
    app.event(Event::Focus(false), &mut Window::default());
    app.event(Event::Focus(true), &mut Window::default());
    let request = app.take_effects().into_iter().find_map(|effect| if let Effect::DiscoverHistory { request, .. } = effect { Some(request) } else { None }).unwrap();
    app.update(Update::DiscoveredHistory { request, groups: vec![crate::effect::CliHistory { provider: KIMI, workspace, listing }], cut: Vec::new() });
    apply_all(app);
    app.run(Action::OpenDiscovered, Rect::default(), &mut Window::default());
}

#[test]
fn import_list_marks_archived_sessions_and_their_app() {
    let mut a = app(0, Language::English);
    history(&mut a);
    frame(&mut a, 1280.);
    let marked = |text: &str| a.surface.tree.nodes.iter().filter(|node| [Some(node.name.as_str()), node.value.as_deref(), node.help.as_deref()].into_iter().flatten().any(|s| s.contains(text))).count();
    assert!(marked("Kimi Desktop") > 0 && marked("Archived") > 0);
}

#[cfg(windows)]
mod shots;
