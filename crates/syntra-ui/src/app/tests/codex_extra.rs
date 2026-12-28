use super::*;

pub(super) fn invoke(a: &mut App, command: &str) -> SessionId {
    let id = a.current().unwrap();
    a.popup = None;
    a.focus_field(Field::Composer(id));
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    chat.editor.select_all();
    chat.editor.insert(command, false);
    assert!(a.dispatch_slash(id, &mut Window::default()));
    id
}

#[test]
fn unavailable_sandbox_and_compaction_explain_the_limit_without_dispatching() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.root.target = Target::wsl("registration", "Ubuntu", "user");
        c.status.turn = None;
        c.outbox.state.busy = true;
        a.take_effects();
        for (command, en, ru) in [("/setup-default-sandbox", "local Codex on Windows", "локального Codex в Windows"), ("/compact", "idle chat", "свободный чат")] {
            invoke(&mut a, command);
            assert!(a.toast.as_ref().is_some_and(|(message, _)| message.contains(if a.lang().0 { ru } else { en })));
            assert_eq!(a.chats[&id].editor.draft.text, command);
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. })));
        }
    }
}

#[test]
fn rpc_refusal_keeps_the_exact_draft_and_never_resubmits_it() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    let command = "/daybreak on";
    invoke(&mut a, command);
    let confirm = a.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
    let Action::RunCodex(_, request) = confirm else { panic!() };
    a.run(confirm.clone(), Rect::default(), &mut Window::default());
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Agent(_))).count(), 1);
    let connection = a.chats[&id].status.connection.unwrap();
    a.codex_result(id, connection, request, None);
    a.run(confirm, Rect::default(), &mut Window::default());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|e| e.name.contains("недоступна")));
    assert_eq!(a.chats[&id].editor.draft.text, command);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. })));
}

#[test]
fn display_commands_persist_and_render_in_both_languages() {
    for index in [0, 1] {
        let mut a = scene(index);
        let id = invoke(&mut a, "/pet");
        assert_eq!(a.popup.as_ref().unwrap().kind, Panel::CodexExtra(id, L::CodexPet));
        a.run(Action::CodexExtra(id, "pet", "cat".into()), Rect::default(), &mut Window::default());
        assert_eq!(a.settings.codex_ui.pet, "cat");
        invoke(&mut a, "/statusline all");
        invoke(&mut a, "/title target");
        invoke(&mut a, "/tui compact");
        assert!(a.settings.appearance.compact);
        let title = a.codex_tab_title(&a.chats[&id], a.lang()).into_owned();
        assert_ne!(title, a.chats[&id].title(a.lang()));
        for width in [340., 1400.] {
            frame(&mut a, width);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name.contains(a.lang().t(L::SlashTokens))));
            assert!(!a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.contains(a.lang().t(L::SlashTokens))));
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Tab && n.name.starts_with(&title)));
        }
        let previous = a.settings.clone();
        invoke(&mut a, "/pets bogus");
        assert_eq!(a.chats[&id].editor.draft.text, "/pets bogus");
        assert_eq!(previous, a.settings);
        invoke(&mut a, "/pets off");
        invoke(&mut a, "/title off");
        invoke(&mut a, "/statusline off");
        assert!(a.codex_status(&a.chats[&id], a.lang()).is_empty());
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SaveSettings(_))));
    }
}

#[test]
fn vim_edits_unicode_input_without_submitting() {
    let mut a = scene(1);
    let id = invoke(&mut a, "/vim on");
    let mut cx = Window::default();
    a.event(Event::Text("абв".into()), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.chats[&id].vim_normal);
    for s in ["h", "x", "i", "г"] {
        a.event(Event::Text(s.into()), &mut cx);
    }
    assert_eq!(a.chats[&id].editor.draft.text, "абг");
    assert!(!a.chats[&id].vim_normal);
    invoke(&mut a, "/vim");
    assert!(!a.settings.codex_ui.vim);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_))));
}

