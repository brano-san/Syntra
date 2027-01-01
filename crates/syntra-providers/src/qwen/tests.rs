#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::target::Target;
mod async_tasks;
mod attachments;
mod continuity;

const S: SessionId = SessionId(3);
const C: ConnectionId = ConnectionId(4);
const ID: &str = "12345678-1000-4000-8000-000000000001";
const PROMPT: &str = "12345678-1000-4000-8000-000000000002";

fn spec() -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: Target::Local, path: "/work".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: "local".into() } }
}
fn line(a: &mut QwenAdapter, v: Value) -> Outbox {
    let mut out = Outbox::default();
    a.line(500, &encode(v), &mut out);
    out
}
fn wire(out: &Outbox) -> Value {
    assert_eq!(out.lines.len(), 1);
    serde_json::from_slice(&out.lines[0].bytes).unwrap()
}
fn cmd(a: &mut QwenAdapter, c: AgentCommand) -> Outbox {
    let mut out = Outbox::default();
    a.command(1, S, c, &mut out);
    out
}
fn response(a: &mut QwenAdapter, request: &Value, status: u16, body: Value) -> Outbox {
    line(a, json!({"type":"response","id":request["id"],"status":status,"body":body}))
}
fn event(id: &str, name: &str, data: Value) -> Value {
    json!({"type":"event","generation":"one","workspace":"work","epoch":"epoch","id":id,"event":name,"data":{"type":name,"v":1,"promptId":PROMPT,"data":data}})
}
fn update(id: &str, v: Value) -> Value {
    event(id, "session_update", json!({"sessionId":ID,"update":v}))
}
fn delta(id: &str, text: &str) -> Value {
    update(id, json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}))
}
fn done() -> Value {
    event("end", "turn_complete", json!({"promptId":PROMPT,"sessionId":ID,"stopReason":"end_turn"}))
}
fn hello() -> Value {
    json!({"type":"ready","version":"0.36.0","capabilities":{"features":["non_blocking_prompt","session_events","session_prompt","session_context","caller_prompt_id","session_permission_vote","session_approval_mode_control","session_cancel","session_turn_status","workspace_persisted_transcript","session_transcript_pagination","session_load","session_resume","session_set_model","session_mid_turn_send_now","session_status"]},"session":{
        "sessionId":ID,"workspaceCwd":"/work","attached":false,"clientId":"local",
        "models":{"currentModelId":"test","availableModels":[{"modelId":"test","name":"Example","_meta":{"authType":"openai","modalities":{"image":true}}},{"modelId":"other","name":"Second"}]},
        "modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]},
        "configOptions":[{"type":"select","id":"reasoning_effort","currentValue":"default","options":[{"value":"default"},{"value":"low"}]}],
        "modelSwitchGuard":{"workspaceCwd":"/work","token":"a".repeat(64)}
    }})
}
fn opening(spec: SessionSpec) -> QwenAdapter {
    let mut a = QwenAdapter::new(C, S, spec);
    assert_eq!(a.launch().args, ["--syntra-qwen-http"]);
    let mut out = Outbox::default();
    a.started(0, &mut out);
    assert_eq!(wire(&out)["op"], "open");
    a
}
#[test]
fn resume_requires_scoped_transcript_pagination() {
    let mut adapter = opening(spec());
    let mut greeting = hello();
    greeting["capabilities"]["features"].as_array_mut().unwrap().retain(|v| v != "session_transcript_pagination");
    let out = line(&mut adapter, greeting);
    assert!(matches!(&out.events[0].event, AgentEvent::Ready(r) if !r.capabilities.resume && !r.capabilities.fork_at_turn));
}
fn ready() -> QwenAdapter {
    let mut a = opening(spec());
    let out = line(&mut a, hello());
    assert!(matches!(&out.events[0].event,AgentEvent::Ready(r) if r.external_id.as_str()==ID&&r.capabilities.images&&r.capabilities.interrupt&&r.capabilities.resume));
    assert!(matches!(&out.account[0],AgentEvent::ModelsListed{models} if models.len()==2&&models[0].efforts==["default","low"]));
    a
}
fn send(a: &mut QwenAdapter, settings: ProviderSettings) -> Outbox {
    cmd(a, AgentCommand::Send { message: PROMPT.into(), text: "hello\nworld".into(), attachments: vec![], settings })
}
fn running() -> QwenAdapter {
    let mut a = ready();
    let request = wire(&send(&mut a, ProviderSettings::default()));
    assert_eq!(request["body"]["promptId"], PROMPT);
    assert_eq!(request["body"]["blocking"], false);
    assert_eq!(request["body"]["prompt"][0]["text"], "hello\nworld");
    let out = response(&mut a, &request, 202, json!({"promptId":PROMPT}));
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::TurnStarted { .. })));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::TurnEnded { .. })));
    a
}
fn permission(key: &str, tool: Value) -> Value {
    event(&format!("offer-{key}"), "permission_request", json!({"sessionId":ID,"requestId":key,"toolCall":tool,"options":[{"optionId":"proceed_always","kind":"allow_always"},{"optionId":"proceed_once","kind":"allow_once"},{"optionId":"cancel","kind":"reject_once"}]}))
}
fn decision(out: Outbox) -> ApprovalRequest {
    out.events.into_iter().find_map(|r| if let AgentEvent::ApprovalRequested(a) = r.event { Some(a) } else { None }).unwrap()
}
fn vote(id: ApprovalId, option: &str, answers: Answers) -> AgentCommand {
    AgentCommand::ResolveApproval { id, option: option.into(), answers, note: None }
}

