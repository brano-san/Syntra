use super::*;
use serde_json::{json, Value};

fn sessions(version: &str) -> (Engine, Arc<Log>, ConnectionId) {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    assert_eq!(conn, start(&mut e, &log, B, ProviderKind::Codex));
    let mut adapter = syntra_providers::codex::CodexAdapter::new(conn, Target::Local);
    let mut init = Outbox::default();
    for parent in [A, B] {
        let session = e.sessions.get_mut(&parent).unwrap();
        session.meta.project = ProjectId(parent.0);
        session.meta.root.path = format!("/project-{}", parent.0).into();
        adapter.attach(parent, session.spec(), &mut init);
    }
    adapter.started(0, &mut init);
    adapter.line(1, &serde_json::to_vec(&json!({"id":1,"result":{"userAgent":version}})).unwrap(), &mut init);
    e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
    for line in init.lines {
        let call: Value = serde_json::from_slice(&line.bytes).unwrap();
        if call["method"] == "thread/resume" {
            let args = &call["params"];
            input(&mut e, conn, json!({"id":call["id"],"result":{"thread":{"id":args["threadId"]},"cwd":args["cwd"]}}));
        }
    }
    drain(&mut e, conn);
    (e, log, conn)
}

fn input(e: &mut Engine, connection: ConnectionId, value: Value) {
    e.host_event(HostEvent::Line { connection, bytes: serde_json::to_vec(&value).unwrap() });
}

fn drain(e: &mut Engine, conn: ConnectionId) {
    for _ in 0..64 {
        let Some((_, tag, _)) = e.processes[&conn].writing.clone() else { return };
        e.written(conn, tag);
    }
    panic!()
}

fn review(e: &Engine, parent: SessionId, request: u64) -> Effect {
    let slot = &e.sessions[&parent];
    Effect::ReviewSession { parent, request, connection: slot.connection().unwrap(), source: slot.meta.external_id.clone().unwrap(), profile: e.quota.profile(&slot.scope()), args: String::new() }
}

fn requests(log: &Log, method: &str) -> Vec<Value> {
    log.lines().into_iter().map(|(_, data)| serde_json::from_slice::<Value>(&data).unwrap()).filter(|row| row["method"] == method).collect()
}

fn opened(call: &Value, id: &str) -> Value {
    assert_eq!(call["params"]["sandbox"], "read-only");
    assert_eq!(call["params"]["serviceTier"], "default");
    json!({"id":call["id"],"result":{"thread":{"id":id},"cwd":call["params"]["cwd"],"sandbox":{"type":"readOnly"}}})
}

