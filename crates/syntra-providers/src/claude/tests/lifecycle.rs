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
    let sent = cmd(&mut a, send("root", Default::default()));
    assert_eq!(sent.lines.len(), 1);
    feed(&mut a, &mut state, 10, json!({"type":"system","subtype":"init","user_message_uuid":parsed(&sent.lines[0])["uuid"]}));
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
fn terminal_result_with_orphaned_notifications_does_not_leave_a_live_turn() {
    let (mut a, mut s) = live();
    feed(&mut a, &mut s, 12, agent(1));
    feed(&mut a, &mut s, 13, done(1));
    feed(&mut a, &mut s, 14, assistant("answer", json!([{"type":"text","text":"Done"}])));
    assert!(a.response_deadline().is_none());
    feed(&mut a, &mut s, 15, completed(0));
    let deadline = a.response_deadline().unwrap();
    let mut out = Outbox::default();
    a.expire_response(deadline, &mut out);
    for event in out.events {
        s.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 3015, scope: event.scope, event: event.event });
    }
    assert_eq!(s.status().last_outcome, Some(TurnOutcome::Completed));
    assert_eq!(s.workers().active().agents, 0);
    feed(&mut a, &mut s, 3016, assistant("late", json!([{"type":"text","text":"Late"}])));
    feed(&mut a, &mut s, 3017, completed(0));
    assert_eq!(s.status().finished_turns, 1);
    assert!(a.is_idle() && s.status().turn.is_none());
}

#[test]
fn an_agent_that_finishes_during_the_wait_restarts_it_and_keeps_its_answer_in_the_parent_turn() {
    let (mut a, mut s) = live();
    for index in 1..=2 {
        feed(&mut a, &mut s, 12, agent(index));
    }
    feed(&mut a, &mut s, 13, assistant("started", json!([{"type":"text","text":"Started"}])));
    feed(&mut a, &mut s, 14, completed(0));
    let first = a.response_deadline().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    feed(&mut a, &mut s, 2990, done(1));
    let mut out = Outbox::default();
    a.expire_response(first, &mut out);
    assert!(out.events.is_empty());
    for index in 1..=2 {
        feed(&mut a, &mut s, 3010, done(index));
        feed(&mut a, &mut s, 3020, json!({"type":"system","subtype":"init"}));
        feed(&mut a, &mut s, 3030, assistant(&format!("after{index}"), json!([{"type":"text","text":format!("Agent {index} finished")}])));
        let mut result = completed(index);
        result["origin"] = json!({"kind":"task-notification","runId":format!("r{index}")});
        feed(&mut a, &mut s, 3040, result);
        assert_eq!(s.status().finished_turns, u32::from(index == 2));
    }
    assert!(s.transcript().live().any(|b| matches!(&b.body, Body::Assistant { text, .. } if text == "Agent 1 finished")));
    assert!(a.is_idle() && a.response_deadline().is_none());
}

#[test]
fn read_only_context_coalesces_retries_once_and_drops_stale_responses() {
    let mut a = initialized();
    let mut out = Outbox::default();
    assert!(a.refresh_context(SESSION, &mut out));
    assert!(a.refresh_context(SESSION, &mut out));
    assert_eq!(out.lines.len(), 1);
    let first = parsed(&out.lines[0]);
    assert_eq!(first["request"]["subtype"], "get_context_usage");
    let deadline = a.response_deadline().unwrap();
    reply(&mut a, &first["request_id"], json!({"maxTokens":100}));
    a.expire_response(deadline, &mut out);
    assert_eq!(out.lines.len(), 2);
    let second = parsed(&out.lines[1]);
    let valid = json!({"maxTokens":100,"totalTokens":15,"apiUsage":{"input_tokens":8000}});
    let answer = reply(&mut a, &second["request_id"], valid.clone());
    assert!(answer.events.iter().any(|ev| matches!(ev.event, AgentEvent::Context(ContextUsage { used_tokens: 15, window_tokens: Some(100) }))));
    assert!(a.response_deadline().is_none());
    assert!(a.refresh_context(SESSION, &mut out));
    let old = parsed(&out.lines[2]);
    cmd(&mut a, send("new", Default::default()));
    assert!(reply(&mut a, &old["request_id"], valid).events.is_empty());
    assert!(a.response_deadline().is_none());
    assert!(!a.refresh_context(SESSION, &mut out));
}