#[test]
fn handshake_requires_exact_history_and_runtime_permissions() {
    let mut a = opening(SessionSpec { open: Open::Resume("unrelated".into()), ..spec() });
    assert!(matches!(line(&mut a, hello()).events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::MissingHistory, .. }));
    let mut a = opening(spec());
    let mut unsupported = hello();
    unsupported["capabilities"]["features"] = json!([]);
    assert!(matches!(line(&mut a, unsupported).events[0].event, AgentEvent::Disconnected { .. }));
    let mut a = opening(spec());
    let mut unsafe_mode = hello();
    unsafe_mode["session"]["modes"]["currentModeId"] = json!("yolo");
    let req = wire(&line(&mut a, unsafe_mode));
    assert_eq!(req["body"], json!({"mode":"default","persist":false}));
    assert!(matches!(response(&mut a, &req, 403, json!({})).events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::PermissionDenied, .. }));
}

#[test]
fn admission_and_delivery_match_the_prompt_session_and_generation() {
    let mut a = running();
    let mut wrong = delta("opaque", "other chat");
    wrong["data"]["data"]["sessionId"] = json!("other");
    assert!(line(&mut a, wrong).events.is_empty());
    let mut stale = done();
    stale["data"]["promptId"] = json!("stale");
    assert!(line(&mut a, stale).events.is_empty());
    let out = line(&mut a, delta("opaque", "Привет"));
    assert_eq!(out.qwen_cursor.unwrap().1.id, "opaque");
    assert!(matches!(&out.events[0].event,AgentEvent::TextDelta{text,..} if text.as_ref()=="Привет"));
    assert!(line(&mut a, delta("opaque", "duplicate")).events.is_empty());
    let mut restart = delta("new", "wrong generation");
    restart["generation"] = json!("two");
    let out = line(&mut a, restart);
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Unknown, .. })));
    assert!(out.lines.is_empty());
    assert!(line(&mut a, done()).events.is_empty());
}

