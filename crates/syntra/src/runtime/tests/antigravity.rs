use super::*;
use syntra_core::maintenance::{AntigravityHealth as Health, AntigravityProbe};
use syntra_core::records::SessionHistory;

const SAME: Option<&str> = Some("agy:0000000000000011");
const OTHER: Option<&str> = Some("agy:0000000000000063");

fn start_as(account: Option<u64>) -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    e.settings.acp.insert(AcpAgent::Antigravity);
    open(&mut e, A, ProviderKind::ANTIGRAVITY);
    e.effect(Effect::Reconnect { session: A });
    let connection = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
    e.agy_identity(connection, Ok(account));
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session, .. } if *session == A)));
    assert!(e.processes[&connection].initialized);
    (e, log, connection)
}

fn observe(e: &mut Engine, connection: ConnectionId, account: Option<&str>, health: Health) {
    let scope = e.processes[&connection].scope.clone();
    let reader = |e: &Engine| e.processes.iter().find(|(_, p)| p.agy_job.is_some()).map(|(id, _)| *id);
    if let Some(running) = reader(e) {
        e.antigravity_result(running, None);
    }
    e.now += Duration::from_secs(120);
    e.ms += 120_000;
    e.read_usage(scope.clone(), true);
    let connection = reader(e).unwrap();
    let availability = match health {
        Health::SignedOut | Health::Expired => QuotaAvailability::SignedOut,
        Health::Ready | Health::QuotaExhausted => QuotaAvailability::Reported,
        _ => QuotaAvailability::Failed { reason: String::new() },
    };
    let quota = QuotaObservation { account: account.map(str::to_owned), plan: None, availability, buckets: vec![], coverage: QuotaCoverage::Full { asked_ms: e.ms }, blocked: None };
    e.antigravity_result(connection, Some(Box::new(AntigravityProbe { version: "1.6.7".into(), process_per_session: true, health, models: vec![], quota })));
    assert!(e.refresh_free(&scope));
}

fn send(e: &mut Engine, log: &Log, connection: ConnectionId) -> (bool, usize) {
    e.effect(Effect::Submit(submit(A)));
    ack(e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    (e.sessions[&A].connection() == Some(connection), log.lines().len())
}

fn disconnected(log: &Log, reason: DisconnectReason) -> bool {
    log.ui.lock().unwrap().iter().any(|u| format!("{u:?}").contains(&format!("{reason:?}")))
}

#[test]
fn antigravity_quota_probe_between_create_and_spawn_keeps_the_new_chat() {
    for (early, late, kept) in [(None, None, true), (None, Some(SAME), true), (Some(SAME), None, true), (Some(SAME), Some(OTHER), false)] {
        let (mut e, _log, first) = start_as(Some(17));
        observe(&mut e, first, SAME, Health::Ready);
        open(&mut e, B, ProviderKind::ANTIGRAVITY);
        e.effect(Effect::Reconnect { session: B });
        let second = e.sessions[&B].connection().unwrap();
        assert!(e.processes[&second].executable.is_none());
        if let Some(account) = early {
            observe(&mut e, first, account, Health::Ready);
        }
        e.host_event(HostEvent::Spawned { connection: second, executable: "cli".into() });
        e.agy_identity(second, Ok(Some(17)));
        assert_eq!(e.sessions[&B].connection(), Some(second));
        assert_eq!(e.sessions[&B].meta.history.issue, None);
        if let Some(account) = late {
            observe(&mut e, first, account, Health::Ready);
        }
        assert_eq!(e.processes[&second].account_error(None).is_none(), kept);
    }
}

#[test]
fn antigravity_missing_email_is_unknown_and_a_different_account_still_stops_the_chat() {
    for (seen, expected) in [(vec![SAME, SAME], (true, 1)), (vec![SAME, None, SAME], (true, 1)), (vec![SAME, None], (true, 1)), (vec![SAME, OTHER], (false, 0)), (vec![None, OTHER, SAME], (false, 0))] {
        let (mut e, log, connection) = start_as(Some(17));
        for account in &seen {
            observe(&mut e, connection, *account, Health::Ready);
        }
        if expected.0 {
            assert_eq!(e.quota.entry(&e.sessions[&A].scope()).unwrap().account.as_deref(), SAME);
        }
        assert_eq!(send(&mut e, &log, connection), expected, "{seen:?}");
        assert_eq!(e.sessions[&A].meta.history.issue, (!expected.0).then_some(DisconnectReason::AccountMismatch));
    }
}

#[test]
fn antigravity_email_resolved_later_becomes_the_account_to_protect() {
    let (mut e, log, connection) = start_as(None);
    observe(&mut e, connection, None, Health::Ready);
    assert_eq!(e.processes[&connection].account_tag(), None);
    observe(&mut e, connection, SAME, Health::Ready);
    assert_eq!(e.processes[&connection].account_error(None), None);
    assert_eq!(e.processes[&connection].account_tag(), Some(17));
    observe(&mut e, connection, OTHER, Health::AccountChanged);
    assert_eq!(send(&mut e, &log, connection), (false, 0));
    assert!(disconnected(&log, DisconnectReason::AccountMismatch));
}

#[test]
fn antigravity_sign_out_stops_known_accounts_but_not_chats_that_never_had_one() {
    for health in [Health::SignedOut, Health::Expired] {
        let (mut e, log, connection) = start_as(None);
        observe(&mut e, connection, None, health);
        observe(&mut e, connection, None, health);
        assert_eq!(send(&mut e, &log, connection), (true, 1));
        assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::AntigravityHealth { health: seen, .. } if *seen == health)));
        let (mut e, log, connection) = start_as(Some(17));
        observe(&mut e, connection, SAME, Health::Ready);
        observe(&mut e, connection, None, health);
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::AntigravityHealth { health: seen, .. } if *seen == health)));
        assert_eq!(send(&mut e, &log, connection), (false, 0));
        assert!(disconnected(&log, DisconnectReason::SignedOut));
        assert!(!disconnected(&log, DisconnectReason::AccountMismatch));
    }
}

#[test]
fn antigravity_account_saved_with_the_chat_is_compared_on_reconnect() {
    for (current, issue) in [(Some(17), None), (Some(99), Some(DisconnectReason::AccountMismatch)), (None, Some(DisconnectReason::HistoryUnverified))] {
        let (mut e, _log) = engine();
        e.settings.acp.insert(AcpAgent::Antigravity);
        let mut saved = meta(A, ProviderKind::ANTIGRAVITY);
        saved.external_id = Some("thread-1".into());
        saved.history = Arc::new(SessionHistory { account: Some(17), ..Default::default() });
        e.effect(Effect::OpenSession { meta: saved, open: Open::Resume("thread-1".into()) });
        e.effect(Effect::Reconnect { session: A });
        let connection = e.sessions[&A].connection().unwrap();
        ready(&mut e);
        e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
        e.agy_identity(connection, Ok(current));
        assert_eq!(e.sessions[&A].meta.history.issue, issue);
        assert_eq!(e.sessions[&A].connection(), issue.is_none().then_some(connection));
        assert_eq!(e.sessions[&A].meta.history.account, Some(17));
    }
}
