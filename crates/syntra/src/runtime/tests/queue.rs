use super::*;
use syntra_core::records::{QueueEdit, QueueItem, Draft};
use syntra_ui::effect::DraftOperation;

#[test]
fn submission_explains_archive_and_pending_model_without_claiming_the_queue_is_full() {
    for archived in [true, false] {
        let (mut e, log) = engine();
        open(&mut e, A, ProviderKind::Codex);
        let meta = &mut e.sessions.get_mut(&A).unwrap().meta;
        meta.archived = archived;
        meta.settings.awaiting_catalog = !archived;
        e.effect(Effect::Submit(submit(A)));
        assert!(log.lines().is_empty());
        let updates = log.ui.lock().unwrap();
        assert!(updates.iter().any(|u| matches!(u, Update::SubmissionResult { session: A, stored: false, .. })));
        let expected = if archived { ("archive", "архива") } else { ("model list", "загрузки списка") };
        assert!(updates.iter().any(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains(expected.0) && message.contains(expected.1))));
    }
}

fn begin(e: &mut Engine, id: SessionId, turn: &str, message: &str) {
    event(e, id, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::User { message: message.into() } });
}

fn finish(e: &mut Engine, id: SessionId, turn: &str, outcome: TurnOutcome) {
    event(e, id, AgentEvent::TurnEnded { turn: turn.into(), outcome });
}

fn enqueue(e: &mut Engine, log: &Log, id: SessionId, name: &str) -> u64 {
    let item = Arc::new(QueueItem { message: name.into(), draft: Draft { revision: 1, text: name.into(), ..Default::default() } });
    let s = &e.sessions[&id];
    e.effect(Effect::Enqueue { session: id, item, during: Some((s.connection().unwrap(), s.state.status().turn.as_ref().unwrap().id.clone())) });
    log.ticket(|w| matches!(w,Write::Save(Effect::EditSession{session,edit:SessionEdit::Queue(QueueEdit::Add(_))}) if *session==id))
}

pub(super) fn view(log: &Log, id: SessionId) -> QueueView {
    log.ui
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|u| match u {
            Update::Queue { session, state } if *session == id => Some(state.clone()),
            _ => None,
        })
        .unwrap()
}

pub(super) fn committed(e: &mut Engine, log: &Log, id: SessionId, name: &str) {
    let ticket = enqueue(e, log, id, name);
    ack(e, ticket);
}

#[test]
fn third_review_stop_ends_only_the_targeted_wait_and_prevents_automatic_continuation() {
    use serde_json::{json, Value};
    for after_background in [false, true] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        let stop = |connection, message: &str| Effect::StopDeliveryWait { session: A, connection, message: message.into() };
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.effect(stop(connection, "question"));
        e.written(connection, Some("question".into()));
        let uuid = log.requests()[0]["uuid"].clone();
        if after_background {
            frame(&mut e, json!({"type":"system","subtype":"init"}));
            e.effect(stop(connection, "question"));
            assert!(e.sessions[&A].state.status().turn.is_some());
            frame(&mut e, json!({"type":"result","subtype":"success","origin":{"kind":"peer"}}));
        }
        e.effect(stop(ConnectionId::fresh(), "question"));
        e.effect(stop(connection, "other"));
        assert_eq!(sent(&e, A), Delivery::Sent);
        assert!(view(&log, A).pause.is_none());
        e.effect(stop(connection, "question"));
        e.effect(stop(connection, "question"));
        assert_eq!(sent(&e, A), Delivery::Unconfirmed);
        assert!(e.sessions[&A].waiting.is_none());
        assert!(e.processes[&connection].adapter.response_deadline().is_none());
        assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
        frame(&mut e, json!({"type":"result","subtype":"success","user_message_uuid":uuid}));
        assert_eq!(sent(&e, A), Delivery::Accepted);
        assert!(e.sessions[&A].pending.is_none());
        assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
        assert_eq!(log.lines().len(), 1);
        e.queue_action(A, "next".into(), QueueAction::Continue);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("next".into()));
        e.effect(stop(connection, "question"));
        assert_eq!(e.sessions[&A].waiting, Some("next".into()));
        assert_eq!(log.requests()[1]["message"]["content"], "next");
    }
}

#[test]
fn third_review_unrelated_turn_cannot_release_queue_and_stale_notification_cannot_hold_chat() {
    use serde_json::{json, Value};
    for stale in [false, true] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        if stale {
            frame(&mut e, json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}));
        }
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("question".into()));
        let uuid = log.requests()[0]["uuid"].clone();
        frame(&mut e, json!({"type":"assistant","message":{"id":"answer","content":[{"type":"text","text":"Reply"}]}}));
        let mut result = json!({"type":"result","subtype":"success","result_index":0});
        if !stale {
            result["origin"] = json!({"kind":"auto-continuation"});
        }
        frame(&mut e, result);
        assert_eq!(sent(&e, A), if stale { Delivery::Unconfirmed } else { Delivery::Sent });
        assert!(e.sessions[&A].pending.is_none());
        assert_eq!(e.sessions[&A].waiting.is_none(), stale);
        assert_eq!(view(&log, A).pause.is_some(), stale);
        if stale {
            assert!(matches!(e.sessions[&A].state.transcript().live().next().unwrap().body, Body::User { .. }));
        }
        frame(&mut e, json!({"type":"result","subtype":"success","result_index":1,"num_turns":0,"result":"Blocked by hook","user_message_uuid":uuid}));
        assert_eq!(sent(&e, A), Delivery::Accepted);
        assert!(e.sessions[&A].state.transcript().live().any(|b| matches!(&b.body, Body::Notice { text, .. } if text == "Blocked by hook")));
        assert!(e.sessions[&A].pending.is_some());
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        let messages: Vec<_> = log.requests().into_iter().filter(|v| v["type"] == "user").map(|v| v["message"]["content"].clone()).collect();
        assert_eq!(messages, [json!("question"), json!("next")]);
    }
}

