use super::*;

#[test]
fn ollama_host_timeout_clears_the_pending_operation_without_retrying() {
    use syntra_core::event::AcpAgent;
    use syntra_core::opencode::{Failure, Task};
    let (mut e, log) = engine();
    e.settings.acp.insert(AcpAgent::OpenCode);
    e.connect(Target::Local);
    ready(&mut e);
    e.effect(Effect::LocalModels { target: Target::Local, request: 91, task: Task::Load("timeout:latest".into(), None), port: 0 });
    let done = e.pool.results.recv_timeout(Duration::from_secs(3)).unwrap();
    e.completed(done);
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::LocalModels { request: 91, result: Err(Failure::Unknown) })).count(), 1);
    assert!(!e.updating(ProviderKind::Acp(AcpAgent::OpenCode), &Target::Local));
}

#[test]
fn followup_check_button_refreshes_path_for_new_and_live_providers_without_retargeting_chats() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    e.effect(Effect::RefreshSetup { target: Target::Local });
    let commands = log.host.lock().unwrap();
    assert!(commands.iter().any(|cmd| matches!(cmd, HostCommand::Spawn { provider: ProviderKind::Codex, refresh_path: false, .. })));
    assert!(commands.iter().any(|cmd| matches!(cmd, HostCommand::Spawn { provider: ProviderKind::Claude, refresh_path: true, .. })));
    assert!(commands.iter().any(|cmd| matches!(cmd, HostCommand::RefreshPath { generation, .. } if *generation == e.hosts[&Target::Local].generation)));
    assert_eq!(commands.iter().filter(|cmd| matches!(cmd, HostCommand::Spawn { provider: ProviderKind::Codex, .. })).count(), 1);
    assert_eq!(e.sessions[&A].connection(), Some(connection));
}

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
                Update::Setup { login: None, setup: ProviderSetup::Foreign { found, .. }, .. } if kind == HostErrorKind::ForeignExecutable => Some(found),
                Update::Setup { login: None, setup: ProviderSetup::Missing { searched, .. }, .. } if kind == HostErrorKind::NotFound => Some(searched),
                Update::Setup { login: None, setup: ProviderSetup::Failed { reason }, .. } if kind == HostErrorKind::PermissionDenied => Some(reason),
                _ => None,
            })
            .unwrap();
        assert_eq!(&e.local(reason), detail);
        assert!(!reason.contains("private"));
    }
}

#[test]
fn desktop_without_cli_and_incompatible_candidates_never_become_ready() {
    use syntra_host::proto::{HostError, HostErrorKind};
    for (kind, message) in [(HostErrorKind::NotFound, "claude desktop only"), (HostErrorKind::Unsupported, "incompatible provider executable")] {
        let (mut e, log) = engine();
        e.setup(Target::Local);
        ready(&mut e);
        let connection = *e.processes.iter().find(|(_, p)| p.scope.provider == ProviderKind::Claude).unwrap().0;
        e.host_event(HostEvent::SpawnFailed { connection, error: HostError { kind, message: message.into() } });
        let updates = log.ui.lock().unwrap();
        let status = updates.iter().rev().find_map(|u| match u {
            Update::Setup { provider: ProviderKind::Claude, setup, .. } => Some(setup),
            _ => None,
        });
        if kind == HostErrorKind::NotFound {
            assert!(matches!(status, Some(ProviderSetup::Desktop { reason }) if reason.contains("Claude Code CLI") && reason.contains("stream-json")));
        } else {
            assert!(matches!(status, Some(ProviderSetup::Incompatible { reason }) if reason.contains("PATH")));
        }
        drop(updates);
        e.setup(Target::Local);
        assert!(e.processes.iter().any(|(id, p)| *id != connection && p.scope.provider == ProviderKind::Claude));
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
        e.effect(Effect::SaveSettings(Box::new(settings.clone())));
        e.effect(Effect::Reconnect { session: B });
        e.effect(Effect::Submit(submit(B)));
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Compact }));
        assert!(e.sessions[&B].connection().is_none());
        assert_eq!(e.sessions[&A].connection(), Some(connection));
        assert!(log.commands.lock().unwrap().is_empty());
        e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "active".into() } }));
        assert_eq!(log.lines(), vec![(connection, b"stop".to_vec())]);
        settings.toggle_provider(provider);
        e.effect(Effect::SaveSettings(Box::new(settings)));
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
    e.effect(Effect::SaveSettings(Box::new(settings.clone())));
    settings.codex = true;
    e.effect(Effect::SaveSettings(Box::new(settings)));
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

fn install_provider(provider: ProviderKind, request: u64) -> Effect {
    use syntra_core::maintenance::{Method, Ticket};
    let ticket = Ticket { executable: "fixture".into(), provider, installed: "1.0.0".into(), latest: "1.1.0".into(), method: Method::Npm, channel: "latest".into() };
    Effect::Maintain { request, target: Target::Local, provider, install: Some(syntra_core::maintenance::Operation::Update(Box::new(ticket))) }
}

