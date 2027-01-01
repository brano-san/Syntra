#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
mod slash;
mod suggestions;
mod lifecycle;
mod limits;
mod audit;
use syntra_core::session::SessionState;
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::{Body, Delivery, Transcript};
use syntra_core::workers::{Active, Indicator};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::io::{BufRead, BufReader};

const SESSION: SessionId = SessionId(7);
const CONNECTION: ConnectionId = ConnectionId(12);
const FIXTURES: [&str; 5] = [
    include_str!("../../fixtures/claude/run1.jsonl"),
    include_str!("../../fixtures/claude/p2-approve.jsonl"),
    include_str!("../../fixtures/claude/p2-deny.jsonl"),
    include_str!("../../fixtures/claude/p2-interrupt.jsonl"),
    include_str!("../../fixtures/claude/p2-stop.jsonl"),
];

fn spec() -> SessionSpec {
    SessionSpec { cwd: TargetPath { target: Target::Local, path: "C:/work/demo".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: "0e1a1069-5a46-468b-a1fc-2499b14cc939".into() } }
}

fn adapter() -> ClaudeAdapter {
    ClaudeAdapter::new(CONNECTION, SESSION, spec())
}
fn send(key: &str, settings: ProviderSettings) -> AgentCommand {
    AgentCommand::Send { message: key.into(), text: "message".into(), attachments: vec![], settings }
}

fn cmd(a: &mut ClaudeAdapter, c: AgentCommand) -> Outbox {
    let mut out = Outbox::default();
    a.command(1, SESSION, c, &mut out);
    out
}

fn input(a: &mut ClaudeAdapter, v: Value) -> Outbox {
    let mut out = Outbox::default();
    a.line(2, &encode(v), &mut out);
    out
}

fn parsed(line: &crate::Line) -> Value {
    assert!(line.bytes.ends_with(b"\n"));
    serde_json::from_slice(&line.bytes).unwrap()
}

fn reply(a: &mut ClaudeAdapter, id: &Value, data: Value) -> Outbox {
    input(a, json!({"type":"control_response","response":{"request_id":id,"subtype":"success","response":data}}))
}

fn initialized() -> ClaudeAdapter {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    reply(&mut a, &json!("init"), json!({"capabilities":["get_usage_detached_v1"]}));
    a
}

#[derive(Deserialize)]
struct Record<'a> {
    dir: &'a str,
    t: i64,
    #[serde(borrow)]
    m: &'a RawValue,
}

struct Replay {
    state: SessionState,
    events: Vec<(Scope, AgentEvent)>,
    account: Vec<AgentEvent>,
    active: Vec<Active>,
    origins: Vec<TurnOrigin>,
}

fn replay(fixture: &str, size: usize, repeat: usize) -> Replay {
    let wanted = fixture
        .lines()
        .find_map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            row["m"]["session_id"].as_str().filter(|id| !id.is_empty()).map(NativeId::from)
        })
        .unwrap();
    let mut a = ClaudeAdapter::new(CONNECTION, SESSION, SessionSpec { open: Open::New { wanted }, ..spec() });
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    let mut events = vec![];
    let mut account = vec![];
    let mut active = vec![Active::default()];
    let mut origins = vec![];
    let mut messages = 0;
    let mut requests = HashMap::<String, String>::new();
    let mut reader = BufReader::with_capacity(size, fixture.as_bytes());
    let mut buf = String::new();
    loop {
        buf.clear();
        if reader.read_line(&mut buf).unwrap() == 0 {
            break;
        }
        let Record { dir, t, m } = serde_json::from_str(&buf).unwrap();
        let mut out = Outbox::default();
        if dir == "in" {
            let mut line = m.get().to_owned();
            if line.contains("\"control_response\"") {
                for (id, new) in &requests {
                    line = line.replace(&format!("\"request_id\":\"{id}\""), &format!("\"request_id\":\"{new}\""));
                }
            }
            for _ in 0..repeat {
                a.line(t, line.as_bytes(), &mut out)
            }
        } else {
            let v: Value = serde_json::from_str(m.get()).unwrap();
            match string(&v, "type") {
                "user" => {
                    messages += 1;
                    let message = NativeId::from(format!("m{messages}"));
                    let text: Arc<str> = string(&v["message"], "content").into();
                    state.queue_message(t, message.clone(), text.clone(), vec![], false);
                    a.command(t, SESSION, AgentCommand::Send { message: message.clone(), text, attachments: vec![], settings: Default::default() }, &mut out);
                    let mut request = parsed(&out.lines[0]);
                    assert_eq!(request.as_object_mut().unwrap().remove("uuid").unwrap().as_str().unwrap().len(), 36);
                    assert_eq!(request, v);
                    assert_eq!(out.lines[0].message, Some(message.clone()));
                    a.written(&message, &mut out);
                    state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: t, scope: Scope::Foreground, event: AgentEvent::MessageSent { key: message } });
                }
                "control_request" => {
                    let request = &v["request"];
                    match string(request, "subtype") {
                        "initialize" => a.started(t, &mut out),
                        "interrupt" => a.command(t, SESSION, AgentCommand::Interrupt { turn: state.status().turn.as_ref().unwrap().id.clone() }, &mut out),
                        "get_usage" => a.refresh_account(t, &mut out),
                        "stop_task" => {
                            let id = NativeId::from(string(request, "task_id"));
                            let worker = state.workers().get(&id).unwrap();
                            a.command(t, SESSION, AgentCommand::StopWorkers { kind: worker.kind, confirmed: vec![WorkerRun { id, run: worker.run }] }, &mut out);
                        }
                        _ => panic!(),
                    }
                    if let Some(line) = out.lines.first() {
                        let mut expected = request.clone();
                        if expected["subtype"] == "get_usage" {
                            expected["skip_behaviors"] = json!(true);
                        }
                        assert_eq!(parsed(line)["request"], expected);
                        assert_eq!(line.urgent, matches!(string(request, "subtype"), "stop_task" | "interrupt"));
                        requests.insert(string(&v, "request_id").into(), string(&parsed(line), "request_id").into());
                    } else {
                        assert_eq!(request["subtype"], "get_usage")
                    }
                }
                "control_response" => {
                    let p = &state.status().approvals[0].request;
                    let kind = if v["response"]["response"]["behavior"] == "deny" { ApprovalChoice::Deny } else { ApprovalChoice::AllowOnce };
                    let option = p.options.iter().find(|o| o.kind == kind).unwrap().id.clone();
                    a.command(t, SESSION, AgentCommand::ResolveApproval { id: p.id, option, answers: Default::default(), note: None }, &mut out);
                    assert!(out.lines[0].urgent);
                    assert_eq!(out.lines[0].only_during.as_ref(), state.status().turn.as_ref().map(|t| &t.id));
                    assert_eq!(parsed(&out.lines[0]), v);
                }
                _ => panic!(),
            }
        }
        account.extend(out.account);
        for routed in out.events {
            assert_eq!(routed.session, SESSION);
            assert!(!matches!(routed.event, AgentEvent::Notice { .. } | AgentEvent::CommandRejected { .. }), "{:?}", routed.event);
            if let (Scope::Foreground, AgentEvent::TurnStarted { origin, .. }) = (&routed.scope, &routed.event) {
                origins.push(origin.clone())
            }
            if let (Scope::Foreground, AgentEvent::UserTurnConfirmed { message, .. }) = (&routed.scope, &routed.event) {
                *origins.last_mut().unwrap() = TurnOrigin::User { message: message.clone() };
            }
            events.push((routed.scope.clone(), routed.event.clone()));
            state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: t, scope: routed.scope, event: routed.event });
            let current = state.workers().active();
            if active.last() != Some(&current) {
                active.push(current)
            }
        }
        state.take_batch();
    }
    assert_eq!(a.unread().unknown, 0);
    assert!(state.status().turn.is_none());
    assert!(state.status().approvals.is_empty());
    Replay { state, events, account, active, origins }
}

fn rows(t: &Transcript) -> Vec<String> {
    t.live()
        .map(|block| match &block.body {
            Body::Assistant { complete, text, .. } => {
                assert!(*complete && !text.is_empty());
                "text".into()
            }
            Body::Work(group) if group.operations.is_empty() && !group.agents.is_empty() => format!("{:?}", group.agents[0].status),
            Body::Work(group) => group.operations.iter().map(|o| format!("{:?}", o.operation.kind)).collect::<Vec<_>>().join("+"),
            Body::User { delivery, .. } => {
                assert_eq!(*delivery, Delivery::Accepted);
                "user".into()
            }
            Body::Approval { resolution, .. } => format!("{:?}", resolution.unwrap()),
            Body::Notice { severity: Severity::Info, text, .. } => syntra_core::phrase::pick(text, false).into_owned(),
            _ => panic!(),
        })
        .collect()
}

#[test]
fn full_fragmented_and_duplicated_recordings() {
    for fixture in FIXTURES {
        let full = replay(fixture, fixture.len(), 1);
        for (size, repeat) in [(1, 1), (2, 2), (3, 1), (7, 2), (31, 1), (257, 2), (4096, 1), (fixture.len(), 2)] {
            let other = replay(fixture, size, repeat);
            assert_eq!(full.events, other.events);
            assert_eq!(full.account, other.account);
            assert_eq!(full.active, other.active);
            assert_eq!(full.state.workers(), other.state.workers());
            assert_eq!(rows(full.state.transcript()), rows(other.state.transcript()));
        }
    }
}

