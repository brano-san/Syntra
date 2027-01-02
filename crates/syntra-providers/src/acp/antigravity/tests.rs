#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::target::Target;

const CHAT: SessionId = SessionId(5);
const LINK: ConnectionId = ConnectionId(12);

fn spec() -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: Target::Local, path: "/workspace".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: "local".into() } }
}

fn init() -> Value {
    serde_json::from_str(include_str!("initialize.json")).unwrap()
}

fn frame(a: &mut AntigravityAdapter, mut v: Value) -> Outbox {
    v["jsonrpc"] = json!("2.0");
    let mut out = Outbox::default();
    a.line(0, &encode(v), &mut out);
    out
}

fn reply(a: &mut AntigravityAdapter, result: Value) -> Outbox {
    let n = a.acp.pending_serial;
    frame(a, json!({"id":n,"result":result}))
}

fn wire(out: &Outbox) -> Value {
    assert_eq!(out.lines.len(), 1);
    serde_json::from_slice(&out.lines[0].bytes).unwrap()
}

fn command(a: &mut AntigravityAdapter, c: AgentCommand) -> Outbox {
    let mut out = Outbox::default();
    a.command(1, CHAT, c, &mut out);
    out
}

fn send(mode: PermissionMode) -> AgentCommand {
    AgentCommand::Send { message: "first".into(), text: "first".into(), settings: ProviderSettings { permissions: mode, ..Default::default() }, attachments: vec![] }
}

#[test]
fn antigravity_uses_its_own_provider_and_the_official_acp_command() {
    let a = AntigravityAdapter::new(LINK, CHAT, spec());
    assert_eq!(a.provider(), ProviderKind::Antigravity);
    assert_eq!(a.launch().program, "agy");
    assert_eq!(a.launch().args, ["acp"]);
}

fn connect(a: &mut AntigravityAdapter, init: Value) -> Outbox {
    let mut start = Outbox::default();
    a.started(0, &mut start);
    let params = &wire(&start)["params"];
    assert_eq!(params["protocolVersion"], 1);
    assert!(params["clientCapabilities"]["fs"].is_null());
    assert!(params["clientCapabilities"]["terminal"].is_null());
    assert!(params["clientCapabilities"]["elicitation"]["form"].is_object());
    reply(a, init)
}

fn options(model: &str, level: &str, mode: &str) -> Value {
    json!({"configOptions":[
        {"id":"model","type":"select","currentValue":model,"options":[{"value":"alpha","name":"First"},{"value":"beta","name":"Second"}]},
        {"id":"thought_level","type":"select","currentValue":level,"options":[{"value":"low"},{"value":"high"}]},
        {"id":"mode","type":"select","currentValue":mode,"options":[{"value":"default"},{"value":"accept-edits"},{"value":"plan"},{"value":"auto"},{"value":"full"}]}
    ]})
}

fn open(init: Value, mut state: Value) -> (AntigravityAdapter, Outbox) {
    let mut a = AntigravityAdapter::new(LINK, CHAT, spec());
    assert_eq!(wire(&connect(&mut a, init))["method"], "session/new");
    state["sessionId"] = json!("upstream");
    let ready = reply(&mut a, state);
    (a, ready)
}

fn active() -> AntigravityAdapter {
    let (mut a, _) = open(init(), options("alpha", "low", "default"));
    assert_eq!(wire(&command(&mut a, send(PermissionMode::Ask)))["method"], "session/prompt");
    a.written(&NativeId::from("first"), &mut Outbox::default());
    a
}

fn steer(a: &mut AntigravityAdapter, id: &str, text: &str) -> Outbox {
    let turn = a.acp.turn.as_ref().unwrap().id.clone();
    command(a, AgentCommand::Steer { turn, message: id.into(), text: text.into(), attachments: vec![] })
}