#[test]
fn presets_and_init_only_prepare_drafts() {
    let mut a = scene(1);
    let id = invoke(&mut a, "/presets save check /review --base main");
    invoke(&mut a, "/presets save private Bearer refused");
    assert!(!a.settings.codex_ui.presets.contains_key("private"));
    invoke(&mut a, "/presets save check replace");
    assert_eq!(a.chats[&id].editor.draft.text, "/presets save check replace");
    invoke(&mut a, "/presets check");
    assert_eq!(a.chats[&id].editor.draft.text, "/review --base main");
    invoke(&mut a, "/presets delete check");
    assert!(a.settings.codex_ui.presets.is_empty());
    invoke(&mut a, "/init notes");
    assert!(a.chats[&id].editor.draft.text.contains("AGENTS.md"));
    assert!(a.chats[&id].editor.draft.text.ends_with("notes"));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::Enqueue { .. })));
}

#[test]
fn dictation_requires_confirmation_and_discards_late_results() {
    let mut a = scene(0);
    let id = invoke(&mut a, "/voice");
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::CodexExtra(id, L::CodexVoice));
    assert!(a.dictation.is_none());
    a.popup = None;
    if !cfg!(windows) {
        assert_eq!(a.chats[&id].editor.draft.text, "/voice");
        let editor = &mut a.chats.get_mut(&id).unwrap().editor;
        editor.select_all();
        editor.insert("", false);
    }
    let revision = a.chats[&id].editor.draft.revision;
    a.dictation = Some((101, id, revision));
    a.dictated(99, Some("stale".into()));
    assert!(a.chats[&id].editor.draft.text.is_empty());
    a.dictated(101, Some("hello".into()));
    assert_eq!(a.chats[&id].editor.draft.text, "hello");
    a.dictation = Some((102, id, revision));
    a.dictated(102, Some("overwrite".into()));
    assert_eq!(a.chats[&id].editor.draft.text, "hello");
    a.dictation = Some((103, id, revision));
    a.event(Event::Focus(false), &mut Window::default());
    assert!(a.dictation.is_none());
}

#[test]
fn persistent_requires_supported_model_and_preserves_permissions() {
    let mut a = scene(1);
    let id = invoke(&mut a, "/persistent");
    assert_eq!(a.chats[&id].editor.draft.text, "/persistent");
    let permissions = a.chats[&id].meta.settings.permissions;
    let mut setup = model_setup("Codex");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].id = a.chats[&id].meta.settings.model.clone().unwrap();
        models[0].default_effort = Some("low".into());
        models[0].efforts.push("persistent".into());
    }
    a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
    invoke(&mut a, "/persistent");
    assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("persistent"));
    invoke(&mut a, "/persistent");
    assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("high"));
    assert_eq!(a.chats[&id].meta.settings.permissions, permissions);
}

#[test]
fn approve_only_opens_the_pending_request() {
    let mut a = scene(3);
    let (&id, chat) = a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap();
    let approval = chat.status.approvals[0].request.id;
    a.focus_field(Field::Composer(id));
    invoke(&mut a, "/approve");
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Approval(id, approval));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
}

#[test]
fn dot_button_follows_new_chat_and_codex_availability_even_in_claude() {
    let mut cx = Window::default();
    for (sidebar, width) in [(true, 1280.), (false, 1280.), (true, 480.)] {
        let mut a = scene(0);
        a.settings.sidebar_open = sidebar;
        a.settings.reduce_motion = true;
        let id = a.current().unwrap();
        let workspace = a.projects[0].workspaces[1].clone();
        let chat = a.chats.get_mut(&id).unwrap();
        chat.meta.provider = ProviderKind::Claude;
        chat.meta.workspace = workspace.id;
        chat.meta.root = workspace.root.clone();
        chat.editor.insert("keep this", false);
        frame(&mut a, width);
        let dot = button(&a, &Action::ConnectDot);
        assert!(dot.w > 0. && dot.right() <= width);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name == a.lang().t(L::New) && n.bounds.right() <= dot.x && (n.bounds.y - dot.y).abs() <= 1.));
        a.setting(Setting::Provider(ProviderKind::Codex));
        frame(&mut a, width);
        assert!(!a.surface.tree.nodes.iter().any(|n| n.name == "Codex Dot"));
        a.run(Action::ConnectDot, dot, &mut cx);
        assert!(a.dot.is_none());
        a.setting(Setting::Provider(ProviderKind::Codex));
        frame(&mut a, width);
        let dot = button(&a, &Action::ConnectDot);
        a.event(Event::MouseDown { x: dot.x + 3., y: dot.y + 3., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
        frame(&mut a, width);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::OpenDot { root, .. } if *root == workspace.root)));
        assert_eq!(a.current(), Some(id));
        assert_eq!(a.chats[&id].editor.draft.text, "keep this");
        assert_eq!(a.chats[&id].meta.provider, ProviderKind::Claude);
    }
}

