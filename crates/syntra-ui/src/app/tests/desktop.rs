use super::*;
use super::super::accounts::Edit;
use preferences::{Page, Select};

#[test]
fn background_preference_defaults_on_and_respects_the_saved_switch() {
    let mut a = scene(0);
    a.settings = serde_json::from_str("{}").unwrap();
    assert!(a.settings.continue_in_background);
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::ContinueInBackground);
    let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveSettings(saved) = e { Some(saved) } else { None }).unwrap();
    let loaded: Settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(!loaded.continue_in_background);
    a.setting(Setting::QuitAll);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::QuitAll);
    assert!(!a.closing);
}

#[test]
fn numbered_shortcuts_preserve_drafts_and_reveal_visual_positions_in_the_focused_pane() {
    let mut a = scene(0);
    let mut w = Window::default();
    a.settings.reduce_motion = true;
    let left = a.layout.focused();
    let left_tab = a.active();
    frame(&mut a, 1280.);
    key(&mut a, &mut w, Key::Char('d'), Mods::CTRL);
    let pane = a.layout.focused();
    assert_ne!(pane, left);
    let initial = a.active();
    let id = a.current().unwrap();
    a.event(Event::Text("draft".into()), &mut w);
    a.chats.get_mut(&id).unwrap().editor.select_all();
    key(&mut a, &mut w, Key::Char('9'), Mods::CTRL);
    assert_eq!(a.active(), initial);
    for _ in 1..11 {
        key(&mut a, &mut w, Key::Char('t'), Mods::CTRL);
    }
    let last = a.active();
    frame(&mut a, 1280.);
    a.event(Event::Preedit(Preedit { text: "かな".into(), cursor: None }), &mut w);
    key(&mut a, &mut w, Key::Char('1'), Mods::CTRL);
    assert_eq!(a.active(), last);
    a.event(Event::Preedit(Preedit::default()), &mut w);
    a.show(Panel::Settings, Rect::default());
    key(&mut a, &mut w, Key::Char('1'), Mods::CTRL);
    assert_eq!(a.active(), last);
    key(&mut a, &mut w, Key::Escape, Mods::NONE);
    a.focus = Region::Document;
    key(&mut a, &mut w, Key::Char('1'), Mods::CTRL);
    assert_eq!(a.field(), Some(Field::Composer(id)));
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
    assert_eq!(a.chats[&id].editor.selection(), 0..5);
    frame(&mut a, 1280.);
    assert_eq!(a.rails[&pane].scroll.offset(), 0.);
    let mut gfx = Gfx::new(TestText, 65536);
    a.frame(&mut gfx, FrameInfo { scale: 2., ..info(1480., 1080.) });
    assert_eq!(a.rails[&pane].scroll.offset(), 0.);
    frame(&mut a, 1280.);
    let first = initial.unwrap();
    a.layout.move_tab(first, Destination::Strip { pane, index: 9 }).unwrap();
    key(&mut a, &mut w, Key::Char('9'), Mods::CTRL);
    assert_eq!(a.active(), initial);
    frame(&mut a, 1280.);
    assert!(a.rails[&pane].scroll.offset() > 0.);
    assert!(button(&a, &Action::Tab(first)).w > 60.);
    a.settings.shortcuts.insert("tab_1".into(), "F4".into());
    key(&mut a, &mut w, Key::Char('1'), Mods::CTRL);
    assert_eq!(a.active(), initial);
    key(&mut a, &mut w, Key::F(4), Mods::NONE);
    assert_eq!(a.active(), Some(a.layout.pane(pane).unwrap().tabs[0].id));
    assert_eq!(a.layout.pane(left).unwrap().active, left_tab);
}

