#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use std::collections::BTreeMap;

const CHAT: SessionId = SessionId(21);

fn settings() -> ProviderSettings {
    ProviderSettings { model: Some("fixture/glm-test".into()), ..Default::default() }
}

fn spec(resume: bool) -> SessionSpec {
    SessionSpec { cwd: TargetPath { path: "/project".into(), target: Target::Local }, settings: settings(), open: if resume { Open::Resume("session".into()) } else { Open::New { wanted: "session".into() } } }
}

fn snapshot() -> Value {
    json!({
        "protocol":{"name":"ZCode Protocol","version":1},
        "slashCommands":[{"name":"compact","source":"builtin"}],
        "session":{"sessionId":"session","workspace":{"workspacePath":"/project","workspaceKey":"/project"}},
        "settings":{"mode":{"current":"build"},"model":{"available":[
            {"ref":{"providerId":"fixture","modelId":"glm-test"},"providerLabel":"fixture","label":"GLM test","contextWindow":1000000,
             "reasoning":{"levels":[{"value":"low","label":"low"},{"value":"max","label":"max"}],"defaultLevel":"max"},
             "properties":{"inputFormat":{"supportsText":true,"supportsImage":true}}},
            {"ref":{"providerId":"other","modelId":"glm-test"},"label":"GLM test","properties":{"inputFormat":{"supportsText":true,"supportsImage":false}}}
        ]}},
        "runtime":{"eventSeq":0,"pendingRequestIds":[],"contextUsage":{"used":14,"size":1000}}
    })
}

fn receive(a: &mut ZCode, v: Value) -> Outbox {
    let mut out = Outbox::default();
    a.line(20, &encode(v), &mut out);
    out
}

fn reply(a: &mut ZCode, id: u64, result: Value) -> Outbox {
    receive(a, json!({"id":id,"result":result}))
}

fn command(a: &mut ZCode, c: AgentCommand) -> Outbox {
    let mut out = Outbox::default();
    a.command(30, CHAT, c, &mut out);
    out
}

fn frame(out: &Outbox) -> Value {
    assert_eq!(out.lines.len(), 1, "{out:?}");
    assert_eq!(out.lines[0].bytes.last(), Some(&b'\n'));
    serde_json::from_slice(&out.lines[0].bytes).unwrap()
}

fn event(a: &mut ZCode, seq: u64, kind: &str, payload: Value) -> Outbox {
    event_in(a, "turn", seq, kind, payload)
}

fn event_in(a: &mut ZCode, turn: &str, seq: u64, kind: &str, payload: Value) -> Outbox {
    receive(a, json!({"method":"session/event","params":{"sessionId":"session","turnId":turn,"seq":seq,"eventId":format!("event-{seq}"),"type":kind,"payload":payload}}))
}

fn start(a: &mut ZCode) -> Outbox {
    let mut out = Outbox::default();
    a.started(10, &mut out);
    assert_eq!(frame(&out), json!({"id":1,"method":"runtime/capabilities","params":{}}));
    reply(a, 1, json!({"historyFirst":true,"independentPlanState":true,"sessionLifecycleWorkspace":true}))
}

fn ready() -> ZCode {
    let mut a = ZCode::session(ConnectionId(3), CHAT, spec(false));
    assert_eq!(a.launch().args, ["app-server", "--stdio"]);
    assert_eq!(a.launch().cwd, "/project");
    let open = frame(&start(&mut a));
    assert_eq!(open["method"], "session/create");
    assert_eq!(open["params"]["mode"], "build");
    assert_eq!(open["params"]["persistence"], "deferred");
    assert_eq!(open["params"]["sessionId"], "session");
    let out = reply(&mut a, 2, snapshot());
    assert_eq!(frame(&out)["params"]["deliveryKind"], "desktop-continuous");
    assert!(matches!(out.account.as_slice(),[AgentEvent::ModelsListed{models}] if models.len()==2 && models[0].default_effort.as_deref()==Some("max")));
    let out = reply(&mut a, 3, json!({"sessionId":"session","eventSeq":0,"events":[]}));
    assert!(matches!(&out.events[0].event,AgentEvent::Ready(r) if r.capabilities.images && r.capabilities.steer));
    a
}

fn send(settings: ProviderSettings) -> AgentCommand {
    AgentCommand::Send { message: "message".into(), text: "example".into(), attachments: vec![], settings }
}

fn active() -> ZCode {
    let mut a = ready();
    let out = command(&mut a, send(settings()));
    let wire = frame(&out);
    assert_eq!(wire["method"], "v4/command");
    assert_eq!(wire["params"]["type"], "sendText");
    assert_eq!(wire["params"]["payload"]["modelSelection"], json!({"providerId":"fixture","modelId":"glm-test","options":{"reasoningLevel":"max"}}));
    let out = event(&mut a, 2, "turn.started", json!({"inputId":"message","foregroundExecutionId":"runtime_command_1"}));
    assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::TurnStarted{turn,..} if turn.as_str()=="turn")));
    let ack = reply(&mut a, 4, json!({"status":"accepted","commandId":"message","result":{"type":"inputAccepted","delivery":"startNow","inputId":"message"}}));
    assert!(ack.events.is_empty());
    a
}

fn permission(rpc: Value) -> Value {
    json!({"method":"interaction/requestPermission","id":rpc,"params":{
        "sessionId":"session","turnId":"turn","requestId":"perm","toolName":"Write","toolCallId":"call1","riskLevel":"medium",
        "input":{"file_path":"proof.txt","content":"permission verified"},"reason":"Tool has side effects and requires approval",
        "options":[
            {"optionId":"allow_once","name":"Allow once","kind":"allow_once","response":{"decision":"allow","reason":"Approved once"}},
            {"optionId":"allow_project","name":"Always allow in this project","kind":"allow_always","response":{"decision":"allow","permissionUpdates":[{"behavior":"allow","rules":[{"toolName":"Write","ruleContent":"proof.txt"}],"type":"addRules"}]}},
            {"optionId":"deny","kind":"deny","name":"Deny","response":{"decision":"deny"}}
        ]
    }})
}

#[test]
fn callbacks_require_the_exact_turn_or_a_proven_child() {
    let mut a = active();
    let mut v = permission(json!("server-8"));
    v["params"].as_object_mut().unwrap().remove("turnId");
    assert_eq!(frame(&receive(&mut a, v.clone()))["result"]["decision"], "deny");
    v["params"]["turnId"] = json!("child");
    v["params"]["origin"] = json!({"kind":"subagent","agentId":"worker","childSessionId":"sub","childTurnId":"child","parentTurnId":"old","parentSessionId":"session"});
    assert_eq!(frame(&receive(&mut a, v.clone()))["result"]["decision"], "deny");
    v["params"]["origin"]["parentTurnId"] = json!("turn");
    assert!(approval(&receive(&mut a, v)).blocking);
}

fn approval(out: &Outbox) -> &ApprovalRequest {
    let AgentEvent::ApprovalRequested(request) = &out.events[0].event else { panic!("missing request") };
    request
}

fn resolve(id: ApprovalId, option: &str) -> AgentCommand {
    AgentCommand::ResolveApproval { id, option: option.into(), answers: Answers::default(), note: None }
}

#[test]
fn approval_reannouncement_exactly_once_and_rules_are_explicit() {
    for (option, decision) in [("allow_once", "allow"), ("allow_project", "allow"), ("deny", "deny")] {
        let mut a = active();
        let out = receive(&mut a, permission(json!("server-8")));
        let request = approval(&out);
        assert!(request.options.iter().any(|o| matches!(&o.kind,ApprovalChoice::AllowRule{rule} if rule=="Write(proof.txt)")));
        assert!(receive(&mut a, permission(json!(19))).events.is_empty());
        let reply = command(&mut a, resolve(request.id, option));
        assert_eq!(reply.lines[0].only_during, Some("turn".into()));
        let wire = frame(&reply);
        assert_eq!(wire["id"], 19);
        assert_eq!(wire["result"]["decision"], decision);
        assert_eq!(wire["result"]["permissionUpdates"].is_array(), option == "allow_project");
        assert!(command(&mut a, resolve(request.id, option)).lines.is_empty());
    }
}

