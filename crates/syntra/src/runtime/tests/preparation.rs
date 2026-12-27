use super::*;

fn prepare(e: &mut Engine, models_first: bool) -> ConnectionId {
    e.effect(Effect::PrepareCodex { target: Target::Local });
    ready(e);
    let conn = *e.processes.keys().next().unwrap();
    let models = |e: &mut Engine| e.call(conn, |_, out| out.account.push(AgentEvent::ModelsListed { models: Vec::new() }));
    if models_first {
        models(e);
    }
    e.host_event(HostEvent::Spawned { connection: conn, executable: "codex".into() });
    if !models_first {
        models(e);
    }
    assert!(e.processes[&conn].probe_until.is_none());
    conn
}

#[test]
fn preparing_the_transport_neither_creates_a_thread_nor_sends_a_draft() {
    for models_first in [true, false] {
        let (mut e, log) = engine();
        let conn = prepare(&mut e, models_first);
        assert!(e.sessions.is_empty());
        assert!(e.processes[&conn].members.is_empty());
        assert!(log.commands.lock().unwrap().is_empty());
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Spawn { launch, .. } if launch.cwd.is_empty())));
        assert_eq!(start(&mut e, &log, A, ProviderKind::Codex), conn);
        advance(&mut e, 31_000);
        assert_eq!(e.sessions[&A].connection(), Some(conn));
        assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Spawn { .. })).count(), 1);
    }
}

#[test]
fn abandoned_preparation_expires_and_disabling_codex_stops_it_immediately() {
    for disabled in [true, false] {
        let (mut e, log) = engine();
        let conn = prepare(&mut e, false);
        advance(&mut e, 21_000);
        e.effect(Effect::PrepareCodex { target: Target::Local });
        advance(&mut e, 10_000);
        assert!(e.processes.contains_key(&conn));
        if disabled {
            e.settings.codex = false;
            e.stop_disabled();
            e.effect(Effect::PrepareCodex { target: Target::Local });
        } else {
            advance(&mut e, 21_000);
        }
        assert!(e.processes.is_empty());
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Kill { connection, .. } if *connection == conn)));
    }
}

#[test]
fn releasing_preparation_never_stops_a_chat_or_the_wrong_target() {
    for active in [true, false] {
        let (mut e, log) = engine();
        let conn = prepare(&mut e, false);
        e.effect(Effect::ReleasePreparedCodex { target: Target::wsl("guid", "Ubuntu", "user") });
        assert!(e.processes.contains_key(&conn));
        if active {
            assert_eq!(start(&mut e, &log, A, ProviderKind::Codex), conn);
        }
        e.effect(Effect::ReleasePreparedCodex { target: Target::Local });
        assert_eq!(e.processes.contains_key(&conn), active);
    }
}

#[test]
fn preparing_does_not_start_a_disconnected_distribution_or_fall_back_to_local() {
    let (mut e, log) = engine();
    e.effect(Effect::PrepareCodex { target: Target::wsl("guid", "Ubuntu", "user") });
    assert!(e.processes.is_empty());
    assert!(e.hosts.is_empty());
    assert!(log.host.lock().unwrap().is_empty());
}