#[test]
fn signed_out_probe_is_read_only_and_auth_methods_are_allowlisted() {
    let mut a = AntigravityAdapter::probe(LINK, CHAT, spec());
    let mut hello = init();
    let methods = hello["authMethods"].as_array_mut().unwrap();
    methods.reverse();
    methods.push(json!({"id":"unknown","name":"Continue with Google"}));
    let out = connect(&mut a, hello);
    let request = wire(&out);
    assert_eq!(request["method"], "session/list");
    assert_eq!(request["params"], json!({}));
    let methods = out.auth_methods.unwrap();
    assert_eq!(methods.len(), 3);
    assert_eq!(methods[0].0, "oauth-personal");
    assert_eq!(out.version.as_deref(), Some("1.6.7"));
    let signed_out = frame(&mut a, json!({"id":2,"error":{"code":-32000,"message":"Authentication required"}}));
    assert!(matches!(signed_out.account.as_slice(), [AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }]));
    assert!(signed_out.lines.is_empty());
    let mut b = AntigravityAdapter::probe(LINK, CHAT, spec());
    connect(&mut b, init());
    let ready = reply(&mut b, json!({"sessions":[{"sessionId":"unrelated"}]}));
    assert!(ready.lines.is_empty() && ready.account.is_empty());
    assert!(matches!(&ready.events[0].event,AgentEvent::Ready(r) if r.external_id.as_str() != "unrelated" && r.capabilities.steer && r.capabilities.resume));
}

#[test]
fn mismatched_agent_or_protocol_cannot_open_or_authenticate() {
    for (path, bad) in [("/agentInfo/name", json!("Unknown")), ("/protocolVersion", json!(2))] {
        let mut hello = init();
        *hello.pointer_mut(path).unwrap() = bad;
        let mut a = AntigravityAdapter::new(LINK, CHAT, spec());
        let rejected = connect(&mut a, hello);
        assert!(rejected.lines.is_empty() && rejected.auth_methods.is_none());
        assert!(matches!(rejected.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }));
    }
    let mut old = init();
    old["agentInfo"]["version"] = json!("0.1.0");
    let (mut a, _) = open(old, json!({}));
    command(&mut a, send(PermissionMode::Ask));
    a.written(&NativeId::from("first"), &mut Outbox::default());
    assert!(steer(&mut a, "second", "clarify").lines.is_empty());
}