#[test]
fn settings_history_restores_search_and_selection_without_replaying_edits() {
    let alt = Mods { alt: true, ..Mods::NONE };
    for language in [Language::Russian, Language::English] {
        let mut a = scene(0);
        let mut w = Window::default();
        a.settings.language = language;
        let original = a.active();
        a.setting(Setting::Inspect(ProviderKind::Codex));
        frame(&mut a, 1280.);
        let back = button(&a, &Action::Setting(Setting::History(true)));
        assert_eq!((back.w, back.h), (28., 28.));
        let next = a.surface.tree.nodes.iter().find(|node| node.bounds.x == back.right() + 4. && node.bounds.y == back.y && node.role == Role::Button).unwrap();
        assert!(!next.enabled);
        assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::Return)));
        key(&mut a, &mut w, Key::Left, alt);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::Catalog)));
        assert!(!a.settings_history(true));
        key(&mut a, &mut w, Key::Right, alt);
        assert!(!a.settings_history(false));
        a.category(Page::Appearance);
        a.category(Page::Appearance);
        let before = a.settings.appearance.compact;
        a.setting(Setting::Compact);
        a.setting(Setting::Menu(Select::Theme));
        key(&mut a, &mut w, Key::Left, alt);
        key(&mut a, &mut w, Key::Escape, Mods::NONE);
        assert!(a.settings_history(true));
        assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::Compact)));
        assert_ne!(a.settings.appearance.compact, before);
        a.category(Page::Chat);
        assert!(!a.settings_history(false));
        a.event(Event::Text("Codex".into()), &mut w);
        frame(&mut a, 1280.);
        let p = a.popup.as_mut().unwrap();
        p.scroll.jump(28.);
        p.selected = p.entries.iter().rposition(|i| i.action != Action::Disabled).unwrap();
        let focused = p.entries[p.selected].action.clone();
        a.category(Page::Shortcuts);
        key(&mut a, &mut w, Key::Left, alt);
        let p = a.popup.as_ref().unwrap();
        assert_eq!(p.editor.draft.text, "Codex");
        assert_eq!(p.entries[p.selected].action, focused);
        assert_eq!(p.scroll.offset(), 28.);
        assert!(a.preferences.query);
        assert_eq!(a.active(), original);
        assert!(a.past.is_empty() && a.future.is_empty());
        a.show(Panel::Settings, Rect::default());
        assert!(!a.settings_history(true));
        assert!(!a.settings_history(false));
    }
}

#[test]
fn nested_settings_history_tracks_provider_environment_and_account_confirmations() {
    let mut a = scene(1);
    let mut w = Window::default();
    let id = a.current().unwrap();
    let scope = a.chats[&id].meta.quota_scope();
    let other = Target::wsl("guid", "Ubuntu", "test");
    a.targets = vec![Target::Local, other];
    a.manage_providers();
    a.setting(Setting::Catalog);
    a.setting(Setting::InspectHost(ProviderKind::Codex, 1));
    let wsl = |a: &App| a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::Menu(Select::Provider(preferences::FieldKind::Environment))) && i.value.as_ref().is_some_and(|s| s.contains("Ubuntu")));
    assert!(wsl(&a));
    assert!(a.settings_history(true));
    assert!(!wsl(&a));
    assert!(a.settings_history(false));
    assert!(wsl(&a));
    a.run(Action::Open(Panel::Accounts(Some(id))), Rect::default(), &mut w);
    a.run(Action::Open(Panel::Login(scope.clone())), Rect::default(), &mut w);
    a.run(Action::Account(Edit::Confirm(scope.clone())), Rect::default(), &mut w);
    assert!(a.removal_allowed(&scope));
    for _ in 0..3 {
        assert!(a.settings_history(true));
    }
    assert!(wsl(&a));
    for _ in 0..3 {
        assert!(a.settings_history(false));
    }
    assert!(a.removal_allowed(&scope));
    assert!(a.settings.hidden_logins.is_empty());
}

