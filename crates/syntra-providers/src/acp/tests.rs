#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::session::SessionState;
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::Body;

const SID: SessionId = SessionId(1);
const LINK: ConnectionId = ConnectionId(42);

#[test]
fn permission_allows_token_code_and_search_but_rejects_token_values() {
    let benign = [
        json!({"newText":"let token = lexer.next();"}),
        json!({"max_tokens":4096}),
        json!({"pattern":"token"}),
        json!({"command":"grep -rn 'token =' src"}),
        json!({"newText":"struct Lexer { token: Token }"}),
        json!({"newText":"fn parse(token: &str)"}),
        json!({"newText":"token = tokens[i]"}),
        json!({"newText":"self.token = None"}),
        json!({"newText":"let token = self.current;"}),
        json!({"newText":"const token = await next();"}),
        json!({"max_token":16}),
        json!({"command":"grep -rn token: src"}),
        json!({"command":"token=mock-sensitive"}),
        json!({"token":"mock-sensitive"}),
        json!({"token":"mock-sensitive()"}),
        json!({"token":"short1"}),
        json!({"token":"words with spaces in example 1234"}),
        json!({"token":"abcdefghijklmnopqrstuvwxyz"}),
        json!({"token":"123456789012345678901234"}),
        json!({"next_token":"mock-sensitive-1234567890"}),
        json!({"command":"tool --tokenizer value"}),
        json!({"command":"tool --token"}),
        json!({"args":["--token"]}),
        json!({"args":["--token","--help"]}),
        json!({"command":"deploy --token $DEPLOY_TOKEN"}),
        json!({"command":"deploy --token \"$DEPLOY_TOKEN\""}),
        json!({"command":"deploy --token=${DEPLOY_TOKEN}"}),
        json!({"command":"deploy --token <TOKEN>"}),
        json!({"command":"GITHUB_TOKEN=mock-sensitive-1234567890"}),
        json!({"newText":"let token = mock_identifier_1234567890;"}),
        json!({"command":"grep -rn 'X-Token: example' src"}),
        json!({"pattern":"?token=example"}),
    ];
    let mut rejected = Vec::new();
    for (i, input) in benign.into_iter().enumerate() {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"] = input;
        let out = frame(&mut active(), req);
        if !out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))) {
            rejected.push(i);
        }
    }
    assert!(rejected.is_empty(), "{rejected:?}");
    for input in [
        json!({"command":"tool --token mock-sensitive"}),
        json!({"command":"tool --token=mock-sensitive"}),
        json!({"command":"tool --token \"mock-sensitive\""}),
        json!({"args":["--token","mock-sensitive"]}),
        json!({"token":"mock-sensitive-1234567890"}),
        json!({"newText":"let token = 'mock-sensitive-1234567890';"}),
        json!({"newText":"call()\ntoken = 'mock-sensitive-1234567890'"}),
        json!({"newText":"const TOKEN = \"mock-sensitive-1234567890\";"}),
        json!({"command":"Authorization: Bearer mock-sensitive"}),
        json!({"command":"sk-mock-sensitive"}),
        json!({"access_token":"mock-sensitive"}),
        json!({"refresh_token":"mock-sensitive"}),
    ] {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"] = input;
        let out = frame(&mut active(), req);
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
        assert!(!format!("{out:?}").contains("mock-sensitive"));
    }
}

#[test]
fn permissions_reject_f290fe6_sensitive_inputs() {
    let inputs = [
        json!({"passwords":["mock-sensitive"]}),
        json!({"cookies":{"sid":"mock-sensitive"}}),
        json!({"cookies":"sid=mock-sensitive"}),
        json!({"refresh_tokens":["mock-sensitive"]}),
        json!({"name":"password","value":"mock-sensitive"}),
        json!({"command":"tool -password mock-sensitive"}),
        json!({"command":"tool -password","args":["mock-sensitive"]}),
        json!({"credentials":[{"value":"mock-sensitive","name":"client_secret"}]}),
        json!({"args":["-password","mock-sensitive"]}),
    ];
    let mut leaked = Vec::new();
    for (i, input) in inputs.into_iter().enumerate() {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"] = input;
        let out = frame(&mut active(), req);
        if out.lines.is_empty() || wire(&out)["result"]["outcome"]["optionId"] != "no" || format!("{out:?}").contains("mock-sensitive") {
            leaked.push(i);
        }
    }
    assert!(leaked.is_empty(), "{leaked:?}");
}

#[test]
fn acp_session_titles_allow_task_words_and_reject_secrets() {
    for name in ["Fix the task-list", "Check disk-usage", "Add a password field", "Explain the cookie banner"] {
        let out = update(&mut active(), json!({"sessionUpdate":"session_info_update","title":name}));
        assert_eq!(out.title, Some((SID, name.into())));
    }
    for name in ["sk-synthetic", "password=sample", "tool -password sample", "cookie: sample", "Authorization: Bearer sample"] {
        assert!(update(&mut active(), json!({"sessionUpdate":"session_info_update","title":name})).title.is_none());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scenario {
    Turn,
    Interrupt,
    Approval,
    Crash,
    SilentStart,
    Resume,
}

fn replay(agent: AcpAgent, scenario: Scenario, method: &str, expected: Value) {
    let resume = scenario == Scenario::Resume;
    let open = if resume { Open::Resume("chat".into()) } else { spec().open };
    let mut a = AcpAdapter::new(agent, LINK, SID, SessionSpec { open, ..spec() });
    let recording = if resume { include_str!("../../fixtures/acp/fake-resume.jsonl") } else { include_str!("../../fixtures/acp/fake-new.jsonl") };
    let mut lines = recording.lines();
    let mut next = |a: &mut AcpAdapter| {
        let mut out = Outbox::default();
        a.line(0, lines.next().unwrap().as_bytes(), &mut out);
        out
    };
    let mut start = Outbox::default();
    a.started(0, &mut start);
    assert_eq!(wire(&start)["method"], "initialize");
    if scenario == Scenario::SilentStart {
        assert_eq!(wire(&start)["method"], expected);
        let mut timeout = Outbox::default();
        a.expire_response(a.response_deadline().unwrap(), &mut timeout);
        assert!(timeout.lines.is_empty() && matches!(timeout.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }));
        return;
    }
    let request = wire(&next(&mut a));
    assert_eq!(request["method"], method);
    if resume {
        assert_eq!(request["params"]["sessionId"], "chat");
    }
    let opened = next(&mut a);
    assert!(matches!(&opened.events[0].event, AgentEvent::Ready(r) if r.external_id.as_str() == "chat"));
    let sent = command(&mut a, send(Some("ollama/test")));
    let prompt = wire(&sent);
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(prompt["params"], json!({"sessionId":"chat","prompt":[{"type":"text","text":"message"}]}));
    let mut written = Outbox::default();
    a.written(sent.lines[0].message.as_ref().unwrap(), &mut written);
    let turn = written
        .events
        .iter()
        .find_map(|r| match &r.event {
            AgentEvent::TurnStarted { turn, .. } => Some(turn),
            _ => None,
        })
        .unwrap();
    next(&mut a);
    assert!(a.supports_slash("review"));
    let chunk = next(&mut a);
    assert!(matches!(&chunk.events[0].event, AgentEvent::TextDelta { text, .. } if &**text == "Verified "));
    match scenario {
        Scenario::Interrupt => {
            let cancel = command(&mut a, AgentCommand::Interrupt { turn: turn.clone() });
            assert_eq!(wire(&cancel), expected);
            assert_eq!(cancel.lines[0].only_during.as_ref(), Some(turn));
            let end = result(&mut a, json!({"stopReason":"cancelled"}));
            assert!(matches!(end.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
            return;
        }
        Scenario::Crash => {
            let mut out = Outbox::default();
            a.exited(Some(1), "", &mut out);
            assert!(out.lines.is_empty() && expected.is_null());
            assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { .. })));
            assert!(matches!(out.events.last().unwrap().event, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, resumable: true, .. }));
            return;
        }
        Scenario::Approval => {
            let out = frame(&mut a, permission(json!(7)));
            assert!(out.lines.is_empty());
            assert_eq!(wire(&command(&mut a, answer(question(&out).id, "ok"))), expected);
        }
        Scenario::Turn | Scenario::Resume => assert_eq!(prompt["method"], expected),
        Scenario::SilentStart => unreachable!(),
    }
    let tail = next(&mut a);
    let expected = if resume { "turn 3" } else { "turn 1" };
    assert!(matches!(&tail.events[0].event, AgentEvent::TextDelta { text, .. } if &**text == expected));
    let end = next(&mut a);
    assert!(matches!(end.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
    assert!(a.is_idle() && !a.closed);
}

macro_rules! profiles {
    ($($test:ident => $agent:ident),+) => {
        #[test]
        fn all_registered_profiles_have_scenarios() {
            assert_eq!(AcpAgent::ALL, &[$(AcpAgent::$agent),+]);
        }
        $(
            #[test]
            fn $test() {
                for (method, action, expected) in [
                    ("session/new", Scenario::Turn, json!("session/prompt")),
                    ("session/new", Scenario::Interrupt, json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"chat"}})),
                    ("session/new", Scenario::Approval, json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":"ok"}}})),
                    ("session/new", Scenario::Crash, Value::Null),
                    ("initialize", Scenario::SilentStart, json!("initialize")),
                    ("session/resume", Scenario::Resume, json!("session/prompt")),
                ] {
                    replay(AcpAgent::$agent, action, method, expected);
                }
            }
        )+
    };
}

profiles!(profile_opencode => OpenCode, profile_qwen => Qwen, profile_kimi => Kimi, profile_vibe => Vibe, profile_antigravity => Antigravity, profile_devin => Devin, profile_grok => Grok, profile_mimo => Mimo, profile_minimax => MiniMax, profile_deepseek => DeepSeek, profile_muse => Muse);

fn spec() -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: Target::Local, path: "C:/work tree".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: "local".into() } }
}

fn frame(a: &mut AcpAdapter, mut v: Value) -> Outbox {
    v["jsonrpc"] = json!("2.0");
    let mut out = Outbox::default();
    a.line(0, &encode(v), &mut out);
    out
}

fn result(a: &mut AcpAdapter, v: Value) -> Outbox {
    let id = a.serial;
    frame(a, json!({"id":id,"result":v}))
}

fn update(a: &mut AcpAdapter, v: Value) -> Outbox {
    frame(a, json!({"method":"session/update","params":{"sessionId":"chat","update":v}}))
}

fn command(a: &mut AcpAdapter, c: AgentCommand) -> Outbox {
    let mut out = Outbox::default();
    a.command(1, SID, c, &mut out);
    out
}

fn wire(out: &Outbox) -> Value {
    assert_eq!(out.lines.len(), 1);
    let bytes = &out.lines[0].bytes;
    assert_eq!(bytes.last(), Some(&b'\n'));
    serde_json::from_slice(bytes).unwrap()
}

fn initialize(a: &mut AcpAdapter, caps: Value) -> Outbox {
    let mut start = Outbox::default();
    a.started(0, &mut start);
    a.started(0, &mut start);
    let init = wire(&start);
    assert_eq!(init["method"], "initialize");
    assert!(init["params"]["clientCapabilities"]["terminal"].is_null());
    assert!(init["params"]["clientCapabilities"]["fs"].is_null());
    result(a, json!({"protocolVersion":1,"agentInfo":{"version":"1.0"},"agentCapabilities":caps}))
}

#[test]
fn discovery_rejects_another_known_agent_before_opening_a_session() {
    for name in ["Qwen Code", "qwen"] {
        let mut a = AcpAdapter::probe(AcpAgent::OpenCode, LINK, SID, spec());
        let mut start = Outbox::default();
        a.started(0, &mut start);
        let out = result(&mut a, json!({"protocolVersion":1,"agentInfo":{"name":name}, "agentCapabilities":{}}));
        assert!(out.lines.is_empty());
        assert!(matches!(out.account.as_slice(), [AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }]));
    }
}

fn ready(agent: AcpAgent, mut value: Value) -> (AcpAdapter, Outbox) {
    let mut a = AcpAdapter::new(agent, LINK, SID, spec());
    let open = initialize(&mut a, json!({"loadSession":true,"promptCapabilities":{"image":true},"sessionCapabilities":{"resume":{},"fork":{}}}));
    let v = wire(&open);
    assert_eq!(v["method"], "session/new");
    assert_eq!(v["params"], json!({"cwd":"C:/work tree","mcpServers":[]}));
    value["sessionId"] = json!("chat");
    let out = result(&mut a, value);
    (a, out)
}

fn send(model: Option<&str>) -> AgentCommand {
    AgentCommand::Send { message: NativeId::unique(), text: "message".into(), attachments: vec![], settings: ProviderSettings { model: model.map(str::to_string), ..Default::default() } }
}

fn active() -> AcpAdapter {
    running(AcpAgent::Qwen)
}

fn running(agent: AcpAgent) -> AcpAdapter {
    let (mut a, _) = ready(agent, json!({}));
    let sent = command(&mut a, send(None));
    let mut out = Outbox::default();
    a.written(sent.lines[0].message.as_ref().unwrap(), &mut out);
    a
}

fn permission(id: Value) -> Value {
    json!({"method":"session/request_permission","id":id,"params":{"sessionId":"chat","toolCall":{"toolCallId":"exec","kind":"execute","title":"Run tests","rawInput":{"command":"cargo test"}},"options":[{"optionId":"forever","kind":"allow_always","name":"Always allow"},{"optionId":"ok","kind":"allow_once","name":"Once"},{"optionId":"no","kind":"reject_once","name":"Reject"}]}})
}

