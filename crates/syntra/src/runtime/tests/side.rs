use super::*;
use serde_json::{json, Value};
use syntra_providers::claude::ClaudeAdapter;

fn initialized(request: &str, owner: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":{
        "current_permission_mode":"dontAsk","stored_login_organization_uuid":"shared-org","account":{"accountId":owner}
    }}})
}

fn parent(e: &mut Engine, log: &Log, id: SessionId) -> ConnectionId {
    let conn = start(e, log, id, ProviderKind::Claude);
    let mut adapter = ClaudeAdapter::new(conn, id, e.sessions[&id].spec());
    let mut out = Outbox::default();
    adapter.started(e.ms, &mut out);
    adapter.line(e.ms, initialized("init", "one").to_string().as_bytes(), &mut out);
    assert!(adapter.account_tag().is_some());
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    conn
}

fn ask(e: &mut Engine, session: SessionId, parent: ConnectionId, request: u64, prompt: &str) {
    let profile = e.quota.profile(&e.sessions[&session].scope());
    e.effect(Effect::SideAsk { session, parent, request, prompt: prompt.into(), profile, codex: None });
}

fn frame(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: value.to_string().into_bytes() });
}

fn start_side(e: &mut Engine, log: &Log) -> (ConnectionId, ConnectionId) {
    let conn = parent(e, log, A);
    ask(e, A, conn, 1, "limited context");
    let child = *e.sides.keys().next().unwrap();
    e.host_event(HostEvent::Spawned { connection: child, executable: "cli".into() });
    (conn, child)
}

#[test]
fn two_side_connections_do_not_write_to_either_parent_or_replay() {
    let (mut e, log) = engine();
    let first = parent(&mut e, &log, A);
    let second = parent(&mut e, &log, B);
    let before = log.host.lock().unwrap().len();
    for (session, parent, request, prompt) in [(A, first, 1, "amber"), (B, second, 2, "violet")] {
        ask(&mut e, session, parent, request, prompt);
    }
    let ids = log.host.lock().unwrap()[before..]
        .iter()
        .filter_map(|cmd| match cmd {
            HostCommand::Spawn { connection, launch, .. } => {
                for pair in [["--tools", ""], ["--disallowedTools", "*"], ["--settings", r#"{"disableAllHooks":true}"#], ["--permission-mode", "dontAsk"]] {
                    assert!(launch.args.windows(2).any(|p| p == pair));
                }
                for arg in ["--strict-mcp-config", "--safe-mode", "--disable-slash-commands", "--no-session-persistence"] {
                    assert!(launch.args.iter().any(|a| a == arg));
                }
                assert!(!launch.args.iter().any(|a| a == "--resume" || a == "--session-id" || a == "--allow-dangerously-skip-permissions"));
                Some(*connection)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    for &connection in &ids {
        for _ in 0..2 {
            e.host_event(HostEvent::Spawned { connection, executable: "cli".into() });
        }
    }
    let init = log.lines();
    assert_eq!(init.len(), 2);
    for (id, bytes) in init {
        assert!(ids.contains(&id));
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({"type":"control_request","request_id":"side-init","request":{"subtype":"initialize"}}));
    }
    for &id in &ids {
        frame(&mut e, id, initialized("side-init", "one"));
    }
    let writes = log.lines();
    assert_eq!(writes.len(), 4);
    for (i, prompt) in ["amber", "violet"].into_iter().enumerate() {
        let (connection, bytes) = &writes[i + 2];
        assert_eq!(*connection, ids[i]);
        assert_eq!(serde_json::from_slice::<Value>(bytes).unwrap()["message"]["content"], prompt);
    }
    e.effect(Effect::SideCancel { session: A, request: 2 });
    assert_eq!(e.sides.len(), 2);
    e.effect(Effect::SideCancel { session: A, request: 1 });
    for connection in ids {
        frame(&mut e, connection, json!({"type":"result","subtype":"success","result":"violet"}));
    }
    assert!(e.sides.is_empty());
    assert_eq!(e.sessions[&A].connection(), Some(first));
    assert_eq!(e.sessions[&B].connection(), Some(second));
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::SideReply { failed: false, .. })).count(), 1);
    assert!(log.commands.lock().unwrap().is_empty());
}

