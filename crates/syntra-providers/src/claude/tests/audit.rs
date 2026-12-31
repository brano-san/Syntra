use super::*;
use syntra_core::session::Change;
use syntra_core::transcript::Patch;

fn accepted(out: &Outbox) -> Vec<&str> {
    out.events
        .iter()
        .filter_map(|r| match &r.event {
            AgentEvent::MessageAccepted { key } => Some(key.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn steering_checks_turn_session_and_exact_replay_uuid() {
    let mut a = adapter();
    assert_eq!(a.launch().args.iter().filter(|arg| *arg == "--replay-user-messages").count(), 1);
    a.started(0, &mut Outbox::default());
    let ready = reply(&mut a, &json!("init"), json!({"claude_code_version":"2.1.211"}));
    assert!(matches!(&ready.events[0].event, AgentEvent::Ready(r) if r.capabilities.steer));
    let first = cmd(&mut a, send("question", Default::default()));
    let steer = |turn: &str, message: &str| AgentCommand::Steer { turn: turn.into(), message: message.into(), text: "message".into(), attachments: vec![] };
    let echo = |uuid: &Value| json!({"type":"user","uuid":uuid,"isReplay":true,"session_id":"0e1a1069-5a46-468b-a1fc-2499b14cc939","message":{"role":"user","content":"message"}});
    assert_eq!(accepted(&input(&mut a, echo(&parsed(&first.lines[0])["uuid"]))), ["question"]);
    input(&mut a, assistant("tool", json!([{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"demo"}}])));
    rejected(&cmd(&mut a, steer("old", "clarify")), RejectReason::StaleTurn);
    let line = cmd(&mut a, steer("t1", "clarify"));
    assert_eq!(line.lines[0].only_during, Some("t1".into()));
    assert!(accepted(&line).is_empty());
    assert!(accepted(&input(&mut a, echo(&json!("foreign")))).is_empty());
    let replay = echo(&parsed(&line.lines[0])["uuid"]);
    let mut other = replay.clone();
    other["session_id"] = json!("foreign");
    assert!(accepted(&input(&mut a, other)).is_empty());
    assert_eq!(accepted(&input(&mut a, replay.clone())), ["clarify"]);
    assert!(accepted(&input(&mut a, replay)).is_empty());
    assert_eq!(cmd(&mut a, steer("t1", "no-echo")).lines.len(), 1);
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let mut expired = Outbox::default();
    a.expire_response(a.response_deadline().unwrap(), &mut expired);
    assert!(expired.lines.is_empty() && a.is_idle());
    rejected(&expired, RejectReason::Unconfirmed);
    assert_eq!(accepted(&input(&mut a, echo(&json!("no-echo")))), ["no-echo"]);
    assert!(accepted(&input(&mut a, echo(&json!("no-echo")))).is_empty());
}

#[test]
fn a_late_follow_up_opens_its_own_turn_from_the_prompt_id_of_the_answer() {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    reply(&mut a, &json!("init"), json!({"claude_code_version":"2.1.347"}));
    let first = cmd(&mut a, send("question", Default::default()));
    let session = "0e1a1069-5a46-468b-a1fc-2499b14cc939";
    let answer = |id: &str, prompt: &Value| json!({"type":"assistant","uuid":id,"session_id":session,"user_message_uuid":prompt,"message":{"id":id,"content":[{"type":"text","text":"reply"}]}});
    assert_eq!(accepted(&input(&mut a, answer("a1", &parsed(&first.lines[0])["uuid"]))), ["question"]);
    cmd(&mut a, AgentCommand::Steer { turn: "t1".into(), message: "clarify".into(), text: "more".into(), attachments: vec![] });
    input(&mut a, json!({"type":"result","subtype":"success"}));
    assert!(input(&mut a, answer("a2", &json!("foreign"))).events.is_empty());
    let out = input(&mut a, answer("a3", &json!("clarify")));
    assert_eq!(accepted(&out), ["clarify"]);
    assert_eq!(out.events.iter().filter(|r| matches!(&r.event, AgentEvent::TurnStarted { origin: TurnOrigin::User { message }, .. } if message.as_str() == "clarify")).count(), 1);
    assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::TextFinished { text, .. } if text.as_ref() == "reply")));
}

#[test]
fn an_unread_follow_up_is_released_soon_after_stop_and_a_late_echo_still_confirms_it() {
    use std::time::{Duration, Instant};
    for stopped in [true, false] {
        let mut a = initialized();
        let uuid = written_prompt(&mut a, "question");
        let answer = json!({"type":"assistant","uuid":"a1","session_id":a.external.as_str(),"user_message_uuid":uuid,"message":{"id":"a1","content":[{"type":"text","text":"reply"}]}});
        assert_eq!(accepted(&input(&mut a, answer)), ["question"]);
        cmd(&mut a, AgentCommand::Steer { turn: "t1".into(), message: "clarify".into(), text: "more".into(), attachments: vec![] });
        if stopped {
            cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
        }
        input(&mut a, json!({"type":"result","subtype":"success"}));
        let mut out = Outbox::default();
        a.expire_response(Instant::now() + Duration::from_secs(4), &mut out);
        let released = |out: &Outbox| out.events.iter().filter(|r| matches!(&r.event, AgentEvent::CommandRejected { message: Some(key), reason: RejectReason::Unconfirmed, .. } if key.as_str() == "clarify")).count();
        assert_eq!(released(&out), usize::from(stopped));
        assert!(out.lines.iter().all(|line| line.message.is_none()));
        let echo = json!({"type":"user","uuid":"clarify","isReplay":true,"session_id":a.external.as_str(),"message":{"role":"user","content":"more"}});
        assert_eq!(accepted(&input(&mut a, echo)), ["clarify"], "{stopped}");
    }
}