#[test]
fn run1_transcript_worker_history_and_quota() {
    use syntra_core::transcript::WorkItem;
    let r = replay(FIXTURES[0], 1, 2);
    assert_eq!(rows(r.state.transcript()), ["user", "text", "Read", "text", "Command", "text", "user", "SpawnAgent+Command", "text", "text", "text"]);
    let state = &r.state;
    let Body::Work(group) = &state.transcript().live().nth(7).unwrap().body else { panic!() };
    assert!(group.operations.iter().all(|op| op.operation.background && op.result.status == OperationStatus::Succeeded));
    let workers = state.workers().all();
    assert_eq!(group.order, [WorkItem::Operation, WorkItem::Agent, WorkItem::Operation, WorkItem::Agent]);
    assert_eq!(group.agents.len(), 2);
    assert!(group.agents.iter().all(|agent| agent.id == workers[0].id && agent.run == 1));
    assert_eq!(group.agents[0].status, WorkerStatus::Running);
    assert_eq!(group.agents[1].status, WorkerStatus::Completed);
    assert_eq!(workers.len(), 2);
    assert!(workers.iter().all(|w| w.run == 1 && w.status == WorkerStatus::Completed && w.operation.is_some() && w.output_path.is_some()));
    let agent = &workers[0];
    assert_eq!(agent.kind, WorkerKind::Agent);
    let child = state.stream(&agent.id).unwrap();
    assert_eq!(rows(child), ["user", "text"]);
    assert!(matches!(&child.live().next().unwrap().body,Body::User{text,..} if text.as_ref()=="Reply with only the word: pong"));
    assert!(matches!(&child.live().nth(1).unwrap().body,Body::Assistant{text,..} if text=="pong"));
    assert_eq!(state.status().finished_turns, 3);
    assert_eq!(r.origins, [TurnOrigin::User { message: "m1".into() }, TurnOrigin::User { message: "m2".into() }, TurnOrigin::Worker { id: workers[1].id.clone() }]);
    let comments = state
        .transcript()
        .live()
        .skip(8)
        .map(|block| match &block.body {
            Body::Assistant { summary, .. } => summary.as_ref().and_then(|s| s.usage).and_then(|u| u.output),
            _ => panic!(),
        })
        .collect::<Vec<_>>();
    assert_eq!(comments, [None, Some(346 + 95), Some(48)]);
    assert_eq!(r.active.iter().map(|a| (a.agents, a.tasks)).collect::<Vec<_>>(), [(0, 0), (1, 0), (1, 1), (0, 1), (0, 0)]);
    assert_eq!(r.active.iter().map(|a| a.indicator()).collect::<Vec<_>>(), [None, Some(Indicator::Agents(1)), Some(Indicator::Agents(1)), Some(Indicator::Tasks(1)), None]);
    assert_eq!(state.status().context.unwrap().window_tokens, Some(1000000));
    let [AgentEvent::ModelsListed { models }, AgentEvent::Quota(patch), AgentEvent::Quota(full)] = r.account.as_slice() else { panic!() };
    assert!(models[0].efforts.contains(&"xhigh".into()));
    assert_eq!(patch.coverage, QuotaCoverage::Patch);
    assert!(matches!(full.coverage, QuotaCoverage::Full { .. }));
    assert_eq!(patch.buckets[0].used_percent, Some(30.0));
    assert_eq!(patch.buckets[1].used_percent, Some(40.0));
    assert_eq!(full.buckets[0].used_percent, Some(30.3));
    assert_eq!(full.buckets[1].used_percent, Some(40.7));
    assert_eq!(full.buckets[2].name.as_deref(), Some("Fable"));
    for (i, reset) in [1893474000000, 1894060800000].into_iter().enumerate() {
        assert_eq!(patch.buckets[i].resets_at_ms, Some(reset));
        assert_eq!(full.buckets[i].resets_at_ms, Some(reset));
    }
}

#[test]
fn permission_interrupt_and_stop_recordings() {
    let r = replay(FIXTURES[1], 5, 2);
    assert_eq!(rows(r.state.transcript()), ["user", "Search+Read+Edit", "Allowed", "text"]);
    let Body::Work(group) = &r.state.transcript().live().nth(1).unwrap().body else { panic!() };
    let diff = &group.operations[2].result.changes[0];
    assert_eq!((diff.added, diff.removed), (1, 1));
    assert!(diff.diff.as_ref().unwrap().contains("@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma"));
    let r = replay(FIXTURES[2], 5, 2);
    assert_eq!(rows(r.state.transcript()), ["user", "Create", "Denied", "text"]);
    let Body::Work(group) = &r.state.transcript().live().nth(1).unwrap().body else { panic!() };
    assert_eq!(group.operations[0].result.status, OperationStatus::Denied);
    let r = replay(FIXTURES[3], 5, 2);
    assert_eq!(rows(r.state.transcript()), ["user", "text", "Stopped"]);
    assert_eq!(r.state.status().last_outcome, Some(TurnOutcome::Interrupted));
    assert!(matches!(&r.state.transcript().live().nth(1).unwrap().body,Body::Assistant{text,..} if text=="# Rivers: The Long Argument"));
    let r = replay(FIXTURES[4], 5, 2);
    assert_eq!(r.active.iter().map(|a| a.tasks).collect::<Vec<_>>(), [0, 1, 2, 1]);
    assert_eq!(r.state.workers().all()[0].status, WorkerStatus::Stopped);
    assert_eq!(r.state.workers().all()[1].status, WorkerStatus::Running);
}

fn rejected(out: &Outbox, reason: RejectReason) {
    assert!(out.lines.is_empty());
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::CommandRejected{reason:r,..} if *r==reason)))
}

#[test]
fn launch_plans_and_init_gate() {
    let mut s = spec();
    s.settings.model = Some("haiku".into());
    s.settings.effort = Some("high".into());
    s.settings.permissions = PermissionMode::AcceptEdits;
    let new = ClaudeAdapter::new(CONNECTION, SESSION, s.clone());
    let launch = new.launch();
    assert_eq!(
        launch.args,
        [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--forward-subagent-text",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "acceptEdits",
            "--model",
            "haiku",
            "--effort",
            "high",
            "--allow-dangerously-skip-permissions",
            "--session-id",
            "0e1a1069-5a46-468b-a1fc-2499b14cc939"
        ]
    );
    assert!(launch.env.contains(&("CLAUDECODE".into(), None)));
    assert!(launch.env.iter().all(|(_, v)| v.is_none()));
    s.open = Open::Resume("source".into());
    let resume = ClaudeAdapter::new(CONNECTION, SESSION, s.clone());
    assert!(resume.launch().args.ends_with(&["--resume".to_owned(), "source".to_owned()]));
    s.open = Open::Fork { source: "source".into(), last_turn: None };
    let fork = ClaudeAdapter::new(CONNECTION, SESSION, s);
    assert!(fork.launch().args.windows(3).any(|w| w == ["--resume", "source", "--fork-session"]));
    assert_ne!(fork.external.as_str(), "source");
    let mut a = adapter();
    let mut out = Outbox::default();
    a.started(0, &mut out);
    assert!(cmd(&mut a, send("m", Default::default())).lines.is_empty());
    rejected(&cmd(&mut a, send("n", Default::default())), RejectReason::Busy);
    let response = reply(&mut a, &parsed(&out.lines[0])["request_id"], json!({"stored_login_organization_uuid":"org-1","account":{"email":"private@example.invalid","accountId":"other"},"capabilities":["get_usage_detached_v1"]}));
    assert_eq!(a.account.as_deref(), Some("org-1"));
    assert!(!format!("{response:?}").contains("private"));
    assert_eq!(response.lines[0].message, Some("m".into()));
    assert!(matches!(&response.events[0].event,AgentEvent::Ready(r) if r.capabilities.quota_read && r.capabilities.steer));
}

#[test]
fn full_access_requires_explicit_selection_and_does_not_apply_to_account_checks() {
    let launch = adapter().launch();
    assert!(launch.args.windows(2).any(|w| w == ["--permission-mode", "default"]));
    assert!(launch.args.iter().any(|arg| arg == "--allow-dangerously-skip-permissions"));
    assert!(!launch.args.iter().any(|arg| arg == "--dangerously-skip-permissions" || arg == "bypassPermissions"));
    let mut full = spec();
    full.settings.permissions = PermissionMode::Full;
    let probe = ClaudeAdapter::account_only(CONNECTION, SESSION, full.clone()).launch();
    assert!(probe.args.windows(2).any(|w| w == ["--permission-mode", "default"]));
    assert!(!probe.args.iter().any(|arg| arg.contains("skip-permissions") || arg == "bypassPermissions"));
    let mut a = ClaudeAdapter::new(CONNECTION, SESSION, full);
    assert!(a.launch().args.windows(2).any(|w| w == ["--permission-mode", "bypassPermissions"]));
    a.started(0, &mut Outbox::default());
    let response = reply(&mut a, &json!("init"), json!({"current_permission_mode":"bypassPermissions"}));
    assert!(matches!(&response.events[0].event,AgentEvent::Ready(r) if r.settings.permissions==PermissionMode::Full));
    let restore = cmd(&mut a, send("safe", Default::default()));
    assert!(restore.lines[0].message.is_none());
    let update = parsed(&restore.lines[0]);
    assert_eq!(update["request"], json!({"subtype":"set_permission_mode","mode":"default"}));
    let applied = reply(&mut a, &update["request_id"], json!({"mode":"default"}));
    assert_eq!(applied.lines[0].message, Some("safe".into()));
}

#[test]
fn refused_or_unexpected_full_access_never_sends_user_text() {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    cmd(&mut a, send("queued", Default::default()));
    let unexpected = reply(&mut a, &json!("init"), json!({"current_permission_mode":"bypassPermissions"}));
    assert!(unexpected.lines.is_empty());
    assert!(matches!(&unexpected.events[0].event, AgentEvent::Disconnected { .. }));
    let mut a = initialized();
    let full = ProviderSettings { permissions: PermissionMode::Full, ..Default::default() };
    let update = parsed(&cmd(&mut a, send("requested", full.clone())).lines[0]);
    assert_eq!(update["request"], json!({"subtype":"set_permission_mode","mode":"bypassPermissions"}));
    let refused = reply(&mut a, &update["request_id"], json!({"permissionMode":"default"}));
    rejected(&refused, RejectReason::Refused);
    let update = parsed(&cmd(&mut a, send("explicit", full)).lines[0]);
    let accepted = reply(&mut a, &update["request_id"], json!({"mode":"bypassPermissions"}));
    assert_eq!(accepted.lines[0].message, Some("explicit".into()));
    assert!(matches!(&accepted.events[0].event, AgentEvent::SettingsApplied(s) if s.permissions==PermissionMode::Full));
}

#[test]
fn provider_recommended_effort_is_used_when_listed_and_fast_is_codex_only() {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    let response = reply(&mut a, &json!("init"), json!({"models":[{"value":"default","supportsFastMode":true,"defaultEffortLevel":"medium","supportedEffortLevels":["medium","high"]}]}));
    assert!(matches!(&response.account[0],AgentEvent::ModelsListed{models} if !models[0].supports_fast && models[0].default_effort.as_deref()==Some("medium")));
    rejected(&cmd(&mut a, send("fast", ProviderSettings { fast: true, ..Default::default() })), RejectReason::Unsupported);
    let update = parsed(&cmd(&mut a, send("recommended", Default::default())).lines[0]);
    assert_eq!(update["request"]["settings"]["effortLevel"], "medium");
    let confirmed = reply(&mut a, &update["request_id"], json!({}));
    assert_eq!(confirmed.lines[0].message, Some("recommended".into()));
}

