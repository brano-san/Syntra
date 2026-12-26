use super::*;

fn invoke(a: &mut App, command: &str) -> SessionId {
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
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.contains(a.lang().t(L::SlashTokens))));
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
    a.setup.insert((ProviderKind::Codex, Target::Local), setup);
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
fn dot_reuses_a_local_codex_conversation_and_ide_uses_the_file_picker() {
    let mut a = scene(1);
    let original = invoke(&mut a, "/dot");
    let id = a.current().unwrap();
    assert_ne!(id, original);
    assert_eq!(a.chats[&id].meta.root, a.chats[&original].meta.root);
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Codex);
    assert_eq!(a.chats[&id].meta.title, "Dot");
    a.focus_field(Field::Composer(original));
    invoke(&mut a, "/dot");
    assert_eq!(a.current(), Some(id));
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