fn apply(state: &mut SessionState, out: Outbox) {
    for r in out.events {
        state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 10, scope: r.scope, event: r.event });
    }
}

fn notification(index: usize) -> Value {
    json!({"type":"system","subtype":"task_notification","task_id":format!("task{index}"),"run_id":format!("run{index}"),"status":"completed"})
}

fn background(index: usize) -> Value {
    json!({"type":"result","subtype":"success","result_index":index,"origin":{"kind":"task-notification","runId":format!("run{index}")}})
}

fn written_prompt(a: &mut ClaudeAdapter, key: &str) -> Value {
    let mut out = cmd(a, send(key, Default::default()));
    assert_eq!(out.lines.len(), 1);
    a.written(&key.into(), &mut out);
    parsed(&out.lines[0])["uuid"].clone()
}

#[test]
fn third_review_only_human_or_absent_origin_can_confirm_without_uuid() {
    let mut accepted_origins = Vec::new();
    for kind in ["absent", "human", "task-notification", "auto-continuation", "peer", "coordinator", "channel", "unclassified", "future-kind", "missing-kind", "null"] {
        let mut a = initialized();
        let uuid = written_prompt(&mut a, "question");
        let mut frame = json!({"type":"result","subtype":"success","result_index":0});
        match kind {
            "absent" => {}
            "missing-kind" => frame["origin"] = json!({}),
            "null" => frame["origin"] = Value::Null,
            _ => frame["origin"] = json!({"kind":kind}),
        }
        let out = input(&mut a, frame.clone());
        assert!(out.lines.is_empty());
        if !accepted(&out).is_empty() {
            accepted_origins.push(kind);
        } else {
            assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::BackgroundTurn { .. })), "{kind}");
            frame["result_index"] = json!(1);
            frame["user_message_uuid"] = uuid;
            assert_eq!(accepted(&input(&mut a, frame)), ["question"], "{kind}");
        }
    }
    assert_eq!(accepted_origins, ["absent", "human"]);
}

#[test]
fn third_review_uuid_echo_disables_legacy_confirmation_for_this_connection() {
    for source in ["result", "assistant", "replay"] {
        for human in [true, false] {
            let mut a = initialized();
            let first = written_prompt(&mut a, "first");
            let mut end = json!({"type":"result","subtype":"success","result_index":0});
            let confirmation = match source {
                "replay" => json!({"type":"user","uuid":first,"isReplay":true,"session_id":a.external.as_str(),"message":{"role":"user"}}),
                "assistant" => json!({"type":"assistant","message":{"id":"answer","content":[]},"user_message_uuids":[first]}),
                _ => {
                    end["user_message_uuid"] = first;
                    end.clone()
                }
            };
            assert_eq!(accepted(&input(&mut a, confirmation)), ["first"]);
            if source != "result" {
                input(&mut a, end);
            }
            let next = written_prompt(&mut a, "next");
            let mut no_echo = json!({"type":"result","subtype":"success","result_index":1});
            if human {
                no_echo["origin"] = json!({"kind":"human"});
            }
            let out = input(&mut a, no_echo);
            assert!(accepted(&out).is_empty(), "{source}, human={human}");
            assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "next")));
            assert!(out.lines.is_empty() && a.is_idle());
            let late = input(&mut a, json!({"type":"result","subtype":"success","result_index":2,"user_message_uuid":next}));
            assert_eq!(accepted(&late), ["next"]);
        }
    }
}

#[test]
fn third_review_expired_legacy_prompt_cannot_confirm_its_successor() {
    let mut a = initialized();
    let first = written_prompt(&mut a, "q1");
    let mut expired = Outbox::default();
    a.expire_response(a.response_deadline().unwrap(), &mut expired);
    let next = written_prompt(&mut a, "q2");
    input(&mut a, json!({"type":"system","subtype":"init"}));
    let out = input(&mut a, json!({"type":"result","subtype":"success","result_index":0,"origin":{"kind":"human"}}));
    assert!(accepted(&out).is_empty());
    assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "q2")));
    assert!(a.is_idle() && out.lines.is_empty());
    for (index, key, uuid) in [(1, "q1", first), (2, "q2", next)] {
        let late = input(&mut a, json!({"type":"result","subtype":"success","result_index":index,"user_message_uuid":uuid}));
        assert_eq!(accepted(&late), [key]);
        assert!(late.lines.is_empty());
    }
}

#[test]
fn third_review_stale_notification_releases_legacy_prompt_without_moving_it() {
    for stopped in [false, true] {
        let mut a = initialized();
        input(&mut a, notification(0));
        written_prompt(&mut a, "question");
        input(&mut a, assistant("answer", json!([{"type":"text","text":"Reply"}])));
        let mut result = json!({"type":"result","subtype":"success"});
        if stopped {
            cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
            result["terminal_reason"] = json!("aborted_streaming");
        }
        let out = input(&mut a, result);
        assert!(a.is_idle() && a.response_deadline().is_none());
        assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::BackgroundTurn { .. } | AgentEvent::UserTurnConfirmed { .. })));
        assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "question")));
        assert!(accepted(&out).is_empty() && out.lines.is_empty());
    }
}

