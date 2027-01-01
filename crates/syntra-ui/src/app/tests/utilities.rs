use super::*;

fn invoke(a: &mut App, command: &str) -> SessionId {
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Codex;
    c.editor.select_all();
    c.editor.insert(command, false);
    assert!(a.dispatch_slash(id, &mut Window::default()));
    id
}

fn only_the_copy_folder_is_looked_up(a: &mut App, command: &str) -> bool {
    let effects = a.take_effects();
    if command.starts_with("/worktree") {
        return matches!(effects.as_slice(), [Effect::ReadGit { query: syntra_core::git::GitQuery::Copies, .. }]);
    }
    effects.is_empty()
}

#[test]
fn daemon_start_and_restart_only_offer_terminal_commands() {
    for op in ["start", "restart"] {
        let mut app = scene(1);
        app.take_effects();
        invoke(&mut app, &format!("/daemon {op}"));
        let popup = app.popup.as_ref().unwrap();
        assert!(popup.entries.iter().any(|r| r.action == Action::CopyCommand(format!("codex app-server daemon {op}"))));
        assert!(!popup.entries.iter().any(|r| matches!(r.action, Action::RunUtility(_))));
        app.run_utility(popup.field);
        assert!(app.take_effects().is_empty());
    }
}

#[test]
fn confirmation_is_bound_to_the_source_and_draft() {
    for command in ["/logout", "/worktree test", "/cloud run test", "/feedback message", "/daemon stop"] {
        let mut a = scene(1);
        a.take_effects();
        let id = invoke(&mut a, command);
        let token = a.popup.as_ref().unwrap().field;
        assert!(only_the_copy_folder_is_looked_up(&mut a, command));
        a.chats.get_mut(&id).unwrap().editor.insert(" changed", false);
        a.run_utility(token);
        assert!(a.take_effects().is_empty());
        assert!(a.chats[&id].editor.draft.text.ends_with(" changed"));
    }
}

#[test]
fn prompt_does_not_send_or_replace_a_changed_draft() {
    for stale in [false, true] {
        let mut a = scene(1);
        a.take_effects();
        let id = invoke(&mut a, "/prompts:Check \"a b\" FILE=\"src/a b\"");
        let effects = a.take_effects();
        let [Effect::Utility { request, operation: Utility::Prompt(name), .. }] = effects.as_slice() else { panic!() };
        assert_eq!(name, "Check");
        if stale {
            a.chats.get_mut(&id).unwrap().editor.insert(" changed", false)
        }
        a.utility_result(*request, Ok("---\ndescription: Check\n---\n$1 ($FILE) $$".into()));
        let result = &a.chats[&id].editor.draft.text;
        if stale {
            assert!(result.ends_with(" changed"))
        } else {
            assert_eq!(result, "a b (src/a b) $")
        }
        assert!(a.take_effects().is_empty());
    }
}

#[test]
fn exit_closes_only_the_tab() {
    let mut a = scene(2);
    let id = invoke(&mut a, "/quit");
    assert_ne!(a.current(), Some(id));
    assert!(!a.closing);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Shutdown)));
}

#[test]
fn utility_errors_keep_the_draft_and_localize_the_current_request_only() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        a.take_effects();
        let command = "/cloud private-task";
        let id = invoke(&mut a, command);
        a.run_utility(a.popup.as_ref().unwrap().field);
        let effects = a.take_effects();
        let [Effect::Utility { request, .. }] = effects.as_slice() else { panic!() };
        a.notification_host.toast = None;
        let failure = || Err(syntra_core::phrase!("Connection closed.", "Подключение закрыто.").into());
        a.utility_result(*request + 1, failure());
        assert!(a.notification_host.toast.is_none());
        a.utility_result(*request, failure());
        let message = a.notification_host.toast.as_ref().unwrap().0.clone();
        assert!(message.starts_with(if a.lang().0 { "Подключение закрыто." } else { "Connection closed." }));
        assert!(message.contains("Codex Cloud"));
        assert!(!message.contains("private-task"));
        assert!(!message.contains(['\u{1e}', '\u{1f}']));
        assert_eq!(a.chats[&id].editor.draft.text, command);
        a.utility_result(*request, Ok("stale".into()));
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, message);
        assert!(a.take_effects().is_empty());
        for width in [420., 1280.] {
            frame(&mut a, width);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert && n.name == message && n.bounds.w <= width));
        }
    }
}

#[test]
fn utility_validation_explains_the_specific_argument_and_never_queues_it() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        a.take_effects();
        for (command, en, ru) in
            [("/daemon bogus", "/daemon stop", "/daemon stop"), ("/worktree .bad", "128 bytes", "128 байт"), ("/cloud-environment", "environment ID", "ID среды"), ("/feedback", "local report", "локального отчёта"), ("/logout", "queued messages", "очередь")]
        {
            a.popup = None;
            a.notification_host.toast = None;
            let id = invoke(&mut a, command);
            a.run_utility(a.popup.as_ref().unwrap().field);
            let message = &a.notification_host.toast.as_ref().unwrap().0;
            assert!(message.contains(if a.lang().0 { ru } else { en }), "{command}: {message}");
            assert!(only_the_copy_folder_is_looked_up(&mut a, command));
            assert_eq!(a.chats[&id].editor.draft.text, command);
        }
    }
}

#[test]
fn invalid_prompts_distinguish_syntax_missing_arguments_and_size_without_inserting() {
    let mut a = scene(1);
    a.take_effects();
    for (command, template, expected) in [
        ("/prompts:Check", "---\nname: Fixture\n".to_owned(), L::PromptHeader),
        ("/prompts:Check \"open", "text".to_owned(), L::PromptQuotes),
        ("/prompts:Check", "$NAME".to_owned(), L::PromptMissing),
        ("/prompts:Check one", "$2".to_owned(), L::PromptMissing),
        ("/prompts:Check", "x".repeat(65537), L::PromptLarge),
        ("/prompts:Check", " ".to_owned(), L::PromptEmpty),
    ] {
        let id = invoke(&mut a, command);
        let effects = a.take_effects();
        let [Effect::Utility { request, .. }] = effects.as_slice() else { panic!() };
        a.utility_result(*request, Ok(template.into()));
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(expected));
        assert_eq!(a.chats[&id].editor.draft.text, command);
        assert!(a.take_effects().is_empty());
    }
}

#[test]
fn moving_chat_does_not_authorize_worktree_in_another_project() {
    for project in [ProjectId(0), ProjectId(2)] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.chat_placed(syntra_core::records::ChatPlacement { session: id, project, anchor: None });
        a.take_effects();
        invoke(&mut a, "/worktree test");
        assert!(a.popup.is_none());
        assert!(a.notification_host.toast.is_some());
        assert!(a.take_effects().is_empty());
    }
}
