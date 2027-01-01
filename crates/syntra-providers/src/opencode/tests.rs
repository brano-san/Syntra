use super::*;
use syntra_core::target::TargetPath;

const SID: SessionId = SessionId(1);

fn spec(open: Open) -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: Target::Local, path: "/work".into() }, settings: ProviderSettings { model: Some("local/test".into()), ..Default::default() }, open }
}

fn receive(a: &mut OpenCode, v: Value) -> Outbox {
    let mut out = Outbox::default();
    a.line(0, &serde_json::to_vec(&v).unwrap(), &mut out);
    out
}

fn reply(a: &mut OpenCode, out: Outbox, path: &str, status: u16, body: Value) -> Outbox {
    assert_eq!(out.lines.len(), 1);
    let req: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
    assert_eq!(req["path"], path);
    receive(a, json!({"id":req["id"],"status":status,"body":body}))
}

fn start(open: Open) -> (OpenCode, Outbox) {
    let mut a = OpenCode::new(ConnectionId(9), Target::Local);
    let mut out = Outbox::default();
    a.started(0, &mut out);
    a.attach(SID, spec(open), &mut out);
    let out = reply(&mut a, out, "/global/health", 200, json!({"version":"2.7.0","healthy":true}));
    let out = reply(&mut a, out, "/provider", 200, json!({"connected":["local"],"all":[{"id":"local","models":{"test":{"id":"test","name":"Test","limit":{"context":16384},"variants":{"high":{}}}}}]}));
    let out = reply(&mut a, out, "/agent", 200, json!([{"name":"build","mode":"primary"}]));
    let out = reply(&mut a, out, "/command", 200, json!([{"name":"review"}]));
    (a, out)
}

fn finish_resume(a: &mut OpenCode, mut out: Outbox) -> Outbox {
    for path in ["/session/ses_a/children", "/permission", "/question", "/session/status"] {
        out = reply(a, out, path, 200, if path == "/session/status" { json!({}) } else { json!([]) });
    }
    out
}

fn ready() -> OpenCode {
    let (mut a, out) = start(Open::Resume("ses_a".into()));
    let out = reply(&mut a, out, "/session/ses_a", 200, json!({"id":"ses_a","directory":"/work","permission":[{"permission":"*","pattern":"*","action":"ask"}]}));
    let out = reply(&mut a, out, "/session/status", 200, json!({}));
    let out = reply(&mut a, out, "/session/ses_a/message?limit=100", 200, json!([]));
    let out = finish_resume(&mut a, out);
    assert!(matches!(out.events[0].event, AgentEvent::Ready(_)));
    a
}

fn send(a: &mut OpenCode) -> Outbox {
    let mut out = Outbox::default();
    let settings = a.chats[&SID].spec.settings.clone();
    a.command(1, SID, AgentCommand::Send { message: "first".into(), text: "Hello".into(), attachments: vec![], settings }, &mut out);
    out
}

#[test]
fn legacy_binding_is_exact_id_and_directory_and_never_uses_an_acp_handshake() {
    for _ in 0..2 {
        let a = ready();
        assert_eq!(a.launch().args[0], "serve");
        assert_eq!(a.sharing(), Sharing::PerTarget);
        assert_eq!(a.chats[&SID].external, "ses_a");
    }
    let ask = json!([{"permission":"*","pattern":"*","action":"ask"}]);
    for body in [
        json!({"id":"ses_a","directory":"/work","permission":ask,"parentID":"ses_parent"}),
        json!({"id":"ses_a","directory":"/work","permission":ask,"time":{"archived":1}}),
        json!({"id":"ses_a","directory":"/work","permission":ask,"revert":{"messageID":"msg_a"}}),
        json!({"id":"ses_a","directory":"/elsewhere","permission":ask}),
        json!({"id":"ses_b","directory":"/work","permission":ask}),
        json!({"id":"ses_a","directory":"/work","permission":ask,"workspaceID":"other"}),
        json!({"id":"ses_a","directory":"/work","permission":[]}),
    ] {
        let (mut a, out) = start(Open::Resume("ses_a".into()));
        let out = reply(&mut a, out, "/session/ses_a", 200, body);
        assert!(out.lines.is_empty());
        assert!(matches!(out.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::HistoryUnverified, .. }));
    }
}