#[test]
fn followup_late_hook_result_confirms_the_original_prompt_and_shows_its_reason_once() {
    for late_start in [false, true] {
        let mut a = initialized();
        let prior = written_prompt(&mut a, "prior");
        input(&mut a, json!({"type":"result","result_index":0,"subtype":"success","user_message_uuid":prior}));
        input(&mut a, notification(1));
        let uuid = written_prompt(&mut a, "blocked");
        input(&mut a, background(1));
        let mut expired = Outbox::default();
        a.expire_response(a.response_deadline().unwrap(), &mut expired);
        assert!(matches!(&expired.events[0].event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "blocked"));
        assert!(a.is_idle());
        if late_start {
            input(&mut a, json!({"type":"system","subtype":"init"}));
        }
        let frame = json!({"type":"result","result_index":2,"subtype":"success","user_message_uuids":[uuid],"num_turns":0,"result":"Blocked by hook"});
        let out = input(&mut a, frame.clone());
        assert_eq!(accepted(&out), ["blocked"]);
        assert_eq!(out.events.iter().filter(|r| matches!(&r.event, AgentEvent::Notice { text, .. } if text == "Blocked by hook")).count(), 1);
        assert!(out.lines.is_empty() && a.is_idle());
        assert!(input(&mut a, frame).events.is_empty());
    }
}

#[test]
fn followup_background_wait_allows_slow_start_and_activity_renews_both_deadlines() {
    for after_background in [false, true] {
        let mut a = initialized();
        let uuid = written_prompt(&mut a, "slow");
        if after_background {
            input(&mut a, background(0));
        }
        let mut deadline = a.response_deadline().unwrap();
        assert!(deadline > Instant::now() + Duration::from_secs(110));
        for frame in [json!({"type":"system","subtype":"hook_progress","hook_event":"UserPromptSubmit"}), json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit"})] {
            std::thread::sleep(Duration::from_millis(2));
            input(&mut a, frame);
            assert!(a.response_deadline().unwrap() > deadline);
            let mut out = Outbox::default();
            a.expire_response(deadline, &mut out);
            assert!(out.events.is_empty());
            deadline = a.response_deadline().unwrap();
        }
        for frame in [json!({"type":"keep_alive"}), json!({"type":"system","subtype":"hook_progress","session_id":"other"}), json!({"type":"system","subtype":"init","session_id":"other"}), json!({"type":"system","subtype":"hook_progress","agent_id":"worker"})] {
            input(&mut a, frame);
            assert_eq!(a.response_deadline(), Some(deadline));
        }
        let start = if after_background { json!({"type":"stream_event","api_message_id":"slow","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}) } else { json!({"type":"system","subtype":"status","status":"compacting"}) };
        input(&mut a, start);
        assert!(a.response_deadline().is_none());
        assert_eq!(accepted(&input(&mut a, json!({"type":"result","subtype":"success","user_message_uuid":uuid}))), ["slow"]);
    }
}

#[test]
fn followup_legacy_result_requires_a_write_before_the_unambiguous_turn() {
    for (written, notified, expected) in [(true, false, true), (true, true, false), (false, false, false)] {
        let mut a = initialized();
        if notified {
            input(&mut a, notification(1));
        }
        cmd(&mut a, send("question", Default::default()));
        if written {
            a.written(&"question".into(), &mut Outbox::default());
        }
        input(&mut a, json!({"type":"system","subtype":"init"}));
        if !written {
            a.written(&"question".into(), &mut Outbox::default());
        }
        input(&mut a, assistant("answer", json!([{"type":"text","text":"Reply"}])));
        let result = input(&mut a, json!({"type":"result","subtype":"success","num_turns":1}));
        assert_eq!(accepted(&result).len(), usize::from(expected));
        let mut expired = Outbox::default();
        if let Some(deadline) = a.response_deadline() {
            a.expire_response(deadline, &mut expired);
        }
        assert!(a.is_idle() && result.lines.is_empty() && expired.lines.is_empty());
        assert_eq!(result.events.iter().chain(&expired.events).filter(|r| matches!(r.event, AgentEvent::MessageUnconfirmed { .. })).count(), usize::from(!expected));
    }
}

#[test]
fn followup_node_error_objects_keep_their_network_diagnosis_without_leaking_fields() {
    for (code, syscall, hint) in [("ECONNREFUSED", "connect", "network and proxy"), ("ENOTFOUND", "getaddrinfo", "network and proxy"), ("ECONNRESET", "read", "network and proxy"), ("ETIMEDOUT", "connect", "in time")] {
        let tail = format!("Error: {syscall} {code} private.invalid\n    at TCPConnectWrap.afterConnect [as oncomplete] (node:net:1637:16) {{\n  errno: -4078,\n  code: '{code}',\n  syscall: '{syscall}',\n  hostname: 'private.invalid',\n  address: '127.0.0.1',\n  port: 443\n}}\nNode.js v22.1.0");
        let mut out = Outbox::default();
        adapter().exited(Some(7), &tail, &mut out);
        assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::Disconnected { detail, .. } if detail.contains(hint) && !detail.contains("private") && !detail.contains("127.0.0.1"))), "{code}");
    }
    for tail in ["warning: connect ECONNREFUSED\nfatal: internal failure", "panic in src/ENOTFOUND.rs\n}", "fatal: internal failure\n  hostname: 'ECONNRESET'\n}", "code: 'ENOTFOUND'\n}\nfatal: internal failure"] {
        assert_eq!(crate::diagnostic::stderr_cause(tail), None);
    }
}