#[test]
fn settings_are_confirmed_one_by_one_and_refusal_never_sends() {
    let mut a = initialized();
    let mut settings = ProviderSettings { opencode_agent: None, resume_window: None, awaiting_catalog: false, model: Some("opus".into()), permissions: PermissionMode::Plan, effort: None, fast: false };
    let out = cmd(&mut a, send("m", settings.clone()));
    let model = parsed(&out.lines[0]);
    assert_eq!(model["request"], json!({"subtype":"set_model","model":"opus"}));
    let out = reply(&mut a, &model["request_id"], json!({}));
    assert!(matches!(&out.events[0].event,AgentEvent::SettingsApplied(s) if s.permissions==PermissionMode::Ask));
    let mode = parsed(&out.lines[0]);
    assert_eq!(mode["request"], json!({"subtype":"set_permission_mode","mode":"plan"}));
    assert_ne!(mode["request_id"], model["request_id"]);
    let refusal = input(&mut a, json!({"type":"control_response","response":{"request_id":mode["request_id"],"subtype":"error","error":"unavailable"}}));
    rejected(&refusal, RejectReason::Refused);
    assert!(matches!(&refusal.events[0].event,AgentEvent::CommandRejected{message:Some(k),..} if k.as_str()=="m"));
    assert!(reply(&mut a, &mode["request_id"], json!({})).lines.is_empty());
    settings.effort = Some("high".into());
    let effort = cmd(&mut a, send("n", settings.clone()));
    let wire = parsed(&effort.lines[0]);
    assert_eq!(wire["request"]["subtype"], "apply_flag_settings");
    let refusal = input(&mut a, json!({"type":"control_response","response":{"request_id":wire["request_id"],"subtype":"error","error":"unsupported"}}));
    rejected(&refusal, RejectReason::Refused);
    settings.effort = None;
    let out = cmd(&mut a, send("p", settings));
    let out = reply(&mut a, &parsed(&out.lines[0])["request_id"], json!({}));
    assert_eq!(out.lines.len(), 1);
    assert_eq!(out.lines[0].message, Some("p".into()));
    a.written(&"p".into(), &mut Outbox::default());
    let started = input(&mut a, json!({"type":"system","subtype":"init"}));
    assert!(matches!(&started.events[0].event, AgentEvent::TurnStarted { origin: TurnOrigin::Unknown, .. }));
    rejected(&cmd(&mut a, send("q", Default::default())), RejectReason::Busy);
    let reply = input(&mut a, json!({"type":"result","subtype":"success"}));
    assert!(matches!(&reply.events[0].event,AgentEvent::MessageAccepted{key} if key.as_str()=="p"));
}

#[test]
fn stale_turn_interrupt_ack_and_text_after_ack() {
    let mut a = initialized();
    input(&mut a, json!({"type":"system","subtype":"commands_changed","commands":["compact"]}));
    let line = cmd(&mut a, AgentCommand::Compact);
    assert_eq!(parsed(&line.lines[0])["message"]["content"], "/compact");
    input(&mut a, json!({"type":"system","subtype":"init"}));
    rejected(&cmd(&mut a, AgentCommand::Steer { turn: "other".into(), message: "u".into(), text: "x".into(), attachments: vec![] }), RejectReason::StaleTurn);
    rejected(&cmd(&mut a, AgentCommand::Interrupt { turn: "other".into() }), RejectReason::StaleTurn);
    let out = cmd(&mut a, AgentCommand::Interrupt { turn: "t1".into() });
    assert_eq!(out.lines[0].only_during, Some("t1".into()));
    assert!(out.lines[0].urgent);
    let ack = reply(&mut a, &parsed(&out.lines[0])["request_id"], json!({}));
    assert!(ack.events.is_empty());
    let out = input(&mut a, json!({"type":"stream_event","api_message_id":"m","event":{"type":"content_block_delta","index":4,"delta":{"type":"text_delta","text":"ещё"}}}));
    assert!(matches!(&out.events[0].event,AgentEvent::TextDelta{key,text} if key.as_str()=="c12/t1/m#4" && &**text=="ещё"));
    let out = input(&mut a, json!({"type":"result","terminal_reason":"aborted_streaming","is_error":true}));
    assert!(matches!(&out.events[0].event,AgentEvent::TextClosed{key} if key.as_str()=="c12/t1/m#4"));
    assert!(matches!(&out.events[1].event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
    assert!(a.is_idle())
}

fn ask(rpc: Value, name: &str, input: Value) -> Value {
    json!({"type":"control_request","request_id":rpc,"request":{"subtype":"can_use_tool","tool_name":name,"input":input,"tool_use_id":"op"}})
}

fn prompt(out: &Outbox) -> &ApprovalRequest {
    out.events.iter().find_map(|e| if let AgentEvent::ApprovalRequested(p) = &e.event { Some(p) } else { None }).unwrap()
}

fn answer(p: &ApprovalRequest, kind: ApprovalChoice) -> AgentCommand {
    AgentCommand::ResolveApproval { id: p.id, option: p.options.iter().find(|o| o.kind == kind).unwrap().id.clone(), answers: Answers::default(), note: None }
}

#[test]
fn approvals_preserve_rpc_type_exact_suggestion_and_never_reopen() {
    let mut a = initialized();
    let mut req = ask(json!(17), "Bash", json!({"command":"echo hi","additional_permissions":{"network":true}}));
    let rule = json!({"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"echo hi"}],"behavior":"allow","destination":"session"});
    req["request"]["permission_suggestions"] =
        json!([rule,{"type":"setMode","mode":"acceptEdits","destination":"session"},{"type":"setMode","mode":"bypassPermissions","destination":"session"},{"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"}]);
    let out = input(&mut a, req.clone());
    let p = prompt(&out);
    assert_eq!(p.options.len(), 6);
    assert!(!p.options.iter().any(|o| matches!(&o.kind,ApprovalChoice::AllowMode{mode,..} if mode=="bypassPermissions")));
    assert_eq!(p.id.connection, CONNECTION);
    assert!(matches!(&p.subject,ApprovalSubject::Command{extra,kind:CommandRequest::Run,..} if extra[0].contains("Network")));
    assert!(p.options.iter().any(|o| o.kind == ApprovalChoice::AllowSession));
    assert!(p.options.iter().any(|o| matches!(&o.kind,ApprovalChoice::AllowMode{mode,destination} if mode=="acceptEdits" && destination=="session")));
    assert!(input(&mut a, req.clone()).events.is_empty());
    let choice = answer(p, ApprovalChoice::AllowRule { rule: "Bash(echo hi)".into() });
    let result = cmd(&mut a, choice.clone());
    let wire = parsed(&result.lines[0]);
    assert_eq!(wire["response"]["request_id"], 17);
    assert_eq!(wire["response"]["response"]["updatedPermissions"], json!([rule]));
    assert_eq!(wire["response"]["response"]["updatedInput"], req["request"]["input"]);
    rejected(&cmd(&mut a, choice), RejectReason::StaleApproval);
    assert!(input(&mut a, req).events.is_empty());
}

#[test]
fn review_questions_require_distinct_answer_keys() {
    let mut a = initialized();
    let req = ask(json!("dupe"), "AskUserQuestion", json!({"questions":[{"header":"First","question":"Which?"},{"header":"Second","question":"Which?"}]}));
    let out = input(&mut a, req);
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
    assert_eq!(parsed(&out.lines[0])["response"]["subtype"], "error");
}

#[test]
fn cancellation_deny_stop_and_question_answer() {
    let mut a = initialized();
    let req = ask(json!("n"), "ExitPlanMode", json!({"plan":"test"}));
    let out = input(&mut a, req.clone());
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::PlanProposed { .. })));
    let choice = answer(prompt(&out), ApprovalChoice::AllowOnce);
    let out = input(&mut a, json!({"type":"control_cancel_request","request_id":"n"}));
    assert!(matches!(out.events[0].event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
    assert!(input(&mut a, req).events.is_empty());
    rejected(&cmd(&mut a, choice), RejectReason::StaleApproval);
    let req = ask(json!("d"), "Bash", json!({"command":"echo hi"}));
    let out = input(&mut a, req);
    let denial = cmd(&mut a, answer(prompt(&out), ApprovalChoice::DenyAndStop));
    assert_eq!(parsed(&denial.lines[0])["response"]["response"]["interrupt"], true);
    let req = ask(json!("q"), "AskUserQuestion", json!({"questions":[{"header":"Title","question":"Which?","multiSelect":true,"options":[{"label":"A"},{"label":"B"}]}]}));
    let out = input(&mut a, req);
    let p = prompt(&out);
    assert!(matches!(&p.subject,ApprovalSubject::Questions(q) if q[0].multiple && q[0].choices.len()==2));
    let mut choice = answer(p, ApprovalChoice::Answer);
    assert!(matches!(cmd(&mut a, choice.clone()).events[0].event, AgentEvent::ApprovalReplyFailed { retryable: true, .. }));
    if let AgentCommand::ResolveApproval { answers, .. } = &mut choice {
        answers.0.insert("Which?".into(), vec!["A".into(), "B".into()]);
    }
    let out = cmd(&mut a, choice);
    assert_eq!(parsed(&out.lines[0])["response"]["response"]["updatedInput"]["answers"], json!({"Which?":"A, B"}));
}

#[test]
fn anonymous_first_party_probe_needs_both_login_and_usage_evidence() {
    let anonymous = json!({"apiProvider":"firstParty", "tokenSource":"none"});
    for (account, available, signed_out) in [
        (anonymous.clone(), false, true),
        (anonymous, true, false),
        (Value::Null, false, false),
        (json!({"apiProvider":"firstParty"}), false, false),
        (json!({"apiProvider":"firstParty", "tokenSource":"oauth"}), false, false),
        (json!({"apiProvider":"firstParty", "tokenSource":"none","apiKeySource":"env"}), false, false),
        (json!({"apiProvider":"firstParty", "tokenSource":"none","accountId":"a"}), false, false),
        (json!({"apiProvider":"firstParty", "tokenSource":"none","subscriptionType":"team"}), false, false),
        (json!({"apiProvider":"bedrock", "tokenSource":"none"}), false, false),
    ] {
        let mut a = ClaudeAdapter::account_only(CONNECTION, SESSION, spec());
        a.started(0, &mut Outbox::default());
        let init = reply(&mut a, &json!("init"), json!({"account":account,"capabilities":["get_usage_detached_v1"]}));
        assert!(init.lines.is_empty() && !init.account.iter().any(|e| matches!(e, AgentEvent::Quota(_))));
        let mut out = Outbox::default();
        a.refresh_account(2, &mut out);
        let request = parsed(&out.lines[0]);
        assert_eq!(request["request"]["subtype"], "get_usage");
        let result = reply(&mut a, &request["request_id"], json!({"rate_limits_available":available}));
        let [AgentEvent::Quota(seen)] = result.account.as_slice() else { panic!() };
        assert_eq!(seen.availability == QuotaAvailability::SignedOut, signed_out);
        assert!(result.lines.is_empty());
    }
}

#[test]
fn one_usage_read_at_a_time_nulls_and_offsets() {
    let mut a = initialized();
    let mut out = Outbox::default();
    a.refresh_account(123, &mut out);
    a.refresh_account(456, &mut out);
    assert_eq!(out.lines.len(), 1);
    let id = parsed(&out.lines[0])["request_id"].clone();
    let answer = reply(&mut a, &id, json!({"rate_limits":{"five_hour":null,"seven_day":{"utilization":null,"resets_at":null},"limits":null}}));
    let AgentEvent::Quota(q) = &answer.account[0] else { panic!() };
    assert_eq!(q.coverage, QuotaCoverage::Full { asked_ms: 123 });
    assert_eq!(q.buckets.len(), 1);
    assert_eq!(q.buckets[0].used_percent, None);
    assert_eq!(q.buckets[0].resets_at_ms, None);
    assert_eq!(q.blocked, None);
    a.refresh_account(789, &mut out);
    let next = parsed(&out.lines[1])["request_id"].clone();
    assert_ne!(next, id);
    let out = reply(&mut a, &next, json!({"rate_limits":{"five_hour":{"utilization":0.5,"resets_at":"1970-01-01T01:00:00.123+01:00"}}}));
    let AgentEvent::Quota(q) = &out.account[0] else { panic!() };
    assert_eq!(q.buckets[0].used_percent, Some(0.5));
    assert_eq!(q.buckets[0].resets_at_ms, Some(123));
}

#[test]
fn an_abandoned_usage_request_is_replaced_and_its_late_reply_is_ignored() {
    let mut a = initialized();
    let mut out = Outbox::default();
    a.refresh_account(500, &mut out);
    a.abandon_refresh();
    a.refresh_account(100, &mut out);
    assert_eq!(out.lines.len(), 2);
    let usage = json!({"rate_limits":{"five_hour":{"utilization":10}}});
    assert!(reply(&mut a, &parsed(&out.lines[0])["request_id"], usage.clone()).account.is_empty());
    let answer = reply(&mut a, &parsed(&out.lines[1])["request_id"], usage);
    assert!(matches!(answer.account.as_slice(), [AgentEvent::Quota(q)] if q.coverage == QuotaCoverage::Full { asked_ms: 100 }));
}

fn assistant(id: &str, content: Value) -> Value {
    json!({"type":"assistant","message":{"id":id,"content":content}})
}
fn tool(id: &str, name: &str, input: Value) -> Value {
    json!({"type":"tool_use","id":id,"name":name,"input":input})
}
fn result(id: &str, content: Value, data: Value) -> Value {
    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":content}]},"tool_use_result":data})
}

#[test]
fn nested_workers_scoped_approval_and_late_tool_result() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    let mut feed = |line| {
        for routed in input(&mut a, line).events {
            state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 2, scope: routed.scope, event: routed.event });
        }
    };
    feed(assistant("m", json!([tool("parent", "Agent", json!({"run_in_background":true}))])));
    feed(json!({"type":"system","subtype":"task_started","task_id":"a","task_type":"local_agent","tool_use_id":"parent"}));
    let mut nested = assistant("ma", json!([tool("nested", "Agent", json!({"description":"child"}))]));
    nested["parent_tool_use_id"] = "parent".into();
    feed(nested);
    let mut child = assistant("mb", json!([{"type":"text","text":"inner"},tool("op","Bash",json!({"command":"one\ntwo"}))]));
    child["parent_tool_use_id"] = "nested".into();
    feed(child);
    feed(ask(json!("q"), "Bash", json!({"command":"one\ntwo"})));
    feed(json!({"type":"result","subtype":"success"}));
    feed(assistant("next", json!([{"type":"text","text":"after"}])));
    feed(result("op", json!("result"), json!({"stdout":"out","stderr":"err","exitCode":3})));
    assert_eq!(state.workers().depth(&"nested".into()), 1);
    assert_eq!(state.status().approvals[0].worker, Some("nested".into()));
    assert_eq!(rows(state.stream(&"a".into()).unwrap()), ["SpawnAgent"]);
    let child = state.stream(&"nested".into()).unwrap();
    assert_eq!(rows(child), ["text", "Command"]);
    let Body::Work(work) = &child.live().nth(1).unwrap().body else { panic!() };
    assert_eq!(work.operations[0].operation.title, "one");
    assert_eq!(work.operations[0].result.exit_code, Some(3));
    assert_eq!(work.operations[0].output.text, "out\nerr");
    assert_eq!(work.operations[0].operation.invocation, Some(Invocation::Bash));
    assert_eq!(work.operations[0].result.streams, Some(CommandStreams { stdout_end: 3, stderr_start: 4 }));
    let done = input(&mut a, result("nested", json!("ok"), Value::Null));
    assert!(done.events.iter().any(|e| matches!(&e.event,AgentEvent::WorkerUpserted(w) if w.id.as_str()=="nested" && w.status==WorkerStatus::Completed)));
}

