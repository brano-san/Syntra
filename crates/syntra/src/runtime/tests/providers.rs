use super::*;

#[test]
fn disabling_blocks_new_work_and_preserves_live_interrupts() {
    for provider in ProviderKind::ALL {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, provider);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "active".into(), origin: TurnOrigin::Unknown });
        open(&mut e, B, provider);
        let mut settings = e.settings.clone();
        settings.toggle_provider(provider);
        e.effect(Effect::SaveSettings(settings.clone()));
        e.effect(Effect::Reconnect { session: B });
        e.effect(Effect::Submit(submit(B)));
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Compact }));
        assert!(e.sessions[&B].connection().is_none());
        assert_eq!(e.sessions[&A].connection(), Some(connection));
        assert!(log.commands.lock().unwrap().is_empty());
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "active".into() } }));
        assert_eq!(log.lines(), vec![(connection, b"stop".to_vec())]);
        settings.toggle_provider(provider);
        e.effect(Effect::SaveSettings(settings));
        assert!(e.sessions[&B].connection().is_none());
        e.effect(Effect::Reconnect { session: B });
        assert!(e.sessions[&B].connection().is_some());
    }
}

#[test]
fn disabling_while_submit_is_being_persisted_never_replays_it() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    e.effect(Effect::Submit(submit(A)));
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    let mut settings = e.settings.clone();
    settings.codex = false;
    e.effect(Effect::SaveSettings(settings.clone()));
    settings.codex = true;
    e.effect(Effect::SaveSettings(settings));
    ack(&mut e, ticket);
    assert!(log.lines().is_empty());
    assert_eq!(sent(&e, A), Delivery::Rejected);
}

#[test]
fn pending_default_never_opens_a_provider() {
    let (mut e, log) = engine();
    let mut meta = meta(A, ProviderKind::Claude);
    meta.settings = e.settings.for_new_chat(meta.provider, &[]);
    e.effect(Effect::OpenSession { meta, open: Open::New { wanted: "wanted".into() } });
    e.effect(Effect::Submit(submit(A)));
    e.effect(Effect::Reconnect { session: A });
    assert!(log.host.lock().unwrap().is_empty());
    assert!(e.sessions[&A].connection().is_none());
}
