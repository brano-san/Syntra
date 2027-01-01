use super::*;
use syntra_core::command::PermissionMode;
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
    let item = Arc::new(QueueItem { answers: None, message: name.into(), draft: Draft { revision: 1, text: name.into(), ..Default::default() } });
    let s = &e.sessions[&id];
    e.effect(Effect::Enqueue { session: id, item, during: Some((s.connection().unwrap(), s.state.status().turn.as_ref().unwrap().id.clone())), settings: s.meta.settings.clone() });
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
        assert_eq!(view(&log, A).pause, after_background.then_some(QueuePause::Stop));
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
fn stop_pressed_before_the_turn_is_confirmed_stops_exactly_that_turn() {
    use serde_json::{json, Value};
    for expired in [false, true] {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        let stop = || Effect::StopDeliveryWait { session: A, connection, message: "question".into() };
        let session = e.sessions[&A].meta.external_id.clone().unwrap();
        let interrupts = || log.requests().iter().filter(|v| v["request"]["subtype"] == "interrupt").count();
        begin(&mut e, A, "first", "initial");
        committed(&mut e, &log, A, "question");
        committed(&mut e, &log, A, "next");
        finish(&mut e, A, "first", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("question".into()));
        let uuid = log.requests()[0]["uuid"].clone();
        if expired {
            e.effect(stop());
            assert_eq!(sent(&e, A), Delivery::Unconfirmed);
        }
        frame(&mut e, json!({"type":"system","subtype":"init"}));
        if !expired {
            e.effect(stop());
        }
        assert_eq!(interrupts(), 0);
        frame(&mut e, json!({"type":"user","isReplay":true,"uuid":uuid,"session_id":session.as_str(),"message":{"role":"user","content":"question"}}));
        assert!(e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
        assert_eq!(interrupts(), 1);
        e.effect(stop());
        assert_eq!(interrupts(), 1);
        frame(&mut e, json!({"type":"result","subtype":"error_during_execution","terminal_reason":"aborted_streaming","user_message_uuid":uuid}));
        assert!(e.sessions[&A].state.status().turn.is_none());
        assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
        assert_eq!(log.requests().iter().filter(|v| v["type"] == "user").count(), 1);
    }
}

struct LiveClaude {
    engine: Engine,
    log: Arc<Log>,
    connection: ConnectionId,
}

impl LiveClaude {
    fn new() -> Self {
        let (engine, log, connection) = claude_slash::start_claude();
        Self { engine, log, connection }
    }

    fn frame(&mut self, value: serde_json::Value) {
        self.engine.host_event(HostEvent::Line { connection: self.connection, bytes: serde_json::to_vec(&value).unwrap() });
    }

    fn write(&mut self, message: &str) -> serde_json::Value {
        self.engine.effect(Effect::Submit(Submission { message: message.into(), text: message.into(), ..submit(A) }));
        ack(&mut self.engine, self.log.ticket(|w| matches!(w, Write::Submit { .. })));
        self.engine.written(self.connection, Some(message.into()));
        finish_other_writes(&mut self.engine, self.connection);
        self.log.requests().iter().rfind(|v| v["type"] == "user" && v["message"]["content"] == message).unwrap()["uuid"].clone()
    }

    fn stop(&mut self, message: &str) {
        self.engine.effect(Effect::StopDeliveryWait { session: A, connection: self.connection, message: message.into() });
    }

    fn replay(&mut self, uuid: &serde_json::Value) {
        let session = self.engine.sessions[&A].meta.external_id.clone().unwrap();
        self.frame(serde_json::json!({"type":"user","isReplay":true,"uuid":uuid,"session_id":session.as_str(),"message":{"role":"user"}}));
    }

    fn answer(&mut self, id: &str, uuid: &serde_json::Value) {
        self.frame(serde_json::json!({"type":"assistant","message":{"id":id,"content":[{"type":"text","text":id}]},"user_message_uuid":uuid}));
    }

    fn result(&mut self, uuid: &serde_json::Value, index: usize, stopped: bool) {
        let mut result = serde_json::json!({"type":"result","subtype":"success","result_index":index,"user_message_uuid":uuid});
        if stopped {
            result["terminal_reason"] = "aborted_streaming".into();
        }
        self.frame(result);
        finish_other_writes(&mut self.engine, self.connection);
    }

    fn interrupts(&self) -> usize {
        self.log.requests().iter().filter(|v| v["request"]["subtype"] == "interrupt").count()
    }

    fn interrupting(&self) -> Option<bool> {
        self.engine.sessions[&A].state.status().turn.as_ref().map(|t| t.interrupting)
    }
}

#[test]
fn stop_never_reaches_a_turn_that_answers_another_message() {
    let mut d = LiveClaude::new();
    let first = d.write("first");
    advance(&mut d.engine, 31_000);
    let deadline = d.engine.processes[&d.connection].adapter.response_deadline().unwrap();
    d.engine.call(d.connection, |a, out| a.expire_response(deadline, out));
    assert_eq!(sent(&d.engine, A), Delivery::Unconfirmed);
    let second = d.write("second");
    d.answer("one", &first);
    d.stop("second");
    d.replay(&second);
    assert_eq!(d.interrupting(), Some(false));
    assert_eq!(d.interrupts(), 0);
    d.result(&first, 0, false);
    assert_eq!(d.interrupts(), 0);
    d.answer("two", &second);
    assert_eq!(d.interrupting(), Some(true));
    finish_other_writes(&mut d.engine, d.connection);
    assert_eq!(d.interrupts(), 1);
    d.result(&second, 1, true);
    assert_eq!(d.interrupting(), None);
    assert_eq!(prompts(&d.log), ["first", "second"]);
}

#[test]
fn every_stopped_message_stops_its_own_late_turn() {
    for reverse in [false, true] {
        let mut d = LiveClaude::new();
        let first = d.write("first");
        d.stop("first");
        assert_eq!(sent(&d.engine, A), Delivery::Unconfirmed);
        let second = d.write("second");
        d.stop("second");
        d.stop("second");
        let third = d.write("third");
        let mut late = [("one", first), ("two", second)];
        if reverse {
            late.reverse();
        }
        for (index, (id, uuid)) in late.iter().enumerate() {
            d.answer(id, uuid);
            assert_eq!(d.interrupting(), Some(true), "reverse={reverse} {id}");
            finish_other_writes(&mut d.engine, d.connection);
            assert_eq!(d.interrupts(), index + 1);
            d.result(uuid, index, true);
        }
        d.answer("three", &third);
        assert_eq!(d.interrupting(), Some(false));
        d.result(&third, 2, false);
        assert_eq!(d.interrupts(), 2);
        assert!(d.engine.sessions[&A].stops.is_empty());
    }
}

#[test]
fn a_stopped_message_replayed_during_an_earlier_turn_still_stops_its_own_turn() {
    for third in [false, true] {
        for stopped in [false, true] {
            let mut d = LiveClaude::new();
            let first = d.write("first");
            d.stop("first");
            let second = d.write("second");
            d.stop("second");
            if third {
                d.write("third");
            }
            d.answer("one", &first);
            assert_eq!(d.interrupting(), Some(true));
            finish_other_writes(&mut d.engine, d.connection);
            d.replay(&second);
            d.replay(&second);
            assert_eq!(d.interrupts(), 1);
            d.result(&first, 0, stopped);
            assert_eq!(d.interrupting(), None);
            d.frame(serde_json::json!({"type":"system","subtype":"init"}));
            assert_eq!(d.interrupting(), Some(false), "third={third} stopped={stopped}");
            d.answer("two", &second);
            assert_eq!(d.interrupting(), Some(true), "third={third} stopped={stopped}");
            finish_other_writes(&mut d.engine, d.connection);
            assert_eq!(d.interrupts(), 2);
            d.result(&second, 1, true);
            assert_eq!(d.interrupting(), None);
            assert!(d.engine.sessions[&A].stops.is_empty());
        }
    }
}

#[test]
fn a_limit_error_of_a_stopped_turn_never_plans_a_continuation() {
    use syntra_core::quota::LimitPolicy;
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for (stopped, rejected) in [(false, false), (true, false), (true, true)] {
            let (mut e, log) = engine();
            log.limit_account.store(123, Ordering::Release);
            let connection = start(&mut e, &log, A, provider);
            e.settings.limit_policy = LimitPolicy::Automatic;
            begin(&mut e, A, "turn", "initial");
            if stopped {
                e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } }));
            }
            if rejected {
                event(&mut e, A, AgentEvent::InterruptRejected { turn: "turn".into(), detail: "rejected".into() });
            }
            assert_eq!(e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting, stopped && !rejected);
            let limit = UsageLimit { turn: "turn".into(), account: Some("fixture".into()), limit_id: "five_hour".into(), resets_at_ms: Some(e.ms + 4000), resumable: true, windows: vec![300], blocking_ids: vec![] };
            event(&mut e, A, AgentEvent::UsageLimit(limit));
            finish(&mut e, A, "turn", TurnOutcome::Failed { message: "Usage limit reached".into() });
            assert_eq!(e.quota.continuations.len(), usize::from(!stopped), "{provider:?} stopped={stopped} rejected={rejected}");
        }
    }
}