#[test]
fn admission_and_idle_alone_are_not_completion_and_stale_stop_is_rejected() {
    let mut a = ready();
    let out = send(&mut a);
    let out = reply(&mut a, out, "/session/ses_a/prompt_async", 204, Value::Null);
    assert!(matches!(out.events[2].event, AgentEvent::TurnStarted { .. }));
    let mut out = Outbox::default();
    a.command(1, SID, AgentCommand::Interrupt { turn: "other".into() }, &mut out);
    assert!(out.lines.is_empty());
    let other = receive(&mut a, json!({"event":{"type":"session.idle","properties":{"sessionID":"ses_b"}}}));
    assert!(other.lines.is_empty() && other.events.is_empty());
    let idle = receive(&mut a, json!({"event":{"type":"session.idle","properties":{"sessionID":"ses_a"}}}));
    assert_eq!(idle.lines.len(), 1);
    assert!(idle.events.is_empty() && !a.is_idle());
}

#[test]
fn lost_response_recovers_once_by_message_id_without_posting_again() {
    let mut a = ready();
    let out = send(&mut a);
    let out = reply(&mut a, out, "/session/ses_a/prompt_async", 0, Value::Null);
    let body = json!([{"info":{"sessionID":"ses_a","role":"user","id":"msg_syntra_first"},"parts":[]},{"info":{"sessionID":"ses_a","role":"assistant","id":"msg_test","parentID":"msg_syntra_first","time":{"completed":100},"finish":"stop"},"parts":[]}]);
    let mut out = reply(&mut a, out, "/session/ses_a/message?limit=100", 200, body);
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::MessageAccepted { .. })));
    for path in ["/session/ses_a/children", "/permission", "/question", "/session/status"] {
        assert_eq!(serde_json::from_slice::<Value>(&out.lines[0].bytes).unwrap()["method"], "GET");
        out = reply(&mut a, out, path, 200, if path.ends_with("status") { json!({}) } else { json!([]) });
    }
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. })));
    assert!(out.lines.is_empty() && a.is_idle());
}

#[test]
fn catalog_distinguishes_backends_and_does_not_route_to_an_unconnected_model() {
    let entry = |id: &str| json!({"id":id,"models":{"same":{"id":"same","name":"Same"}}});
    let models = catalog::models(&json!({"connected":["a","b"],"all":[entry("a"),entry("b"),entry("c")]})).unwrap();
    assert_eq!(models.len(), 2);
    assert_ne!(models[0].info.id, models[1].info.id);
    assert!(!models.iter().any(|m| m.info.is_default));
}

#[test]
fn incompatible_protocol_never_submits_or_creates() {
    let mut a = OpenCode::new(ConnectionId(9), Target::Local);
    let mut out = Outbox::default();
    a.started(0, &mut out);
    a.attach(SID, spec(Open::New { wanted: "unused".into() }), &mut out);
    let out = reply(&mut a, out, "/global/health", 200, json!({"version":"2.0.0","healthy":true}));
    assert!(out.lines.is_empty() && matches!(out.account[0], AgentEvent::Disconnected { .. }));
}

#[test]
fn import_is_read_only_and_refuses_a_changed_session() {
    let mut a = ready();
    let mut out = Outbox::default();
    let home = a.chats[&SID].spec.cwd.clone();
    a.opencode_history(Query::new(1, home.clone(), 22, None), &mut out);
    let mut row = json!({"id":"ses_one","directory":"/work","time":{"created":1,"updated":4},"title":"Exact"});
    let out = reply(&mut a, out, "/experimental/session?limit=200", 200, json!([row]));
    let Some((_, Some(History::Listing(list)))) = out.opencode_history else { panic!() };
    let mut out = Outbox::default();
    a.opencode_history(Query::new(2, home, 22, Some(list.rows[0].clone())), &mut out);
    assert_eq!(serde_json::from_slice::<Value>(&out.lines[0].bytes).unwrap()["method"], "GET");
    row["time"]["updated"] = json!(9);
    let out = reply(&mut a, out, "/session/ses_one", 200, row);
    assert!(matches!(out.opencode_history, Some((2, None))) && out.lines.is_empty());
}

