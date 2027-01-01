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
    receive(a, json!({"method":"session/event","params":{"sessionId":"session","turnId":"turn","seq":seq,"eventId":format!("event-{seq}"),"type":kind,"payload":payload}}))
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
    assert!(matches!(&out.events[0].event,AgentEvent::Ready(r) if r.capabilities.images && !r.capabilities.steer));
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
    assert!(event(&mut a, 1, "turn.started", json!({"inputId":"wrong"})).events.is_empty());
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
    assert!(matches!(response.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }));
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