#[test]
fn retry_is_explicit_and_late_interrupt_ack_does_not_end_the_new_attempt() {
    let (mut a, mut s) = live();
    let turn = s.status().turn.as_ref().unwrap().id.clone();
    let interrupt = AgentCommand::Interrupt { turn: turn.clone() };
    let first = parsed(&cmd(&mut a, interrupt.clone()).lines[0]);
    let mut probe = Outbox::default();
    a.probe_turn(SESSION, &turn, &mut probe);
    assert_eq!(parsed(&probe.lines[0])["request"]["subtype"], "get_status");
    assert!(cmd(&mut a, interrupt.clone()).lines.is_empty());
    a.retry_interrupt(SESSION, &turn);
    assert_eq!(cmd(&mut a, interrupt).lines.len(), 1);
    assert!(reply(&mut a, &first["request_id"], json!({})).events.is_empty());
    feed(&mut a, &mut s, 12000, completed(0));
    assert_eq!(s.status().last_outcome, Some(TurnOutcome::Completed));
    assert!(a.is_idle());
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
                    let usage = summary.usage.unwrap();
                    assert!(usage.partial);
                    assert_eq!(usage.main_agent_tokens, Some(306));
                    assert_eq!(usage.token_count(), None);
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

#[test]
fn delayed_worker_result_cannot_complete_a_subsequent_user_turn() {
    for (snapshot, identified) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut a, mut s) = live();
        feed(&mut a, &mut s, 12, agent(1));
        feed(&mut a, &mut s, 15, completed(0));
        let mut out = Outbox::default();
        a.expire_response(a.response_deadline().unwrap(), &mut out);
        for event in out.events {
            s.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 3015, scope: event.scope, event: event.event });
        }
        assert_eq!(s.status().finished_turns, 1);
        assert_eq!(s.workers().active().agents, 1);
        if snapshot {
            feed(&mut a, &mut s, 4000, json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}));
            assert_eq!(s.workers().active().agents, 0);
        }
        s.queue_message(4500, "next".into(), "second".into(), vec![], false);
        let sent = cmd(&mut a, send("next", Default::default()));
        assert_eq!(sent.lines.len(), 1);
        let prompt = parsed(&sent.lines[0])["uuid"].clone();
        let mut init = json!({"type":"system","subtype":"init"});
        if identified {
            init["user_message_uuid"] = prompt.clone();
        }
        feed(&mut a, &mut s, 5000, init);
        feed(&mut a, &mut s, 5001, assistant("next-answer", json!([{"type":"text","text":"Second started"}])));
        let active = s.status().turn.clone();
        assert!(active.is_some());
        feed(&mut a, &mut s, 9000, done(1));
        feed(&mut a, &mut s, 9001, json!({"type":"system","subtype":"init"}));
        let mut result = completed(1);
        result["origin"] = json!({"kind":"task-notification","runId":"r1"});
        feed(&mut a, &mut s, 9003, result);
        assert_eq!(s.status().turn, active);
        assert_eq!(s.status().finished_turns, 1);
        let mut end = completed(2);
        if !identified {
            end["user_message_uuid"] = prompt;
            end["origin"] = json!({"kind":"task-notification","runId":"r1"});
        }
        feed(&mut a, &mut s, 9004, end);
        assert!(matches!(s.transcript().live().filter(|b| matches!(b.body, Body::User { .. })).last().unwrap().body, Body::User { delivery: Delivery::Accepted, .. }));
        assert_eq!(s.status().finished_turns, 2);
        assert_eq!(s.workers().active().agents, 0);
    }
}

#[test]
fn lost_mode_acknowledgement_ignores_late_grant_and_rechecks_before_sending() {
    let (mut a, mut s) = live();
    let turn = a.turn(&Scope::Foreground).unwrap().clone();
    let grant = cmd(&mut a, AgentCommand::ChangePermission { turn, mode: PermissionMode::Full, request: 52 });
    let id = parsed(&grant.lines[0])["request_id"].clone();
    let mut out = Outbox::default();
    a.expire_response(a.response_deadline().unwrap(), &mut out);
    assert!(matches!(out.events.last().unwrap().event, AgentEvent::CommandResult { request: 52, rows: None }));
    assert!(reply(&mut a, &id, json!({"mode":"bypassPermissions"})).events.is_empty());
    assert_eq!(a.applied.permissions, PermissionMode::Ask);
    feed(&mut a, &mut s, 12000, completed(0));
    let next = cmd(&mut a, send("next", Default::default()));
    let line = parsed(&next.lines[0]);
    assert_eq!(line["request"]["subtype"], "set_permission_mode");
    assert_eq!(line["request"]["mode"], "default");
    assert_eq!(next.lines.len(), 1);
    let response = reply(&mut a, &line["request_id"], json!({"mode":"default"}));
    assert_eq!(parsed(&response.lines[0])["type"], "user");
}