#[test]
fn followup_claude_queue_waits_for_the_right_prompt_and_recovers_after_a_late_uuid() {
    use serde_json::{json, Value};
    for (background, wait, echo) in [(false, 0, false), (true, 3000, true), (true, 121000, true)] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("question".into()));
        let request = log.requests().remove(0);
        if background {
            frame(&mut e, json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}));
            frame(&mut e, json!({"type":"assistant","message":{"id":"bg","content":[{"type":"text","text":"Background"}]}}));
            frame(&mut e, json!({"type":"result","subtype":"success","result_index":0,"origin":{"kind":"task-notification","runId":"task"}}));
            advance(&mut e, wait);
            assert_eq!(sent(&e, A), if wait > 120000 { Delivery::Unconfirmed } else { Delivery::Sent });
            assert_eq!(view(&log, A).pause.is_some(), wait > 120000);
        }
        let row = |e: &Engine| e.sessions[&A].state.transcript().live().find(|b| matches!(&b.body, Body::User { key, .. } if key.as_str() == "question")).unwrap().id;
        let before = row(&e);
        frame(&mut e, json!({"type":"system","subtype":"init"}));
        frame(&mut e, json!({"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":"Answer"}]}}));
        assert!(e.sessions[&A].pending.is_none());
        let mut result = json!({"type":"result","subtype":"success","result_index":1});
        if echo {
            result["user_message_uuid"] = request["uuid"].clone();
        }
        frame(&mut e, result.clone());
        assert_eq!(sent(&e, A), Delivery::Accepted);
        assert_eq!(row(&e), before);
        assert!(view(&log, A).pause.is_none());
        assert!(e.sessions[&A].pending.is_some());
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("next".into()));
        frame(&mut e, result);
        assert_eq!(e.sessions[&A].waiting, Some("next".into()));
        let messages: Vec<_> = log.requests().into_iter().filter(|v| v["type"] == "user").map(|v| v["message"]["content"].clone()).collect();
        assert_eq!(messages, [json!("question"), json!("next")]);
    }
}

#[test]
fn followup_late_replay_waits_for_completion_and_respects_stop_and_failure() {
    use serde_json::{json, Value};
    for (wait, pause) in [(3000, None), (121000, None), (121000, Some(QueuePause::Stop)), (121000, Some(QueuePause::Error))] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        let session = match e.sessions[&A].spec().open {
            Open::New { wanted } | Open::Resume(wanted) => wanted,
            _ => panic!(),
        };
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("question".into()));
        let request = log.requests().remove(0);
        frame(&mut e, json!({"type":"result","subtype":"success","result_index":0,"origin":{"kind":"task-notification"}}));
        advance(&mut e, wait);
        if pause == Some(QueuePause::Stop) {
            e.pause_queue(A, QueuePause::Stop);
        }
        let replay = json!({"type":"user","uuid":request["uuid"],"isReplay":true,"session_id":session.as_str(),"message":request["message"]});
        frame(&mut e, replay.clone());
        frame(&mut e, replay);
        assert_eq!(sent(&e, A), Delivery::Accepted);
        assert!(e.sessions[&A].state.status().turn.is_none() && e.sessions[&A].pending.is_none());
        frame(&mut e, json!({"type":"result","subtype":"success","result_index":1,"origin":{"kind":"task-notification"}}));
        assert!(e.sessions[&A].pending.is_none());
        frame(&mut e, json!({"type":"result","subtype":"success","is_error":pause == Some(QueuePause::Error),"result_index":2,"user_message_uuid":request["uuid"]}));
        assert_eq!(view(&log, A).pause, pause);
        assert_eq!(e.sessions[&A].pending.is_some(), pause.is_none());
        assert_eq!(log.requests().iter().filter(|v| v["type"] == "user").count(), 1);
    }
}

#[test]
fn claude_review_background_queue_recovers_after_hook_or_interrupt_with_and_without_echo() {
    use serde_json::{json, Value};
    for (echo, stop, hook) in [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (false, false, true), (true, false, true)] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        frame(&mut e, json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("question".into()));
        let first = serde_json::from_slice::<Value>(&log.lines()[0].1).unwrap();
        assert_eq!(first["message"]["content"], "question");
        frame(&mut e, json!({"type":"system","subtype":"init"}));
        if hook {
            frame(&mut e, json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit","exit_code":2}));
        }
        let mut result = json!({"type":"result","subtype":"success","result_index":0,"origin":{"kind":"task-notification","runId":"task"}});
        if echo {
            result["user_message_uuids"] = json!([first["uuid"]]);
        }
        if stop {
            e.command(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "t1".into() } });
            e.written(connection, None);
            result["terminal_reason"] = json!("aborted_streaming");
            result["is_error"] = json!(true);
        }
        frame(&mut e, result);
        advance(&mut e, 121000);
        assert!(e.sessions[&A].waiting.is_none());
        assert_eq!(sent(&e, A), if echo { Delivery::Accepted } else { Delivery::Unconfirmed });
        if stop || !echo {
            assert!(view(&log, A).pause.is_some());
            assert_eq!(view(&log, A).items.len(), 1);
            e.queue_action(A, "next".into(), QueueAction::Continue);
        }
        assert!(e.sessions[&A].pending.is_some());
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        let messages: Vec<_> = log.lines().iter().map(|(_, line)| serde_json::from_slice::<Value>(line).unwrap()).filter(|v| v["type"] == "user").collect();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["message"]["content"], "next");
        assert_ne!(messages[1]["uuid"], first["uuid"]);
        e.written(connection, Some("next".into()));
        frame(&mut e, json!({"type":"result","subtype":"success","result_index":1,"user_message_uuid":messages[1]["uuid"]}));
        assert!(e.sessions[&A].waiting.is_none() && e.sessions[&A].state.status().turn.is_none());
    }
}

#[test]
fn claude_review_late_replay_after_background_result_does_not_invent_an_active_turn() {
    use serde_json::{json, Value};
    let (mut e, log, connection) = claude_slash::start_claude();
    let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
    let session = match e.sessions[&A].spec().open {
        Open::New { wanted } | Open::Resume(wanted) => wanted,
        _ => panic!(),
    };
    begin(&mut e, A, "first", "initial");
    committed(&mut e, &log, A, "question");
    committed(&mut e, &log, A, "next");
    finish(&mut e, A, "first", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(connection, Some("question".into()));
    let request = log.requests().remove(0);
    frame(&mut e, json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}));
    frame(&mut e, json!({"type":"result","subtype":"success","origin":{"kind":"task-notification"}}));
    frame(&mut e, json!({"type":"user","uuid":request["uuid"],"isReplay":true,"session_id":session.as_str(),"message":request["message"]}));
    advance(&mut e, 5000);
    assert_eq!(sent(&e, A), Delivery::Accepted);
    assert!(e.sessions[&A].state.status().turn.is_none());
    assert!(e.sessions[&A].waiting.is_none());
    assert_eq!(log.lines().len(), 1);
    assert_eq!(view(&log, A).pause, Some(QueuePause::ChangedTurn));
    e.queue_action(A, "next".into(), QueueAction::Continue);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.requests()[1]["message"]["content"], "next");
}

