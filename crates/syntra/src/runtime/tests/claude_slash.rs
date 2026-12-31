use super::*;
use syntra_providers::claude::ClaudeAdapter;

pub(super) fn start_claude() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let mut adapter = ClaudeAdapter::new(conn, A, e.sessions[&A].spec());
    let mut out = Outbox::default();
    adapter.started(0, &mut out);
    adapter.line(1, br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{"commands":["orchard:check","compact"],"remote_control_available":true}}}"#, &mut out);
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    (e, log, conn)
}

fn request(connection: ConnectionId) -> Effect {
    Effect::ConfirmedSlash { revision: 0, connection, submission: Submission { text: "/orchard:check \"x y\"".into(), ..submit(A) } }
}

#[test]
fn slash_requires_current_connection_and_catalog_and_cannot_reconnect_or_queue() {
    let (mut e, log, conn) = start_claude();
    e.effect(request(ConnectionId::fresh()));
    e.effect(Effect::ConfirmedSlash { revision: 0, connection: conn, submission: Submission { text: "/typo".into(), ..submit(A) } });
    assert!(e.sessions[&A].pending.is_none());
    assert!(log.lines().is_empty());
    exit(&mut e, conn);
    e.effect(request(conn));
    assert_eq!(e.sessions[&A].connection(), None);
    assert!(e.sessions[&A].resuming.is_none());
    assert!(e.queues.is_empty());
    assert!(log.lines().is_empty());
}

#[test]
fn slash_waits_for_durable_journal_and_aborts_if_provider_catalog_changes() {
    for withdraw in [true, false] {
        let (mut e, log, conn) = start_claude();
        e.effect(request(conn));
        assert!(log.lines().is_empty());
        if withdraw {
            e.call(conn, |a, out| a.line(2, br#"{"type":"system","subtype":"commands_changed","commands":[]}"#, out));
        }
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { draft_revision: 0, .. })));
        if withdraw {
            assert!(log.lines().is_empty());
            assert_eq!(sent(&e, A), Delivery::Rejected);
        } else {
            e.effect(request(conn));
            let lines = log.lines();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].0, conn);
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&lines[0].1).unwrap()["message"]["content"], "/orchard:check \"x y\"");
        }
    }
}

#[test]
fn remote_control_requires_the_same_connection_and_account_at_runtime() {
    let (mut e, log, conn) = start_claude();
    let scope = e.sessions[&A].scope();
    let command = |connection, profile| Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::ClaudeRemote { request: 17, enabled: true, profile } });
    let before = e.quota.profile(&scope);
    e.effect(command(ConnectionId::fresh(), before));
    e.quota.observe(scope.clone(), e.ms + 1, QuotaObservation { account: Some("changed".into()), plan: None, coverage: QuotaCoverage::Patch, availability: QuotaAvailability::Reported, buckets: vec![], blocked: None });
    e.effect(command(conn, before));
    assert!(log.lines().is_empty());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::CommandResult { session: A, request: 17, rows: None, .. })));
    e.effect(command(conn, e.quota.profile(&scope)));
    let lines = log.lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].0, conn);
    let frame: serde_json::Value = serde_json::from_slice(&lines[0].1).unwrap();
    assert_eq!(frame["request"], serde_json::json!({"subtype":"remote_control","enabled":true}));
    assert!(e.sessions[&A].pending.is_none());
}

#[test]
fn acp_slash_journal_rechecks_catalog_even_after_reannouncement() {
    use syntra_core::event::AcpAgent;
    use syntra_providers::acp::AcpAdapter;
    let (mut e, log) = engine();
    let provider = ProviderKind::Acp(AcpAgent::Qwen);
    e.settings.toggle_provider(provider);
    let conn = start(&mut e, &log, A, provider);
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session: A, .. })));
    let mut adapter = AcpAdapter::new(AcpAgent::Qwen, conn, A, e.sessions[&A].spec());
    let mut output = Outbox::default();
    adapter.started(0, &mut output);
    adapter.line(0, br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}"#, &mut output);
    adapter.line(0, br#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"thread-1"}}"#, &mut output);
    let listed = br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"thread-1","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"review"}]}}}"#;
    adapter.line(0, listed, &mut output);
    let revision = adapter.slash_revision();
    assert!(adapter.supports_slash("review"));
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    let request = || Effect::ConfirmedSlash { connection: conn, revision, submission: Submission { text: "/review".into(), ..submit(A) } };
    e.effect(request());
    let ticket = log.ticket(|w| matches!(w, Write::Submit { draft_revision: 0, .. }));
    e.call(conn, |a, out| a.line(1, br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"thread-1","update":{"sessionUpdate":"available_commands_update","availableCommands":[]}}}"#, out));
    e.call(conn, |a, out| a.line(2, listed, out));
    ack(&mut e, ticket);
    assert_eq!(sent(&e, A), Delivery::Rejected);
    e.effect(request());
    assert!(log.lines().is_empty() && e.sessions[&A].pending.is_none());
}

#[test]
fn remote_control_holds_idle_process_only_until_disabled() {
    let (mut e, log, conn) = start_claude();
    for enabled in [true, false] {
        let profile = e.quota.profile(&e.sessions[&A].scope());
        e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::ClaudeRemote { request: 7, enabled, profile } });
        let request = log.requests().pop().unwrap();
        e.written(conn, None);
        let frame = serde_json::json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"success","response":{}}});
        e.host_event(HostEvent::Line { connection: conn, bytes: serde_json::to_vec(&frame).unwrap() });
        e.tick();
        advance(&mut e, 601000);
        assert_eq!(e.processes.contains_key(&conn), enabled);
    }
}
