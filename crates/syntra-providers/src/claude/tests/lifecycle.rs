use super::*;
use syntra_core::failure::FailureKind;

fn feed(a: &mut ClaudeAdapter, state: &mut SessionState, now: i64, v: Value) {
    let mut out = Outbox::default();
    a.line(now, &encode(v), &mut out);
    for event in out.events {
        state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: now, scope: event.scope, event: event.event });
    }
}

fn live() -> (ClaudeAdapter, SessionState) {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    state.queue_message(0, "root".into(), "review".into(), vec![], false);
    assert_eq!(cmd(&mut a, send("root", Default::default())).lines.len(), 1);
    feed(&mut a, &mut state, 10, json!({"type":"system","subtype":"init"}));
    (a, state)
}

fn completed(index: usize) -> Value {
    json!({"type":"result","subtype":"success","result_index":index,"usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":1}})
}

fn agent(index: usize) -> Value {
    json!({"type":"system","subtype":"task_started","task_id":format!("w{index}"),"task_type":"local_agent","run_id":format!("r{index}"),"is_backgrounded":true})
}

fn done(index: usize) -> Value {
    json!({"type":"system","subtype":"task_notification","task_id":format!("w{index}"),"run_id":format!("r{index}"),"status":"completed"})
}

#[test]
fn fifty_concurrent_agents_keep_one_parent_turn_and_all_parent_commentary() {
    let (mut a, mut s) = live();
    for i in 0..50 {
        feed(&mut a, &mut s, 12, agent(i));
    }
    feed(&mut a, &mut s, 15, assistant("parent", json!([{"type":"text","text":"Checking"}])));
    feed(&mut a, &mut s, 20, completed(0));
    assert_eq!(s.status().finished_turns, 0);
    let mut rendered = std::collections::BTreeMap::new();
    for i in 0..50 {
        let t = 21 + i as i64;
        if i % 2 == 0 {
            for index in [i, i + 1] {
                feed(&mut a, &mut s, t, done(index));
                feed(&mut a, &mut s, t, done(index));
            }
        }
        feed(&mut a, &mut s, t, json!({"type":"system","subtype":"init"}));
        feed(&mut a, &mut s, t, assistant(&format!("p{i}"), json!([{"type":"text","text":format!("Update {i}")}])));
        let mut result = completed(i + 1);
        result["origin"] = json!({"kind":"task-notification","runId":format!("r{i}")});
        feed(&mut a, &mut s, t, result.clone());
        feed(&mut a, &mut s, t, result);
        assert_eq!(s.status().finished_turns, u32::from(i == 49));
        for change in s.take_batch().unwrap().changes.iter() {
            if let syntra_core::session::Change::Block { stream: Scope::Foreground, patch: syntra_core::transcript::Patch::Put { block, .. } } = change {
                rendered.insert(block.id.0, block.clone());
            }
        }
    }
    assert_eq!(s.workers().active().agents, 0);
    assert!(a.is_idle());
    let mut final_rows = 0;
    let mut messages = 0;
    let mut groups = 0;
    for b in rendered.values() {
        match &b.body {
            Body::Assistant { text, duration_ms, summary, .. } => {
                messages += 1;
                if let Some(duration) = duration_ms {
                    final_rows += 1;
                    assert_eq!(text, "Update 49");
                    assert_eq!(*duration, 60);
                    let summary = summary.as_ref().unwrap();
                    assert_eq!(summary.agents, Some(50));
                    assert_eq!(summary.completed_agents, Some(50));
                    assert_eq!(summary.usage.unwrap().token_count(), Some(306));
                }
            }
            Body::Work(_) => groups += 1,
            _ => {}
        }
    }
    assert_eq!((final_rows, messages, groups), (1, 51, 1));
}

#[test]
fn standalone_answer_and_interrupted_continuation_use_protocol_boundaries() {
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 12, assistant("first", json!([{"type":"text","text":"Checking"}])));
    feed(&mut a, &mut s, 19, completed(0));
    assert!(matches!(s.transcript().live().last().unwrap().body, Body::Assistant { duration_ms: Some(9), .. }));
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 12, agent(1));
    feed(&mut a, &mut s, 15, completed(0));
    feed(&mut a, &mut s, 16, done(1));
    feed(&mut a, &mut s, 17, json!({"type":"system","subtype":"init"}));
    feed(&mut a, &mut s, 18, json!({"type":"result","result_index":1,"terminal_reason":"interrupted","is_error":true}));
    assert_eq!(s.status().finished_turns, 1);
    assert_eq!(s.status().last_outcome, Some(TurnOutcome::Interrupted));
    assert!(a.is_idle());
}