#[test]
fn stale_and_unisolated_side_requests_fail_closed() {
    let (mut e, log) = engine();
    let parent = start(&mut e, &log, A, ProviderKind::Codex);
    let unknown = start(&mut e, &log, B, ProviderKind::Claude);
    let before = log.host.lock().unwrap().len();
    for (id, conn) in [(A, parent), (A, ConnectionId::fresh()), (B, unknown)] {
        ask(&mut e, id, conn, 1, "?");
    }
    assert_eq!(log.host.lock().unwrap().len(), before);
    assert!(e.sides.is_empty());
}

#[test]
fn missing_or_foreign_account_and_unsafe_initialization_never_receive_context() {
    let mut mode = initialized("side-init", "one");
    mode["response"]["response"]["current_permission_mode"] = json!("bypassPermissions");
    let mut org = initialized("side-init", "one");
    org["response"]["response"]["stored_login_organization_uuid"] = json!("another-org");
    for invalid in [initialized("side-init", "two"), initialized("side-init", ""), initialized("other", "one"), mode, org, json!({"type":"control_request"}), json!({"type":"result","subtype":"success","result":"early"})] {
        let (mut e, log) = engine();
        let (_, child) = start_side(&mut e, &log);
        frame(&mut e, child, invalid);
        frame(&mut e, child, initialized("side-init", "one"));
        assert_eq!(log.lines().len(), 1);
        assert!(e.sides.is_empty());
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SideReply { failed: true, done: true, .. })));
    }
}

#[test]
fn profile_change_before_or_during_initialization_prevents_dispatch() {
    let (mut e, log) = engine();
    let (conn, child) = start_side(&mut e, &log);
    let scope = e.sessions[&A].scope();
    let profile = e.quota.profile(&scope);
    e.quota.observe(scope, e.ms + 1, QuotaObservation { account: Some("replacement".into()), plan: None, availability: QuotaAvailability::Reported, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None });
    frame(&mut e, child, initialized("side-init", "one"));
    e.effect(Effect::SideAsk { session: A, parent: conn, request: 2, prompt: "stale".into(), profile, codex: None });
    assert!(e.sides.is_empty());
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn unexpected_tools_and_approvals_abort_only_the_child() {
    for unsafe_frame in [
        json!({"type":"control_request","request":{"subtype":"can_use_tool"}}),
        json!({"type":"system","subtype":"init","tools":["Read"]}),
        json!({"type":"stream_event","event":{"content_block":{"type":"tool_use"}}}),
        json!({"type":"assistant","message":{"content":[{"type":"server_tool_use"}]}}),
    ] {
        let (mut e, log) = engine();
        let (conn, child) = start_side(&mut e, &log);
        frame(&mut e, child, initialized("side-init", "one"));
        frame(&mut e, child, unsafe_frame);
        assert!(e.sides.is_empty());
        assert_eq!(log.lines().len(), 2);
        assert_eq!(e.sessions[&A].connection(), Some(conn));
        assert!(log.host.lock().unwrap().iter().any(|c| matches!(c,HostCommand::Kill{connection,..} if *connection == child)));
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SideReply { failed: true, done: true, .. })));
    }
}

#[test]
fn parent_disconnect_delete_disable_and_timeout_cancel_preflight() {
    for case in 0..4 {
        let (mut e, log) = engine();
        let (conn, child) = start_side(&mut e, &log);
        match case {
            0 => exit(&mut e, conn),
            1 => e.effect(Effect::DeleteSession { session: A }),
            2 => e.effect(Effect::SaveSettings(Box::new(Settings { claude: false, ..e.settings.clone() }))),
            _ => advance(&mut e, 120_001),
        }
        e.expire_sides();
        frame(&mut e, child, initialized("side-init", "one"));
        assert!(e.sides.is_empty());
        assert_eq!(log.lines().into_iter().filter(|(id, _)| *id == child).count(), 1);
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SideReply { failed: true, done: true, .. })));
    }
}

