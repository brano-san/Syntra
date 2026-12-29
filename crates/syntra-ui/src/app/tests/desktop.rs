use super::*;
use super::super::accounts::Edit;
use preferences::{Page, Select};

#[test]
fn settings_retains_focus_selection_query_and_scroll_while_switching_apps() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    frame(&mut a, 1280.);
    let all: HashSet<_> = a
        .popup
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .filter_map(|row| match row.action {
            Action::Setting(Setting::Inspect(p)) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(all, ProviderKind::ALL.into_iter().chain(AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)).collect());
    a.setting(Setting::Catalog);
    a.event(Event::Text("code".into()), &mut cx);
    frame(&mut a, 1280.);
    let agent = ProviderKind::Acp(AcpAgent::OpenCode);
    let p = a.popup.as_mut().unwrap();
    let field = p.field;
    p.scroll = 14.;
    a.setting(Setting::Inspect(agent));
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Focus(true), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.kind, Panel::Settings);
    assert_eq!(p.field, field);
    assert_eq!(p.editor.draft.text, "code");
    assert_eq!(p.entries[p.selected].action, Action::Setting(Setting::Inspect(agent)));
    assert_eq!(p.scroll, 14.);
    a.event(Event::Text("x".into()), &mut cx);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "codex");
    a.category(Page::Appearance);
    a.setting(Setting::Menu(Select::Theme));
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Focus(true), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 960.);
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.entries[p.selected].action, Action::Setting(Setting::Menu(Select::Theme)));
    assert_eq!(p.kind, Panel::Settings);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
}

#[test]
fn provider_catalog_reveals_the_last_of_many_long_rows_at_high_dpi() {
    let mut a = scene(0);
    a.settings.language = Language::Russian;
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    frame(&mut a, 1280.);
    let mut p = a.popup.take().unwrap();
    let provider = ProviderKind::Acp(AcpAgent::OpenCode);
    p.entries = (0..64).map(|i| Item::new(format!("Проверка доступности провайдера {i}"), Action::Setting(Setting::Inspect(provider))).help("Проверить подключение в выбранной среде выполнения и выбрать модель для новых чатов")).collect();
    p.selected = 63;
    p.reveal = true;
    let mut gfx = Gfx::new(TestText, 65536);
    a.size = Rect::new(0., 0., 1280., 960.);
    let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut gfx, palette: DARK, scale: 2., text_scale: 1., now: Instant::now(), now_ms: now_ms(), pointer: None, russian: true, animate: false, next_frame: None };
    a.draw_settings(&mut ui, &mut p, &mut None);
    assert!(p.scroll > 0.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.ends_with("провайдера 63") && n.bounds.bottom() <= 960.));
}

#[test]
fn hiding_cli_and_isolated_accounts_keeps_existing_bindings_and_requires_confirmation() {
    for login in [None, Some(99)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        let chat = a.chats.get_mut(&id).unwrap();
        Arc::make_mut(&mut chat.meta.history).login = login;
        let scope = chat.meta.quota_scope();
        let connection = chat.status.connection;
        if login.is_some() {
            a.settings.logins.push(SavedLogin { scope: scope.clone(), preferred: true, name: "Team".into() });
        }
        a.settings.quota_pins.push(QuotaPin { scope: scope.clone(), identity: 314 });
        a.run(Action::Open(Panel::Accounts(None)), Rect::default(), &mut cx);
        a.run(Action::Open(Panel::Login(scope.clone())), Rect::default(), &mut cx);
        let remove = Action::Account(Edit::Remove(scope.clone()));
        a.run(remove.clone(), Rect::default(), &mut cx);
        assert!(a.settings.hidden_logins.is_empty());
        let request = Action::Account(Edit::Confirm(scope.clone()));
        a.run(request.clone(), Rect::default(), &mut cx);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert!(a.settings.hidden_logins.is_empty());
        a.run(request, Rect::default(), &mut cx);
        a.run(remove, Rect::default(), &mut cx);
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
        a.settings = serde_json::from_slice(&serde_json::to_vec(&a.settings).unwrap()).unwrap();
        assert_eq!(a.settings.hidden_logins, vec![scope.clone()]);
        assert!(a.settings.quota_pins.is_empty());
        assert_eq!(a.chats[&id].meta.quota_scope(), scope);
        assert_eq!(a.chats[&id].status.connection, connection);
        assert!(a.settings.accepts_login(&scope));
        assert!(!a.login_scopes(scope.provider, &scope.target).contains(&scope));
        assert!(!a.can_check_usage(&scope));
        if login.is_some() {
            let setup = a.setup_items(&a.chats[&id]);
            assert!(setup.iter().any(|r| r.action == Action::Open(Panel::Login(scope.clone()))));
            assert!(!setup.iter().any(|r| matches!(r.action, Action::Account(_))));
            a.edit_account(Edit::Prefer(scope.clone()));
            assert!(!a.settings.logins.iter().any(|p| p.scope == scope && p.preferred));
        }
        let rows = a.login_rows(&scope);
        assert!(rows.iter().any(|r| r.action == Action::Account(Edit::Restore(scope.clone()))));
        assert!(!rows.iter().any(|r| matches!(r.action, Action::Account(Edit::Prefer(_) | Edit::Confirm(_)))));
        a.run(Action::Account(Edit::Restore(scope.clone())), Rect::default(), &mut cx);
        assert!(a.login_scopes(scope.provider, &scope.target).contains(&scope));
    }
}