#[test]
fn resume_fork_close_and_missing_session_are_independent() {
    for (open, expected) in [(Open::Resume("exact".into()), "session/resume"), (Open::Fork { source: "exact".into(), last_turn: None }, "session/fork")] {
        let mut a = AntigravityAdapter::new(LINK, CHAT, SessionSpec { open, ..spec() });
        let rpc = wire(&connect(&mut a, init()));
        assert_eq!(rpc["method"], expected);
        assert_eq!(rpc["params"], json!({"sessionId":"exact","cwd":"/workspace","mcpServers":[]}));
        let lost = frame(&mut a, json!({"id":2,"error":{"code":-32002}}));
        assert!(lost.lines.is_empty());
        assert!(matches!(lost.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::MissingHistory, resumable: false, .. }));
    }
    let mut hello = init();
    hello["agentCapabilities"]["sessionCapabilities"]["resume"] = Value::Null;
    let mut a = AntigravityAdapter::new(LINK, CHAT, SessionSpec { open: Open::Resume("exact".into()), ..spec() });
    assert_eq!(wire(&connect(&mut a, hello))["method"], "session/load");
    let replay = frame(&mut a, json!({"method":"session/update","params":{"sessionId":"exact","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"old"}}}}));
    assert!(replay.events.is_empty());
    reply(&mut a, json!({}));
    let mut end = Outbox::default();
    a.detach(CHAT, &mut end);
    assert_eq!(wire(&end)["method"], "session/close");
    assert_eq!(wire(&end)["params"]["sessionId"], "exact");
}

#[test]
fn config_is_acknowledged_in_order_before_a_single_prompt() {
    let (mut a, ready) = open(init(), options("alpha", "low", "default"));
    assert!(ready.events.iter().any(|e| matches!(&e.event,AgentEvent::AcpModes(choices) if choices == &[PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::Auto])));
    assert!(matches!(&ready.account[0],AgentEvent::ModelsListed{models} if models.len()==2 && models[0].label == "First" && models[0].efforts == ["low","high"]));
    assert!(command(&mut a, send(PermissionMode::Full)).lines.is_empty());
    let mut c = send(PermissionMode::Auto);
    if let AgentCommand::Send { settings, .. } = &mut c {
        settings.model = Some("beta".into());
        settings.effort = Some("high".into());
    }
    let mut out = command(&mut a, c);
    for (id, value, ack) in [("model", "beta", options("beta", "low", "default")), ("thought_level", "high", options("beta", "high", "default")), ("mode", "auto", options("beta", "high", "auto"))] {
        assert_eq!(wire(&out)["method"], "session/set_config_option");
        assert_eq!(wire(&out)["params"], json!({"sessionId":"upstream","configId":id,"value":value}));
        out = reply(&mut a, ack);
    }
    assert_eq!(wire(&out)["method"], "session/prompt");
    let mut a = active();
    let unsolicited = frame(&mut a, json!({"method":"session/update","params":{"sessionId":"upstream","update":{"sessionUpdate":"current_mode_update","currentModeId":"auto"}}}));
    assert!(matches!(unsolicited.events.last().unwrap().event, AgentEvent::Disconnected { reason: DisconnectReason::PermissionDenied, .. }));
}

#[test]
fn modes_cannot_escalate_or_silently_disappear() {
    for invalid in ["full", "dangerous", "yolo", "unknown"] {
        let (_, out) = open(init(), options("alpha", "low", invalid));
        assert!(matches!(out.events[0].event, AgentEvent::Disconnected { .. }));
    }
    let (mut a, _) = open(init(), options("alpha", "low", "default"));
    assert_eq!(wire(&command(&mut a, send(PermissionMode::AcceptEdits)))["params"]["value"], "accept-edits");
    assert!(reply(&mut a, options("alpha", "low", "default")).lines.is_empty());
    let (mut a, _) = open(init(), json!({"modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]}}));
    assert_eq!(wire(&command(&mut a, send(PermissionMode::Plan)))["method"], "session/set_mode");
    assert_eq!(wire(&reply(&mut a, json!({})))["method"], "session/prompt");
}

#[test]
fn session_usage_requires_the_bare_advertised_command_and_the_live_connection() {
    let (mut a, _) = open(init(), options("alpha", "low", "default"));
    let slash = |text: &str| AgentCommand::ConfirmedSlash { connection: LINK, message: NativeId::unique(), text: text.into(), settings: ProviderSettings::default() };
    assert!(command(&mut a, slash("/usage")).lines.is_empty());
    let names = json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"usage"},{"name":"quota"},{"name":"credits"}]});
    frame(&mut a, json!({"method":"session/update","params":{"sessionId":"upstream","update":names}}));
    for text in ["/usage x", "/quota", "/credits", "/login"] {
        assert!(command(&mut a, slash(text)).lines.is_empty(), "{text}");
    }
    let request = wire(&command(&mut a, slash("/usage")));
    assert_eq!(request["method"], "session/prompt");
    assert_eq!(request["params"]["prompt"][0]["text"], "/usage");
}

#[test]
fn steering_is_turn_bound_and_has_independent_request_ids() {
    let mut a = active();
    assert!(steer(&mut a, "bad", "/logout").lines.is_empty());
    let first = steer(&mut a, "clarify", "clarify");
    let second = steer(&mut a, "review", "review");
    assert_eq!(first.lines[0].only_during.as_ref(), Some(&a.acp.turn.as_ref().unwrap().id));
    assert_eq!(wire(&first)["params"]["sessionId"], "upstream");
    let ack = json!({"id":wire(&second)["id"],"result":{"stopReason":"end_turn"}});
    assert!(matches!(&frame(&mut a,ack.clone()).events[0].event,AgentEvent::MessageAccepted {key} if key.as_str()=="review"));
    assert!(frame(&mut a, ack).events.is_empty());
    let end = reply(&mut a, json!({"stopReason":"end_turn","usage":{"inputTokens":7,"outputTokens":5,"totalTokens":12}}));
    assert_eq!(end.events.iter().filter(|e| matches!(e.event, AgentEvent::TurnEnded { .. })).count(), 1);
    assert!(!end.events.iter().any(|e| matches!(e.event, AgentEvent::MessageUnconfirmed { .. })));
    assert!(matches!(&expire(&mut a).events[0].event,AgentEvent::MessageUnconfirmed {key} if key.as_str()=="clarify"));
    assert!(end.events.iter().any(|e| matches!(&e.event,AgentEvent::TurnUsage {usage,..} if usage.total==Some(12))));
    assert!(frame(&mut a, json!({"id":wire(&first)["id"],"result":{}})).events.is_empty());
    assert!(a.is_idle());
}

#[test]
fn steering_needs_a_positive_ack_and_cannot_mask_lost_history() {
    for reason in ["refusal", "cancelled", "unknown"] {
        let mut a = active();
        let sent = steer(&mut a, "clarify", "clarify");
        let out = frame(&mut a, json!({"id":wire(&sent)["id"], "result":{"stopReason":reason}}));
        assert!(out.events.iter().any(|event| matches!(event.event, AgentEvent::MessageUnconfirmed { .. })));
    }
    for code in [-32000, -32002] {
        let mut a = active();
        let sent = steer(&mut a, "clarify", "clarify");
        let out = frame(&mut a, json!({"id":wire(&sent)["id"], "error":{"code":code}}));
        assert!(a.acp.closed);
        assert!(out.events.iter().any(|event| matches!(event.event, AgentEvent::TurnEnded { .. })));
    }
}

#[test]
fn forms_reject_sensitive_fields_in_multiple_naming_styles() {
    for name in ["apiKey", "accessToken", "refreshToken", "verificationCode", "oneTimeCode", "oauthCode", "Пароль", "код_подтверждения", "private-key"] {
        let mut a = active();
        let out = frame(&mut a, json!({"method":"elicitation/create","id":9,"params":{"sessionId":"upstream","mode":"form","message":"Choose","requestedSchema":{"type":"object","properties":{(name):{"type":"string"}}}}}));
        assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))), "{name}");
        assert_eq!(wire(&out)["result"]["action"], "cancel", "{name}");
    }
}