#[test]
fn undo_is_offered_only_after_the_queue_can_take_the_message_back() {
    for count in [1, 2] {
        let (mut e, log) = engine();
        start(&mut e, &log, A, ProviderKind::Claude);
        begin(&mut e, A, "turn", "initial");
        for i in 0..count {
            committed(&mut e, &log, A, &format!("item-{i}"));
        }
        e.queue_action(A, "item-0".into(), QueueAction::Remove);
        assert!(view(&log, A).busy);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Remove(_)), .. }))));
        let updates = log.ui.lock().unwrap();
        let removed = updates.iter().position(|u| matches!(u, Update::QueueRemoved { .. })).unwrap();
        let shown = updates[..removed].iter().rev().find_map(|u| if let Update::Queue { state, .. } = u { Some(state) } else { None }).unwrap();
        assert!(!shown.busy);
        assert_eq!(shown.items.len(), count - 1);
    }
}

#[test]
fn remembered_stops_are_bounded_and_belong_to_one_connection() {
    let mut d = LiveClaude::new();
    for i in 0..syntra_core::transcript::LATE_PROMPT_LIMIT + 3 {
        d.write(&format!("message-{i}"));
        d.stop(&format!("message-{i}"));
    }
    assert_eq!(d.engine.sessions[&A].stops.len(), syntra_core::transcript::LATE_PROMPT_LIMIT);
    exit(&mut d.engine, d.connection);
    assert!(d.engine.sessions[&A].stops.is_empty());
}

#[test]
fn stop_pauses_the_queue_even_when_confirmation_and_end_arrive_in_one_result() {
    use serde_json::json;
    for opened in [false, true] {
        let mut d = LiveClaude::new();
        begin(&mut d.engine, A, "first", "initial");
        committed(&mut d.engine, &d.log, A, "question");
        committed(&mut d.engine, &d.log, A, "next");
        finish(&mut d.engine, A, "first", TurnOutcome::Completed);
        ack(&mut d.engine, d.log.ticket(|w| matches!(w, Write::Submit { .. })));
        d.engine.written(d.connection, Some("question".into()));
        let uuid = d.log.requests()[0]["uuid"].clone();
        if opened {
            d.frame(json!({"type":"system","subtype":"init"}));
        }
        d.stop("question");
        assert_eq!(view(&d.log, A).pause, Some(QueuePause::Stop), "opened={opened}");
        d.result(&uuid, 0, false);
        assert_eq!(d.interrupting(), None);
        assert_eq!(view(&d.log, A).pause, Some(QueuePause::Stop), "opened={opened}");
        assert_eq!(view(&d.log, A).items.len(), 1);
        assert!(d.engine.sessions[&A].pending.is_none());
        assert_eq!(d.interrupts(), 0);
        assert_eq!(prompts(&d.log), ["question"]);
    }
}

#[test]
fn a_stop_pressed_before_the_queue_exists_still_pauses_it_when_one_result_confirms_and_ends_the_turn() {
    use serde_json::json;
    let mut d = LiveClaude::new();
    let uuid = d.write("question");
    d.frame(json!({"type":"system","subtype":"init"}));
    d.stop("question");
    follow_up(&mut d.engine, &d.log);
    d.result(&uuid, 0, false);
    assert_eq!(view(&d.log, A).pause, Some(QueuePause::Stop));
    assert_eq!(prompts(&d.log), ["question"]);
}

#[test]
fn undo_after_a_rejected_stop_stays_paused() {
    for stopped in [false, true] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Claude);
        begin(&mut e, A, "turn", "initial");
        committed(&mut e, &log, A, "beta");
        e.queue_action(A, "beta".into(), QueueAction::Remove);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Remove(_)), .. }))));
        assert!(!e.queues.contains_key(&A));
        let restore = log
            .ui
            .lock()
            .unwrap()
            .iter()
            .find_map(|u| match u {
                Update::QueueRemoved { item, index, origin, .. } => Some(QueueAction::Restore(item.clone(), *index, origin.clone())),
                _ => None,
            })
            .unwrap();
        if stopped {
            e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } }));
            event(&mut e, A, AgentEvent::InterruptRejected { turn: "turn".into(), detail: "rejected".into() });
            assert!(!e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
        }
        e.queue_action(A, "beta".into(), restore);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Restore { .. }), .. }))));
        assert_eq!(view(&log, A).pause, stopped.then_some(QueuePause::Stop));
        finish(&mut e, A, "turn", TurnOutcome::Completed);
        advance(&mut e, 60_000);
        assert_eq!(view(&log, A).items.len(), 1);
        assert_eq!(e.sessions[&A].pending.is_some(), !stopped);
        assert!(sends(&log).is_empty());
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
        finish_other_writes(&mut e, connection);
        advance(&mut e, 121000);
        finish_other_writes(&mut e, connection);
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
    finish_other_writes(&mut e, connection);
    assert_eq!(sent(&e, A), Delivery::Accepted);
    assert!(e.sessions[&A].state.status().turn.is_none());
    assert!(e.sessions[&A].waiting.is_none());
    assert_eq!(prompts(&log), ["question"]);
    assert_eq!(view(&log, A).pause, Some(QueuePause::ChangedTurn));
    e.queue_action(A, "next".into(), QueueAction::Continue);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(prompts(&log), ["question", "next"]);
}

fn prompts(log: &Log) -> Vec<String> {
    log.requests().iter().filter(|v| v["type"] == "user").map(|v| v["message"]["content"].as_str().unwrap().to_owned()).collect()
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
            finish_other_writes(&mut e, connection);
            advance(&mut e, 121000);
            finish_other_writes(&mut e, connection);
            assert!(e.sessions[&A].waiting.is_none(), "{order:?} {echo}");
            assert_eq!(sent(&e, A), if echo { Delivery::Accepted } else { Delivery::Unconfirmed });
            assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
            e.queue_action(A, "next".into(), QueueAction::Continue);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            assert_eq!(prompts(&log), [first["message"]["content"].as_str().unwrap(), "next"], "{order:?} {echo}");
            assert_eq!(log.requests().iter().filter(|v| v["request"]["subtype"] == "interrupt").count(), 1);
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

fn sent_prompt(log: &Log) -> bool {
    log.lines().iter().any(|(_, line)| line == b"send")
}

fn stop_and_send(provider: ProviderKind) -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, provider);
    begin(&mut e, A, "turn", "request");
    committed(&mut e, &log, A, "first");
    committed(&mut e, &log, A, "second");
    e.queue_action(A, "first".into(), QueueAction::Now(connection, "turn".into()));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
    assert!(e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
    assert_eq!(view(&log, A).pause, None);
    assert_eq!(view(&log, A).items.len(), 2);
    assert!(!sent_prompt(&log) && e.sessions[&A].pending.is_none());
    (e, log, connection)
}

#[test]
fn stop_and_send_sends_only_the_first_message_once_the_stopped_turn_ends() {
    for provider in [ProviderKind::Codex, ProviderKind::Claude, ProviderKind::ZCode] {
        for outcome in [TurnOutcome::Interrupted, TurnOutcome::Completed] {
            let (mut e, log, connection) = stop_and_send(provider);
            e.queue_action(A, "first".into(), QueueAction::Now(connection, "turn".into()));
            assert_eq!(log.commands.lock().unwrap().len(), 1);
            finish_other_writes(&mut e, connection);
            finish(&mut e, A, "turn", outcome);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            finish_other_writes(&mut e, connection);
            assert_eq!(log.lines().iter().filter(|(_, line)| line == b"send").count(), 1, "{provider:?}");
            let queue = view(&log, A);
            assert_eq!((queue.pause, queue.items.iter().map(|i| i.message.as_str()).collect::<Vec<_>>()), (None, vec!["second"]));
        }
    }
}