fn answer(id: ApprovalId, option: &str) -> AgentCommand {
    AgentCommand::ResolveApproval { id, option: option.into(), answers: Answers::default(), note: None }
}

fn question(out: &Outbox) -> &ApprovalRequest {
    out.events.iter().find_map(|r| if let AgentEvent::ApprovalRequested(p) = &r.event { Some(p) } else { None }).unwrap()
}

fn config(current: &str) -> Value {
    json!({"configOptions":[
        {"category":"model","id":"selector","type":"select","currentValue":current,"options":[{"group":"r","name":"Models","options":[{"value":"other/cloud"},{"value":"ollama/qwen:14b"},{"value":"lmstudio/local"},{"value":"vllm/qwen"}]}]},
        {"category":"thought_level","id":"think","type":"select","currentValue":"low","options":[{"value":"low"},{"value":"high"}]},
        {"category":"speed","id":"turbo","type":"boolean","currentValue":false}
    ]})
}

#[test]
fn every_agent_uses_isolated_stdio_and_survives_two_turns_in_session_state() {
    for &agent in AcpAgent::ALL {
        let (mut a, out) = ready(agent, config("ollama/qwen:14b"));
        assert_eq!(a.sharing(), Sharing::PerSession);
        assert_eq!(a.provider(), ProviderKind::Acp(agent));
        assert_eq!(a.launch().program, agent.program());
        assert_eq!(a.launch().args, agent.args());
        assert!(a.launch().env.is_empty());
        let mut state = SessionState::new(SID, Default::default());
        state.connecting(LINK);
        let mut apply = |out: Outbox| {
            for r in out.events {
                assert!(state.apply(SessionEvent { session: r.session, scope: r.scope, event: r.event, connection: LINK, at_ms: 1 }));
            }
        };
        apply(out);
        for i in 0..2 {
            let sent = command(&mut a, send(Some("ollama/qwen:14b")));
            assert_eq!(wire(&sent)["method"], "session/prompt");
            let mut written = Outbox::default();
            let key = sent.lines[0].message.as_ref().unwrap();
            a.written(key, &mut written);
            a.written(key, &mut written);
            assert_eq!(written.events.iter().filter(|r| matches!(r.event, AgentEvent::TurnStarted { .. })).count(), 1);
            apply(written);
            assert!(command(&mut a, send(None)).lines.is_empty());
            for text in ["ok", &i.to_string()] {
                apply(update(&mut a, json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})));
            }
            apply(result(&mut a, json!({"stopReason":"end_turn"})));
            assert!(result(&mut a, json!({"stopReason":"end_turn"})).events.is_empty());
            assert!(a.is_idle());
            apply(update(&mut a, told("late")));
            assert!(!a.is_idle());
            let mut settled = Outbox::default();
            let end = a.response_deadline().unwrap();
            a.expire_response(end, &mut settled);
            apply(settled);
            assert!(a.is_idle());
        }
        assert_eq!(state.status().finished_turns, 4);
        let answers = state.transcript().live().filter_map(|b| if let Body::Assistant { text, complete: true, .. } = &b.body { Some(text.as_str()) } else { None }).collect::<Vec<_>>();
        assert_eq!(answers, ["ok0", "late", "ok1", "late"]);
    }
}

#[test]
fn resume_and_fork_are_capability_gated_and_history_never_replayed() {
    for (caps, method) in [(json!({"loadSession":true}), "session/load"), (json!({"sessionCapabilities":{"resume":{}}}), "session/resume"), (json!({"sessionCapabilities":{"fork":{}}}), "session/fork")] {
        let fork = method == "session/fork";
        let open = if fork { Open::Fork { source: "chat".into(), last_turn: None } } else { Open::Resume("chat".into()) };
        let mut a = AcpAdapter::new(AcpAgent::Kimi, LINK, SID, SessionSpec { open, ..spec() });
        let v = wire(&initialize(&mut a, caps));
        assert_eq!(v["method"], method);
        assert_eq!(v["params"]["sessionId"], "chat");
        assert!(update(&mut a, json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"history"}})).events.is_empty());
        let out = result(&mut a, if fork { json!({"sessionId":"fork"}) } else { json!({}) });
        assert!(matches!(&out.events[0].event,AgentEvent::Ready(r) if r.external_id.as_str()==if fork {"fork"} else {"chat"}));
        assert!(out.lines.is_empty());
    }
    for open in [Open::Resume("chat".into()), Open::Fork { source: "chat".into(), last_turn: Some("old".into()) }] {
        let mut a = AcpAdapter::new(AcpAgent::Vibe, LINK, SID, SessionSpec { open, ..spec() });
        let out = initialize(&mut a, json!({"sessionCapabilities":{"fork":{}}}));
        assert!(out.lines.is_empty());
        assert!(matches!(out.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::MissingHistory, resumable: false, .. }));
    }
}

#[test]
fn probe_options_no_new_session_no_prompt_or_login() {
    let mut a = AcpAdapter::probe(AcpAgent::OpenCode, LINK, SID, spec());
    a.set_probe_cwd("/home/dev");
    let query = wire(&initialize(&mut a, json!({"sessionCapabilities":{"options":{}}})));
    assert_eq!(query["method"], "session/options");
    assert_eq!(query["params"], json!({"cwd":"/home/dev"}));
    let out = result(&mut a, config("vllm/qwen"));
    assert!(matches!(&out.account[0],AgentEvent::ModelsListed{models} if models.len()==4 && models[3].label=="OpenCode · vLLM · qwen"));
    assert!(command(&mut a, send(Some("vllm/qwen"))).lines.is_empty());
    let mut b = AcpAdapter::probe(AcpAgent::Qwen, LINK, SID, spec());
    initialize(&mut b, json!({}));
    let out = frame(&mut b, json!({"id":2,"error":{"code":-32000,"message":"bearer hidden-value"}}));
    assert!(matches!(out.account[0], AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }));
    assert!(!format!("{out:?}").contains("hidden-value"));
    assert!(out.lines.is_empty());
}

#[test]
fn silent_setup_and_configuration_expire_once_without_prompt_or_retry() {
    let mut init = AcpAdapter::new(AcpAgent::Qwen, LINK, SID, spec());
    init.started(0, &mut Outbox::default());
    let mut open = AcpAdapter::new(AcpAgent::Qwen, LINK, SID, spec());
    initialize(&mut open, json!({}));
    let (mut selecting, _) = ready(AcpAgent::OpenCode, config("other/cloud"));
    let request = command(&mut selecting, send(Some("ollama/qwen:14b")));
    assert_eq!(wire(&request)["method"], "session/set_config_option");
    for (mut a, tuning) in [(init, false), (open, false), (selecting, true)] {
        let deadline = a.response_deadline().unwrap();
        frame(&mut a, json!({"id":987,"result":{}}));
        assert_eq!(a.response_deadline(), Some(deadline));
        let mut out = Outbox::default();
        a.expire_response(deadline - Duration::from_millis(1), &mut out);
        assert!(out.events.is_empty());
        a.expire_response(deadline, &mut out);
        a.expire_response(deadline, &mut out);
        assert!(out.lines.is_empty());
        assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Disconnected { .. })).count(), 1);
        assert_eq!(out.events.iter().any(|r| matches!(r.event, AgentEvent::CommandRejected { message: Some(_), .. })), tuning);
        assert_eq!(a.response_deadline(), None);
        assert!(result(&mut a, json!({})).lines.is_empty());
    }
}

#[test]
fn missing_cancel_preserves_the_running_prompt_until_an_explicit_retry_or_result() {
    for completes in [false, true] {
        let mut a = active();
        assert_eq!(a.response_deadline(), None);
        let turn = a.turn.as_ref().unwrap().id.clone();
        let waiting = frame(&mut a, permission(json!(1)));
        question(&waiting);
        let mut out = Outbox::default();
        a.expire_response(Instant::now() + Duration::from_secs(86400), &mut out);
        assert!(out.events.is_empty() && out.lines.is_empty());
        command(&mut a, AgentCommand::Interrupt { turn: turn.clone() });
        if completes {
            result(&mut a, json!({"stopReason":"cancelled"}));
        }
        a.expire_response(Instant::now() + Duration::from_secs(20), &mut out);
        assert!(out.events.is_empty() && out.lines.is_empty());
        assert_eq!(a.response_deadline(), None);
        a.retry_interrupt(a.session, &turn);
        let retried = command(&mut a, AgentCommand::Interrupt { turn });
        assert_eq!(retried.lines.len(), usize::from(!completes));
    }
}

#[test]
fn configuration_steps_are_confirmed_once_before_the_prompt_and_never_fall_back() {
    let local = "ollama/qwen:14b";
    let (mut a, _) = ready(AcpAgent::OpenCode, config("other/cloud"));
    for model in [None, Some("ollama/missing")] {
        assert!(command(&mut a, send(model)).lines.is_empty());
    }
    let mut c = send(Some(local));
    if let AgentCommand::Send { settings, .. } = &mut c {
        settings.fast = true;
        settings.effort = Some("high".into());
    }
    let select = wire(&command(&mut a, c.clone()));
    assert_eq!(select["params"], json!({"sessionId":"chat","configId":"selector","value":local}));
    assert!(result(&mut a, config("other/cloud")).lines.is_empty());
    command(&mut a, c);
    let mut selected = config(local);
    assert_eq!(wire(&result(&mut a, selected.clone()))["params"]["configId"], "think");
    selected["configOptions"][1]["currentValue"] = json!("high");
    assert_eq!(wire(&result(&mut a, selected.clone()))["params"]["type"], "boolean");
    selected["configOptions"][2]["currentValue"] = json!(true);
    let prompt = result(&mut a, selected);
    assert_eq!(wire(&prompt)["method"], "session/prompt");
    a.discard(&prompt.lines[0]);
    assert!(a.is_idle());
}

#[test]
fn unsafe_modes_do_not_override_ask() {
    for mode in ["auto", "FULL", "dangerous", "bypass", "auto-approve", "danger_full_access", "yolo", "bypassPermissions", "dangerouslySkipPermissions"] {
        assert!(config::unsafe_mode(mode));
    }
    assert!(!config::unsafe_mode("default"));
    let options = json!({"configOptions":[{"category":"mode","currentValue":"plan"},{"id":"permission_mode","currentValue":"full"}]});
    let (mut a, _) = ready(AcpAgent::DeepSeek, options);
    assert!(command(&mut a, send(None)).lines.is_empty());
}

#[test]
fn deepseek_permission_by_id_only_requires_active_input_and_explicit_consent() {
    for flat in [false, true] {
        let (mut a, _) = ready(AcpAgent::DeepSeek, json!({}));
        let sent = command(&mut a, send(None));
        a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
        let request = |rpc: u32| {
            let mut req = permission(json!(rpc));
            let params = &mut req["params"];
            if flat {
                params.as_object_mut().unwrap().remove("toolCall");
                params["toolCallId"] = json!("exec");
            } else {
                params["toolCall"] = json!({"toolCallId":"exec"});
            }
            req
        };
        assert_eq!(wire(&frame(&mut a, request(1)))["result"]["outcome"]["optionId"], "no");
        assert!(a.turn.as_ref().unwrap().tools.is_empty());
        update(&mut a, json!({"sessionUpdate":"tool_call","kind":"execute","title":"Run tests","toolCallId":"exec"}));
        assert_eq!(wire(&frame(&mut a, request(2)))["result"]["outcome"]["optionId"], "no");
        update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","rawInput":{"command":"cargo test"}}));
        let out = frame(&mut a, request(3));
        assert!(out.lines.is_empty());
        let approval = question(&out);
        assert_eq!(approval.operation.as_ref(), Some(&a.turn.as_ref().unwrap().tools["exec"].key));
        assert!(matches!(&approval.subject, ApprovalSubject::Command { command, .. } if command == "cargo test"));
        let reply = command(&mut a, answer(approval.id, "ok"));
        assert_eq!(wire(&reply)["result"]["outcome"]["optionId"], "ok");
        let close = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"completed"}));
        assert!(close.withdrawn.contains(&ReplyKey::Acp(json!(3))));
        assert_eq!(wire(&frame(&mut a, request(4)))["result"]["outcome"]["optionId"], "no");
    }
}

#[test]
fn permission_rpc_types_duplicates_new_content_and_stale_answers() {
    let mut a = active();
    for rpc in [json!("7"), json!(7)] {
        let out = frame(&mut a, permission(rpc.clone()));
        let request = question(&out);
        assert!(matches!(&request.subject,ApprovalSubject::Command{command,..} if command=="cargo test"));
        assert_eq!(request.options.len(), 2);
        assert!(frame(&mut a, permission(rpc.clone())).events.is_empty());
        assert!(command(&mut a, answer(request.id, "forever")).lines.is_empty());
        assert!(command(&mut a, answer(ApprovalId { connection: ConnectionId(90), ..request.id }, "ok")).lines.is_empty());
        let reply = command(&mut a, answer(request.id, "no"));
        assert!(reply.lines[0].approval.is_some() && reply.lines[0].only_during.is_some());
        assert_eq!(wire(&reply), json!({"jsonrpc":"2.0","id":rpc,"result":{"outcome":{"outcome":"selected","optionId":"no"}}}));
        assert!(command(&mut a, answer(request.id, "ok")).lines.is_empty());
    }
    let out = frame(&mut a, permission(json!(8)));
    let mut changed = permission(json!(8));
    changed["params"]["toolCall"]["rawInput"]["command"] = json!("different");
    let cancelled = frame(&mut a, changed);
    assert_eq!(wire(&cancelled)["error"]["code"], -32800);
    assert!(command(&mut a, answer(question(&out).id, "ok")).lines.is_empty());
    let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"failed"}));
    assert!(matches!(&out.events[0].event,AgentEvent::OperationFinished{result,..} if result.status==OperationStatus::Denied));
}