#[test]
fn an_inline_command_is_not_a_background_task_until_it_moves_there() {
    let mut a = initialized();
    let workers = |out: &Outbox| out.events.iter().filter(|event| matches!(event.event, AgentEvent::WorkerUpserted(_))).count();
    let start = |id: &str| json!({"type":"system","subtype":"task_started","task_id":id,"task_type":"local_bash","is_backgrounded":false,"description":"sleep"});
    let update = |patch: Value| json!({"type":"system","subtype":"task_updated","task_id":"x","patch":patch});
    assert_eq!(workers(&input(&mut a, start("x"))), 0);
    assert_eq!(workers(&input(&mut a, update(json!({"status":"completed"})))), 0);
    assert_eq!(workers(&input(&mut a, start("x"))), 0);
    assert_eq!(workers(&input(&mut a, update(json!({"is_backgrounded":true})))), 1);
}

#[test]
fn terminal_runs_and_stops_are_bound_to_kind_and_run() {
    let mut a = initialized();
    let snapshot = json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a","task_type":"local_agent","run_id":"A"},{"task_id":"b","task_type":"local_bash","run_id":"B"},{"task_id":"c","task_type":"local_bash","run_id":"C"}]});
    input(&mut a, snapshot.clone());
    let run = |id: &str, run| WorkerRun { id: id.into(), run };
    let stop = |confirmed| AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed };
    let out = cmd(&mut a, stop(vec![run("a", 1), run("b", 1), run("b", 1)]));
    assert_eq!(out.lines.len(), 1);
    assert_eq!(parsed(&out.lines[0])["request"]["task_id"], "b");
    input(&mut a, json!({"type":"system","subtype":"task_updated","task_id":"b","patch":{"status":"killed"}}));
    let out = input(&mut a, snapshot);
    assert!(matches!(&out.events[0].event,AgentEvent::WorkersRunning{kind:None,workers} if workers.len()==2));
    let out = input(&mut a, json!({"type":"system","subtype":"task_started","task_id":"b","run_id":"B2"}));
    assert!(matches!(&out.events[0].event,AgentEvent::WorkerUpserted(w) if w.run==2 && w.status==WorkerStatus::Running));
    assert!(input(&mut a, json!({"type":"system","subtype":"task_notification","task_id":"b","run_id":"B","status":"completed"})).events.is_empty());
    rejected(&cmd(&mut a, stop(vec![run("b", 1)])), RejectReason::StaleWorker);
    let out = cmd(&mut a, stop(vec![run("a", 1), run("b", 2), run("c", 1)]));
    assert_eq!(out.lines.len(), 2);
    assert!(out.lines.iter().all(|l| l.urgent));
    assert_ne!(parsed(&out.lines[0])["request_id"], parsed(&out.lines[1])["request_id"]);
}

#[test]
fn no_partials_late_result_replaces_only_its_original_operation() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for line in [
        assistant("id", json!([{"type":"text","text":"first"},tool("tool","Read",json!({"file_path":"x/y"}))])),
        assistant("id", json!([{"type":"text","text":"second"}])),
        json!({"type":"result","subtype":"success"}),
        assistant("next", json!([{"type":"text","text":"third"}])),
        result("tool", json!("late"), Value::Null),
    ] {
        for event in input(&mut a, line).events {
            state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 3, scope: event.scope, event: event.event });
        }
    }
    assert_eq!(rows(state.transcript()), ["text", "Read", "text", "text"]);
    let mut rows = state.transcript().live();
    assert!(matches!(&rows.next().unwrap().body,Body::Assistant{key,..} if key.as_str()=="c12/t1/id#0"));
    let Body::Work(w) = &rows.next().unwrap().body else { panic!() };
    assert_eq!(w.operations[0].output.text, "late");
    assert_eq!(w.operations[0].result.status, OperationStatus::Succeeded);
    assert!(matches!(&rows.next().unwrap().body,Body::Assistant{key,..} if key.as_str()=="c12/t1/id#2"));
}

#[test]
fn capped_input_diff_images_partial_output_and_plans() {
    let mut a = initialized();
    let huge = "界".repeat(100000);
    let out = input(&mut a, assistant("m", json!([tool("e", "Edit", json!({"file_path":"test.txt","new_string":huge})), tool("f", "WebFetch", json!({"url":"https://example.net:42/p"})), tool("mc", "mcp__demo__list", json!({}))])));
    let operations: Vec<_> = out.events.iter().filter_map(|e| if let AgentEvent::OperationStarted { operation, .. } = &e.event { Some(operation) } else { None }).collect();
    let value = operations[0].input.as_ref().unwrap();
    assert!(value.len() <= FIELD_BYTES && value.ends_with(TRUNCATED));
    assert_eq!(operations[1].title, "example.net");
    assert_eq!(operations[2].title, "demo / list");
    let out = input(&mut a, result("e", json!("ok"), json!({"structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":2,"lines":["-a",format!("+{huge}"),"+b"]}]})));
    let AgentEvent::OperationFinished { result: r, .. } = &out.events[0].event else { panic!() };
    assert_eq!((r.changes[0].removed, r.changes[0].added), (1, 2));
    let diff = r.changes[0].diff.as_ref().unwrap();
    assert!(diff.len() <= FIELD_BYTES && diff.ends_with(TRUNCATED));
    let out = input(&mut a, result("f", json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"eA=="}},{"type":"text","text":"part"}]), json!({"truncated":true})));
    assert!(matches!(&out.events[0].event,AgentEvent::ImageViewed{image:ImageSource::Encoded{bytes,..},operation:Some(_),..} if &**bytes==b"x"));
    assert!(matches!(&out.events[1].event,AgentEvent::OperationOutput{chunk,..} if &**chunk=="part"));
    assert!(matches!(&out.events[2].event,AgentEvent::OperationFinished{result,..} if result.output.is_none()));
    let out = input(&mut a, assistant("m2", json!([tool("p", "TodoWrite", json!({"todos":[{"content":"done","status":"completed"}]})), tool("list", "TaskList", json!({}))])));
    assert_eq!(out.events.len(), 1);
    assert!(matches!(&out.events[0].event,AgentEvent::Plan{steps,..} if steps[0].status==PlanStatus::Done));
    let out = input(&mut a, result("list", Value::Null, json!({"tasks":[{"id":"one","subject":"new","status":"pending"}]})));
    assert!(matches!(&out.events[0].event,AgentEvent::Plan{steps,..} if steps[0].text=="new"));
}

