use super::*;

#[test]
fn normal_codex_input_requests_a_transport_once_without_submitting() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Codex;
    let mut cx = Window::default();
    a.event(Event::Text("draft".into()), &mut cx);
    a.event(Event::Text(" text".into()), &mut cx);
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::PrepareCodex { target: Target::Local })).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::OpenSession { .. } | Effect::Reconnect { .. })));
    assert_eq!(a.chats[&id].editor.draft.text, "draft text");
}

#[test]
fn selecting_codex_and_returning_to_the_editor_prepare_before_paste() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    let effect = Effect::PrepareCodex { target: Target::Local };
    assert_eq!(a.take_effects(), std::slice::from_ref(&effect));
    assert!(a.chats[&id].editor.draft.text.is_empty());
    let mut cx = Window::default();
    a.event(Event::Focus(true), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert!(a.take_effects().is_empty());
    a.prepared_codex = None;
    a.event(Event::Focus(true), &mut cx);
    assert_eq!(a.take_effects(), std::slice::from_ref(&effect));
    a.event(Event::Visible(false), &mut cx);
    assert_eq!(a.take_effects(), [Effect::ReleasePreparedCodex { target: Target::Local }]);
    a.event(Event::Visible(true), &mut cx);
    assert_eq!(a.take_effects(), [effect]);
    a.choose(id, Choice::Model(ProviderKind::Claude, None));
    assert_eq!(a.take_effects(), [Effect::ReleasePreparedCodex { target: Target::Local }]);
}

#[test]
fn new_codex_tab_prepares_the_selected_target_without_opening_a_session() {
    let mut a = scene(0);
    a.settings.preferred = ProviderKind::Codex;
    a.run(Action::New(a.layout.focused()), Rect::default(), &mut Window::default());
    let id = a.current().unwrap();
    let effects = a.take_effects();
    assert!(effects.contains(&Effect::PrepareCodex { target: Target::Local }));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::OpenSession { .. } | Effect::Reconnect { .. })));
    assert!(!a.chats[&id].opened);
    assert!(!a.chats[&id].persisted);
}

#[test]
fn skips_commands_inactive_providers_and_unassigned_chats() {
    for case in 0..6 {
        let mut a = scene(0);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Codex;
        let mut input = "hello";
        match case {
            0 => c.meta.provider = ProviderKind::Claude,
            1 => c.meta.root.path = "".into(),
            2 => a.settings.codex = false,
            3 => input = "/help",
            4 => c.status.connection = Some(ConnectionId::fresh()),
            _ => c.meta.root.target = Target::wsl("guid", "Ubuntu", "dev"),
        }
        a.event(Event::Text(input.into()), &mut Window::default());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::PrepareCodex { .. })));
    }
}