#[test]
fn dot_only_confirms_the_builtin_command_once_and_yields_to_user_input() {
    for cancel in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        a.run(Action::ConnectDot, Rect::default(), &mut cx);
        let connection = a.dot.as_ref().unwrap().connection;
        let mut term = crate::dot::Terminal::new(12, 72);
        term.process("\x1b[2;1H  >_ OpenAI Codex (v0.177.4)\x1b[9;1H› Ask Codex to do anything\x1b[12;1H  ← for agents · ? for shortcuts\x1b[9;3H".as_bytes());
        let update = |a: &mut App, term: &crate::dot::Terminal| {
            a.update(Update::Dot { connection, state: term.snapshot() });
            a.drain();
        };
        update(&mut a, &term);
        update(&mut a, &term);
        let inputs = |a: &mut App| a.take_effects().into_iter().filter_map(|e| if let Effect::DotInput { input, .. } = e { Some(input.into_bytes()) } else { None }).collect::<Vec<_>>();
        assert_eq!(inputs(&mut a), [b"/dot"]);
        term.process("\x1b[9;1H› /dot\x1b[K".as_bytes());
        update(&mut a, &term);
        assert!(inputs(&mut a).is_empty());
        if cancel {
            a.event(Event::Text("x".into()), &mut cx);
            assert_eq!(inputs(&mut a), [b"x"]);
        }
        term.process("\x1b[7;1H› /dot  open your Dot conversation\x1b[9;7H".as_bytes());
        update(&mut a, &term);
        update(&mut a, &term);
        if cancel {
            assert!(inputs(&mut a).is_empty());
        } else {
            assert_eq!(inputs(&mut a), [b"\r"]);
            term.process("\x1b[7;1HCould not open your Dot: The room belongs to another viewer\x1b[9;1H› Ask Codex to do anything\x1b[9;3H".as_bytes());
            update(&mut a, &term);
            assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::CloseDot { connection: id } if *id == connection)).count(), 1);
            a.update(Update::Dot { connection, state: crate::dot::State::Closed });
            update(&mut a, &term);
            for language in [Language::Russian, Language::English] {
                a.settings.language = language;
                frame(&mut a, 540.);
                assert!(a.surface.tree.nodes.iter().any(|node| node.role == Role::Alert && node.name == a.lang().t(L::DotWrongOwner)));
                assert!(!a.surface.tree.nodes.iter().any(|node| node.role == Role::Dialog && node.name == "Codex Dot"));
            }
            a.event(Event::Text("do not send".into()), &mut cx);
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            assert!(inputs(&mut a).is_empty());
        }
    }
}

#[test]
fn dot_opens_the_terminal_for_the_current_project_without_creating_a_chat() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let count = a.chats.len();
    let id = invoke(&mut a, "/dot");
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.chats.len(), count);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    frame(&mut a, 1080.);
    let connection = a.dot.as_ref().unwrap().connection;
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::OpenDot { connection: c, root, .. } if *c == connection && *root == a.chats[&id].meta.root)).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::OpenSession { .. })));
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Dialog && n.name == "Codex Dot"));
    let mut term = crate::dot::Terminal::new(22, 72);
    term.process(b"Choose Dot");
    a.update(Update::Dot { connection, state: term.snapshot() });
    frame(&mut a, 1080.);
    let bounds = a.surface.tree.nodes.iter().find(|n| n.value.as_deref() == Some("Choose Dot")).unwrap().bounds;
    let hint = a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(L::DotHint)).unwrap();
    assert!(bounds.x > 0. && bounds.x == hint.bounds.x && bounds.x == 1080. - bounds.right() && bounds.y > hint.bounds.bottom());
    assert!(a.surface.tree.nodes.iter().all(|n| n.role != Role::Edit));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.event(Event::Text("Привет".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some(" paste".into()), ..Default::default() } }, &mut cx);
    frame(&mut a, 340.);
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::ResizeDot { connection: c, .. } if *c == connection)).count(), 1);
    let bytes = effects
        .into_iter()
        .filter_map(|e| match e {
            Effect::DotInput { connection: c, input } if c == connection => Some(input.into_bytes()),
            _ => None,
        })
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(bytes, "\u{1b}[B\r\u{1b}Привет paste".as_bytes());
    assert!(a.chats[&id].editor.draft.text.is_empty());
    key(&mut a, &mut cx, Key::Char('W'), Mods::CTRL_SHIFT);
    assert!(a.dot.is_none());
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::CloseDot { connection: c } if *c == connection)));
    assert_eq!(a.field(), Some(Field::Composer(id)));
}

