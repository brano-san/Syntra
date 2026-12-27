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