#[test]
fn diagnostics_errors_and_redaction() {
    let mut a = initialized();
    let mut out = Outbox::default();
    a.line(0, b"{", &mut out);
    a.line(1, b"bad", &mut out);
    assert_eq!(out.events.len(), 1);
    input(&mut a, json!({"type":"future"}));
    let out = input(&mut a, json!({"type":"control_request","request_id":4,"request":{"subtype":"unknown"}}));
    assert_eq!(parsed(&out.lines[0])["response"]["subtype"], "error");
    assert_eq!(a.unread(), crate::Unread { unknown: 2, malformed: 2 });
    let out = input(&mut a, json!({"type":"result","subtype":"error_during_execution","api_error_status":429}));
    assert!(out.account.is_empty());
    let out = input(&mut a, json!({"type":"result","subtype":"error_during_execution","api_error_status":429,"errors":["Usage limit reached"]}));
    assert!(matches!(&out.account[0],AgentEvent::Quota(q) if q.blocked==Some(true)));
    let out = input(&mut a, json!({"type":"result","is_error":true,"errors":["model not available"]}));
    assert!(matches!(&out.events.last().unwrap().event,AgentEvent::TurnEnded{outcome:TurnOutcome::Failed{message},..} if message.contains("Model")));
    let out = input(&mut a, json!({"type":"result","is_error":true,"api_error_status":401}));
    assert!(matches!(&out.account[0],AgentEvent::Quota(q) if q.availability==QuotaAvailability::SignedOut));
    let mut out = Outbox::default();
    a.exited(Some(1), "token private@example.invalid", &mut out);
    assert!(!format!("{out:?}").contains("private"));
    assert!(matches!(&out.events[0].event, AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. }));
    let mut a = initialized();
    let mut out = Outbox::default();
    a.exited(Some(2), "fatal error in /home/private: permission denied", &mut out);
    assert!(matches!(&out.events[0].event,AgentEvent::Disconnected{detail,..} if detail.contains("permissions") && detail.contains('2') && !detail.contains("private") && !detail.contains("fatal error")));
}

#[test]
fn assistant_error_snapshots_never_become_raw_chat_text() {
    let mut a = initialized();
    let out = input(&mut a, json!({"type":"assistant", "error":"authentication_failed", "message":{"id":"m", "content":[{"type":"text", "text":"API error: private /home/user/pass"}]}}));
    assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::Notice { text, .. } if text.contains("Sign in") && text.contains("Войдите"))));
    assert!(!format!("{out:?}").contains("private"));
    assert!(out.account.iter().any(|event| matches!(event,AgentEvent::Quota(q) if q.availability == QuotaAvailability::SignedOut)));
}

#[test]
fn failed_turn_explains_status_and_budget_without_echoing_details() {
    for (status, subtype, english, russian) in [
        (Some(413), "error", "HTTP 413", "вложения"),
        (Some(429), "error", "HTTP 429", "лимит"),
        (Some(529), "error", "HTTP 529", "временно недоступен"),
        (None, "error_max_turns", "turn limit", "лимита ходов"),
        (None, "error_max_budget_usd", "spending limit", "лимита расходов"),
        (None, "error", "Check the last action", "последнее действие"),
    ] {
        let mut a = initialized();
        let out = input(&mut a, json!({"type":"result","subtype":subtype,"is_error":true,"api_error_status":status,"errors":["private /home/user/pass"]}));
        let AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } = &out.events.last().unwrap().event else { panic!() };
        assert!(syntra_core::phrase::pick(message, false).contains(english), "{message}");
        assert!(syntra_core::phrase::pick(message, true).contains(russian), "{message}");
        assert!(!message.contains("private"));
    }
}

#[test]
fn interrupted_foreground_agent_does_not_leave_an_active_worker() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([tool("parent", "Agent", json!({}))])));
    let mut child = assistant("child", json!([{"type":"text","text":"hi"}]));
    child["parent_tool_use_id"] = "parent".into();
    input(&mut a, child);
    let out = input(&mut a, json!({"type":"result","terminal_reason":"aborted_streaming","is_error":true}));
    assert!(a.is_idle());
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::WorkerUpserted(w) if w.status==WorkerStatus::Stopped)));
    assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::TurnEnded { .. })).count(), 2);
}

#[test]
fn stale_snapshots_cannot_partially_advance_a_different_worker() {
    let mut a = initialized();
    let snapshot = |x: &str, y: &str| json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"x","run_id":x},{"task_id":"y","run_id":y}]});
    input(&mut a, snapshot("a", "b"));
    input(&mut a, snapshot("a", "b2"));
    assert!(input(&mut a, snapshot("a2", "b")).events.is_empty());
    let out = input(&mut a, snapshot("a", "b2"));
    assert!(matches!(&out.events[0].event,AgentEvent::WorkersRunning{workers,..} if workers[0].run==1 && workers[1].run==2));
}

#[test]
fn same_type_blocks_and_final_snapshot_are_matched_without_delta_replay() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for line in [
        json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"draft"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_start","index":3,"content_block":{"type":"text","text":"draft2"}}}),
        assistant("m", json!([{"type":"text","text":"first"},{"type":"text","text":"second"}])),
        json!({"type":"stream_event","event":{"type":"message_stop"}}),
    ] {
        for event in input(&mut a, line).events {
            state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 3, scope: event.scope, event: event.event });
        }
    }
    let texts: Vec<_> = state.transcript().live().filter_map(|b| if let Body::Assistant { key, text, complete: true, .. } = &b.body { Some((key.as_str(), text.as_str())) } else { None }).collect();
    assert_eq!(texts, [("c12/t1/m#1", "first"), ("c12/t1/m#3", "second")]);
}

#[test]
fn mode_suggestion_does_not_silently_change_the_next_message() {
    let mut a = initialized();
    let mut req = ask(json!("mode"), "Edit", json!({"file_path":"file","old_string":"a","new_string":"b"}));
    let change = json!({"type":"setMode","mode":"acceptEdits","destination":"session"});
    req["request"]["permission_suggestions"] = json!([change]);
    let out = input(&mut a, req);
    let response = cmd(&mut a, answer(prompt(&out), ApprovalChoice::AllowMode { mode: "acceptEdits".into(), destination: "session".into() }));
    assert_eq!(parsed(&response.lines[0])["response"]["response"]["updatedPermissions"], json!([change]));
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let next = cmd(&mut a, send("m", Default::default()));
    let line = parsed(&next.lines[0]);
    assert_eq!(line["request"], json!({"subtype":"set_permission_mode","mode":"default"}));
    let ok = reply(&mut a, &line["request_id"], json!({}));
    assert_eq!(ok.lines[0].message, Some("m".into()));
}

#[test]
fn review_changed_prompt_and_cancel_before_request() {
    let mut a = initialized();
    let first = input(&mut a, ask(json!(1), "Bash", json!({"command":"one"})));
    let allow = answer(prompt(&first), ApprovalChoice::AllowOnce);
    let conflict = input(&mut a, ask(json!(1), "Bash", json!({"command":"two"})));
    assert!(cmd(&mut a, allow).lines.is_empty());
    assert_eq!(parsed(&conflict.lines[0])["response"]["subtype"], "error");
    input(&mut a, json!({"type":"control_cancel_request","request_id":"1"}));
    assert!(input(&mut a, ask(json!("1"), "Bash", json!({"command":"three"}))).events.is_empty());
}

#[test]
fn review_no_hidden_permission_updates_or_truncated_grants() {
    let mut a = initialized();
    let mut req = ask(json!(1), "Bash", json!({"command":"test"}));
    req["request"]["permission_suggestions"] = json!([{"type":"setMode","destination":"session","mode":"acceptEdits","rules":[{"toolName":"Other"}]}]);
    let out = input(&mut a, req);
    assert_eq!(prompt(&out).options.len(), 3);
    let out = input(&mut a, ask(json!(2), "Bash", json!({"command":"x".repeat(FIELD_BYTES+1)})));
    assert_eq!(parsed(&out.lines[0])["response"]["subtype"], "error");
    let out = input(&mut a, ask(json!(3), "Edit", json!({"file_path":"file","old_string":"a","new_string":"b","replace_all":true})));
    assert!(prompt(&out).reason.as_deref().is_some_and(|s| s.contains("Replace all")));
}

#[test]
fn review_secret_does_not_escape_on_exit() {
    let mut a = initialized();
    let out = input(&mut a, ask(json!("secret"), "AskUserQuestion", json!({"questions":[{"question":"Q","secret":true}]})));
    let mut c = answer(prompt(&out), ApprovalChoice::Answer);
    if let AgentCommand::ResolveApproval { answers, .. } = &mut c {
        answers.0.insert("Q".into(), vec!["private-value".into()]);
    }
    let mut out = cmd(&mut a, c);
    a.exited(Some(1), "invalid answer private-value", &mut out);
    assert!(!format!("{out:?}").contains("private-value"));
}

#[test]
fn review_auth_requires_context() {
    for s in ["path /tmp/401/file", "localhost:401", "port 40112", "unauthorized path /etc", "C:/signed_out/data"] {
        assert!(!signed_out(s), "{s}");
    }
    for s in ["401", "HTTP 401 Unauthorized", "API Error: 401", "authentication_error", "Please run /login"] {
        assert!(signed_out(s), "{s}");
    }
}

#[test]
fn review_late_result_does_not_end_another_turn() {
    let mut a = initialized();
    input(&mut a, json!({"type":"result","result_index":0,"subtype":"success"}));
    input(&mut a, json!({"type":"system","subtype":"init"}));
    let old = input(&mut a, json!({"type":"result","result_index":0,"subtype":"success","uuid":"another"}));
    assert!(old.events.is_empty());
    rejected(&cmd(&mut a, send("busy", Default::default())), RejectReason::Busy);
}

#[test]
fn review_stop_before_empty_snapshot_and_late_delta() {
    let mut a = initialized();
    let delta = json!({"type":"stream_event","api_message_id":"m","event":{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"draft"}}});
    let out = input(&mut a, delta.clone());
    let AgentEvent::TextDelta { key, .. } = &out.events.last().unwrap().event else { panic!() };
    input(&mut a, json!({"type":"stream_event","api_message_id":"m","event":{"type":"content_block_stop","index":2}}));
    let final_text = input(&mut a, assistant("m", json!([{"type":"text","text":""}])));
    assert!(matches!(&final_text.events[0].event,AgentEvent::TextFinished{key:k,text} if k==key && text.is_empty()));
    assert!(input(&mut a, delta).events.is_empty());
}