#[test]
fn active_main_turn_remains_intact_while_child_streams() {
    let (mut e, log) = engine();
    let conn = parent(&mut e, &log, A);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "active".into(), origin: TurnOrigin::Unknown });
    ask(&mut e, A, conn, 1, "side");
    let child = *e.sides.keys().next().unwrap();
    e.host_event(HostEvent::Spawned { connection: child, executable: "cli".into() });
    frame(&mut e, child, initialized("side-init", "one"));
    advance(&mut e, 100);
    frame(&mut e, child, json!({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"hidden"}}}));
    frame(&mut e, child, json!({"type":"stream_event","event":{"delta":{"type":"text_delta","text":"ответ"}}}));
    frame(&mut e, child, json!({"type":"result","subtype":"success","result":"ответ!"}));
    assert!(e.sides.is_empty());
    assert_eq!(e.sessions[&A].state.status().turn.as_ref().unwrap().id.as_str(), "active");
    assert!(!e.queues.contains_key(&A));
    assert!(log.lines().iter().all(|(id, _)| *id == child));
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u,Update::SideReply{text,done:false,failed:false,..} if text=="ответ")));
    assert!(updates.iter().any(|u| matches!(u,Update::SideReply{text,done:true,failed:false,..} if text=="ответ!")));
}

fn codex() -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    assert_eq!(start(&mut e, &log, B, ProviderKind::Codex), conn);
    let mut adapter = syntra_providers::codex::CodexAdapter::new(conn, Target::Local);
    let mut out = Outbox::default();
    for session in [A, B] {
        adapter.attach(session, e.sessions[&session].spec(), &mut out);
    }
    adapter.started(0, &mut out);
    adapter.line(1, br#"{"id":1,"result":{}}"#, &mut out);
    for line in std::mem::take(&mut out.lines) {
        let rpc: Value = serde_json::from_slice(&line.bytes).unwrap();
        let result = match rpc["method"].as_str().unwrap() {
            "thread/start" | "thread/resume" => json!({"thread":{"id":format!("thread-{}",line.session.unwrap().0)}}),
            "account/read" => json!({"account":{"email":"sample@example.invalid"}}),
            "account/rateLimits/read" => json!({}),
            "model/list" => json!({"data":[]}),
            _ => continue,
        };
        adapter.line(2, json!({"id":rpc["id"],"result":result}).to_string().as_bytes(), &mut out);
    }
    assert!(adapter.account_tag().is_some());
    assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::Ready(_))).count(), 2);
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    (e, log, conn)
}

fn ask_snapshot(e: &mut Engine, session: SessionId, parent: ConnectionId, request: u64, turn: &str) {
    let profile = e.quota.profile(&e.sessions[&session].scope());
    e.effect(Effect::SideAsk { session, parent, request, prompt: format!("side-{request}").into(), codex: Some(turn.into()), profile });
}

fn rpc(log: &Log, index: usize) -> Value {
    serde_json::from_slice(&log.lines()[index].1).unwrap()
}

fn written(e: &mut Engine, connection: ConnectionId) {
    let tag = e.processes[&connection].writing.clone().unwrap().1;
    e.host_event(HostEvent::Written { connection, tag });
}