#[test]
fn expired_or_cross_session_permission_never_allows() {
    let mut a = active();
    let mut p = permission(json!(1));
    p["params"]["sessionId"] = json!("foreign");
    assert_eq!(frame(&receive(&mut a, p))["result"]["decision"], "deny");
    let mut unsafe_request = permission(json!(2));
    unsafe_request["params"]["options"][0]["response"]["permissionUpdates"] = json!([{"behavior":"allow"}]);
    let out = receive(&mut a, unsafe_request);
    let req = approval(&out);
    assert!(!req.options.iter().any(|o| o.kind == ApprovalChoice::AllowOnce));
    let out = event(&mut a, 3, "permission.resolved", json!({"requestId":"perm","toolCallId":"call1","decision":"deny"}));
    assert!(matches!(out.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
    assert!(command(&mut a, resolve(req.id, "allow_project")).lines.is_empty());
    let reply = receive(&mut a, json!({"method":"interaction/newPermission","id":"unknown","params":{}}));
    assert_eq!(frame(&reply)["error"]["code"], -32601);
}

#[test]
fn deny_and_stop_targets_the_execution_not_a_later_turn() {
    let mut a = active();
    let id = approval(&receive(&mut a, permission(json!(1)))).id;
    let out = command(&mut a, resolve(id, "deny-stop"));
    assert_eq!(out.lines.len(), 2);
    let stop: Value = serde_json::from_slice(&out.lines[1].bytes).unwrap();
    assert_eq!(stop["params"]["type"], "stop");
    assert_eq!(stop["params"]["payload"]["expectedForegroundExecutionId"], "runtime_command_1");
    assert!(command(&mut a, AgentCommand::Interrupt { turn: "other".into() }).lines.is_empty());
    event(&mut a, 3, "turn.completed", json!({"resultType":"cancelled"}));
    let out = receive(&mut a, json!({"method":"state.updated","params":{"sessionId":"session","scope":"session","reason":"prompt_completed"}}));
    assert!(matches!(out.events[0].event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
    assert!(reply(&mut a, 5, json!({"status":"accepted"})).events.is_empty());
}

#[test]
fn question_answers_bind_to_the_exact_original_question() {
    let mut a = active();
    let out = receive(
        &mut a,
        json!({"method":"interaction/requestUserInput","id":"server-9","params":{
            "sessionId":"session","turnId":"turn","toolCallId":"call2","toolName":"AskUserQuestion","requestId":"ask",
            "questions":[{"header":"Test","question":"Which?","options":[{"label":"A","value":"a"}]},{"header":"Second","question":"Why?","options":[{"label":"B","value":"b"}]}]
        }}),
    );
    let req = approval(&out);
    assert!(req.pinned_question());
    let answers = Answers(BTreeMap::from([("0".into(), vec!["A".into()]), ("1".into(), vec!["Other text".into()])]));
    let response = command(&mut a, AgentCommand::ResolveApproval { id: req.id, option: "zcode-input".into(), answers, note: None });
    assert_eq!(frame(&response)["result"]["content"]["answers"], json!({"Which?":"a","Why?":"Other text"}));
}

#[test]
fn duplicated_unicode_events_private_reasoning_and_token_totals() {
    let mut a = active();
    let payload = json!({"kind":"text_delta","delta":"🙂я".repeat(90000)});
    assert!(event(&mut a, 3, "model.streaming", json!({"kind":"reasoning_delta","delta":"private"})).events.is_empty());
    let text = event(&mut a, 4, "model.streaming", payload.clone());
    assert!(matches!(&text.events[0].event,AgentEvent::TextDelta{text,..} if text.len()==540000));
    assert!(event(&mut a, 4, "model.streaming", payload).events.is_empty());
    assert!(event(&mut a, 5, "new.message", json!({})).events.is_empty());
    assert_eq!(a.unread().unknown, 1);
    let result = json!({"resultType":"success","tokenCount":3,"response":"fallback","usage":{"source":"provider","inputTokens":2,"outputTokens":1,"totalTokens":3,"cacheReadTokens":0}});
    let out = event(&mut a, 6, "turn.completed", result.clone());
    assert!(matches!(&out.events[1].event,AgentEvent::TurnUsage{usage,..} if usage.total==Some(3)&&usage.cached_input==Some(0)&&usage.cache_write.is_none()));
    assert!(event(&mut a, 7, "turn.completed", result).events.is_empty());
    let mut out = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(5), &mut out);
    assert!(matches!(out.events[0].event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
}

#[test]
fn only_a_proven_first_preflight_rejection_preserves_the_deferred_session() {
    for (status, reason, deferred) in [("rejected", "modelUnavailable", true), ("failed", "fault.command.executionFailed", false)] {
        let mut a = ready();
        command(&mut a, send(settings()));
        let result = reply(&mut a, 4, json!({"commandId":"message", "status":status, "reasonCode":reason}));
        assert_eq!(result.unmaterialized_session.is_some(), deferred);
        assert!(result.lines.is_empty());
    }
}

#[test]
fn auth_quota_throttling_and_billing_never_trigger_replay() {
    let mut a = ZCode::session(ConnectionId(1), CHAT, spec(true));
    start(&mut a);
    let response = receive(&mut a, json!({"id":2,"error":{"data":{"status":401}}}));
    assert!(matches!(response.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::PermissionDenied, .. }));
    let mut diagnostics = HashSet::new();
    for message in ["model quota exhausted", "insufficient_quota", "rate limit", "network connection reset"] {
        let mut a = active();
        let failure = event(&mut a, 3, "turn.failed", json!({"error":{"message":format!("{message} private-text")}}));
        assert!(failure.lines.is_empty());
        assert_eq!(failure.events.iter().any(|e| matches!(&e.event, AgentEvent::UsageLimit(limit) if !limit.resumable && limit.resets_at_ms.is_none())), message.contains("exhausted"));
        let mut out = Outbox::default();
        a.expire_response(Instant::now() + Duration::from_secs(5), &mut out);
        let AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } = &out.events[0].event else { panic!("failed turn expected") };
        assert!(!message.contains("private-text"));
        assert!(diagnostics.insert(message.clone()));
        assert!(out.lines.is_empty());
    }
}

#[test]
fn active_snapshot_workers_refresh_until_they_finish() {
    let mut a = ready();
    let mut s = snapshot();
    let mut out = Outbox::default();
    s["projection"]["backgroundJobs"] = json!([{"taskId":"agent","taskKind":"subagent","status":"running","startedAt":"2026-01-01T00:00:00.000Z"}]);
    a.context(&s, &mut out);
    assert!(matches!(&out.events[1].event, AgentEvent::WorkerUpserted(w) if w.kind==WorkerKind::Agent && w.started_ms==Some(1767225600000)));
    a.expire_response(Instant::now() + Duration::from_secs(6), &mut out);
    assert_eq!(frame(&out)["method"], "session/read");
    receive(&mut a, json!({"id":4,"error":{"code":-32000}}));
    let mut retry = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(11), &mut retry);
    assert_eq!(frame(&retry)["method"], "session/read");
    s["projection"]["backgroundJobs"][0]["status"] = json!("completed");
    let done = reply(&mut a, 5, s);
    assert!(matches!(&done.events[1].event, AgentEvent::WorkerUpserted(w) if w.status==WorkerStatus::Completed));
    assert!(a.response_deadline().is_none());
}

#[test]
fn an_unrelated_worker_is_never_associated_with_the_current_turn() {
    let mut a = active();
    let mut out = Outbox::default();
    a.jobs(&json!([{"taskId":"old","status":"running","toolCallId":"call"}]), &mut out);
    assert!(matches!(&out.events[0].event, AgentEvent::WorkerUpserted(w) if w.operation.is_none()));
    for _ in 0..3 {
        a.jobs_unavailable(&mut out);
    }
    assert!(matches!(&out.events[1].event, AgentEvent::WorkerUpserted(w) if w.status == WorkerStatus::Lost));
    assert!(a.workers.refresh.is_none());
}

#[test]
fn protocol_and_exact_resume_fail_closed() {
    for (path, value) in [("/protocol/version", json!(2)), ("/session/sessionId", json!("latest")), ("/session/workspace/workspacePath", json!("/other"))] {
        let mut a = ZCode::session(ConnectionId(1), CHAT, spec(true));
        let request = frame(&start(&mut a));
        assert_eq!(request["method"], "session/resume");
        assert_eq!(request["params"]["sessionId"], "session");
        let mut data = snapshot();
        *data.pointer_mut(path).unwrap() = value;
        let failed = reply(&mut a, 2, data);
        assert!(failed.lines.is_empty());
        assert!(matches!(failed.events[0].event, AgentEvent::Disconnected { .. }));
    }
}

#[test]
fn no_automatic_model_or_access_fallback() {
    for permissions in [PermissionMode::Ask, PermissionMode::Plan, PermissionMode::AcceptEdits, PermissionMode::Full, PermissionMode::ReadOnly] {
        let mut a = ready();
        let out = command(&mut a, send(ProviderSettings { permissions, ..settings() }));
        if permissions == PermissionMode::ReadOnly {
            assert!(out.lines.is_empty());
            continue;
        }
        let payload = &frame(&out)["params"]["payload"];
        assert_eq!(payload["planEnabled"], permissions == PermissionMode::Plan);
        assert_eq!(payload["mode"], if permissions == PermissionMode::Plan { "build" } else { mode(permissions).unwrap() });
    }
    let mut a = ready();
    for model in [None, Some("glm-test".into()), Some("new/glm-test".into())] {
        assert!(command(&mut a, send(ProviderSettings { model, ..settings() })).lines.is_empty());
    }
    let mut input = send(ProviderSettings { model: Some("other/glm-test".into()), ..settings() });
    if let AgentCommand::Send { attachments, .. } = &mut input {
        attachments.push(Attachment { source: TargetPath { path: "/project/file.png".into(), target: Target::Local }, media_type: "image/png".into(), image: true });
    }
    assert!(command(&mut a, input).lines.is_empty());
}

#[test]
fn malformed_or_lost_reply_does_not_repeat() {
    let mut a = ready();
    command(&mut a, send(settings()));
    let mut out = Outbox::default();
    a.line(34, br#"{"broken":"#, &mut out);
    assert_eq!(a.unread().malformed, 1);
    assert!(out.lines.is_empty());
    assert!(matches!(out.events[0].event, AgentEvent::MessageUnconfirmed { .. }));
    assert!(matches!(out.events[1].event, AgentEvent::Disconnected { .. }));
    assert!(reply(&mut a, 4, json!({"status":"accepted"})).lines.is_empty());
}

#[test]
fn tool_input_omission_and_metadata_diff() {
    let mut a = active();
    event(&mut a, 3, "model.streaming", json!({"kind":"tool_call","toolCallId":"c","toolName":"Edit","input":{"file_path":"proof.txt"}}));
    let out = event(&mut a, 4, "tool.updated", json!({"kind":"scheduled","toolCallId":"c","toolName":"Edit","inputOmitted":true}));
    assert!(matches!(&out.events[0].event,AgentEvent::OperationStarted{operation,..} if operation.paths==["proof.txt"]));
    let out = event(
        &mut a,
        5,
        "part.upserted",
        json!({"part":{"type":"tool","callId":"c","state":{"status":"completed","output":"ok"},"metadata":{"display":{"kind":"file_diff","filePath":"proof.txt","additions":1,"deletions":1,"structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-a","+b"]}]}}}}),
    );
    assert!(matches!(&out.events[0].event,AgentEvent::OperationFinished{result,..} if result.changes[0].diff.as_deref()==Some("@@ -1,1 +1,1 @@\n-a\n+b\n")));
}