#[test]
fn claude_review_hook_stop_and_enqueue_in_any_order_leave_the_next_prompt_sendable() {
    use serde_json::{json, Value};
    use Step::*;
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Hook,
        Stop,
        Enqueue,
    }
    for order in [[Hook, Stop, Enqueue], [Hook, Enqueue, Stop], [Stop, Enqueue, Hook], [Stop, Hook, Enqueue], [Enqueue, Hook, Stop], [Enqueue, Stop, Hook]] {
        for echo in [false, true] {
            let (mut e, log, connection) = claude_slash::start_claude();
            let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
            e.effect(Effect::Submit(submit(A)));
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            e.written(connection, Some("msg".into()));
            let first = serde_json::from_slice::<Value>(&log.lines()[0].1).unwrap();
            frame(&mut e, json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}));
            frame(&mut e, json!({"type":"system","subtype":"init"}));
            for step in order {
                match step {
                    Hook => frame(&mut e, json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit","exit_code":2})),
                    Stop => {
                        e.command(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "t1".into() } });
                        e.written(connection, None);
                    }
                    Enqueue => committed(&mut e, &log, A, "next"),
                }
            }
            let mut end = json!({"type":"result","terminal_reason":"aborted_tools","is_error":true,"origin":{"kind":"task-notification"}});
            if echo {
                end["user_message_uuid"] = first["uuid"].clone();
            }
            frame(&mut e, end);
            advance(&mut e, 121000);
            assert!(e.sessions[&A].waiting.is_none(), "{order:?} {echo}");
            assert_eq!(sent(&e, A), if echo { Delivery::Accepted } else { Delivery::Unconfirmed });
            assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
            e.queue_action(A, "next".into(), QueueAction::Continue);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            let lines = log.lines();
            assert_eq!(lines.len(), 3);
            assert_eq!(serde_json::from_slice::<Value>(&lines[2].1).unwrap()["message"]["content"], "next");
        }
    }
}

#[test]
fn claude_background_result_cannot_release_the_next_queued_message() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    begin(&mut e, A, "first", "initial");
    committed(&mut e, &log, A, "question");
    committed(&mut e, &log, A, "next");
    finish(&mut e, A, "first", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(conn, Some("question".into()));
    event(&mut e, A, AgentEvent::TurnStarted { turn: "auto".into(), origin: TurnOrigin::Unknown });
    event(&mut e, A, AgentEvent::BackgroundTurn { turn: "auto".into(), id: Some("worker".into()), pending: "question".into() });
    finish(&mut e, A, "auto", TurnOutcome::Completed);
    e.drive_queue(A);
    assert_eq!(sent(&e, A), Delivery::Sent);
    assert_eq!(log.lines().len(), 1);
    assert!(!view(&log, A).busy);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "user".into(), origin: TurnOrigin::Unknown });
    event(&mut e, A, AgentEvent::MessageAccepted { key: "question".into() });
    event(&mut e, A, AgentEvent::UserTurnConfirmed { turn: "user".into(), message: "question".into() });
    finish(&mut e, A, "user", TurnOutcome::Completed);
    assert_eq!(sent(&e, A), Delivery::Accepted);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 2);
}

#[test]
fn steer_from_queue_is_targeted_and_committed_before_dispatch() {
    for kind in [ProviderKind::Codex, ProviderKind::Claude] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, kind);
        begin(&mut e, A, "turn", "request");
        committed(&mut e, &log, A, "first");
        committed(&mut e, &log, A, "second");
        e.queue_action(A, "second".into(), QueueAction::Steer(ConnectionId::fresh(), "turn".into()));
        e.queue_action(A, "second".into(), QueueAction::Steer(connection, "prior".into()));
        assert!(!view(&log, A).busy);
        let steer = |e: &mut Engine| e.queue_action(A, "second".into(), QueueAction::Steer(connection, "turn".into()));
        steer(&mut e);
        assert!(log.lines().is_empty());
        if kind == ProviderKind::Claude {
            assert!(!view(&log, A).busy);
            assert_eq!(view(&log, A).items.len(), 2);
            continue;
        }
        assert!(view(&log, A).busy);
        steer(&mut e);
        let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
        ack(&mut e, ticket);
        ack(&mut e, ticket);
        steer(&mut e);
        assert_eq!(log.lines(), [(connection, b"steer".to_vec())]);
        assert_eq!(view(&log, A).items.len(), 1);
        assert_eq!(view(&log, A).items[0].message.as_str(), "first");
        assert!(matches!(e.sessions[&A].state.transcript().live().next().unwrap().body, Body::User { steering: true, .. }));
    }
}

#[test]
fn editing_holds_delivery_until_save_and_keeps_position() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    committed(&mut e, &log, A, "first");
    committed(&mut e, &log, A, "second");
    e.queue_action(A, "first".into(), QueueAction::Edit);
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    e.drive_queue(A);
    e.queue_action(A, "first".into(), QueueAction::Remove);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    e.queue_action(A, "first".into(), QueueAction::Finish(Some(("changed".into(), 7))));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Finish { .. }), .. }))));
    assert_eq!(view(&log, A).items[0].draft.text, "changed");
    assert_eq!(view(&log, A).items[1].message.as_str(), "second");
    assert!(view(&log, A).busy);
    assert!(log.lines().is_empty());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn changed_fast_or_full_access_pauses_automatic_queue_delivery() {
    for settings in [ProviderSettings { fast: true, ..Default::default() }, ProviderSettings { permissions: syntra_core::command::PermissionMode::Full, ..Default::default() }] {
        let (mut e, log) = engine();
        start(&mut e, &log, A, ProviderKind::Codex);
        begin(&mut e, A, "turn", "user");
        committed(&mut e, &log, A, "queued");
        event(&mut e, A, AgentEvent::SettingsApplied(settings));
        finish(&mut e, A, "turn", TurnOutcome::Completed);
        assert_eq!(view(&log, A).pause, Some(QueuePause::Settings));
        assert!(log.lines().is_empty());
    }
}

