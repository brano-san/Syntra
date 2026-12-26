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

#[test]
fn confirmation_is_bound_to_the_source_and_draft() {
    for command in ["/logout", "/worktree test", "/cloud run test", "/feedback message", "/daemon stop"] {
        let mut a = scene(1);
        a.take_effects();
        let id = invoke(&mut a, command);
        let token = a.popup.as_ref().unwrap().field;
        assert!(a.take_effects().is_empty());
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
        a.utility_result(*request, Some("---\ndescription: Check\n---\n$1 ($FILE) $$".into()));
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