fn created(log: &Log, parent: SessionId) -> (SessionId, u64) {
    log.store
        .lock()
        .unwrap()
        .iter()
        .find_map(|(ticket, write)| match write {
            Write::Create(meta) if meta.history.review.as_ref().is_some_and(|r| r.parent == parent) => Some((meta.id, *ticket)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn separate_reviews_route_early_results_to_their_own_durable_thread_once() {
    let (mut e, log, conn) = sessions("syntra/0.177.4 (test)");
    for parent in [A, B] {
        let call = review(&e, parent, parent.0);
        e.effect(call.clone());
        e.effect(call);
    }
    drain(&mut e, conn);
    let starts = requests(&log, "thread/start");
    assert_eq!(starts.len(), 2);
    input(&mut e, conn, opened(&starts[1], "review-b"));
    input(&mut e, conn, opened(&starts[0], "review-a"));
    drain(&mut e, conn);
    assert!(requests(&log, "review/start").is_empty());
    let (a, first) = created(&log, A);
    let (b, second) = created(&log, B);
    e.release(A);
    ack(&mut e, first);
    ack(&mut e, second);
    ack(&mut e, first);
    drain(&mut e, conn);
    let calls = requests(&log, "review/start");
    assert_eq!(calls.len(), 2);
    for (child, parent, name) in [(b, B, "review-b"), (a, A, "review-a")] {
        assert_eq!(e.sessions[&child].meta.project, ProjectId(parent.0));
        assert_eq!(e.sessions[&child].meta.history.review.as_ref().unwrap().thread.as_str(), format!("thread-{}", parent.0));
        let rpc = calls.iter().find(|call| call["params"]["threadId"] == name).unwrap();
        assert_eq!(rpc["params"], json!({"threadId":name,"delivery":"inline","target":{"type":"uncommittedChanges"}}));
        input(&mut e, conn, json!({"method":"turn/started","params":{"threadId":name,"turn":{"id":"review-turn","status":"inProgress"}}}));
        input(&mut e, conn, json!({"method":"item/agentMessage/delta","params":{"threadId":name,"turnId":"review-turn","itemId":"answer","delta":name}}));
        input(&mut e, conn, json!({"id":rpc["id"],"result":{"reviewThreadId":name,"turn":{"id":"review-turn"}}}));
    }
    for (child, expected) in [(a, "review-a"), (b, "review-b")] {
        let texts: Vec<_> = e.sessions[&child]
            .state
            .transcript()
            .live()
            .filter_map(|block| match &block.body {
                Body::Assistant { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, [expected]);
    }
    assert!(e.reviews.is_empty());
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::ReviewCreated { .. })).count(), 2);
    assert!(e.sessions[&B].state.transcript().is_empty());
    e.effect(review(&e, B, B.0));
    drain(&mut e, conn);
    assert_eq!(requests(&log, "thread/start").len(), 2);
}

#[test]
fn separate_review_rejects_unknown_protocol_reused_ids_stale_data_and_wrong_target() {
    for scenario in ["unsupported", "old", "duplicate", "folder", "permissions", "changed", "expired", "creation", "early"] {
        let (mut e, log, conn) = sessions(if scenario == "unsupported" { "unknown" } else { "syntra/0.177.4" });
        let mut call = review(&e, A, 3);
        if scenario == "old" {
            if let Effect::ReviewSession { connection, .. } = &mut call {
                *connection = ConnectionId::fresh();
            }
        }
        e.effect(call);
        drain(&mut e, conn);
        let starts = requests(&log, "thread/start");
        if matches!(scenario, "unsupported" | "old") {
            assert!(starts.is_empty());
            continue;
        }
        let mut response = opened(&starts[0], if scenario == "duplicate" { "thread-1" } else { "review" });
        match scenario {
            "folder" => response["result"]["cwd"] = "/wrong".into(),
            "permissions" => response["result"]["sandbox"]["type"] = "workspaceWrite".into(),
            "changed" => e.settings.codex = false,
            "expired" => advance(&mut e, 61_000),
            _ => {}
        }
        input(&mut e, conn, response);
        if scenario == "creation" {
            let (_, ticket) = created(&log, A);
            e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
        }
        if scenario == "early" {
            input(&mut e, conn, json!({"method":"turn/started","params":{"threadId":"review","turn":{"id":"too-early","status":"inProgress"}}}));
            let (id, ticket) = created(&log, A);
            ack(&mut e, ticket);
            assert!(e.sessions[&id].connection().is_none());
        } else {
            assert_eq!(e.sessions.len(), 2, "{scenario}");
        }
        drain(&mut e, conn);
        assert!(requests(&log, "review/start").is_empty(), "{scenario}");
        assert!(e.reviews.is_empty(), "{scenario}");
        assert!(e.sessions[&A].state.status().turn.is_none());
    }
}

#[test]
fn separate_review_never_falls_back_to_parent_or_retries_after_rpc_failure() {
    for error in [true, false] {
        let (mut e, log, conn) = sessions("syntra/0.177.4");
        e.effect(review(&e, A, 4));
        drain(&mut e, conn);
        input(&mut e, conn, opened(&requests(&log, "thread/start")[0], "review"));
        let (child, ticket) = created(&log, A);
        ack(&mut e, ticket);
        drain(&mut e, conn);
        let rpc = requests(&log, "review/start")[0]["id"].clone();
        let response = if error { json!({"id":rpc,"error":{"code":-32601,"message":"unknown method"}}) } else { json!({"id":rpc,"result":{"reviewThreadId":"thread-1","turn":{"id":"wrong"}}}) };
        input(&mut e, conn, response.clone());
        input(&mut e, conn, response);
        e.effect(review(&e, A, 4));
        drain(&mut e, conn);
        assert_eq!(requests(&log, "review/start").len(), 1);
        assert!(e.reviews.is_empty());
        assert!(e.sessions[&child].state.transcript().live().any(|b| matches!(&b.body, Body::Notice { text, .. } if text.contains("не подтвердил"))));
        assert!(e.sessions[&A].state.transcript().is_empty());
    }
}

#[test]
fn separate_review_is_rechecked_before_writing_after_provider_is_disabled() {
    for before_open in [true, false] {
        let (mut e, log, conn) = sessions("syntra/0.177.4");
        if before_open {
            e.call(conn, |_, out| out.write(None, b"{}".to_vec()));
        }
        e.effect(review(&e, A, 3));
        if !before_open {
            drain(&mut e, conn);
            input(&mut e, conn, opened(&requests(&log, "thread/start")[0], "review"));
            drain(&mut e, conn);
            let (_, ticket) = created(&log, A);
            e.call(conn, |_, out| out.write(None, b"{}".to_vec()));
            ack(&mut e, ticket);
        }
        e.settings.codex = false;
        drain(&mut e, conn);
        assert!(requests(&log, "review/start").is_empty());
        assert_eq!(requests(&log, "thread/start").len(), usize::from(!before_open));
        assert!(e.reviews.is_empty());
    }
}

#[test]
fn chosen_target_reaches_only_the_separate_thread() {
    for (args, target) in [
        ("--base main", json!({"type":"baseBranch","branch":"main"})),
        ("--commit 1234567abc", json!({"type":"commit","sha":"1234567abc"})),
        ("--base task-42", json!({"type":"baseBranch","branch":"task-42"})),
        ("--base fix/password-reset", json!({"type":"baseBranch","branch":"fix/password-reset"})),
    ] {
        let (mut e, log, conn) = sessions("syntra/0.177.4 (test)");
        let mut call = review(&e, A, 1);
        if let Effect::ReviewSession { args: chosen, .. } = &mut call {
            *chosen = args.into();
        }
        e.effect(call);
        drain(&mut e, conn);
        let start = requests(&log, "thread/start").pop().unwrap();
        input(&mut e, conn, opened(&start, "review-a"));
        drain(&mut e, conn);
        let (_, ticket) = created(&log, A);
        ack(&mut e, ticket);
        drain(&mut e, conn);
        let calls = requests(&log, "review/start");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["params"], json!({"threadId":"review-a","delivery":"inline","target":target}));
        assert!(requests(&log, "turn/start").is_empty());
        assert!(e.sessions[&A].state.transcript().is_empty() && e.sessions[&A].state.status().turn.is_none());
    }
}

#[test]
fn separate_review_refuses_custom_instructions_and_unknown_options() {
    for args in ["check the parser", "--base ", "--base main task", "--base --all", "--commit main", "--unknown", "--base password=synthetic-marker", "--base sk-synthetic-marker"] {
        let (mut e, log, conn) = sessions("syntra/0.177.4 (test)");
        let mut call = review(&e, A, 1);
        if let Effect::ReviewSession { args: chosen, .. } = &mut call {
            *chosen = args.into();
        }
        e.effect(call);
        drain(&mut e, conn);
        assert!(requests(&log, "thread/start").is_empty(), "{args}");
    }
}