#[test]
fn ack_order_and_exactly_one_send_in_each_chat() {
    let (mut e, log) = engine();
    let mut tickets = Vec::new();
    for id in [A, B] {
        start(&mut e, &log, id, ProviderKind::Codex);
        begin(&mut e, id, "turn", "request");
        let ticket = enqueue(&mut e, &log, id, "first");
        assert!(view(&log, id).items.is_empty());
        finish(&mut e, id, "turn", TurnOutcome::Completed);
        assert!(log.commands.lock().unwrap().is_empty());
        ack(&mut e, ticket);
        ack(&mut e, ticket);
        tickets.push(log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id)));
    }
    assert!(log.lines().is_empty());
    for ticket in tickets.into_iter().rev() {
        ack(&mut e, ticket);
        ack(&mut e, ticket);
    }
    let conn = e.sessions[&A].connection().unwrap();
    e.written(conn, Some("first".into()));
    e.written(conn, Some("first".into()));
    for id in [B, A] {
        begin(&mut e, id, "second", "first");
        committed(&mut e, &log, id, "next");
        committed(&mut e, &log, id, "last");
        finish(&mut e, id, "turn", TurnOutcome::Completed);
        assert_eq!(view(&log, id).items.len(), 2);
        finish(&mut e, id, "second", TurnOutcome::Completed);
        let t = log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id));
        ack(&mut e, t);
        ack(&mut e, t);
        e.written(conn, Some("next".into()));
        begin(&mut e, id, "third", "next");
        finish(&mut e, id, "third", TurnOutcome::Completed);
        let t = log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id));
        ack(&mut e, t);
        e.written(conn, Some("last".into()));
        assert!(view(&log, id).items.is_empty());
        let commands = log.commands.lock().unwrap();
        let delivered: Vec<_> = commands
            .iter()
            .filter(|(s, _)| *s == id)
            .map(|(_, cmd)| match cmd {
                AgentCommand::Send { message, .. } => message.as_str(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(delivered, ["first", "next", "last"]);
    }
    assert_eq!(log.lines().len(), 6);
}

#[test]
fn every_abnormal_end_latches_a_pause() {
    for reason in [QueuePause::Stop, QueuePause::Error, QueuePause::Rejected, QueuePause::Settings, QueuePause::Connection, QueuePause::Approval, QueuePause::Archive] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, ProviderKind::Claude);
        begin(&mut e, A, "turn", "request");
        committed(&mut e, &log, A, "one");
        let mut outcome = TurnOutcome::Completed;
        match reason {
            QueuePause::Stop => e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::Interrupt { turn: "turn".into() } }),
            QueuePause::Error => outcome = TurnOutcome::Failed { message: "failed".into() },
            QueuePause::Rejected => event(&mut e, A, AgentEvent::CommandRejected { message: Some("request".into()), reason: RejectReason::Refused, detail: None }),
            QueuePause::Settings => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ProviderSettings { model: Some("changed".into()), ..Default::default() }) }),
            QueuePause::Connection => exit(&mut e, conn),
            QueuePause::Approval => event(&mut e, A, AgentEvent::ApprovalRequested(question(conn))),
            QueuePause::Archive => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Archived(true) }),
            _ => panic!(),
        }
        if reason != QueuePause::Connection {
            finish(&mut e, A, "turn", outcome);
        }
        assert_eq!(view(&log, A).pause, Some(reason));
        assert_eq!(view(&log, A).items.len(), 1);
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    }
}

#[test]
fn validating_target_journals_before_wait_and_never_resumes_by_itself() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.root.target = Target::wsl("guid", "distro", "user");
    let target = m.root.target.clone();
    e.open(m, Open::New { wanted: "ignored".into() });
    e.effect(Effect::Submit(submit(A)));
    assert!(e.queues[&A].validating());
    let ticket = log.ticket(|w| matches!(w,Write::Save(Effect::EditSession{session:A,edit:SessionEdit::Queue(QueueEdit::Add(item))}) if item.draft.text=="hello"));
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SubmissionResult { stored: true, .. })));
    ack(&mut e, ticket);
    let generation = e.hosts[&target].generation;
    e.lost(generation, DisconnectReason::TargetLost, "lost".into());
    assert_eq!(view(&log, A).pause, Some(QueuePause::Connection));
    assert!(log.lines().is_empty());
    assert_eq!(view(&log, A).items[0].draft.text, "hello");
}

#[test]
fn failed_commit_preserves_queue_and_never_publishes_a_phantom_message() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    committed(&mut e, &log, A, "one");
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
    assert_eq!(view(&log, A).pause, Some(QueuePause::Storage));
    assert_eq!(view(&log, A).items.len(), 1);
    assert!(log.lines().is_empty());
    assert!(!log
        .ui
        .lock()
        .unwrap()
        .iter()
        .any(|u| matches!(u,Update::Session(b) if b.changes.iter().any(|c|matches!(c,syntra_core::session::Change::Block{patch:syntra_core::transcript::Patch::Put{block,..},..} if matches!(&block.body,Body::User{key,..} if key.as_str()=="one"))))));
}

#[test]
fn limit_refusal_leaves_the_queue_unchanged() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    for i in 0..32 {
        committed(&mut e, &log, A, &format!("item-{i}"));
    }
    let item = Arc::new(QueueItem { message: "overflow".into(), draft: Draft { text: "refused".into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during: Some((conn, "turn".into())) });
    assert_eq!(view(&log, A).items.len(), 32);
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u,Update::SubmissionResult{stored:false,message,..} if message.as_str()=="overflow")));
    assert!(updates.iter().any(|u| matches!(u,Update::Failure{message,..} if message.contains("32"))));
}

fn queued_turn() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "user");
    committed(&mut e, &log, A, "queued");
    (e, log, conn)
}