#[test]
fn only_round_usage_is_added_and_hidden_thoughts_never_render() {
    let mut a = running();
    assert!(line(&mut a, update("thought", json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hidden"}}))).events.is_empty());
    for id in ["a", "b", "a"] {
        line(&mut a, update(id, json!({"sessionUpdate":"agent_message_chunk","_meta":{"usage":{"inputTokens":12,"outputTokens":3,"cachedReadTokens":2}}})));
    }
    let out = line(&mut a, update("context", json!({"sessionUpdate":"usage_update","used":9,"size":8000})));
    assert!(matches!(out.events[0].event, AgentEvent::Context(ContextUsage { used_tokens: 9, window_tokens: Some(8000) })));
    let out = line(&mut a, done());
    assert!(matches!(out.events[0].event, AgentEvent::TurnUsage { usage: TurnUsage { input: Some(24), output: Some(6), cached_input: Some(4), api_list_usd_micros: None, .. }, .. }));
    assert!(line(&mut a, done()).events.is_empty());
}

#[test]
fn confirmed_questions_have_one_reply_and_decimal_keys() {
    let mut a = running();
    let q = decision(line(&mut a, permission("question", json!({"_meta":{"qwenInteractionKind":"user_question"},"rawInput":{"questions":[{"question":"Why?"},{"question":"Which?","multiSelect":true,"options":[{"label":"A"},{"label":"B"}]}]}}))));
    assert!(q.pinned_question());
    assert!(cmd(&mut a, vote(q.id, "accept", Answers::default())).lines.is_empty());
    let answers = Answers([("0".into(), vec!["Custom".into()]), ("1".into(), vec!["A".into(), "B".into()])].into());
    let out = cmd(&mut a, vote(q.id, "accept", answers));
    let req = wire(&out);
    assert_eq!(out.qwen_vote, Some((S, q.id, ApprovalResolution::Answered)));
    assert_eq!(req["body"], json!({"outcome":{"outcome":"selected","optionId":"proceed_once"},"answers":{"0":"Custom","1":"A, B"}}));
    assert_eq!(req["path"], "/permission/question");
    assert!(cmd(&mut a, vote(q.id, "cancel", Answers::default())).lines.is_empty());
    line(&mut a, event("resolved", "permission_resolved", json!({"requestId":"question","outcome":{"outcome":"selected","optionId":"proceed_once"}})));
    let out = response(&mut a, &req, 200, json!({}));
    assert_eq!(out.confirmed_input, vec![(S, q.id)]);
    assert!(matches!(out.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Answered, .. }));
}

#[test]
fn matching_external_vote_is_not_our_receipt_and_sse_mode_uses_next() {
    let mut a = running();
    let q = decision(line(&mut a, permission("same", json!({"toolCallId":"sh","kind":"execute","title":"Shell","rawInput":{"command":"ls"}}))));
    let req = wire(&cmd(&mut a, vote(q.id, "cancel", Answers::default())));
    let out = line(&mut a, event("remote", "permission_resolved", json!({"requestId":"same","voterClientId":"other","outcome":{"outcome":"selected","optionId":"cancel"}})));
    assert!(matches!(out.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
    assert!(response(&mut a, &req, 404, json!({})).lines.is_empty());
    let out = line(&mut a, event("mode", "approval_mode_changed", json!({"previous":"default","next":"plan","persisted":false})));
    assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::SettingsApplied(s) if s.permissions == PermissionMode::Plan)));
}

#[test]
fn external_vote_retires_a_request_and_late_404_does_not_retry() {
    let mut a = running();
    let tool = json!({"toolCallId":"sh","kind":"execute","title":"Shell","rawInput":{"command":"ls -la","cwd":"src"}});
    let q = decision(line(&mut a, permission("one", tool.clone())));
    assert!(matches!(&q.subject,ApprovalSubject::Command{command,cwd:Some(path),..} if command=="ls -la"&&path=="/work/src"));
    assert_eq!(q.options.len(), 2);
    let out = line(&mut a, event("ext", "permission_resolved", json!({"requestId":"one","outcome":{"outcome":"selected","optionId":"cancel"}})));
    assert!(matches!(out.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
    assert!(cmd(&mut a, vote(q.id, "proceed_once", Answers::default())).lines.is_empty());
    let q = decision(line(&mut a, permission("two", tool)));
    let req = wire(&cmd(&mut a, vote(q.id, "cancel", Answers::default())));
    let out = response(&mut a, &req, 404, json!({}));
    assert_eq!(wire(&out)["path"], "/status");
    assert!(cmd(&mut a, vote(q.id, "cancel", Answers::default())).lines.is_empty());
}

#[test]
fn sensitive_permissions_only_offer_refusal() {
    let mut a = running();
    let request = decision(line(&mut a, permission("unsafe", json!({"kind":"execute","rawInput":{"command":"echo --token mock-sensitive"}}))));
    assert!(!format!("{request:?}").contains("mock-sensitive"));
    assert_eq!(request.options.len(), 1);
    assert_eq!(request.options[0].kind, ApprovalChoice::Deny);
}

#[test]
fn missing_prompt_receipt_recovers_without_resending() {
    let mut a = ready();
    let req = wire(&send(&mut a, ProviderSettings::default()));
    let out = response(&mut a, &req, 0, Value::Null);
    assert_eq!(wire(&out), json!({"op":"sync"}));
    let out = line(&mut a, json!({"type":"resync","status":{"sessionId":ID,"hasActivePrompt":false},"pending":[],"transcript":{"sessionId":ID,"events":[]}}));
    let req = wire(&out);
    assert_eq!(req["path"], format!("/turns/{PROMPT}"));
    let out = response(&mut a, &req, 200, json!({"sessionId":ID,"promptId":PROMPT,"state":"completed","resultText":"hello"}));
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::TextFinished{text,..} if text.as_ref()=="hello")));
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. })));
    assert!(out.lines.is_empty());
    assert!(line(&mut a, done()).events.is_empty());
}