#[test]
fn import_uses_stable_identity_across_localized_preview_and_read_only_recheck() {
    let mut a = ready();
    let mut out = Outbox::default();
    let home = a.chats[&SID].spec.cwd.clone();
    a.opencode_history(Query::new(1, home.clone(), 22, None), &mut out);
    assert_eq!(serde_json::from_slice::<Value>(&out.lines[0].bytes).unwrap()["directory"], "");
    let row = json!({"id":"ses_one","directory":"/work","time":{"created":1,"updated":4},"title":"Exact"});
    let out = reply(&mut a, out, "/experimental/session?limit=200", 200, json!([row]));
    let Some((_, Some(History::Listing(mut list)))) = out.opencode_history else { panic!() };
    std::sync::Arc::make_mut(&mut list.rows[0]).date = Some("Today".into());
    let mut out = Outbox::default();
    a.opencode_history(Query::new(2, home, 22, Some(list.rows[0].clone())), &mut out);
    let out = reply(&mut a, out, "/session/ses_one", 200, row.clone());
    let path = if cfg!(windows) { "file:///E:/work/%D0%AF%20file.txt" } else { "file:///work/%D0%AF%20file.txt" };
    let messages = json!([{"info":{"sessionID":"ses_one","role":"user","id":"msg_a","time":{"created":3}},"parts":[{"sessionID":"ses_one","messageID":"msg_a","id":"prt_a","type":"file","url":path,"mime":"text/plain"}]}]);
    let out = reply(&mut a, out, "/session/ses_one/message", 200, messages);
    let out = reply(&mut a, out, "/session/ses_one", 200, row);
    let Some((_, Some(History::Loaded(archive)))) = out.opencode_history else { panic!() };
    let syntra_core::history::Record::User { attachments, .. } = &archive.records[0].1 else { panic!() };
    assert!(attachments[0].source.path.ends_with("Я file.txt"));
}

fn scoped(id: &str) -> Value {
    json!({"id":id,"projectID":"p","directory":"/work","permission":[{"permission":"*","pattern":"*","action":"ask"}]})
}

#[test]
fn fork_excludes_the_next_user_and_checks_the_effective_policy_of_the_copy() {
    for copy in ["ses_a", "ses_copy", "ses_rejected"] {
        let (mut a, out) = start(Open::Fork { source: "ses_a".into(), last_turn: Some("msg_syntra_x".into()) });
        let out = reply(&mut a, out, "/session/ses_a", 200, scoped("ses_a"));
        let out = reply(&mut a, out, "/session/status", 200, json!({}));
        let rows = json!([
            {"info":{"sessionID":"ses_a","role":"user","id":"msg_syntra_x"}},
            {"info":{"sessionID":"ses_a","role":"assistant","parentID":"msg_syntra_x","finish":"stop","time":{"completed":1}}},
            {"info":{"sessionID":"ses_a","role":"user","id":"msg_a"}}
        ]);
        let out = reply(&mut a, out, "/session/ses_a/message", 200, rows);
        let req: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
        assert_eq!(req["method"], "POST");
        assert_eq!(req["body"], json!({"messageID":"msg_a"}));
        let out = reply(&mut a, out, "/session/ses_a/fork", 200, json!({"id":copy,"projectID":"p","directory":"/work"}));
        if copy == "ses_a" {
            assert!(out.lines.is_empty() && matches!(out.events[0].event, AgentEvent::Disconnected { .. }));
            continue;
        }
        let req: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
        assert_eq!(req["method"], "PATCH");
        assert_eq!(req["body"]["permission"], scoped(copy)["permission"]);
        let path = format!("/session/{copy}");
        let out = reply(&mut a, out, &path, 200, scoped(copy));
        let mut effective = scoped(copy);
        if copy == "ses_rejected" {
            effective["permission"] = json!([]);
        }
        let out = reply(&mut a, out, &path, 200, effective);
        if copy == "ses_rejected" {
            assert!(out.lines.is_empty() && matches!(out.events[0].event, AgentEvent::Disconnected { .. }));
        } else {
            let out = reply(&mut a, out, "/session/status", 200, json!({}));
            assert!(matches!(out.events[0].event, AgentEvent::Ready(_)));
            assert_eq!(a.chats[&SID].external, copy);
        }
    }
}

