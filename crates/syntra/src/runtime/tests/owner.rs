use super::*;
use serde_json::{json, Value};
use syntra_core::quota::SavedLogin;
use syntra_core::records::{Draft, QueueItem};

fn input(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
}

fn pending(owner: Option<u64>, send: bool) -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    e.ports.adapters = Box::new(crate::boot::Adapters);
    let mut m = meta(A, ProviderKind::Codex);
    m.facts = Some(Arc::new(facts()));
    m.external_id = Some("original".into());
    let history = Arc::make_mut(&mut m.history);
    history.login = Some(7);
    history.account = owner;
    e.settings.logins.push(SavedLogin { scope: m.quota_scope(), name: "test".into(), preferred: false });
    e.open(m, Open::Resume("original".into()));
    if send {
        e.effect(Effect::Submit(submit(A)));
    } else {
        e.reconnect(A);
    }
    let conn = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    e.host_event(HostEvent::Spawned { connection: conn, executable: "codex".into() });
    e.written(conn, None);
    input(&mut e, conn, json!({"id":1,"result":{}}));
    e.written(conn, None);
    input(&mut e, conn, json!({"id":2,"result":{"data":[]}}));
    input(&mut e, conn, json!({"id":4,"result":{"rateLimits":{}}}));
    assert!(!log.requests().iter().any(|rpc| rpc["method"] == "thread/resume"));
    (e, log, conn)
}

fn connected(owner: Option<u64>, send: bool) -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log, conn) = pending(owner, send);
    input(&mut e, conn, json!({"id":3,"result":{"account":{"type":"chatgpt","email":"first@example.invalid"}}}));
    let resume = log.requests().pop().unwrap();
    assert_eq!(resume["method"], "thread/resume");
    e.written(conn, None);
    input(&mut e, conn, json!({"id":resume["id"],"result":{"thread":{"id":"original"}}}));
    assert_eq!(e.sessions[&A].state.status().link, Link::Ready);
    (e, log, conn)
}

#[test]
fn owner_must_match_before_resume_and_queued_submission() {
    for (account, reason) in [(json!({"email":"second@example.invalid"}), DisconnectReason::AccountMismatch), (json!({"type":"apiKey"}), DisconnectReason::HistoryUnverified)] {
        let (mut e, log, conn) = pending(Some(1234), true);
        input(&mut e, conn, json!({"id":3,"result":{"account":account}}));
        assert_eq!(e.sessions[&A].meta.history.issue, Some(reason));
        assert!(e.sessions[&A].resuming.is_none());
        assert!(!log.requests().iter().any(|rpc| rpc["method"] == "thread/resume" || rpc["method"] == "turn/start"));
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    }
}

#[test]
fn existing_chats_learn_owner_and_resume_once_when_it_matches() {
    let (e, _, _) = connected(None, false);
    let owner = e.sessions[&A].meta.history.account.unwrap();
    let (mut e, log, conn) = connected(Some(owner), true);
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    ack(&mut e, ticket);
    input(&mut e, conn, json!({"id":3,"result":{"account":{"email":"first@example.invalid"}}}));
    assert_eq!(log.requests().iter().filter(|rpc| rpc["method"] == "thread/resume").count(), 1);
    assert_eq!(log.requests().iter().filter(|rpc| rpc["method"] == "turn/start").count(), 1);
}

#[test]
fn invalidated_account_stops_queue_and_ignores_late_completion() {
    let (mut e, log, conn) = connected(None, false);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Unknown });
    let item = Arc::new(QueueItem { answers: None, message: "next".into(), draft: Draft { text: "waiting".into(), revision: 1, ..Default::default() } });
    e.enqueue(A, item.clone(), Some((conn, "old".into())), &Default::default());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(_), .. }))));
    input(&mut e, conn, json!({"method":"account/updated","params":{"authMode":"chatgpt"}}));
    input(&mut e, conn, json!({"method":"turn/completed","params":{"threadId":"original","turn":{"id":"old","status":"completed"}}}));
    assert!(!e.processes.contains_key(&conn));
    assert_eq!(e.sessions[&A].meta.history.issue, Some(DisconnectReason::HistoryUnverified));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Queue { session: A, state } if state.pause == Some(QueuePause::Connection) && state.items.as_slice() == std::slice::from_ref(&item))));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
}

#[test]
fn refreshed_owner_change_cancels_pending_send_before_storage_ack() {
    let (mut e, log, conn) = connected(None, true);
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.read_usage(e.sessions[&A].scope(), true);
    let refresh = log.requests().into_iter().rev().find(|rpc| rpc["method"] == "account/read").unwrap();
    assert_ne!(refresh["id"], 3);
    input(&mut e, conn, json!({"id":refresh["id"],"result":{"account":{"email":"other@example.invalid"}}}));
    ack(&mut e, ticket);
    assert_eq!(e.sessions[&A].meta.history.issue, Some(DisconnectReason::AccountMismatch));
    assert!(!log.requests().iter().any(|rpc| rpc["method"] == "turn/start"));
}

#[test]
fn missing_account_reply_expires_without_opening_history() {
    let (mut e, log, conn) = pending(Some(1234), true);
    advance(&mut e, 21_000);
    assert!(!e.processes.contains_key(&conn));
    assert!(e.sessions[&A].resuming.is_none());
    assert!(!log.requests().iter().any(|rpc| rpc["method"] == "thread/resume"));
}

#[test]
fn codex_user_id_without_email_still_distinguishes_owners() {
    let (mut e, _, conn) = pending(None, false);
    input(&mut e, conn, json!({"id":3,"result":{"account":{"type":"chatgpt"},"userId":"original-owner"}}));
    let owner = e.processes[&conn].adapter.account_tag().unwrap();
    let (mut e, log, conn) = pending(Some(owner), true);
    input(&mut e, conn, json!({"id":3,"result":{"account":{"type":"chatgpt"},"userId":"different-owner"}}));
    assert_eq!(e.sessions[&A].meta.history.issue, Some(DisconnectReason::AccountMismatch));
    assert!(!log.requests().iter().any(|rpc| rpc["method"] == "thread/resume"));
}

#[test]
fn codex_upgrades_legacy_owner_and_rejects_another_user_with_same_email() {
    let (old, _, source) = connected(None, false);
    let legacy = old.processes[&source].adapter.account_tag().unwrap();
    let (mut e, log, conn) = pending(Some(legacy), false);
    let data = |user: &str| json!({"id":3,"result":{"account":{"type":"chatgpt","email":"first@example.invalid"},"userId":user}});
    input(&mut e, conn, data("stable"));
    let resume = log.requests().pop().unwrap();
    assert_eq!(resume["method"], "thread/resume");
    e.written(conn, None);
    input(&mut e, conn, json!({"id":resume["id"],"result":{"thread":{"id":"original"}}}));
    let current = e.sessions[&A].meta.history.account.unwrap();
    assert_ne!(current, legacy);
    let (mut e, log, conn) = pending(Some(current), true);
    input(&mut e, conn, data("other"));
    assert_eq!(e.sessions[&A].meta.history.issue, Some(DisconnectReason::AccountMismatch));
    assert!(!log.requests().iter().any(|rpc| rpc["method"] == "thread/resume"));
}