#[test]
fn tool_updates_invalidate_active_and_queued_consent_only_for_changed_actions() {
    for mut patch in
        [json!({"rawInput":{"command":"cargo clean"}}), json!({"rawInput":{"command":"cargo test","cwd":"C:/another"}}), json!({"kind":"read"}), json!({"locations":[{"path":"other.rs"}]}), json!({"content":[{"type":"diff","path":"file.rs","newText":"changed"}]})]
    {
        let mut a = active();
        let mut request = permission(json!(11));
        if patch["content"].is_array() {
            request["params"]["toolCall"] = json!({"toolCallId":"exec","kind":"edit","title":"Edit","content":[{"type":"diff","path":"file.rs","newText":"before"}]});
        }
        let first = question(&frame(&mut a, request.clone())).id;
        request["id"] = json!(12);
        let second = question(&frame(&mut a, request)).id;
        assert_eq!(command(&mut a, answer(first, "ok")).lines.len(), 1);
        let progress = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"in_progress","rawOutput":"progress"}));
        assert!(progress.withdrawn.is_empty() && progress.lines.is_empty());
        patch["sessionUpdate"] = json!("tool_call_update");
        patch["toolCallId"] = json!("exec");
        let out = update(&mut a, patch);
        assert!(out.withdrawn.contains(&ReplyKey::Acp(json!(11))));
        assert_eq!(wire(&out)["id"], 12);
        assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn } if id == second)));
        assert!(command(&mut a, answer(second, "ok")).lines.is_empty());
    }
}

#[test]
fn repeated_rpc_withdraws_queued_consent_even_after_resolution() {
    for changed in [false, true] {
        let mut a = active();
        let mut req = permission(json!(7));
        let id = question(&frame(&mut a, req.clone())).id;
        let reply = command(&mut a, answer(id, "ok"));
        assert_eq!(wire(&reply)["result"]["outcome"]["optionId"], "ok");
        if changed {
            req["params"]["toolCall"]["rawInput"]["command"] = json!("cargo clean");
        }
        let again = frame(&mut a, req.clone());
        assert!(again.withdrawn.contains(&ReplyKey::Acp(json!(7))));
        assert!(again.events.is_empty() && again.lines.is_empty());
        assert!(frame(&mut a, req).withdrawn.is_empty());
        assert!(command(&mut a, answer(id, "ok")).lines.is_empty());
    }
}

#[test]
fn permission_preserves_ordinary_words_and_declines_sensitive_values() {
    for path in ["src/task-list.rs", "disk-usage", "password-field", "cookie-banner", "authorization-dialog"] {
        let mut req = permission(json!(1));
        req["params"]["toolCall"] = json!({"toolCallId":"task-list","title":path,"kind":"read","rawInput":{"path":path}});
        let out = frame(&mut active(), req);
        assert!(matches!(&question(&out).subject, ApprovalSubject::Tool { input, .. } if input.contains(path)));
    }
    for command in ["password=synthetic-value", "Authorization: Bearer synthetic-value", "sk-synthetic-value", "Cookie: synthetic-value", "--password synthetic-value", "<password>synthetic-value</password>"] {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"]["command"] = json!(command);
        let out = frame(&mut active(), req);
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
        assert!(!format!("{out:?}").contains("synthetic-value"));
    }
    let mut req = permission(json!(1));
    req["params"]["toolCall"]["rawInput"]["args"] = json!(["--password", "synthetic-value"]);
    let out = frame(&mut active(), req);
    assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    assert!(!format!("{out:?}").contains("synthetic-value"));
}

#[test]
fn permission_diff_requires_complete_changes_and_cannot_hide_a_command() {
    let valid = json!({"type":"diff","path":"file.rs","newText":"new"});
    let invalid = json!({"type":"diff","path":"file.rs"});
    let edit = json!({"toolCallId":"change","kind":"edit","title":"Update file"});
    for (tool, content) in
        [(edit.clone(), json!([invalid])), (edit.clone(), json!([valid, invalid])), (permission(json!(1))["params"]["toolCall"].clone(), json!([valid])), (json!({"toolCallId":"change","kind":"edit","title":"Edit","rawInput":{"command":"cargo clean"}}), json!([valid]))]
    {
        let mut req = permission(json!(1));
        req["params"]["toolCall"] = tool;
        req["params"]["toolCall"]["content"] = content;
        let out = frame(&mut active(), req);
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
        assert!(!out.events.iter().any(|event| matches!(&event.event, AgentEvent::ApprovalRequested(_))));
    }
    let mut req = permission(json!(2));
    req["params"]["toolCall"] = edit;
    req["params"]["toolCall"]["content"] = json!([valid]);
    let out = frame(&mut active(), req);
    assert!(matches!(&question(&out).subject, ApprovalSubject::Edit { changes } if changes.len() == 1));
}

#[test]
fn interrupt_is_scoped_withdraws_requests_and_awaits_authoritative_result() {
    let mut a = active();
    let turn = a.turn.as_ref().unwrap().id.clone();
    let out = frame(&mut a, permission(json!(1)));
    assert!(command(&mut a, AgentCommand::Interrupt { turn: "other".into() }).lines.is_empty());
    let cancel = command(&mut a, AgentCommand::Interrupt { turn: turn.clone() });
    assert_eq!(cancel.lines.len(), 2);
    assert_eq!(cancel.lines[0].only_during, Some(turn));
    let response: Value = serde_json::from_slice(&cancel.lines[1].bytes).unwrap();
    assert_eq!(response["result"]["outcome"]["outcome"], "cancelled");
    assert!(command(&mut a, answer(question(&out).id, "ok")).lines.is_empty());
    assert!(!a.is_idle());
    let end = result(&mut a, json!({"stopReason":"cancelled"}));
    assert!(matches!(&end.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
    assert!(a.is_idle());
}

#[test]
fn elicitation_validates_and_maps_display_labels_to_enum_values() {
    let mut a = active();
    let mut req =
        json!({"method":"elicitation/create","id":"form","params":{"sessionId":"chat","mode":"form","message":"Package manager?", "requestedSchema":{"type":"object","properties":{"pm":{"type":"string","oneOf":[{"const":"cargo","title":"Cargo"}]}},"required":["pm"]}}});
    let out = frame(&mut a, req.clone());
    let id = question(&out).id;
    let submit = |s: &str| AgentCommand::ResolveApproval { id, option: "accept".into(), answers: Answers([("pm".into(), vec![s.into()])].into()), note: None };
    assert!(command(&mut a, submit("unlisted")).lines.is_empty());
    assert_eq!(wire(&command(&mut a, submit("Cargo")))["result"], json!({"action":"accept","content":{"pm":"cargo"}}));
    req["id"] = json!("unsafe");
    req["params"]["message"] = json!("Which password manager?");
    assert!(frame(&mut a, req.clone()).lines.is_empty());
    req["id"] = json!("free");
    req["params"]["requestedSchema"]["properties"]["pm"] = json!({"type":"string"});
    assert_eq!(wire(&frame(&mut a, req))["result"]["action"], "cancel");
}

#[test]
fn tool_credentials_are_removed_before_output_completion_and_diagnostics() {
    for mut value in [
        json!({"rawOutput":"Authorization: Bearer synthetic-value"}),
        json!({"rawOutput":{"stdout":"ok","stderr":"Cookie: synthetic-value"}}),
        json!({"rawOutput":{"stdout":"{\"access_token\":\"synthetic-value\"}"}}),
        json!({"content":[{"type":"content","content":{"type":"text","text":"API_KEY=synthetic-value"}}]}),
    ] {
        let mut a = active();
        value["sessionUpdate"] = json!("tool_call");
        value["toolCallId"] = json!("run");
        let out = update(&mut a, value);
        assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::OperationOutput { .. })));
        assert!(!format!("{out:?}").contains("synthetic-value"));
        let end = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"run","status":"completed"}));
        assert!(!format!("{end:?}").contains("synthetic-value"));
    }
    let mut a = active();
    let safe = "task-1 passed password and cookie authorization tests";
    let out = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"cmd","rawOutput":safe}));
    assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::OperationOutput { chunk,.. } if &**chunk == safe)));
    let mut exit = Outbox::default();
    a.exited(Some(1), "network error: Authorization: Bearer synthetic-value", &mut exit);
    assert!(!format!("{exit:?}").contains("synthetic-value"));
}

#[test]
fn hidden_diff_never_becomes_an_approval_or_a_saved_patch() {
    for key in ["path", "oldText", "newText"] {
        let mut a = active();
        let mut diff = json!({"type":"diff","path":"file.rs","oldText":"old","newText":"new"});
        diff[key] = json!("password=synthetic-value");
        let mut req = permission(json!(1));
        req["params"]["toolCall"] = json!({"toolCallId":"edit","kind":"edit","title":"Update","rawInput":{"path":"file.rs"},"content":[diff]});
        let denied = frame(&mut a, req);
        assert_eq!(wire(&denied)["result"]["outcome"]["optionId"], "no");
        assert!(!format!("{denied:?}").contains("synthetic-value"));
        let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"edit","status":"completed","content":[diff]}));
        assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::OperationFinished { result,.. } if result.changes.is_empty())));
        assert!(!format!("{out:?}").contains("synthetic-value"));
    }
}

#[test]
fn command_progress_snapshot_diff_and_usage_keep_native_semantics() {
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"summary"}}));
    let plan = update(&mut a, json!({"sessionUpdate":"plan","entries":[{"content":"Change","status":"in_progress"}]}));
    assert!(matches!(&plan.events[0].event,AgentEvent::ReasoningSummary{text,..} if &**text=="summary"));
    assert!(matches!(&plan.events[1].event,AgentEvent::Plan{steps,..} if steps[0].status==PlanStatus::Active));
    update(&mut a, json!({"sessionUpdate":"tool_call","kind":"execute","title":"List files","toolCallId":"cmd"}));
    for (text, expected) in [("a", "a"), ("ab", "b"), ("ab", "")] {
        let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","content":[{"type":"content","content":{"type":"text","text":text}}]}));
        assert_eq!(out.events.len(), usize::from(!expected.is_empty()));
        if !expected.is_empty() {
            assert!(matches!(&out.events[0].event,AgentEvent::OperationOutput{chunk,..} if &**chunk==expected));
        }
    }
    let done = json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","status":"completed","rawOutput":{"exitCode":0,"stdout":"changed"}});
    let out = update(&mut a, done.clone());
    assert!(matches!(&out.events[0].event,AgentEvent::OperationFinished{result,..} if result.output.as_deref()==Some("changed") && result.exit_code==Some(0)));
    assert!(update(&mut a, done).events.is_empty());
    let edit = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"edit","kind":"edit","title":"Edit","status":"completed","content":[{"type":"diff","path":"file.rs","oldText":"same\nold\nend\n","newText":"same\nnew\nend\n"}]}));
    let AgentEvent::OperationFinished { result, .. } = &edit.events[1].event else { panic!() };
    assert_eq!(result.changes[0].diff.as_deref(), Some("@@ -2,1 +2,1 @@\n-old\n+new\n"));
    let usage = update(&mut a, json!({"sessionUpdate":"usage_update","used":100,"size":2000,"cost":{"amount":1}}));
    assert!(matches!(usage.events[0].event, AgentEvent::Context(ContextUsage { used_tokens: 100, window_tokens: Some(2000) })));
    let end = result_frame(&mut a);
    assert!(matches!(&end.events[0].event,AgentEvent::TurnUsage{usage,..} if usage.total==Some(25) && usage.api_list_usd_micros.is_none()));
}

fn result_frame(a: &mut AcpAdapter) -> Outbox {
    result(a, json!({"stopReason":"end_turn","usage":{"totalTokens":25}}))
}

#[test]
fn large_snapshots_keep_a_bounded_prefix_and_finish_the_turn() {
    let mut a = active();
    let text = "abc".to_string() + &"я".repeat(257 << 9);
    let chunk = |out: Outbox| {
        out.events.into_iter().find_map(|r| match r.event {
            AgentEvent::OperationOutput { chunk, .. } => Some(chunk),
            _ => None,
        })
    };
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"log","rawOutput":"abc"}));
    let progress = json!({"sessionUpdate":"tool_call_update","toolCallId":"log","status":"in_progress","rawOutput":text});
    let tail = chunk(update(&mut a, progress.clone())).unwrap();
    assert!(tail.starts_with('я') && tail.contains("truncated") && tail.len() + 3 <= 256 << 10);
    assert!(chunk(update(&mut a, progress)).is_none());
    let done = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"log","status":"completed"}));
    assert!(matches!(&done.events[0].event, AgentEvent::OperationFinished { result, .. } if result.output.as_deref().unwrap() == format!("abc{tail}")));
    let diff = json!({"type":"diff","path":"new.txt","newText":text});
    let large = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"edit","kind":"edit","content":[diff],"status":"pending"}));
    assert!(large.events.iter().any(|r| matches!(r.event, AgentEvent::Notice { .. })));
    let done = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"edit","status":"completed"}));
    assert!(matches!(&done.events[0].event, AgentEvent::OperationFinished { result, .. } if result.changes[0].path == "new.txt" && result.changes[0].diff.is_none()));
    assert!(matches!(result_frame(&mut a).events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
    assert!(!a.closed);
}

#[test]
fn separators_are_visible_in_output_and_refused_in_requests() {
    let mut a = active();
    let text = "log\u{1e}a\u{1f}b";
    let out = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"log","title":text,"rawOutput":text,"rawInput":{(text):text}}));
    assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::OperationOutput { chunk,.. } if &**chunk == "log␞a␟b")));
    assert!(out.events.iter().any(|r| matches!(&r.event, AgentEvent::OperationStarted { operation,.. } if operation.title == "log␞a␟b" && operation.input.as_deref().unwrap().contains("log␞a␟b"))));
    let message = update(&mut a, json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}));
    assert!(matches!(&message.events[0].event, AgentEvent::TextDelta { text,.. } if &**text == "log␞a␟b"));
    let mut req = permission(json!(21));
    req["params"]["toolCall"]["rawInput"]["command"] = json!(text);
    assert_eq!(wire(&frame(&mut a, req))["result"]["outcome"]["optionId"], "no");
    let form = frame(&mut a, json!({"method":"elicitation/create","id":22,"params":{"mode":"form","sessionId":"chat","message":text}}));
    assert_eq!(wire(&form)["result"]["action"], "cancel");
    assert!(matches!(form.events[0].event, AgentEvent::Notice { severity: Severity::Warning, .. }));
    let mut indirect = permission(json!(23));
    indirect["params"]["toolCall"] = json!({"toolCallId":"log"});
    assert_eq!(wire(&frame(&mut a, indirect))["result"]["outcome"]["optionId"], "no");
    let output = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"log\u{1f}","title":"Not a valid ID"}));
    assert!(!output.events.iter().any(|r| matches!(r.event, AgentEvent::OperationStarted { .. })));
    assert!(!a.closed);
}

