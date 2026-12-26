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
    e.effect(Effect::SideAsk { session, parent, request, prompt: prompt.into(), profile });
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
    e.effect(Effect::SideAsk { session: A, parent: conn, request: 2, prompt: "stale".into(), profile });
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
            2 => e.effect(Effect::SaveSettings(Settings { claude: false, ..e.settings.clone() })),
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
