#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::session::{Resume, SessionState};

mod replay;
use replay::Replay;

const CHAT: SessionId = SessionId(5);
const LINK: ConnectionId = ConnectionId(12);

fn replay(capture: &str) -> Replay {
    let mut replay = Replay::new(Open::New { wanted: "local".into() });
    replay.run(capture);
    assert!(!replay.log.iter().any(|line| line.starts_with("DIFFERENT")), "{:?}", replay.log);
    replay
}

fn count(replay: &Replay, text: &str) -> usize {
    replay.log.iter().filter(|line| line.contains(text)).count()
}

fn settled(replay: &Replay) {
    assert_eq!(count(replay, "OperationStarted"), count(replay, "OperationFinished"));
    assert_eq!(count(replay, "TurnStarted"), count(replay, "TurnEnded"));
    assert!(replay.state.status().approvals.is_empty());
    assert!(replay.state.status().turn.is_none());
    assert!(replay.state.workers().all().iter().all(|worker| worker.status != WorkerStatus::Running));
    assert!(replay.adapter.is_idle());
}

fn running() -> Replay {
    let mut r = Replay::new(Open::New { wanted: "local".into() });
    let hello = hello();
    r.feed(&json!({"id":1,"result":hello}));
    r.feed(&json!({"id":(1u64 << 32) + 1,"result":session("s1")}));
    r
}

fn hello() -> Value {
    json!({"protocolVersion":1,"agentInfo":{"name":AGENT_NAME,"version":"2.12.0"},"_meta":{"steering":{"supported":true}},
        "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"embeddedContext":true},"sessionCapabilities":{"list":{},"resume":{},"close":{},"delete":{},"fork":{}}}})
}

fn config(model: &str, effort: &str, mode: &str) -> Value {
    json!([
        {"type":"select","id":"model","name":"Model","category":"model","currentValue":model,"options":[{"value":"k/a","name":"A"},{"value":"k/b","name":"B"}]},
        {"type":"select","id":"thinking","name":"Thinking","category":"thought_level","currentValue":effort,"options":[{"value":"off","name":"Off"},{"value":"high","name":"High"}]},
        {"type":"select","id":"mode","name":"Mode","category":"mode","currentValue":mode,"options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"},{"value":"auto","name":"Auto"},{"value":"yolo","name":"YOLO"}]}
    ])
}

fn session(id: &str) -> Value {
    json!({"sessionId":id,"configOptions":config("k/a", "high", "default")})
}

fn update(r: &mut Replay, update: Value) -> Vec<Value> {
    r.feed(&json!({"method":"session/update","params":{"sessionId":"s1","update":update}}))
}

fn send(r: &mut Replay, message: &str, settings: ProviderSettings) -> Vec<Value> {
    r.command(AgentCommand::Send { message: message.into(), text: "hi".into(), settings, attachments: vec![] })
}

fn prompt(r: &mut Replay, message: &str) -> Value {
    let settings = r.settings();
    let sent = send(r, message, settings);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["method"], "session/prompt");
    sent[0].clone()
}

fn last(r: &Replay) -> &str {
    r.log.last().map_or("", String::as_str)
}

#[test]
fn tools_become_native_cards_with_changes_output_and_exit_codes() {
    let r = replay(include_str!("fixtures/tools.jsonl"));
    settled(&r);
    assert_eq!(count(&r, "kind: Modify, added: 2, removed: 1"), 2);
    assert_eq!(count(&r, "OperationFinished { key") - count(&r, "status: Succeeded"), 6);
    assert_eq!(count(&r, "status: Denied"), 3);
    assert_eq!(count(&r, "exit_code: Some(3)"), 1);
    assert_eq!(count(&r, "OperationOutput"), 7);
    assert!(r.state.transcript().len() > 10);
}

#[test]
fn questions_keep_choices_free_text_and_outlive_the_turn_in_the_background() {
    let mut r = Replay::new(Open::New { wanted: "local".into() });
    r.run(include_str!("fixtures/questions.jsonl"));
    settled(&r);
    assert_eq!(count(&r, "DIFFERENT"), 1);
    assert_eq!(count(&r, "multiple: true"), 2);
    let asked = r.log.iter().position(|line| line.starts_with("Worker") && line.contains("Questions")).unwrap();
    let ended = r.log[asked..].iter().position(|line| line.contains("TurnEnded")).unwrap();
    let answered = r.log[asked..].iter().position(|line| line.contains("resolution: Answered")).unwrap();
    assert!(ended < answered);
    assert!(r.log[asked + answered..].iter().any(|line| line.contains("origin: Worker")));
}