#[test]
fn typed_forms_validate_and_never_resolve_another_request() {
    let mut a = active();
    let mut form = json!({"method":"elicitation/create","id":9,"params":{"sessionId":"upstream","mode":"form","message":"Choose the run settings","requestedSchema":{"type":"object","properties":{
        "count":{"type":"integer","minimum":1,"maximum":4},"tool":{"type":"string","oneOf":[{"const":"cargo","title":"Cargo"}]},"notes":{"type":"string","maxLength":8},"score":{"type":"number"},"active":{"type":"boolean"}
    },"required":["count","tool","active"]}}});
    let out = frame(&mut a, form.clone());
    let AgentEvent::ApprovalRequested(r) = &out.events[0].event else { panic!() };
    let ApprovalSubject::Questions(q) = &r.subject else { panic!() };
    assert_eq!(q.len(), 5);
    assert!(q[3].optional && q[4].optional);
    form["id"] = json!(10);
    let other = frame(&mut a, form.clone());
    let AgentEvent::ApprovalRequested(s) = &other.events[0].event else { panic!() };
    let submit = |count: &str| AgentCommand::ResolveApproval {
        id: r.id,
        option: "accept".into(),
        answers: Answers([("count".into(), vec![count.into()]), ("tool".into(), vec!["Cargo".into()]), ("score".into(), vec!["0.5".into()]), ("active".into(), vec!["false".into()])].into()),
        note: None,
    };
    for bad in ["0", "5", "3.1", "NaN"] {
        assert!(command(&mut a, submit(bad)).lines.is_empty());
    }
    let sent = wire(&command(&mut a, submit("2")));
    assert_eq!(sent["id"], 9);
    assert_eq!(sent["result"]["content"], json!({"count":2,"tool":"cargo","active":false,"score":0.5}));
    assert!(command(&mut a, submit("2")).lines.is_empty());
    let deny = command(&mut a, AgentCommand::ResolveApproval { id: s.id, option: "decline".into(), answers: Answers::default(), note: None });
    assert_eq!(wire(&deny)["id"], 10);
    form["id"] = json!(11);
    form["params"]["message"] = json!("Enter your recovery code");
    assert_eq!(wire(&frame(&mut a, form))["result"]["action"], "cancel");
}

#[test]
fn unknown_session_mid_prompt_never_replaces_the_chat() {
    let mut a = active();
    let error = frame(&mut a, json!({"id":3,"error":{"code":-32002}}));
    assert!(error.lines.is_empty());
    assert!(matches!(error.events.last().unwrap().event, AgentEvent::Disconnected { reason: DisconnectReason::MissingHistory, resumable: false, .. }));
    assert!(command(&mut a, send(PermissionMode::Ask)).lines.is_empty());
}

#[test]
fn media_requires_negotiated_type_and_rejects_oversize_content() {
    let source = TargetPath { target: Target::Local, path: "/workspace/sample.png".into() };
    let mut request = send(PermissionMode::Ask);
    if let AgentCommand::Send { attachments, .. } = &mut request {
        attachments.push(Attachment { source: source.clone(), image: true, media_type: "image/png".into() });
    }
    for (enabled, length) in [(false, 3), (true, (20 << 20) + 1)] {
        let mut hello = init();
        hello["agentCapabilities"]["promptCapabilities"]["image"] = json!(enabled);
        let (mut a, _) = open(hello, json!({}));
        a.stage_media("first".into(), vec![(source.clone(), vec![1; length])]);
        let out = command(&mut a, request.clone());
        assert!(out.lines.is_empty());
        assert!(matches!(out.events[0].event, AgentEvent::CommandRejected { reason: RejectReason::Unsupported, .. }));
    }
}