#[test]
fn review_claude_block_keys_survive_resume() {
    let keys = |n| {
        let mut a = ClaudeAdapter::new(ConnectionId(n), SESSION, SessionSpec { open: Open::Resume("session".into()), ..spec() });
        let out = input(&mut a, assistant("m", json!([{"type":"text","text":"hello"},tool("op","Bash",json!({"command":"echo"}))])));
        out.events
            .into_iter()
            .filter_map(|r| match r.event {
                AgentEvent::TextFinished { key, .. } | AgentEvent::OperationStarted { key, .. } => Some(key),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = keys(1);
    assert_eq!(first.len(), 2);
    assert!(keys(2).iter().all(|k| !first.contains(k)));
}

#[test]
fn review_new_worker_run_retires_old_prompt() {
    let mut a = initialized();
    let start = |run| json!({"type":"system","subtype":"task_started","task_id":"a","task_type":"local_agent","run_id":run});
    input(&mut a, start("old"));
    let mut q = ask(json!("child"), "Bash", json!({"command":"date"}));
    q["request"]["agent_id"] = json!("a");
    let out = input(&mut a, q);
    let allow = answer(prompt(&out), ApprovalChoice::AllowOnce);
    input(&mut a, start("new"));
    assert!(cmd(&mut a, allow).lines.is_empty());
}

#[test]
fn review_unavailable_quota_has_no_numbers() {
    let mut a = initialized();
    let mut o = Outbox::default();
    a.refresh_account(0, &mut o);
    let out = reply(&mut a, &parsed(&o.lines[0])["request_id"], json!({"rate_limits_available":false,"rate_limits":{"five_hour":{"utilization":83}}}));
    assert!(matches!(&out.account[0],AgentEvent::Quota(q) if q.buckets.is_empty()));
}

#[test]
fn review_claude_100000_operations() {
    let mut a = initialized();
    for i in 0..100_000 {
        let id = i.to_string();
        let out = input(&mut a, assistant(&id, json!([tool(&id, "Bash", json!({"command":"date"}))])));
        assert!(matches!(out.events.last().map(|r| &r.event), Some(AgentEvent::OperationStarted { .. })), "operation {i}");
        let out = input(&mut a, result(&id, json!("ok"), Value::Null));
        assert!(matches!(out.events.last().map(|r| &r.event), Some(AgentEvent::OperationFinished { .. })));
    }
    assert!(a.calls.is_empty());
    assert!(a.streams[&Scope::Foreground].messages.len() <= LIMIT);
}

#[test]
fn review_foreground_worker_replaced_by_task_loses_old_scope() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([tool("parent", "Agent", json!({}))])));
    let mut child = assistant("child", json!([{"type":"text","text":"hi"}]));
    child["parent_tool_use_id"] = "parent".into();
    input(&mut a, child);
    input(&mut a, json!({"type":"system","subtype":"task_started","task_id":"a","tool_use_id":"parent","run_id":"new","task_type":"local_agent","is_backgrounded":true}));
    input(&mut a, json!({"type":"system","subtype":"task_notification","task_id":"a","status":"completed","run_id":"new"}));
    input(&mut a, json!({"type":"result","subtype":"success"}));
    assert!(a.is_idle());
}

#[test]
fn review_unknown_control_survives_unrelated_malformed_fields() {
    let mut a = initialized();
    let out = input(&mut a, json!({"type":"control_request","request_id":"r","request":{"subtype":"future"},"status":true,"event":null}));
    assert_eq!(parsed(&out.lines[0])["response"]["request_id"], "r");
}

#[test]
fn review_wrong_permission_ack_is_a_refusal() {
    let mut a = initialized();
    let o = cmd(&mut a, send("m", ProviderSettings { permissions: PermissionMode::Plan, ..Default::default() }));
    let o = reply(&mut a, &parsed(&o.lines[0])["request_id"], json!({"mode":"acceptEdits"}));
    assert!(o.lines.is_empty());
    rejected(&o, RejectReason::Refused);
}

#[test]
fn review_background_turn_invalidates_send_awaiting_settings() {
    let mut a = initialized();
    let o = cmd(&mut a, send("m", ProviderSettings { model: Some("opus".into()), ..Default::default() }));
    input(&mut a, json!({"type":"system","subtype":"init"}));
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let ack = reply(&mut a, &parsed(&o.lines[0])["request_id"], json!({}));
    assert!(ack.lines.is_empty());
}

#[test]
fn review_exit_plan_displays_requested_access() {
    let mut a = initialized();
    let out = input(&mut a, ask(json!(1), "ExitPlanMode", json!({"plan":"change","allowedPrompts":[{"tool":"Bash","prompt":"run checks"}]})));
    assert!(matches!(&prompt(&out).subject,ApprovalSubject::Tool{input,..} if input.contains("run checks")));
}

#[test]
fn review_claude_offer_matrix_sends_one_exact_update() {
    let updates = json!([{"type":"addRules","destination":"session","rules":[{"toolName":"Bash"}],"behavior":"allow"},{"type":"addDirectories","directories":["work"],"destination":"projectSettings"},{"type":"setMode","mode":"acceptEdits","destination":"session"}]);
    for index in 0..6 {
        let mut a = initialized();
        let mut req = ask(json!("17"), "Bash", json!({"command":"date"}));
        req["request"]["permission_suggestions"] = updates.clone();
        let out = input(&mut a, req);
        let q = prompt(&out);
        assert_eq!(q.options.len(), 6);
        let reply = cmd(&mut a, answer(q, q.options[index].kind.clone()));
        let wire = parsed(&reply.lines[0]);
        assert_eq!(wire["response"]["request_id"], "17");
        let body = &wire["response"]["response"];
        match index {
            0 => assert_eq!(body, &json!({"behavior":"allow","updatedInput":{"command":"date"}})),
            1..=3 => assert_eq!(body, &json!({"behavior":"allow","updatedInput":{"command":"date"},"updatedPermissions":[updates[index-1]]})),
            _ => {
                assert_eq!(body["behavior"], "deny");
                assert_eq!(body["interrupt"] == true, index == 5);
            }
        }
    }
}

#[test]
fn review_malformed_control_response_does_not_disconnect() {
    let mut a = adapter();
    let mut out = Outbox::default();
    a.started(1, &mut out);
    input(&mut a, json!({"type":"control_response","response":{"request_id":"init"}}));
    let out = reply(&mut a, &json!("init"), json!({}));
    assert!(matches!(out.events.first().map(|r| &r.event), Some(AgentEvent::Ready(_))));
}

#[test]
fn review_effort_change_waits_for_control_success() {
    let mut a = initialized();
    let settings = ProviderSettings { effort: Some("high".into()), ..Default::default() };
    let out = cmd(&mut a, send("m", settings.clone()));
    let wire = parsed(&out.lines[0]);
    assert_eq!(wire["request"], json!({"subtype":"apply_flag_settings","settings":{"effortLevel":"high"}}));
    let refusal = input(&mut a, json!({"type":"control_response","response":{"request_id":wire["request_id"],"subtype":"error","error":"unsupported"}}));
    rejected(&refusal, RejectReason::Refused);
    assert!(refusal.lines.is_empty());
    let next = cmd(&mut a, send("n", settings));
    let ok = reply(&mut a, &parsed(&next.lines[0])["request_id"], json!({}));
    assert_eq!(ok.lines[0].message, Some("n".into()));
}

#[test]
fn review_inline_promoted_by_snapshot_finishes_normally() {
    let mut a = initialized();
    input(&mut a, json!({"type":"system","subtype":"task_started","task_id":"x","task_type":"local_bash","is_backgrounded":false}));
    input(&mut a, json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"x","task_type":"local_bash"}]}));
    let out = input(&mut a, json!({"type":"system","subtype":"task_notification","task_id":"x","status":"completed"}));
    assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::WorkerUpserted(w) if w.status==WorkerStatus::Completed)));
    assert!(!a.workers.active());
}

#[test]
fn review_stderr_does_not_expose_credentials() {
    let mut a = initialized();
    let mut out = Outbox::default();
    a.exited(Some(2), "request failed: Authorization: Bearer synthetic-value", &mut out);
    assert!(!format!("{out:?}").contains("synthetic-value"));
}

#[test]
fn review_approval_cannot_hide_text_as_translation() {
    let mut a = initialized();
    let out = input(&mut a, ask(json!("a"), "Bash", json!({"command":"date\u{1e}one\u{1f}two\u{1e}"})));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
}

#[test]
fn review_completed_inline_commands_do_not_exhaust_the_inline_set() {
    let mut a = initialized();
    for n in 0..=LIMIT {
        let id = n.to_string();
        for (subtype, status) in [("task_started", "running"), ("task_notification", "completed")] {
            let out = input(&mut a, json!({"type":"system","subtype":subtype,"task_id":id,"task_type":"local_bash","is_backgrounded":false,"status":status}));
            assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::WorkerUpserted(_) | AgentEvent::Disconnected { .. })));
        }
    }
}

#[test]
fn review_inline_capacity_never_makes_a_foreground_command_stoppable() {
    let mut a = initialized();
    for n in 0..=LIMIT {
        let out = input(&mut a, json!({"type":"system","subtype":"task_started","task_id":n.to_string(),"task_type":"local_bash","is_backgrounded":false}));
        assert!(!out.events.iter().any(|e| matches!(&e.event,AgentEvent::WorkerUpserted(w) if w.can_stop)));
    }
}

#[test]
fn an_account_check_runs_no_hooks_servers_or_history() {
    let spec = SessionSpec { cwd: TargetPath { target: Target::Local, path: "".into() }, settings: ProviderSettings::default(), open: Open::New { wanted: "a".into() } };
    let args = ClaudeAdapter::account_only(ConnectionId(1), SessionId(1), spec.clone()).launch().args;
    assert!(args.iter().any(|a| a.contains("disableAllHooks")) && args.iter().any(|a| a == "--strict-mcp-config") && args.iter().any(|a| a == "--no-session-persistence"));
    let args = ClaudeAdapter::new(ConnectionId(1), SessionId(1), spec).launch().args;
    assert!(!args.iter().any(|a| a.contains("disableAllHooks") || a == "--strict-mcp-config" || a == "--no-session-persistence"));
}

#[test]
fn commands_come_only_from_the_provider_and_only_for_the_main_chat() {
    fn listed(out: &Outbox) -> Vec<Vec<String>> {
        out.events.iter().filter_map(|r| if let AgentEvent::CommandsListed { names } = &r.event { Some(names.clone()) } else { None }).collect()
    }
    let mut a = adapter();
    let mut out = Outbox::default();
    a.started(0, &mut out);
    let id = parsed(&out.lines[0])["request_id"].clone();
    let out = reply(&mut a, &id, json!({"commands":[{"name":"review"},{"name":"compact"},{"name":"wrong\nargs"},{"name":""}],"models":[]}));
    assert_eq!(listed(&out), [["compact", "review"]]);
    let out = input(&mut a, json!({"type":"system","subtype":"init","session_id":"s","slash_commands":["help","help"],"terminal_slash_commands":["terminal"]}));
    assert_eq!(listed(&out), [["help"]]);
    let out = input(&mut a, json!({"type":"system","subtype":"commands_changed","session_id":"s","commands":[{"name":"explain"}]}));
    assert_eq!(listed(&out), [["explain"]]);
    let out = input(&mut a, json!({"type":"system","subtype":"commands_changed","session_id":"s","parent_tool_use_id":"child","commands":[{"name":"hidden"}]}));
    assert!(listed(&out).is_empty());
    let out = input(&mut a, json!({"type":"assistant","slash_commands":["bad"],"message":{"id":"m","content":[]}}));
    assert!(listed(&out).is_empty());
}

