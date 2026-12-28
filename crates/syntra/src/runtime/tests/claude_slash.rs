use super::*;
use syntra_providers::claude::ClaudeAdapter;

fn start_claude() -> (Engine, Arc<Log>, ConnectionId) {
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
    Effect::ClaudeSlash { connection, submission: Submission { text: "/orchard:check \"x y\"".into(), ..submit(A) } }
}

#[test]
fn slash_requires_current_connection_and_catalog_and_cannot_reconnect_or_queue() {
    let (mut e, log, conn) = start_claude();
    e.effect(request(ConnectionId::fresh()));
    e.effect(Effect::ClaudeSlash { connection: conn, submission: Submission { text: "/typo".into(), ..submit(A) } });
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