#[test]
fn side_buttons_use_the_active_child_and_leave_drafts_intact() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.workers = Workers::restore(vec![worker("child", "Review", WorkerKind::Agent, None)]);
    chat.editor.insert("draft", false);
    let draft = chat.editor.draft.text.clone();
    a.run(Action::Stream(id, Some("child".into())), Rect::default(), &mut cx);
    for button in [MouseButton::Back, MouseButton::Forward, MouseButton::Back] {
        frame(&mut a, 1440.);
        a.event(Event::MouseDown { x: 120., y: 430., button, clicks: 1, mods: Mods::NONE }, &mut cx);
        a.event(Event::MouseUp { x: 120., y: 430., button, mods: Mods::NONE }, &mut cx);
        assert_eq!(a.current(), Some(id));
        assert_eq!(a.chats[&id].scope == Scope::Foreground, button == MouseButton::Back);
        assert_eq!(a.chats[&id].editor.draft.text, draft);
    }
    let tab = a.chats.keys().filter(|other| **other != id).find_map(|other| a.layout.session_tab(*other)).unwrap();
    a.run(Action::Tab(tab), Rect::default(), &mut cx);
    a.run(Action::Back(true), Rect::default(), &mut cx);
    assert_eq!(a.current(), Some(id));
    a.run(Action::Back(false), Rect::default(), &mut cx);
    assert_eq!(a.active(), Some(tab));
}

#[test]
fn stale_and_fresh_usage_share_thresholds_in_both_themes() {
    for p in [DARK, LIGHT] {
        for (used, expected) in [(0., p.green), (46., p.green), (70., p.amber), (89., p.amber), (90., p.red), (100., p.red)] {
            assert_eq!(quota::meter_color(p, used, false), expected);
            let stale = quota::meter_color(p, used, true);
            assert_ne!(stale, expected);
            assert_ne!(stale, p.secondary);
        }
    }
}

#[test]
fn shared_hover_help_is_opt_in_and_does_not_replace_accessibility_descriptions() {
    let mut node = Node::new(1, None, Role::Button, "Label", Rect::default());
    node.value = Some("Value".into());
    node.help = Some("An accessible description".into());
    assert_eq!(node.tooltip(), None);
    node.show_help = true;
    assert_eq!(node.tooltip(), Some("An accessible description"));
    let mut app = scene(1);
    let mut window = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let view = info(1380., 920.);
    app.frame(&mut gfx, view);
    assert!(app.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.tooltip().is_some()));
    app.show(Panel::Settings, Rect::default());
    app.category(Page::Appearance);
    app.frame(&mut gfx, view);
    let row = button(&app, &Action::Setting(Setting::Menu(Select::Theme)));
    app.event(Event::MouseMove { x: row.x + 20., y: row.y + 10., mods: Mods::NONE }, &mut window);
    app.frame(&mut gfx, view);
    let n = app.surface.tree.nodes.iter().find(|n| n.bounds == row && n.role == Role::MenuItem).unwrap();
    assert!(n.help.is_some());
    assert!(n.tooltip().is_none());
    app.event(Event::Wheel { x: row.x + 20., y: row.y + 10., dx: 0., dy: -4., precise: false, mods: Mods::NONE }, &mut window);
    app.frame(&mut gfx, view);
    app.event(Event::Focus(false), &mut window);
    assert!(app.hover_id.is_none());
}