#[test]
fn subagents_keep_their_own_streams_and_background_ones_wake_the_chat() {
    let r = replay(include_str!("fixtures/agents.jsonl"));
    settled(&r);
    assert!(r.state.workers().all().iter().all(|worker| worker.kind == WorkerKind::Agent && worker.operation.is_some()));
    assert_eq!(count(&r, "origin: Worker") - r.state.workers().all().len(), 1);
    assert_eq!(count(&r, "status: Stopped"), 1);
    assert_eq!(count(&r, "\nsubagent error"), 0);
}

#[test]
fn steering_is_accepted_once_and_cancellation_settles_every_phase() {
    let r = replay(include_str!("fixtures/steering.jsonl"));
    settled(&r);
    let sent = count(&r, "_session/steering");
    let interrupted = count(&r, "outcome: Interrupted");
    assert_eq!(count(&r, "MessageAccepted"), count(&r, "session/prompt") + sent);
    assert_eq!(interrupted, count(&r, "session/cancel"));
    assert!(sent >= 3 && interrupted >= 6);
}

#[test]
fn local_commands_answer_in_the_chat_and_goals_continue_on_their_own() {
    let r = replay(include_str!("fixtures/commands.jsonl"));
    settled(&r);
    assert_eq!(count(&r, "HistoryBoundary { compacted: true, automatic: false }"), 1);
    assert_eq!(count(&r, "HistoryBoundary { compacted: true, automatic: true }"), 1);
    assert!(count(&r, "origin: Unknown") >= 3);
    assert_eq!(count(&r, "Took back your message"), 2);
}

#[test]
fn a_plan_is_shown_and_answered_by_its_exact_option() {
    let r = replay(include_str!("fixtures/plans.jsonl"));
    settled(&r);
    assert_eq!(count(&r, "PlanProposed"), count(&r, "name: \"ExitPlanMode\""));
    assert!(count(&r, "\\\"optionId\\\":\\\"plan_opt_1\\\"") == 1 && count(&r, "\\\"optionId\\\":\\\"plan_approve\\\"") >= 1);
}

#[test]
fn a_retried_answer_replaces_the_partial_one() {
    let r = replay(include_str!("fixtures/retry.jsonl"));
    settled(&r);
    assert_eq!(count(&r, "AssistantSuperseded"), 1);
    assert_eq!(count(&r, "retrying (attempt 2)"), 1);
}

#[test]
fn provider_failures_are_explained_and_only_a_missing_login_signs_out() {
    let mut causes = vec![];
    for line in include_str!("fixtures/errors.jsonl").lines() {
        let frame: Value = serde_json::from_str(line).unwrap();
        let error = &frame["in"]["error"];
        if error.is_object() {
            causes.push((field(error, "message").to_owned(), errors::explain(error, true)));
        }
    }
    let of = |message: &str| causes.iter().find(|(text, _)| text.contains(message)).map(|(_, cause)| cause).unwrap();
    assert_eq!(of("Invalid Authentication").reason, Some(DisconnectReason::SignedOut));
    assert_eq!(of("Membership required").reason, None);
    assert!(of("Membership required").text.contains("membership"));
    assert!(of("current quota").text.contains("did not switch"));
    assert!(of("Insufficient balance").text.contains("insufficient funds"));
    assert!(causes.iter().all(|(_, cause)| cause.text.starts_with('\u{1e}')));
    let occupied = errors::explain(&json!({"code":-32600,"message":"Invalid request: busy","data":{"code":"session.occupied"}}), true);
    assert_eq!(occupied.reason, Some(DisconnectReason::ProtocolError));
}