#[test]
fn attachment_media_matches_exact_message_path_and_capabilities() {
    let (mut a, _) = open(init(), json!({}));
    let mut c = send(PermissionMode::Ask);
    let file = |name: &str| TargetPath { target: Target::Local, path: format!("/workspace/{name}").into() };
    let mut media = Vec::new();
    for (name, kind) in [("shot.png", "image/png"), ("sound.wav", "audio/wav"), ("file.pdf", "application/pdf"), ("clip.mp4", "video/mp4"), ("notes.txt", "text/plain")] {
        let source = file(name);
        if kind != "text/plain" {
            media.push((source.clone(), vec![1, 2, 3]));
        }
        if let AgentCommand::Send { attachments, .. } = &mut c {
            attachments.push(Attachment { source, media_type: kind.into(), image: kind.starts_with("image/") });
        }
    }
    a.stage_media("other".into(), media.clone());
    assert!(command(&mut a, c.clone()).lines.is_empty());
    let mut wrong = media.clone();
    wrong[0].0 = file("extra.png");
    a.stage_media("first".into(), wrong);
    assert!(command(&mut a, c.clone()).lines.is_empty());
    assert!(command(&mut a, c.clone()).lines.is_empty());
    a.stage_media("first".into(), media);
    let out = wire(&command(&mut a, c));
    let parts = out["params"]["prompt"].as_array().unwrap();
    assert_eq!(parts[1]["type"], "image");
    assert_eq!(parts[2]["type"], "audio");
    assert_eq!(parts[3]["resource"]["blob"], "AQID");
    assert_eq!(parts[4]["resource"]["mimeType"], "video/mp4");
    assert_eq!(parts[5]["type"], "resource_link");
}

fn session_update(a: &mut AntigravityAdapter, update: Value) -> Outbox {
    frame(a, json!({"method":"session/update","params":{"sessionId":"upstream","update":update}}))
}

fn say(a: &mut AntigravityAdapter, message: Option<&str>, text: &str) -> Outbox {
    let mut update = json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}});
    if let Some(id) = message {
        update["messageId"] = json!(id);
    }
    session_update(a, update)
}

fn command_request(id: u64, tool: &str) -> Value {
    json!({"id":id,"method":"session/request_permission","params":{"sessionId":"upstream","toolCall":{"toolCallId":tool,"kind":"execute","title":"run","rawInput":{"command":"echo"}},"options":[{"optionId":"y","kind":"allow_once","name":"Allow"},{"optionId":"n","kind":"reject_once","name":"Deny"}]}})
}

fn requested(out: &Outbox) -> Option<&ApprovalRequest> {
    out.events.iter().find_map(|e| if let AgentEvent::ApprovalRequested(request) = &e.event { Some(request) } else { None })
}

fn finished(mode: PermissionMode) -> AntigravityAdapter {
    let (mut a, _) = open(init(), options("alpha", "low", modes::ANTIGRAVITY.wire(mode).unwrap()));
    command(&mut a, send(mode));
    a.written(&NativeId::from("first"), &mut Outbox::default());
    assert!(!a.is_idle());
    reply(&mut a, json!({"stopReason":"end_turn"}));
    assert!(a.is_idle() && a.response_deadline().is_none());
    a
}

fn expire(a: &mut AntigravityAdapter) -> Outbox {
    let mut out = Outbox::default();
    let end = a.response_deadline().unwrap();
    a.expire_response(end, &mut out);
    out
}