#[test]
fn installed_font_roles_are_searchable_independent_and_resettable() {
    let mut app = scene(1);
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let view = info(1366., 920.);
    app.settings.language = Language::English;
    app.settings.appearance = serde_json::from_str(r#"{"reading_font":1}"#).unwrap();
    app.show(Panel::Settings, Rect::default());
    app.category(Page::Chat);
    app.frame(&mut gfx, view);
    app.setting(Setting::Menu(Select::Font));
    let req = app.take_effects().into_iter().find_map(|e| if let Effect::ListFonts(id) = e { Some(id) } else { None }).unwrap();
    app.receive_fonts(req + 1, vec!["Old results".into()]);
    app.receive_fonts(req, vec!["Bespoke A".into(), "Bespoke B".into(), "Буквица".into(), "Font name ".repeat(20)]);
    for (role, query) in [(Select::Font, "Буквица"), (Select::CodeFont, "Bespoke B"), (Select::InterfaceFont, "Bespoke A")] {
        if role != Select::Font {
            if role == Select::InterfaceFont {
                app.category(Page::Appearance);
            }
            app.setting(Setting::Menu(role));
        }
        app.event(Event::Text(query.to_lowercase()), &mut cx);
        app.frame(&mut gfx, view);
        assert!(app.popup.as_ref().unwrap().entries.iter().any(|item| item.action == Action::Setting(Setting::Menu(role))));
        assert!(app.surface.tree.nodes.iter().any(|n| n.name == query && n.role == Role::MenuItem));
        key(&mut app, &mut cx, Key::Enter, Mods::NONE);
        app.frame(&mut gfx, view);
    }
    let stored: Settings = serde_json::from_slice(&serde_json::to_vec(&app.settings).unwrap()).unwrap();
    assert_eq!(stored.appearance.ui_family, "Bespoke A");
    assert_eq!(stored.appearance.code_family, "Bespoke B");
    assert_eq!(stored.appearance.reading_family, "Буквица");
    assert_eq!(stored.appearance.reading_font, 0);
    assert!(app.preferences.missing_fonts.iter().all(|v| *v));
    assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::ListFonts(_))));
    app.setting(Setting::Menu(Select::Font));
    app.setting(Setting::Pick(Select::Font, 0));
    assert_eq!(app.settings.appearance.reading_family, "");
    assert_eq!(app.settings.appearance.code_family, "Bespoke B");
    app.setting(Setting::Pick(Select::Font, 1));
    assert_eq!(app.settings.appearance.reading_family, "");
}

#[test]
fn font_dropdown_handles_no_matches_and_keeps_settings_query_and_keyboard_selection() {
    let mut app = scene(0);
    let mut cx = Window::default();
    app.show(Panel::Settings, Rect::default());
    app.category(Page::Chat);
    app.event(Event::Text("Reading font".into()), &mut cx);
    frame(&mut app, 546.);
    app.setting(Setting::Menu(Select::Font));
    let req = app.take_effects().into_iter().find_map(|e| if let Effect::ListFonts(id) = e { Some(id) } else { None }).unwrap();
    app.receive_fonts(req, (1..=500).map(|i| format!("Fixture {i:03}")).collect());
    app.event(Event::Text("absent".into()), &mut cx);
    frame(&mut app, 546.);
    assert!(app.surface.tree.nodes.iter().any(|n| n.name == "No matching fonts"));
    key(&mut app, &mut cx, Key::Enter, Mods::NONE);
    key(&mut app, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(app.popup.as_ref().unwrap().editor.draft.text, "Reading font");
    assert_eq!(app.settings.appearance.reading_family, "");
    app.setting(Setting::Menu(Select::Font));
    app.event(Event::Text("fixture 4".into()), &mut cx);
    key(&mut app, &mut cx, Key::PageDown, Mods::NONE);
    key(&mut app, &mut cx, Key::Down, Mods::NONE);
    key(&mut app, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(app.settings.appearance.reading_family, "Fixture 409");
    assert_eq!(app.popup.as_ref().unwrap().editor.draft.text, "Reading font");
}