#[test]
fn stop_waits_for_matching_running_prompt_and_preserves_partial_text() {
    let mut a = running();
    assert!(cmd(&mut a, AgentCommand::Interrupt { turn: "other".into() }).lines.is_empty());
    line(&mut a, delta("partial", "partial"));
    let req = wire(&cmd(&mut a, AgentCommand::Interrupt { turn: PROMPT.into() }));
    let out = response(&mut a, &req, 200, json!({"state":"running","sessionId":ID,"promptId":PROMPT}));
    let cancel = wire(&out);
    assert_eq!(cancel["path"], format!("/pending-prompts/{PROMPT}"));
    assert_eq!(cancel["method"], "DELETE");
    assert_eq!(out.lines[0].only_during, Some(PROMPT.into()));
    assert!(response(&mut a, &cancel, 200, json!({"removed":true})).events.is_empty());
    let out = line(&mut a, event("stop", "turn_complete", json!({"sessionId":ID,"promptId":PROMPT,"stopReason":"cancelled"})));
    assert!(matches!(out.events[0].event, AgentEvent::TextClosed { .. }));
    assert!(matches!(out.events[1].event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
}

#[test]
fn failed_model_confirmation_never_repeats_a_mutation_or_delivers_prompt() {
    let mut a = ready();
    let req = wire(&send(&mut a, ProviderSettings { model: Some("other".into()), ..Default::default() }));
    assert_eq!(req["path"], "/model");
    assert_eq!(req["body"]["_meta"]["qwen.session.modelPersistDefault"], false);
    let context = wire(&response(&mut a, &req, 200, json!({})));
    let out = response(&mut a, &context, 200, hello()["session"].clone());
    assert!(out.lines.is_empty());
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::TuningRejected { .. })));
}

#[test]
fn images_are_staged_for_the_right_message_and_target_only() {
    let mut a = ready();
    let file = Attachment { source: TargetPath { target: Target::Local, path: "/work/image.png".into() }, media_type: "image/png".into(), image: true };
    let message = AgentCommand::Send { message: PROMPT.into(), text: "caption".into(), attachments: vec![file.clone()], settings: ProviderSettings::default() };
    a.stage_media("other".into(), vec![(file.source.clone(), vec![1, 2, 3])]);
    assert!(cmd(&mut a, message.clone()).lines.is_empty());
    a.stage_media(PROMPT.into(), vec![(file.source, vec![1, 2, 3])]);
    let req = wire(&cmd(&mut a, message));
    assert_eq!(req["body"]["prompt"][1]["data"], "AQID");
}

#[test]
fn tools_diffs_and_subagent_turns_have_separate_scopes() {
    let mut a = running();
    let out = line(&mut a, update("1", json!({"sessionUpdate":"tool_call","toolCallId":"a","_meta":{"toolName":"agent"},"title":"Read sources","status":"in_progress"})));
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::WorkerUpserted(_))));
    let out = line(&mut a, update("2", json!({"sessionUpdate":"tool_call","toolCallId":"b","kind":"edit","_meta":{"parentToolCallId":"a"},"content":[{"type":"diff","path":"/work/a","oldText":"old","newText":"new"}],"status":"completed"})));
    assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationFinished{result,..} if matches!(r.scope,Scope::Worker(_)) && result.changes.len()==1)));
    let out = line(&mut a, update("3", json!({"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed"})));
    assert!(!out.events.iter().any(|r| r.scope == Scope::Foreground && matches!(r.event, AgentEvent::TurnEnded { .. })));
    assert!(a.turn.is_some());
}

#[test]
fn send_now_is_distinct_from_prompt_and_cancel() {
    let mut a = running();
    let out = cmd(&mut a, AgentCommand::Steer { turn: PROMPT.into(), message: "steer".into(), text: "Please stop editing".into(), attachments: vec![] });
    let req = wire(&out);
    assert_eq!(req["path"], "/mid-turn-message");
    let out = response(&mut a, &req, 200, json!({"accepted":true,"messageId":"steer"}));
    assert_eq!(wire(&out)["path"], "/mid-turn-messages/send-now");
}

