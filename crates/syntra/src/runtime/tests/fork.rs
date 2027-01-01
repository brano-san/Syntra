use super::*;
use syntra_ui::effect::ForkRequest;

fn request(e: &Engine) -> ForkRequest {
    let source = &e.sessions[&A];
    ForkRequest { branch: None, parent: A, source: source.meta.external_id.clone().unwrap(), connection: source.connection(), settings: source.meta.settings.clone(), name: String::new(), prompt: String::new(), background: false, revision: 12 }
}

fn child(log: &Log) -> SessionId {
    log.ui
        .lock()
        .unwrap()
        .iter()
        .find_map(|u| match u {
            Update::Forked { created: Some(session), .. } => Some(session.meta.id),
            _ => None,
        })
        .unwrap()
}

#[test]
fn fork_cannot_copy_a_half_saved_image() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let mut event = AgentEvent::ImageViewed { key: "image".into(), image: syntra_core::event::ImageSource::Path("photo.png".into()), alt: String::new(), operation: None };
    e.capture_image(A, &mut event);
    e.fork_session(request(&e));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Fork { .. })));
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    e.fork_session(request(&e));
    assert!(log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Fork { .. })));
}

#[test]
fn fork_requires_current_source_and_durable_child_before_opening() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, provider);
        let mut r = request(&e);
        let external = r.source.clone();
        let mut stale = r.clone();
        stale.connection = Some(ConnectionId::fresh());
        e.effect(Effect::ForkSession(Box::new(stale)));
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Fork { .. })));
        if provider == ProviderKind::Claude {
            e.sessions.get_mut(&A).unwrap().enforce_sandbox = true;
            r.prompt = "new prompt".into();
            r.background = true;
        }
        e.effect(Effect::ForkSession(Box::new(r)));
        assert_eq!(e.sessions.len(), 1);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Fork { .. })));
        let id = child(&log);
        let child_conn = e.sessions[&id].connection().unwrap();
        assert_eq!(child_conn == conn, provider == ProviderKind::Codex);
        assert!(matches!(&e.sessions[&id].open, Open::Fork { source, .. } if source == &external));
        if provider == ProviderKind::Claude {
            assert!(e.sessions[&id].enforce_sandbox);
            e.host_event(HostEvent::Spawned { connection: child_conn, executable: "cli".into() });
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { batch, .. } if batch.session == id)));
            assert!(log.commands.lock().unwrap().is_empty());
        }
        ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session, .. } if *session == id)));
        let bound = e.sessions[&id].meta.external_id.clone().unwrap();
        assert_ne!(bound, external);
        assert_eq!(e.sessions[&A].meta.external_id, Some(external));
        assert_eq!(e.sessions[&A].connection(), Some(conn));
        if provider == ProviderKind::Claude {
            assert!(matches!(&log.commands.lock().unwrap()[..], [(session, AgentCommand::Send { text, .. })] if *session == id && text.as_ref() == "new prompt"));
        } else {
            assert!(log.commands.lock().unwrap().is_empty());
        }
        e.disconnect(id, DisconnectReason::Requested, String::new());
        assert_eq!(e.sessions[&id].open, Open::Resume(bound));
    }
}

#[test]
fn fork_failure_and_parent_races_do_not_send_or_retry() {
    for failure in [true, false] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, ProviderKind::Claude);
        let mut r = request(&e);
        r.prompt = "/restart".into();
        e.effect(Effect::ForkSession(Box::new(r.clone())));
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Fork { .. })));
        r.prompt = "background".into();
        e.effect(Effect::ForkSession(Box::new(r)));
        let ticket = log.ticket(|w| matches!(w, Write::Fork { .. }));
        if failure {
            e.ack(Ack { ticket, result: Err(Error::Busy) });
            assert_eq!(e.sessions.len(), 1);
        } else {
            exit(&mut e, conn);
            ack(&mut e, ticket);
            let id = child(&log);
            assert!(e.sessions[&id].connection().is_none());
            let m = e.sessions[&id].meta.clone();
            e.release(id);
            e.open(m, Open::New { wanted: "unused".into() });
            assert_eq!(e.sessions[&id].open, Open::Fork { source: "wanted-1".into(), last_turn: None });
        }
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    }
}

#[test]
fn sandbox_restart_only_changes_the_observed_process() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    e.effect(Effect::SandboxClaude { session: A, connection: conn, enforce: true });
    assert_eq!(e.sessions[&A].connection(), None);
    advance(&mut e, 1200);
    assert_eq!(e.sessions[&A].connection(), None);
    exit(&mut e, conn);
    let next = e.sessions[&A].connection().unwrap();
    assert_ne!(conn, next);
    assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd,HostCommand::Spawn{connection,launch,..} if *connection==next && launch.args.iter().any(|s|s.contains("allowUnsandboxedCommands")))));
}

#[test]
fn restart_claude_replaces_only_the_observed_idle_process() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let sibling = start(&mut e, &log, B, ProviderKind::Claude);
    e.effect(Effect::RestartClaude { session: A, connection: sibling });
    assert_eq!(e.sessions[&A].connection(), Some(conn));
    e.effect(Effect::RestartClaude { session: A, connection: conn });
    e.effect(Effect::Submit(submit(A)));
    assert!(e.sessions[&A].resuming.is_some());
    assert_eq!(e.sessions[&A].connection(), None);
    advance(&mut e, 1200);
    assert_eq!(e.sessions[&A].connection(), None);
    exit(&mut e, conn);
    let next = e.sessions[&A].connection().unwrap();
    assert_ne!(next, conn);
    assert_eq!(e.sessions[&A].open, Open::New { wanted: "wanted-1".into() });
    assert_eq!(e.sessions[&B].connection(), Some(sibling));
    assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd, HostCommand::Kill { connection, .. } if *connection == conn)));
    e.effect(Effect::RestartClaude { session: A, connection: conn });
    assert_eq!(e.sessions[&A].connection(), Some(next));
    assert!(log.commands.lock().unwrap().is_empty());
    e.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}