#[test]
fn rejected_steer_pauses_the_rest_without_retry() {
    let (mut e, log, conn) = queued_turn();
    committed(&mut e, &log, A, "later");
    e.queue_action(A, "queued".into(), QueueAction::Steer(conn, "turn".into()));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(conn, Some("queued".into()));
    event(&mut e, A, AgentEvent::CommandRejected { message: Some("queued".into()), reason: RejectReason::Refused, detail: None });
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Rejected));
    assert_eq!(sent(&e, A), Delivery::Rejected);
    assert_eq!(view(&log, A).items.len(), 1);
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn steer_does_not_cross_a_turn_boundary_during_commit() {
    for approval in [true, false] {
        let (mut e, log, conn) = queued_turn();
        e.queue_action(A, "queued".into(), QueueAction::Steer(conn, "turn".into()));
        if approval {
            event(&mut e, A, AgentEvent::ApprovalRequested(question(conn)));
        } else {
            finish(&mut e, A, "turn", TurnOutcome::Completed);
        }
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        assert_eq!(sent(&e, A), Delivery::Rejected);
        assert!(log.lines().is_empty());
    }
}

fn worker_turn(e: &mut Engine) {
    event(e, A, AgentEvent::TurnStarted { turn: "automatic".into(), origin: TurnOrigin::Worker { id: "worker".into() } });
    finish(e, A, "automatic", TurnOutcome::Completed);
}

#[test]
fn review_project_archive_pauses_its_chats() {
    let (mut e, log, _) = queued_turn();
    let project = syntra_core::records::Project { id: ProjectId(1), archived: true, name: "test".into(), workspaces: vec![], collapsed: false, order: 0, icon_revision: 0, has_icon: false };
    e.effect(Effect::SaveProject(project));
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Archive));
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
}

#[test]
fn review_disabling_and_reenabling_provider_requires_continue() {
    let (mut e, log, _) = queued_turn();
    let settings = e.settings.clone();
    e.effect(Effect::SaveSettings(Box::new(Settings { codex: false, ..settings.clone() })));
    e.effect(Effect::SaveSettings(Box::new(settings)));
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Settings));
}

#[test]
fn review_answered_question_at_completed_turn_does_not_stall_queue() {
    let (mut e, log, conn) = queued_turn();
    let request = question(conn);
    let id = request.id;
    event(&mut e, A, AgentEvent::ApprovalRequested(request));
    e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::ResolveApproval { id, option: "allow".into(), answers: Answers::default(), note: None } });
    assert!(e.sessions[&A].state.status().approvals[0].answered);
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    assert!(e.sessions[&A].state.status().approvals.is_empty());
    assert_eq!(view(&log, A).pause, None);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn review_worker_turn_between_commit_request_and_ack() {
    let (mut e, log, _) = queued_turn();
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    worker_turn(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert!(log.lines().is_empty());
    assert_eq!(sent(&e, A), Delivery::Rejected);
}

#[test]
fn review_direct_send_does_not_cross_autonomous_turn() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.effect(Effect::Submit(submit(A)));
    worker_turn(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert!(log.lines().is_empty());
    assert_eq!(sent(&e, A), Delivery::Rejected);
}

fn delayed_line() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log, conn) = queued_turn();
    let mut out = Outbox::default();
    out.write(Some(A), b"previous".to_vec());
    e.route(conn, out);
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 1);
    assert_eq!(sent(&e, A), Delivery::Queued);
    (e, log, conn)
}

#[test]
fn review_unwritten_line_does_not_cross_autonomous_turn() {
    let (mut e, log, conn) = delayed_line();
    worker_turn(&mut e);
    e.written(conn, None);
    assert_eq!(log.lines().len(), 1);
    assert_eq!(sent(&e, A), Delivery::Rejected);
}

#[test]
fn review_unwritten_line_invalidated_by_settings() {
    let (mut e, log, conn) = delayed_line();
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ProviderSettings { model: Some("other".into()), ..Default::default() }) });
    e.written(conn, None);
    assert_eq!(log.lines().len(), 1);
    assert_eq!(sent(&e, A), Delivery::Rejected);
}

#[test]
fn review_archive_ack_cannot_roll_back_newer_choice() {
    let (mut e, log, _) = queued_turn();
    let old = e.sessions[&A].meta.clone();
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Pinned(true) });
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Pinned(_), .. })));
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Archived(true) });
    let wanted = ProviderSettings { model: Some("other".into()), ..Default::default() };
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(wanted.clone()) });
    e.ack(Ack { ticket, result: Ok(vec![Update::SessionMeta(SessionMeta { pinned: true, ..old })]) });
    assert_eq!(e.sessions[&A].meta.settings, wanted);
    assert!(e.sessions[&A].meta.archived);
}

#[test]
fn review_codex_start_notification_before_rpc_response() {
    for (accepted, late) in [("next", false), ("other", false), ("next", true), ("other", true)] {
        let (mut e, log, connection) = shared_codex();
        begin(&mut e, A, "turn", "user");
        committed(&mut e, &log, A, "head");
        committed(&mut e, &log, A, "tail");
        finish(&mut e, A, "turn", TurnOutcome::Completed);
        let first = log.ticket(|w| matches!(w, Write::Submit { .. }));
        ack(&mut e, first);
        let rpc: serde_json::Value = serde_json::from_slice(&log.lines()[0].1).unwrap();
        assert_eq!(rpc["method"], "turn/start");
        e.written(connection, Some("head".into()));
        let mut events = [
            serde_json::json!({"method":"turn/started","params":{"threadId":"thread-1","turn":{"id":"next","status":"inProgress"}}}),
            serde_json::json!({"id":rpc["id"],"result":{"turn":{"id":accepted}}}),
            serde_json::json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"next","status":"completed"}}}),
        ];
        if late {
            events.swap(1, 2);
        }
        for value in events {
            e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
        }
        let last = log.ticket(|w| matches!(w, Write::Submit { .. }));
        assert_eq!(last != first, accepted == "next", "accepted={accepted} late={late}");
    }
}

#[test]
fn review_stop_cancels_pending_steer() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "user");
    e.effect(Effect::Submit(Submission { steer: Some((connection, "turn".into())), ..submit(A) }));
    e.command(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(connection, None);
    assert_eq!(log.lines(), vec![(connection, b"stop".to_vec())]);
}

#[test]
fn review_queue_storage_failure_and_delete_never_send() {
    for delete in [false, true] {
        let (mut e, log) = engine();
        start(&mut e, &log, A, ProviderKind::Codex);
        begin(&mut e, A, "turn", "user");
        let ticket = enqueue(&mut e, &log, A, "queued");
        if delete {
            e.effect(Effect::DeleteSession { session: A });
            ack(&mut e, ticket);
            assert!(log.lines().is_empty());
            ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::DeleteSession { session: A }))));
        } else {
            e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
            finish(&mut e, A, "turn", TurnOutcome::Completed);
            assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SubmissionResult { session: A, stored: false, .. })));
        }
        assert!(!e.queues.contains_key(&A));
        assert!(log.lines().is_empty());
    }
}