#[test]
fn claude_review_matching_uuid_wins_over_background_origin_even_on_stop() {
    for interrupted in [false, true] {
        let mut a = initialized();
        input(&mut a, notification(0));
        let uuid = parsed(&cmd(&mut a, send("question", Default::default())).lines[0])["uuid"].clone();
        input(&mut a, json!({"type":"system","subtype":"init"}));
        input(&mut a, assistant("reply", json!([{"type":"text","text":"Answer"}])));
        let mut result = background(0);
        result["user_message_uuids"] = json!(["other", uuid]);
        if interrupted {
            cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
            result["terminal_reason"] = json!("aborted_tools");
            result["is_error"] = json!(true);
        }
        let out = input(&mut a, result.clone());
        assert_eq!(accepted(&out), ["question"]);
        assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::UserTurnConfirmed { .. })));
        assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::BackgroundTurn { .. })));
        assert!(input(&mut a, result).events.is_empty());
        assert!(a.response_deadline().is_none());
        assert_eq!(cmd(&mut a, send("next", Default::default())).lines.len(), 1);
    }
}

#[test]
fn claude_review_stale_notification_cannot_delay_uuid_confirmation() {
    for init in [false, true] {
        let mut a = initialized();
        input(&mut a, notification(0));
        let uuid = parsed(&cmd(&mut a, send("question", Default::default())).lines[0])["uuid"].clone();
        if init {
            input(&mut a, json!({"type":"system","subtype":"init"}));
        }
        let mut first = assistant("reply", json!([{"type":"text","text":"Answer"}]));
        first["user_message_uuid"] = uuid;
        assert_eq!(accepted(&input(&mut a, first)), ["question"]);
        assert!(accepted(&input(&mut a, background(0))).is_empty());
        assert!(a.is_idle());
    }
}

#[test]
fn claude_review_no_echo_after_background_or_hook_releases_once_without_retry() {
    for scenario in ["legacy", "hook", "interrupted", "foreign"] {
        let mut a = initialized();
        let mut state = SessionState::new(SESSION, Default::default());
        state.connecting(CONNECTION);
        state.queue_message(0, "question".into(), "Question".into(), vec![], false);
        apply(&mut state, input(&mut a, notification(0)));
        assert_eq!(cmd(&mut a, send("question", Default::default())).lines.len(), 1);
        apply(&mut state, input(&mut a, json!({"type":"system","subtype":"init"})));
        let mut result = background(0);
        match scenario {
            "hook" => apply(&mut state, input(&mut a, json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit","exit_code":2}))),
            "interrupted" => {
                cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
                result["terminal_reason"] = json!("aborted_streaming");
                result["is_error"] = json!(true);
            }
            "foreign" => result["user_message_uuid"] = json!("someone-else"),
            _ => {}
        }
        let end = input(&mut a, result);
        assert!(accepted(&end).is_empty() && end.lines.is_empty());
        apply(&mut state, end);
        let deadline = a.response_deadline().unwrap();
        let mut expired = Outbox::default();
        a.expire_response(deadline - std::time::Duration::from_millis(1), &mut expired);
        assert!(expired.events.is_empty());
        a.expire_response(deadline, &mut expired);
        a.expire_response(deadline, &mut expired);
        assert!(expired.lines.is_empty() && accepted(&expired).is_empty());
        assert_eq!(expired.events.len(), 1);
        apply(&mut state, expired);
        assert!(matches!(state.transcript().live().last().unwrap().body, Body::User { delivery: Delivery::Unconfirmed, .. }));
        assert!(a.is_idle() && a.response_deadline().is_none());
        assert_eq!(cmd(&mut a, send("next", Default::default())).lines.len(), 1);
    }
}

#[test]
fn claude_review_unanswered_write_expires_without_retargeting_a_late_echo() {
    let mut a = initialized();
    let first = parsed(&cmd(&mut a, send("question", Default::default())).lines[0]);
    let mut out = Outbox::default();
    a.written(&"question".into(), &mut out);
    input(&mut a, json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit","exit_code":2}));
    let deadline = a.response_deadline().unwrap();
    a.expire_response(deadline, &mut out);
    assert!(matches!(&out.events[0].event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "question"));
    assert!(a.is_idle() && out.lines.is_empty());
    let next = parsed(&cmd(&mut a, send("next", Default::default())).lines[0]);
    let mut late = background(0);
    late["user_message_uuid"] = first["uuid"].clone();
    assert_eq!(accepted(&input(&mut a, late)), ["question"]);
    let deadline = a.response_deadline().unwrap();
    input(&mut a, json!({"type":"system","subtype":"init"}));
    let mut expired = Outbox::default();
    a.expire_response(deadline, &mut expired);
    assert!(expired.events.is_empty());
    assert_eq!(accepted(&input(&mut a, json!({"type":"result","subtype":"success","result_index":1,"user_message_uuid":next["uuid"]}))), ["next"]);
    assert!(a.is_idle());
}

#[test]
fn claude_review_separate_hook_result_after_background_stop_frees_the_prompt() {
    for echo in [false, true] {
        let mut a = initialized();
        input(&mut a, notification(0));
        let request = parsed(&cmd(&mut a, send("question", Default::default())).lines[0]);
        input(&mut a, json!({"type":"system","subtype":"init"}));
        cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
        let mut stopped = background(0);
        stopped["terminal_reason"] = json!("aborted_streaming");
        let out = input(&mut a, stopped);
        assert!(accepted(&out).is_empty() && out.lines.is_empty());
        let deadline = a.response_deadline().unwrap();
        let mut result = json!({"type":"result","result_index":1,"subtype":"success","num_turns":0,"result":"Blocked by hook"});
        if echo {
            result["user_message_uuid"] = request["uuid"].clone();
        }
        let mut out = input(&mut a, result);
        a.expire_response(deadline, &mut out);
        assert_eq!(accepted(&out).len(), usize::from(echo));
        assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::MessageUnconfirmed { .. })).count(), usize::from(!echo));
        assert_eq!(out.events.iter().filter(|e| matches!(&e.event, AgentEvent::Notice { text, .. } if text == "Blocked by hook")).count(), 1);
        assert!(out.lines.is_empty() && a.is_idle());
        assert_eq!(cmd(&mut a, send("next", Default::default())).lines.len(), 1);
    }
}