#[test]
fn only_resume_and_load_accept_explicit_null() {
    for caps in [json!({"loadSession":true}), json!({"sessionCapabilities":{"resume":{}}})] {
        for (frame_value, success) in [(json!({"id":2,"result":null}), true), (json!({"id":2,"result":{}}), true), (json!({"id":2}), false), (json!({"id":2,"result":false}), false), (json!({"id":2,"result":{"sessionId":"different"}}), false)] {
            let mut a = AcpAdapter::new(AcpAgent::Kimi, LINK, SID, SessionSpec { open: Open::Resume("chat".into()), ..spec() });
            initialize(&mut a, caps.clone());
            let out = frame(&mut a, frame_value);
            assert_eq!(matches!(&out.events[0].event, AgentEvent::Ready(r) if r.external_id.as_str()=="chat"), success);
            assert_eq!(a.closed, !success);
        }
    }
    let mut a = AcpAdapter::new(AcpAgent::Qwen, LINK, SID, spec());
    initialize(&mut a, json!({}));
    assert!(matches!(result(&mut a, Value::Null).events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }));
}

#[test]
fn acp_mode_is_display_only_and_clears_on_disconnect() {
    let (mut a, opening) = ready(AcpAgent::Qwen, json!({"modes":{"currentModeId":"plan"}}));
    let mut state = SessionState::new(SID, Default::default());
    state.connecting(LINK);
    for (out, expected) in [
        (opening, Some("plan")),
        (update(&mut a, json!({"sessionUpdate":"current_mode_update","currentModeId":"build"})), Some("build")),
        (update(&mut a, json!({"sessionUpdate":"config_option_update","configOptions":[{"category":"mode","currentValue":"review"}]})), Some("review")),
        (update(&mut a, json!({"sessionUpdate":"current_mode_update","currentModeId":"yolo"})), None),
    ] {
        for r in out.events {
            assert!(state.apply(SessionEvent { session: r.session, scope: r.scope, event: r.event, connection: LINK, at_ms: 1 }));
        }
        assert_eq!(state.status().acp_mode.as_deref(), expected);
        assert_eq!(state.status().applied.as_ref().unwrap().permissions, PermissionMode::Ask);
    }
    assert!(a.closed);
}

#[test]
fn command_approval_shows_directory_and_all_extra_arguments() {
    for (key, path, expected) in [("cwd", "/srv/other", "/srv/other"), ("directory", "/srv/other", "/srv/other"), ("workdir", "build", "C:/work tree/build")] {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"] = json!({"command":"make",(key):path,"args":["clean"],"is_background":true,"timeout":42});
        let out = frame(&mut active(), req);
        let ApprovalSubject::Command { command, cwd, extra, .. } = &question(&out).subject else { panic!() };
        assert_eq!(command, "make");
        assert_eq!(cwd.as_deref(), Some(expected));
        assert!(extra.contains(&"args: [\"clean\"]".into()) && extra.contains(&"is_background: true".into()) && extra.contains(&"timeout: 42".into()));
    }
    for bad in [json!({"directory":false}), json!({"cwd":"a","workdir":"b"}), json!({"directory":"bad\npath"}), json!({"args":["x".repeat(65536)]})] {
        let mut req = permission(json!(1));
        req["params"]["toolCall"]["rawInput"] = bad;
        req["params"]["toolCall"]["rawInput"]["command"] = json!("make");
        assert_eq!(wire(&frame(&mut active(), req))["result"]["outcome"]["optionId"], "no");
    }
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"execute","rawInput":{"workdir":"subdir","command":"cargo test"}}));
    let out = frame(&mut a, review_request(json!({"title":"Build"})));
    assert!(matches!(&question(&out).subject, ApprovalSubject::Command {cwd,..} if cwd.as_deref()==Some("C:/work tree/subdir")));
}

fn review_request(mut tool: Value) -> Value {
    let mut req = permission(json!(1));
    tool["toolCallId"] = json!("exec");
    req["params"]["toolCall"] = tool;
    req
}

#[test]
fn third_acp_hidden_locations_revoke_consent() {
    let paths = |path: &str| json!([{"path":"a"},{"path":path}]);
    assert_tool_revision(json!({"kind":"delete","rawInput":{"path":"a"},"locations":paths("/srv/sk-learn")}), json!({"locations":paths("/srv/sk-prod")}));
}

fn assert_tool_revision(tool: Value, change: Value) {
    let mut a = active();
    let mut req = review_request(tool.clone());
    let first = question(&frame(&mut a, req.clone())).id;
    req["id"] = json!(2);
    let second = question(&frame(&mut a, req)).id;
    command(&mut a, answer(first, "ok"));
    let patch = |mut v: Value| {
        v["sessionUpdate"] = json!("tool_call_update");
        v["toolCallId"] = json!("exec");
        v
    };
    let same = update(&mut a, patch(tool));
    assert!(same.withdrawn.is_empty() && same.lines.is_empty());
    let out = update(&mut a, patch(change));
    assert!(out.withdrawn.contains(&ReplyKey::Acp(json!(1))));
    assert!(out.events.iter().any(|e| matches!(e.event,AgentEvent::ApprovalResolved{id,resolution:ApprovalResolution::Withdrawn} if id==second)));
    assert!(command(&mut a, answer(second, "ok")).lines.is_empty());
}

#[test]
fn third_acp_hidden_text_rejects_reuse() {
    let text = |s: &str| json!([{"type":"content","content":{"type":"text","text":s}}]);
    assert_tool_revision(json!({"kind":"execute","rawInput":{"command":"make"},"content":text("Asks for password: first")}), json!({"content":text("Asks for password: second")}));
}

#[test]
fn third_acp_hidden_title_is_announced_and_compared() {
    let tool = json!({"kind":"delete","title":"Delete /srv/sk-learn","rawInput":{"path":"a"}});
    let out = frame(&mut active(), review_request(tool.clone()));
    assert_tool_revision(tool, json!({"title":"Delete /srv/sk-prod"}));
    assert!(!format!("{out:?}").contains("/srv/sk-learn"));
    let mut cmd = permission(json!(1));
    cmd["params"]["toolCall"]["title"] = json!("Run /srv/sk-learn");
    let out = frame(&mut active(), cmd);
    assert!(question(&out).reason.as_deref().is_some_and(|s| s.contains("hidden")));
}

#[test]
fn third_acp_full_state_includes_previous_diff() {
    let tool = json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"edit","title":"Edit","rawInput":{"path":"b.txt","mode":"0777"},"locations":[{"path":"c.txt"}],"content":[{"type":"diff","path":"a.txt","oldText":"old","newText":"new"},{"type":"content","content":{"type":"text","text":"Info"}}]});
    for fields in [json!({"title":"Edit"}), json!({"rawInput":{"path":"b.txt","mode":"0777"}}), json!({})] {
        let mut a = active();
        update(&mut a, tool.clone());
        let out = frame(&mut a, review_request(fields));
        let req = question(&out);
        assert!(matches!(&req.subject, ApprovalSubject::Edit{changes} if changes[0].path=="a.txt" && changes[0].diff.as_deref().unwrap().contains("+new")));
        let details = req.reason.as_deref().unwrap();
        assert!(["Edit", "b.txt", "0777", "c.txt", "Info"].iter().all(|s| details.contains(s)));
    }
}

#[test]
fn third_acp_previous_preview_never_becomes_a_result() {
    let mut a = active();
    let req = review_request(json!({"kind":"edit","title":"Edit","content":[{"type":"diff","path":"a","newText":"new"}]}));
    let first = question(&frame(&mut a, req)).id;
    let mut next = review_request(json!({"title":"Edit"}));
    next["id"] = json!(2);
    let out = frame(&mut a, next);
    assert!(matches!(&question(&out).subject,ApprovalSubject::Edit{changes} if changes[0].path=="a"));
    assert_eq!(command(&mut a, answer(first, "ok")).lines.len(), 1);
    let done = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"completed"}));
    assert!(done.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationFinished{result,..} if result.changes.is_empty())));
}

#[test]
fn third_acp_truncated_prior_diff_declines() {
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"edit","content":[{"type":"diff","path":"a","newText":"z".repeat(300<<10)}]}));
    let out = frame(&mut a, review_request(json!({"title":"Edit"})));
    assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
}

#[test]
fn third_acp_hidden_title_and_flags_are_not_targets() {
    for title in ["Delete /srv/sk-learn", "Delete"] {
        let out = frame(&mut active(), review_request(json!({"title":title,"kind":"delete","rawInput":{"recursive":true}})));
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    }
}

#[test]
fn third_acp_ambiguous_keys_do_not_identify_targets() {
    for key in ["source", "from", "to", "target", "targets", "destination"] {
        let req = review_request(json!({"kind":"delete","rawInput":{"recursive":true,(key):"user"},"locations":[{"path":"/srv/sk-learn"}]}));
        let out = frame(&mut active(), req);
        assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))), "{key}");
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    }
}

#[test]
fn third_acp_unknown_parts_are_disclosed_and_compared() {
    let parts = |s: &str| json!([{"type":"content","content":{"type":"resource","resource":{"text":s}}}]);
    let tool = json!({"title":"Shell","content":parts("rm -rf /w")});
    let out = frame(&mut active(), review_request(tool.clone()));
    let ApprovalSubject::Tool { input, .. } = &question(&out).subject else { panic!() };
    assert!(phrase::pick(input, false).contains("not shown") && phrase::pick(input, true).contains("не показана"));
    assert!(!input.contains("rm -rf"));
    assert_tool_revision(tool, json!({"content":parts("changed")}));
}

#[test]
fn third_acp_progress_title_only_is_harmless() {
    let mut a = active();
    let id = question(&frame(&mut a, permission(json!(1)))).id;
    let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"in_progress","title":"Still running"}));
    assert!(out.lines.is_empty());
    assert_eq!(wire(&command(&mut a, answer(id, "ok")))["result"]["outcome"]["optionId"], "ok");
}

#[test]
fn third_acp_progress_cannot_replace_the_action() {
    let tool = json!({"title":"Build","kind":"execute","rawInput":{"command":"make","cwd":"/work"}});
    for update in
        [json!({"title":"Another action"}), json!({"status":"in_progress","title":"Working","content":[{"type":"content","content":{"type":"text","text":"Changed"}}]}), json!({"status":"in_progress","title":"Working","rawInput":{"command":"make","cwd":"/other"}})]
    {
        assert_tool_revision(tool.clone(), update);
    }
}

#[test]
fn third_acp_digest_precedes_cleaning_and_diff_reduction() {
    let part = |s: &str| json!([{"type":"content","content":{"type":"text","text":s}}]);
    assert_tool_revision(json!({"title":"Test","content":part("x␞y")}), json!({"content":part("x\u{1e}y")}));
    let diff = |context: &str| json!([{"type":"diff","path":"a","oldText":format!("{context}\nold\n"),"newText":format!("{context}\nnew\n")}]);
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"edit","content":diff("first")}));
    let out = frame(&mut a, review_request(json!({})));
    let req = question(&out);
    assert!(matches!(&req.subject, ApprovalSubject::Edit{changes} if changes[0].diff.as_deref().unwrap().contains("+new")));
    command(&mut a, answer(req.id, "ok"));
    let patch = |s: &str| json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","content":diff(s)});
    assert!(update(&mut a, patch("first")).withdrawn.is_empty());
    assert!(update(&mut a, patch("second")).withdrawn.contains(&ReplyKey::Acp(json!(1))));
}

#[test]
fn third_acp_warnings_survive_partial_requests_and_clear_on_replacement() {
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"edit","title":"Edit","rawInput":{"path":"a"},"content":[{"type":"diff","path":"a","newText":"ok"},{"type":"custom"}]}));
    let out = frame(&mut a, review_request(json!({"title":"Edit"})));
    let req = question(&out);
    assert!(req.reason.as_deref().is_some_and(|s| s.contains("not shown")));
    command(&mut a, answer(req.id, "ok"));
    let changed = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","content":[]}));
    assert!(changed.withdrawn.contains(&ReplyKey::Acp(json!(1))));
    let mut next = review_request(json!({}));
    next["id"] = json!(2);
    let out = frame(&mut a, next);
    let req = question(&out);
    assert!(matches!(req.subject, ApprovalSubject::Tool { .. }));
    assert_eq!(req.reason.as_deref(), Some("Edit"));
}