#[test]
fn work_after_a_turn_opens_an_agent_turn_and_asks_the_user() {
    let mut a = finished(PermissionMode::Ask);
    let late = say(&mut a, None, "background task finished");
    assert!(matches!(&late.events[0].event, AgentEvent::TurnStarted { origin: TurnOrigin::Worker { .. }, .. }));
    assert!(!late.events.iter().any(|e| matches!(e.event, AgentEvent::MessageAccepted { .. })));
    assert!(late.events.iter().any(|e| matches!(&e.event, AgentEvent::TextDelta { text, .. } if &**text == "background task finished")));
    let quiet = a.response_deadline().unwrap();
    assert!(quiet <= Instant::now() + Duration::from_secs(10));
    let tool = session_update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"bg","kind":"execute","title":"run","rawInput":{"command":"echo"},"status":"in_progress"}));
    assert!(tool.events.iter().any(|e| matches!(e.event, AgentEvent::OperationStarted { .. })));
    assert!(a.response_deadline().unwrap() > quiet + Duration::from_secs(60));
    let ask = frame(&mut a, command_request(77, "bg"));
    assert!(ask.lines.is_empty());
    let id = requested(&ask).unwrap().id;
    assert!(a.response_deadline().is_none() && !a.is_idle());
    let allow = command(&mut a, AgentCommand::ResolveApproval { id, option: "y".into(), answers: Answers::default(), note: None });
    assert_eq!(wire(&allow)["result"]["outcome"]["optionId"], "y");
    let busy = command(&mut a, send(PermissionMode::Ask));
    assert!(matches!(busy.events[0].event, AgentEvent::CommandRejected { reason: RejectReason::Busy, .. }));
    assert!(steer(&mut a, "second", "clarify").lines.is_empty());
    session_update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"bg","status":"completed"}));
    let end = expire(&mut a);
    assert!(matches!(end.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
    assert!(a.is_idle() && a.response_deadline().is_none());
    assert_eq!(wire(&command(&mut a, send(PermissionMode::Ask)))["method"], "session/prompt");
}

#[test]
fn a_permission_alone_opens_an_agent_turn_even_for_a_tool_left_running() {
    let mut a = active();
    session_update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"left","kind":"execute","title":"run","rawInput":{"command":"echo"},"status":"in_progress"}));
    session_update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"done","kind":"execute","title":"run","rawInput":{"command":"echo"},"status":"completed"}));
    reply(&mut a, json!({"stopReason":"end_turn"}));
    let ask = frame(&mut a, command_request(5, "left"));
    assert!(matches!(ask.events[0].event, AgentEvent::TurnStarted { .. }));
    let id = requested(&ask).unwrap().id;
    let turn = a.acp.turn.as_ref().unwrap().id.clone();
    let stop = command(&mut a, AgentCommand::Interrupt { turn });
    let lines = stop.lines.iter().map(|line| serde_json::from_slice::<Value>(&line.bytes).unwrap()).collect::<Vec<_>>();
    assert_eq!(lines[0]["method"], "session/cancel");
    assert_eq!(lines[1]["result"]["outcome"]["outcome"], "cancelled");
    assert!(stop.events.iter().any(|e| matches!(&e.event, AgentEvent::ApprovalResolved { id: closed, resolution: ApprovalResolution::Withdrawn } if *closed == id)));
    assert!(a.response_deadline().unwrap() <= Instant::now() + Duration::from_secs(2));
    let end = expire(&mut a);
    assert!(matches!(end.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
    assert!(requested(&frame(&mut a, command_request(6, "done"))).is_none());
}

#[test]
fn trailing_bookkeeping_after_a_turn_opens_nothing() {
    let mut a = active();
    session_update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"left","kind":"execute","title":"run","rawInput":{"command":"echo"},"status":"in_progress"}));
    reply(&mut a, json!({"stopReason":"end_turn"}));
    for update in [
        json!({"sessionUpdate":"plan","entries":[{"content":"Done","status":"completed"}]}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"left","status":"completed"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"left","title":"run","status":"completed"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"unknown","status":"completed"}),
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\n"}}),
        json!({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"echo"}}),
    ] {
        assert!(session_update(&mut a, update.clone()).events.is_empty(), "{update}");
    }
    assert!(a.is_idle());
}

#[test]
fn background_work_during_settings_is_kept_until_the_prompt_is_written() {
    for accepted in [true, false] {
        let mut a = finished(PermissionMode::Ask);
        let setting = command(&mut a, send(PermissionMode::Plan));
        assert_eq!(wire(&setting)["params"]["value"], "plan");
        assert!(say(&mut a, None, "late").events.is_empty());
        let held = frame(&mut a, command_request(8, "bg"));
        assert!(held.events.is_empty() && held.lines.is_empty());
        let answered = reply(&mut a, options("alpha", "low", if accepted { "plan" } else { "default" }));
        let mut shown = Outbox::default();
        if accepted {
            assert_eq!(wire(&answered)["method"], "session/prompt");
            a.written(&NativeId::from("first"), &mut shown);
        } else {
            assert!(answered.events.iter().any(|e| matches!(e.event, AgentEvent::CommandRejected { .. })));
            shown = answered;
        }
        assert!(shown.events.iter().any(|e| matches!(&e.event, AgentEvent::TextDelta { text, .. } if &**text == "late")));
        assert!(requested(&shown).is_some());
        let agent = shown.events.iter().any(|e| matches!(e.event, AgentEvent::TurnStarted { origin: TurnOrigin::Worker { .. }, .. }));
        assert_eq!(agent, !accepted);
    }
}