#[test]
fn stop_and_send_keeps_the_queue_paused_when_the_stop_does_not_succeed() {
    let rejected = || AgentEvent::InterruptRejected { turn: "turn".into(), detail: "rejected".into() };
    for (case, pause) in [("failed", QueuePause::Error), ("unknown", QueuePause::Error), ("rejected", QueuePause::Stop), ("silent", QueuePause::Stop)] {
        let (mut e, log, _) = stop_and_send(ProviderKind::Codex);
        match case {
            "failed" => finish(&mut e, A, "turn", TurnOutcome::Failed { message: "broken".into() }),
            "unknown" => finish(&mut e, A, "turn", TurnOutcome::Unknown),
            "rejected" => event(&mut e, A, rejected()),
            _ => advance(&mut e, 16_000),
        }
        assert_eq!(view(&log, A).pause, Some(pause), "{case}");
        if matches!(case, "rejected" | "silent") {
            finish(&mut e, A, "turn", TurnOutcome::Interrupted);
        }
        advance(&mut e, 1000);
        assert_eq!(view(&log, A).items.len(), 2, "{case}");
        assert!(!sent_prompt(&log) && e.sessions[&A].pending.is_none(), "{case}");
    }
}

#[test]
fn stop_and_send_refuses_another_turn_or_a_later_message() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    committed(&mut e, &log, A, "first");
    committed(&mut e, &log, A, "second");
    for (message, connection, turn) in [("first", ConnectionId::fresh(), "turn"), ("first", connection, "prior"), ("second", connection, "turn")] {
        e.queue_action(A, message.into(), QueueAction::Now(connection, turn.into()));
    }
    assert!(log.commands.lock().unwrap().is_empty());
    assert!(!e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
    assert_eq!(view(&log, A).pause, None);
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
    let item = Arc::new(QueueItem { answers: None, message: "overflow".into(), draft: Draft { text: "refused".into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during: Some((conn, "turn".into())), settings: Default::default() });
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
                    e.effect(Effect::Queue { session: A, message: "queued".into(), action: QueueAction::Take(2), settings: Default::default() });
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
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "queued".into(), revision: 1, ..Default::default() } });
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
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "queued".into(), revision: 1, ..Default::default() } });
    for session in [B, A] {
        open(&mut e, session, ProviderKind::Codex);
        e.effect(Effect::Enqueue { session, item: item.clone(), during: None, settings: Default::default() });
    }
    e.ack(receipt());
    e.ack(receipt());
    e.effect(pending_text(A, "one", "next", 2));
    e.effect(Effect::Queue { session: B, message: "one".into(), action: QueueAction::Take(2), settings: Default::default() });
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
    e.effect(Effect::Queue { session: A, message: "queued".into(), action: QueueAction::Continue, settings: Default::default() });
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
    let take = |e: &mut Engine, msg: &str| e.effect(Effect::Queue { session: A, message: msg.into(), action: QueueAction::Take(2), settings: Default::default() });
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
        e.queues.insert(A, super::super::queue::Queue::restored(vec![Arc::new(QueueItem { answers: None, message: "queued".into(), draft: Default::default() })]));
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

fn follow_up(e: &mut Engine, log: &Log) {
    follow_up_during(e, log, None);
}

fn follow_up_during(e: &mut Engine, log: &Log, during: Option<(ConnectionId, NativeId)>) {
    let settings = e.sessions[&A].meta.settings.clone();
    let item = Arc::new(QueueItem { answers: None, message: "beta".into(), draft: Draft { revision: 6, text: "beta".into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during, settings });
    ack(e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(_)), .. }))));
}

fn sends(log: &Log) -> Vec<String> {
    log.commands.lock().unwrap().iter().filter_map(|(_, cmd)| if let AgentCommand::Send { message, .. } = cmd { Some(message.as_str().to_owned()) } else { None }).collect()
}

#[test]
fn a_message_added_before_the_first_turn_follows_it_exactly_once() {
    for kind in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        open(&mut e, A, kind);
        e.effect(Effect::Submit(submit(A)));
        follow_up(&mut e, &log);
        assert_eq!(view(&log, A).pause, None);
        assert_eq!(view(&log, A).items.len(), 1);
        let connection = e.sessions[&A].connection().unwrap();
        ready(&mut e);
        if kind == ProviderKind::Claude {
            ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
        }
        e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
        if kind == ProviderKind::Codex {
            ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
        }
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        assert_eq!(sends(&log), ["msg"]);
        e.written(connection, Some("msg".into()));
        begin(&mut e, A, "one", "msg");
        assert_eq!(sends(&log), ["msg"]);
        finish(&mut e, A, "one", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("beta".into()));
        assert_eq!(sends(&log), ["msg", "beta"]);
        begin(&mut e, A, "two", "beta");
        finish(&mut e, A, "two", TurnOutcome::Completed);
        assert_eq!(sends(&log), ["msg", "beta"]);
        assert!(view(&log, A).items.is_empty());
    }
}

#[test]
fn every_provider_releases_each_durable_item_once_and_in_order() {
    use syntra_core::event::AcpAgent;
    for provider in ProviderKind::ALL.into_iter().chain(AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)) {
        let (mut e, log) = engine();
        if !e.settings.enabled(provider) {
            e.settings.toggle_provider(provider);
        }
        let conn = start(&mut e, &log, A, provider);
        if provider.is_acp() {
            ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { session: A, .. })));
        }
        begin(&mut e, A, "initial", "request");
        committed(&mut e, &log, A, "one");
        committed(&mut e, &log, A, "two");
        assert!(log.lines().is_empty());
        for (prior, next) in [("initial", "one"), ("one", "two")] {
            finish(&mut e, A, prior, TurnOutcome::Completed);
            let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
            ack(&mut e, ticket);
            ack(&mut e, ticket);
            e.written(conn, Some(next.into()));
            begin(&mut e, A, next, next);
        }
        finish(&mut e, A, "two", TurnOutcome::Completed);
        let keys: Vec<_> = log
            .commands
            .lock()
            .unwrap()
            .iter()
            .map(|(_, cmd)| match cmd {
                AgentCommand::Send { message, .. } => message.clone(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(keys, [NativeId::from("one"), NativeId::from("two")], "{provider:?}");
        assert!(view(&log, A).items.is_empty());
    }
}

#[test]
fn a_follow_up_pauses_when_the_first_message_fails_before_its_turn() {
    for lost in [false, true] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Codex);
        e.effect(Effect::Submit(submit(A)));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        follow_up(&mut e, &log);
        if lost {
            exit(&mut e, connection);
        } else {
            event(&mut e, A, AgentEvent::CommandRejected { message: Some("msg".into()), reason: RejectReason::Refused, detail: None });
        }
        assert_eq!(view(&log, A).pause, Some(if lost { QueuePause::Connection } else { QueuePause::Rejected }));
        assert_eq!(view(&log, A).items.len(), 1);
        assert_eq!(sends(&log), ["msg"]);
    }
}

#[test]
fn a_follow_up_to_a_resuming_chat_waits_for_the_first_message() {
    for refused in [false, true] {
        let (mut e, log) = engine();
        let mut saved = meta(A, ProviderKind::Claude);
        saved.external_id = Some("thread".into());
        saved.facts = Some(Arc::new(facts()));
        e.effect(Effect::OpenSession { meta: saved, open: Open::Resume("thread".into()) });
        e.effect(Effect::Submit(submit(A)));
        assert!(e.sessions[&A].resuming.is_some());
        follow_up(&mut e, &log);
        assert_eq!(view(&log, A).pause, None);
        if refused {
            e.sessions.get_mut(&A).unwrap().meta.settings.fast = true;
        }
        let connection = e.sessions[&A].connection().unwrap();
        ready(&mut e);
        e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
        if refused {
            assert_eq!(view(&log, A).pause, Some(QueuePause::Rejected));
            assert!(sends(&log).is_empty());
        } else {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            assert_eq!(sends(&log), ["msg"]);
            assert_eq!(view(&log, A).items.len(), 1);
        }
    }
}

#[test]
fn a_late_follow_up_binds_to_the_turn_that_already_started() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    e.effect(Effect::Submit(submit(A)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(connection, Some("msg".into()));
    begin(&mut e, A, "one", "msg");
    follow_up(&mut e, &log);
    assert_eq!(view(&log, A).pause, None);
    finish(&mut e, A, "one", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(sends(&log), ["msg", "beta"]);
}

#[test]
fn a_direct_message_joins_a_queued_message_that_has_not_started_its_turn() {
    for kind in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, kind);
        begin(&mut e, A, "one", "request");
        committed(&mut e, &log, A, "head");
        finish(&mut e, A, "one", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("head".into()));
        assert!(view(&log, A).items.is_empty());
        e.effect(Effect::Submit(submit(A)));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(item)), .. }) if item.message.as_str() == "msg" && item.draft.revision == 5)));
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SubmissionResult { message, stored: true, .. } if message.as_str() == "msg")));
        assert_eq!(view(&log, A).pause, None);
        assert_eq!(sends(&log), ["head"]);
        begin(&mut e, A, "two", "head");
        finish(&mut e, A, "two", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        assert_eq!(sends(&log), ["head", "msg"]);
    }
}