#[test]
fn the_account_check_reads_models_and_removes_its_own_session() {
    let mut a = KimiAdapter::new(LINK, Target::Local, true);
    a.set_probe_cwd("C:\\Users\\me");
    let mut out = Outbox::default();
    a.started(0, &mut out);
    let feed = |a: &mut KimiAdapter, mut v: Value| {
        v["jsonrpc"] = json!("2.0");
        let mut out = Outbox::default();
        a.line(0, &encode(v), &mut out);
        out
    };
    let wire = |out: &Outbox| out.lines.iter().map(|line| serde_json::from_slice::<Value>(&line.bytes).unwrap()).collect::<Vec<_>>();
    let caps = &wire(&out)[0]["params"]["clientCapabilities"];
    assert!(caps["fs"].is_null() && caps["terminal"].is_null() && caps["elicitation"]["form"].is_object());
    let opened = feed(&mut a, json!({"id":1,"result":hello()}));
    assert_eq!(opened.version.as_deref(), Some("2.12.0"));
    assert_eq!(wire(&opened)[0]["params"]["cwd"], "C:\\Users\\me");
    let ready = feed(&mut a, json!({"id":2,"result":session("probe")}));
    assert!(matches!(ready.account.as_slice(), [AgentEvent::ModelsListed { models }] if models.len() == 2));
    assert!(matches!(ready.events.as_slice(), [crate::Routed { event: AgentEvent::Ready(ready), .. }] if ready.capabilities.steer && ready.capabilities.fork));
    assert_eq!(wire(&ready)[0]["method"], "session/delete");
    assert_eq!(wire(&ready)[0]["params"]["sessionId"], "probe");
    feed(&mut a, json!({"id":3,"result":{}}));
    assert!(a.is_idle());
    let mut again = Outbox::default();
    a.refresh_models(&mut again);
    a.refresh_models(&mut again);
    assert_eq!(again.lines.len(), 1);
    let lost = feed(&mut a, json!({"id":4,"error":{"code":-32000,"message":"Authentication required"}}));
    assert!(matches!(lost.account.as_slice(), [AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }]));
}

#[test]
fn another_program_named_kimi_is_refused() {
    for (path, bad) in [("/agentInfo/name", json!("Kimi CLI")), ("/protocolVersion", json!(2))] {
        let mut hello = hello();
        *hello.pointer_mut(path).unwrap() = bad;
        let mut r = Replay::new(Open::New { wanted: "local".into() });
        assert!(r.feed(&json!({"id":1,"result":hello})).is_empty());
        assert!(last(&r).starts_with("account Disconnected { reason: ProtocolError"));
    }
}

#[test]
fn chats_share_a_process_without_mixing_replies_updates_or_requests() {
    let mut r = running();
    let other = SessionId(6);
    let mut out = Outbox::default();
    let cwd = TargetPath { target: Target::Local, path: "C:\\second".into() };
    r.adapter.attach(other, SessionSpec { cwd, settings: ProviderSettings::default(), open: Open::Resume("s2".into()) }, &mut out);
    let sent: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
    assert_eq!(sent["method"], "session/resume");
    assert_eq!(sent["id"], (2u64 << 32) + 1);
    let mut out = Outbox::default();
    r.adapter.line(0, &encode(json!({"jsonrpc":"2.0","id":sent["id"],"result":{"configOptions":config("k/b", "off", "plan")}})), &mut out);
    assert!(out.events.iter().all(|routed| routed.session == other));
    assert!(matches!(out.account.as_slice(), [AgentEvent::ModelsListed { models }] if models.iter().all(|model| !model.efforts.is_empty() && model.is_default == (model.id == "k/a"))));
    prompt(&mut r, "one");
    let mut out = Outbox::default();
    let text = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s2","update":{"sessionUpdate":"agent_message_chunk","messageId":"msg_0_1","content":{"type":"text","text":"two"}}}});
    r.adapter.line(0, &encode(text), &mut out);
    assert!(!out.events.is_empty() && out.events.iter().all(|routed| routed.session == other));
    let mut out = Outbox::default();
    r.adapter.detach(other, &mut out);
    let closed: Value = serde_json::from_slice(&out.lines[0].bytes).unwrap();
    assert_eq!((closed["method"].as_str(), closed["params"]["sessionId"].as_str()), (Some("session/close"), Some("s2")));
    let asked = json!({"id":9,"method":"session/request_permission","params":{"sessionId":"s2","toolCall":{"toolCallId":"0:x"},"options":[]}});
    assert_eq!(r.feed(&asked)[0]["error"]["code"], -32602);
    assert_eq!(r.adapter.chats.len(), 1);
}