#[test]
fn stale_state_notifications_do_not_end_live_or_waiting_turns() {
    let mut a = active();
    for reason in ["prompt_completed", "prompt_failed"] {
        let out = receive(&mut a, json!({"method":"state.updated","params":{"sessionId":"session","scope":"session","reason":reason}}));
        assert!(out.events.is_empty());
        assert!(!a.is_idle());
    }
    event(&mut a, 3, "turn.completed", json!({"resultType":"success"}));
    a.expire_response(Instant::now() + Duration::from_secs(4), &mut Outbox::default());
    let mut next = send(settings());
    if let AgentCommand::Send { message, .. } = &mut next {
        *message = "next".into();
    }
    assert!(!command(&mut a, next).lines.is_empty());
    let out = receive(&mut a, json!({"method":"state.updated","params":{"sessionId":"session","scope":"session","reason":"prompt_failed"}}));
    assert!(out.events.is_empty());
    assert!(!a.is_idle());
}

#[test]
fn compaction_requires_an_advertised_builtin() {
    for commands in [Value::Null, json!([{"name":"compact","source":"custom"},{"name":"goal","source":"builtin"}])] {
        let mut a = ZCode::session(ConnectionId(3), CHAT, spec(false));
        start(&mut a);
        let mut data = snapshot();
        data["slashCommands"] = commands;
        reply(&mut a, 2, data);
        let out = reply(&mut a, 3, json!({"sessionId":"session","eventSeq":0,"events":[]}));
        assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::CommandsListed { names } if names.is_empty())));
        let out = command(&mut a, AgentCommand::Compact);
        assert!(out.lines.is_empty());
        assert!(matches!(out.events[0].event, AgentEvent::CommandRejected { reason: RejectReason::Unsupported, .. }));
    }
}

#[test]
fn accepted_compaction_has_a_completion_deadline() {
    let mut a = ready();
    let wire = frame(&command(&mut a, AgentCommand::Compact));
    assert_eq!(wire["params"]["type"], "compact");
    reply(&mut a, 4, json!({"status":"accepted","commandId":wire["params"]["commandId"]}));
    let mut out = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(301), &mut out);
    assert!(out.lines.is_empty());
    assert!(matches!(out.events[0].event, AgentEvent::Compacting(false)));
    assert!(matches!(out.events[1].event, AgentEvent::Disconnected { .. }));
}

#[test]
fn plan_requires_explicit_approval_with_visible_scope() {
    let mut a = active();
    let out = receive(
        &mut a,
        json!({"method":"interaction/requestUserInput","id":"plan","params":{
            "sessionId":"session","turnId":"turn","toolCallId":"call3","toolName":"ExitPlanMode","requestId":"approval","schema":{"interaction":"plan_approval","toolName":"ExitPlanMode"},
            "questions":[{"header":"Plan","question":"Review this implementation plan.","options":[{"label":"Approve","value":"approve"}]}],"input":{"plan":"Create proof.txt"}
        }}),
    );
    assert!(out.lines.is_empty());
    let request = approval(&out);
    assert!(matches!(&request.subject,ApprovalSubject::Tool{input,..} if input.contains("proof.txt")));
    assert_eq!(frame(&command(&mut a, resolve(request.id, "approve-plan")))["result"], json!({"action":"accept","content":{"answer":"approve"}}));
}

#[test]
fn large_unicode_tool_output_is_bounded_without_closing_the_session() {
    let mut a = active();
    event(&mut a, 3, "tool.updated", json!({"kind":"scheduled","toolName":"Read","toolCallId":"large","input":{"file_path":"sample.txt"}}));
    let out = event(&mut a, 4, "tool.updated", json!({"kind":"result","toolCallId":"large","duration":8,"result":{"success":true,"content":"я🙂".repeat(1_500_000)}}));
    let AgentEvent::OperationFinished { result, .. } = &out.events[0].event else { panic!("missing output") };
    let text = result.output.as_ref().unwrap();
    assert!(text.len() <= (256 << 10) + 3 && text.ends_with('…') && !text.contains('�'));
    assert!(!a.closed);
    assert_eq!(a.unread().malformed, 0);
}

#[test]
fn edit_without_display_uses_turn_summary_once_for_the_correct_file() {
    for standalone in [false, true] {
        let mut a = active();
        a.turn.as_mut().unwrap().message_id = Some("msg".into());
        a.spec.cwd.path = r"C:\Work".into();
        for (index, path) in ["proof.txt", "other.txt", "proof.txt"].iter().enumerate() {
            let seq = 3 + index as u64 * 2;
            let call = format!("call-{index}");
            event(&mut a, seq, "tool.updated", json!({"kind":"scheduled","toolName":"Write","toolCallId":call,"input":{"file_path":path}}));
            let out = event(&mut a, seq + 1, "tool.updated", json!({"kind":"result","toolCallId":call,"duration":13,"result":{"success":true,"content":"File created"}}));
            assert!(matches!(&out.events[0].event, AgentEvent::EditFinished { result, .. } if result.duration_ms == Some(13) && result.changes.is_empty()));
        }
        let summary = json!({"messageId":"msg","version":1,"files":1,"additions":2,"deletions":1,"items":[{"path":r"C:\Work\proof.txt","additions":2,"deletions":1,"writeCount":2,"toolNames":["Write"]}]});
        if !standalone {
            event(&mut a, 9, "session.updated", json!({"querySource":"main_turn","fileChanges":summary}));
        }
        event(&mut a, 10, "turn.completed", json!({"resultType":"success"}));
        event(&mut a, 11, "session.updated", summary.clone());
        let mut foreign = summary;
        foreign["messageId"] = json!("another");
        foreign["version"] = json!(2);
        foreign["items"][0]["additions"] = json!(100);
        event(&mut a, 12, "session.updated", foreign);
        let out = receive(&mut a, json!({"method":"state.updated","params":{"sessionId":"session","scope":"session","reason":"prompt_completed"}}));
        let results: Vec<_> = out.events.iter().filter_map(|r| if let AgentEvent::EditChanges { changes, .. } = &r.event { Some(changes) } else { None }).collect();
        assert_eq!(results.len(), 3);
        assert!(results[0].is_empty() && results[1].is_empty());
        assert_eq!(*results[2], [FileChange { path: r"C:\Work\proof.txt".into(), kind: ChangeKind::Modify, moved_to: None, added: 2, removed: 1, diff: None }]);
    }
}

#[test]
fn exit_during_a_turn_leaves_one_unknown_record() {
    let mut a = ready();
    let sent = command(&mut a, send(settings()));
    let began = event(&mut a, 2, "turn.started", json!({"inputId":"message","foregroundExecutionId":"runtime_command_1"}));
    let mut exited = Outbox::default();
    a.exited(Some(1), "", &mut exited);
    crate::tests::assert_exit_closes_the_turn_once(CHAT, ConnectionId(3), vec![sent, began, exited]);
}

fn background() -> Value {
    json!({"input":"task finished","inputId":"bg","inputSource":"background_task","backgroundSource":"bash","originMeta":{"backgroundSource":"bash","workId":"exec_1"},"foregroundExecutionId":"runtime_command_9"})
}

fn queued_ack(a: &mut ZCode, delivery: &str) -> Outbox {
    reply(a, 4, json!({"status":"accepted","commandId":"message","result":{"type":"inputAccepted","delivery":delivery,"inputId":"message"}}))
}

fn expire(a: &mut ZCode, seconds: u64) -> Outbox {
    let mut out = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(seconds), &mut out);
    out
}

fn state(a: &mut ZCode, reason: &str) -> Outbox {
    receive(a, json!({"method":"state.updated","params":{"sessionId":"session","scope":"session","reason":reason}}))
}

fn kinds(out: &Outbox) -> Vec<&AgentEvent> {
    out.events.iter().map(|r| &r.event).collect()
}

#[test]
fn background_turn_is_shown_stoppable_and_asks_for_permission() {
    let mut a = ready();
    let started = event(&mut a, 1, "turn.started", background());
    assert!(matches!(kinds(&started)[..], [AgentEvent::TurnStarted { turn, origin: TurnOrigin::Worker { id } }] if turn.as_str() == "turn" && id.as_str() == "exec_1"));
    assert!(!a.is_idle());
    let text = event(&mut a, 2, "model.streaming", json!({"kind":"text_delta","delta":"AUTONOMOUS"}));
    assert!(matches!(kinds(&text)[..], [AgentEvent::TextDelta { .. }]));
    let id = approval(&receive(&mut a, permission(json!("server-8")))).id;
    assert_eq!(frame(&command(&mut a, resolve(id, "deny")))["result"]["decision"], "deny");
    let stop = frame(&command(&mut a, AgentCommand::Interrupt { turn: "turn".into() }));
    assert_eq!(stop["params"]["type"], "stop");
    assert_eq!(stop["params"]["payload"], json!({"expectedForegroundExecutionId":"runtime_command_9"}));
    event(&mut a, 3, "turn.completed", json!({"resultType":"cancelled","inputId":"bg"}));
    let out = expire(&mut a, 1);
    assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }]));
    assert_eq!(frame(&out)["method"], "session/read");
    assert!(a.is_idle());
}