#[test]
fn claude_review_empty_notifications_do_not_move_or_record_the_question() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for i in 0..3 {
        apply(&mut state, input(&mut a, notification(i)));
    }
    state.queue_message(0, "question".into(), "Question".into(), vec![], false);
    let uuid = parsed(&cmd(&mut a, send("question", Default::default())).lines[0])["uuid"].clone();
    for i in 0..3 {
        apply(&mut state, input(&mut a, json!({"type":"system","subtype":"init"})));
        let mut result = background(i);
        if i < 2 {
            result["num_turns"] = json!(0);
            result["result"] = json!("");
        } else {
            apply(&mut state, input(&mut a, assistant("reply", json!([{"type":"text","text":"Background"}]))));
        }
        apply(&mut state, input(&mut a, result));
    }
    let batch = state.take_batch().unwrap();
    assert_eq!(batch.changes.iter().filter(|c| matches!(c, Change::Turn(_))).count(), 1);
    assert_eq!(state.status().finished_turns, 1);
    assert_eq!(state.transcript().len(), 3);
    let deadline = a.response_deadline().unwrap();
    apply(&mut state, input(&mut a, json!({"type":"system","subtype":"init"})));
    let mut expired = Outbox::default();
    a.expire_response(deadline, &mut expired);
    assert!(expired.events.is_empty());
    let answer = input(&mut a, json!({"type":"result","subtype":"success","result_index":3,"user_message_uuid":uuid}));
    assert_eq!(accepted(&answer), ["question"]);
    assert!(a.response_deadline().is_none());
}

#[test]
fn background_turn_cannot_take_a_written_prompt() {
    for field in ["user_message_uuid", "user_message_uuids", "legacy"] {
        let mut a = initialized();
        let mut state = SessionState::new(SESSION, Default::default());
        state.connecting(CONNECTION);
        apply(&mut state, input(&mut a, json!({"type":"system","subtype":"task_notification","task_id":"task","run_id":"run","status":"completed"})));
        state.queue_message(1, "question".into(), "Question".into(), vec![], false);
        let line = cmd(&mut a, send("question", Default::default()));
        a.written(&"question".into(), &mut Outbox::default());
        let uuid = parsed(&line.lines[0])["uuid"].clone();
        assert_eq!(uuid.as_str().unwrap().len(), 36);
        for frame in [json!({"type":"system","subtype":"init"}), assistant("one", json!([{"type":"text","text":"Background"}])), json!({"type":"result","subtype":"success","result_index":0,"origin":{"kind":"task-notification","runId":"run"}})] {
            let out = input(&mut a, frame);
            assert!(accepted(&out).is_empty() && out.lines.is_empty());
            apply(&mut state, out);
        }
        let batch = state.take_batch().unwrap();
        assert!(batch.changes.iter().any(|c| matches!(c, Change::Turn(t) if t.user_prompt == Some(false))));
        assert!(!a.is_idle());
        apply(&mut state, input(&mut a, json!({"type":"system","subtype":"init"})));
        apply(&mut state, input(&mut a, assistant("two", json!([{"type":"text","text":"Answer"}]))));
        let mut frame = json!({"type":"result","subtype":"success","result_index":1});
        match field {
            "user_message_uuid" => frame[field] = uuid,
            "user_message_uuids" => frame[field] = json!(["other", uuid]),
            _ => {}
        }
        let out = input(&mut a, frame.clone());
        assert_eq!(accepted(&out), ["question"]);
        assert!(out.lines.is_empty());
        apply(&mut state, out);
        assert!(input(&mut a, frame).events.is_empty());
        let rows: Vec<_> = state
            .transcript()
            .live()
            .filter_map(|b| match &b.body {
                Body::User { text, delivery: Delivery::Accepted, .. } => Some(text.as_ref()),
                Body::Assistant { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(rows, ["Background", "Question", "Answer"]);
        assert!(state.take_batch().unwrap().changes.iter().any(|c| matches!(c, Change::Turn(t) if t.user_prompt == Some(true) && t.first == 2)));
        assert!(a.is_idle());
    }
}

#[test]
fn only_matching_user_uuid_confirms_the_turn_once() {
    let mut a = initialized();
    let line = cmd(&mut a, send("key", Default::default()));
    let uuid = parsed(&line.lines[0])["uuid"].clone();
    let out = input(&mut a, json!({"type":"result","result_index":0,"subtype":"success","user_message_uuid":"different"}));
    assert!(accepted(&out).is_empty());
    let mut response = assistant("answer", json!([{"type":"text","text":"Confirmed"}]));
    response["user_message_uuid"] = uuid.clone();
    assert_eq!(accepted(&input(&mut a, response)), ["key"]);
    assert!(accepted(&input(&mut a, json!({"type":"result","subtype":"success","result_index":1,"user_message_uuids":[uuid]}))).is_empty());
    assert!(a.is_idle());
}

#[test]
fn blocked_prompt_has_one_visible_reason_and_no_duplicate_text() {
    for (message, result, expected) in [(false, "Blocked by hook", 1), (true, "Normal answer", 0), (false, "   ", 0), (false, "authorization: private", 0)] {
        let mut a = initialized();
        cmd(&mut a, send("key", Default::default()));
        if message {
            input(&mut a, assistant("m", json!([{"type":"text","text":result}])));
        }
        let out = input(&mut a, json!({"type":"result","subtype":"success","num_turns":0,"result":result}));
        assert_eq!(out.events.iter().filter(|e| matches!(&e.event, AgentEvent::Notice { text, .. } if text == result)).count(), expected);
        assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::TextFinished { .. })));
    }
}