#[test]
fn sleep_inhibition_tracks_all_active_turns_and_stops_on_error_or_shutdown() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    start(&mut e, &log, B, ProviderKind::Codex);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "a".into(), origin: TurnOrigin::Unknown });
    assert!(!e.keep_awake());
    e.effect(Effect::SaveSettings(Box::new(Settings { keep_awake: true, ..e.settings.clone() })));
    assert!(e.keep_awake());
    event(&mut e, B, AgentEvent::TurnStarted { turn: "b".into(), origin: TurnOrigin::Unknown });
    event(&mut e, A, AgentEvent::TurnEnded { turn: "a".into(), outcome: TurnOutcome::Completed });
    assert!(e.keep_awake());
    event(&mut e, B, AgentEvent::TurnEnded { turn: "b".into(), outcome: TurnOutcome::Failed { message: "failed".into() } });
    assert!(!e.keep_awake());
    event(&mut e, A, AgentEvent::TurnStarted { turn: "c".into(), origin: TurnOrigin::Unknown });
    assert!(e.keep_awake());
    e.shutdown();
    assert!(!e.keep_awake());
}

#[test]
fn shared_installation_cannot_be_updated_while_in_use_and_does_not_interrupt_work() {
    use syntra_ui::effect::MaintenanceFailure;
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, provider);
        e.processes.get_mut(&connection).unwrap().scope.login = Some(77);
        e.effect(install_provider(provider, 41));
        event(&mut e, A, AgentEvent::TurnStarted { turn: "active".into(), origin: TurnOrigin::Unknown });
        e.effect(install_provider(provider, 42));
        assert_eq!(e.sessions[&A].connection(), Some(connection));
        assert!(e.sessions[&A].state.status().turn.is_some());
        assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Maintenance { result: Err(MaintenanceFailure::InUse), .. })).count(), 2);
        assert!(log.host.lock().unwrap().iter().all(|cmd| !matches!(cmd, HostCommand::Kill { .. })));
    }
}

#[test]
fn review_npm_download_allows_chats_and_cancel_while_deferred_or_running() {
    let provider = ProviderKind::Codex;
    let Effect::Maintain { install: Some(syntra_core::maintenance::Operation::Update(ticket)), .. } = install_provider(provider, 7) else { panic!() };
    let download = Effect::DownloadNpm { request: 7, target: Target::Local, ticket };
    let (mut e, log) = engine();
    e.effect(download.clone());
    e.effect(Effect::CancelNpmDownload(7));
    ready(&mut e);
    e.effect(download);
    assert!(!e.updating(provider, &Target::Local));
    assert!(!e.pool.blocks_restart());
    open(&mut e, A, provider);
    e.effect(Effect::Reconnect { session: A });
    assert!(e.sessions[&A].connection().is_some());
    e.effect(Effect::CancelNpmDownload(7));
    let done = e.pool.results.recv_timeout(Duration::from_secs(2)).unwrap();
    e.completed(done);
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Maintenance { request: 7, .. } | Update::NpmDownloaded { request: 7, .. })));
}

#[test]
fn maintenance_blocks_competing_installs_and_releases_the_target_after_failure() {
    use syntra_ui::effect::MaintenanceFailure;
    let (mut e, log) = engine();
    e.connect(Target::Local);
    ready(&mut e);
    let provider = ProviderKind::Codex;
    e.effect(install_provider(provider, 11));
    assert!(e.updating(provider, &Target::Local));
    assert!(!e.updating(provider, &Target::wsl("guid", "Ubuntu", "dev")));
    assert!(!e.updating(ProviderKind::Claude, &Target::Local));
    e.effect(install_provider(provider, 12));
    e.effect(install_provider(ProviderKind::Claude, 13));
    open(&mut e, A, provider);
    e.effect(Effect::Reconnect { session: A });
    assert!(e.sessions[&A].connection().is_none());
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Maintenance { result: Err(MaintenanceFailure::Busy), .. })).count(), 2);
    let done = e.pool.results.recv_timeout(Duration::from_secs(2)).unwrap();
    e.completed(done);
    assert!(!e.updating(provider, &Target::Local));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Maintenance { request: 11, result: Err(MaintenanceFailure::Unsupported) })));
    e.effect(Effect::Reconnect { session: A });
    assert!(e.sessions[&A].connection().is_some());
}

#[test]
fn cancel_deferred_install_is_request_and_target_specific() {
    use syntra_core::maintenance::{Installer, Operation};
    use syntra_ui::effect::MaintenanceFailure;
    let (mut e, log) = engine();
    let effect = |request, target, operation| Effect::Maintain { request, target, provider: ProviderKind::Codex, install: Some(operation) };
    e.effect(effect(500, Target::Local, Operation::Install(Installer::Official, "preview".into())));
    e.effect(effect(500, Target::wsl("guid", "Ubuntu", "dev"), Operation::Cancel));
    e.effect(effect(501, Target::Local, Operation::Cancel));
    assert!(log.ui.lock().unwrap().iter().all(|u| !matches!(u, Update::Maintenance { .. })));
    e.effect(effect(500, Target::Local, Operation::Cancel));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Maintenance { request: 500, result: Err(MaintenanceFailure::Cancelled) })));
    ready(&mut e);
    assert!(!e.updating(ProviderKind::Codex, &Target::Local));
}