fn profile_turn(agent: AcpAgent) -> AcpAdapter {
    let open: Value = serde_json::from_str(include_str!("../../fixtures/acp/fake-new.jsonl").lines().nth(1).unwrap()).unwrap();
    let (mut a, _) = ready(agent, open["result"].clone());
    let sent = command(&mut a, send(Some("ollama/test")));
    a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
    a
}

#[test]
fn fourth_acp_ordinary_requests_show_cards_for_every_profile() {
    let cases = [
        json!({"title":"MCP · list","kind":"other","rawInput":{},"locations":[]}),
        json!({"title":"MCP · publish","kind":"other","rawInput":{"private":true}}),
        json!({"title":"MCP · query","kind":"other","rawInput":{"filters":[{"owner":"user"}]},"_meta":{"provenance":"mcp","serverId":"notes"}}),
        json!({"title":"Run","kind":"execute","rawInput":{"code":"print(1)"}}),
        json!({"title":"Fetch","kind":"fetch","rawInput":{"prompt":"Read https://example.test/"}}),
        json!({"title":"Move","kind":"move","rawInput":{"source":"a.txt","destination":"b.txt"}}),
        json!({"title":"Edit","kind":"edit","rawInput":{"notebook_path":"a.ipynb","cell_number":1}}),
        json!({"title":"Build","kind":"execute","rawInput":{"command":"make","directory":"build"}}),
        json!({"title":"Read","kind":"read","rawInput":{"filePath":"file.rs"}}),
        json!({"title":"Delete","kind":"delete","locations":[{"path":"file.rs"}]}),
        json!({"title":"Search","kind":"search","rawInput":{"ignoreCase":true}}),
        json!({"title":"Review","_meta":{"effect_kind":"skill","skill_name":"review"}}),
        json!({"title":"Write","kind":"edit","content":[{"type":"diff","path":"file.rs","newText":"ok"}]}),
        json!({"title":"task-master-ai_get_tasks","kind":"other","rawInput":{},"locations":[]}),
        json!({"title":"get_tasks (task-master-ai MCP Server)","kind":"other","rawInput":{"status":"open"}}),
        json!({"title":"browser_get_cookies","kind":"other","rawInput":{"limit":5}}),
        json!({"title":"Folder","kind":"execute","rawInput":{"command":"make","cwd":"/work/task-manager"}}),
        json!({"title":"Arguments","kind":"other","rawInput":{"server":"task-master-ai"}}),
    ];
    let mut declined = vec![];
    for &agent in AcpAgent::ALL {
        for tool in &cases {
            let out = frame(&mut profile_turn(agent), review_request(tool.clone()));
            if !out.lines.is_empty() || !out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))) {
                declined.push((agent, &tool["title"]));
            }
        }
    }
    assert!(declined.is_empty(), "{declined:?}");
}

#[test]
fn fourth_acp_flags_alone_still_decline_targeted_actions() {
    for kind in ["read", "edit", "delete", "execute", "fetch"] {
        let out = frame(&mut active(), review_request(json!({"kind":kind,"title":"Tool","rawInput":{"force":true}})));
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    }
}

#[test]
fn fourth_acp_empty_mcp_input_is_explicit() {
    let out = frame(&mut profile_turn(AcpAgent::OpenCode), review_request(json!({"title":"MCP · list","kind":"other","locations":[],"rawInput":{}})));
    let ApprovalSubject::Tool { input, .. } = &question(&out).subject else { panic!() };
    assert!(phrase::pick(input, false).contains("no parameters") && phrase::pick(input, true).contains("не передал параметр"));
}

#[test]
fn fourth_acp_empty_mcp_request_includes_prior_arguments() {
    let mut a = profile_turn(AcpAgent::OpenCode);
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"other","title":"MCP · list","rawInput":{"repo":"project","limit":5}}));
    for id in 1..=2 {
        let mut req = review_request(json!({"kind":"other","title":"MCP · list","locations":[],"rawInput":{}}));
        req["id"] = json!(id);
        let out = frame(&mut a, req);
        assert!(matches!(&question(&out).subject, ApprovalSubject::Tool {input,..} if input.contains("project") && input.contains("limit")));
    }
    let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","rawInput":{"repo":"other"}}));
    assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. })).count(), 2);
    let mut next = review_request(json!({"kind":"other","rawInput":{}}));
    next["id"] = json!(3);
    let out = frame(&mut a, next);
    assert!(matches!(&question(&out).subject, ApprovalSubject::Tool {input,..} if input.contains("other") && !input.contains("project")));
}

#[test]
fn fourth_acp_empty_mcp_request_cannot_hide_incomplete_input() {
    let mut a = profile_turn(AcpAgent::OpenCode);
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"other","rawInput":{"data":"x".repeat(65536)}}));
    let out = frame(&mut a, review_request(json!({"kind":"other","rawInput":{},"locations":[]})));
    assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
}

#[test]
fn fourth_acp_same_command_keeps_workdir() {
    for (raw, expected) in [(json!({"command":"make"}), "/srv/build"), (json!({"command":"make","cwd":"/srv/other"}), "/srv/other"), (json!({"command":"make clean"}), "C:/work tree")] {
        let mut a = profile_turn(AcpAgent::OpenCode);
        update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"execute","rawInput":{"command":"make","workdir":"/srv/build"}}));
        let out = frame(&mut a, review_request(json!({"title":"Build","kind":"execute","rawInput":raw})));
        assert!(matches!(&question(&out).subject, ApprovalSubject::Command {cwd,..} if cwd.as_deref()==Some(expected)), "{raw} {:?}", question(&out));
    }
}

#[test]
fn fourth_acp_text_replaces_card_content_but_preserves_result_diff() {
    for intermediate in [false, true] {
        let mut a = active();
        update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"edit","title":"Edit","content":[{"type":"diff","path":"a.txt","newText":"new"}]}));
        if intermediate {
            update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","content":[{"type":"content","content":{"type":"text","text":"Writing"}}]}));
            let out = frame(&mut a, review_request(json!({"title":"Edit"})));
            assert!(matches!(&question(&out).subject, ApprovalSubject::Tool {input,..} if input=="Writing"));
        }
        let done = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"completed","content":[{"type":"content","content":{"type":"text","text":"Done"}}]}));
        let AgentEvent::OperationFinished { result, .. } = &done.events.last().unwrap().event else { panic!() };
        assert_eq!(result.output.as_deref(), Some("Done"));
        assert_eq!(result.changes.len(), 1);
        assert_eq!(result.changes[0].path, "a.txt");
        assert!(result.changes[0].diff.as_deref().unwrap().contains("+new"));
    }
}

#[test]
fn fourth_acp_empty_arrays_match_absent_fields() {
    for field in ["locations", "content"] {
        let mut a = active();
        let first = question(&frame(&mut a, permission(json!(1)))).id;
        let second = question(&frame(&mut a, permission(json!(2)))).id;
        command(&mut a, answer(first, "ok"));
        let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec",(field):[]}));
        assert!(out.withdrawn.is_empty() && out.lines.is_empty(), "{field}");
        assert_eq!(wire(&command(&mut a, answer(second, "ok")))["result"]["outcome"]["optionId"], "ok");
    }
    assert_tool_revision(json!({"kind":"read","locations":[{"path":"a"}]}), json!({"locations":[]}));
}

#[test]
fn fourth_acp_long_and_multiline_titles_are_visible() {
    for title in ["Search\nworkspace".to_owned(), "я".repeat(1500)] {
        let out = frame(&mut active(), review_request(json!({"kind":"search","title":title,"rawInput":{"pattern":"TODO"}})));
        assert_eq!(question(&out).reason.as_deref(), Some(title.as_str()));
    }
}

#[test]
fn followup_acp_source_title_protects_every_profile() {
    for &agent in AcpAgent::ALL {
        let mut a = profile_turn(agent);
        let meta = json!({"effect_kind":"skill","skill_name":"deploy"});
        let mut req = review_request(json!({"title":"make clean","_meta":meta}));
        let out = frame(&mut a, req.clone());
        assert!(matches!(&question(&out).subject, ApprovalSubject::Tool{input,..} if input=="make clean"));
        let first = question(&out).id;
        req["id"] = json!(2);
        let pending = question(&frame(&mut a, req)).id;
        command(&mut a, answer(first, "ok"));
        let mut patch = json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","title":"make clean","_meta":meta});
        assert!(update(&mut a, patch.clone()).withdrawn.is_empty());
        patch["title"] = json!("rm -rf /srv");
        let out = update(&mut a, patch);
        assert!(out.withdrawn.contains(&ReplyKey::Acp(json!(1))), "{agent:?}");
        assert!(out.events.iter().any(|e| matches!(e.event,AgentEvent::ApprovalResolved{id,resolution:ApprovalResolution::Withdrawn} if id==pending)));
        assert!(command(&mut a, answer(pending, "ok")).lines.is_empty());
    }
}

fn many_targets() -> Value {
    json!((0..40).map(|i| json!({"path":format!("f{i}.txt")})).collect::<Vec<_>>())
}

#[test]
fn followup_acp_prior_targets_are_complete() {
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"delete","locations":many_targets()}));
    let out = frame(&mut a, review_request(json!({"rawInput":{"recursive":true}})));
    let ApprovalSubject::Tool { input, .. } = &question(&out).subject else { panic!() };
    for i in 0..40 {
        assert!(input.lines().any(|path| path == format!("f{i}.txt")), "{i}");
    }
}

#[test]
fn followup_acp_flags_cannot_authorize_missing_targets() {
    for raw in [json!({}), json!({"recursive":true}), json!({"path":"  "}), json!({"paths":[]}), json!({"description":"Delete","force":true})] {
        for kind in ["delete", "edit", "move"] {
            let req = review_request(json!({"kind":kind,"rawInput":raw,"locations":[{"path":"a"},{"path":"/srv/sk-learn"}]}));
            let out = frame(&mut active(), req);
            assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))), "{kind} {raw}");
            assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
        }
    }
}

#[test]
fn followup_acp_explicit_target_counts_hidden_paths() {
    for (kind, raw) in [("read", json!({"path":"a"})), ("execute", json!({"command":"make"})), ("fetch", json!({"url":"https://example.test/"}))] {
        let req = review_request(json!({"kind":kind,"rawInput":raw,"locations":[{"path":"a"},{"path":"/srv/sk-learn"},{"path":"x".repeat(8193)}]}));
        let out = frame(&mut active(), req);
        let shown = match &question(&out).subject {
            ApprovalSubject::Tool { input, .. } => input.clone(),
            ApprovalSubject::Command { extra, .. } => extra.join("\n"),
            _ => panic!(),
        };
        assert!(phrase::pick(&shown, false).contains("hidden: 2") && phrase::pick(&shown, true).contains("Скрыто путей инструмента: 2"));
        assert!(!shown.contains("sk-learn"));
    }
}

#[test]
fn followup_acp_replacing_input_resets_directory() {
    for raw in [json!({"command":"make clean"}), json!({"command":"make clean","directory":""}), Value::Null] {
        let mut a = active();
        update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","kind":"execute","rawInput":{"command":"make","cwd":"/a"}}));
        let out = frame(&mut a, review_request(json!({"title":"Build","rawInput":raw})));
        let ApprovalSubject::Command { cwd, .. } = &question(&out).subject else { panic!() };
        assert_eq!(cwd.as_deref(), Some(if raw.is_null() { "/a" } else { "C:/work tree" }));
    }
}

#[test]
fn followup_acp_null_content_keeps_consent() {
    let mut a = active();
    let req = review_request(json!({"title":"Shell","content":[{"type":"content","content":{"type":"text","text":"make"}}]}));
    let id = question(&frame(&mut a, req)).id;
    let out = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","content":null}));
    assert!(out.lines.is_empty());
    assert_eq!(wire(&command(&mut a, answer(id, "ok")))["result"]["outcome"]["optionId"], "ok");
}

#[test]
fn followup_acp_repeated_targets_keep_consent() {
    let mut a = active();
    let mut patch = json!({"sessionUpdate":"tool_call","toolCallId":"exec","locations":many_targets()});
    update(&mut a, patch.clone());
    let id = question(&frame(&mut a, review_request(json!({"rawInput":{"path":"a"}})))).id;
    command(&mut a, answer(id, "ok"));
    patch["sessionUpdate"] = json!("tool_call_update");
    assert!(update(&mut a, patch.clone()).withdrawn.is_empty());
    patch["locations"][39]["path"] = json!("new.txt");
    assert!(update(&mut a, patch).withdrawn.contains(&ReplyKey::Acp(json!(1))));
}

#[test]
fn followup_acp_sensitive_explanation_is_hidden() {
    let req = review_request(json!({"kind":"execute","rawInput":{"command":"make"},"content":[{"type":"content","content":{"type":"text","text":"Asks for password: on first run"}}]}));
    let out = frame(&mut active(), req);
    let ApprovalSubject::Command { command, extra, .. } = &question(&out).subject else { panic!() };
    assert_eq!(command, "make");
    assert!(extra.iter().any(|s| s.contains("hidden") && !s.contains("password")));
}

#[test]
fn followup_acp_oversize_uses_one_time_denial() {
    let req = review_request(json!({"kind":"edit","content":[{"type":"diff","path":"a","newText":"x".repeat(256<<10)}]}));
    let out = frame(&mut active(), req);
    assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::Notice { severity: Severity::Warning, .. })));
}