#[test]
fn closing_saves_the_correct_draft_on_either_side_of_receipt() {
    for taking in [false, true] {
        for success in [false, true] {
            for close_first in [false, true] {
                let (mut e, log) = engine();
                start(&mut e, &log, A, ProviderKind::Codex);
                begin(&mut e, A, "turn", "user");
                let mut ticket = enqueue(&mut e, &log, A, "queued");
                if taking {
                    ack(&mut e, ticket);
                    e.effect(Effect::Queue { session: A, message: "queued".into(), action: QueueAction::Take(2) });
                    ticket = log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Take { .. }), .. })));
                }
                let original = if taking { "new" } else { "queuednew" };
                let recorded = if taking { "queued\nnew" } else { "new" };
                let fallback = Draft { text: original.into(), revision: 2, ..Default::default() };
                let stored = Draft { text: recorded.into(), revision: if taking { 3 } else { 2 }, ..Default::default() };
                let operation = if taking { DraftOperation::Take("queued".into()) } else { DraftOperation::Submit("queued".into()) };
                let result = if success { Ok(vec![]) } else { Err(Error::Service("disk full".into())) };
                let close = |e: &mut Engine| {
                    e.effect(Effect::SavePendingDraft { session: A, operation, stored, fallback });
                    e.shutdown();
                    e.lost_all();
                    e.tick();
                };
                if close_first {
                    close(&mut e);
                    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Flush)));
                    e.ack(Ack { ticket, result });
                } else {
                    e.ack(Ack { ticket, result });
                    close(&mut e);
                }
                let writes = log.store.lock().unwrap();
                let (at, saved) = writes
                    .iter()
                    .find_map(|(t, w)| match w {
                        Write::Save(Effect::SaveDraft { draft, .. }) => Some((*t, draft)),
                        _ => None,
                    })
                    .unwrap();
                assert!(saved.queued.is_empty());
                assert_eq!(saved.text, if success { recorded } else { original });
                assert!(writes.iter().any(|(t, w)| *t > at && matches!(w, Write::Flush)));
                assert!(log.lines().is_empty());
            }
        }
    }
}

fn pending_text(session: SessionId, message: &str, text: &str, revision: u64) -> Effect {
    let stored = Draft { text: text.into(), revision, ..Default::default() };
    let fallback = Draft { text: format!("{message}{text}"), revision, ..Default::default() };
    Effect::SavePendingDraft { session, operation: DraftOperation::Submit(message.into()), stored, fallback }
}

#[test]
fn restored_queue_never_replaces_composer_or_leaks_into_draft_write() {
    let log = Arc::new(Log::default());
    let mut startup = Startup::default();
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), revision: 1, ..Default::default() } });
    let draft = Draft { text: "composer".into(), queued: vec![item.clone()], revision: 2, ..Default::default() };
    startup.snapshot.sessions.push(syntra_ui::effect::StoredSession { meta: meta(A, ProviderKind::Codex), revision: 3, blocks: 1, workers: Default::default(), draft: draft.clone(), view: Default::default() });
    let mut e = Engine::new(startup, ports(&log), work::Pool::new(log.clone()).unwrap(), Arc::default());
    assert!(matches!(log.ui.lock().unwrap().first(), Some(Update::Loaded(s)) if s.sessions[0].draft.queued.is_empty() && s.sessions[0].draft.text == "composer"));
    e.effect(Effect::SaveDraft { session: A, draft });
    assert!(matches!(&log.store.lock().unwrap()[0].1, Write::Save(Effect::SaveDraft { draft, .. }) if draft.queued.is_empty() && draft.text == "composer"));
    assert_eq!(view(&log, A).pause, Some(QueuePause::Restart));
    assert_eq!(view(&log, A).items, [item]);
    assert!(log.lines().is_empty());
}

#[test]
fn sqlite_restart_preserves_both_editors_when_closed_before_add_and_take_receipts() {
    use syntra_store::{Project, Store, Workspace};

    let folder = std::env::temp_dir().join(format!("syntra-draft-{}-{}", std::process::id(), SessionId::fresh().0));
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("history.db");
    let db = Arc::new(Store::open(&path).unwrap());
    let workspace = Workspace { id: WorkspaceId(1), root: meta(A, ProviderKind::Codex).root };
    let project = Project { id: ProjectId(1), archived: false, name: "test".into(), workspaces: vec![workspace], collapsed: false, order: 0, icon_revision: 0, has_icon: false };
    db.create_project(project.clone()).unwrap().wait().unwrap();
    let (mut e, log) = engine();
    let (send, receive) = bounded(16);
    e.ports.store = Box::new(crate::library::Library::new(db, &[project], send).unwrap());
    let receipt = || receive.recv_timeout(Duration::from_secs(5)).unwrap();
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), revision: 1, ..Default::default() } });
    for session in [B, A] {
        open(&mut e, session, ProviderKind::Codex);
        e.effect(Effect::Enqueue { session, item: item.clone(), during: None });
    }
    e.ack(receipt());
    e.ack(receipt());
    e.effect(pending_text(A, "one", "next", 2));
    e.effect(Effect::Queue { session: B, message: "one".into(), action: QueueAction::Take(2) });
    let stored = Draft { text: "queued\nnew".into(), revision: 3, ..Default::default() };
    let fallback = Draft { text: "new".into(), revision: 2, ..Default::default() };
    e.effect(Effect::SavePendingDraft { session: B, operation: DraftOperation::Take("one".into()), stored: stored.clone(), fallback });
    e.shutdown();
    e.tick();
    while !e.storage.done {
        e.ack(receipt());
    }
    assert!(e.report.store_flushed);
    assert!(log.lines().is_empty());
    drop(e);
    let db = Store::open(&path).unwrap();
    let first = db.load(A).unwrap().wait().unwrap().draft;
    assert_eq!(first.text, "next");
    assert_eq!(first.queued, [item]);
    assert_eq!(db.load(B).unwrap().wait().unwrap().draft, stored);
    drop(db);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn direct_submission_and_queue_share_no_drafts_and_flush_once() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    e.effect(Effect::Submit(submit(A)));
    let direct = log.ticket(|w| matches!(w, Write::Submit { .. }));
    begin(&mut e, B, "turn", "user");
    let queued = enqueue(&mut e, &log, B, "msg");
    e.effect(pending_text(A, "msg", "early", 6));
    e.effect(pending_text(B, "msg", "beta", 2));
    e.effect(pending_text(A, "msg", "latest", 7));
    e.shutdown();
    e.lost_all();
    e.tick();
    e.ack(Ack { ticket: queued, result: Err(Error::Busy) });
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Flush)));
    ack(&mut e, direct);
    ack(&mut e, queued);
    let writes = log.store.lock().unwrap();
    let drafts = writes
        .iter()
        .filter_map(|(_, w)| match w {
            Write::Save(Effect::SaveDraft { session, draft }) if draft.revision != 5 => Some((*session, draft.text.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(drafts, [(B, "msgbeta"), (A, "latest")]);
    assert!(matches!(writes.last(), Some((_, Write::Flush))));
    assert_eq!(writes.iter().filter(|(_, w)| matches!(w, Write::Flush)).count(), 1);
    assert!(log.lines().is_empty());
}

#[test]
fn deleting_with_pending_draft_releases_flush_and_discards_late_text() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "user");
    let ticket = enqueue(&mut e, &log, A, "queued");
    e.effect(pending_text(A, "queued", "before", 2));
    e.effect(Effect::DeleteSession { session: A });
    e.effect(pending_text(A, "queued", "after", 3));
    e.shutdown();
    e.lost_all();
    e.tick();
    ack(&mut e, ticket);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Flush)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::DeleteSession { session: A }))));
    let flush = log.ticket(|w| matches!(w, Write::Flush));
    ack(&mut e, flush);
    assert!(e.report.store_flushed);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Save(Effect::SaveDraft { .. } | Effect::SavePendingDraft { .. }))));
    assert!(!e.queues.contains_key(&A));
}