#[test]
fn a_codex_message_accepted_before_its_turn_keeps_the_follow_up_waiting() {
    for (direct, named) in [(false, false), (true, false), (false, true)] {
        for accepted in ["next", "other"] {
            for started in [false, true] {
                if named && !started {
                    continue;
                }
                let (mut e, log, connection) = shared_codex();
                e.effect(Effect::Submit(Submission { message: "head".into(), ..submit(A) }));
                let first = log.ticket(|w| matches!(w, Write::Submit { .. }));
                ack(&mut e, first);
                let rpc: serde_json::Value = serde_json::from_slice(&log.lines()[0].1).unwrap();
                assert_eq!(rpc["method"], "turn/start");
                e.written(connection, Some("head".into()));
                let feed = |e: &mut Engine, value: serde_json::Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
                let turn = |status: &str| serde_json::json!({"method":if status == "completed" { "turn/completed" } else { "turn/started" },"params":{"threadId":"thread-1","turn":{"id":"next","status":status}}});
                feed(&mut e, serde_json::json!({"method":"item/started","params":{"threadId":"thread-1","turnId":"next","item":{"type":"userMessage","id":"u","clientId":"head"}}}));
                assert_eq!(e.sessions[&A].waiting, None);
                if started {
                    feed(&mut e, turn("inProgress"));
                }
                if direct {
                    e.effect(Effect::Submit(Submission { message: "beta".into(), ..submit(A) }));
                    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(_)), .. }))));
                } else {
                    follow_up_during(&mut e, &log, named.then(|| (connection, "next".into())));
                }
                assert_eq!(view(&log, A).pause, None);
                if !started {
                    feed(&mut e, turn("inProgress"));
                }
                feed(&mut e, serde_json::json!({"id":rpc["id"],"result":{"turn":{"id":accepted}}}));
                assert_eq!(view(&log, A).pause, (accepted == "other").then_some(QueuePause::ChangedTurn));
                feed(&mut e, turn("completed"));
                let last = log.ticket(|w| matches!(w, Write::Submit { .. }));
                assert_eq!(last != first, accepted == "next");
                assert_eq!(view(&log, A).items.len(), 1);
            }
        }
    }
}

#[test]
fn a_message_never_goes_out_with_permissions_restored_by_a_failed_save() {
    let full = ProviderSettings { permissions: PermissionMode::Full, ..Default::default() };
    let ask = ProviderSettings::default();
    let head = |running: bool| {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Codex);
        e.sessions.get_mut(&A).unwrap().meta.settings = full.clone();
        e.effect(Effect::Submit(Submission { message: "head".into(), settings: full.clone(), ..submit(A) }));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("head".into()));
        event(&mut e, A, AgentEvent::SettingsApplied(full.clone()));
        if running {
            begin(&mut e, A, "one", "head");
        }
        e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ask.clone()) });
        let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Settings(_), .. })));
        (e, log, connection, ticket)
    };
    let fail = |e: &mut Engine, ticket| {
        e.ack(Ack { ticket, result: Err(Error::Busy) });
        assert_eq!(e.sessions[&A].meta.settings.permissions, PermissionMode::Full);
    };
    let refused = |log: &Log, name: &str| {
        let updates = log.ui.lock().unwrap();
        assert!(updates.iter().any(|u| matches!(u, Update::SubmissionResult { message, stored: false, .. } if message.as_str() == name)));
        assert!(updates.iter().any(|u| matches!(u, Update::Failure { message, .. } if message.contains("Chat settings changed"))));
    };
    let item = || Arc::new(QueueItem { answers: None, message: "beta".into(), draft: Draft { revision: 6, text: "beta".into(), ..Default::default() } });

    for running in [false, true] {
        for direct in [false, true] {
            if running && direct {
                continue;
            }
            let (mut e, log, connection, ticket) = head(running);
            fail(&mut e, ticket);
            if direct {
                e.effect(Effect::Submit(Submission { message: "beta".into(), ..submit(A) }));
            } else {
                e.effect(Effect::Enqueue { session: A, item: item(), during: running.then(|| (connection, "one".into())), settings: ask.clone() });
            }
            refused(&log, "beta");
            assert!(!e.queues.contains_key(&A));
            if !running {
                begin(&mut e, A, "one", "head");
            }
            finish(&mut e, A, "one", TurnOutcome::Completed);
            assert_eq!(sends(&log), ["head"]);
        }
    }

    let (mut e, log, connection, ticket) = head(true);
    e.effect(Effect::Enqueue { session: A, item: item(), during: Some((connection, "one".into())), settings: ask.clone() });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(_)), .. }))));
    assert_eq!(view(&log, A).pause, None);
    fail(&mut e, ticket);
    let submitted = log.ticket(|w| matches!(w, Write::Submit { .. }));
    finish(&mut e, A, "one", TurnOutcome::Completed);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Settings));
    assert_eq!(log.ticket(|w| matches!(w, Write::Submit { .. })), submitted);
    e.effect(Effect::Queue { session: A, message: "beta".into(), action: QueueAction::Continue, settings: ask });
    assert_eq!(view(&log, A).pause, Some(QueuePause::Settings));
    assert_eq!(log.ticket(|w| matches!(w, Write::Submit { .. })), submitted);
    e.effect(Effect::Queue { session: A, message: "beta".into(), action: QueueAction::Continue, settings: full });
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    assert_ne!(ticket, submitted);
    ack(&mut e, ticket);
    assert_eq!(sends(&log), ["head", "beta"]);
}

#[test]
fn a_codex_turn_that_ends_before_its_reply_still_holds_later_messages() {
    #[derive(Clone, Copy, PartialEq)]
    enum Late {
        Direct,
        Unnamed,
        Named,
    }
    for late in [Late::Direct, Late::Unnamed, Late::Named] {
        for status in ["completed", "interrupted", "failed"] {
            for accepted in ["next", "other"] {
                let (mut e, log, connection) = shared_codex();
                e.effect(Effect::Submit(Submission { message: "head".into(), ..submit(A) }));
                let submitted = || log.ticket(|w| matches!(w, Write::Submit { .. }));
                let first = submitted();
                ack(&mut e, first);
                let rpc: serde_json::Value = serde_json::from_slice(&log.lines()[0].1).unwrap();
                e.written(connection, Some("head".into()));
                let feed = |e: &mut Engine, value: serde_json::Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
                feed(&mut e, serde_json::json!({"method":"item/started","params":{"threadId":"thread-1","turnId":"next","item":{"type":"userMessage","id":"u","clientId":"head"}}}));
                for (method, status) in [("turn/started", "inProgress"), ("turn/completed", status)] {
                    feed(&mut e, serde_json::json!({"method":method,"params":{"threadId":"thread-1","turn":{"id":"next","status":status}}}));
                }
                assert!(e.sessions[&A].state.status().turn.is_none());
                if late == Late::Direct {
                    e.effect(Effect::Submit(Submission { message: "beta".into(), ..submit(A) }));
                    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(_)), .. }))));
                } else {
                    follow_up_during(&mut e, &log, (late == Late::Named).then(|| (connection, "next".into())));
                }
                let stopped = match status {
                    "interrupted" => Some(QueuePause::Stop),
                    "failed" => Some(QueuePause::Error),
                    _ => None,
                }
                .filter(|_| late != Late::Direct);
                assert_eq!(view(&log, A).pause, stopped);
                if stopped.is_some() {
                    e.effect(Effect::Queue { session: A, message: "beta".into(), action: QueueAction::Continue, settings: Default::default() });
                    assert_eq!(view(&log, A).pause, None);
                }
                assert_eq!(submitted(), first);
                feed(&mut e, serde_json::json!({"id":rpc["id"],"result":{"turn":{"id":accepted}}}));
                assert_eq!(view(&log, A).pause, (accepted == "other").then_some(QueuePause::ChangedTurn));
                assert_eq!(submitted() != first, accepted == "next");
                assert!(e.sessions[&A].unconfirmed.is_none());
            }
        }
    }
}

fn codex_line(e: &mut Engine, connection: ConnectionId, value: serde_json::Value) {
    e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
}

fn codex_turn(e: &mut Engine, connection: ConnectionId, turn: &str, status: &str) {
    let method = if status == "inProgress" { "turn/started" } else { "turn/completed" };
    codex_line(e, connection, serde_json::json!({"method":method,"params":{"threadId":"thread-1","turn":{"id":turn,"status":status}}}));
}