#[test]
fn late_steering_reply_is_accepted_within_a_bounded_wait() {
    let mut a = active();
    let sent = steer(&mut a, "clarify", "clarify");
    let end = reply(&mut a, json!({"stopReason":"end_turn"}));
    assert!(!end.events.iter().any(|e| matches!(e.event, AgentEvent::MessageUnconfirmed { .. })));
    assert!(!a.is_idle() && a.response_deadline().unwrap() <= Instant::now() + Duration::from_secs(5));
    let late = frame(&mut a, json!({"id":wire(&sent)["id"],"result":{"stopReason":"end_turn"}}));
    assert!(matches!(&late.events[0].event, AgentEvent::MessageAccepted { key } if key.as_str() == "clarify"));
    assert!(a.is_idle() && a.response_deadline().is_none());
    let mut a = active();
    let sent = steer(&mut a, "clarify", "clarify");
    reply(&mut a, json!({"stopReason":"end_turn"}));
    let expired = expire(&mut a);
    assert!(expired.lines.is_empty());
    assert!(matches!(&expired.events[0].event, AgentEvent::MessageUnconfirmed { key } if key.as_str() == "clarify"));
    assert!(frame(&mut a, json!({"id":wire(&sent)["id"],"result":{"stopReason":"end_turn"}})).events.is_empty());
    assert!(a.is_idle());
    let mut a = active();
    steer(&mut a, "clarify", "clarify");
    reply(&mut a, json!({"stopReason":"end_turn"}));
    let mut lost = Outbox::default();
    a.exited(Some(1), "", &mut lost);
    assert!(lost.events.iter().any(|e| matches!(e.event, AgentEvent::MessageUnconfirmed { .. })));
}

#[test]
fn steering_follows_the_verified_version_and_newer() {
    for (version, expected) in [
        ("1.6.7", true),
        ("1.6.8", true),
        ("1.6.10", true),
        ("1.10.0", true),
        ("2.0.0", true),
        ("v1.7.0", true),
        ("1.6.8-rc.1", true),
        ("1.6.7+build", true),
        ("1.6.7-rc.1", false),
        ("1.6.6", false),
        ("1.5.99", false),
        ("0.9.9", false),
        ("1.6", false),
        ("latest", false),
    ] {
        let mut hello = init();
        hello["agentInfo"]["version"] = json!(version);
        let (_, ready) = open(hello, json!({}));
        assert!(ready.events.iter().any(|e| matches!(&e.event, AgentEvent::Ready(ready) if ready.capabilities.steer == expected)), "{version}");
    }
}

#[test]
fn a_stricter_mode_keeps_the_turn_and_a_looser_one_ends_it() {
    let notice = |mode: &str| json!({"sessionUpdate":"current_mode_update","currentModeId":mode});
    let config = |mode: &str| {
        let mut update = options("alpha", "low", mode);
        update["sessionUpdate"] = json!("config_option_update");
        update
    };
    for (granted, modes, kept) in [
        (PermissionMode::Auto, vec!["default"], true),
        (PermissionMode::Auto, vec!["accept-edits", "plan", "auto"], true),
        (PermissionMode::Ask, vec!["plan", "default"], true),
        (PermissionMode::Plan, vec!["default"], false),
        (PermissionMode::Ask, vec!["plan", "accept-edits"], false),
        (PermissionMode::AcceptEdits, vec!["auto"], false),
        (PermissionMode::Auto, vec!["unknown"], false),
        (PermissionMode::Auto, vec!["full"], false),
    ] {
        for update in [&notice as &dyn Fn(&str) -> Value, &config] {
            let (mut a, _) = open(init(), options("alpha", "low", modes::ANTIGRAVITY.wire(granted).unwrap()));
            command(&mut a, send(granted));
            a.written(&NativeId::from("first"), &mut Outbox::default());
            let out = modes.iter().map(|mode| session_update(&mut a, update(mode))).last().unwrap();
            assert_eq!(!a.acp.closed, kept, "{granted:?} {modes:?}");
            assert_eq!(out.events.iter().any(|e| matches!(e.event, AgentEvent::SettingsApplied(_))), kept);
        }
    }
}

