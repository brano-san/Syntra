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
            assert!(a.notification_host.toast.as_ref().is_some_and(|(message, _)| message.contains(if a.lang().0 { ru } else { en })));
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
        for custom in ["/review check the parser", "/review --commit main"] {
            invoke(&mut a, custom);
            assert!(duplicate(&a).is_none());
        }
        invoke(&mut a, "/review --base main");
        assert!(duplicate(&a).is_some());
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

fn review_scene() -> (App, SessionId) {
    let mut a = scene(1);
    a.settings.language = Language::English;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Codex;
    c.status.turn = None;
    c.status.approvals.clear();
    c.meta.external_id = c.status.ready.as_ref().map(|r| r.external_id.clone());
    c.status.ready.as_mut().unwrap().capabilities.separate_review = true;
    c.editor.select_all();
    c.editor.insert("", false);
    a.popup = None;
    a.focus_field(Field::Composer(id));
    a.take_effects();
    (a, id)
}

fn write(a: &mut App, text: &str) {
    for c in text.chars() {
        a.event(Event::Text(c.to_string()), &mut Window::default());
    }
}

fn targets_request(a: &mut App) -> u64 {
    let requests: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::ReadGit { request, query: syntra_core::git::GitQuery::ReviewTargets, .. } = e { Some(request) } else { None }).collect();
    assert_eq!(requests.len(), 1);
    requests[0]
}

fn listed(request: u64) -> Update {
    use syntra_core::git::{GitData, ReviewCommit, ReviewTargets};
    let targets = ReviewTargets { branches: vec!["work".into(), "password=work".into(), "main".into()], commits: vec![ReviewCommit { sha: "a".repeat(40), title: "Fix the parser".into() }], partial: false };
    Update::GitData { request, data: Ok(GitData::ReviewTargets(Box::new(targets))) }
}

#[test]
fn review_target_is_chosen_from_the_list_and_confirmed_separately() {
    let press = |a: &mut App, key| a.event(Event::Key { key, mods: Mods::NONE, pressed: true, repeat: false }, &mut Window::default());
    for (filter, steps, args) in [("", 2, "--base main"), ("parser", 1, &*format!("--commit {}", "a".repeat(40)))] {
        let (mut a, id) = review_scene();
        write(&mut a, "/review ");
        let request = targets_request(&mut a);
        a.update(listed(request));
        write(&mut a, filter);
        frame(&mut a, 1280.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::ListItem && n.name.contains("Fix the parser")));
        assert_eq!(a.surface.tree.nodes.iter().any(|n| n.role == Role::ListItem && n.name.contains("Branch · main")), filter.is_empty());
        for _ in 0..steps {
            press(&mut a, Key::Down);
        }
        press(&mut a, Key::Enter);
        assert_eq!(a.chats[&id].editor.draft.text, format!("/review {args}"));
        assert!(a.popup.as_ref().unwrap().confirmation());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::ReviewSession { .. })));
        let action = a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::RunSeparateReview(..))).unwrap().action.clone();
        a.run(action, Rect::default(), &mut Window::default());
        let effects = a.take_effects();
        assert!(effects.iter().any(|e| matches!(e, Effect::ReviewSession { parent, args: sent, .. } if *parent == id && sent == args)));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_))));
    }
}

#[test]
fn review_without_a_choice_keeps_the_typed_text() {
    let press = |a: &mut App, key| a.event(Event::Key { key, mods: Mods::NONE, pressed: true, repeat: false }, &mut Window::default());
    for (text, separate) in [("/review ", true), ("/review main loop only", false)] {
        for failed in [false, true] {
            let (mut a, id) = review_scene();
            write(&mut a, "/review ");
            let request = targets_request(&mut a);
            a.update(if failed { Update::GitData { request, data: Err("Git is missing".into()) } } else { listed(request) });
            write(&mut a, &text["/review ".len()..]);
            press(&mut a, Key::Enter);
            assert_eq!(a.chats[&id].editor.draft.text, text);
            let popup = a.popup.as_ref().unwrap();
            assert!(popup.confirmation());
            assert_eq!(popup.entries.iter().any(|r| matches!(r.action, Action::RunSeparateReview(..))), separate);
        }
    }
}