#[test]
fn unindexed_duplicate_results_cannot_restart_a_completed_parent() {
    for quota in [true, false] {
        let (mut a, mut s) = live();
        let terminal = if quota {
            feed(&mut a, &mut s, 12, json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}));
            feed(&mut a, &mut s, 13, json!({"type":"assistant","error":"rate_limit","message":{"id":"m","content":[]}}));
            json!({"type":"result","subtype":"error","is_error":true,"api_error_status":429})
        } else {
            feed(&mut a, &mut s, 12, agent(1));
            feed(&mut a, &mut s, 13, completed(0));
            feed(&mut a, &mut s, 14, done(1));
            json!({"type":"result","subtype":"success","origin":{"kind":"task-notification","runId":"r1"}})
        };
        feed(&mut a, &mut s, 15, terminal.clone());
        feed(&mut a, &mut s, 16, terminal.clone());
        if !quota {
            feed(&mut a, &mut s, 17, done(1));
            feed(&mut a, &mut s, 18, json!({"type":"system","subtype":"init"}));
            feed(&mut a, &mut s, 19, terminal);
        }
        assert_eq!(s.status().finished_turns, 1);
        assert_eq!(s.status().failure, quota.then_some(FailureKind::Quota));
        assert!(a.is_idle());
    }
}

#[test]
fn rejected_window_and_error_snapshot_cannot_become_success_or_transient_throttle() {
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 15, json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":1893474000}}));
    feed(&mut a, &mut s, 16, json!({"type":"assistant","error":"rate_limit","message":{"id":"m","content":[{"type":"text","text":"private details"}]}}));
    feed(&mut a, &mut s, 17, completed(0));
    assert_eq!(s.status().failure, Some(FailureKind::Quota));
    assert!(matches!(s.status().last_outcome, Some(TurnOutcome::Failed { .. })));
    assert_eq!(s.transcript().live().filter(|b| matches!(b.body, Body::Notice { severity: Severity::Error, .. })).count(), 1);
    assert!(!format!("{:?}", s.status()).contains("private"));
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 15, json!({"type":"assistant","error":"rate_limit","message":{"id":"m","content":[]}}));
    feed(&mut a, &mut s, 16, json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}));
    feed(&mut a, &mut s, 17, completed(0));
    assert_eq!(s.status().failure, Some(FailureKind::Quota));
    assert_eq!(s.transcript().live().filter(|b| matches!(b.body, Body::Notice { severity: Severity::Error, .. })).count(), 1);
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 15, json!({"type":"result","subtype":"error","is_error":true,"api_error_status":429}));
    assert_eq!(s.status().failure, Some(FailureKind::RateLimit));
}

#[test]
fn inline_child_does_not_create_an_automatic_turn_and_unknown_run_id_can_settle() {
    for inline in [true, false] {
        let (mut a, mut s) = live();
        let mut start = agent(1);
        start["is_backgrounded"] = json!(!inline);
        start["run_id"] = Value::Null;
        let mut end = done(1);
        end["run_id"] = Value::Null;
        feed(&mut a, &mut s, 12, start);
        feed(&mut a, &mut s, 13, end);
        feed(&mut a, &mut s, 14, completed(0));
        if !inline {
            assert_eq!(s.status().finished_turns, 0);
            let mut result = completed(1);
            result["origin"] = json!({"kind":"task-notification","runId":"r1"});
            feed(&mut a, &mut s, 15, result);
        }
        assert_eq!(s.status().finished_turns, 1);
        assert!(a.is_idle());
    }
}

#[test]
fn live_input_is_bound_to_the_turn_and_only_started_or_replayed_once() {
    for late in [false, true] {
        let (mut a, mut s) = live();
        let key = NativeId::unique();
        let turn = s.status().turn_id().unwrap().clone();
        let follow = AgentCommand::Steer { turn: turn.clone(), message: key.clone(), text: "extra".into(), attachments: vec![] };
        let line = cmd(&mut a, follow.clone()).lines.pop().unwrap();
        assert_eq!(line.only_during, Some(turn.clone()));
        assert_eq!(parsed(&line)["message"]["content"], "extra");
        assert_eq!(parsed(&line)["uuid"], key.as_str());
        rejected(&cmd(&mut a, follow.clone()), RejectReason::Busy);
        let lifecycle = |state: &str| json!({"type":"command_lifecycle","command_uuid":key,"session_id":"0e1a1069-5a46-468b-a1fc-2499b14cc939","state":state});
        assert!(input(&mut a, lifecycle("queued")).events.is_empty());
        if late {
            feed(&mut a, &mut s, 14, completed(1));
            assert!(s.status().turn.is_none());
            assert!(!a.is_idle());
        }
        let mut foreign = lifecycle("started");
        foreign["session_id"] = json!("foreign");
        assert!(input(&mut a, foreign).events.is_empty());
        let started = input(&mut a, lifecycle("started"));
        assert_eq!(started.events.iter().filter(|e| matches!(&e.event,AgentEvent::MessageAccepted { key:k } if *k==key)).count(), 1);
        assert_eq!(started.events.iter().any(|e| matches!(&e.event, AgentEvent::TurnStarted { origin: TurnOrigin::User{message}, .. } if message==&key)), late);
        assert_eq!(started.events.iter().any(|e| matches!(&e.event, AgentEvent::Notice { text, .. } if text.contains("new turn"))), late);
        assert!(input(&mut a, lifecycle("started")).events.is_empty());
        assert!(input(&mut a, json!({"type":"user","uuid":key,"session_id":"0e1a1069-5a46-468b-a1fc-2499b14cc939"})).events.is_empty());
        if late {
            rejected(&cmd(&mut a, follow), RejectReason::StaleTurn);
        }
    }
}