fn codex_echo(e: &mut Engine, connection: ConnectionId, turn: &str, message: &str) {
    codex_line(e, connection, serde_json::json!({"method":"item/started","params":{"threadId":"thread-1","turnId":turn,"item":{"type":"userMessage","id":message,"clientId":message}}}));
}

fn codex_requests(log: &Log, method: &str) -> Vec<serde_json::Value> {
    log.lines().iter().filter_map(|(_, line)| serde_json::from_slice::<serde_json::Value>(line).ok()).filter(|line| line["method"] == method).collect()
}

fn codex_starts(log: &Log) -> Vec<String> {
    codex_requests(log, "turn/start").iter().map(|line| line["params"]["clientUserMessageId"].as_str().unwrap().to_owned()).collect()
}

fn codex_head() -> (Engine, Arc<Log>, ConnectionId, serde_json::Value) {
    let (mut e, log, connection) = shared_codex();
    e.effect(Effect::Submit(Submission { message: "head".into(), ..submit(A) }));
    ack(&mut e, last_submit(&log));
    e.written(connection, Some("head".into()));
    let request = codex_requests(&log, "turn/start")[0]["id"].clone();
    (e, log, connection, request)
}

fn finish_other_writes(e: &mut Engine, connection: ConnectionId) {
    for _ in 0..8 {
        e.written(connection, None);
    }
}

fn last_submit(log: &Log) -> u64 {
    log.ticket(|w| matches!(w, Write::Submit { .. }))
}

fn queue_request(e: &mut Engine, action: QueueAction) {
    let settings = e.sessions[&A].meta.settings.clone();
    e.effect(Effect::Queue { session: A, message: "beta".into(), action, settings });
}

#[test]
fn a_missing_codex_reply_pauses_the_queue_after_a_short_wait() {
    #[derive(Clone, Copy, PartialEq)]
    enum Entry {
        First,
        Settings,
        Stop,
    }
    for entry in [Entry::First, Entry::Settings, Entry::Stop] {
        for echoed in [false, true] {
            for late in ["next", "other", "error"] {
                for before_continue in [false, true] {
                    let (mut e, log, connection, request) = codex_head();
                    codex_turn(&mut e, connection, "next", "inProgress");
                    if echoed {
                        codex_echo(&mut e, connection, "next", "head");
                    }
                    follow_up(&mut e, &log);
                    assert!(!view(&log, A).waiting);
                    codex_turn(&mut e, connection, "next", if entry == Entry::Stop { "interrupted" } else { "completed" });
                    if entry == Entry::Settings {
                        let settings = ProviderSettings { permissions: PermissionMode::ReadOnly, ..Default::default() };
                        e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(settings) });
                        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Settings(_), .. }))));
                    }
                    if entry != Entry::First {
                        assert_eq!(view(&log, A).pause, Some(if entry == Entry::Stop { QueuePause::Stop } else { QueuePause::Settings }));
                        assert!(!view(&log, A).waiting);
                        queue_request(&mut e, QueueAction::Continue);
                    }
                    let first = last_submit(&log);
                    assert!(view(&log, A).waiting);
                    advance(&mut e, 9_900);
                    assert!(e.deadline().unwrap() <= e.now + Duration::from_millis(100));
                    assert!(view(&log, A).waiting);
                    assert_eq!(view(&log, A).pause, None);
                    advance(&mut e, 200);
                    assert_eq!(view(&log, A).pause, Some(QueuePause::Unanswered));
                    assert!(!view(&log, A).waiting);
                    let missing = if echoed { Delivery::Accepted } else { Delivery::Unconfirmed };
                    assert_eq!(sent(&e, A), missing);
                    advance(&mut e, 3_600_000);
                    assert_eq!(view(&log, A).items.len(), 1);
                    assert_eq!(last_submit(&log), first);

                    let reply = if late == "error" { serde_json::json!({"id":request,"error":{"code":-1,"message":"late"}}) } else { serde_json::json!({"id":request,"result":{"turn":{"id":late}}}) };
                    let corrected = if late == "error" { missing } else { Delivery::Accepted };
                    if before_continue {
                        codex_line(&mut e, connection, reply.clone());
                        assert_eq!(sent(&e, A), corrected);
                        assert_eq!(view(&log, A).pause, Some(if late == "other" { QueuePause::ChangedTurn } else { QueuePause::Unanswered }));
                        assert_eq!(e.sessions[&A].state.status().turn.as_ref().map(|t| t.id.as_str()), (late == "other").then_some("other"));
                        assert_eq!(last_submit(&log), first);
                        if late == "other" {
                            queue_request(&mut e, QueueAction::Continue);
                            assert_eq!(last_submit(&log), first);
                            codex_turn(&mut e, connection, "other", "completed");
                        }
                    }
                    queue_request(&mut e, QueueAction::Continue);
                    assert_ne!(last_submit(&log), first);
                    ack(&mut e, last_submit(&log));
                    finish_other_writes(&mut e, connection);
                    if entry == Entry::Settings {
                        let update = codex_requests(&log, "thread/settings/update");
                        assert_eq!(update.len(), 1);
                        assert_eq!(update[0]["params"]["sandboxPolicy"]["type"], "readOnly");
                        codex_line(&mut e, connection, serde_json::json!({"id":update[0]["id"],"result":{}}));
                        finish_other_writes(&mut e, connection);
                    }
                    assert_eq!(codex_starts(&log), ["head", "beta"]);
                    e.written(connection, Some("beta".into()));
                    if !before_continue {
                        codex_line(&mut e, connection, reply);
                        assert_eq!(sent(&e, A), corrected);
                        assert_eq!(e.sessions[&A].state.status().turn.as_ref().map(|t| t.id.as_str()), (late == "other").then_some("other"));
                        if late == "other" {
                            codex_turn(&mut e, connection, "other", "completed");
                        }
                    }
                    codex_turn(&mut e, connection, "two", "inProgress");
                    codex_line(&mut e, connection, serde_json::json!({"id":codex_requests(&log, "turn/start")[1]["id"],"result":{"turn":{"id":"two"}}}));
                    codex_turn(&mut e, connection, "two", "completed");
                    assert!(e.sessions[&A].unconfirmed.is_none());
                    advance(&mut e, 60_000);
                    assert_eq!(codex_starts(&log), ["head", "beta"]);
                    assert!(view(&log, A).items.is_empty());
                }
            }
        }
    }
}

#[test]
fn a_running_codex_turn_has_no_reply_limit() {
    let (mut e, log, connection, request) = codex_head();
    codex_turn(&mut e, connection, "next", "inProgress");
    follow_up(&mut e, &log);
    advance(&mut e, 3_600_000);
    assert_eq!(e.reply_deadline(), None);
    assert_eq!(view(&log, A).pause, None);
    assert!(!view(&log, A).waiting);
    let first = last_submit(&log);
    codex_turn(&mut e, connection, "next", "completed");
    assert!(view(&log, A).waiting);
    codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}}));
    assert!(!view(&log, A).waiting);
    assert_ne!(last_submit(&log), first);
}

#[test]
fn a_codex_turn_reported_only_by_its_end_has_the_same_reply_limit() {
    for queued_first in [false, true] {
        for answered in [false, true] {
            let (mut e, log, connection, request) = codex_head();
            if queued_first {
                follow_up(&mut e, &log);
            }
            codex_turn(&mut e, connection, "next", "completed");
            if !queued_first {
                follow_up(&mut e, &log);
            }
            assert!(view(&log, A).waiting);
            let first = last_submit(&log);
            if answered {
                codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}}));
                assert_eq!(view(&log, A).pause, None);
            } else {
                advance(&mut e, 10_100);
                assert_eq!(view(&log, A).pause, Some(QueuePause::Unanswered));
                assert_eq!(last_submit(&log), first);
                queue_request(&mut e, QueueAction::Continue);
            }
            ack(&mut e, last_submit(&log));
            finish_other_writes(&mut e, connection);
            assert_eq!(codex_starts(&log), ["head", "beta"]);
        }
    }
}

#[test]
fn a_waiting_queue_can_be_stopped() {
    let (mut e, log, connection, request) = codex_head();
    codex_turn(&mut e, connection, "next", "inProgress");
    follow_up(&mut e, &log);
    codex_turn(&mut e, connection, "next", "completed");
    let first = last_submit(&log);
    queue_request(&mut e, QueueAction::Stop);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
    codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}}));
    advance(&mut e, 60_000);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
    assert_eq!(view(&log, A).items.len(), 1);
    assert_eq!(last_submit(&log), first);
}