#[test]
fn closing_without_a_draft_still_observes_failed_deletion() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Codex);
    e.effect(Effect::DeleteSession { session: A });
    e.shutdown();
    e.tick();
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Flush)));
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::DeleteSession { session: A })));
    e.ack(Ack { ticket, result: Err(Error::Busy) });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
    assert!(e.storage.done);
    assert!(!e.report.store_flushed);
}

#[test]
fn failed_delete_restores_paused_queue_and_preserves_input_before_flush() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    start(&mut e, &log, B, ProviderKind::Codex);
    begin(&mut e, A, "turn", "user");
    let ticket = enqueue(&mut e, &log, A, "queued");
    e.effect(pending_text(A, "queued", "keep", 2));
    e.effect(Effect::DeleteSession { session: A });
    let delete = log.ticket(|w| matches!(w, Write::Save(Effect::DeleteSession { session: A })));
    open(&mut e, A, ProviderKind::Codex);
    e.effect(Effect::Queue { session: A, message: "queued".into(), action: QueueAction::Continue });
    e.effect(Effect::DeleteSession { session: A });
    assert!(!e.sessions.contains_key(&A));
    assert_eq!(e.sessions[&B].connection(), Some(conn));
    e.shutdown();
    e.lost_all();
    e.tick();
    ack(&mut e, ticket);
    e.ack(Ack { ticket: delete, result: Err(Error::Service("SQLite abort".into())) });
    ack(&mut e, delete);
    let saved = log.ticket(|w| matches!(w, Write::Save(Effect::SaveDraft { session: A, draft }) if draft.text == "keep"));
    let flush = log.ticket(|w| matches!(w, Write::Flush));
    assert!(saved < flush);
    ack(&mut e, saved);
    ack(&mut e, flush);
    assert!(!e.report.store_flushed);
    assert!(e.saved.contains_key(&A));
    assert_eq!(view(&log, A).items[0].draft.text, "queued");
    assert_eq!(view(&log, A).pause, Some(QueuePause::Connection));
    assert!(log.lines().is_empty());
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u, Update::Failure { session: Some(A), message } if message.contains("SQLite abort"))));
    assert!(updates.iter().any(|u| matches!(u, Update::DeleteResult { session: A, deleted: false })));
    assert!(!updates.iter().any(|u| matches!(u, Update::DeleteResult { session: A, deleted: true })));
}

#[test]
fn refused_delete_allows_reopening_only_by_explicit_action() {
    struct RejectDelete;
    impl StorePort for RejectDelete {
        fn send(&mut self, _: u64, write: Write) -> Result<()> {
            if matches!(write, Write::Save(Effect::DeleteSession { .. })) {
                Err(Error::Busy)
            } else {
                Ok(())
            }
        }
    }
    let (mut e, log, _) = queued_turn();
    let original = e.sessions[&A].meta.clone();
    e.ports.store = Box::new(RejectDelete);
    e.effect(Effect::DeleteSession { session: A });
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::DeleteResult { session: A, deleted: false })));
    assert!(!e.sessions.contains_key(&A));
    open(&mut e, A, ProviderKind::Codex);
    assert_eq!(e.sessions[&A].meta, original);
    assert_eq!(e.sessions[&A].connection(), None);
    assert!(log.lines().is_empty());
}

#[test]
fn failed_draft_prevents_positive_flush_report() {
    let (mut e, log) = engine();
    e.effect(Effect::SaveDraft { session: A, draft: Draft::default() });
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::SaveDraft { .. })));
    e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
    e.shutdown();
    e.tick();
    ack(&mut e, log.ticket(|w| matches!(w, Write::Flush)));
    assert!(!e.report.store_flushed);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { session: Some(A), .. })));
}