#[test]
fn followup_acp_prior_text_is_shown_and_protected() {
    let mut a = active();
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"exec","title":"Shell","content":[{"type":"content","content":{"type":"text","text":"rm -rf /w"}}]}));
    let out = frame(&mut a, review_request(json!({"title":"Shell"})));
    let request = question(&out);
    assert!(matches!(&request.subject, ApprovalSubject::Tool{input,..} if input.contains("rm -rf /w")));
    command(&mut a, answer(request.id, "ok"));
    let changed = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","content":[]}));
    assert!(changed.withdrawn.contains(&ReplyKey::Acp(json!(1))));
}

#[test]
fn followup_acp_edit_discloses_raw_input() {
    let req = review_request(json!({"title":"Edit","kind":"edit","rawInput":{"path":"b.txt","mode":"0777"},"content":[{"type":"diff","path":"a.txt","newText":"ok"}]}));
    let out = frame(&mut active(), req);
    let request = question(&out);
    assert!(matches!(&request.subject,ApprovalSubject::Edit{changes} if changes[0].path=="a.txt"));
    assert!(request.reason.as_deref().is_some_and(|s| s.contains("b.txt") && s.contains("0777")));
}

#[test]
fn review_acp_complete_requests_survive_location_limits() {
    let paths = ["/home/u/task-manager/src/a.rs", "/home/u/app/src/password_reset.rs", "/home/u/app/cookies.ts"];
    let many: Vec<_> = (0..33).map(|i| json!({"path":format!("f{i}")})).collect();
    let diffs: Vec<_> = many.iter().map(|loc| json!({"type":"diff","path":loc["path"],"newText":"ok"})).collect();
    let mut cases = vec![
        json!({"kind":"execute","rawInput":{"command":"make"},"locations":[{"path":"/home/u/task-manager"}]}),
        json!({"kind":"read","rawInput":{"path":"src/a.rs"},"locations":[{"path":paths[0]}]}),
        json!({"kind":"edit","content":diffs,"locations":many}),
        json!({"kind":"search","rawInput":{"pattern":"TODO"},"locations":many}),
        json!({"kind":"delete","locations":[{"path":"x".repeat(513)}]}),
    ];
    cases.extend(paths.map(|path| json!({"kind":"edit","content":[{"type":"diff","path":path,"newText":"ok"}],"locations":[{"path":path}]})));
    let mut refused = vec![];
    for (i, tool) in cases.into_iter().enumerate() {
        let out = frame(&mut active(), review_request(tool));
        if !out.lines.is_empty() {
            refused.push(i);
            continue;
        }
        match &question(&out).subject {
            ApprovalSubject::Edit { changes } => assert_eq!(changes.len(), if i == 2 { 33 } else { 1 }),
            ApprovalSubject::Command { extra, .. } => assert!(extra.iter().any(|e| e == "/home/u/task-manager")),
            ApprovalSubject::Tool { input, .. } if i == 1 => assert!(input.contains(paths[0])),
            ApprovalSubject::Tool { input, .. } if i == 3 => assert!(input.contains("TODO") && input.contains("f32")),
            ApprovalSubject::Tool { input, .. } => assert_eq!(input.len(), 513),
            _ => panic!(),
        }
    }
    assert!(refused.is_empty(), "refused cases {refused:?}");
}

#[test]
fn review_acp_consent_tracks_targets_beyond_operation_preview() {
    let paths: Vec<_> = (0..33).map(|i| json!({"path":format!("f{i}")})).collect();
    for remove in [false, true] {
        let mut a = active();
        let req = review_request(json!({"kind":"search","rawInput":{"pattern":"TODO"},"locations":paths}));
        let first = question(&frame(&mut a, req)).id;
        command(&mut a, answer(first, "ok"));
        let mut patch = json!({"sessionUpdate":"tool_call_update","toolCallId":"exec","locations":paths});
        assert!(update(&mut a, patch.clone()).withdrawn.is_empty());
        if remove {
            patch["locations"].as_array_mut().unwrap().pop();
        } else {
            patch["locations"][32]["path"] = json!("other");
        }
        assert!(update(&mut a, patch).withdrawn.contains(&ReplyKey::Acp(json!(1))));
    }
}

#[test]
fn review_acp_corrected_fields_restore_approval() {
    for mut start in [json!({"rawInput":{"command":"make","description":"run task-list check"}}), json!({"rawInput":{"command":"make\u{1e}"}}), json!({"locations":[{"path":"bad\u{1f}"}]})] {
        let mut a = active();
        start["toolCallId"] = json!("exec");
        start["sessionUpdate"] = json!("tool_call");
        start["kind"] = json!("execute");
        update(&mut a, start);
        let req = review_request(json!({"rawInput":{"command":"make"},"locations":[{"path":"src"}]}));
        let out = frame(&mut a, req);
        assert!(matches!(&question(&out).subject,ApprovalSubject::Command { command,.. } if command=="make"));
    }
}

fn reviewed_directory(mut raw: Value) -> Option<String> {
    raw["command"] = json!("make");
    let out = frame(&mut active(), review_request(json!({"kind":"execute","rawInput":raw})));
    let ApprovalSubject::Command { cwd, .. } = &question(&out).subject else { panic!() };
    cwd.clone()
}

#[test]
fn review_acp_empty_and_equivalent_directories() {
    for (raw, expected) in [(json!({"directory":""}), "C:/work tree"), (json!({"cwd":"/a","directory":"/a/"}), "/a"), (json!({"cwd":"C:\\tmp","workdir":"C:\\tmp\\"}), "C:\\tmp"), (json!({"cwd":"","directory":"/a"}), "/a")] {
        assert_eq!(reviewed_directory(raw).as_deref(), Some(expected));
    }
}

#[test]
fn review_acp_preserves_unexpanded_directories() {
    for path in ["~/x", "$HOME/x", "%USERPROFILE%\\x"] {
        assert_eq!(reviewed_directory(json!({"workdir":path})).as_deref(), Some(path));
    }
}

#[test]
fn review_acp_completed_output_and_diff_are_lossless() {
    let mut a = active();
    let stdout = "x".repeat(300 << 10);
    let stderr = "error: final failure";
    let diff = json!({"type":"diff","path":"new.txt","newText":"ok"});
    let mut shot = json!({"sessionUpdate":"tool_call","toolCallId":"log","rawOutput":{"stdout":stdout,"stderr":stderr},"content":[diff],"status":"in_progress"});
    let progress = update(&mut a, shot.clone());
    assert!(progress.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationOutput{chunk,..} if chunk.contains("truncated"))));
    shot["status"] = json!("completed");
    let done = update(&mut a, shot);
    let AgentEvent::OperationFinished { result, .. } = &done.events.last().unwrap().event else { panic!() };
    assert!(result.output.as_deref().is_some_and(|s| s.len() == stdout.len() + stderr.len() && s.ends_with(stderr)));
    assert_eq!(result.streams.as_ref().unwrap().stderr_start, stdout.len() as u64);
    assert!(result.changes[0].diff.as_deref().unwrap().contains("+ok"));
    assert!(!progress.events.iter().any(|r| matches!(r.event, AgentEvent::Notice { .. })));
    let done = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"edit","status":"completed","content":[{"type":"diff","path":"other.txt","newText":stdout}]}));
    assert!(matches!(&done.events.last().unwrap().event,AgentEvent::OperationFinished{result,..} if result.changes[0].diff.as_ref().unwrap().len()>300<<10));
}

#[test]
fn review_acp_large_diff_warns_once_per_tool() {
    let mut a = active();
    let shot = json!({"sessionUpdate":"tool_call","toolCallId":"edit","content":[{"type":"diff","path":"new.txt","newText":"a".repeat(300<<10)}],"status":"pending"});
    let notices: usize = (0..50).map(|_| update(&mut a, shot.clone()).events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { .. })).count()).sum();
    assert_eq!(notices, 1);
    let mut other = shot;
    other["toolCallId"] = json!("other");
    assert!(update(&mut a, other).events.iter().any(|r| matches!(r.event, AgentEvent::Notice { .. })));
}

#[test]
fn review_acp_changed_subject_withdraws_active_and_queued_replies() {
    let text = |s: &str| json!([{"type":"content","content":{"type":"text","text":s}}]);
    for (tool, mut change) in [
        (json!({"title":"make clean"}), json!({"title":"rm -rf /srv"})),
        (json!({"title":"make clean"}), json!({"title":""})),
        (json!({"title":"Shell","content":text("make clean")}), json!({"content":text("rm -rf /srv")})),
        (json!({"title":"Shell","rawInput":{"command":"make"},"kind":"execute","content":text("Build")}), json!({"content":[]})),
    ] {
        let mut a = active();
        let mut req = review_request(tool);
        let first = question(&frame(&mut a, req.clone())).id;
        req["id"] = json!(2);
        let pending = question(&frame(&mut a, req)).id;
        command(&mut a, answer(first, "ok"));
        change["sessionUpdate"] = json!("tool_call_update");
        change["toolCallId"] = json!("exec");
        let out = update(&mut a, change);
        assert!(out.withdrawn.contains(&ReplyKey::Acp(json!(1))));
        assert!(out.events.iter().any(|r| matches!(r.event,AgentEvent::ApprovalResolved{id,resolution:ApprovalResolution::Withdrawn} if id==pending)));
        assert!(command(&mut a, answer(pending, "ok")).lines.is_empty());
    }
}

#[test]
fn review_acp_tool_input_includes_all_targets() {
    let req = review_request(json!({"kind":"delete","title":"Delete","rawInput":{"recursive":true},"locations":[{"path":"a.txt"},{"path":"b.txt"}]}));
    let out = frame(&mut active(), req);
    assert!(matches!(&question(&out).subject, ApprovalSubject::Tool {input,..} if input.contains("recursive") && input.contains("a.txt") && input.contains("b.txt")));
    let req = review_request(json!({"kind":"read","rawInput":{"path":"a.txt"},"locations":[{"path":"password=synthetic"}]}));
    let out = frame(&mut active(), req);
    assert!(matches!(&question(&out).subject, ApprovalSubject::Tool {input,..} if input.contains("a.txt") && input.contains("hidden") && !input.contains("synthetic")));
}

#[test]
fn review_acp_text_content_is_visible() {
    for mut tool in [json!({"title":"Shell"}), json!({"kind":"execute","rawInput":{"command":"make"}}), json!({"kind":"edit"})] {
        tool["content"] = json!([{"type":"content","content":{"type":"text","text":"rm -rf /w"}}]);
        if tool["kind"] == "edit" {
            tool["content"].as_array_mut().unwrap().push(json!({"type":"diff","path":"f","newText":"ok"}));
        }
        let out = frame(&mut active(), review_request(tool));
        let request = question(&out);
        let shown = match &request.subject {
            ApprovalSubject::Tool { input, .. } => input.contains("rm -rf /w"),
            ApprovalSubject::Command { extra, .. } => extra.iter().any(|s| s.contains("rm -rf /w")),
            ApprovalSubject::Edit { .. } => request.reason.as_deref().is_some_and(|s| s.contains("rm -rf /w")),
            _ => false,
        };
        assert!(shown);
    }
}

#[test]
fn review_acp_unsafe_request_selects_reject_once_and_warns() {
    let mut req = permission(json!(1));
    req["params"]["toolCall"]["title"] = json!("bad\u{1f}title");
    let out = frame(&mut active(), req);
    assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::Notice { severity: Severity::Warning, .. })));
}

#[test]
fn review_acp_unusable_persistent_denial_does_not_hide_safe_options() {
    let mut req = permission(json!(1));
    req["params"]["options"].as_array_mut().unwrap().push(json!({"optionId":"never","kind":"reject_always","name":"Never allow sk-runner"}));
    let out = frame(&mut active(), req);
    assert_eq!(question(&out).options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["ok", "no"]);
}

#[test]
fn incomplete_locations_decline_and_revoke_earlier_consent() {
    let mut paths: Vec<_> = (0..32).map(|i| json!({"path":format!("f{i}")})).collect();
    let mut a = active();
    let mut req = permission(json!(1));
    req["params"]["toolCall"] = json!({"kind":"delete","toolCallId":"delete","title":"Remove","locations":paths});
    let out = frame(&mut a, req.clone());
    let request = question(&out);
    assert!(matches!(&request.subject, ApprovalSubject::Tool { input,.. } if input.lines().count()==32));
    command(&mut a, answer(request.id, "ok"));
    paths.push(json!({"path":"f32"}));
    let revoke = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"delete","locations":paths}));
    assert!(revoke.withdrawn.contains(&ReplyKey::Acp(json!(1))));
    for locations in [json!(paths), json!([{"path":"short"},{"path":"x".repeat(8193)}]), json!([{"path":"short"},{"path":"password=synthetic"}])] {
        req["params"]["toolCall"]["locations"] = locations;
        let out = frame(&mut active(), req.clone());
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no");
        assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))));
    }
}
#[test]
fn persistent_denial_requires_an_explicit_choice() {
    for once in [false, true] {
        let mut a = active();
        let mut req = permission(json!(1));
        let options = req["params"]["options"].as_array_mut().unwrap();
        if !once {
            options.pop();
        }
        options.push(json!({"optionId":"never","kind":"reject_always","name":"Block this action"}));
        let out = frame(&mut a, req.clone());
        let approval = question(&out);
        assert!(approval.options.iter().any(|o| o.kind == ApprovalChoice::DenyAlways && o.detail.as_deref() == Some("Block this action")));
        assert!(!approval.options.iter().any(|o| o.id == "forever"));
        let reply = command(&mut a, answer(approval.id, "never"));
        assert_eq!(wire(&reply)["result"]["outcome"]["optionId"], "never");
        assert!(matches!(reply.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Denied, .. }));
        req["params"]["toolCall"] = json!({"toolCallId":"unknown"});
        let decline = wire(&frame(&mut active(), req));
        assert_eq!(decline["result"]["outcome"], if once { json!({"outcome":"selected","optionId":"no"}) } else { json!({"outcome":"cancelled"}) });
    }
}

