use super::*;
use serde_json::{Value, json};
use syntra_providers::zcode::ZCode;

fn snapshot(id: &str, path: &str, configured: bool) -> Value {
    let models = if configured { json!([{"ref":{"providerId":"fixture","modelId":"glm-test"},"label":"GLM fixture","properties":{"inputFormat":{"supportsImage":true}}}]) } else { json!([]) };
    json!({"protocol":{"name":"ZCode Protocol","version":1},"session":{"workspace":{"workspacePath":path,"workspaceKey":path},"sessionId":id,"mode":"build"},"settings":{"mode":{"current":"build"},"model":{"available":models}},"runtime":{"pendingRequestIds":[],"eventSeq":0}})
}

fn capabilities() -> Value {
    json!({"sessionLifecycleWorkspace":true,"historyFirst":true,"independentPlanState":true,"sessionWorkspaceRouting":true})
}

fn reply(adapter: &mut ZCode, id: u64, result: Value) {
    adapter.line(1, json!({"id":id,"result":result}).to_string().as_bytes(), &mut Outbox::default());
}

fn connected(connection: ConnectionId, id: SessionId, external: &str, path: &str) -> ZCode {
    let settings = ProviderSettings { model: Some("fixture/glm-test".into()), ..Default::default() };
    let spec = SessionSpec { cwd: TargetPath { path: path.into(), target: Target::Local }, settings: settings.clone(), open: Open::New { wanted: external.into() } };
    let mut adapter = ZCode::session(connection, id, spec);
    let mut out = Outbox::default();
    adapter.started(0, &mut out);
    reply(&mut adapter, 1, capabilities());
    reply(&mut adapter, 2, snapshot(external, path, true));
    reply(&mut adapter, 3, json!({"sessionId":external,"eventSeq":0,"events":[]}));
    adapter.command(2, id, AgentCommand::Send { message: "message".into(), text: "fixture".into(), attachments: vec![], settings }, &mut out);
    adapter.line(
        2,
        json!({"method":"session/event","params":{"sessionId":external,"turnId":"turn","seq":1,"eventId":"first","type":"turn.started","payload":{"inputId":"message","foregroundExecutionId":"execution","messageId":"input"}}}).to_string().as_bytes(),
        &mut out,
    );
    reply(&mut adapter, 4, json!({"commandId":"message","status":"accepted","result":{"type":"inputAccepted","delivery":"startNow","inputId":"message"}}));
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnStarted { .. })), "{:?}", out.events);
    adapter
}

fn permission(session: &str) -> Value {
    json!({"id":"server-8","method":"interaction/requestPermission","params":{"requestId":"req","sessionId":session,"turnId":"turn","toolCallId":"command","toolName":"Bash","riskLevel":"medium","reason":"Requires approval","input":{"command":"git status"},"options":[{"kind":"allow_once","name":"Allow once","optionId":"allow_once","response":{"decision":"allow","reason":"Approved once"}},{"kind":"deny","name":"Deny","optionId":"deny","response":{"decision":"deny","reason":"Rejected"}}]}})
}