#[test]
fn codex_busy_and_idle_samples_are_independent_and_require_exact_sources() {
    let (mut e, log, conn) = codex();
    frame(&mut e, conn, json!({"method":"turn/started","params":{"threadId":"thread-1","turn":{"id":"active","status":"inProgress"}}}));
    let before = e.sessions[&A].state.status().clone();
    let blocks = e.sessions[&A].state.transcript().len();
    ask(&mut e, A, conn, 1, "no consent");
    ask_snapshot(&mut e, A, conn, 2, "wrong");
    ask_snapshot(&mut e, B, conn, 3, "active");
    assert!(log.lines().is_empty());
    ask_snapshot(&mut e, A, conn, 4, "active");
    ask(&mut e, B, conn, 5, "idle");
    assert_eq!(log.lines().len(), 1);
    written(&mut e, conn);
    written(&mut e, conn);
    let active = rpc(&log, 0);
    let latest = rpc(&log, 1);
    assert_eq!(active["method"], "thread/sample");
    assert_eq!(active["params"], json!({"threadId":"thread-1","expectedTurnId":"active","allowInProgressTurn":true,"prompt":"side-4","stream":true,"disableMcp":true,"interruptOnCancel":true}));
    assert_eq!(latest["method"], "thread/turns/list");
    assert_eq!(latest["params"], json!({"threadId":"thread-2","limit":1,"sortDirection":"desc","itemsView":"notLoaded"}));
    frame(&mut e, conn, json!({"id":latest["id"],"result":{"data":[{"id":"finished","status":"completed"}]}}));
    let idle = rpc(&log, 2);
    written(&mut e, conn);
    assert_ne!(idle["id"], active["id"]);
    assert_eq!(idle["method"], "thread/sample");
    assert_eq!(idle["params"], json!({"threadId":"thread-2","expectedTurnId":"finished","allowInProgressTurn":false,"prompt":"idle","stream":true,"disableMcp":true,"interruptOnCancel":true}));
    advance(&mut e, 100);
    for (req, delta) in [(&idle, "ответ"), (&active, "زاوية")] {
        frame(&mut e, conn, json!({"method":"thread/sample/textDelta","params":{"requestId":req["id"],"delta":delta}}));
    }
    e.effect(Effect::SideCancel { session: A, request: 5 });
    assert_eq!(e.sides.len(), 2);
    e.effect(Effect::SideCancel { session: A, request: 4 });
    let cancel = rpc(&log, 3);
    assert_eq!(cancel["method"], "thread/sample/cancel");
    assert_eq!(cancel["params"]["requestId"], active["id"]);
    frame(&mut e, conn, json!({"id":cancel["id"],"result":{}}));
    frame(&mut e, conn, json!({"id":active["id"],"result":{"responseId":"late","sourceTurnId":"active","text":"late"}}));
    frame(&mut e, conn, json!({"id":idle["id"],"result":{"responseId":"ok","sourceTurnId":"finished","text":"ответ!"}}));
    assert!(e.sides.is_empty());
    assert_eq!(e.sessions[&A].state.status(), &before);
    assert_eq!(e.sessions[&A].state.transcript().len(), blocks);
    assert!(e.sessions[&A].state.workers().all().is_empty());
    assert!(e.sessions[&B].state.workers().all().is_empty());
    assert!(e.queues.is_empty());
    assert_eq!(log.lines().len(), 4);
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u,Update::SideReply{session:A,request:4,text,done:false,failed:false} if text=="زاوية")));
    assert!(updates.iter().any(|u| matches!(u,Update::SideReply{session:B,request:5,text,done:false,failed:false} if text=="ответ")));
    assert!(updates.iter().any(|u| matches!(u,Update::SideReply{session:B,request:5,text,done:true,failed:false} if text=="ответ!")));
    assert_eq!(updates.iter().filter(|u| matches!(u, Update::SideReply { done: true, failed: false, .. })).count(), 1);
}

#[test]
fn codex_tool_attempts_unavailable_rpc_and_wrong_turn_discard_provisional_text_without_retry() {
    for invalid in [
        json!({"result":{"sourceTurnId":"active","responseId":"attempt","text":null}}),
        json!({"result":{"sourceTurnId":"wrong","responseId":"id","text":"other"}}),
        json!({"result":{"sourceTurnId":"active","responseId":"id","text":" "}}),
        json!({"result":{"sourceTurnId":"active","responseId":"id","text":"x".repeat(65_537)}}),
        json!({"error":{"code":-32601,"message":"unsupported"}}),
    ] {
        let (mut e, log, conn) = codex();
        event(&mut e, A, AgentEvent::TurnStarted { turn: "active".into(), origin: TurnOrigin::Unknown });
        ask_snapshot(&mut e, A, conn, 1, "active");
        let id = rpc(&log, 0)["id"].clone();
        advance(&mut e, 100);
        frame(&mut e, conn, json!({"method":"thread/sample/textDelta","params":{"requestId":id,"delta":"preview"}}));
        let mut reply = invalid;
        reply["id"] = id;
        frame(&mut e, conn, reply);
        assert!(e.sides.is_empty());
        assert_eq!(log.lines().len(), 1);
        assert!(e.sessions[&A].during(&"active".into()));
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::SideReply{session:A,request:1,text,done:true,failed:true} if text.is_empty())));
    }
}