#[test]
fn message_queued_behind_a_background_turn_waits_for_its_own_turn() {
    for (delivery, acknowledged_first) in [("queue", false), ("queue", true), ("guide", false)] {
        let mut a = ready();
        command(&mut a, send(settings()));
        if acknowledged_first {
            assert!(queued_ack(&mut a, delivery).events.is_empty());
        }
        let started = event_in(&mut a, "bg-turn", 1, "turn.started", background());
        assert!(matches!(kinds(&started)[..], [AgentEvent::TurnStarted { origin: TurnOrigin::Unknown, .. }, AgentEvent::BackgroundTurn { turn, id: Some(id), pending }] if turn.as_str() == "bg-turn" && id.as_str() == "exec_1" && pending.as_str() == "message"));
        if !acknowledged_first {
            assert!(queued_ack(&mut a, delivery).events.is_empty());
        }
        let quiet = expire(&mut a, 3600);
        assert!(quiet.events.is_empty() && quiet.lines.is_empty(), "{quiet:?}");
        event_in(&mut a, "bg-turn", 2, "turn.completed", json!({"resultType":"success","inputId":"bg"}));
        let own = event(&mut a, 3, "turn.started", json!({"inputId":"message","foregroundExecutionId":"runtime_command_10"}));
        assert!(own.lines.is_empty());
        assert!(matches!(
            kinds(&own)[..],
            [AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed }, AgentEvent::SettingsApplied(_), AgentEvent::TurnStarted { origin: TurnOrigin::User { message }, .. }] if turn.as_str() == "bg-turn" && message.as_str() == "message"
        ));
        let stop = frame(&command(&mut a, AgentCommand::Interrupt { turn: "turn".into() }));
        assert_eq!(stop["params"]["payload"]["expectedForegroundExecutionId"], "runtime_command_10");
    }
}

#[test]
fn message_held_behind_a_stopped_turn_is_rejected_and_never_resent() {
    for acknowledged_first in [false, true] {
        let mut a = ready();
        let wire = frame(&command(&mut a, send(settings())));
        assert_eq!(wire["params"]["payload"]["heldQueueDisposition"], "clearQueueAndSend");
        event_in(&mut a, "bg-turn", 1, "turn.started", background());
        if acknowledged_first {
            queued_ack(&mut a, "queue");
        }
        event_in(&mut a, "bg-turn", 2, "turn.completed", json!({"resultType":"cancelled","inputId":"bg"}));
        let mut out = expire(&mut a, 1);
        assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }]));
        if !acknowledged_first {
            queued_ack(&mut a, "queue");
        }
        reply(&mut a, 5, snapshot());
        out = expire(&mut a, 4);
        assert!(matches!(kinds(&out)[..], [AgentEvent::CommandRejected { message: Some(key), reason: RejectReason::Busy, detail: Some(detail) }] if key.as_str() == "message" && detail == HELD), "{out:?}");
        assert!(out.lines.is_empty());
        assert!(!a.closed && a.is_idle());
    }
}

#[test]
fn acknowledged_message_may_start_late_but_not_never() {
    let mut a = ready();
    command(&mut a, send(settings()));
    queued_ack(&mut a, "startNow");
    assert!(expire(&mut a, 120).events.is_empty());
    let out = expire(&mut a, 301);
    assert!(matches!(kinds(&out)[..], [AgentEvent::MessageUnconfirmed { .. }, AgentEvent::Disconnected { .. }]));
    assert!(out.lines.is_empty());
}

fn background_agent(a: &mut ZCode, seq: u64, status: &str) -> Outbox {
    event(a, seq, "session.updated", json!({"taskId":"worker","toolCallId":"call","toolName":"Agent","taskKind":"subagent","childSessionId":"sub","status":status}))
}

fn child_permission() -> Value {
    let mut v = permission(json!("server-9"));
    v["params"]["turnId"] = json!("child");
    v["params"]["origin"] = json!({"kind":"subagent","agentId":"worker","childSessionId":"sub","childTurnId":"child","parentTurnId":"turn","parentSessionId":"session"});
    v
}

#[test]
fn background_agent_can_ask_after_its_parent_turn_ended() {
    for asked_during_turn in [false, true] {
        let mut a = active();
        background_agent(&mut a, 3, "running");
        let mut asked = asked_during_turn.then(|| receive(&mut a, child_permission()));
        event(&mut a, 4, "turn.completed", json!({"resultType":"success"}));
        let ended = state(&mut a, "prompt_completed");
        assert!(!ended.events.iter().any(|r| matches!(r.event, AgentEvent::ApprovalResolved { .. })));
        assert!(a.is_idle());
        let asked = asked.take().unwrap_or_else(|| receive(&mut a, child_permission()));
        assert_eq!(asked.events[0].scope, Scope::Worker("worker".into()));
        let request = approval(&asked);
        assert!(request.operation.is_none());
        assert!(!request.options.iter().any(|o| o.kind == ApprovalChoice::DenyAndStop));
        let answer = command(&mut a, resolve(request.id, "allow_once"));
        assert_eq!(answer.lines[0].only_during, None);
        assert_eq!(frame(&answer)["id"], "server-9");
        assert_eq!(frame(&answer)["result"]["decision"], "allow");
    }
}

#[test]
fn only_a_known_running_background_agent_can_ask_after_the_turn() {
    for change in ["finished", "agent", "child", "turn", "session"] {
        let mut a = active();
        background_agent(&mut a, 3, "running");
        event(&mut a, 4, "turn.completed", json!({"resultType":"success"}));
        state(&mut a, "prompt_completed");
        let mut v = child_permission();
        match change {
            "finished" => drop(background_agent(&mut a, 5, "completed")),
            "agent" => v["params"]["origin"]["agentId"] = json!("stranger"),
            "child" => v["params"]["origin"]["childSessionId"] = json!("other"),
            "turn" => v["params"]["origin"]["parentTurnId"] = json!("old"),
            _ => v["params"]["origin"]["parentSessionId"] = json!("other"),
        }
        assert_eq!(frame(&receive(&mut a, v))["result"]["decision"], "deny", "{change}");
    }
}

#[test]
fn late_agent_request_closes_when_answered_elsewhere_or_when_the_agent_ends() {
    for resolved in [true, false] {
        let mut a = active();
        background_agent(&mut a, 3, "running");
        event(&mut a, 4, "turn.completed", json!({"resultType":"success"}));
        state(&mut a, "prompt_completed");
        let id = approval(&receive(&mut a, child_permission())).id;
        let out = if resolved { event(&mut a, 5, "permission.resolved", json!({"requestId":"perm","decision":"allow"})) } else { background_agent(&mut a, 5, "cancelled") };
        assert!(matches!(kinds(&out)[..], [AgentEvent::ApprovalResolved { id: closed, resolution: ApprovalResolution::Withdrawn }] if *closed == id));
        assert!(command(&mut a, resolve(id, "allow_once")).lines.is_empty());
    }
}

#[test]
fn optional_context_read_timeout_keeps_the_turn() {
    let mut a = active();
    let mut out = Outbox::default();
    a.jobs(&json!([{"taskId":"job","status":"running"}]), &mut out);
    assert!(a.refresh_context(CHAT, &mut out));
    let out = expire(&mut a, 31);
    assert!(!a.closed);
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::ContextUnavailable)));
    assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { .. } | AgentEvent::Disconnected { .. })));
    assert!(reply(&mut a, 5, snapshot()).events.is_empty());
    command(&mut a, AgentCommand::Interrupt { turn: "turn".into() });
    assert!(expire(&mut a, 31).events.iter().any(|r| matches!(r.event, AgentEvent::Disconnected { .. })));
}

#[test]
fn model_retries_are_shown_once_per_streak() {
    let mut a = active();
    let retry = |attempt: u64| json!({"type":"model_retry_scheduled","modelRequestSessionType":"main","attempt":attempt,"delayMs":2000,"reason":"rate_limited","statusCode":429,"message":"private-text"});
    let first = event(&mut a, 3, "session.updated", retry(1));
    assert!(matches!(kinds(&first)[..], [AgentEvent::Notice { severity: Severity::Warning, text, detail: Some(detail) }] if text.contains("ZCode") && text.contains("429") && !detail.contains("private-text")));
    assert!(event(&mut a, 4, "session.updated", retry(2)).events.is_empty());
    event(&mut a, 5, "model.streaming", json!({"kind":"text_delta","delta":"x"}));
    assert_eq!(event(&mut a, 6, "session.updated", retry(1)).events.len(), 1);
    event(&mut a, 7, "model.streaming", json!({"kind":"reasoning_delta","delta":"x"}));
    let mut child = retry(1);
    child["modelRequestSessionType"] = json!("subagent");
    assert!(event(&mut a, 8, "session.updated", child).events.is_empty());
}

#[test]
fn turn_usage_counts_the_main_agent_and_is_partial_with_subagents() {
    for agents in [false, true] {
        let mut a = active();
        if agents {
            event(&mut a, 3, "tool.updated", json!({"kind":"started","toolCallId":"c","toolName":"Agent","input":{"prompt":"x"}}));
        }
        let out = event(&mut a, 4, "turn.completed", json!({"resultType":"success","usage":{"source":"provider","inputTokens":2,"outputTokens":1,"totalTokens":3}}));
        let usage = out.events.iter().find_map(|r| if let AgentEvent::TurnUsage { usage, .. } = &r.event { Some(*usage) } else { None }).unwrap();
        assert_eq!(usage.usage_source, Some(UsageSource::MainAgent));
        assert_eq!((usage.total, usage.partial), (Some(3), agents));
    }
}

#[test]
fn stop_that_loses_the_race_with_completion_is_silent() {
    let noop = || json!({"status":"noop","reasonCode":"guard.stopTargetChanged"});
    let stop = || AgentCommand::Interrupt { turn: "turn".into() };
    let mut a = active();
    command(&mut a, stop());
    assert!(reply(&mut a, 5, noop()).events.is_empty());
    event(&mut a, 3, "turn.completed", json!({"resultType":"success"}));
    let late = command(&mut a, stop());
    assert!(late.events.is_empty() && late.lines.is_empty());
    assert!(matches!(kinds(&state(&mut a, "prompt_completed"))[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }]));
    let mut a = active();
    command(&mut a, stop());
    event(&mut a, 3, "turn.completed", json!({"resultType":"success"}));
    assert!(reply(&mut a, 5, json!({"status":"failed","reasonCode":"fault"})).events.is_empty());
    let mut a = active();
    command(&mut a, stop());
    assert!(matches!(kinds(&reply(&mut a, 5, json!({"status":"failed","reasonCode":"fault"})))[..], [AgentEvent::InterruptRejected { .. }]));
}