#[test]
fn take_reports_the_rejected_message_when_busy_missing_or_not_saved() {
    let (mut e, log, _) = queued_turn();
    let take = |e: &mut Engine, msg: &str| e.effect(Effect::Queue { session: A, message: msg.into(), action: QueueAction::Take(2) });
    take(&mut e, "missing");
    let busy = enqueue(&mut e, &log, A, "second");
    take(&mut e, "queued");
    ack(&mut e, busy);
    take(&mut e, "second");
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Take { .. }), .. })));
    e.ack(Ack { ticket, result: Err(Error::Busy) });
    let updates = log.ui.lock().unwrap();
    let failed = updates
        .iter()
        .filter_map(|u| match u {
            Update::SubmissionResult { session: A, stored: false, message } => Some(message.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(failed, ["missing", "queued", "second"]);
}

#[test]
fn worker_scoped_completion_cannot_drain_a_foreground_worker_turn() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "automatic".into(), origin: TurnOrigin::Worker { id: "worker".into() } });
    committed(&mut e, &log, A, "one");
    let mut out = Outbox::default();
    out.emit(A, Scope::Worker("child".into()), AgentEvent::TurnStarted { turn: "automatic".into(), origin: TurnOrigin::Unknown });
    out.emit(A, Scope::Worker("child".into()), AgentEvent::TurnEnded { turn: "automatic".into(), outcome: TurnOutcome::Completed });
    e.route(conn, out);
    assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    finish(&mut e, A, "automatic", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn review_failed_submit_never_reappears_after_disconnect_is_published() {
    let (mut e, log, _) = queued_turn();
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
    e.publish(true);
    assert_eq!(view(&log, A).items.len(), 1);
    let updates = log.ui.lock().unwrap();
    let phantom = updates
        .iter()
        .any(|u| matches!(u, Update::Session(b) if b.changes.iter().any(|change| matches!(change,syntra_core::session::Change::Block{patch:syntra_core::transcript::Patch::Put{block,..},..} if matches!(&block.body,Body::User{key,..} if key.as_str()=="queued")))));
    assert!(!phantom);
}

#[test]
fn earlier_settings_failure_cannot_undo_newer_saved_effort() {
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Codex);
    let edit = |e: &mut Engine, level: &str| {
        let settings = ProviderSettings { effort: Some(level.into()), ..Default::default() };
        e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(settings) });
        log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Settings(_), .. })))
    };
    let old = edit(&mut e, "low");
    let new = edit(&mut e, "high");
    ack(&mut e, new);
    e.ack(Ack { ticket: old, result: Err(Error::Busy) });
    assert_eq!(e.sessions[&A].meta.settings.effort.as_deref(), Some("high"));
    let failed = edit(&mut e, "low");
    e.ack(Ack { ticket: failed, result: Err(Error::Busy) });
    assert_eq!(e.sessions[&A].meta.settings.effort.as_deref(), Some("high"));
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::SettingsSaved{session:A,settled:Some(s),success:false} if s.effort.as_deref()==Some("high"))));
}

#[test]
fn active_clear_waits_for_claude_write_but_does_not_require_a_result_uuid() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    e.effect(Effect::Submit(submit(A)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    event(&mut e, A, AgentEvent::TurnStarted { turn: "live".into(), origin: TurnOrigin::Unknown });
    e.publish(true);
    let revision = e.sessions[&A].published;
    let clear = || Effect::ClearSession { session: A, connection: Some(conn), turn: Some("live".into()), revision };
    e.effect(clear());
    assert!(e.sessions.contains_key(&A));
    e.written(conn, Some("msg".into()));
    assert_eq!(sent(&e, A), Delivery::Sent);
    e.effect(clear());
    assert!(!e.sessions.contains_key(&A));
    assert!(e.storage.clearing(A));
}

#[test]
fn clear_stops_only_the_confirmed_turn_and_rejects_late_events() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    let sibling = start(&mut e, &log, B, ProviderKind::Codex);
    begin(&mut e, A, "live", "first");
    begin(&mut e, B, "other", "second");
    e.publish(true);
    let revision = e.sessions[&A].published;
    let clear = |turn: &str| Effect::ClearSession { session: A, connection: Some(conn), turn: Some(turn.into()), revision };
    e.effect(clear("stale"));
    assert!(e.sessions[&A].during(&"live".into()));
    assert!(log.lines().is_empty());
    event(&mut e, A, AgentEvent::TextFinished { key: "delta".into(), text: "still streaming".into() });
    e.effect(clear("live"));
    e.effect(clear("live"));
    assert_eq!(log.lines(), [(conn, b"stop".to_vec())]);
    assert!(e.sessions[&B].during(&"other".into()));
    assert_eq!(e.sessions[&B].connection(), Some(sibling));
    assert!(!e.sessions.contains_key(&A));
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::ClearSession { session: A, .. })));
    ack(&mut e, ticket);
    let mut stale = Outbox::default();
    stale.emit(A, Scope::Foreground, AgentEvent::TextFinished { key: "late".into(), text: "ignore".into() });
    e.route(conn, stale);
    assert!(e.saved[&A].0.external_id.is_none());
    assert_eq!(e.saved[&A].1.next_block, 0);
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::ClearResult { session: A, revision: Some(_), .. })).count(), 1);
}

#[test]
fn feedback25_clear_refuses_stale_or_queued_sessions_and_drops_old_remote_binding_only_on_success() {
    for success in [false, true] {
        let (mut e, log) = engine();
        let mut old = meta(A, ProviderKind::Codex);
        old.external_id = Some("old-session".into());
        e.saved.insert(A, (old.clone(), Resume { through: 9, next_block: 4, ..Default::default() }));
        let clear = || Effect::ClearSession { session: A, turn: None, connection: None, revision: 9 };
        e.queues.insert(A, super::super::queue::Queue::restored(vec![Arc::new(QueueItem { message: "queued".into(), draft: Default::default() })]));
        e.effect(clear());
        assert!(!e.storage.clearing(A));
        e.queues.remove(&A);
        e.effect(Effect::ClearSession { session: A, turn: None, connection: Some(ConnectionId(55)), revision: 9 });
        assert!(!e.storage.clearing(A));
        e.effect(clear());
        assert!(e.storage.clearing(A));
        e.effect(clear());
        let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::ClearSession { session: A, revision: 9, .. })));
        e.ack(Ack { ticket, result: if success { Ok(vec![]) } else { Err(Error::Closed) } });
        assert!(!e.storage.clearing(A));
        if success {
            e.effect(Effect::OpenSession { meta: old.clone(), open: Open::Resume("old-session".into()) });
            assert!(!e.sessions.contains_key(&A));
        }
        e.effect(Effect::OpenSession { meta: old, open: Open::New { wanted: "next".into() } });
        assert_eq!(matches!(e.sessions[&A].open, Open::New { .. }), success);
        assert_eq!(e.sessions[&A].state.transcript().len(), if success { 0 } else { 4 });
        assert_eq!(e.sessions[&A].published, if success { 10 } else { 9 });
        assert!(log.lines().is_empty());
    }
}