#[test]
fn codex_idle_preflight_never_sends_prompt_after_source_or_owner_change() {
    for case in 0..7 {
        let (mut e, log, conn) = codex();
        ask(&mut e, A, conn, 7, "question");
        let id = rpc(&log, 0)["id"].clone();
        let mut status = "completed";
        match case {
            0 => status = "inProgress",
            1 => status = "interrupted",
            2 => event(&mut e, A, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown }),
            3 => frame(&mut e, conn, json!({"method":"account/updated","params":{"authMode":null}})),
            4 => e.effect(Effect::DeleteSession { session: A }),
            5 => e.effect(Effect::SaveSettings(Box::new(Settings { codex: false, ..e.settings.clone() }))),
            _ => exit(&mut e, conn),
        }
        e.expire_sides();
        frame(&mut e, conn, json!({"id":id,"result":{"data":[{"status":status,"id":"turn"}]}}));
        assert!(e.sides.is_empty());
        assert!(!log.lines().iter().any(|(_, bytes)| serde_json::from_slice::<Value>(bytes).unwrap()["method"] == "thread/sample"));
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SideReply { session: A, request: 7, done: true, failed: true, .. })));
    }
}

#[test]
fn codex_timeout_cancels_only_sample_and_preserves_pending_parent_approval() {
    let (mut e, log, conn) = codex();
    frame(&mut e, conn, json!({"method":"turn/started","params":{"threadId":"thread-1","turn":{"id":"active","status":"inProgress"}}}));
    frame(&mut e, conn, json!({"id":"approval","method":"item/commandExecution/requestApproval","params":{"threadId":"thread-1","turnId":"active","itemId":"command","command":"date"}}));
    let before = e.sessions[&A].state.status().clone();
    assert_eq!(before.approvals.len(), 1);
    ask_snapshot(&mut e, A, conn, 1, "active");
    let sample = rpc(&log, 0);
    assert_eq!(sample["method"], "thread/sample");
    written(&mut e, conn);
    advance(&mut e, 35_001);
    e.expire_sides();
    assert!(e.sides.is_empty());
    assert_eq!(log.lines().len(), 2);
    let cancel = rpc(&log, 1);
    assert_eq!(cancel["method"], "thread/sample/cancel");
    assert_eq!(cancel["params"]["requestId"], sample["id"]);
    assert_eq!(e.sessions[&A].state.status(), &before);
    assert!(!log.host.lock().unwrap().iter().any(|c| matches!(c, HostCommand::Kill { .. })));
}

fn completed_prompt_source(e: &mut Engine, conn: ConnectionId) -> Effect {
    event(e, A, AgentEvent::TurnStarted { turn: "complete".into(), origin: TurnOrigin::User { message: "user".into() } });
    event(e, A, AgentEvent::TurnEnded { turn: "complete".into(), outcome: TurnOutcome::Completed });
    Effect::SuggestPrompt { session: A, connection: conn, turn: "complete".into() }
}

#[test]
fn suggestion_respects_opt_out_is_once_per_turn_and_never_part_of_the_transcript() {
    let (mut e, log, conn) = codex();
    let effect = completed_prompt_source(&mut e, conn);
    assert!(e.settings.prompt_suggestions);
    e.settings.prompt_suggestions = false;
    e.effect(effect.clone());
    e.settings.prompt_suggestions = true;
    e.effect(Effect::SuggestPrompt { session: A, connection: ConnectionId::fresh(), turn: "complete".into() });
    e.effect(Effect::SuggestPrompt { session: A, connection: conn, turn: "other".into() });
    assert!(log.lines().is_empty());
    let before = e.sessions[&A].state.transcript().len();
    e.effect(effect.clone());
    let req = rpc(&log, 0);
    assert_eq!(req["method"], "thread/sample");
    for (field, expected) in [("threadId", json!("thread-1")), ("expectedTurnId", json!("complete")), ("stream", json!(false)), ("allowInProgressTurn", json!(false)), ("disableMcp", json!(true))] {
        assert_eq!(req["params"][field], expected);
    }
    let response = json!({"id":req["id"],"result":{"responseId":"response","sourceTurnId":"complete","text":"  Запусти тесты  "}});
    frame(&mut e, conn, response.clone());
    frame(&mut e, conn, response);
    e.effect(effect);
    assert_eq!(log.lines().len(), 1);
    assert_eq!(e.sessions[&A].state.transcript().len(), before);
    assert!(e.sides.is_empty());
    let updates = log.ui.lock().unwrap();
    assert_eq!(updates.iter().filter(|u| matches!(u, Update::PromptSuggestion { session: A, connection, turn, text } if *connection == conn && turn.as_str() == "complete" && text == "Запусти тесты")).count(), 1);
    assert!(!updates.iter().any(|u| matches!(u, Update::SideReply { .. })));
}