#[test]
fn reconnecting_ends_the_wait_and_keeps_the_queue_paused() {
    for expired in [false, true] {
        let (mut e, log, connection, request) = codex_head();
        codex_turn(&mut e, connection, "next", "inProgress");
        follow_up(&mut e, &log);
        e.effect(Effect::Reconnect { session: A });
        assert_eq!(e.sessions[&A].connection(), Some(connection));
        codex_turn(&mut e, connection, "next", "completed");
        if expired {
            advance(&mut e, 10_100);
        }
        let first = last_submit(&log);
        e.effect(Effect::Reconnect { session: A });
        let next = e.sessions[&A].connection().unwrap();
        assert_ne!(next, connection);
        assert!(e.sessions[&A].unconfirmed.is_none());
        assert_eq!(sent(&e, A), Delivery::Unconfirmed);
        e.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
        codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}}));
        assert_eq!(e.sessions[&A].state.status().link, Link::Ready);
        advance(&mut e, 60_000);
        assert_eq!(view(&log, A).pause, Some(QueuePause::Connection));
        assert!(!view(&log, A).waiting);
        assert_eq!(view(&log, A).items.len(), 1);
        assert_eq!(last_submit(&log), first);
        queue_request(&mut e, QueueAction::Continue);
        ack(&mut e, last_submit(&log));
        assert_eq!(sends(&log), ["beta"]);
        assert!(view(&log, A).items.is_empty());
    }
}

#[test]
fn steering_from_the_queue_is_refused_with_outdated_permissions() {
    let full = ProviderSettings { permissions: PermissionMode::Full, ..Default::default() };
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    e.sessions.get_mut(&A).unwrap().meta.settings = full.clone();
    event(&mut e, A, AgentEvent::SettingsApplied(full.clone()));
    begin(&mut e, A, "one", "head");
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(Default::default()) });
    let ticket = log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Settings(_), .. })));
    e.ack(Ack { ticket, result: Err(Error::Busy) });
    follow_up_during(&mut e, &log, Some((connection, "one".into())));
    let steer = |e: &mut Engine, settings| e.effect(Effect::Queue { session: A, message: "beta".into(), action: QueueAction::Steer(connection, "one".into()), settings });
    let submits = || log.store.lock().unwrap().iter().filter(|(_, w)| matches!(w, Write::Submit { .. })).count();
    steer(&mut e, ProviderSettings::default());
    assert_eq!(submits(), 0);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Failure { message, .. } if message.contains("Chat settings changed"))));
    assert_eq!(view(&log, A).items.len(), 1);
    steer(&mut e, full);
    assert_eq!(submits(), 1);
}

fn add_message(e: &mut Engine, name: &str) {
    let settings = e.sessions[&A].meta.settings.clone();
    let item = Arc::new(QueueItem { answers: None, message: name.into(), draft: Draft { text: name.into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during: None, settings });
}

fn queue_write(log: &Log) -> u64 {
    log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(_), .. })))
}

fn delivery(e: &Engine, name: &str) -> Option<Delivery> {
    e.sessions[&A].state.transcript().live().find_map(|b| match &b.body {
        Body::User { key, delivery, .. } if key.as_str() == name => Some(*delivery),
        _ => None,
    })
}

#[test]
fn stop_holds_the_queue_in_every_order_with_the_reply_and_the_store() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Step {
        Stop,
        Reply,
        Saved,
        Taken,
    }
    use Step::*;
    let orders = [[Stop, Reply, Saved, Taken], [Stop, Saved, Reply, Taken], [Reply, Stop, Saved, Taken], [Saved, Stop, Reply, Taken], [Reply, Saved, Stop, Taken], [Saved, Reply, Stop, Taken]];
    for order in orders {
        for stored in [false, true] {
            let (mut e, log, connection, request) = codex_head();
            codex_turn(&mut e, connection, "next", "inProgress");
            follow_up(&mut e, &log);
            codex_turn(&mut e, connection, "next", "completed");
            finish_other_writes(&mut e, connection);
            add_message(&mut e, "gamma");
            assert!(view(&log, A).waiting && view(&log, A).busy);
            let edit = queue_write(&log);
            let first = last_submit(&log);
            let taken = order.iter().position(|s| *s == Stop) == Some(2);
            for step in order {
                match step {
                    Stop => {
                        queue_request(&mut e, QueueAction::Stop);
                        assert_eq!(view(&log, A).pause, Some(QueuePause::Stop), "{order:?}");
                    }
                    Reply => codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}})),
                    Saved => ack(&mut e, edit),
                    Taken => {
                        assert_eq!(last_submit(&log) != first, taken, "{order:?}");
                        if taken && stored {
                            ack(&mut e, last_submit(&log));
                        }
                    }
                }
            }
            finish_other_writes(&mut e, connection);
            advance(&mut e, 60_000);
            finish_other_writes(&mut e, connection);
            assert_eq!(codex_starts(&log), ["head"], "{order:?}");
            assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
            assert_eq!(delivery(&e, "beta"), taken.then_some(Delivery::Rejected));
            if taken && !stored {
                continue;
            }
            let left: Vec<_> = view(&log, A).items.iter().map(|i| i.message.as_str().to_owned()).collect();
            assert_eq!(left, if taken { vec!["gamma"] } else { vec!["beta", "gamma"] });
            e.effect(Effect::Queue { session: A, message: left[0].as_str().into(), action: QueueAction::Continue, settings: Default::default() });
            ack(&mut e, last_submit(&log));
            finish_other_writes(&mut e, connection);
            assert_eq!(codex_starts(&log), ["head", left[0].as_str()]);
        }
    }
}

#[test]
fn stop_after_the_store_answers_withdraws_only_what_was_not_written() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Stage {
        WriterBusy,
        Settings,
        Written,
        Running,
    }
    for stage in [Stage::WriterBusy, Stage::Settings, Stage::Written, Stage::Running] {
        for more in [false, true] {
            let (mut e, log, connection, request) = codex_head();
            codex_turn(&mut e, connection, "next", "inProgress");
            follow_up(&mut e, &log);
            if more {
                add_message(&mut e, "gamma");
                ack(&mut e, queue_write(&log));
            }
            codex_turn(&mut e, connection, "next", "completed");
            if stage == Stage::Settings {
                let settings = ProviderSettings { permissions: PermissionMode::ReadOnly, ..Default::default() };
                e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(settings) });
                ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Settings(_), .. }))));
                queue_request(&mut e, QueueAction::Continue);
            }
            finish_other_writes(&mut e, connection);
            codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"next"}}}));
            if stage == Stage::WriterBusy {
                e.processes.get_mut(&connection).unwrap().writing = Some((None, None, None));
            } else {
                finish_other_writes(&mut e, connection);
            }
            ack(&mut e, last_submit(&log));
            let written = matches!(stage, Stage::Written | Stage::Running);
            assert_eq!(codex_starts(&log).len(), 1 + usize::from(written), "{stage:?}");
            if stage == Stage::Running {
                e.written(connection, Some("beta".into()));
                codex_line(&mut e, connection, serde_json::json!({"id":codex_requests(&log, "turn/start")[1]["id"],"result":{"turn":{"id":"two"}}}));
            }
            queue_request(&mut e, QueueAction::Stop);
            assert_eq!(delivery(&e, "beta") == Some(Delivery::Rejected), !written, "{stage:?}");
            if stage == Stage::Settings {
                let update = codex_requests(&log, "thread/settings/update");
                codex_line(&mut e, connection, serde_json::json!({"id":update[0]["id"],"result":{}}));
            }
            finish_other_writes(&mut e, connection);
            if stage == Stage::Running {
                assert!(e.sessions[&A].state.status().turn.is_some());
                codex_turn(&mut e, connection, "two", "completed");
            }
            advance(&mut e, 60_000);
            finish_other_writes(&mut e, connection);
            assert_eq!(codex_starts(&log).len(), 1 + usize::from(written), "{stage:?}");
            assert_eq!(view(&log, A).items.len(), usize::from(more));
            if more {
                assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
            }
        }
    }
}

#[test]
fn claude_queue_waits_for_live_input_that_the_cli_started_after_the_turn_boundary() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    begin(&mut e, A, "base", "initial");
    committed(&mut e, &log, A, "first");
    committed(&mut e, &log, A, "second");
    e.queue_action(A, "second".into(), QueueAction::Steer(conn, "base".into()));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(conn, Some("second".into()));
    finish(&mut e, A, "base", TurnOutcome::Completed);
    assert_eq!(view(&log, A).items.len(), 1);
    assert!(!view(&log, A).busy);
    begin(&mut e, A, "follow-up", "second");
    assert_eq!(log.lines(), [(conn, b"steer".to_vec())]);
    finish(&mut e, A, "follow-up", TurnOutcome::Completed);
    let next = log.ticket(|w| matches!(w, Write::Submit { .. }));
    ack(&mut e, next);
    ack(&mut e, next);
    let commands = log.commands.lock().unwrap();
    assert!(matches!(&commands[..], [
        (_, AgentCommand::Steer { message: second, .. }),
        (_, AgentCommand::Send { message: first, .. }),
    ] if second.as_str()=="second" && first.as_str()=="first"));
}