#[test]
fn closing_a_chat_that_is_still_opening_leaves_no_session_behind() {
    let mut r = Replay::new(Open::New { wanted: "local".into() });
    r.feed(&json!({"id":1,"result":hello()}));
    let mut out = Outbox::default();
    r.adapter.detach(CHAT, &mut out);
    assert!(out.lines.is_empty());
    let sent = r.feed(&json!({"id":(1u64 << 32) + 1,"result":session("late")}));
    assert_eq!((sent[0]["method"].as_str(), sent[0]["params"]["sessionId"].as_str()), (Some("session/delete"), Some("late")));
}

#[test]
fn settings_are_confirmed_before_the_message_and_an_agent_plan_is_kept() {
    let mut r = running();
    let wanted = ProviderSettings { model: Some("k/b".into()), effort: Some("off".into()), permissions: PermissionMode::Auto, ..r.settings() };
    let mut sent = send(&mut r, "one", wanted.clone());
    let mut state = ("k/a", "high", "default");
    while sent[0]["method"] != "session/prompt" {
        let params = &sent[0]["params"];
        match field(params, "configId") {
            "model" => state.0 = "k/b",
            "thinking" => state.1 = "off",
            "mode" => {
                assert_eq!(params["value"], "yolo");
                state.2 = "yolo";
            }
            other => panic!("{other}"),
        }
        let (id, options) = (sent[0]["id"].clone(), config(state.0, state.1, state.2));
        update(&mut r, json!({"sessionUpdate":"config_option_update","configOptions":options}));
        sent = r.feed(&json!({"id":id,"result":{"configOptions":options}}));
    }
    assert_eq!(state, ("k/b", "off", "yolo"));
    update(&mut r, json!({"sessionUpdate":"current_mode_update","currentModeId":"plan"}));
    r.feed(&json!({"id":sent[0]["id"],"result":{"stopReason":"end_turn"}}));
    let next = send(&mut r, "two", wanted);
    assert_eq!(next[0]["method"], "session/prompt");
    r.feed(&json!({"id":next[0]["id"],"result":{"stopReason":"end_turn"}}));
    let chosen = ProviderSettings { permissions: PermissionMode::Ask, ..r.settings() };
    let changed = send(&mut r, "three", chosen);
    assert_eq!((field(&changed[0]["params"], "configId"), field(&changed[0]["params"], "value")), ("mode", "default"));
}

#[test]
fn a_turn_started_by_the_agent_ends_by_usage_and_can_be_stopped() {
    let mut r = running();
    let chunk = |id: &str| json!({"sessionUpdate":"agent_message_chunk","messageId":id,"content":{"type":"text","text":"note"}});
    update(&mut r, chunk("msg_3_1"));
    let turn = r.state.status().turn_id().unwrap().clone();
    assert!(!r.adapter.is_idle());
    let refused = send(&mut r, "busy", ProviderSettings::default());
    assert!(refused.is_empty());
    assert_eq!(r.command(AgentCommand::Steer { turn: turn.clone(), message: "s".into(), text: "x".into(), attachments: vec![] }).len(), 0);
    assert_eq!(r.command(AgentCommand::Interrupt { turn })[0]["method"], "session/cancel");
    assert!(r.adapter.response_deadline().is_some());
    update(&mut r, json!({"sessionUpdate":"usage_update","used":10,"size":100}));
    assert!(last(&r).contains("outcome: Interrupted"));
    assert!(r.adapter.response_deadline().is_none());
    update(&mut r, chunk("msg_3_2"));
    assert!(last(&r).contains("TextDelta"));
    let turn = r.state.status().turn_id().unwrap().clone();
    r.command(AgentCommand::Interrupt { turn });
    let mut out = Outbox::default();
    r.adapter.expire_response(Instant::now() + Duration::from_secs(60), &mut out);
    r.take(out);
    assert!(r.state.status().turn.is_none());
}