#[test]
fn qwen_036_edit_denial_never_publishes_the_proposed_patch() {
    let mut a = running();
    line(&mut a, update("7", json!({"sessionUpdate":"tool_call","kind":"edit","toolCallId":"call_0","_meta":{"toolName":"write_file","phase":"preparing"},"rawInput":{},"status":"pending"})));
    let key = "c63565bc-7408-43da-b969-520c7ff3c0ef";
    let q = decision(line(
        &mut a,
        permission(
            key,
            json!({"_meta":{"toolName":"write_file","titleIsMachine":true},"toolCallId":"call_0","kind":"edit","title":"Writing to denied.txt","status":"pending","locations":[{"path":"/work/denied.txt"}],"rawInput":{"file_path":"/work/denied.txt","content":"new"},"content":[{"type":"diff","path":"/work/denied.txt","oldText":"","newText":"new"}]}),
        ),
    ));
    assert!(matches!(&q.subject,ApprovalSubject::Edit{changes} if changes.len()==1&&changes[0].added==1));
    let req = wire(&cmd(&mut a, vote(q.id, "cancel", Answers::default())));
    response(&mut a, &req, 200, json!({}));
    line(&mut a, event("9", "permission_resolved", json!({"requestId":key,"outcome":{"outcome":"selected","optionId":"cancel"},"voterClientId":"test"})));
    line(&mut a, update("10", json!({"sessionUpdate":"tool_call_update","toolCallId":"call_0","_meta":{"toolLifecycle":{"phase":"ended","outcome":"cancelled","executionStatus":"not_started"}}})));
    let out = line(&mut a, update("11", json!({"sessionUpdate":"tool_call_update","toolCallId":"call_0","status":"failed","content":[{"type":"content","content":{"type":"text","text":"Tool canceled."}}]})));
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationFinished{result,..} if result.status==OperationStatus::Denied&&result.changes.is_empty())));
}

#[test]
fn qwen_036_question_metadata_and_tool_echo_are_one_receipt() {
    let mut a = running();
    line(&mut a, update("7", json!({"sessionUpdate":"tool_call","kind":"think","toolCallId":"call_0","_meta":{"toolName":"ask_user_question"},"status":"pending"})));
    let questions = json!([{"header":"Choice","question":"Select one","multiSelect":false,"options":[{"label":"A","description":"one"},{"label":"B","description":"two"}]}]);
    let key = "e35a8548-dd6b-431b-b9a6-797f5de8b2a0";
    let q = decision(line(
        &mut a,
        event(
            "8",
            "permission_request",
            json!({"sessionId":ID,"requestId":key,"toolCall":{"_meta":{"toolName":"ask_user_question","qwenInteractionKind":"user_question","qwenQuestions":questions},"rawInput":{"questions":questions},"kind":"think","toolCallId":"call_0","status":"pending"},"options":[{"kind":"allow_once","name":"Submit","optionId":"proceed_once"},{"kind":"reject_once","name":"Cancel","optionId":"cancel"}]}),
        ),
    ));
    assert!(q.pinned_question());
    let req = wire(&cmd(&mut a, vote(q.id, "accept", Answers([("0".into(), vec!["A".into()])].into()))));
    assert_eq!(req["body"]["answers"], json!({"0":"A"}));
    assert_eq!(response(&mut a, &req, 200, json!({})).confirmed_input, vec![(S, q.id)]);
    let out = line(
        &mut a,
        update(
            "13",
            json!({"sessionUpdate":"tool_call_update","status":"completed","toolCallId":"call_0","rawOutput":{"type":"ask_user_question_answers","answers":[{"question":"Select one","answer":"A"}]},"content":[{"type":"content","content":{"type":"text","text":"Choice: A"}}]}),
        ),
    );
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationFinished{result,..} if result.output.is_none())));
}

#[test]
fn compact_only_translates_an_advertised_builtin() {
    let mut a = ready();
    assert!(cmd(&mut a, AgentCommand::Compact).lines.is_empty());
    line(&mut a, update("offer", json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compress","_meta":{"source":"builtin-command","isSkill":false}}]})));
    assert!(a.supports_slash("compact"));
    let compact = cmd(&mut a, AgentCommand::Compact);
    assert!(compact.lines[0].message.is_none());
    let req = wire(&compact);
    assert_eq!(req["body"]["prompt"][0]["text"], "/compress");
}