fn compacting() -> (ZCode, String) {
    let mut a = ready();
    let wire = frame(&command(&mut a, AgentCommand::Compact));
    let key = wire["params"]["commandId"].as_str().unwrap().to_owned();
    reply(&mut a, 4, json!({"status":"accepted","commandId":key}));
    let out = event(&mut a, 1, "turn.started", json!({"input":"/compact","inputId":key}));
    assert!(matches!(kinds(&out)[..], [AgentEvent::TurnStarted { origin: TurnOrigin::Worker { .. }, .. }]));
    (a, key)
}

#[test]
fn compaction_can_be_stopped() {
    let (mut a, key) = compacting();
    assert!(expire(&mut a, 3600).events.is_empty());
    let stop = frame(&command(&mut a, AgentCommand::Interrupt { turn: "turn".into() }));
    assert_eq!(stop["params"]["type"], "stop");
    assert_eq!(stop["params"]["payload"], json!({}));
    event(&mut a, 2, "turn.completed", json!({"resultType":"cancelled","inputId":key}));
    let out = state(&mut a, "session_compact_cancelled");
    assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }, AgentEvent::Compacting(false)]));
    assert!(a.is_idle());
}

fn guidance(turn: &str) -> AgentCommand {
    AgentCommand::Steer { turn: turn.into(), message: "advice".into(), text: "use tabs".into(), attachments: vec![] }
}

fn steered() -> ZCode {
    let mut a = active();
    let out = command(&mut a, guidance("turn"));
    let wire = frame(&out);
    assert_eq!(out.lines[0].only_during.as_ref().map(NativeId::as_str), Some("turn"));
    assert_eq!((&wire["params"]["type"], &wire["params"]["commandId"]), (&json!("sendText"), &json!("advice")));
    assert_eq!(wire["params"]["payload"], json!({"text":"use tabs","requestedDelivery":"guide"}));
    assert!(event(&mut a, 3, "turn.steerQueued", json!({"inputId":"advice","pendingInputId":"input_1","targetTurnId":"turn"})).events.is_empty());
    let id = wire["id"].as_u64().unwrap();
    let ack = reply(&mut a, id, json!({"status":"accepted","commandId":"advice","result":{"type":"inputAccepted","delivery":"queue","inputId":"advice"}}));
    assert!(ack.events.is_empty(), "{ack:?}");
    a
}

#[test]
fn guidance_is_confirmed_only_when_the_running_turn_reads_it() {
    let mut a = steered();
    event(&mut a, 4, "model.streaming", json!({"kind":"text_delta","delta":"Before"}));
    let other = event(&mut a, 5, "turn.steerDrained", json!({"pendingInputIds":["input_9"],"drainedInputs":[{"pendingInputId":"input_9","intent":{"sourceCommandId":"other"}}]}));
    assert!(other.events.is_empty());
    let read = event(&mut a, 6, "turn.steerDrained", json!({"pendingInputIds":["input_1"]}));
    assert!(matches!(kinds(&read)[..], [AgentEvent::TextClosed { .. }, AgentEvent::MessageAccepted { key }] if key.as_str() == "advice"), "{read:?}");
    let done = event(&mut a, 7, "turn.completed", json!({"resultType":"success","response":"Done","inputId":"message"}));
    assert!(!kinds(&done).iter().any(|e| matches!(e, AgentEvent::CommandRejected { .. })));
    assert!(matches!(kinds(&state(&mut a, "prompt_completed"))[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }]));
    assert!(a.is_idle());
}

#[test]
fn guidance_missed_by_a_finished_turn_starts_the_next_one() {
    let mut a = steered();
    event(&mut a, 4, "turn.completed", json!({"resultType":"success","response":"Done","inputId":"message"}));
    state(&mut a, "prompt_completed");
    let next = event_in(&mut a, "next", 5, "turn.started", json!({"inputId":"advice","foregroundExecutionId":"runtime_command_2"}));
    assert!(next.events.iter().any(|r| matches!(&r.event, AgentEvent::TurnStarted { origin: TurnOrigin::User { message }, .. } if message.as_str() == "advice")), "{next:?}");
}

#[test]
fn guidance_left_in_a_stopped_turn_is_reported_as_not_run() {
    let mut a = steered();
    event(&mut a, 4, "turn.completed", json!({"resultType":"cancelled","inputId":"message"}));
    state(&mut a, "prompt_completed");
    let mut out = Outbox::default();
    a.expire_response(Instant::now() + HOLD, &mut out);
    assert!(kinds(&out).iter().any(|e| matches!(e, AgentEvent::CommandRejected { message: Some(key), detail: Some(detail), .. } if key.as_str() == "advice" && detail == HELD)), "{out:?}");
    assert!(!a.closed && a.is_idle());
}

#[test]
fn guidance_is_refused_for_another_turn_a_second_message_or_attachments() {
    let refused = |out: &Outbox, expected: RejectReason| out.lines.is_empty() && matches!(kinds(out)[..], [AgentEvent::CommandRejected { message: Some(_), reason, .. }] if *reason == expected);
    assert!(refused(&command(&mut ready(), guidance("turn")), RejectReason::StaleTurn));
    assert!(refused(&command(&mut active(), guidance("old")), RejectReason::StaleTurn));
    assert!(refused(&command(&mut steered(), guidance("turn")), RejectReason::Busy));
    let mut a = active();
    command(&mut a, AgentCommand::Interrupt { turn: "turn".into() });
    assert!(refused(&command(&mut a, guidance("turn")), RejectReason::StaleTurn));
    let source = TargetPath { path: "/project/a.png".into(), target: Target::Local };
    let attachments = vec![Attachment { source, media_type: "image/png".into(), image: true }];
    assert!(refused(&command(&mut active(), AgentCommand::Steer { turn: "turn".into(), message: "advice".into(), text: "look".into(), attachments }), RejectReason::Unsupported));
}

#[test]
fn provider_status_and_underlying_text_explain_a_failed_turn() {
    let quota = failure(&json!({"message":"usage limit reached"}));
    for (error, expected) in [
        (json!({"type":"x","message":"Model request failed","attribution":{"source":"provider","statusCode":401}}), AUTH),
        (json!({"type":"x","message":"Model request failed","attribution":{"source":"tool","statusCode":401}}), REJECTED),
        (json!({"type":"x","message":"Model request failed","underlyingErrorMessage":"usage limit reached"}), quota),
    ] {
        assert_eq!(failure(&error), expected, "{error}");
    }
    assert_ne!(failure(&json!({"message":"Model request failed","attribution":{"source":"provider","statusCode":503}})), REJECTED);
}

#[test]
fn a_security_check_and_a_lost_sign_in_have_their_own_explanations() {
    for (text, expected) in [("ZCode security verification is required.", VERIFICATION), ("ZCode account unavailable. Please sign in to ZCode again.", AUTH)] {
        let mut a = active();
        event(&mut a, 3, "turn.failed", json!({"error":{"code":"unknown","message":text}}));
        let out = state(&mut a, "prompt_failed");
        assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. }] if message == expected), "{out:?}");
    }
}

#[test]
fn a_missing_or_malformed_key_asks_to_check_the_key() {
    for error in [json!({"code":"provider_not_configured","message":"x"}), json!({"code":"unknown","message":"Model provider is missing an API key, or the API key format is invalid."})] {
        let mut a = active();
        event(&mut a, 3, "turn.failed", json!({"error":error}));
        let out = state(&mut a, "prompt_failed");
        assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. }] if message == AUTH), "{out:?}");
    }
}

#[test]
fn an_account_without_a_plan_is_reported_as_a_billing_problem() {
    let mut a = active();
    event(&mut a, 3, "turn.failed", json!({"error":{"code":"PROVIDER_BUSINESS_ERROR","message":"[1113][Insufficient balance or no resource package. Please recharge.][request]"}}));
    let out = state(&mut a, "prompt_failed");
    assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. }] if message.contains("Check billing")), "{out:?}");
}

#[test]
fn compaction_reports_success_and_its_own_failure() {
    let (mut a, key) = compacting();
    let out = event(&mut a, 2, "turn.completed", json!({"resultType":"success","response":"Compacted","inputId":key}));
    assert!(out.events.is_empty());
    let out = state(&mut a, "session_compacted");
    assert!(matches!(kinds(&out)[..], [AgentEvent::HistoryBoundary { compacted: true, automatic: false }, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }, AgentEvent::Compacting(false)]));
    let (mut a, key) = compacting();
    event(&mut a, 2, "turn.failed", json!({"inputId":key,"error":{"code":"invalid_model_request","message":"Provider rejected the model request."}}));
    let out = state(&mut a, "session_compact_failed");
    assert!(matches!(kinds(&out)[..], [AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. }, AgentEvent::Compacting(false)] if message == COMPACT));
    let mut a = ready();
    command(&mut a, AgentCommand::Compact);
    let out = state(&mut a, "session_compact_failed");
    assert!(matches!(kinds(&out)[..], [AgentEvent::Compacting(false), AgentEvent::CommandRejected { detail: Some(detail), .. }] if detail == COMPACT));
}

#[test]
fn outgoing_frames_are_ascii_with_exact_text() {
    let mut a = ready();
    let original = "Привет 🙂 \u{2028} \"quoted\" \\ é\n";
    let mut input = send(settings());
    if let AgentCommand::Send { text, .. } = &mut input {
        *text = original.into();
    }
    let out = command(&mut a, input);
    assert!(out.lines[0].bytes.is_ascii());
    assert_eq!(frame(&out)["params"]["payload"]["text"], original);
    assert!(String::from_utf8_lossy(&out.lines[0].bytes).contains("\\ud83d\\ude42"));
}

