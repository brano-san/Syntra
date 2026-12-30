use super::*;

fn interrupt(e: &mut Engine, connection: ConnectionId) {
    e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } }));
}

fn end(e: &mut Engine, connection: ConnectionId) {
    e.effect(Effect::EndUnconfirmed { session: A, connection, turn: "turn".into() });
}

#[test]
fn terminal_before_timeout_wins_once_and_blocks_stale_recovery() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
    interrupt(&mut e, conn);
    advance(&mut e, 2999);
    assert!(log.turn_probes.lock().unwrap().is_empty());
    advance(&mut e, 1);
    assert_eq!(*log.turn_probes.lock().unwrap(), [(A, "turn".into())]);
    advance(&mut e, 6999);
    assert!(!e.sessions[&A].state.status().stop_unconfirmed);
    for _ in 0..2 {
        event(&mut e, A, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
    }
    advance(&mut e, 1);
    interrupt(&mut e, conn);
    end(&mut e, conn);
    let status = e.sessions[&A].state.status();
    assert_eq!(status.finished_turns, 1);
    assert!(status.turn.is_none() && !status.stop_unconfirmed);
    assert_eq!(status.last_outcome, Some(TurnOutcome::Completed));
    assert_eq!(status.connection, Some(conn));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn missing_ack_allows_one_retry_and_only_ends_the_affected_session() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, provider);
        let other = start(&mut e, &log, B, provider);
        for id in [A, B] {
            event(&mut e, id, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
        }
        interrupt(&mut e, conn);
        interrupt(&mut e, conn);
        advance(&mut e, 3000);
        event(&mut e, A, AgentEvent::TextDelta { key: "late".into(), text: "partial".into() });
        end(&mut e, conn);
        advance(&mut e, 7000);
        assert!(e.sessions[&A].state.status().stop_unconfirmed);
        assert!(e.sessions[&A].during(&"turn".into()));
        assert_eq!(log.commands.lock().unwrap().len(), 1);
        interrupt(&mut e, conn);
        assert_eq!(log.commands.lock().unwrap().len(), 2);
        assert!(!e.sessions[&A].state.status().stop_unconfirmed);
        advance(&mut e, 3000);
        advance(&mut e, 7000);
        end(&mut e, conn);
        let session = &e.sessions[&A];
        assert_eq!(session.connection(), None);
        assert!(!session.state.status().stop_unconfirmed);
        assert_eq!(session.meta.history.issue, (provider == ProviderKind::Codex).then_some(DisconnectReason::StopUnconfirmed));
        assert_eq!(e.sessions[&B].connection(), Some(other));
        assert!(e.sessions[&B].during(&"turn".into()));
        assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Kill { connection, .. } if *connection == conn)).count(), usize::from(provider == ProviderKind::Claude));
        let before = e.sessions[&A].state.revision();
        let mut stale = Outbox::default();
        stale.emit(A, Scope::Foreground, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
        e.route(conn, stale);
        assert_eq!(e.sessions[&A].state.revision(), before);
    }
}

#[test]
fn persisted_context_is_scoped_to_the_verified_thread_and_cleared_on_compaction() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let usage = ContextUsage { used_tokens: 17, window_tokens: Some(50) };
    event(&mut e, A, AgentEvent::Context(usage));
    e.publish(true);
    assert_eq!(e.sessions[&A].meta.history.context.as_ref().unwrap().usage, usage);
    exit(&mut e, conn);
    e.reconnect(A);
    let next = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
    assert_eq!(e.sessions[&A].state.status().context, Some(usage));
    event(&mut e, A, AgentEvent::HistoryBoundary { compacted: true, automatic: true });
    e.publish(true);
    assert!(e.sessions[&A].state.status().context.is_none());
    assert!(e.sessions[&A].meta.history.context.is_none());
}