#[test]
fn optional_fields_are_disclosed_and_booleans_round_trip() {
    for required in [true, false] {
        let mut a = active();
        let mut schema = json!({"type":"object","properties":{"confirm":{"type":"boolean","default":true},"notes":{"type":"string","default":"sample"}}});
        if required {
            schema["required"] = json!(["confirm"]);
        }
        let out = frame(&mut a, json!({"method":"elicitation/create","id":9,"params":{"sessionId":"chat","mode":"form","message":"Proceed?","requestedSchema":schema}}));
        let request = question(&out);
        let ApprovalSubject::Questions(items) = &request.subject else { panic!() };
        assert!(items[0].text.contains("notes") && items[0].text.contains("sample"));
        assert_eq!(items[0].choices.len(), if required { 2 } else { 1 });
        let submit = |s: &str| AgentCommand::ResolveApproval { id: request.id, option: "accept".into(), answers: Answers([(items[0].id.clone(), vec![s.into()])].into()), note: None };
        assert!(command(&mut a, submit("unlisted")).lines.is_empty());
        let choice = if required { "false" } else { &items[0].choices[0].label };
        let response = wire(&command(&mut a, submit(choice)));
        assert_eq!(response["result"]["content"], if required { json!({"confirm":false}) } else { json!({}) });
    }
    let mut a = active();
    let out =
        frame(&mut a, json!({"method":"elicitation/create","id":10,"params":{"sessionId":"chat","mode":"form","message":"Proceed?","requestedSchema":{"type":"object","required":["x"],"properties":{"x":{"type":"string","enum":["yes","no"]},"y":{"type":"string"}}}}}));
    assert!(matches!(&question(&out).subject, ApprovalSubject::Questions(q) if phrase::pick(&q[0].text,false).contains("Optional fields not shown: y")));
}

#[test]
fn long_sessions_evict_old_ids_without_reusing_approval_serials() {
    let mut a = active();
    for i in 1..=5000 {
        if i > 1 && i % 100 == 1 {
            result_frame(&mut a);
            assert_eq!(wire(&command(&mut a, send(None)))["method"], "session/prompt");
        }
        let tool = format!("t{i}");
        let mut req = permission(json!(i));
        req["params"]["toolCall"]["toolCallId"] = json!(tool);
        let request = frame(&mut a, req.clone());
        let id = question(&request).id;
        assert_eq!(id, ApprovalId { connection: LINK, serial: i });
        assert_eq!(wire(&command(&mut a, answer(id, "ok")))["result"]["outcome"]["optionId"], "ok");
        let done = json!({"sessionUpdate":"tool_call","title":"Done","toolCallId":tool,"status":"completed"});
        let out = update(&mut a, done.clone());
        assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::OperationFinished { .. })));
        if i == 5000 {
            assert!(update(&mut a, done).events.is_empty());
            assert!(frame(&mut a, req).events.is_empty());
        }
    }
    assert_eq!(a.completed_tools.keys.len(), 4096);
    assert!(!a.completed_tools.keys.contains("t1"));
    assert!(matches!(result_frame(&mut a).events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. }));
    assert!(!a.closed);
}

#[test]
fn disconnected_streams_are_terminal_and_separate_from_other_connections() {
    let mut a = active();
    let mut b = active();
    let out = frame(&mut a, json!({"method":"session/update","params":{"sessionId":"foreign","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ignored"}}}}));
    assert!(out.events.is_empty());
    let mut failed = Outbox::default();
    a.line(1, br#"{"broken":"#, &mut failed);
    assert!(matches!(&failed.events.last().unwrap().event, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. }));
    assert!(command(&mut a, send(None)).lines.is_empty());
    assert!(!b.is_idle());
    let mut exited = Outbox::default();
    b.exited(Some(2), "Bearer sensitive-value", &mut exited);
    assert!(!format!("{exited:?}").contains("sensitive-value"));
    assert_eq!(exited.events.len(), 1);
    assert!(matches!(&exited.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, resumable: true, .. }));
}

#[test]
fn early_and_idle_context_stays_with_its_own_session() {
    for (id, accepted) in [("chat", true), ("other", false)] {
        let mut a = AcpAdapter::new(AcpAgent::Vibe, LINK, SID, spec());
        initialize(&mut a, json!({}));
        let usage = json!({"sessionUpdate":"usage_update","used":233,"size":4096,"cost":{"amount":2.35,"currency":"USD"}});
        assert!(update(&mut a, usage.clone()).events.is_empty());
        let opened = result(&mut a, json!({"sessionId":id}));
        assert_eq!(opened.events.iter().any(|e| matches!(e.event, AgentEvent::Context(ContextUsage { used_tokens: 233, window_tokens: Some(4096) }))), accepted);
        assert_eq!(update(&mut a, usage).events.len(), usize::from(accepted));
        assert!(a.is_idle());
    }
}

#[test]
fn minimax_reports_incomplete_counters_without_inventing_cost() {
    let mut a = running(AcpAgent::MiniMax);
    let events = result(&mut a, json!({"stopReason":"end_turn","usage":{"totalTokens":15,"inputTokens":7,"outputTokens":6,"cachedReadTokens":2,"thoughtTokens":1},"_meta":{"minimax-code/turn":{"usageIncomplete":true}}}));
    assert!(matches!(&events.events[0].event, AgentEvent::TurnUsage { usage,.. } if usage.partial && usage.total==Some(15) && usage.cached_input==Some(2) && usage.reasoning==Some(1) && usage.api_list_usd_micros.is_none()));
}

#[test]
fn qwen_routes_nested_permissions_and_summaries_only_to_their_live_parent() {
    let mut a = active();
    let meta = json!({"parentToolCallId":"task-1","subagentType":"explorer","agent":{"kind":"subagent"}});
    let text = json!({"sessionUpdate":"agent_message_chunk","_meta":meta,"content":{"type":"text","text":"child"}});
    assert!(update(&mut a, text.clone()).events.is_empty());
    update(&mut a, json!({"sessionUpdate":"tool_call","kind":"other","title":"Review","toolCallId":"task-1","_meta":{"toolName":"agent","provenance":"builtin"}}));
    let routed = update(&mut a, text.clone());
    let AgentEvent::WorkerUpserted(child) = &routed.events[0].event else { panic!() };
    let scope = Scope::Worker(child.id.clone());
    assert_eq!(child.role.as_deref(), Some("explorer"));
    assert!(routed.events.iter().skip(1).all(|e| e.scope == scope));
    assert!(update(&mut a, json!({"sessionUpdate":"available_commands_update","_meta":meta,"availableCommands":[{"name":"review"}]})).events.is_empty());
    assert!(!a.supports_slash("review"));
    assert!(update(&mut a, json!({"sessionUpdate":"usage_update","_meta":meta,"used":100,"size":1000})).events.is_empty());
    update(&mut a, json!({"sessionUpdate":"tool_call","kind":"execute","title":"Run tests","toolCallId":"exec","_meta":meta}));
    let p = frame(&mut a, permission(json!(19)));
    assert!(p.events.iter().all(|e| e.scope == scope));
    let id = question(&p).id;
    let end = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"task-1","status":"failed","_meta":{"wasCancelled":true,"durationMs":420}}));
    assert!(end.events.iter().any(|e| matches!(&e.event, AgentEvent::WorkerUpserted(w) if w.id == child.id && w.status == WorkerStatus::Stopped)));
    assert!(end.events.iter().any(|e| matches!(&e.event, AgentEvent::OperationFinished { result,.. } if result.duration_ms == Some(420) && result.status == OperationStatus::Cancelled)));
    assert!(command(&mut a, answer(id, "ok")).lines.is_empty());
    assert!(update(&mut a, text).events.is_empty());
    assert!(!result_frame(&mut a).events.iter().any(|e| matches!(e.event, AgentEvent::WorkerUpserted(_))));
}

#[test]
fn vibe_exposes_delegated_result_and_appends_shell_deltas() {
    let mut a = running(AcpAgent::Vibe);
    let meta = json!({"agent":"search","child_session_id":"sid","effect_kind":"subagent","response":"found"});
    let events = update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"delegate","status":"completed","_meta":meta,"kind":"think","title":"Find"}));
    assert!(events.events.iter().any(|e| matches!(&e.event, AgentEvent::TextFinished{text,..} if &**text=="found" && matches!(e.scope, Scope::Worker(_)))));
    assert!(events.events.iter().any(|e| matches!(&e.event, AgentEvent::WorkerUpserted(w) if w.status == WorkerStatus::Completed)));
    update(&mut a, json!({"sessionUpdate":"tool_call","toolCallId":"bash","kind":"execute","title":"Build","_meta":{"effect_kind":"shell"}}));
    for part in ["o", "k"] {
        let delta = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"bash","content":[{"type":"content","content":{"type":"text","text":part}}],"_meta":{"effect_kind":"shell"}}));
        assert!(matches!(&delta.events[0].event, AgentEvent::OperationOutput {chunk,..} if &**chunk==part));
    }
    let done = update(&mut a, json!({"sessionUpdate":"tool_call_update","toolCallId":"bash","status":"completed","rawOutput":{"stdout":"ok","stderr":"!"},"_meta":{"effect_kind":"shell"}}));
    assert!(matches!(&done.events[0].event, AgentEvent::OperationFinished {result,..} if result.output.as_deref()==Some("ok!") && result.streams == Some(CommandStreams { stdout_end:2,stderr_start:2 })));
}

#[test]
fn open_code_attachments_are_escaped_and_target_bound() {
    let (mut a, _) = ready(AcpAgent::OpenCode, config("vllm/qwen"));
    let attach = |target| AgentCommand::Send {
        message: "1".into(),
        text: "read".into(),
        attachments: vec![Attachment { source: TargetPath { target, path: "C:\\a b#1.txt".into() }, media_type: "text/plain".into(), image: false }],
        settings: ProviderSettings { model: Some("vllm/qwen".into()), ..Default::default() },
    };
    assert!(command(&mut a, attach(Target::wsl("id", "linux", "user"))).lines.is_empty());
    let out = command(&mut a, attach(Target::Local));
    assert_eq!(wire(&out)["params"]["prompt"][1]["uri"], "file:///C:/a%20b%231.txt");
}

fn slash(connection: ConnectionId, text: &str, model: Option<&str>) -> AgentCommand {
    AgentCommand::ConfirmedSlash { connection, message: NativeId::unique(), text: text.into(), settings: ProviderSettings { model: model.map(str::to_owned), ..Default::default() } }
}

#[test]
fn acp_slash_needs_current_parent_catalog_and_reviewed_connection() {
    let (mut a, _) = ready(AcpAgent::Qwen, json!({}));
    let catalog = json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"login"},{"name":"compact"},{"name":"exit"},{"name":"review"},{"name":"review"},{"name":"web\n"}]});
    frame(&mut a, json!({"method":"session/update","params":{"sessionId":"unrelated","update":catalog}}));
    assert!(!a.supports_slash("review"));
    let out = update(&mut a, catalog);
    assert!(matches!(&out.events[0].event,AgentEvent::CommandsListed{names} if names==&["compact","review"]));
    for cmd in [slash(ConnectionId::fresh(), "/compact", None), slash(LINK, "/login", None), slash(LINK, "/stats", None), AgentCommand::Send { message: NativeId::unique(), text: " /review".into(), attachments: vec![], settings: Default::default() }] {
        let rejected = command(&mut a, cmd);
        assert!(rejected.lines.is_empty() && matches!(rejected.events[0].event, AgentEvent::CommandRejected { .. }));
    }
    let out = command(&mut a, slash(LINK, "/review тест", None));
    assert_eq!(wire(&out)["method"], "session/prompt");
    assert_eq!(wire(&out)["params"]["prompt"][0]["text"], "/review тест");
    assert_eq!(out.lines[0].slash.as_deref(), Some("review"));
    update(&mut a, json!({"sessionUpdate":"available_commands_update","availableCommands":[]}));
    assert!(!a.supports_slash("review"));
    a.discard(&out.lines[0]);
    assert!(a.is_idle());
}

#[test]
fn acp_slash_withdrawn_while_applying_model_never_reaches_prompt() {
    let (mut a, _) = ready(AcpAgent::OpenCode, config("lmstudio/local"));
    update(&mut a, json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact"}]}));
    let out = command(&mut a, slash(LINK, "/compact", Some("ollama/qwen:14b")));
    assert_eq!(wire(&out)["method"], "session/set_config_option");
    update(&mut a, json!({"sessionUpdate":"available_commands_update","availableCommands":[]}));
    update(&mut a, json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact"}]}));
    let cancelled = result(&mut a, config("ollama/qwen:14b"));
    assert!(cancelled.lines.is_empty() && a.is_idle());
    assert!(cancelled.events.iter().any(|e| matches!(e.event, AgentEvent::CommandRejected { .. })));
}

#[test]
fn acp_early_commands_are_bound_to_opened_session_only() {
    for (id, accepted) in [("chat", true), ("other", false)] {
        let mut a = AcpAdapter::new(AcpAgent::Qwen, LINK, SID, spec());
        initialize(&mut a, json!({}));
        let commands = json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"review"}]});
        let before = update(&mut a, commands.clone());
        assert!(!a.supports_slash("review") && before.events.is_empty());
        let opened = result(&mut a, json!({"sessionId":id}));
        assert_eq!(a.supports_slash("review"), accepted);
        assert_eq!(opened.events.iter().any(|e| matches!(e.event, AgentEvent::CommandsListed { .. })), accepted);
        if accepted {
            let rev = a.slash_revision();
            update(&mut a, commands.clone());
            assert_eq!(a.slash_revision(), rev);
            let line = command(&mut a, slash(LINK, "/review", None));
            update(&mut a, json!({"sessionUpdate":"available_commands_update","availableCommands":[]}));
            update(&mut a, commands);
            assert!(!a.supports_slash("review"));
            a.discard(&line.lines[0]);
            assert!(a.supports_slash("review"));
        }
    }
}