#[test]
fn text_deltas_read_directly_match_the_general_parser() {
    for (turn, seq, delta) in [("turn", 3, "plain"), ("turn", 3, "line\n\"🙂\" \u{1e}"), ("other", 3, "x"), ("turn", 2, "x"), ("turn", 3, "")] {
        let line = encode(json!({"method":"session/event","params":{"sessionId":"session","turnId":turn,"seq":seq,"type":"model.streaming","payload":{"kind":"text_delta","delta":delta}}}));
        let text = |out: &Outbox| out.events.iter().map(|r| if let AgentEvent::TextDelta { text, .. } = &r.event { text.to_string() } else { panic!("{out:?}") }).collect::<Vec<_>>();
        let (mut fast, mut general) = (active(), active());
        let (mut a, mut b) = (Outbox::default(), Outbox::default());
        assert!(fast.text_frame(&line, &mut a));
        general.receive(serde_json::from_slice(&line).unwrap(), &mut b);
        assert_eq!(text(&a), text(&b));
        assert_eq!(fast.last_seq, general.last_seq);
    }
    let mut a = active();
    for line in [
        json!({"id":1,"method":"session/event","params":{"sessionId":"session","turnId":"turn","seq":3,"type":"model.streaming","payload":{"kind":"text_delta","delta":"x"}}}),
        json!({"method":"session/event","params":{"sessionId":"foreign","turnId":"turn","seq":3,"type":"model.streaming","payload":{"kind":"text_delta","delta":"x"}}}),
    ] {
        assert!(!a.text_frame(&encode(line), &mut Outbox::default()));
    }
}

fn refusal(out: &Outbox) -> &str {
    let notices: Vec<_> = out.events.iter().filter_map(|r| if let AgentEvent::Notice { severity: Severity::Warning, text, .. } = &r.event { Some(text.as_str()) } else { None }).collect();
    assert_eq!(notices.len(), 1, "{out:?}");
    notices[0]
}

fn write_request(content: &str) -> Value {
    let mut v = permission(json!("server-8"));
    v["params"]["input"]["content"] = json!(content);
    v
}

#[test]
fn permission_for_ordinary_auth_code_reaches_the_user() {
    for content in ["const greeting = 1;", "const password = readPassword();", "headers: { Authorization: header }", "res.cookie = session", "api_key = os.environ['KEY']", "password: ''"] {
        let mut a = active();
        let out = receive(&mut a, write_request(content));
        assert!(out.lines.is_empty(), "{content}");
        let request = approval(&out);
        assert!(matches!(&request.subject, ApprovalSubject::Edit { changes } if changes[0].path == "proof.txt" && changes[0].diff.is_some()), "{content}");
        assert_eq!(frame(&command(&mut a, resolve(request.id, "allow_once")))["result"]["decision"], "allow");
    }
}