#[test]
fn interrupted_reply_restores_only_correlated_public_text_without_usage_or_replay() {
    let (mut a, out) = start(Open::Resume("ses_a".into()));
    a.opencode_recovery(SID, "x".into());
    let out = reply(&mut a, out, "/session/ses_a", 200, scoped("ses_a"));
    let out = reply(&mut a, out, "/session/status", 200, json!({}));
    let rows = json!([
        {"info":{"sessionID":"ses_a","role":"user","id":"msg_syntra_x"}},
        {"info":{"sessionID":"ses_a","role":"assistant","id":"msg_answer","parentID":"msg_syntra_x","time":{"completed":2},"providerID":"local","modelID":"test","tokens":{"input":11,"output":2,"reasoning":0,"cache":{"read":0,"write":0}}},
         "parts":[
             {"sessionID":"ses_a","messageID":"msg_answer","type":"text","id":"prt_t","text":"restored"},
             {"sessionID":"ses_a","messageID":"msg_answer","type":"text","id":"prt_s","text":"private","synthetic":true},
             {"sessionID":"ses_b","messageID":"msg_answer","type":"text","id":"prt_b","text":"foreign"}
         ]}
    ]);
    let out = reply(&mut a, out, "/session/ses_a/message?limit=100", 200, rows);
    assert!(matches!(&out.events[0].event,AgentEvent::TextFinished{key,text} if key.as_str()=="oc:ses_a:msg_answer:prt_t" && &**text=="restored"));
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::TextFinished { .. })).count(), 1);
    assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnUsage { .. })));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::Context(_))));
    let out = finish_resume(&mut a, out);
    assert!(matches!(out.events[0].event, AgentEvent::Ready(_)));
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::Context(ContextUsage { used_tokens: 13, window_tokens: Some(16384) }))));
    assert!(out.lines.is_empty());
}

#[test]
fn optional_inventory_bounds_names_and_discards_mcp_diagnostics() {
    let mut list = Inventory::default();
    list.add(inventory::Item::Tools, 200, &json!(["invalid", "bash", "bash", "\n"]));
    list.add(inventory::Item::Skills, 404, &json!([]));
    list.add(inventory::Item::Mcp, 200, &json!({"example":{"status":"failed","error":"private"}}));
    assert_eq!(list.tools.unwrap(), ["bash"]);
    assert!(list.skills.is_none());
    let mcp = list.mcp.unwrap();
    assert_eq!(mcp[0].0, "example");
    assert!(!mcp[0].1.contains("private"));
}

#[test]
fn refresh_failure_does_not_disconnect_a_chat_or_route_a_conflicting_backend() {
    let mut a = ready();
    let mut out = Outbox::default();
    a.account(Request::Providers, 500, Value::Null, &mut out);
    assert!(matches!(&out.account[..], [AgentEvent::Notice { .. }]));
    assert_eq!(send(&mut a).lines.len(), 1);
    let list = catalog::models(&json!({"connected":["backend"],"all":[{"id":"backend","models":{"m":{"id":"m","providerID":"other"}}}]})).unwrap();
    assert!(list.is_empty());
}