#[test]
fn a_background_task_survives_the_turn_and_a_silent_failure_is_reported() {
    let mut r = running();
    let sent = prompt(&mut r, "one");
    update(&mut r, json!({"sessionUpdate":"tool_call","toolCallId":"0:c","title":"Bash","kind":"execute","status":"pending"}));
    update(&mut r, json!({"sessionUpdate":"tool_call_update","toolCallId":"0:c","title":"Starting background: serve","status":"in_progress","rawInput":{"command":"serve","run_in_background":true}}));
    r.feed(&json!({"id":sent["id"],"result":{"stopReason":"end_turn"}}));
    update(&mut r, json!({"sessionUpdate":"usage_update","used":10,"size":100}));
    assert_eq!(r.state.workers().all().iter().filter(|w| w.status == WorkerStatus::Running && w.title == "serve").count(), 1);
    assert!(!r.adapter.is_idle());
    update(&mut r, json!({"sessionUpdate":"tool_call_update","toolCallId":"0:c","status":"completed","rawOutput":"done"}));
    assert!(r.adapter.is_idle());
    update(&mut r, json!({"sessionUpdate":"usage_update","used":11,"size":100}));
    assert!(last(&r).contains("did not continue"));
    assert!(r.state.status().turn.is_none());
}

#[test]
fn steering_keeps_the_message_when_the_turn_is_gone() {
    let mut r = running();
    prompt(&mut r, "one");
    update(&mut r, json!({"sessionUpdate":"agent_message_chunk","messageId":"msg_0_1","content":{"type":"text","text":"a"}}));
    let turn = r.state.status().turn_id().unwrap().clone();
    let steer = |r: &mut Replay, message: &str| r.command(AgentCommand::Steer { turn: turn.clone(), message: message.into(), text: "more".into(), attachments: vec![] });
    let sent = steer(&mut r, "two");
    assert_eq!(sent[0]["method"], "_session/steering");
    assert!(steer(&mut r, "two").is_empty());
    r.feed(&json!({"id":sent[0]["id"],"result":{"outcome":"promptRequired","reason":"noRunningTurn"}}));
    assert!(last(&r).contains("CommandRejected { message: Some(NativeId(\"two\")), reason: StaleTurn"));
    let sent = steer(&mut r, "three");
    r.feed(&json!({"id":sent[0]["id"],"error":{"code":-32603,"message":"fake 500"}}));
    assert!(last(&r).contains("CommandRejected { message: Some(NativeId(\"three\")), reason: Refused"));
}

#[test]
fn unknown_and_malformed_updates_do_not_break_a_turn() {
    let mut r = running();
    let sent = prompt(&mut r, "one");
    let before = r.log.len();
    for odd in [
        json!({"sessionUpdate":"something_new","value":1}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"0:none","status":"completed"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"agent-3:0:c","status":"failed"}),
        json!({"sessionUpdate":"tool_call","status":"pending"}),
        json!({"sessionUpdate":"agent_message_chunk","messageId":"replay_0_1","content":{"type":"text","text":"old"}}),
        json!({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hi"}}),
        json!({"sessionUpdate":"plan","entries":[]}),
        json!(null),
    ] {
        update(&mut r, odd);
    }
    r.feed(&json!({"method":"session/update","params":{"sessionId":"stranger","update":{"sessionUpdate":"agent_message_chunk","messageId":"msg_9_1","content":{"type":"text","text":"x"}}}}));
    r.feed(&json!({"id":777,"result":{}}));
    assert!(!r.log[before..].iter().any(|line| line.contains("Disconnected") || line.contains("TextDelta")), "{:?}", &r.log[before..]);
    r.feed(&json!({"id":sent["id"],"result":{"stopReason":"end_turn"}}));
    assert!(r.log.iter().any(|line| line.contains("outcome: Completed")));
    let mut out = Outbox::default();
    r.adapter.line(0, b"not json", &mut out);
    assert!(matches!(out.account.as_slice(), [AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }]));
}