fn usage(out: Outbox) -> TurnUsage {
    out.events.into_iter().find_map(|e| if let AgentEvent::TurnUsage { usage, .. } = e.event { Some(usage) } else { None }).unwrap()
}

#[test]
fn recorded_model_totals_include_internal_calls_agents_and_interruptions() {
    for (index, totals) in [(3, vec![29238]), (1, vec![124207]), (0, vec![105889, 104240, 40781, 41202])] {
        let recorded = replay(FIXTURES[index], 17, 2);
        let mut last = HashMap::new();
        let mut increments = Vec::new();
        for (scope, e) in recorded.events {
            if let (Scope::Foreground, AgentEvent::TurnUsage { turn, usage }) = (scope, e) {
                let total = usage.token_count().unwrap();
                increments.push(total - last.insert(turn, total).unwrap_or_default());
                assert_eq!(usage.usage_source, Some(UsageSource::ModelTotals));
                if index == 0 && increments.len() == 2 {
                    assert_eq!(usage.main_agent_tokens, Some(79722));
                }
            }
        }
        assert_eq!(increments, totals);
        assert_eq!(last.values().sum::<u64>(), totals.iter().sum::<u64>());
    }
}

#[test]
fn multi_model_results_sum_once_and_missing_totals_mark_partial_turns() {
    let mut a = initialized();
    let frame = json!({"type":"result","subtype":"success","result_index":0,"modelUsage":{"m":{"inputTokens":9999}},
        "usage":{"input_tokens":2,"output_tokens":4},
        "model_usage_since_last_result":{"a":{"inputTokens":2,"outputTokens":4,"cacheReadInputTokens":0,"cacheCreationInputTokens":0},
            "b":{"inputTokens":10,"outputTokens":20,"cacheReadInputTokens":30,"cacheCreationInputTokens":40}}});
    let u = usage(input(&mut a, frame.clone()));
    assert_eq!((u.token_count(), u.main_agent_tokens, u.cached_input, u.cache_write), (Some(106), Some(6), Some(30), Some(40)));
    assert!(input(&mut a, frame).events.is_empty());
    input(&mut a, json!({"type":"system","subtype":"init"}));
    input(&mut a, json!({"type":"system","subtype":"task_started","task_id":"w","task_type":"local_agent","is_backgrounded":false}));
    input(&mut a, json!({"type":"system","subtype":"task_notification","task_id":"w","status":"completed"}));
    let u = usage(input(&mut a, json!({"type":"result","subtype":"success","usage":{"input_tokens":2,"output_tokens":2}})));
    assert!(u.partial && u.token_count().is_none());
    assert_eq!(u.main_agent_tokens, Some(4));
}