#[test]
fn compacting_needs_explicit_foreground_status_and_clears_on_every_exit() {
    for exit in ["status", "boundary", "result", "stop", "disconnect"] {
        let (mut a, mut s) = live();
        let status = json!({"type":"system","subtype":"status","status":"compacting"});
        for other in [json!({"type":"keep_alive"}), json!({"type":"system","subtype":"status","status":"compacting","agent_id":"child"}), json!({"type":"system","subtype":"status","status":"compacting","session_id":"foreign"})] {
            feed(&mut a, &mut s, 11, other);
            assert!(!s.status().compacting);
        }
        feed(&mut a, &mut s, 12, status);
        assert!(s.status().compacting);
        match exit {
            "status" => feed(&mut a, &mut s, 13, json!({"type":"system","subtype":"status","status":null})),
            "boundary" => feed(&mut a, &mut s, 13, json!({"type":"system","subtype":"compact_boundary"})),
            "result" => feed(&mut a, &mut s, 13, json!({"type":"result","subtype":"error","is_error":true})),
            "stop" => assert!(s.interrupting(&"t1".into())),
            _ => assert!(s.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 13, scope: Scope::Foreground, event: AgentEvent::Disconnected { reason: DisconnectReason::Requested, detail: String::new(), resumable: true } })),
        }
        assert!(!s.status().compacting);
    }
}

#[test]
fn a_paused_agent_only_returns_after_progress_and_ignores_the_previous_run() {
    let (mut a, mut s) = live();
    a.set_worker_run_floor(SESSION, 3);
    for index in 0..2 {
        feed(&mut a, &mut s, 11, agent(index));
        feed(&mut a, &mut s, 12, json!({"type":"system","subtype":"task_notification","task_id":format!("w{index}"),"run_id":format!("r{index}"),"status":"failed","summary":"Usage limit reached"}));
    }
    assert_eq!(s.workers().active().agents, 0);
    feed(&mut a, &mut s, 13, assistant("send", json!([tool("msg", "SendMessage", json!({"to":"w0","message":"continue"}))])));
    assert_eq!(s.workers().get(&"w0".into()).unwrap().status, WorkerStatus::Paused);
    feed(&mut a, &mut s, 14, json!({"type":"system","subtype":"task_progress","task_id":"w0","run_id":"r0"}));
    assert_eq!(s.workers().active().agents, 1);
    feed(&mut a, &mut s, 15, json!({"type":"system","subtype":"task_started","task_id":"w1","run_id":"resumed","task_type":"local_agent"}));
    feed(&mut a, &mut s, 16, done(1));
    assert_eq!(s.workers().active().agents, 2);
    assert!(s.workers().all().iter().all(|w| w.run == 5 && w.ended_ms.is_none()));
    assert_eq!(s.workers().finished(WorkerKind::Agent).count(), 0);
}

#[test]
fn missing_live_input_receipt_after_result_expires_once_without_resubmitting() {
    let (mut a, mut s) = live();
    let message = NativeId::unique();
    let turn = s.status().turn_id().unwrap().clone();
    assert_eq!(cmd(&mut a, AgentCommand::Steer { turn, message: message.clone(), text: "follow".into(), attachments: vec![] }).lines.len(), 1);
    assert_eq!(a.response_deadline(), None);
    feed(&mut a, &mut s, 14, completed(1));
    let end = a.response_deadline().unwrap();
    let mut out = Outbox::default();
    a.expire_response(end, &mut out);
    a.expire_response(end, &mut out);
    rejected(&out, RejectReason::Unconfirmed);
    assert_eq!(out.events.len(), 1);
    assert!(out.lines.is_empty() && a.is_idle() && a.response_deadline().is_none());
}

#[test]
fn completed_followup_without_started_confirms_once_after_result() {
    let (mut a, mut s) = live();
    let message = NativeId::unique();
    let turn = s.status().turn_id().unwrap().clone();
    assert_eq!(cmd(&mut a, AgentCommand::Steer { turn, message: message.clone(), text: "follow".into(), attachments: vec![] }).lines.len(), 1);
    feed(&mut a, &mut s, 14, completed(1));
    let event = json!({"type":"command_lifecycle","command_uuid":message,"session_id":"0e1a1069-5a46-468b-a1fc-2499b14cc939","state":"completed"});
    let out = input(&mut a, event.clone());
    assert_eq!(out.events.len(), 1);
    assert!(matches!(&out.events[0].event, AgentEvent::MessageAccepted {key} if *key==message));
    assert!(input(&mut a, event).events.is_empty());
    assert!(a.response_deadline().is_none() && a.is_idle());
}