#[test]
fn command_help_keeps_descriptions_and_hints_for_its_own_chat() {
    let mut r = running();
    let commands = json!([{"name":"compact","description":"Shrink","input":{"hint":"<what to keep>"}},{"name":"sub-skill.review","description":"Review"},{"name":"bad name","description":"x"}]);
    let mut out = Outbox::default();
    r.adapter.line(0, &encode(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"available_commands_update","availableCommands":commands}}})), &mut out);
    let (chat, help) = out.command_help.unwrap();
    assert_eq!(chat, CHAT);
    assert_eq!(help.iter().map(|c| (c.name.as_str(), c.description.as_str(), c.hint.as_str())).collect::<Vec<_>>(), [("compact", "Shrink", "<what to keep>"), ("sub-skill.review", "Review", "")]);
    assert!(r.adapter.session_supports_slash(CHAT, "compact") && !r.adapter.session_supports_slash(SessionId(77), "compact"));
}

#[test]
fn commands_are_shown_as_text_and_credentials_are_left_out() {
    let input = |raw: Value| tools::input(OperationKind::Command, &raw);
    assert_eq!(input(json!({"command":"echo ok","description":"Say ok"})).as_deref(), Some("echo ok"));
    let secret = "curl -H 'Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789' https://example.invalid";
    assert_eq!(input(json!({"command":secret})), None);
    assert_eq!(tools::title("Bash", &json!({"command":secret,"description":secret}), &[]), "Bash");
}

fn allow(id: u64, call: &str, title: &str, kind: &str, content: &[&str]) -> Value {
    let content: Vec<_> = content.iter().map(|text| json!({"type":"content","content":{"type":"text","text":text}})).collect();
    let options = json!([{"optionId":"approve_once","name":"Approve once","kind":"allow_once"},{"optionId":"reject","name":"Reject","kind":"reject_once"}]);
    json!({"id":id,"method":"session/request_permission","params":{"sessionId":"s1","options":options,"toolCall":{"toolCallId":call,"title":title,"kind":kind,"locations":[{"path":"C:/work/a.txt"}],"content":content}}})
}

fn speak(r: &mut Replay, turn: u64) {
    update(r, json!({"sessionUpdate":"agent_message_chunk","messageId":format!("msg_{turn}_1"),"content":{"type":"text","text":"ok"}}));
}