#[test]
fn a_mode_the_cli_lacks_stops_the_first_message() {
    let (mut a, _) = open(init(), options("alpha", "low", "default"));
    assert_eq!(wire(&command(&mut a, send(PermissionMode::Plan)))["params"]["value"], "plan");
    assert_eq!(wire(&reply(&mut a, options("alpha", "low", "plan")))["method"], "session/prompt");
    for state in [json!({}), json!({"modes":{"currentModeId":"default","availableModes":[{"id":"default"}]}})] {
        let (mut a, _) = open(init(), state);
        let out = command(&mut a, send(PermissionMode::Plan));
        assert!(out.lines.is_empty());
        assert!(matches!(&out.events[0].event, AgentEvent::CommandRejected { message: Some(_), detail: Some(text), .. } if text.contains("does not offer")));
    }
}

#[test]
fn a_new_message_id_starts_a_new_block() {
    let mut a = active();
    let key = |out: &Outbox| out.events.iter().find_map(|e| if let AgentEvent::TextDelta { key, .. } = &e.event { Some(key.clone()) } else { None }).unwrap();
    let first = key(&say(&mut a, Some("m1"), "Looking"));
    assert_eq!(key(&say(&mut a, Some("m1"), ".")), first);
    assert_eq!(key(&say(&mut a, None, " ")), first);
    let next = say(&mut a, Some("m2"), "Done.");
    assert!(matches!(&next.events[0].event, AgentEvent::TextClosed { key } if *key == first));
    assert_ne!(key(&next), first);
}

fn ask_form(message: &str, properties: Value) -> (AntigravityAdapter, Outbox) {
    let mut a = active();
    let required = properties.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let out = frame(&mut a, json!({"method":"elicitation/create","id":9,"params":{"sessionId":"upstream","mode":"form","message":message,"requestedSchema":{"type":"object","properties":properties,"required":required}}}));
    (a, out)
}

#[test]
fn closed_questions_may_mention_secrets_but_free_fields_may_not_ask_for_them() {
    let closed = json!({"q0":{"type":"string","enum":["API key","Password hash"]},"q1":{"type":"array","items":{"type":"string","enum":["A","B"]}},"q2":{"type":"boolean"}});
    for message in ["Which password hashing algorithm should I use?", "Where should the secret rotation job run?", "Use the API from https://example.com/docs?", "Какой токен использовать?"] {
        let (mut a, out) = ask_form(message, closed.clone());
        let id = requested(&out).unwrap().id;
        let answers = Answers([("q0".into(), vec!["API key".into()]), ("q1".into(), vec!["A".into()]), ("q2".into(), vec!["true".into()])].into());
        let sent = command(&mut a, AgentCommand::ResolveApproval { id, option: "accept".into(), answers, note: None });
        assert_eq!(wire(&sent)["result"]["content"]["q0"], "API key", "{message}");
        for open in [json!({"q0":{"type":"string"}}), json!({"q0":{"type":"integer"}}), json!({"q0":{"type":"string","enum":["A"]},"q1":{"type":"string"}})] {
            let (_, out) = ask_form(message, open);
            assert!(requested(&out).is_none(), "{message}");
        }
    }
    let (_, out) = ask_form("Continue?", json!({"q0":{"type":"string","description":"Enter the recovery code"}}));
    assert!(requested(&out).is_none());
    let (_, out) = ask_form("Found password=synthetic-value. Keep it?", closed);
    assert!(requested(&out).is_none());
}

#[test]
fn number_and_length_limits_read_as_a_sentence() {
    for (property, en, ru) in [
        (json!({"type":"integer","minimum":1,"maximum":8}), "Integer from 1 to 8", "Целое от 1 до 8"),
        (json!({"type":"number","minimum":0.5}), "Number at least 0.5", "Число не меньше 0.5"),
        (json!({"type":"integer"}), "Integer", "Целое"),
        (json!({"type":"string","maxLength":20}), "Number of characters: at most 20", "Символов: не больше 20"),
        (json!({"type":"array","minItems":1,"maxItems":2,"items":{"type":"string","enum":["A","B"]}}), "Number of choices: from 1 to 2", "Вариантов: от 1 до 2"),
    ] {
        let (_, out) = ask_form("Set it", json!({"q0":property}));
        let ApprovalSubject::Questions(questions) = &requested(&out).unwrap().subject else { panic!() };
        assert_eq!(syntra_core::phrase::pick(&questions[0].text, false), format!("Set it\n{en}"));
        assert_eq!(syntra_core::phrase::pick(&questions[0].text, true), format!("Set it\n{ru}"));
    }
}