#[test]
fn dot_toolbar_inserts_only_on_demand_never_confirms_and_stays_inside_the_window() {
    let mut a = scene(1);
    let mut cx = Window::default();
    invoke(&mut a, "/dot");
    frame(&mut a, 1080.);
    let connection = a.dot.as_ref().unwrap().connection;
    for label in [L::DotInsert, L::DotAgents] {
        let button = a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(label)).unwrap();
        assert!(!button.enabled);
        a.event(Event::A11yInvoke(button.id), &mut cx);
    }
    let mut term = crate::dot::Terminal::new(22, 72);
    term.process(b"Codex");
    a.update(Update::Dot { connection, state: term.snapshot() });
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        for scale in [1., 1.5] {
            a.settings.text_scale = scale;
            for width in [260., 340., 900., 1440.] {
                frame(&mut a, width);
                let buttons = [L::DotInsert, L::DotAgents, L::DotClose].map(|label| a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(label)).unwrap());
                let hint = a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(L::DotHint)).unwrap();
                let body = a.surface.tree.nodes.iter().find(|n| n.value.as_deref() == Some("Codex")).unwrap();
                assert!(buttons.iter().all(|n| n.enabled && n.bounds.x >= 0. && n.bounds.right() <= width && n.bounds.bottom() < body.bounds.y));
                assert!(buttons.windows(2).all(|pair| pair[0].bounds.right() < pair[1].bounds.x));
                assert!(hint.bounds.bottom() <= buttons[0].bounds.y || hint.bounds.right() <= buttons[0].bounds.x);
            }
        }
    }
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DotInput { .. })));
    let dot = button(&a, &Action::InsertDot(connection, "/dot"));
    a.event(Event::MouseDown { x: dot.x + 2., y: dot.y + 2., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    let agents = a.surface.tree.nodes.iter().find(|n| n.name == "Insert /agents").unwrap().id;
    a.event(Event::A11yInvoke(agents), &mut cx);
    let effects = a.take_effects();
    let [Effect::DotInput { input: dot, .. }, Effect::DotInput { input: agents, .. }] = effects.as_slice() else { panic!() };
    assert_eq!(dot.clone().into_bytes(), b"/dot");
    assert_eq!(agents.clone().into_bytes(), b"/agents");
    a.event(Event::CloseRequested, &mut cx);
    assert!(a.dot.is_none());
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::CloseDot { connection: c } if *c == connection)));
}

#[test]
fn dot_menu_preserves_drafts_binds_the_target_and_ignores_stale_frames() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let workspace = a.projects[0].workspaces[1].clone();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    chat.meta.workspace = workspace.id;
    chat.meta.root = workspace.root.clone();
    chat.editor.insert("keep this", false);
    let mut previous = ConnectionId::fresh();
    for kind in [Panel::Palette, Panel::Chat(id)] {
        a.show(kind, Rect::default());
        let action = a.popup.as_ref().unwrap().entries.iter().find(|row| row.name == "Codex Dot").unwrap().action.clone();
        a.run(action, Rect::default(), &mut cx);
        frame(&mut a, 940.);
        let connection = a.dot.as_ref().unwrap().connection;
        assert_ne!(connection, previous);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::OpenDot { connection: c, root, .. } if *c == connection && *root == workspace.root)));
        a.update(Update::Dot { connection: previous, state: crate::dot::State::Closed });
        a.update(Update::Dot { connection, state: crate::dot::State::Unavailable });
        frame(&mut a, 940.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == a.lang().t(L::DotUnavailable)));
        let close = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Close Dot").unwrap().id;
        a.event(Event::A11yInvoke(close), &mut cx);
        assert!(a.dot.is_none());
        assert_eq!(a.chats[&id].editor.draft.text, "keep this");
        previous = connection;
    }
    a.settings.codex = false;
    assert!(a.dot_item(id).is_none());
}