#[test]
fn reused_tool_ids_do_not_replace_the_previous_turn() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for command in ["first", "second"] {
        for line in [assistant("m", json!([tool("op", "Bash", json!({"command":command}))])), result("op", json!(command), Value::Null), json!({"type":"result","subtype":"success"})] {
            for event in input(&mut a, line).events {
                assert!(state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 2, scope: event.scope, event: event.event }));
            }
        }
    }
    let records: Vec<_> = state
        .transcript()
        .live()
        .filter_map(|block| match &block.body {
            Body::Work(group) => Some(group.operations.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0].key, records[1].key);
    for (record, name) in records.iter().zip(["first", "second"]) {
        assert_eq!(record.operation.title, name);
        assert_eq!(record.output.text, name);
    }
}

#[test]
fn reused_tool_approval_before_snapshot_belongs_to_the_new_turn() {
    let mut a = initialized();
    let old = input(&mut a, assistant("m", json!([tool("op", "Bash", json!({"command":"date"}))])));
    let AgentEvent::OperationStarted { key: first, .. } = &old.events.last().unwrap().event else { panic!() };
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let stale = input(&mut a, ask(json!("old"), "Bash", json!({"command":"date"})));
    assert!(stale.events.is_empty());
    assert_eq!(parsed(&stale.lines[0])["response"]["subtype"], "error");
    let next = input(&mut a, json!({"type":"system","subtype":"init"}));
    let AgentEvent::TurnStarted { turn, .. } = &next.events.last().unwrap().event else { panic!() };
    let question = input(&mut a, ask(json!("new"), "Bash", json!({"command":"pwd"})));
    assert!(question.lines.is_empty());
    let approval = prompt(&question);
    let reply = cmd(&mut a, answer(approval, ApprovalChoice::Deny));
    assert_eq!(reply.lines[0].only_during.as_ref(), Some(turn));
    assert_eq!(parsed(&reply.lines[0])["response"]["request_id"], "new");
    let start = input(&mut a, assistant("n", json!([tool("op", "Bash", json!({"command":"pwd"}))])));
    let AgentEvent::OperationStarted { key, .. } = &start.events[0].event else { panic!() };
    assert_ne!(key, first);
    assert_eq!(approval.operation.as_ref(), Some(key));
    let end = input(&mut a, result("op", json!("denied"), Value::Null));
    assert!(matches!(&end.events[0].event, AgentEvent::OperationFinished { key: finished, result } if finished == key && result.status == OperationStatus::Denied));
}

#[test]
fn duplicate_between_turns_cannot_complete_a_future_tool_with_the_same_id() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for line in [
        assistant("m", json!([tool("op", "Bash", json!({"command":"date"}))])),
        result("op", json!("old"), Value::Null),
        json!({"type":"result","subtype":"success"}),
        result("op", json!("old"), Value::Null),
        assistant("n", json!([tool("op", "Bash", json!({"command":"pwd"}))])),
        result("op", json!("new"), Value::Null),
    ] {
        for routed in input(&mut a, line).events {
            assert!(state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 2, scope: routed.scope, event: routed.event }));
        }
    }
    let Body::Work(group) = &state.transcript().live().last().unwrap().body else { panic!() };
    let latest = group.operations.last().unwrap();
    assert_eq!(latest.operation.title, "pwd");
    assert_eq!(latest.output.text, "new");
}

#[test]
fn early_tool_result_and_reuse_after_a_missing_result() {
    let mut a = initialized();
    let first = input(&mut a, assistant("m", json!([tool("op", "Bash", json!({"command":"date"}))])));
    input(&mut a, json!({"type":"result","subtype":"success"}));
    let second = input(&mut a, assistant("m", json!([tool("op", "Bash", json!({"command":"pwd"}))])));
    let keys: Vec<_> = [first, second]
        .into_iter()
        .flat_map(|out| out.events)
        .filter_map(|r| match r.event {
            AgentEvent::OperationStarted { key, .. } => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1]);
    let early = input(&mut a, result("another", json!("ok"), Value::Null));
    let start = input(&mut a, assistant("n", json!([tool("another", "Bash", json!({"command":"date"}))])));
    assert!(matches!((&early.events[0].event, &start.events[0].event), (AgentEvent::OperationFinished {key: a, ..},AgentEvent::OperationStarted {key: b,..}) if a == b));
}

#[test]
fn missing_conversation_does_not_expose_the_resume_key() {
    let mut adapter = ClaudeAdapter::new(CONNECTION, SESSION, SessionSpec { open: Open::Resume("gone".into()), ..spec() });
    let mut out = Outbox::default();
    adapter.exited(Some(1), "No conversation found with session ID: gone.", &mut out);
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::Disconnected { reason:DisconnectReason::MissingHistory,detail,.. } if detail.is_empty())));
}

#[test]
fn background_assignment_uses_native_task_not_tool_id() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([tool("parent-call", "Agent", json!({"description":"review","prompt":"Check tests","run_in_background":true}))])));
    let event = json!({"type":"system","subtype":"task_started","task_id":"native","tool_use_id":"parent-call","run_id":"run","task_type":"local_agent","is_backgrounded":true});
    let out = input(&mut a, event.clone());
    assert!(out.events.iter().any(|e| e.scope == Scope::Worker("native".into()) && matches!(&e.event,AgentEvent::UserMessage { text, .. } if text.as_ref() == "Check tests")));
    assert!(!input(&mut a, event).events.iter().any(|e| matches!(e.event, AgentEvent::UserMessage { .. })));
    let mut child = assistant("answer", json!([{"type":"text","text":"done"}]));
    child["parent_tool_use_id"] = "parent-call".into();
    let out = input(&mut a, child);
    assert!(out.events.iter().any(|e| e.scope == Scope::Worker("native".into()) && matches!(&e.event, AgentEvent::TextFinished { text, .. } if text.as_ref() == "done")));
}

#[test]
fn discovery_aliases_preserve_canonical_request_and_reported_model() {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    let out = reply(
        &mut a,
        &json!("init"),
        json!({"models":[
            {"value":"default","resolvedModel":"opaque-id","displayName":"Default (recommended)"},
            {"value":"opus","resolvedModel":"opaque-id","displayName":"Opus 5.6","supportedEffortLevels":["medium","high"]},
            {"value":"future","resolvedModel":"never-seen","displayName":"Future 8"}
        ]}),
    );
    let AgentEvent::ModelsListed { models } = &out.account[0] else { panic!() };
    assert_eq!(models.len(), 2);
    assert!(models[0].is_default);
    assert_eq!(models[0].aliases, ["opus"]);
    assert_eq!(ModelInfo::lookup(models, Some("future")).unwrap().id, "never-seen");
    let requested = syntra_core::records::Settings::default().for_new_chat(ProviderKind::Claude, models);
    assert_eq!(requested.model.as_deref(), Some("opaque-id"));
    let out = cmd(&mut a, send("test", requested));
    let wire = parsed(&out.lines[0]);
    assert_eq!(wire["request"], json!({"subtype":"set_model","model":"opaque-id"}));
    let out = reply(&mut a, &wire["request_id"], json!({"model":"opaque-id"}));
    let wire = parsed(&out.lines[0]);
    assert_eq!(wire["request"]["settings"]["effortLevel"], "high");
    reply(&mut a, &wire["request_id"], json!({}));
    let out = input(&mut a, json!({"type":"system","subtype":"init","model":"provider-selected"}));
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::EffectiveModel(id) if id=="provider-selected")));
}

#[test]
fn effort_rejection_reports_last_accepted_and_does_not_send_text() {
    let mut a = initialized();
    let out = cmd(&mut a, send("attempt", ProviderSettings { effort: Some("high".into()), ..Default::default() }));
    let wire = parsed(&out.lines[0]);
    let out = input(&mut a, json!({"type":"control_response","response":{"request_id":wire["request_id"],"subtype":"error","error":"unsupported"}}));
    assert!(out.lines.is_empty());
    assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::TuningRejected{requested,accepted} if requested.effort.as_deref()==Some("high") && accepted.effort.is_none())));
}

#[test]
fn turn_usage_uses_result_not_session_or_context_and_only_prices_metered_api() {
    for (provider, subscription, source, basis, input_count, price) in [
        ("firstParty", None, "ANTHROPIC_API_KEY", "list", 10, Some(1234)),
        ("firstParty", None, "ANTHROPIC_API_KEY", "list", 19, Some(1234)),
        ("firstParty", Some("pro"), "ANTHROPIC_API_KEY", "list", 10, None),
        ("firstParty", None, "unknown", "list", 10, None),
        ("firstParty", None, "ANTHROPIC_API_KEY", "unknown", 10, None),
        ("proxy", None, "ANTHROPIC_API_KEY", "list", 10, None),
    ] {
        let mut a = adapter();
        a.started(0, &mut Outbox::default());
        reply(&mut a, &json!("init"), json!({"account":{"apiProvider":provider,"subscriptionType":subscription,"tokenSource":"none","apiKeySource":source}}));
        let result = json!({"type":"result","subtype":"success","result_index":4,
        "usage":{"input_tokens":10,"cache_read_input_tokens":3,"cache_creation_input_tokens":5,"output_tokens":4,"iterations":[{"input_tokens":2,"output_tokens":1}]},
        "modelUsage":{"m":{"inputTokens":8500,"costUSD":4.0}},"total_cost_usd":33.0,
        "model_usage_since_last_result":{"m":{"provider":"firstParty","costBasis":basis,"costUSD":0.001234,"inputTokens":input_count,"cacheReadInputTokens":3,"cacheCreationInputTokens":5,"outputTokens":4}}});
        let out = input(&mut a, result.clone());
        let Some(AgentEvent::TurnUsage { usage, turn }) = out.events.iter().map(|e| &e.event).find(|e| matches!(e, AgentEvent::TurnUsage { .. })) else { panic!() };
        assert_eq!(*usage, TurnUsage { input: Some(input_count + 8), output: Some(4), cached_input: Some(3), cache_write: Some(5), api_list_usd_micros: price, main_agent_tokens: Some(22), usage_source: Some(UsageSource::ModelTotals), ..Default::default() });
        assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::TurnEnded{turn:id,..} if id==turn)));
        assert!(input(&mut a, result).events.is_empty());
    }
}

