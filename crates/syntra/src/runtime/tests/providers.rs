use super::*;

#[test]
fn setup_and_link_errors_never_show_launch_paths() {
    use syntra_host::proto::{HostError, HostErrorKind};
    for kind in [HostErrorKind::ForeignExecutable, HostErrorKind::NotFound, HostErrorKind::PermissionDenied] {
        let (mut e, log) = engine();
        e.settings.language = Language::Russian;
        open(&mut e, A, ProviderKind::Codex);
        e.reconnect(A);
        ready(&mut e);
        let connection = e.sessions[&A].connection().unwrap();
        let error = HostError { kind, message: "C:/Users/private/token/codex.exe".into() };
        e.host_event(HostEvent::SpawnFailed { connection, error });
        let Link::Lost { detail, .. } = &e.sessions[&A].state.status().link else { panic!() };
        assert!(!detail.contains("private") && !detail.contains('\u{1e}') && detail.contains('е'));
        let updates = log.ui.lock().unwrap();
        let reason = updates
            .iter()
            .find_map(|update| match update {
                Update::Setup { setup: ProviderSetup::Foreign { found }, .. } if kind == HostErrorKind::ForeignExecutable => Some(found),
                Update::Setup { setup: ProviderSetup::Missing { searched }, .. } if kind == HostErrorKind::NotFound => Some(searched),
                Update::Setup { setup: ProviderSetup::Failed { reason }, .. } if kind == HostErrorKind::PermissionDenied => Some(reason),
                _ => None,
            })
            .unwrap();
        assert_eq!(&e.local(reason), detail);
        assert!(!reason.contains("private"));
    }
}

#[test]
fn transcript_localizes_failed_turns_and_missing_rejection_details() {
    for language in [Language::Russian, Language::English] {
        let (mut e, log) = engine();
        e.settings.language = language;
        start(&mut e, &log, A, ProviderKind::Codex);
        event(&mut e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
        let message = syntra_core::phrase!("Connection timed out.", "Истекло время подключения.");
        event(&mut e, A, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Failed { message: message.into() } });
        event(&mut e, A, AgentEvent::CommandRejected { reason: RejectReason::StaleApproval, message: None, detail: None });
        let notices = e.sessions[&A]
            .state
            .transcript()
            .live()
            .filter_map(|block| match &block.body {
                Body::Notice { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(notices.contains(&e.local(message).as_str()));
        assert!(notices.iter().any(|text| text.contains(if language == Language::Russian { "Запрос разрешения" } else { "approval request" })));
        assert!(!notices.iter().any(|text| text.contains(['\u{1e}', '\u{1f}'])));
    }
}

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