#[test]
fn undo_removal_only_restores_an_active_gate_for_the_original_turn() {
    for changed in [false, true] {
        for count in [1, 3] {
            let (mut e, log) = engine();
            let connection = start(&mut e, &log, A, ProviderKind::Codex);
            begin(&mut e, A, "turn", "request");
            for i in 0..count {
                committed(&mut e, &log, A, &format!("item-{i}"));
            }
            let original = view(&log, A).items;
            let index = count / 2;
            let key = original[index].message.clone();
            e.queue_action(A, key.clone(), QueueAction::Remove);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Remove(_)), .. }))));
            let restore = log
                .ui
                .lock()
                .unwrap()
                .iter()
                .find_map(|u| match u {
                    Update::QueueRemoved { item, index, origin, .. } => Some(QueueAction::Restore(item.clone(), *index, origin.clone())),
                    _ => None,
                })
                .unwrap();
            if changed {
                finish(&mut e, A, "turn", TurnOutcome::Interrupted);
                begin(&mut e, A, "new", "next");
            }
            e.queue_action(A, key.clone(), restore.clone());
            e.queue_action(A, key.clone(), restore);
            ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Restore { .. }), .. }))));
            let queue = view(&log, A);
            assert_eq!(queue.items, original);
            assert_eq!(queue.pause.is_some(), changed);
            assert!(log.lines().is_empty());
            let steer = QueueAction::Steer(connection, (if changed { "new" } else { "turn" }).into());
            e.queue_action(A, key.clone(), steer.clone());
            if !changed {
                ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
                e.queue_action(A, key, steer);
                assert_eq!(log.lines(), [(connection, b"steer".to_vec())]);
            } else {
                assert!(log.lines().is_empty());
                assert!(!view(&log, A).busy);
            }
        }
    }
}

#[test]
fn a_late_end_of_the_turn_before_a_reconnect_does_not_end_the_new_one() {
    for known in [false, true] {
        let (mut e, log, connection, request) = codex_head();
        open(&mut e, B, ProviderKind::Codex);
        e.effect(Effect::Reconnect { session: B });
        assert_eq!(e.sessions[&B].connection(), Some(connection));
        if known {
            codex_turn(&mut e, connection, "one", "inProgress");
        }
        e.disconnect(A, DisconnectReason::Requested, String::new());
        e.effect(Effect::Reconnect { session: A });
        assert_eq!(e.sessions[&A].connection(), Some(connection));
        finish_other_writes(&mut e, connection);
        let resume = codex_requests(&log, "thread/resume");
        codex_line(&mut e, connection, serde_json::json!({"id":resume[0]["id"],"result":{"thread":{"id":"thread-1"}}}));
        e.effect(Effect::Submit(Submission { message: "second".into(), ..submit(A) }));
        ack(&mut e, last_submit(&log));
        finish_other_writes(&mut e, connection);
        assert_eq!(codex_starts(&log), ["head", "second"]);
        e.written(connection, Some("second".into()));
        follow_up(&mut e, &log);
        codex_turn(&mut e, connection, "one", "completed");
        assert_eq!(view(&log, A).waiting, !known);
        advance(&mut e, 10_100);
        assert_eq!(view(&log, A).pause, (!known).then_some(QueuePause::Unanswered));
        codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"one","status":"inProgress"}}}));
        let start = codex_requests(&log, "turn/start")[1]["id"].clone();
        codex_line(&mut e, connection, serde_json::json!({"id":start,"result":{"turn":{"id":"two","status":"inProgress"}}}));
        let turn = e.sessions[&A].state.status().turn.clone().unwrap();
        assert_eq!((turn.id.as_str(), turn.origin), ("two", TurnOrigin::User { message: "second".into() }));
        let before = last_submit(&log);
        queue_request(&mut e, QueueAction::Continue);
        advance(&mut e, 60_000);
        assert_eq!(last_submit(&log), before);
        codex_turn(&mut e, connection, "two", "completed");
        if !known {
            assert_eq!(last_submit(&log), before);
            queue_request(&mut e, QueueAction::Continue);
        }
        ack(&mut e, last_submit(&log));
        finish_other_writes(&mut e, connection);
        assert_eq!(codex_starts(&log), ["head", "second", "beta"]);
    }
}

#[test]
fn a_reply_that_explains_an_earlier_end_cancels_the_wait() {
    let (mut e, log, connection, request) = codex_head();
    codex_turn(&mut e, connection, "one", "completed");
    advance(&mut e, 10_100);
    e.effect(Effect::Submit(Submission { message: "second".into(), ..submit(A) }));
    ack(&mut e, last_submit(&log));
    finish_other_writes(&mut e, connection);
    e.written(connection, Some("second".into()));
    codex_turn(&mut e, connection, "head-turn", "completed");
    follow_up(&mut e, &log);
    assert!(view(&log, A).waiting);
    codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"head-turn"}}}));
    assert!(!view(&log, A).waiting);
    advance(&mut e, 60_000);
    assert_eq!(view(&log, A).pause, None);
    let start = codex_requests(&log, "turn/start")[1]["id"].clone();
    codex_line(&mut e, connection, serde_json::json!({"id":start,"result":{"turn":{"id":"two","status":"inProgress"}}}));
    codex_turn(&mut e, connection, "two", "completed");
    ack(&mut e, last_submit(&log));
    finish_other_writes(&mut e, connection);
    assert_eq!(codex_starts(&log), ["head", "second", "beta"]);
}

#[test]
fn a_claude_follow_up_waits_for_the_direct_message_across_a_background_turn() {
    use serde_json::{json, Value};
    for stage in 0..3 {
        let (mut e, log, connection) = claude_slash::start_claude();
        let frame = |e: &mut Engine, v: Value| e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&v).unwrap() });
        e.effect(Effect::Submit(Submission { message: "question".into(), ..submit(A) }));
        ack(&mut e, last_submit(&log));
        e.written(connection, Some("question".into()));
        let uuid = log.requests()[0]["uuid"].clone();
        if stage == 0 {
            follow_up(&mut e, &log);
        }
        frame(&mut e, json!({"type":"system","subtype":"init"}));
        if stage == 1 {
            follow_up(&mut e, &log);
        }
        frame(&mut e, json!({"type":"result","subtype":"success","origin":{"kind":"peer"}}));
        if stage == 2 {
            follow_up(&mut e, &log);
        }
        assert_eq!(sent(&e, A), Delivery::Sent, "{stage}");
        assert!(e.sessions[&A].pending.is_none(), "{stage}");
        assert_eq!((view(&log, A).pause, view(&log, A).items.len()), (None, 1), "{stage}");
        frame(&mut e, json!({"type":"result","subtype":"success","user_message_uuid":uuid}));
        assert_eq!(sent(&e, A), Delivery::Accepted, "{stage}");
        ack(&mut e, last_submit(&log));
        e.written(connection, Some("beta".into()));
        let messages: Vec<_> = log.requests().into_iter().filter(|v| v["type"] == "user").map(|v| v["message"]["content"].clone()).collect();
        assert_eq!(messages.len(), 2, "{stage}");
        assert_eq!(messages[1], json!("beta"));
    }
}

#[test]
fn a_late_reply_for_a_whole_earlier_turn_cancels_the_wait() {
    for reconnected in [false, true] {
        let (mut e, log, connection, request) = codex_head();
        open(&mut e, B, ProviderKind::Codex);
        e.effect(Effect::Reconnect { session: B });
        if reconnected {
            e.disconnect(A, DisconnectReason::Requested, String::new());
            e.effect(Effect::Reconnect { session: A });
            finish_other_writes(&mut e, connection);
            let resume = codex_requests(&log, "thread/resume");
            codex_line(&mut e, connection, serde_json::json!({"id":resume[0]["id"],"result":{"thread":{"id":"thread-1"}}}));
        } else {
            codex_turn(&mut e, connection, "one", "completed");
            advance(&mut e, 10_100);
        }
        e.effect(Effect::Submit(Submission { message: "second".into(), ..submit(A) }));
        ack(&mut e, last_submit(&log));
        finish_other_writes(&mut e, connection);
        e.written(connection, Some("second".into()));
        assert_eq!(codex_starts(&log), ["head", "second"], "{reconnected}");
        follow_up(&mut e, &log);
        codex_turn(&mut e, connection, "old", "inProgress");
        codex_turn(&mut e, connection, "old", "completed");
        assert!(view(&log, A).waiting, "{reconnected}");
        codex_line(&mut e, connection, serde_json::json!({"id":request,"result":{"turn":{"id":"old","status":"completed"}}}));
        assert!(!view(&log, A).waiting, "{reconnected}");
        let before = last_submit(&log);
        advance(&mut e, 60_000);
        assert_eq!(view(&log, A).pause, None, "{reconnected}");
        queue_request(&mut e, QueueAction::Continue);
        assert_eq!(last_submit(&log), before, "{reconnected}");
        let start = codex_requests(&log, "turn/start")[1]["id"].clone();
        codex_line(&mut e, connection, serde_json::json!({"id":start,"result":{"turn":{"id":"two","status":"inProgress"}}}));
        codex_turn(&mut e, connection, "two", "completed");
        ack(&mut e, last_submit(&log));
        finish_other_writes(&mut e, connection);
        assert_eq!(codex_starts(&log), ["head", "second", "beta"], "{reconnected}");
    }
}