#[test]
fn font_popup_only_fades_the_list_and_owns_its_scrollbar() {
    let mut a = scene(0);
    let mut w = Window::default();
    let mut gfx = Gfx::new(TestText, 65536);
    let start = Instant::now();
    let draw = |a: &mut App, g: &mut Gfx<TestText>, ms| a.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Chat);
    draw(&mut a, &mut gfx, 0);
    draw(&mut a, &mut gfx, 400);
    let panel = a.popup.as_ref().unwrap().field;
    let background = gfx.dl.instances.iter().find(|i| i.rect[2] == 1160. && i.rect[3] == 668.).copied().unwrap();
    for (index, kind) in [Select::Font, Select::Line, Select::Font].into_iter().enumerate() {
        let base = 450 + index as u64 * 300;
        a.setting(Setting::Menu(kind));
        if index == 0 {
            let request = a.take_effects().into_iter().find_map(|effect| if let Effect::ListFonts(id) = effect { Some(id) } else { None }).unwrap();
            a.receive_fonts(request, (1..=4096).map(|i| format!("Fixture {i:04}")).collect());
        }
        for ms in [0, 16, 48, 96, 142] {
            draw(&mut a, &mut gfx, base + ms);
            assert_eq!(a.popup_animation_key(a.popup.as_ref().unwrap()), panel);
            assert!(gfx.dl.instances.contains(&background));
        }
        if index != 2 {
            key(&mut a, &mut w, Key::Escape, Mods::NONE);
            draw(&mut a, &mut gfx, base + 170);
            assert!(gfx.dl.instances.contains(&background));
        }
    }
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ListFonts(_))));
    let track = a.surface.tree.nodes.iter().find(|n| n.name == "Scroll list").unwrap().bounds;
    let first = button(&a, &Action::Setting(Setting::Pick(Select::Font, 0)));
    assert!(first.right() < track.x);
    let x = track.x + track.w * 0.5;
    let press = |y| Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE };
    a.event(press(track.y + 6.), &mut w);
    assert!(w.captured);
    a.event(Event::MouseMove { x: first.x, y: track.bottom() + 80., mods: Mods::NONE }, &mut w);
    draw(&mut a, &mut gfx, 1300);
    let last = button(&a, &Action::Setting(Setting::Pick(Select::Font, 4096)));
    a.event(Event::MouseUp { x: last.x + 8., y: last.y + 4., button: MouseButton::Left, mods: Mods::NONE }, &mut w);
    assert!(!w.captured);
    assert!(a.settings.appearance.reading_family.is_empty());
    a.event(press(track.y), &mut w);
    a.event(Event::MouseUp { x, y: track.y, button: MouseButton::Left, mods: Mods::NONE }, &mut w);
    draw(&mut a, &mut gfx, 1400);
    assert_eq!(button(&a, &Action::Setting(Setting::Pick(Select::Font, 0))), first);
    for _ in 0..4 {
        a.event(Event::Wheel { x, y: track.y, dx: 0., dy: -34. / 264., precise: true, mods: Mods::NONE }, &mut w);
    }
    draw(&mut a, &mut gfx, 1500);
    assert_eq!(button(&a, &Action::Setting(Setting::Pick(Select::Font, 1))), first);
    a.event(Event::Text("4096".into()), &mut w);
    key(&mut a, &mut w, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.appearance.reading_family, "Fixture 4096");
    a.setting(Setting::Menu(Select::Font));
    draw(&mut a, &mut gfx, 1600);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Fixture 4096" && n.selected == Some(true)));
}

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
    assert_eq!(all, ProviderKind::all_providers().collect());
    a.setting(Setting::Catalog);
    a.event(Event::Text("code".into()), &mut cx);
    frame(&mut a, 1280.);
    let agent = ProviderKind::Acp(AcpAgent::Mimo);
    let p = a.popup.as_mut().unwrap();
    let field = p.field;
    p.scroll.jump(14.);
    a.setting(Setting::Inspect(agent));
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Focus(true), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.kind, Panel::Settings);
    assert_eq!(p.field, field);
    assert_eq!(p.editor.draft.text, "code");
    assert_eq!(p.entries[p.selected].action, Action::Setting(Setting::Inspect(agent)));
    assert_eq!(p.scroll.offset(), 14.);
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
    assert!(p.scroll.offset() > 0.);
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