#[test]
fn feedback22_opencode_retry_is_scoped_to_the_parent_and_stops_on_cancel() {
    let (mut a, _) = ready(AcpAgent::OpenCode, config("vllm/qwen"));
    let sent = command(&mut a, send(Some("vllm/qwen")));
    a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
    let retry = json!({"sessionUpdate":"session_info_update","_meta":{"opencode/retry":{"error":{"status":503}}}});
    let reply = json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}});
    let recovered = |out: Outbox| out.events.iter().filter(|e| matches!(e.event, AgentEvent::Notice { severity: Severity::Recovered, .. })).count();
    for _ in 0..2 {
        assert!(update(&mut a, retry.clone()).events.iter().any(|e| matches!(e.event, AgentEvent::Notice { severity: Severity::Warning, .. })));
        assert!(update(&mut a, retry.clone()).events.is_empty());
        let mut child = reply.clone();
        child["_meta"] = json!({"opencode/child-session":{"id":"child","title":"task"}});
        assert_eq!(recovered(update(&mut a, child)), 0);
        assert_eq!(recovered(update(&mut a, reply.clone())), 1);
        assert_eq!(recovered(update(&mut a, reply.clone())), 0);
    }
    update(&mut a, retry);
    let turn = a.turn.as_ref().unwrap().id.clone();
    a.interrupt(turn, &mut Outbox::default());
    assert_eq!(recovered(update(&mut a, reply)), 0);
    assert_eq!(recovered(result(&mut a, json!({"stopReason":"cancelled"}))), 0);
}

#[test]
fn fifth_acp_secret_inputs_stay_hidden_next_to_ordinary_words() {
    for input in [json!({"text":"task-manager\nsk-abcdef"}), json!({"text":"task-sk-abcdef"}), json!({"text":"disk-usage --password hunter2"}), json!({"task-token":"x","authorization":"Basic YTpi"})] {
        let out = frame(&mut active(), review_request(json!({"title":"Arguments","kind":"other","rawInput":input})));
        assert!(!format!("{:?}", out.events).contains("abcdef") && !format!("{:?}", out.events).contains("hunter2") && !format!("{:?}", out.events).contains("YTpi"));
        assert_eq!(wire(&out)["result"]["outcome"]["optionId"], "no", "{input}");
    }
    for title in ["Bearer abcdef", "sk-abcdef", "password: hunter2", "/srv/sk-learn"] {
        let out = frame(&mut active(), review_request(json!({"title":title,"kind":"read","rawInput":{"path":"file.rs"}})));
        assert!(!format!("{:?}", out.events).contains(title));
    }
}

#[test]
fn no_acp_agent_treats_a_live_message_as_another_prompt() {
    for &agent in AcpAgent::ALL {
        let (mut adapter, _) = ready(agent, config("ollama/qwen:14b"));
        let sent = command(&mut adapter, send(Some("ollama/qwen:14b")));
        adapter.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
        let turn = adapter.turn.as_ref().unwrap().id.clone();
        let out = command(&mut adapter, AgentCommand::Steer { turn, message: "follow".into(), text: "follow".into(), attachments: vec![] });
        assert!(out.lines.is_empty());
        assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::CommandRejected { reason: RejectReason::Unsupported, .. })));
    }
}

#[test]
fn advertised_authentication_uses_only_agent_methods_and_probes_status_before_session() {
    for &agent in AcpAgent::ALL {
        let mut a = AcpAdapter::probe(agent, LINK, SID, spec());
        let mut start = Outbox::default();
        a.started(0, &mut start);
        let out = result(&mut a, json!({"protocolVersion":1,"agentCapabilities":{"auth":{"status":{}}},"authMethods":[{"id":"interactive","name":"Login"},{"id":"terminal","name":"Shell","type":"terminal"},{"id":"link","name":"https://example.invalid/"}]}));
        assert_eq!(wire(&out)["method"], "auth/status");
        if agent == AcpAgent::Antigravity {
            assert!(out.auth_methods.is_none());
        } else {
            assert_eq!(out.auth_methods.unwrap(), [("interactive".to_string(), "Login".to_string())]);
        }
        let out = result(&mut a, json!({"state":"unauthenticated"}));
        assert!(out.lines.is_empty());
        assert!(matches!(out.account.as_slice(), [AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }]));
        let mut local = AcpAdapter::probe(agent, LINK, SID, spec());
        initialize(&mut local, json!({"auth":{"status":{}}}));
        let out = result(&mut local, json!({"state":"not_required"}));
        assert_eq!(out.account_required, Some(false));
        assert_eq!(wire(&out)["method"], "session/new");
    }
}

#[test]
fn session_notices_advertise_support_and_survive_open_only_for_the_selected_session() {
    let mut a = AcpAdapter::new(AcpAgent::OpenCode, LINK, SID, spec());
    let mut start = Outbox::default();
    a.started(0, &mut start);
    assert!(wire(&start)["params"]["clientCapabilities"]["session"]["notices"].is_object());
    result(&mut a, json!({"protocolVersion":1,"agentCapabilities":{}}));
    let n = json!({"sessionUpdate":"notice","severity":"warning","title":"Some instructions were skipped.","description":"Review the instruction size limit. File: /fixture/rules"});
    assert!(update(&mut a, n.clone()).events.is_empty());
    frame(&mut a, json!({"method":"session/update","params":{"sessionId":"foreign","update":{"sessionUpdate":"notice","severity":"warning","title":"Do not show this."}}}));
    let o = result(&mut a, json!({"sessionId":"chat"}));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::Notice{severity:Severity::Warning,text,detail:Some(d)} if text.contains("OpenCode") && text.contains("instructions") && d.contains("limit")));
    assert!(!format!("{o:?}").contains("Do not show") && !format!("{o:?}").contains("fixture"));
    assert!(update(&mut a, n).events.is_empty());
    assert!(a.turn.is_none());
}

#[test]
fn each_acp_agent_can_explain_warnings_and_refusals_without_exposing_inputs() {
    for &agent in AcpAgent::ALL {
        let (mut a, _) = ready(agent, config("ollama/qwen:14b"));
        let sent = command(&mut a, send(Some("ollama/qwen:14b")));
        a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
        let n = json!({"sessionUpdate":"notice","severity":"warning","title":"The context window is nearly full.","description":"Authorization: Bearer synthetic-value"});
        let o = update(&mut a, n.clone());
        assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::Notice{severity:Severity::Warning,text,..} if text.contains(agent.label()) && text.contains("почти заполнено"))));
        assert!(!format!("{o:?}").contains("synthetic-value"));
        assert!(update(&mut a, n).events.is_empty());
        let mut v = permission(json!(19));
        v["params"]["options"] = json!([]);
        let o = frame(&mut a, v);
        assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::Notice{severity:Severity::Warning,text,..} if text.contains(agent.label()) && text.contains("разовым отказом"))));
        assert_eq!(wire(&o)["result"]["outcome"]["outcome"], "cancelled");
    }
}

#[test]
fn exit_during_a_turn_leaves_one_unknown_record() {
    for agent in [AcpAgent::Qwen, AcpAgent::Devin] {
        let (mut a, open) = ready(agent, json!({}));
        let sent = command(&mut a, send(None));
        let mut began = Outbox::default();
        a.written(sent.lines[0].message.as_ref().unwrap(), &mut began);
        let mut exited = Outbox::default();
        a.exited(Some(1), "", &mut exited);
        crate::tests::assert_exit_closes_the_turn_once(SID, LINK, vec![open, sent, began, exited]);
    }
}

fn told(text: &str) -> Value {
    json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})
}

#[test]
fn every_agent_shows_work_that_arrives_after_its_turn() {
    for &agent in AcpAgent::ALL {
        let (mut a, _) = ready(agent, config("ollama/qwen:14b"));
        let sent = command(&mut a, send(Some("ollama/qwen:14b")));
        a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
        update(&mut a, told("first"));
        result_frame(&mut a);
        let mut state = SessionState::new(SID, Default::default());
        state.connecting(LINK);
        for event in update(&mut a, told("later")).events.into_iter().chain(frame(&mut a, permission(json!(3))).events) {
            assert!(state.apply(SessionEvent { session: event.session, scope: event.scope, event: event.event, connection: LINK, at_ms: 1 }));
        }
        assert_eq!(state.status().approvals.len(), 1, "{agent:?}");
        assert!(matches!(state.status().turn.as_ref().unwrap().origin, TurnOrigin::Worker { .. }));
        assert!(a.response_deadline().is_none());
        assert!(command(&mut a, send(None)).lines.is_empty());
    }
}

#[test]
fn replay_that_trails_a_loaded_session_is_not_output() {
    let mut a = AcpAdapter::new(AcpAgent::Kimi, LINK, SID, SessionSpec { open: Open::Resume("chat".into()), ..spec() });
    assert_eq!(wire(&initialize(&mut a, json!({"loadSession":true})))["method"], "session/load");
    assert!(update(&mut a, told("history")).events.is_empty());
    result(&mut a, json!({}));
    assert!(update(&mut a, told("history")).events.is_empty());
    assert!(a.is_idle());
    let sent = command(&mut a, send(None));
    a.written(sent.lines[0].message.as_ref().unwrap(), &mut Outbox::default());
    result_frame(&mut a);
    assert!(!update(&mut a, told("new")).events.is_empty());
}

#[test]
fn late_subagent_output_of_a_finished_parent_opens_no_turn() {
    let mut a = active();
    result_frame(&mut a);
    let mut child = told("child");
    child["_meta"] = json!({"parentToolCallId":"gone","agent":{"kind":"subagent"}});
    assert!(update(&mut a, child).events.is_empty());
    assert!(a.is_idle());
}

#[test]
fn text_fast_path_matches_the_full_parser() {
    let base = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"chat","update":told("plain")}});
    let with = |path: &str, value: Value| {
        let mut frame = base.clone();
        *frame.pointer_mut(path).unwrap() = value;
        frame
    };
    let mut meta = base.clone();
    meta["params"]["update"]["_meta"] = json!({"agent":{"kind":"subagent"}});
    let mut named = base.clone();
    named["params"]["update"]["messageId"] = json!("m1");
    let mut odd = base.clone();
    odd["params"]["update"]["messageId"] = json!(7);
    let frames = [
        (base.clone(), true),
        (named, true),
        (with("/params/update/content/text", json!("quote \" slash \\ line\nпривет 🙂")), true),
        (with("/params/update/content/text", json!("")), true),
        (with("/params/update/content/text", json!("a\u{1e}b\u{1f}c")), false),
        (with("/params/sessionId", json!("other")), false),
        (with("/params/update/content", json!({"type":"image"})), false),
        (with("/params/update/sessionUpdate", json!("agent_thought_chunk")), false),
        (with("/jsonrpc", json!("1.0")), false),
        (meta, false),
        (odd, false),
    ];
    let seen = |out: &Outbox| out.events.iter().map(|e| if let AgentEvent::TextDelta { text, .. } = &e.event { format!("{:?} {text}", e.scope) } else { format!("{:?}", std::mem::discriminant(&e.event)) }).collect::<Vec<_>>();
    for (frame, quick) in frames {
        let line = encode(frame.clone());
        let (mut fast, mut full, mut whole) = (active(), active(), active());
        let (mut a, mut b, mut c) = (Outbox::default(), Outbox::default(), Outbox::default());
        assert_eq!(fast.text_delta(&line, &mut a), quick, "{frame}");
        let parsed = full.decode(&line, &mut b).unwrap();
        full.receive(parsed, &mut b);
        whole.line(1, &line, &mut c);
        assert_eq!(seen(&b), seen(&c), "{frame}");
        if quick {
            assert_eq!(seen(&a), seen(&b), "{frame}");
        }
        assert_eq!(full.closed, whole.closed);
    }
    let mut broken = encode(base);
    broken.extend_from_slice(b"}");
    let mut a = active();
    a.line(1, &broken, &mut Outbox::default());
    assert!(a.closed);
}

#[test]
fn approval_labels_repeat_only_when_they_add_information() {
    for (kind, name, shown) in [
        ("allow_once", "Allow once", false),
        ("allow_once", "Allow", false),
        ("allow_once", "Allow once for src/", true),
        ("reject_once", "Deny once", false),
        ("reject_once", "Reject", false),
        ("reject_once", "Reject and explain", true),
        ("reject_always", "Always deny", false),
    ] {
        let mut a = active();
        let mut req = permission(json!(1));
        let mut choices = vec![json!({"optionId":"x","kind":kind,"name":name})];
        if kind == "allow_once" {
            choices.push(json!({"optionId":"no","kind":"reject_once","name":"Reject"}));
        }
        req["params"]["options"] = json!(choices);
        let out = frame(&mut a, req);
        assert_eq!(question(&out).options[0].detail.as_deref(), shown.then_some(name), "{name}");
    }
}
