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
fn resume_commits_previous_changes_during_startup_but_holds_the_message_until_verified() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.external_id = Some("thread".into());
    m.facts = Some(Arc::new(facts()));
    e.open(m, Open::Resume("thread".into()));
    e.effect(Effect::Submit(submit(A)));
    let conn = e.sessions[&A].connection().unwrap();
    let commit = log.ticket(|w| matches!(w, Write::Commit(batches) if batches.len()==1 && batches[0].session==A));
    ack(&mut e, commit);
    assert!(e.storage.due.is_none());
    assert_eq!(e.sessions[&A].state.transcript().len(), 0);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    ready(&mut e);
    e.host_event(HostEvent::Spawned { connection: conn, executable: "codex".into() });
    assert!(log.lines().is_empty());
    let submission = log.ticket(|w| matches!(w, Write::Submit { batch, .. } if batch.session == A));
    assert_eq!(log.store.lock().unwrap().iter().filter(|(_, w)| matches!(w, Write::Commit(..))).count(), 1);
    ack(&mut e, submission);
    assert_eq!(log.lines(), [(conn, b"send".to_vec())]);
}

#[test]
fn codex_setup_uses_one_write_and_keeps_thread_open_cancellable() {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    open(&mut e, A, ProviderKind::Codex);
    e.effect(Effect::Submit(submit(A)));
    let conn = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    e.host_event(HostEvent::Spawned { connection: conn, executable: "codex".into() });
    e.written(conn, None);
    e.host_event(HostEvent::Line { connection: conn, bytes: br#"{"id":1,"result":{}}"#.to_vec() });
    assert_eq!(log.lines().len(), 2);
    assert_eq!(log.requests().iter().map(|rpc| rpc["method"].as_str().unwrap()).collect::<Vec<_>>(), ["initialize", "initialized", "model/list", "account/read", "account/rateLimits/read"]);
    assert!(e.processes[&conn].normal.is_empty());
    e.host_event(HostEvent::Line { connection: conn, bytes: br#"{"id":3,"result":{"account":{"type":"chatgpt"}}}"#.to_vec() });
    assert_eq!(e.processes[&conn].normal.len(), 1);
    assert_eq!(e.processes[&conn].normal[0].session, Some(A));
    open(&mut e, B, ProviderKind::Codex);
    e.reconnect(B);
    e.release(A);
    e.written(conn, None);
    assert_eq!(log.lines().len(), 3);
    assert_eq!(log.requests().last().unwrap()["method"], "thread/start");
    assert_eq!(e.processes[&conn].writing, Some((Some(B), None, None)));
    assert_eq!(e.processes[&conn].bytes, 0);
}

#[test]
fn preparing_the_transport_neither_creates_a_thread_nor_sends_a_draft() {
    for models_first in [true, false] {
        let (mut e, log) = engine();
        let conn = prepare(&mut e, models_first);
        assert!(e.sessions.is_empty());
        assert!(e.processes[&conn].members.is_empty());
        assert!(log.commands.lock().unwrap().is_empty());
        assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Spawn { launch, refresh_path: false, .. } if launch.cwd.is_empty())));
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