#[test]
fn aborted_tools_and_streams_are_interruptions_without_a_measured_zero() {
    for reason in ["aborted_tools", "aborted_streaming"] {
        let mut a = initialized();
        let out = input(&mut a, json!({"type":"result","terminal_reason":reason,"is_error":true,"usage":{"input_tokens":0,"output_tokens":0}}));
        assert!(matches!(out.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
        let u = usage(out);
        assert!(u.partial && u.token_count().is_none());
    }
}

#[test]
fn supersedes_replaces_only_the_named_reply_in_this_stream_and_turn() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    let reply = |uuid: &str, old: &[&str]| json!({"type":"assistant","uuid":uuid,"supersedes":old,"message":{"id":uuid,"content":[{"type":"text","text":uuid}]}});
    apply(&mut state, input(&mut a, reply("past", &[])));
    apply(&mut state, input(&mut a, json!({"type":"result","subtype":"success"})));
    apply(&mut state, input(&mut a, reply("stale", &[])));
    state.take_batch();
    let mut worker = reply("child", &["stale"]);
    worker["agent_id"] = json!("worker");
    apply(&mut state, input(&mut a, worker));
    assert_eq!(rows(state.transcript()), ["text", "text"]);
    apply(&mut state, input(&mut a, reply("new", &["stale", "past", "child"])));
    let visible: Vec<_> = state
        .transcript()
        .live()
        .filter_map(|b| match &b.body {
            Body::Assistant { text, .. } if !text.is_empty() => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(visible, ["past", "new"]);
    assert_eq!(rows(state.stream(&"worker".into()).unwrap()), ["text"]);
    assert!(state.take_batch().unwrap().changes.iter().any(|c| matches!(c, Change::Block { patch: Patch::Put { block, meta }, .. } if block.id.0 == 1 && meta.bytes == 0)));
}

#[test]
fn stderr_hints_require_explicit_final_errors_and_never_repeat_stderr() {
    for (stderr, hint) in [
        ("panic at src/network/mod.rs", "Check the CLI"),
        ("fault /home/u/network-tools/a.js", "Check the CLI"),
        ("warning: request timed out\nfatal: internal failure", "Check the CLI"),
        ("private/model not found", "Check the CLI"),
        ("fatal: connection refused\n", "network and proxy"),
        ("error: unknown option '--forward-subagent-text'", "2.1.211"),
    ] {
        let mut out = Outbox::default();
        adapter().exited(Some(23), stderr, &mut out);
        let AgentEvent::Disconnected { detail, .. } = &out.events[0].event else { panic!() };
        assert!(detail.contains(hint) && detail.contains("23") && !detail.contains(stderr));
        if hint == "2.1.211" {
            assert!(detail.contains("Update Claude Code") && detail.contains("Обновите Claude Code"));
        }
    }
    assert!(crate::diagnostic::cause("timeout").is_some());
}

#[test]
fn claude_review_sign_in_and_update_survive_trailing_stderr() {
    let tail = format!("authentication required\n{}", "help\n".repeat(20));
    assert_eq!(crate::diagnostic::stderr_cause(&tail), crate::diagnostic::http(401));
    assert_eq!(crate::diagnostic::stderr_cause("warning: authentication required\ninternal error"), None);
    for (tail, reason, hint) in [
        ("Not logged in\nRun claude auth login", DisconnectReason::SignedOut, "Sign in again"),
        ("API Error: 401 authentication_error\nNode.js v22.1.0", DisconnectReason::SignedOut, "Sign in again"),
        ("error: unknown option '--forward-subagent-text'\nUsage: claude\nmore\nhelp\nends", DisconnectReason::ProcessExited, "Update Claude Code"),
        ("warning: unknown option '--forward-subagent-text'\nfatal: internal failure", DisconnectReason::ProcessExited, "Check the CLI"),
        ("panic /home/not_logged_in/file.rs", DisconnectReason::ProcessExited, "Check the CLI"),
    ] {
        let mut out = Outbox::default();
        adapter().exited(Some(7), tail, &mut out);
        assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::Disconnected { reason: got, detail, .. } if *got == reason && detail.contains(hint) && !detail.contains(tail))), "{tail}");
    }
}

#[test]
fn claude_review_stack_and_warning_lines_do_not_mask_explicit_network_errors() {
    for (tail, hint) in [
        ("Error: connect ECONNREFUSED 127.0.0.1\n    at connect (node:net:1:2)\nNode.js v22.1.0", "network and proxy"),
        ("read ECONNRESET\nWarning: timeout", "network and proxy"),
        ("connect ETIMEDOUT\n    at Socket.connect", "in time"),
        ("getaddrinfo ENOTFOUND example.invalid", "network and proxy"),
        ("warning: connection refused\nfatal: internal failure", "Check the CLI"),
        ("connection refused\nfatal: unexpected state", "Check the CLI"),
        ("panic at src/ECONNREFUSED.rs", "Check the CLI"),
        ("panic in network-tools\n    at timeout (src/network/mod.rs:2)", "Check the CLI"),
    ] {
        let mut out = Outbox::default();
        adapter().exited(Some(7), tail, &mut out);
        assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::Disconnected { detail, .. } if detail.contains(hint) && !detail.contains(tail))), "{tail}");
    }
}

fn expired_prompt(a: &mut ClaudeAdapter, key: &str) -> Value {
    let uuid = written_prompt(a, key);
    let mut expired = Outbox::default();
    a.expire_response(a.response_deadline().unwrap(), &mut expired);
    assert!(matches!(&expired.events[..], [event] if matches!(&event.event, AgentEvent::MessageUnconfirmed { key: unconfirmed } if unconfirmed.as_str() == key)));
    uuid
}

fn confirmed(out: &Outbox) -> Vec<(&str, &str)> {
    out.events.iter().filter_map(|r| if let AgentEvent::UserTurnConfirmed { turn, message } = &r.event { Some((turn.as_str(), message.as_str())) } else { None }).collect()
}

fn ended(out: &Outbox) -> Vec<&str> {
    out.events.iter().filter_map(|r| if let AgentEvent::TurnEnded { turn, .. } = &r.event { Some(turn.as_str()) } else { None }).collect()
}