#[test]
fn suggestions_yield_to_manual_questions_and_ignore_stale_failed_or_unsafe_answers() {
    for case in 0..8 {
        let (mut e, log, conn) = codex();
        let effect = completed_prompt_source(&mut e, conn);
        e.effect(effect);
        let req = rpc(&log, 0);
        written(&mut e, conn);
        let mut response = json!({"id":req["id"],"result":{"responseId":"answer","sourceTurnId":"complete","text":"Run tests"}});
        match case {
            0 => e.settings.prompt_suggestions = false,
            1 => event(&mut e, A, AgentEvent::TurnStarted { turn: "next".into(), origin: TurnOrigin::Unknown }),
            2 => advance(&mut e, 19_000),
            3 => ask(&mut e, A, conn, 42, "manual"),
            4 => response["result"]["sourceTurnId"] = json!("stale"),
            5 => response["result"]["text"] = json!("/quit"),
            6 => response["result"]["text"] = json!("<NONE>"),
            _ => response = json!({"id":req["id"],"error":{"code":-32601,"message":"unsupported"}}),
        }
        e.expire_sides();
        frame(&mut e, conn, response);
        if case <= 3 {
            assert_eq!(rpc(&log, 1)["method"], "thread/sample/cancel");
        }
        if case == 3 {
            written(&mut e, conn);
            assert_eq!(rpc(&log, 2)["method"], "thread/turns/list");
        } else {
            assert!(e.sides.is_empty());
        }
        assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::PromptSuggestion { .. } | Update::SideReply { .. })));
    }
}

#[test]
fn feedback25_clear_cancels_an_automatic_sample_but_never_a_user_question() {
    for auto in [true, false] {
        let (mut e, log, conn) = codex();
        let effect = completed_prompt_source(&mut e, conn);
        if auto {
            e.effect(effect);
        } else {
            ask(&mut e, A, conn, 42, "manual");
        }
        assert_eq!(e.sides.len(), 1);
        e.publish_one(A);
        let revision = e.sessions[&A].published;
        e.effect(Effect::ClearSession { session: A, turn: None, connection: Some(conn), revision });
        assert_eq!(e.sides.is_empty(), auto);
        assert_eq!(e.storage.clearing(A), auto);
        assert!(e.sessions.contains_key(&B));
        assert_eq!(e.sessions.contains_key(&A), !auto);
        if !auto {
            let updates = log.ui.lock().unwrap();
            assert!(updates.iter().any(|event| matches!(event, Update::ClearResult { session: A, revision: None, released: false })));
            assert!(updates.iter().any(|event| matches!(event,Update::Failure{session:Some(A),message} if !message.is_empty()&&!message.contains('\u{1e}'))));
        }
    }
}

#[test]
fn a_side_process_is_counted_when_it_exits_during_closing() {
    for (cleanup, left) in [(Cleanup::Left(2), Some(2)), (Cleanup::Unknown, None)] {
        let (mut e, log) = engine();
        let (_, child) = start_side(&mut e, &log);
        let generation = e.hosts[&Target::Local].generation;
        e.shutdown();
        e.host_event(exited(child, cleanup));
        e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Complete });
        assert_eq!(e.report.left_running, left);
    }
}