#[test]
fn ide_uses_the_file_picker() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    invoke(&mut a, "/ide-context");
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Attach(id)));
    invoke(&mut a, "/ide src");
    assert_eq!(a.chats[&id].editor.draft.text, "@src");
    assert!(a.suggestions.is_some());
    invoke(&mut a, "/chat release");
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "release");
    invoke(&mut a, "/app");
    assert_eq!(a.field(), Some(Field::Composer(id)));
}

#[test]
fn daybreak_preferences_are_confirmed_once_on_the_same_connection() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.status.turn = None;
    invoke(&mut a, "/daybreak invalid");
    assert!(a.popup.is_none());
    assert_eq!(a.chats[&id].editor.draft.text, "/daybreak invalid");
    invoke(&mut a, "/daybreak on");
    let confirm = a.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
    assert!(matches!(confirm, Action::RunCodex(..)));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId::fresh());
    a.run(confirm, Rect::default(), &mut Window::default());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    invoke(&mut a, "/daybreak off");
    let confirm = a.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
    a.run(confirm.clone(), Rect::default(), &mut Window::default());
    a.run(confirm, Rect::default(), &mut Window::default());
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e,Effect::Agent(CommandEnvelope{command:AgentCommand::Codex{op:CodexOperation::Daybreak,args,..},..}) if args=="off")).count(), 1);
}

#[test]
fn codex_context_respects_saved_off_and_never_duplicates_the_status_line() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Codex;
    c.status.context = Some(ContextUsage { used_tokens: 2, window_tokens: Some(10) });
    let count = |a: &App| a.surface.tree.nodes.iter().filter(|n| matches!(n.role, Role::Button | Role::Status) && n.name.starts_with(a.lang().t(L::SlashTokens))).count();
    a.settings.codex_ui = serde_json::from_str(r#"{"statusline":""}"#).unwrap();
    frame(&mut a, 1280.);
    assert_eq!(count(&a), 0);
    for (mode, expected) in [("auto", 1), ("off", 0), ("model", 0), ("context", 1), ("all", 1)] {
        invoke(&mut a, &format!("/statusline {mode}"));
        frame(&mut a, 1280.);
        assert_eq!(count(&a), expected, "{mode}");
        assert!(!a.codex_status(&a.chats[&id], a.lang()).contains(a.lang().t(L::SlashTokens)));
    }
}

#[test]
fn separate_review_requires_the_current_protocol_connection_and_unchanged_draft() {
    for russian in [true, false] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.settings.language = if russian { Language::Russian } else { Language::English };
        let c = a.chats.get_mut(&id).unwrap();
        c.status.turn = None;
        c.status.approvals.clear();
        c.meta.external_id = c.status.ready.as_ref().map(|r| r.external_id.clone());
        let duplicate = |a: &App| a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::RunSeparateReview(..))).map(|r| r.action.clone());
        invoke(&mut a, "/review");
        let p = a.popup.as_ref().unwrap();
        assert!(p.confirmation());
        assert!(duplicate(&a).is_none());
        assert!(p.entries.iter().any(|r| r.name.contains(if russian { "только в этом чате" } else { "Only available in this chat" })));
        a.chats.get_mut(&id).unwrap().status.ready.as_mut().unwrap().capabilities.separate_review = true;
        invoke(&mut a, "/review --base main");
        assert!(duplicate(&a).is_none());
        invoke(&mut a, "/review");
        let action = duplicate(&a).unwrap();
        assert!(a.popup.as_ref().unwrap().confirmation());
        assert_eq!(a.popup.as_ref().unwrap().entries[a.popup.as_ref().unwrap().selected].action, Action::Dismiss);
        let mut cx = Window::default();
        for width in [340., 1280.] {
            frame(&mut a, width);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name.contains(if russian { "Проверить отдельно" } else { "Review separately" })));
        }
        a.chats.get_mut(&id).unwrap().editor.insert(" other", false);
        a.run(action, Rect::default(), &mut cx);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ReviewSession { .. })));
        invoke(&mut a, "/review");
        let action = duplicate(&a).unwrap();
        a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId::fresh());
        a.run(action, Rect::default(), &mut cx);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ReviewSession { .. })));
        invoke(&mut a, "/review");
        let action = duplicate(&a).unwrap();
        a.run(action.clone(), Rect::default(), &mut cx);
        a.run(action, Rect::default(), &mut cx);
        assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::ReviewSession { parent, .. } if *parent == id)).count(), 1);
    }
}