#[test]
fn a_turn_answering_an_earlier_prompt_keeps_its_owner_while_another_prompt_waits() {
    for opened in [false, true] {
        for source in ["assistant", "stream_event", "result"] {
            for replay in ["during", "after", "never"] {
                let label = format!("opened={opened} source={source} replay={replay}");
                let mut a = initialized();
                let first = expired_prompt(&mut a, "first");
                let second = written_prompt(&mut a, "second");
                let echo = json!({"type":"user","uuid":second,"isReplay":true,"session_id":a.external.as_str(),"message":{"role":"user"}});
                if opened {
                    input(&mut a, json!({"type":"system","subtype":"init"}));
                }
                if source != "result" {
                    let answer = match source {
                        "assistant" => json!({"type":"assistant","message":{"id":"one","content":[{"type":"text","text":"First"}]},"user_message_uuid":first}),
                        _ => json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"one"}},"user_message_uuid":first}),
                    };
                    let out = input(&mut a, answer);
                    assert_eq!(accepted(&out), ["first"], "{label}");
                    assert_eq!(confirmed(&out), [("t1", "first")], "{label}");
                }
                if replay == "during" && source != "result" {
                    let out = input(&mut a, echo.clone());
                    assert_eq!(accepted(&out), ["second"], "{label}");
                    assert!(confirmed(&out).is_empty(), "{label}");
                }
                let out = input(&mut a, json!({"type":"result","subtype":"success","result_index":0,"user_message_uuid":first}));
                if source == "result" {
                    assert_eq!(confirmed(&out), [("t1", "first")], "{label}");
                }
                assert_eq!(ended(&out), ["t1"], "{label}");
                assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::BackgroundTurn { .. })), "{label}");
                if replay == "after" {
                    assert_eq!(accepted(&input(&mut a, echo)), ["second"], "{label}");
                }
                input(&mut a, json!({"type":"system","subtype":"init"}));
                let out = input(&mut a, json!({"type":"assistant","message":{"id":"two","content":[{"type":"text","text":"Second"}]},"user_message_uuid":second}));
                assert_eq!(confirmed(&out), [("t2", "second")], "{label}");
                assert_eq!(ended(&input(&mut a, json!({"type":"result","subtype":"success","result_index":1,"user_message_uuid":second}))), ["t2"], "{label}");
                assert!(a.is_idle(), "{label}");
            }
        }
    }
}

#[test]
fn an_unconfirmed_prompt_replayed_during_another_turn_stays_known_until_its_own_turn() {
    for answered_together in [false, true] {
        let mut a = initialized();
        let first = expired_prompt(&mut a, "first");
        let second = expired_prompt(&mut a, "second");
        assert_eq!(confirmed(&input(&mut a, json!({"type":"assistant","message":{"id":"one","content":[]},"user_message_uuid":first}))), [("t1", "first")]);
        let echo = json!({"type":"user","uuid":second,"isReplay":true,"session_id":a.external.as_str(),"message":{"role":"user"}});
        assert_eq!(accepted(&input(&mut a, echo.clone())), ["second"]);
        assert!(input(&mut a, echo).events.is_empty());
        let named = if answered_together { json!([first, second]) } else { json!([first]) };
        let out = input(&mut a, json!({"type":"result","subtype":"success","result_index":0,"user_message_uuids":named}));
        assert_eq!(ended(&out), ["t1"]);
        assert!(confirmed(&out).is_empty());
        assert_eq!(a.late_prompts.len(), usize::from(!answered_together));
        if !answered_together {
            assert_eq!(confirmed(&input(&mut a, json!({"type":"assistant","message":{"id":"two","content":[]},"user_message_uuid":second}))), [("t2", "second")]);
            assert!(a.late_prompts.is_empty());
        }
    }
}

#[test]
fn a_result_shared_by_two_prompts_leaves_no_turn_to_wait_for() {
    for written in [false, true] {
        for replayed in [false, true] {
            let label = format!("written={written} replayed={replayed}");
            let mut a = initialized();
            let first = expired_prompt(&mut a, "first");
            let second = if written { written_prompt(&mut a, "second") } else { expired_prompt(&mut a, "second") };
            input(&mut a, json!({"type":"assistant","message":{"id":"one","content":[]},"user_message_uuid":first}));
            if replayed {
                let echo = json!({"type":"user","uuid":second,"isReplay":true,"session_id":a.external.as_str(),"message":{"role":"user"}});
                assert_eq!(accepted(&input(&mut a, echo)), ["second"], "{label}");
            }
            let result = json!({"type":"result","subtype":"success","result_index":0,"user_message_uuids":[first, second]});
            assert_eq!(ended(&input(&mut a, result.clone())), ["t1"], "{label}");
            for late in [json!({"type":"system","subtype":"init"}), json!({"type":"assistant","message":{"id":"two","content":[]},"user_message_uuid":second}), json!({"type":"assistant","message":{"id":"three","content":[]}}), result] {
                assert!(input(&mut a, late).events.is_empty(), "{label}");
            }
            assert!(a.is_idle(), "{label}");
            let next = written_prompt(&mut a, "next");
            assert_eq!(accepted(&input(&mut a, json!({"type":"result","subtype":"success","result_index":1,"user_message_uuid":next}))), ["next"], "{label}");
        }
    }
}