#[test]
fn cursor_import_merges_pages_and_rejects_reparenting() {
    let mut a = ready();
    let home = a.chats[&SID].spec.cwd.clone();
    let mut out = Outbox::default();
    a.opencode_history(Query::new(1, home.clone(), 22, None), &mut out);
    let row = |i: i64| json!({"id":format!("ses_{i}"),"directory":"/work","time":{"created":1,"updated":400-i},"title":"Exact","parentID":"ses_parent"});
    let out = reply(&mut a, out, "/experimental/session?limit=200", 200, json!((0..200).map(row).collect::<Vec<_>>()));
    let out = reply(&mut a, out, "/experimental/session?limit=200&cursor=201", 200, json!([row(199), row(200)]));
    let Some((_, Some(History::Listing(list)))) = out.opencode_history else { panic!() };
    assert_eq!(list.rows.len(), 201);
    assert!(!list.truncated);
    let mut out = Outbox::default();
    a.opencode_history(Query::new(2, home, 22, Some(list.rows[0].clone())), &mut out);
    let mut changed = row(0);
    changed["parentID"] = json!("ses_other");
    let out = reply(&mut a, out, "/session/ses_0", 200, changed);
    assert!(matches!(out.opencode_history, Some((2, None))));
}

#[test]
fn compaction_requires_the_selected_backend_and_refuses_a_stale_model() {
    let mut a = ready();
    let mut out = Outbox::default();
    a.command(1, SID, AgentCommand::OpenCodeCompact { model: "absent/test".into() }, &mut out);
    assert!(out.lines.is_empty());
    a.chats.get_mut(&SID).unwrap().spec.settings.model = Some("previous/test".into());
    a.command(1, SID, AgentCommand::OpenCodeCompact { model: "local/test".into() }, &mut out);
    let req: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
    assert_eq!(req["body"], json!({"providerID":"local","modelID":"test","auto":false}));
}

#[test]
fn resume_recovers_an_active_child_above_the_persisted_run_floor() {
    let (mut a, out) = start(Open::Resume("ses_a".into()));
    a.set_worker_run_floor(SID, 9);
    let out = reply(&mut a, out, "/session/ses_a", 200, scoped("ses_a"));
    let status = json!({"ses_child":{"type":"busy"}});
    let out = reply(&mut a, out, "/session/status", 200, status.clone());
    let out = reply(&mut a, out, "/session/ses_a/message?limit=100", 200, json!([]));
    let children = json!([{"id":"ses_child","parentID":"ses_a","title":"Child"}]);
    let out = reply(&mut a, out, "/session/ses_a/children", 200, children.clone());
    let out = reply(&mut a, out, "/permission", 200, json!([]));
    let out = reply(&mut a, out, "/question", 200, json!([]));
    let out = reply(&mut a, out, "/session/status", 200, status.clone());
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::WorkerUpserted(w) if w.run>9 && w.status==WorkerStatus::Running)));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::Ready(_))));
    let mut out = Outbox::default();
    a.with_chat(SID, &mut out, Chat::recover);
    let out = reply(&mut a, out, "/session/ses_a/message?limit=100", 200, json!([]));
    let out = reply(&mut a, out, "/session/ses_a/children", 200, children);
    let out = reply(&mut a, out, "/session/ses_child/message?limit=50", 200, json!([{"info":{"sessionID":"ses_child","role":"assistant","id":"msg_a","time":{"created":1}},"parts":[]}]));
    let out = reply(&mut a, out, "/permission", 200, json!([{"id":"per_1","sessionID":"ses_child","permission":"bash","patterns":["pwd"],"metadata":{"command":"pwd"},"tool":{"messageID":"msg_a","callID":"call_1"}}]));
    assert!(out.events.iter().any(|e| matches!(&e.scope,Scope::Worker(id) if id.as_str()=="ses_child")));
    let out = reply(&mut a, out, "/question", 200, json!([]));
    let out = reply(&mut a, out, "/session/status", 200, status);
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::Ready(_))));
}

#[test]
fn profile_remains_busy_until_the_fork_request_settles() {
    let (mut a, out) = start(Open::Fork { source: "ses_a".into(), last_turn: None });
    assert!(!a.is_idle());
    let out = reply(&mut a, out, "/session/ses_a", 200, scoped("ses_a"));
    let out = reply(&mut a, out, "/session/status", 200, json!({}));
    assert!(!a.is_idle());
    let out = reply(&mut a, out, "/session/ses_a/fork", 0, Value::Null);
    assert!(matches!(out.events[0].event, AgentEvent::Disconnected { .. }));
    assert!(out.lines.is_empty() && a.is_idle());
}