#[test]
fn a_chat_attached_again_never_reuses_an_approval_id() {
    let mut r = running();
    prompt(&mut r, "one");
    speak(&mut r, 0);
    r.feed(&allow(1, "0:call_1_0", "Bash", "execute", &["echo one", "Requesting approval to Running: echo one"]));
    let first = r.state.status().approvals[0].request.id;
    let mut out = Outbox::default();
    r.adapter.detach(CHAT, &mut out);
    let cwd = TargetPath { target: Target::Local, path: "C:\\work".into() };
    r.adapter.attach(CHAT, SessionSpec { cwd, settings: ProviderSettings::default(), open: Open::Resume("s1".into()) }, &mut out);
    let id = (2u64 << 32) + 1;
    r.adapter.line(0, &encode(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":config("k/a", "high", "default")}})), &mut out);
    let mut out = Outbox::default();
    let message = AgentCommand::Send { message: "two".into(), text: "hi".into(), settings: r.settings(), attachments: vec![] };
    r.adapter.command(0, CHAT, message, &mut out);
    let mut ask = allow(2, "1:call_1_0", "Bash", "execute", &["echo two", "Requesting approval to Running: echo two"]);
    ask["jsonrpc"] = json!("2.0");
    r.adapter.line(0, &encode(ask), &mut out);
    let second = out.events.iter().find_map(|routed| if let AgentEvent::ApprovalRequested(request) = &routed.event { Some(request.id) } else { None }).unwrap();
    assert_ne!(first, second);
}

#[test]
fn a_rejected_key_of_another_provider_never_signs_the_kimi_account_out() {
    let error = json!({"code":-32000,"message":"Authentication required: 401 Invalid Authentication"});
    for (model, signed_out) in [("k/a", false), ("kimi-code/k2", true)] {
        let mut r = Replay::new(Open::New { wanted: "local".into() });
        r.feed(&json!({"id":1,"result":hello()}));
        let mut options = config(model, "high", "default");
        options[0]["options"][0]["value"] = json!(model);
        r.feed(&json!({"id":(1u64 << 32) + 1,"result":{"sessionId":"s1","configOptions":options}}));
        let sent = prompt(&mut r, "one");
        r.feed(&json!({"id":sent["id"],"error":error}));
        assert_eq!(count(&r, "reason: SignedOut") > 0, signed_out, "{model}");
        assert_eq!(count(&r, "TurnEnded"), 1);
        assert_eq!(count(&r, "rejected its key"), usize::from(!signed_out));
    }
}

#[test]
fn a_chat_on_another_provider_still_asks_for_a_missing_sign_in_and_a_missing_model() {
    let mut r = Replay::new(Open::New { wanted: "local".into() });
    r.adapter.chats.get_mut(&CHAT).unwrap().spec.settings.model = Some("openai/gpt".into());
    r.feed(&json!({"id":1,"result":hello()}));
    r.feed(&json!({"id":(1u64 << 32) + 1,"error":{"code":-32000,"message":"Authentication required"}}));
    assert_eq!((count(&r, "reason: SignedOut"), count(&r, "rejected its key")), (1, 0));
    let gone = errors::explain(&json!({"code":-32000,"message":"Authentication required: Model k/a has not been resolved"}), false);
    assert!(gone.reason.is_none() && gone.text.contains("no longer configured"));
}

#[test]
fn model_text_never_replaces_or_hides_the_subject_of_an_approval() {
    let marks = "line\n\nRequesting approval to nothing";
    let asks = "Requesting approval to Writing a.txt";
    for text in [marks, "Requesting approval to rest", "Working directory\nC:/other", "sub agent \u{b7} helper"] {
        let mut r = running();
        prompt(&mut r, "one");
        speak(&mut r, 0);
        r.feed(&allow(1, "0:call_1_0", "Write", "edit", &[text, asks]));
        let request = r.state.status().approvals[0].request.clone();
        let ApprovalSubject::Edit { changes } = &request.subject else { panic!("{:?}", request.subject) };
        assert!(format!("{changes:?}").contains(text.lines().next().unwrap()), "{changes:?}");
        assert!(request.reason.as_deref().is_none_or(|reason| !reason.contains("helper")));
        r.feed(&allow(2, "0:call_2_0", "ExitPlanMode", "other", &[text, asks]));
        assert!(matches!(&r.state.status().approvals[1].request.subject, ApprovalSubject::Tool { input, .. } if input == text));
        r.feed(&allow(3, "0:call_3_0", "Bash", "execute", &[text, asks]));
        assert!(matches!(&r.state.status().approvals[2].request.subject, ApprovalSubject::Command { command, .. } if command == text));
    }
}

#[test]
fn an_approval_without_its_content_is_declined() {
    for (title, kind) in [("Write", "edit"), ("Edit", "edit"), ("ExitPlanMode", "other"), ("Bash", "execute")] {
        let mut r = running();
        prompt(&mut r, "one");
        speak(&mut r, 0);
        let sent = r.feed(&allow(1, "0:call_1_0", title, kind, &["Requesting approval to continue"]));
        assert!(r.state.status().approvals.is_empty(), "{title}");
        assert_eq!(sent.len(), 1, "{title}");
    }
}

#[test]
fn an_answer_for_background_work_survives_the_end_of_the_foreground_turn() {
    let mut approvals = running();
    let adapter = approvals.adapter.chats.get_mut(&CHAT).unwrap();
    let mut out = Outbox::default();
    for (rpc, detached) in [(1, true), (2, false)] {
        let options = vec![ApprovalOption { id: "approve_once".into(), kind: ApprovalChoice::AllowOnce, detail: None }];
        let subject = ApprovalSubject::Tool { name: "Tool".into(), input: "input".into() };
        let offer = crate::acp::requests::Offer { scope: Scope::Foreground, subject, options, operation: None, shown: false, reason: None, turn: None, detached };
        adapter.offer(&json!(rpc), &json!({}), false, offer, &mut out);
        adapter.resolve(ApprovalId { connection: LINK, serial: rpc }, "approve_once", Answers::default(), &mut out);
    }
    assert!(out.withdrawn.is_empty());
    adapter.cancel_requests(false, &mut out);
    assert!(out.withdrawn == [ReplyKey::Acp(json!(2))]);
}
