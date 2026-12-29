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
fn steering_probe_checks_version_turn_and_exact_replay_uuid() {
    for (enabled, version, supported) in [(false, "2.1.347", false), (true, "2.1.211", false), (true, "2.1.347", true)] {
        let mut a = adapter();
        if enabled {
            a.enable_steering_probe();
        }
        assert_eq!(a.launch().args.iter().any(|arg| arg == "--replay-user-messages"), enabled);
        a.started(0, &mut Outbox::default());
        let ready = reply(&mut a, &json!("init"), json!({"claude_code_version":version}));
        assert!(matches!(&ready.events[0].event, AgentEvent::Ready(r) if r.capabilities.steer == supported));
        if !supported {
            continue;
        }
        let first = cmd(&mut a, send("question", Default::default()));
        let echo = |uuid: &Value| json!({"type":"user","uuid":uuid,"isReplay":true,"session_id":"0e1a1069-5a46-468b-a1fc-2499b14cc939","message":{"role":"user","content":"message"}});
        assert_eq!(accepted(&input(&mut a, echo(&parsed(&first.lines[0])["uuid"]))), ["question"]);
        input(&mut a, assistant("tool", json!([{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"demo"}}])));
        let steer = |turn: &str| AgentCommand::Steer { turn: turn.into(), message: "clarify".into(), text: "message".into(), attachments: vec![] };
        rejected(&cmd(&mut a, steer("old")), RejectReason::StaleTurn);
        let line = cmd(&mut a, steer("t1"));
        assert_eq!(line.lines[0].only_during, Some("t1".into()));
        let json = parsed(&line.lines[0]);
        assert_eq!(json["priority"], "next");
        assert!(accepted(&line).is_empty());
        assert!(accepted(&input(&mut a, echo(&json!("foreign")))).is_empty());
        let replay = echo(&json["uuid"]);
        let mut other = replay.clone();
        other["session_id"] = json!("foreign");
        assert!(accepted(&input(&mut a, other)).is_empty());
        assert_eq!(accepted(&input(&mut a, replay.clone())), ["clarify"]);
        assert!(accepted(&input(&mut a, replay)).is_empty());
    }
}

fn apply(state: &mut SessionState, out: Outbox) {
    for r in out.events {
        state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 10, scope: r.scope, event: r.event });
    }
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