#[test]
fn approval_hides_secret_values_and_marks_them() {
    let content = "port = 80\npassword = \"hunter2-value\"\napi_key: abc123secret\n-----BEGIN PRIVATE KEY-----\nMIIBody\n-----END PRIVATE KEY-----\nthe password is swordfish\ndone";
    let mut a = active();
    let out = receive(&mut a, write_request(content));
    let request = approval(&out);
    let shown = format!("{request:?}");
    for secret in ["hunter2-value", "abc123secret", "MIIBody", "swordfish"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    let ApprovalSubject::Edit { changes } = &request.subject else { panic!("edit expected") };
    let diff = changes[0].diff.as_deref().unwrap();
    assert!(diff.contains("+port = 80\n") && diff.contains("+done\n") && diff.contains("•••"));
    assert_eq!(changes[0].added, 8);
    assert!(request.reason.as_deref().unwrap().contains("credentials are hidden"));
}

#[test]
fn oversized_approval_is_shown_in_part() {
    let mut a = active();
    let out = receive(&mut a, write_request(&"line of text\n".repeat(20_000)));
    let request = approval(&out);
    let ApprovalSubject::Edit { changes } = &request.subject else { panic!("edit expected") };
    assert_eq!(changes[0].added, 20_000);
    assert!((1..=256 << 10).contains(&changes[0].diff.as_ref().unwrap().len()));
    assert!(request.reason.as_deref().unwrap().contains("only in part"));
}

#[test]
fn hidden_characters_and_unknown_forms_are_refused_with_a_reason() {
    let mut malformed = permission(json!(1));
    malformed["params"]["options"] = json!([]);
    let mut key = permission(json!(1));
    key["params"]["toolName"] = json!("Bash");
    key["params"]["input"] = json!({"command":"echo '-----BEGIN PRIVATE KEY-----\nMIIBody' > key.pem"});
    let mut texts = HashSet::new();
    for request in [write_request("visible\u{1e}first\u{1f}second\u{1e}"), malformed, key] {
        let mut a = active();
        let out = receive(&mut a, request);
        assert_eq!(frame(&out)["result"]["decision"], "deny");
        assert!(!format!("{:?}", out.events).contains("MIIBody"));
        assert!(texts.insert(refusal(&out).to_owned()));
    }
}

#[test]
fn write_edit_and_plan_approvals_are_readable() {
    let mut a = active();
    let out = receive(&mut a, write_request("one\ntwo"));
    assert!(matches!(&approval(&out).subject, ApprovalSubject::Edit { changes } if changes[0].kind == ChangeKind::Add && changes[0].diff.as_deref().unwrap().ends_with("+one\n+two\n")));

    let mut a = active();
    let mut edit = permission(json!(1));
    edit["params"]["toolName"] = json!("Edit");
    edit["params"]["input"] = json!({"file_path":"proof.txt","old_string":"old","new_string":"new","replace_all":true});
    let out = receive(&mut a, edit.clone());
    let request = approval(&out);
    assert!(matches!(&request.subject, ApprovalSubject::Edit { changes } if (changes[0].added, changes[0].removed) == (1, 1) && changes[0].diff.as_deref().unwrap().ends_with("-old\n+new\n")));
    assert!(request.reason.as_deref().unwrap().contains("Replace all occurrences"));

    let mut a = active();
    edit["params"]["input"]["mystery"] = json!("value");
    assert!(matches!(&approval(&receive(&mut a, edit)).subject, ApprovalSubject::Tool { name, input } if name == "Edit" && input.contains("mystery")));

    let mut a = active();
    let plan = "# Plan\n\n1. Store the password: field\n2. Test";
    let out = receive(
        &mut a,
        json!({"method":"interaction/requestUserInput","id":"plan","params":{
            "sessionId":"session","turnId":"turn","toolCallId":"call3","toolName":"ExitPlanMode","requestId":"approval","schema":{"interaction":"plan_approval","toolName":"ExitPlanMode"},
            "questions":[{"header":"Plan","question":"Review this implementation plan.","options":[{"label":"Approve","value":"approve"}]}],"input":{"plan":plan}
        }}),
    );
    assert!(matches!(&approval(&out).subject, ApprovalSubject::Tool { input, .. } if input.starts_with("# Plan\n\n1. Store") && input.ends_with("\n2. Test")));
}

#[test]
fn masked_commands_never_hide_what_else_they_run() {
    for (tool, text, shown) in [
        ("Bash", r#"curl -H "Authorization: Bearer abc123" https://example.com && rm -rf build"#, r#"curl -H "Authorization: •••" https://example.com && rm -rf build"#),
        ("Bash", r#"echo "password: "; rm -rf build; echo "x""#, r#"echo "password: "; rm -rf build; echo "x""#),
        ("Bash", "password=hunter2; rm -rf build", "password=•••; rm -rf build"),
        ("Bash", r#"bash -c "curl -H Authorization:abc -o out; rm -rf build""#, r#"bash -c "curl -H Authorization:••• -o out; rm -rf build""#),
        ("Bash", r#"curl -b x -H 'Cookie: a=1; b=2' host"#, r#"curl -b x -H 'Cookie: •••' host"#),
        ("Bash", r#"curl -d '{"password":"hunter2"}' host"#, r#"curl -d '{"password":"•••"}' host"#),
        ("Bash", r#"password="$(rm -rf build)" run"#, r#"password="$(rm -rf build)" run"#),
        ("Bash", "password='a; b' run", "password='•••' run"),
        ("Bash", "echo the password is hunter2 | tee log", "echo the password is ••• | tee log"),
        ("PowerShell", r#"cd "C:\dir\"; $password = "hunter2"; del build"#, r#"cd "C:\dir\"; $password = "•••"; del build"#),
    ] {
        let mut a = active();
        let mut v = permission(json!(1));
        v["params"]["toolName"] = json!(tool);
        v["params"]["input"] = json!({"command":text,"description":"run"});
        let out = receive(&mut a, v);
        let request = approval(&out);
        let ApprovalSubject::Command { command, extra, .. } = &request.subject else { panic!("command expected") };
        assert_eq!(command, shown);
        assert_eq!(extra, &["description = \"run\""]);
        assert_eq!(request.reason.as_deref().unwrap().contains("credentials are hidden"), text != shown);
    }
}

#[test]
fn unknown_tool_input_keeps_its_shape_without_secret_values() {
    let mut a = active();
    let mut v = permission(json!(1));
    v["params"]["toolName"] = json!("mcp__server__login");
    v["params"]["input"] = json!({"user":"dev","password":"hunter2","note":"the password is hunter2"});
    let out = receive(&mut a, v);
    let ApprovalSubject::Tool { input, .. } = &approval(&out).subject else { panic!("tool expected") };
    assert!(input.contains(r#""user":"dev""#) && input.contains(r#""password":"•••""#) && !input.contains("hunter2"), "{input}");
}

fn ask(questions: Value) -> Value {
    json!({"method":"interaction/requestUserInput","id":"server-9","params":{"sessionId":"session","turnId":"turn","toolCallId":"call2","toolName":"AskUserQuestion","requestId":"ask","questions":questions}})
}

#[test]
fn ordinary_questions_reach_the_user_and_are_answered_exactly() {
    for text in ["Proceed?".to_owned(), "Two options:\nproceed now?".to_owned(), "Вопрос ".repeat(300), "Keep the label \"password:\" here?".to_owned()] {
        let mut a = active();
        let out = receive(&mut a, ask(json!([{"header":"Pick","question":text,"options":[{"label":"Use password: field","value":"first"}]}])));
        let request = approval(&out);
        assert!(request.pinned_question());
        assert!(matches!(&request.subject, ApprovalSubject::Questions(items) if items[0].text == text));
        let answers = Answers(BTreeMap::from([("0".into(), vec!["Use password: field".into()])]));
        let out = command(&mut a, AgentCommand::ResolveApproval { id: request.id, option: "zcode-input".into(), answers, note: None });
        assert_eq!(frame(&out)["result"]["content"]["answers"][&text], "first");
    }
}

#[test]
fn recognizable_keys_in_questions_are_masked_but_answered_with_the_original() {
    let key = "sk-abcdefghijklmnopqrstuvwx";
    let mut a = active();
    let out = receive(&mut a, ask(json!([{"header":"Key","question":format!("Use {key}, or another?"),"options":[{"label":key,"value":key}]}])));
    let request = approval(&out);
    assert!(!format!("{request:?}").contains(key));
    let answers = Answers(BTreeMap::from([("0".into(), vec!["•••".into()])]));
    let out = command(&mut a, AgentCommand::ResolveApproval { id: request.id, option: "zcode-input".into(), answers, note: None });
    assert_eq!(frame(&out)["result"]["content"]["answer"], key);
}

#[test]
fn unsupported_questions_are_cancelled_with_a_reason() {
    let question = json!({"header":"Pick","question":"Same?","options":[{"label":"Yes","value":"Yes"}]});
    let mut a = active();
    let out = receive(&mut a, ask(json!([question, question])));
    assert_eq!(frame(&out)["result"]["action"], "cancel");
    assert!(refusal(&out).contains("question"));
}

#[test]
fn mcp_elicitation_is_shown_as_a_question() {
    let mut a = active();
    let mut v = ask(json!([{"header":"Region","question":"Which region?","options":[{"label":"Type your answer","value":"__zcode_free_text__"}]}]));
    v["params"]["toolName"] = json!("McpElicitation");
    v["params"]["schema"] = json!({"interaction":"mcp_elicitation","serverName":"deploy"});
    let out = receive(&mut a, v);
    let request = approval(&out);
    assert!(matches!(&request.subject, ApprovalSubject::Questions(items) if items[0].header == "deploy · Region" && items[0].choices.is_empty() && items[0].free_text));
    let answers = Answers(BTreeMap::from([("0".into(), vec!["eu".into()])]));
    let out = command(&mut a, AgentCommand::ResolveApproval { id: request.id, option: "zcode-input".into(), answers, note: None });
    assert_eq!(frame(&out)["result"]["content"]["answer_0"], "eu");
}

#[test]
fn failed_commands_report_their_exit_code() {
    for (report, status, code) in [
        (json!({"exitCode":7,"status":"failed"}), OperationStatus::Failed, Some(7)),
        (json!({"status":"timed_out","timedOut":true}), OperationStatus::Failed, None),
        (json!({"exitCode":137,"status":"cancelled"}), OperationStatus::Cancelled, Some(137)),
        (json!({"exitCode":0,"status":"completed"}), OperationStatus::Succeeded, Some(0)),
        (json!({"status":"backgrounded"}), OperationStatus::Succeeded, None),
    ] {
        let mut a = active();
        event(&mut a, 3, "tool.updated", json!({"kind":"started","toolCallId":"c","toolName":"Bash","input":{"command":"exit 7"}}));
        let out = event(&mut a, 4, "tool.updated", json!({"kind":"result","toolCallId":"c","duration":94,"result":{"success":true,"content":"Exit code 7\nout\nerr","perf":{"totalMs":94,"detail":{"kind":"command","command":report}}}}));
        let AgentEvent::OperationFinished { result, .. } = &out.events[0].event else { panic!("missing result") };
        assert_eq!((result.status, result.exit_code), (status, code));
        assert_eq!(result.error.is_some(), status == OperationStatus::Failed && code.is_none());
    }
}

#[test]
fn finished_edit_closes_its_card_before_the_turn_ends() {
    let mut a = active();
    event(&mut a, 3, "tool.updated", json!({"kind":"started","toolCallId":"call1","toolName":"Write","input":{"file_path":"proof.txt","content":"x"}}));
    let out = event(&mut a, 4, "tool.updated", json!({"kind":"result","toolCallId":"call1","toolName":"Write","duration":4,"result":{"success":true,"content":"File written"}}));
    assert!(matches!(&out.events[0].event, AgentEvent::EditFinished { result, .. } if result.status == OperationStatus::Succeeded && result.duration_ms == Some(4)));
    let display = json!({"kind":"file_diff","filePath":"proof.txt","additions":1,"deletions":0,"structuredPatch":[{"oldStart":0,"oldLines":0,"newStart":1,"newLines":1,"lines":["+x"]}]});
    let part = json!({"part":{"type":"tool","callId":"call1","state":{"status":"completed","output":"ok"},"metadata":{"display":display}}});
    let out = event(&mut a, 5, "part.upserted", part.clone());
    assert!(matches!(&out.events[0].event, AgentEvent::EditChanges { changes, .. } if changes[0].diff.as_deref() == Some("@@ -0,0 +1,1 @@\n+x\n")));
    assert!(event(&mut a, 6, "part.upserted", part).events.is_empty());
}

fn elicitation() -> Value {
    json!({"method":"interaction/requestUserInput","id":"server-7","params":{
        "sessionId":"session","toolCallId":"mcp-elicit-1","toolName":"McpElicitation","requestId":"mcp-elicit-1",
        "schema":{"interaction":"mcp_elicitation","serverName":"tracker"},
        "questions":[{"header":"Issue","question":"Which project?","options":[{"label":"A","value":"a"}]}]
    }})
}

#[test]
fn mcp_question_without_a_turn_belongs_to_the_running_turn_of_this_session() {
    let mut a = active();
    let asked = receive(&mut a, elicitation());
    let id = approval(&asked).id;
    let answers = Answers(BTreeMap::from([("0".into(), vec!["A".into()])]));
    let answer = command(&mut a, AgentCommand::ResolveApproval { id, option: "zcode-input".into(), answers, note: None });
    assert_eq!(answer.lines[0].only_during, Some("turn".into()));
    assert_eq!(frame(&answer)["result"]["content"]["answers"]["Which project?"], "a");

    let mut idle = ready();
    let out = receive(&mut idle, elicitation());
    assert_eq!(frame(&out)["result"]["action"], "cancel");
    assert!(refusal(&out).contains("outside the current turn"));

    let mut foreign = elicitation();
    foreign["params"]["sessionId"] = json!("foreign");
    let out = receive(&mut active(), foreign);
    assert_eq!(frame(&out)["result"]["action"], "cancel");
    assert!(out.events.is_empty());

    let mut ordinary = elicitation();
    ordinary["params"]["toolName"] = json!("AskUserQuestion");
    assert!(refusal(&receive(&mut active(), ordinary)).contains("outside the current turn"));
}

#[test]
fn stale_request_is_declined_with_one_visible_reason() {
    let mut a = active();
    let mut stale = permission(json!("server-8"));
    stale["params"]["turnId"] = json!("old");
    let out = receive(&mut a, stale.clone());
    assert_eq!(frame(&out)["result"]["decision"], "deny");
    assert!(refusal(&out).contains("outside the current turn"));
    stale["id"] = json!("server-9");
    let again = receive(&mut a, stale);
    assert_eq!(frame(&again)["id"], "server-9");
    assert!(again.events.is_empty());
}

#[test]
fn requests_from_a_turn_the_user_stopped_are_declined_quietly() {
    for child in [false, true] {
        let mut a = active();
        command(&mut a, AgentCommand::Interrupt { turn: "turn".into() });
        event(&mut a, 3, "turn.completed", json!({"resultType":"cancelled"}));
        let request = if child { child_permission() } else { permission(json!("server-8")) };
        let early = receive(&mut a, request.clone());
        state(&mut a, "prompt_completed");
        for out in [early, receive(&mut a, request)] {
            assert_eq!(frame(&out)["result"]["decision"], "deny");
            assert!(out.events.is_empty());
        }
    }
}

fn texts(out: &Outbox) -> Vec<(&str, &str)> {
    out.events.iter().filter_map(|r| if let AgentEvent::TextDelta { key, text } = &r.event { Some((key.as_str(), &**text)) } else { None }).collect()
}

#[test]
fn text_discarded_by_a_stream_recovery_is_superseded() {
    let mut a = active();
    let first = event(&mut a, 3, "model.streaming", json!({"kind":"text_delta","delta":"Partial"}));
    let old = texts(&first)[0].0.to_owned();
    assert!(event(&mut a, 4, "streamRecovery.updated", json!({"attemptId":"a","discardedTextBytes":0,"discardedReasoningBytes":9})).events.is_empty());
    let out = event(&mut a, 5, "streamRecovery.updated", json!({"attemptId":"a","discardedTextBytes":7}));
    assert!(matches!(kinds(&out)[..], [AgentEvent::TextClosed { .. }, AgentEvent::AssistantSuperseded { turn, key }] if turn.as_str() == "turn" && key.as_str() == old));
    let second = event(&mut a, 6, "model.streaming", json!({"kind":"text_delta","delta":"Whole"}));
    assert_ne!(texts(&second)[0].0, old);
    assert!(event(&mut a, 7, "tool.updated", json!({"kind":"started","toolCallId":"c","toolName":"Read","input":{}})).events.len() == 2);
    assert!(event(&mut a, 8, "streamRecovery.updated", json!({"attemptId":"b","discardedTextBytes":5})).events.is_empty());
    assert_eq!(a.unread.unknown, 0);
}

#[test]
fn tool_errors_keep_their_reason_unless_it_may_hold_a_secret() {
    for (message, expected) in [("File does not exist: missing.txt", "File does not exist: missing.txt"), ("Rejected Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz", "ZCode tool failed."), ("  ", "ZCode tool failed.")] {
        let mut a = active();
        event(&mut a, 3, "tool.updated", json!({"kind":"started","toolCallId":"c","toolName":"Read","input":{"file_path":"missing.txt"}}));
        let out = event(&mut a, 4, "tool.updated", json!({"kind":"error","toolCallId":"c","error":{"type":"ToolError","message":message}}));
        let AgentEvent::OperationFinished { result, .. } = &out.events[0].event else { panic!("missing result") };
        assert_eq!(result.status, OperationStatus::Failed);
        assert!(result.error.as_deref().unwrap().contains(expected), "{message}");
    }
}

#[test]
fn automatic_compaction_is_visible_and_never_outlives_its_turn() {
    let compact = |trigger: &str, status: &str| json!({"operationId":"cmp_1","trigger":trigger,"phase":"mid_turn","status":status});
    for (status, boundary) in [("completed", true), ("failed", false), ("skipped", false), ("interrupted", false)] {
        let mut a = active();
        assert!(event(&mut a, 3, "session.updated", compact("manual", "started")).events.is_empty());
        assert!(matches!(kinds(&event(&mut a, 4, "session.updated", compact("auto", "started")))[..], [AgentEvent::Compacting(true)]));
        assert!(event(&mut a, 5, "session.updated", compact("auto", "retrying")).events.is_empty());
        let out = event(&mut a, 6, "session.updated", compact("auto", status));
        assert!(matches!(kinds(&out).last(), Some(AgentEvent::Compacting(false))), "{status}");
        assert_eq!(out.events.iter().any(|r| matches!(r.event, AgentEvent::HistoryBoundary { compacted: true, automatic: true })), boundary);
    }
    let mut a = active();
    event(&mut a, 3, "session.updated", compact("reactive", "started"));
    event(&mut a, 4, "turn.completed", json!({"inputId":"message","resultType":"cancelled"}));
    let out = state(&mut a, "prompt_completed");
    assert!(matches!(kinds(&out)[..2], [AgentEvent::TurnEnded { .. }, AgentEvent::Compacting(false)]), "{out:?}");
}

#[test]
fn a_new_background_command_is_listed_without_waiting_for_the_turn() {
    let mut a = active();
    let started = |seq, a: &mut ZCode| event(a, seq, "session.updated", json!({"taskId":"job","taskKind":"bash","status":"running"}));
    assert!(started(3, &mut a).events.is_empty());
    let mut out = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(1), &mut out);
    let asked = frame(&out);
    assert_eq!(asked["method"], "session/read");
    started(4, &mut a);
    let mut s = snapshot();
    s["projection"]["backgroundJobs"] = json!([]);
    reply(&mut a, asked["id"].as_u64().unwrap(), s);
    let mut again = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(1), &mut again);
    assert_eq!(frame(&again)["method"], "session/read");
}

fn stop_worker(kind: WorkerKind, run: u32) -> AgentCommand {
    AgentCommand::StopWorkers { kind, confirmed: vec![WorkerRun { id: "job".into(), run }] }
}

fn working() -> ZCode {
    let mut a = ready();
    let mut out = Outbox::default();
    a.jobs(&json!([{"taskId":"job","taskKind":"bash","status":"running","cancellable":true},{"taskId":"fixed","taskKind":"bash","status":"running","cancellable":false}]), &mut out);
    let stoppable: Vec<_> = out.events.iter().filter_map(|r| if let AgentEvent::WorkerUpserted(w) = &r.event { Some((w.id.as_str(), w.can_stop)) } else { None }).collect();
    assert_eq!(stoppable, [("job", true), ("fixed", false)]);
    a
}

#[test]
fn background_work_is_stopped_once_and_only_when_it_is_the_listed_run() {
    let mut a = working();
    for command_ in [stop_worker(WorkerKind::Agent, 1), stop_worker(WorkerKind::Task, 7), AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "fixed".into(), run: 2 }] }] {
        let out = command(&mut a, command_);
        assert!(out.lines.is_empty());
        assert!(matches!(&out.events[0].event, AgentEvent::CommandRejected { reason: RejectReason::StaleWorker, .. }));
    }
    let out = command(&mut a, stop_worker(WorkerKind::Task, 1));
    let sent = frame(&out);
    assert_eq!((&sent["method"], &sent["params"]), (&json!("session/cancelBackgroundTask"), &json!({"sessionId":"session","taskId":"job"})));
    assert!(out.lines[0].urgent && out.lines[0].stop == Some(WorkerRun { id: "job".into(), run: 1 }));
    assert!(command(&mut a, stop_worker(WorkerKind::Task, 1)).lines.is_empty());
    let done = reply(&mut a, sent["id"].as_u64().unwrap(), json!({"cancelled":true,"status":"cancelled","taskId":"job"}));
    assert!(done.events.is_empty());
    let mut refresh = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(1), &mut refresh);
    assert_eq!(frame(&refresh)["method"], "session/read");
}

#[test]
fn a_background_stop_that_fails_is_reported_and_keeps_the_session() {
    for case in ["running", "error", "silent", "discarded"] {
        let mut a = working();
        let asked = command(&mut a, stop_worker(WorkerKind::Task, 1));
        let id = frame(&asked)["id"].as_u64().unwrap();
        let mut out = Outbox::default();
        match case {
            "running" => out = reply(&mut a, id, json!({"cancelled":false,"status":"running","taskId":"job"})),
            "error" => out = receive(&mut a, json!({"id":id,"error":{"code":-32031,"message":"unsupported"}})),
            "silent" => {
                a.workers.refresh = None;
                a.expire_response(Instant::now() + Duration::from_secs(31), &mut out);
            }
            _ => a.discard(&asked.lines[0]),
        }
        assert!(!a.closed, "{case}");
        let refused = out.events.iter().any(|r| matches!(&r.event, AgentEvent::CommandRejected { reason: RejectReason::Refused, detail: Some(detail), .. } if detail == WORKER));
        assert_eq!(refused, case != "discarded", "{case}");
        assert_eq!(command(&mut a, stop_worker(WorkerKind::Task, 1)).lines.len(), 1, "{case}");
    }
}

#[test]
fn the_main_agent_task_list_is_shown_as_a_plan() {
    let todos = json!({"todos":[{"content":"Read","status":"completed","priority":"high"},{"content":"Fix","status":"in_progress","priority":"high"},{"content":"Test","status":"pending","priority":"low"}]});
    let mut a = active();
    event(&mut a, 3, "tool.updated", json!({"kind":"tool_call","toolCallId":"t","toolName":"TodoWrite","input":todos}));
    let out = event(&mut a, 4, "tool.updated", json!({"kind":"started","toolCallId":"t"}));
    let [AgentEvent::Plan { steps, .. }] = kinds(&out)[..] else { panic!("{out:?}") };
    assert_eq!(steps.iter().map(|s| (s.text.as_str(), s.status)).collect::<Vec<_>>(), [("Read", PlanStatus::Done), ("Fix", PlanStatus::Active), ("Test", PlanStatus::Pending)]);
    for (seq, kind) in [(5, "scheduled"), (6, "result")] {
        assert!(event(&mut a, seq, "tool.updated", json!({"kind":kind,"toolCallId":"t","toolName":"TodoWrite","result":{"success":true}})).events.is_empty());
    }
    let out = event(&mut a, 7, "tool.updated", json!({"kind":"scheduled","toolCallId":"s","toolName":"TodoWrite","source":"subagent","input":todos}));
    assert!(matches!(kinds(&out)[..], [AgentEvent::OperationStarted { .. }]));
    let secret = json!({"todos":[{"content":"Use Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz","status":"pending","priority":"low"}]});
    let out = event(&mut a, 8, "tool.updated", json!({"kind":"scheduled","toolCallId":"x","toolName":"TodoWrite","input":secret}));
    assert!(matches!(kinds(&out)[..], [AgentEvent::OperationStarted { operation, .. }] if operation.input.is_none()));
}

#[test]
fn running_commands_show_each_finished_line_once() {
    let mut a = active();
    let progress = |a: &mut ZCode, seq: u64, call: &str, bytes: usize, tail: &str| {
        let out = event(a, seq, "tool.updated", json!({"kind":"progress","toolCallId":call,"stdoutBytes":bytes,"stdoutTail":tail}));
        out.events.iter().map(|r| if let AgentEvent::OperationOutput { chunk, .. } = &r.event { chunk.to_string() } else { panic!("{r:?}") }).collect::<String>()
    };
    assert_eq!(progress(&mut a, 3, "c", 4, "one\n"), "");
    for (seq, call) in [(4, "c"), (5, "s"), (6, "l")] {
        event(&mut a, seq, "tool.updated", json!({"kind":"started","toolCallId":call,"toolName":"Bash","input":{"command":"build"}}));
    }
    assert_eq!(progress(&mut a, 7, "c", 7, "one\ntwo"), "one\n");
    assert_eq!(progress(&mut a, 8, "c", 7, "one\ntwo"), "");
    assert_eq!(progress(&mut a, 9, "c", 15, "one\ntwo\nтри\n"), "two\nтри\n");
    assert_eq!(progress(&mut a, 10, "c", 20, "o\nтри\nfour\n"), "four\n");
    assert_eq!(progress(&mut a, 11, "l", 6, "a\nb\nc\n"), "a\nb\nc\n");
    assert_eq!(progress(&mut a, 12, "l", 10, "c\nd\ne\n"), "d\ne\n");
    assert_eq!(progress(&mut a, 13, "l", 1000, "cut\nlast\n"), "…\nlast\n");
    assert_eq!(progress(&mut a, 14, "s", 60, "ok\nAuthorization: Bearer sk-abcdefghijklmnopqrstuvwxyz\nmore\n"), "");
    assert_eq!(progress(&mut a, 15, "s", 65, "more\nsafe\n"), "");
}