#[test]
fn undo_after_a_stop_or_settings_change_stays_paused_when_the_receipt_arrives_late() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        None,
        Stop,
        Settings,
    }
    for change in [Change::None, Change::Stop, Change::Settings] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Claude);
        e.effect(Effect::Submit(submit(A)));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("msg".into()));
        event(&mut e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
        follow_up(&mut e, &log);
        assert_eq!(view(&log, A).pause, None);
        e.queue_action(A, "beta".into(), QueueAction::Remove);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Remove(_)), .. }))));
        assert!(!e.queues.contains_key(&A));
        let restore = log
            .ui
            .lock()
            .unwrap()
            .iter()
            .find_map(|u| match u {
                Update::QueueRemoved { item, index, origin, .. } => Some(QueueAction::Restore(item.clone(), *index, origin.clone())),
                _ => None,
            })
            .unwrap();
        match change {
            Change::None => {}
            Change::Stop => e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } })),
            Change::Settings => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ProviderSettings { model: Some("other".into()), ..Default::default() }) }),
        }
        e.queue_action(A, "beta".into(), restore);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Restore { .. }), .. }))));
        event(&mut e, A, AgentEvent::UserTurnConfirmed { turn: "turn".into(), message: "msg".into() });
        event(&mut e, A, AgentEvent::MessageAccepted { key: "msg".into() });
        finish(&mut e, A, "turn", TurnOutcome::Completed);
        advance(&mut e, 60_000);
        let expected = match change {
            Change::None => None,
            Change::Stop => Some(QueuePause::Stop),
            Change::Settings => Some(QueuePause::Settings),
        };
        assert_eq!(view(&log, A).pause, expected, "{change:?}");
        assert_eq!(view(&log, A).items.len(), 1, "{change:?}");
        if change == Change::None {
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { batch, .. } if batch.session == A)));
            assert_eq!(sends(&log), ["msg", "beta"]);
        } else {
            assert_eq!(sends(&log), ["msg"], "{change:?}");
        }
    }
}

#[test]
fn undo_during_a_follow_up_never_sends_before_the_follow_up_turn_ends() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Claude);
    begin(&mut e, A, "base", "initial");
    committed(&mut e, &log, A, "first");
    committed(&mut e, &log, A, "second");
    e.queue_action(A, "second".into(), QueueAction::Steer(connection, "base".into()));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(connection, Some("second".into()));
    finish(&mut e, A, "base", TurnOutcome::Completed);
    e.queue_action(A, "first".into(), QueueAction::Remove);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Remove(_)), .. }))));
    let restore = log
        .ui
        .lock()
        .unwrap()
        .iter()
        .find_map(|u| match u {
            Update::QueueRemoved { item, index, origin, .. } => Some(QueueAction::Restore(item.clone(), *index, origin.clone())),
            _ => None,
        })
        .unwrap();
    e.queue_action(A, "first".into(), restore);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Restore { .. }), .. }))));
    event(&mut e, A, AgentEvent::MessageAccepted { key: "second".into() });
    assert!(view(&log, A).pause.is_some());
    begin(&mut e, A, "follow-up", "second");
    finish(&mut e, A, "follow-up", TurnOutcome::Completed);
    advance(&mut e, 60_000);
    assert!(sends(&log).is_empty());
    assert_eq!(view(&log, A).items.len(), 1);
}

#[test]
fn an_answer_queued_in_an_idle_chat_waits_for_the_user() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    let settings = e.sessions[&A].meta.settings.clone();
    let item = Arc::new(QueueItem { answers: Some(Arc::new(syntra_core::records::QuestionReply { session: A, pairs: Vec::new(), delivery: Delivery::Queued })), message: "answer".into(), draft: Draft { text: "answer".into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during: None, settings });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Save(Effect::EditSession { edit: SessionEdit::Queue(QueueEdit::Add(_)), .. }))));
    assert_eq!(view(&log, A).items.len(), 1);
    assert_eq!(view(&log, A).pause, Some(QueuePause::ChangedTurn));
    assert!(sends(&log).is_empty());
}

#[test]
fn a_follow_up_that_arrives_after_the_first_turn_is_sent_only_when_that_turn_completed() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        for outcome in [TurnOutcome::Completed, TurnOutcome::Interrupted, TurnOutcome::Failed { message: "failed".into() }] {
            let (mut e, log) = engine();
            let connection = start(&mut e, &log, A, provider);
            e.effect(Effect::Submit(submit(A)));
            ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
            e.written(connection, Some("msg".into()));
            begin(&mut e, A, "turn", "msg");
            finish(&mut e, A, "turn", outcome.clone());
            follow_up(&mut e, &log);
            if outcome == TurnOutcome::Completed {
                ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
                assert_eq!(sends(&log), ["msg", "beta"], "{provider:?}");
            } else {
                assert_eq!(sends(&log), ["msg"], "{provider:?} {outcome:?}");
                assert_eq!(view(&log, A).pause, Some(QueuePause::ChangedTurn));
                assert_eq!(view(&log, A).items.len(), 1);
            }
        }
    }
}

fn background_turn(e: &mut Engine, waiting: bool) {
    let origin = if waiting { TurnOrigin::Unknown } else { TurnOrigin::Worker { id: "job".into() } };
    event(e, A, AgentEvent::TurnStarted { turn: "background".into(), origin });
    if waiting {
        event(e, A, AgentEvent::BackgroundTurn { turn: "background".into(), id: Some("job".into()), pending: "msg".into() });
    }
}

#[test]
fn zcode_message_sent_as_a_background_turn_starts_keeps_its_place_and_the_queue() {
    for queued_first in [false, true] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::ZCode);
        e.effect(Effect::Submit(submit(A)));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.written(connection, Some("msg".into()));
        if queued_first {
            follow_up(&mut e, &log);
        }
        background_turn(&mut e, true);
        if !queued_first {
            follow_up_during(&mut e, &log, Some((connection, "background".into())));
        }
        assert_eq!(view(&log, A).pause, None);
        finish(&mut e, A, "background", TurnOutcome::Completed);
        assert_eq!(sends(&log), ["msg"]);
        assert_eq!(view(&log, A).pause, None);
        begin(&mut e, A, "own", "msg");
        finish(&mut e, A, "own", TurnOutcome::Completed);
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        assert_eq!(sends(&log), ["msg", "beta"]);
        assert_eq!(e.sessions[&A].connection(), Some(connection));
    }
}

#[test]
fn zcode_message_rejected_behind_a_stopped_background_turn_pauses_the_queue() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::ZCode);
    e.effect(Effect::Submit(submit(A)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(connection, Some("msg".into()));
    background_turn(&mut e, true);
    follow_up_during(&mut e, &log, Some((connection, "background".into())));
    e.command(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "background".into() } });
    assert_eq!(log.lines().last(), Some(&(connection, b"stop".to_vec())));
    finish(&mut e, A, "background", TurnOutcome::Interrupted);
    event(&mut e, A, AgentEvent::CommandRejected { message: Some("msg".into()), reason: RejectReason::Busy, detail: None });
    assert_eq!(sends(&log), ["msg"]);
    assert_eq!(view(&log, A).pause, Some(QueuePause::Stop));
    assert_eq!(view(&log, A).items.len(), 1);
    assert_eq!(e.sessions[&A].connection(), Some(connection));
}

#[test]
fn zcode_queue_follows_a_background_turn_that_started_by_itself() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::ZCode);
    background_turn(&mut e, false);
    follow_up_during(&mut e, &log, Some((connection, "background".into())));
    assert!(sends(&log).is_empty());
    finish(&mut e, A, "background", TurnOutcome::Completed);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(sends(&log), ["beta"]);
}