pub(super) fn approval(e: &mut Engine, connection: ConnectionId) -> ApprovalRequest {
    e.processes.get_mut(&connection).unwrap().adapter = Box::new(connected(connection, A, "thread-1", "/"));
    event(e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
    e.call(connection, |a, out| a.line(3, permission("thread-1").to_string().as_bytes(), out));
    e.sessions[&A].state.status().approvals[0].request.clone()
}

#[test]
fn separate_sessions_with_identical_turn_and_callback_ids_never_share_decisions() {
    let (mut e, log) = engine();
    let sessions = [A, B, SessionId(3)];
    let conns = sessions.map(|s| start(&mut e, &log, s, ProviderKind::ZCode));
    assert_eq!(e.processes.len(), 3);
    for (index, conn) in conns.iter().enumerate() {
        let external = format!("thread-{}", index + 1);
        let path = if index == 2 { "/other" } else { "/" };
        let id = sessions[index];
        e.processes.get_mut(conn).unwrap().adapter = Box::new(connected(*conn, id, &external, path));
        event(&mut e, id, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
    }
    for (index, conn) in conns.iter().enumerate().rev() {
        let external = format!("thread-{}", index + 1);
        let delta = json!({"method":"session/event","params":{"sessionId":external,"turnId":"turn","seq":2,"eventId":"text","type":"model.streaming","payload":{"kind":"text_delta","delta":external,"assistantMessageId":"answer","done":false}}});
        for frame in [delta.clone(), delta, permission(&external)] {
            e.call(*conn, |a, out| a.line(3, frame.to_string().as_bytes(), out));
        }
    }
    for id in sessions {
        assert!(!e.sessions[&id].meta.history.deferred_creation);
    }
    let approvals = sessions.map(|id| e.sessions[&id].state.status().approvals[0].request.clone());
    let answer = |index: usize| CommandEnvelope { session: A, connection: conns[0], command: AgentCommand::ResolveApproval { id: approvals[index].id, option: approvals[index].options[0].id.clone(), answers: Answers::default(), note: None } };
    e.command(answer(1));
    assert!(e.storage.awaiting_decisions.is_empty());
    e.command(answer(0));
    ack(&mut e, receipt_ticket(&log));
    e.command(CommandEnvelope { session: B, connection: conns[1], command: AgentCommand::Interrupt { turn: "turn".into() } });
    assert_eq!(log.lines().iter().map(|(conn, _)| *conn).collect::<Vec<_>>(), conns[..2]);
    assert_eq!(e.sessions[&sessions[2]].state.status().approvals.len(), 1);
    for (i, s) in sessions.iter().enumerate() {
        let text = e.sessions[s]
            .state
            .transcript()
            .live()
            .filter_map(|b| match &b.body {
                Body::Assistant { text, .. } => Some(text.to_string()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(text, format!("thread-{}", i + 1));
    }
}

#[test]
fn interleaved_questions_and_usage_are_routed_only_to_their_original_chats() {
    let ids = [A, B, SessionId(3)];
    let paths = ["/same", "/same", "/other"];
    let mut adapters: Vec<_> = ids.iter().enumerate().map(|(i, id)| connected(ConnectionId(i as u64 + 1), *id, &format!("s{i}"), paths[i])).collect();
    let mut approvals = Vec::new();
    for (i, a) in adapters.iter_mut().enumerate() {
        let mut out = Outbox::default();
        let request = json!({"method":"interaction/requestUserInput","id":"server-9","params":{
            "sessionId":format!("s{i}"),"turnId":"turn","toolCallId":"call2","toolName":"AskUserQuestion","requestId":"ask",
            "questions":[{"header":"Test","question":format!("Which {i}?"),"options":[{"label":"A","value":"a"}]}]
        }});
        a.line(3, request.to_string().as_bytes(), &mut out);
        let AgentEvent::ApprovalRequested(r) = &out.events[0].event else { panic!("missing question") };
        assert_eq!(out.events[0].session, ids[i]);
        approvals.push(r.id);
    }
    for i in [2, 0, 1] {
        let a = &mut adapters[i];
        let mut out = Outbox::default();
        let response = |index: usize| AgentCommand::ResolveApproval { id: approvals[index], option: "zcode-input".into(), answers: Answers(std::collections::BTreeMap::from([("0".into(), vec!["A".into()])])), note: None };
        a.command(4, ids[i], response((i + 1) % 3), &mut out);
        assert!(out.lines.is_empty());
        a.command(5, ids[i], response(i), &mut out);
        let wire: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
        assert_eq!(wire["result"]["content"]["answers"][format!("Which {i}?")], "a");
        let mut out = Outbox::default();
        for j in [(i + 1) % 3, i, i] {
            let frame = json!({"method":"session/event","params":{"sessionId":format!("s{j}"),"turnId":"turn","seq":2,"eventId":"terminal","type":"turn.completed","payload":{"resultType":"success","usage":{"source":"provider","inputTokens":j+3,"outputTokens":2,"totalTokens":j+5}}}});
            a.line(6, frame.to_string().as_bytes(), &mut out);
        }
        let totals: Vec<_> = out
            .events
            .iter()
            .filter_map(|r| match &r.event {
                AgentEvent::TurnUsage { usage, .. } => Some((r.session, usage.total)),
                _ => None,
            })
            .collect();
        assert_eq!(totals, [(ids[i], Some(i as u64 + 5))]);
    }
}

#[test]
fn isolated_wsl_probe_publishes_only_after_verified_snapshot_and_close() {
    for configured in [false, true] {
        let (mut e, log) = engine();
        e.settings.zcode = true;
        e.ports.adapters = Box::new(crate::boot::Adapters);
        let target = Target::wsl("guid", "Ubuntu", "user");
        let scope = QuotaScope { provider: ProviderKind::ZCode, login: Some(73), target: target.clone() };
        e.settings.logins.push(syntra_core::quota::SavedLogin { scope: scope.clone(), preferred: true, name: "fixture".into() });
        e.settings.provider_paths.push((ProviderKind::ZCode, target.clone(), "/opt/zcode".into()));
        e.check_profile(scope.clone());
        let generation = e.hosts[&target].generation;
        e.host_event(HostEvent::Ready { generation, facts: TargetFacts { registration: Some("guid".into()), distro: Some("Ubuntu".into()), ..facts() } });
        let conn = *e.processes.keys().next().unwrap();
        let launch = e.profile_launch(&e.processes[&conn]).unwrap();
        assert_eq!(launch.args, ["app-server", "--stdio"]);
        assert!(launch.env.contains(&("SYNTRA_ZCODE_PATH".into(), Some("/opt/zcode".into()))));
        assert!(launch.env.contains(&("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE".into(), None)));
        e.host_event(HostEvent::Spawned { connection: conn, executable: "/opt/zcode".into() });
        let respond = |e: &mut Engine, id, result: Value| {
            e.written(conn, None);
            e.host_event(HostEvent::Line { connection: conn, bytes: json!({"id":id,"result":result}).to_string().into_bytes() });
        };
        respond(&mut e, 1, capabilities());
        let open = log.requests().pop().unwrap();
        assert_eq!(open["params"]["persistence"], "deferred");
        respond(&mut e, 2, snapshot(open["params"]["sessionId"].as_str().unwrap(), "/home", configured));
        assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Setup { setup: ProviderSetup::Ready { .. }, .. })));
        respond(&mut e, 3, json!({"closed":true}));
        assert!(e.processes.is_empty());
        assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u,Update::Setup{provider:ProviderKind::ZCode,login:Some(73),target:t,setup} if t==&target && match setup{
            ProviderSetup::Ready{models,capabilities,..} if configured=>models[0].id=="fixture/glm-test"&&capabilities.images,
            ProviderSetup::Ready{models,..}=>models.iter().all(|m| m.unavailable),
            _=>false
        })));
    }
}

#[test]
fn history_saved_with_the_removed_turn_field_still_loads() {
    let saved = r#"{"claude_unwritten":true,"zcode_turn":"turn_1","account":7}"#;
    let history: syntra_core::records::SessionHistory = serde_json::from_str(saved).unwrap();
    assert!(history.deferred_creation);
    assert_eq!(history.account, Some(7));
    assert!(!serde_json::to_string(&history).unwrap().contains("zcode_turn"));
}