#[test]
fn context_uses_the_last_message_and_only_an_unambiguous_model_window() {
    let mut a = initialized();
    let models = json!({"a":{"contextWindow":100}, "b":{"contextWindow":200,"canonicalModel":"current"}});
    let result = json!({"type":"result","subtype":"success","usage":{"input_tokens":800,"iterations":[{"input_tokens":5},{"input_tokens":40,"output_tokens":2,"cache_read_input_tokens":7,"cache_creation_input_tokens":1}]},"modelUsage":models});
    let context = |out: Outbox| {
        assert!(out.lines.is_empty());
        out.events.into_iter().find_map(|r| match r.event {
            AgentEvent::Context(usage) => Some(usage),
            _ => None,
        })
    };
    assert_eq!(context(input(&mut a, result.clone())), Some(ContextUsage { used_tokens: 50, window_tokens: None }));
    for (model, expected) in [("current", Some(200)), ("b", Some(200)), ("a", Some(100)), ("else", None)] {
        input(&mut a, json!({"type":"assistant","message":{"id":"m","model":model,"usage":{"input_tokens":10}}}));
        assert_eq!(context(input(&mut a, result.clone())), Some(ContextUsage { used_tokens: 50, window_tokens: expected }));
    }
    input(&mut a, json!({"type":"assistant","message":{"id":"m","model":"a","usage":{"input_tokens":32,"output_tokens":4}}}));
    let aggregate = json!({"type":"result","subtype":"success","usage":{"input_tokens":800},"modelUsage":{"a":{"contextWindow":0}}});
    assert_eq!(context(input(&mut a, aggregate.clone())), Some(ContextUsage { used_tokens: 36, window_tokens: None }));
    input(&mut a, json!({"type":"assistant","message":{"id":"m","model":"a","usage":{"input_tokens":40}}}));
    input(&mut a, json!({"type":"system","subtype":"compact_boundary"}));
    assert!(input(&mut a, aggregate).events.iter().any(|r| matches!(r.event, AgentEvent::ContextUnavailable)));
}

#[test]
fn compacted_turn_only_uses_usage_from_an_assistant_after_the_boundary() {
    let mut a = initialized();
    let result = json!({"type":"result","subtype":"success","usage":{"iterations":[{"input_tokens":40}]},"modelUsage":{"a":{"contextWindow":100}}});
    for fresh in [false, true] {
        input(&mut a, json!({"type":"assistant","message":{"id":"before","model":"a","usage":{"input_tokens":40}}}));
        input(&mut a, json!({"type":"system","subtype":"compact_boundary"}));
        if fresh {
            input(&mut a, json!({"type":"assistant","message":{"id":"after","model":"a","usage":{"input_tokens":8}}}));
        }
        let out = input(&mut a, result.clone());
        let usage = out.events.iter().find_map(|e| match &e.event {
            AgentEvent::Context(usage) => Some(*usage),
            _ => None,
        });
        assert_eq!(usage, fresh.then_some(ContextUsage { used_tokens: 8, window_tokens: Some(100) }));
        assert_eq!(out.events.iter().any(|e| matches!(e.event, AgentEvent::ContextUnavailable)), !fresh);
    }
    let out = input(&mut a, result);
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::Context(ContextUsage { used_tokens: 40, window_tokens: Some(100) }))));
}

#[test]
fn turn_files_use_successful_structured_edits_not_claude_input_paths() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for (id, failed, path) in [("a", false, "confirmed"), ("b", true, "failed"), ("c", false, "manual")] {
        for v in [
            json!({"type":"assistant","message":{"id":id,"content":[{"type":"tool_use","id":id,"name":"Edit","input":{"file_path":"requested"}}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"is_error":failed}]},"tool_use_result":{"filePath":path,"userModified":path == "manual","structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-a","+b"]}]}}),
        ] {
            for event in input(&mut a, v).events {
                state.apply(SessionEvent { session: event.session, connection: CONNECTION, at_ms: 1, scope: event.scope, event: event.event });
            }
        }
    }
    let files = &state.status().turn_files.as_ref().unwrap().files;
    assert_eq!(files.len(), 1);
    assert!(files.contains_key("confirmed"));
}

#[test]
fn captured_images_use_claude_image_result_once_and_ignore_failed_or_textual_reads() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([tool("r1", "Read", json!({"file_path":"one.png"})), tool("r2", "Read", json!({"file_path":"two.png"})), tool("r3", "Read", json!({"file_path":"three.png"}))])));
    let data = json!({"type":"image","file":{"base64":"eA==","type":"image/png"}});
    let out = input(&mut a, result("r1", json!(""), data.clone()));
    assert!(matches!(&out.events[0].event,AgentEvent::ImageViewed{image:ImageSource::Encoded{bytes,..},operation:Some(_),..} if &**bytes==b"x"));
    let out = input(&mut a, result("r2", json!([{"type":"image","source":{"data":"eQ==","media_type":"image/png"}}]), data.clone()));
    assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::ImageViewed { .. })).count(), 1);
    let mut failed = result("r3", json!([{"type":"image","source":{"data":"eQ==","media_type":"image/png"}}]), data);
    failed["message"]["content"][0]["is_error"] = json!(true);
    let out = input(&mut a, failed);
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ImageViewed { .. })));
    let out = input(&mut a, result("no-tool", json!("![unverified](text.png)"), json!({"path":"unsafe.png"})));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::ImageViewed { .. })));
}

#[test]
fn feedback22_retry_notices_require_the_same_live_session_and_confirmed_reply() {
    let mut a = initialized();
    let session = a.external.as_str().to_owned();
    let retry = json!({"type":"system","subtype":"api_retry","session_id":session,"attempt":1,"error_status":null});
    let start = json!({"type":"stream_event","session_id":session,"event":{"type":"message_start","message":{"id":"m"}}});
    let success = json!({"type":"result","subtype":"success","session_id":session});
    let recovered = |out: Outbox| out.events.iter().filter(|e| matches!(e.event, AgentEvent::Notice { severity: Severity::Recovered, .. })).count();
    assert!(input(&mut a, retry.clone()).events.is_empty());
    assert_eq!(recovered(input(&mut a, start.clone())), 0);
    for _ in 0..2 {
        assert!(input(&mut a, retry.clone()).events.iter().any(|e| matches!(e.event, AgentEvent::Notice { severity: Severity::Warning, .. })));
        assert!(input(&mut a, retry.clone()).events.is_empty());
        let mut other = start.clone();
        other["session_id"] = json!("foreign");
        let current = a.turn(&Scope::Foreground).cloned();
        assert!(current.is_some());
        assert!(input(&mut a, other).events.is_empty());
        assert!(input(&mut a, json!({"type":"result","subtype":"success","session_id":"foreign","num_turns":3})).events.is_empty());
        assert_eq!(a.turn(&Scope::Foreground), current.as_ref());
        assert_eq!(recovered(input(&mut a, start.clone())), 1);
        assert_eq!(recovered(input(&mut a, start.clone())), 0);
    }
    input(&mut a, retry.clone());
    a.interrupt = a.turn(&Scope::Foreground).cloned();
    assert_eq!(recovered(input(&mut a, success)), 0);
    assert!(input(&mut a, retry).events.is_empty());
}

#[test]
fn foreground_agent_and_named_task_represent_one_execution() {
    let mut a = initialized();
    let mut state = SessionState::new(SESSION, Default::default());
    state.connecting(CONNECTION);
    for line in [
        assistant("m", json!([tool("parent", "Agent", json!({"description":"W50 independent validation"}))])),
        json!({"type":"system","subtype":"task_started","task_id":"real-task","task_type":"local_agent","tool_use_id":"parent","description":"W50 independent validation"}),
        json!({"type":"system","subtype":"task_notification","task_id":"real-task","status":"completed","summary":"ok"}),
    ] {
        for routed in input(&mut a, line).events {
            state.apply(SessionEvent { session: SESSION, connection: CONNECTION, at_ms: 2, scope: routed.scope, event: routed.event });
        }
    }
    assert_eq!(state.workers().all().len(), 1, "{:?}", state.workers());
    assert_eq!(state.workers().get(&"real-task".into()).unwrap().status, WorkerStatus::Completed);
}

#[test]
fn informational_warnings_are_filtered_scoped_and_do_not_acknowledge_messages() {
    let mut a = initialized();
    let mut banner = json!({"type":"system","subtype":"informational","session_id":"other","level":"warning","content":"MCP server failed to start. File: /fixture/start"});
    assert!(input(&mut a, banner.clone()).events.is_empty());
    banner["session_id"] = json!(a.external.as_str());
    let o = input(&mut a, banner.clone());
    assert_eq!(o.events.len(), 1);
    assert!(matches!(&o.events[0].event, AgentEvent::Notice{severity:Severity::Warning,text,detail:Some(detail)} if text.contains("MCP") && text.contains("проверьте") && detail.contains("failed to start")));
    assert!(!format!("{o:?}").contains("fixture"));
    assert!(input(&mut a, banner.clone()).events.is_empty());
    banner["level"] = json!("info");
    assert!(input(&mut a, banner.clone()).events.is_empty());
    banner["prevent_continuation"] = json!(true);
    let o = input(&mut a, banner.clone());
    assert!(matches!(&o.events[0].event, AgentEvent::Notice{text,..} if text.contains("остановлен")));
    a.secret_sent = true;
    banner["content"] = json!("Sensitive words are here");
    let o = input(&mut a, banner);
    assert!(!format!("{o:?}").contains("Sensitive words"));
    assert!(a.turn(&Scope::Foreground).is_none());
}

#[test]
fn api_retry_reports_status_attempt_and_delay_but_not_raw_diagnostic_fields() {
    let mut a = initialized();
    let session = a.external.as_str().to_owned();
    input(&mut a, json!({"type":"system","subtype":"init","session_id":session}));
    let o = input(&mut a, json!({"type":"system","subtype":"api_retry","session_id":session,"attempt":3,"error_status":529,"retry_delay_ms":4200,"error":{"message":"Authorization: Bearer synthetic-value"}}));
    assert!(matches!(&o.events[0].event, AgentEvent::Notice{severity:Severity::Warning,text,detail:Some(detail)} if text.contains("HTTP 529") && text.contains("перегружен") && detail.contains("4200") && detail.contains('3')));
    assert!(!format!("{o:?}").contains("synthetic-value"));
}

#[test]
fn exit_during_a_turn_leaves_one_unknown_record() {
    let mut a = initialized();
    let sent = cmd(&mut a, AgentCommand::Compact);
    let began = input(&mut a, json!({"type":"system","subtype":"init"}));
    let mut exited = Outbox::default();
    a.exited(Some(1), "", &mut exited);
    crate::tests::assert_exit_closes_the_turn_once(SESSION, CONNECTION, vec![sent, began, exited]);
}
