#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::session::{Resume, SessionState};
use syntra_core::transcript::Body;
use syntra_core::target::TargetPath;

mod questions;
mod calls;
mod retired;
mod warnings;
mod limits;

const SID: SessionId = SessionId(1);
const CONN: ConnectionId = ConnectionId(7);
const RUN: &[u8] = include_bytes!("../../fixtures/codex/run1.jsonl");

fn spec(open: Open) -> SessionSpec {
    SessionSpec { open, settings: ProviderSettings::default(), cwd: TargetPath { target: Target::Local, path: "/project".into() } }
}

fn new_chat() -> SessionSpec {
    spec(Open::New { wanted: "ignored".into() })
}

#[test]
fn detached_server_uses_target_home_and_attached_server_keeps_project_directory() {
    let mut adapter = CodexAdapter::new(CONN, Target::Local);
    assert!(adapter.launch().cwd.is_empty());
    adapter.attach(SID, new_chat(), &mut Outbox::default());
    assert_eq!(adapter.launch().cwd, "/project");
}

fn parse(line: &crate::Line) -> Value {
    serde_json::from_slice(&line.bytes).unwrap()
}

fn feed(a: &mut CodexAdapter, out: &mut Outbox, v: Value) {
    a.line(80, &serde_json::to_vec(&v).unwrap(), out)
}

fn initialized(spec: SessionSpec) -> (CodexAdapter, Outbox) {
    let mut a = CodexAdapter::new(CONN, Target::Local);
    let mut o = Outbox::default();
    a.attach(SID, spec, &mut o);
    a.started(10, &mut o);
    assert_eq!(parse(&o.lines[0])["params"]["capabilities"]["experimentalApi"], true);
    feed(&mut a, &mut o, json!({"id":1,"result":{}}));
    (a, o)
}

fn ready() -> (CodexAdapter, Outbox) {
    let (mut a, mut o) = initialized(new_chat());
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"model":"m","reasoningEffort":"high"}}));
    assert!(matches!(&o.events[0].event,AgentEvent::Ready(r) if r.external_id.as_str()=="main" && r.settings.effort.as_deref()==Some("high")));
    (a, Outbox::default())
}

fn send() -> AgentCommand {
    AgentCommand::Send {
        message: "client".into(),
        text: "hello".into(),
        attachments: vec![],
        settings: ProviderSettings { opencode_agent: None, resume_window: None, awaiting_catalog: false, model: Some("m".into()), effort: Some("low".into()), permissions: PermissionMode::AcceptEdits, fast: false },
    }
}

fn turn(thread: &str, id: &str, status: &str) -> Value {
    let method = if status == "inProgress" { "turn/started" } else { "turn/completed" };
    json!({"method":method,"params":{"threadId":thread,"turn":{"id":id,"status":status}}})
}

fn item(thread: &str, turn: &str, done: bool, item: Value) -> Value {
    let method = if done { "item/completed" } else { "item/started" };
    json!({"method":method,"params":{"threadId":thread,"turnId":turn,"item":item}})
}

fn apply(o: Outbox) -> SessionState {
    let mut state = SessionState::new(SID, Resume::default());
    state.connecting(CONN);
    for routed in o.events {
        state.apply(SessionEvent { session: routed.session, scope: routed.scope, connection: CONN, at_ms: 100, event: routed.event });
    }
    state
}

#[test]
fn failed_parent_with_two_children_and_an_unfinished_command_settles_in_either_order() {
    use syntra_core::failure::FailureKind;
    for parent_first in [true, false] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
        feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"owner","rateLimits":{}}}));
        feed(&mut a, &mut o, turn("main", "a", "inProgress"));
        for id in ["one", "two"] {
            feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":id,"parentThreadId":"main"}}}));
            feed(&mut a, &mut o, turn(id, "child", "inProgress"));
        }
        feed(&mut a, &mut o, item("main", "a", false, json!({"type":"commandExecution","id":"pending","command":"date"})));
        let quota = json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":false,"error":{"codexErrorInfo":"usageLimitExceeded","message":"private /home/secret"}}});
        let wrapper = json!({"method":"thread/status/changed","params":{"threadId":"main","status":{"type":"systemError"}}});
        let failed = turn("main", "a", "failed");
        let mut state = apply(std::mem::take(&mut o));
        for id in if parent_first { ["main", "one", "two"] } else { ["one", "two", "main"] } {
            if id == "main" {
                for event in [wrapper.clone(), quota.clone(), failed.clone(), wrapper.clone(), quota.clone(), failed.clone()] {
                    feed(&mut a, &mut o, event);
                }
                assert!(o.account.iter().any(|e| matches!(e, AgentEvent::Quota(q) if q.blocked == Some(true))));
            } else {
                let mut child = turn(id, "child", "failed");
                child["params"]["turn"]["error"] = json!({"codexErrorInfo":"usageLimitExceeded"});
                feed(&mut a, &mut o, child.clone());
                feed(&mut a, &mut o, child);
            }
            assert!(!format!("{o:?}").contains("private"));
            for r in o.events.drain(..) {
                state.apply(SessionEvent { session: SID, connection: CONN, at_ms: 100, event: r.event, scope: r.scope });
            }
            state.take_batch();
            if id == "main" {
                assert_eq!(state.workers().active().agents, if parent_first { 2 } else { 0 });
                assert_eq!(state.workers().active().tasks, 0);
            }
        }
        assert_eq!(state.status().failure, Some(FailureKind::Quota));
        assert_eq!(state.workers().active(), Default::default());
        for stream in [state.transcript(), state.stream(&"one".into()).unwrap(), state.stream(&"two".into()).unwrap()] {
            let errors: Vec<_> = stream
                .live()
                .filter_map(|b| match &b.body {
                    Body::Notice { severity: Severity::Error, text, .. } => Some(FailureKind::classify(text)),
                    _ => None,
                })
                .collect();
            assert_eq!(errors, [FailureKind::Quota]);
        }
        feed(&mut a, &mut o, turn("main", "b", "inProgress"));
        o.events.clear();
        for event in [quota, failed, wrapper] {
            feed(&mut a, &mut o, event);
        }
        assert!(o.events.is_empty());
    }
}

#[test]
fn explicit_region_and_quota_causes_take_precedence_over_http_status() {
    use syntra_core::failure::FailureKind;
    let tagged = json!({"message":"You've hit your usage limit","codexErrorInfo":"rateLimitExceeded"});
    assert_eq!(FailureKind::classify(&rpc::cause(&tagged, false).unwrap()), FailureKind::Quota);
    for (status, message, expected) in [(429, "insufficient_quota", FailureKind::Billing), (403, "unsupported_country_region_territory", FailureKind::Region), (429, "You've hit your usage limit", FailureKind::Quota), (429, "too many requests", FailureKind::RateLimit)] {
        let value = json!({"message":message,"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":status}}});
        let cause = rpc::cause(&value, false).unwrap();
        for russian in [true, false] {
            assert_eq!(FailureKind::classify(&syntra_core::phrase::pick(&cause, russian)), expected);
        }
    }
}

#[test]
fn terminal_error_without_turn_started_settles_only_the_observed_stream() {
    use syntra_core::failure::FailureKind;
    for (thread, observed) in [
        ("child", json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"main"}}})),
        ("main", json!({"method":"thread/status/changed","params":{"threadId":"main","status":{"type":"active"}}})),
        ("main", item("main", "work", false, json!({"type":"commandExecution","id":"i","command":"date"}))),
    ] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
        feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"owner","rateLimits":{}}}));
        o.account.clear();
        feed(&mut a, &mut o, observed);
        feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":thread,"turnId":"work","willRetry":false,"error":{"codexErrorInfo":"usageLimitExceeded"}}}));
        assert!(matches!(o.account.as_slice(), [AgentEvent::Quota(q)] if q.blocked == Some(true)));
        let state = apply(o);
        assert_eq!(state.workers().active(), Default::default());
        assert_eq!(state.status().activity_with(state.workers()), syntra_core::session::Activity::Quiet);
        let transcript = if thread == "child" {
            assert_eq!(state.workers().get(&"child".into()).unwrap().status, WorkerStatus::Paused);
            assert_eq!(state.status().finished_turns, 0);
            assert_eq!(state.status().failure, None);
            state.stream(&"child".into()).unwrap()
        } else {
            assert_eq!(state.status().finished_turns, 1);
            assert_eq!(state.status().failure, Some(FailureKind::Quota));
            state.transcript()
        };
        assert_eq!(transcript.live().filter(|b| matches!(&b.body, Body::Notice { severity: Severity::Error, text, .. } if FailureKind::classify(text) == FailureKind::Quota)).count(), 1);
    }
}

#[test]
fn terminal_error_before_completion_keeps_only_confirmed_background_processes() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"commandExecution","id":"i","processId":"p","command":"date"})));
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":false,"error":{"message":"connection refused"}}}));
    assert!(o.events.iter().any(|r| matches!(&r.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { .. }, .. })));
    feed(&mut a, &mut o, turn("main", "a", "failed"));
    assert_eq!(o.events.iter().filter(|r| matches!(&r.event, AgentEvent::TurnEnded { .. })).count(), 1);
    feed(&mut a, &mut o, json!({"id":6,"result":{"data":[{"itemId":"i","processId":"p","command":"date"}]}}));
    let mut state = apply(std::mem::take(&mut o));
    assert_eq!(state.workers().active().tasks, 1);
    a.refresh_terminals(SID, &mut o);
    feed(&mut a, &mut o, json!({"id":7,"result":{"data":[]}}));
    for r in o.events {
        state.apply(SessionEvent { session: SID, connection: CONN, at_ms: 110, event: r.event, scope: r.scope });
    }
    assert_eq!(state.workers().active().tasks, 0);
    assert_eq!(state.status().failure, Some(syntra_core::failure::FailureKind::Network));
}

fn replay(chunk: usize, repeat: bool) -> Vec<Body> {
    let (mut a, mut o) = ready();
    let mut buf = Vec::new();
    for _ in 0..=u8::from(repeat) {
        for bytes in RUN.chunks(chunk) {
            for &b in bytes {
                if b == b'\n' {
                    a.line(50, &buf, &mut o);
                    buf.clear();
                } else {
                    buf.push(b);
                }
            }
        }
    }
    assert!(buf.is_empty());
    assert_eq!(a.diagnostics().malformed, 0);
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))).count(), 3);
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::TextDelta{key,..} if key.as_str()=="x7/4:main/1:t/i1")));
    let state = apply(o);
    assert_eq!(state.status().context.unwrap().used_tokens, 15722);
    assert_eq!(state.status().approvals.len(), 1);
    assert!(state.workers().all().is_empty());
    let blocks: Vec<_> = state.transcript().live().map(|b| b.body.clone()).collect();
    assert!(blocks.iter().any(|body| matches!(body,Body::Assistant{complete:true,text,..} if text=="Сначала проверю версию Git и внесу замену в файл.")));
    let ops: Vec<_> = blocks.iter().filter_map(|b| if let Body::Work(g) = b { Some(&g.operations) } else { None }).flatten().collect();
    assert_eq!(ops.len(), 3);
    assert_eq!(ops[0].operation.kind, OperationKind::Read);
    assert_eq!(ops[0].output.text, "alpha\nbeta\n\r\n");
    assert_eq!(ops[0].result.exit_code, Some(0));
    assert_eq!(ops[0].result.duration_ms, Some(286));
    assert_eq!(ops[1].result.changes[0].added, 1);
    assert_eq!(ops[1].result.changes[0].removed, 1);
    assert_eq!(ops[2].operation.title, "git --version");
    blocks
}

#[test]
fn recorded_stream_whole_fragmented_and_repeated() {
    let whole = replay(RUN.len(), false);
    assert_eq!(whole, replay(1, false));
    assert_eq!(whole, replay(17, true));
}

#[test]
fn handshake_and_send_wait_for_thread_and_match_client() {
    let mut a = CodexAdapter::new(CONN, Target::Local);
    let mut o = Outbox::default();
    a.attach(SID, new_chat(), &mut o);
    a.command(0, SID, send(), &mut o);
    assert!(o.lines.is_empty());
    assert_eq!(a.launch().args, ["app-server"]);
    assert_eq!(a.sharing(), Sharing::PerTarget);
    a.started(1, &mut o);
    feed(&mut a, &mut o, json!({"id":1,"result":{}}));
    let calls = o.lines.iter().map(parse).collect::<Vec<_>>();
    let ignored = calls[0]["params"]["capabilities"]["optOutNotificationMethods"].as_array().unwrap();
    assert!(ignored.iter().any(|name| name == "mcpServer/startupStatus/updated"));
    assert!(!ignored.iter().any(|name| name == "item/reasoning/summaryTextDelta" || name == "turn/completed" || name == "thread/started"));
    assert_eq!(calls.iter().map(|v| v["method"].as_str().unwrap()).collect::<Vec<_>>(), ["initialize", "initialized", "model/list", "account/read", "account/rateLimits/read", "thread/start"]);
    assert_eq!(calls[5]["params"], json!({"model":null,"cwd":"/project","approvalPolicy":"untrusted","approvalsReviewer":"user","sandbox":"workspace-write","serviceTier":"default","ephemeral":false}));
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"}}}));
    assert_eq!(parse(&o.lines[6])["method"], "thread/settings/update");
    assert_eq!(parse(&o.lines[6])["params"]["approvalsReviewer"], "user");
    assert!(o.lines[6].message.is_none());
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    let line = &o.lines[7];
    assert_eq!(line.message, Some("client".into()));
    let params = &parse(line)["params"];
    assert_eq!(params["clientUserMessageId"], "client");
    assert_eq!(params["model"], "m");
    assert_eq!(params["effort"], "low");
    assert_eq!(params["approvalPolicy"], "on-request");
    assert_eq!(params["approvalsReviewer"], "user");
    assert_eq!(params["sandboxPolicy"]["type"], "workspaceWrite");
    a.command(90, SID, send(), &mut o);
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { reason: RejectReason::Busy, .. }));
    feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":"a","status":"inProgress"}}}));
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"userMessage","clientId":"client","id":"u"})));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::MessageAccepted{key} if key.as_str()=="client"));
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::TurnStarted { .. })).count(), 1);
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::SettingsApplied(s) if s.permissions==PermissionMode::AcceptEdits)));
}

#[test]
fn resuming_or_forking_cannot_delegate_user_decisions_to_an_automatic_reviewer() {
    for open in [Open::Resume("main".into()), Open::Fork { source: "source".into(), last_turn: None }] {
        let (mut a, mut o) = initialized(spec(open));
        assert_eq!(parse(&o.lines[5])["params"]["approvalsReviewer"], "user");
        a.command(1, SID, send(), &mut o);
        feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"sandbox":{"type":"workspaceWrite"},"approvalPolicy":"untrusted","approvalsReviewer":"auto_review"}}));
        assert!(o.events.iter().any(|e| matches!(e.event, AgentEvent::Disconnected { .. })));
        assert!(!o.lines.iter().any(|line| parse(line)["method"] == "turn/start"));
    }
}

#[test]
fn full_access_and_fast_are_explicit_and_must_be_confirmed() {
    let mut spec = new_chat();
    spec.settings.permissions = PermissionMode::Full;
    spec.settings.fast = true;
    for (sandbox, policy, ok) in [(json!({"type":"dangerFullAccess"}), "never", true), (json!({"type":"dangerFullAccess"}), "untrusted", false), (Value::Null, "never", false)] {
        let (mut a, mut o) = initialized(spec.clone());
        let p = &parse(&o.lines[5])["params"];
        assert_eq!(p["approvalPolicy"], "never");
        assert_eq!(p["sandbox"], "danger-full-access");
        assert_eq!(p["serviceTier"], "priority");
        feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"sandbox":sandbox,"approvalPolicy":policy,"serviceTier":"priority"}}));
        if ok {
            assert!(matches!(&o.events[0].event, AgentEvent::Ready(r) if r.settings==spec.settings));
        } else {
            assert!(a.is_idle());
            assert!(matches!(o.events.last().unwrap().event, AgentEvent::Disconnected { .. }));
        }
    }
}

fn message(key: &str, settings: ProviderSettings) -> AgentCommand {
    AgentCommand::Send { message: key.into(), text: "hello".into(), settings, attachments: vec![] }
}

#[test]
fn late_catalogue_resolves_effort_and_switching_back_clears_full_and_fast() {
    let (mut a, mut o) = ready();
    let full = ProviderSettings { permissions: PermissionMode::Full, fast: true, ..Default::default() };
    a.command(1, SID, message("first", full), &mut o);
    assert!(o.lines.is_empty());
    feed(&mut a, &mut o, json!({"id":2,"result":{"data":[{"id":"m","defaultReasoningEffort":"medium","serviceTiers":[{"id":"priority"}]}]}}));
    let update = parse(&o.lines[0]);
    assert_eq!(update["method"], "thread/settings/update");
    let p = &update["params"];
    assert_eq!(p["sandboxPolicy"], json!({"type":"dangerFullAccess"}));
    assert_eq!(p["approvalPolicy"], "never");
    assert_eq!(p["serviceTier"], "priority");
    assert_eq!(p["effort"], "medium");
    assert!(p.get("input").is_none());
    feed(&mut a, &mut o, json!({"method":"thread/settings/updated","params":{"threadId":"main","threadSettings":p}}));
    feed(&mut a, &mut o, json!({"id":update["id"],"result":{}}));
    let first = parse(&o.lines[1]);
    assert_eq!(first["method"], "turn/start");
    for key in ["sandboxPolicy", "approvalPolicy", "serviceTier", "effort"] {
        assert_eq!(first["params"][key], p[key]);
    }
    feed(&mut a, &mut o, json!({"id":first["id"],"result":{"turn":{"id":"one"}}}));
    feed(&mut a, &mut o, turn("main", "one", "completed"));
    o.lines.clear();
    a.command(2, SID, message("second", ProviderSettings { effort: Some("low".into()), ..Default::default() }), &mut o);
    let reset = parse(&o.lines[0]);
    assert_eq!(reset["method"], "thread/settings/update");
    assert_eq!(reset["params"]["sandboxPolicy"]["type"], "workspaceWrite");
    assert_eq!(reset["params"]["approvalPolicy"], "untrusted");
    assert_eq!(reset["params"]["serviceTier"], "default");
    assert_eq!(reset["params"]["effort"], "low");
    feed(&mut a, &mut o, json!({"id":reset["id"],"result":{}}));
    let second = parse(&o.lines[1]);
    assert_eq!(second["method"], "turn/start");
    assert_eq!(second["params"]["serviceTier"], "default");
    assert_eq!(second["params"]["sandboxPolicy"]["type"], "workspaceWrite");
}

#[test]
fn unknown_fast_support_and_contradictory_confirmation_never_send_text() {
    for (catalogue, supported) in [(json!({"error":{"message":"failed"}}), false), (json!({"result":{"data":[{"id":"m","serviceTiers":[{"id":"flex"}]}]}}), false), (json!({"result":{"data":[{"id":"m","additionalSpeedTiers":["fast"]}]}}), true)] {
        let (mut a, mut o) = ready();
        a.command(1, SID, message("first", ProviderSettings { fast: true, ..Default::default() }), &mut o);
        let mut reply = catalogue;
        reply["id"] = 2.into();
        feed(&mut a, &mut o, reply);
        assert_eq!(!o.lines.is_empty(), supported);
        if supported {
            let update = parse(&o.lines[0]);
            assert_eq!(update["method"], "thread/settings/update");
            let mut p = update["params"].clone();
            p["serviceTier"] = Value::Null;
            feed(&mut a, &mut o, json!({"method":"thread/settings/updated","params":{"threadId":"main","threadSettings":p}}));
            feed(&mut a, &mut o, json!({"id":update["id"],"result":{}}));
        }
        assert!(o.lines.iter().all(|l| l.message.is_none()));
        assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { message: Some(_), .. }));
    }
}

#[test]
fn turn_acknowledgement_does_not_overwrite_newer_reported_modes() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":2,"result":{"data":[{"id":"m","serviceTiers":[{"id":"priority"}]}]}}));
    a.command(1, SID, message("first", ProviderSettings { fast: true, permissions: PermissionMode::Full, ..Default::default() }), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    assert_eq!(parse(&o.lines[1])["method"], "turn/start");
    feed(&mut a, &mut o, json!({"method":"thread/settings/updated","params":{"threadId":"main","threadSettings":{"sandboxPolicy":{"type":"workspaceWrite"},"approvalPolicy":"untrusted","serviceTier":"default"}}}));
    feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":"a"}}}));
    let state = apply(o);
    let current = state.status().applied.as_ref().unwrap();
    assert_eq!(current.permissions, PermissionMode::Ask);
    assert!(!current.fast);
}

#[test]
fn recommended_effort_waits_for_model_list_and_does_not_cross_a_turn() {
    for interrupted in [false, true] {
        let (mut a, mut o) = ready();
        a.command(1, SID, message("first", ProviderSettings::default()), &mut o);
        assert!(o.lines.is_empty());
        if interrupted {
            feed(&mut a, &mut o, turn("main", "other", "inProgress"));
            feed(&mut a, &mut o, turn("main", "other", "completed"));
        }
        feed(&mut a, &mut o, json!({"id":2,"result":{"data":[{"id":"m","defaultReasoningEffort":"low"}]}}));
        if interrupted {
            assert!(o.lines.iter().all(|l| !matches!(parse(l)["method"].as_str(), Some("turn/start" | "thread/settings/update"))));
        } else {
            assert_eq!(parse(&o.lines[0])["params"]["effort"], "low");
        }
    }
}

#[test]
fn active_resume_fork_and_interrupt_race() {
    let (mut a, mut o) = initialized(spec(Open::Resume("main".into())));
    assert_eq!(parse(&o.lines[5])["params"]["excludeTurns"], true);
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main","status":{"type":"active"}}}}));
    assert_eq!(parse(&o.lines[6])["params"]["limit"], 1);
    a.command(90, SID, send(), &mut o);
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { reason: RejectReason::Busy, .. }));
    feed(&mut a, &mut o, json!({"id":6,"result":{"data":[{"id":"a","status":"inProgress"}]}}));
    a.command(90, SID, AgentCommand::Interrupt { turn: "a".into() }, &mut o);
    assert!(o.lines[7].urgent);
    assert_eq!(o.lines[7].only_during, Some("a".into()));
    feed(&mut a, &mut o, turn("main", "a", "completed"));
    feed(&mut a, &mut o, turn("main", "b", "inProgress"));
    feed(&mut a, &mut o, json!({"id":7,"result":{}}));
    let lines = o.lines.len();
    a.command(100, SID, AgentCommand::Interrupt { turn: "a".into() }, &mut o);
    a.command(100, SID, AgentCommand::Steer { turn: "a".into(), message: "u".into(), text: "test".into(), attachments: vec![] }, &mut o);
    assert_eq!(lines, o.lines.len());
    assert!(o.events.iter().rev().take(2).all(|r| matches!(r.event, AgentEvent::CommandRejected { reason: RejectReason::StaleTurn, .. })));
    a.command(100, SID, AgentCommand::Steer { turn: "b".into(), message: "m".into(), text: "test".into(), attachments: vec![] }, &mut o);
    let steer = parse(o.lines.last().unwrap());
    assert_eq!(steer["params"]["expectedTurnId"], "b");
    feed(&mut a, &mut o, json!({"id":steer["id"],"error":{"message":"late"}}));
    assert_eq!(lines + 1, o.lines.len());
    a.attach(SessionId(2), spec(Open::Fork { source: "main".into(), last_turn: None }), &mut o);
    let fork = parse(o.lines.last().unwrap());
    assert_eq!(fork["method"], "thread/fork");
    assert_eq!(fork["params"]["excludeTurns"], true);
    a.detach(SID, &mut o);
    assert_eq!(parse(o.lines.last().unwrap())["method"], "thread/unsubscribe");
}

#[test]
fn advertise_steering_only_on_a_verified_server() {
    for (agent, enabled) in [("syntra/0.177.4 (Windows)", true), ("syntra/0.99.0", true), ("unknown", false), ("syntra/0.98.0", false), ("syntra/0.177.3", true)] {
        let mut a = CodexAdapter::new(CONN, Target::Local);
        let mut out = Outbox::default();
        a.attach(SID, new_chat(), &mut out);
        a.started(10, &mut out);
        feed(&mut a, &mut out, json!({"id":1,"result":{"userAgent":agent}}));
        feed(&mut a, &mut out, json!({"id":5,"result":{"thread":{"id":"main"},"model":"m","reasoningEffort":"high"}}));
        assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::Ready(ready) if ready.capabilities.steer==enabled)));
    }
}

#[test]
fn fork_at_turn_verifies_new_thread_before_releasing_queued_command() {
    for version in ["0.177.4", "0.177.3"] {
        for latest in ["chosen", "too-late"] {
            let mut a = CodexAdapter::new(CONN, Target::Local);
            let mut o = Outbox::default();
            a.attach(SID, spec(Open::Fork { source: "source".into(), last_turn: Some("chosen".into()) }), &mut o);
            a.started(10, &mut o);
            a.command(10, SID, send(), &mut o);
            feed(&mut a, &mut o, json!({"id":1,"result":{"userAgent":format!("codex-cli/{version}")}}));
            if version == "0.177.3" {
                assert!(o.lines.iter().all(|l| parse(l)["method"] != "thread/fork"));
                assert!(o.events.iter().any(|r| matches!(r.event, AgentEvent::Disconnected { .. })));
                continue;
            }
            let fork = parse(o.lines.last().unwrap());
            assert_eq!(fork["params"]["threadId"], "source");
            assert_eq!(fork["params"]["lastTurnId"], "chosen");
            assert_eq!(fork["params"]["excludeTurns"], true);
            feed(&mut a, &mut o, json!({"id":fork["id"],"result":{"thread":{"id":"new","forkedFromId":"source"}}}));
            let check = parse(o.lines.last().unwrap());
            assert_eq!(check["method"], "thread/turns/list");
            assert_eq!(check["params"]["threadId"], "new");
            assert!(o.events.is_empty());
            feed(&mut a, &mut o, json!({"id":check["id"],"result":{"data":[{"id":latest,"status":"completed"}]}}));
            let valid = latest == "chosen";
            let last = parse(o.lines.last().unwrap());
            if last["method"] == "thread/settings/update" {
                assert!(valid);
                feed(&mut a, &mut o, json!({"id":last["id"],"result":{}}));
            }
            assert_eq!(o.events.iter().any(|r| matches!(r.event, AgentEvent::Ready(_))), valid);
            assert_eq!(o.lines.iter().any(|l| parse(l)["method"] == "turn/start"), valid);
        }
    }
}

#[test]
fn unscoped_error_is_reported_once_and_never_changes_chats_sharing_a_connection() {
    let (mut a, mut o) = ready();
    a.attach(SessionId(2), new_chat(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{"thread":{"id":"other"}}}));
    for id in ["main", "other"] {
        feed(&mut a, &mut o, turn(id, "first", "inProgress"));
        feed(&mut a, &mut o, turn(id, "first", "completed"));
    }
    let state = apply(std::mem::take(&mut o));
    assert_eq!(state.status().last_outcome, Some(TurnOutcome::Completed));
    feed(&mut a, &mut o, json!({"method":"error","params":{"willRetry":false,"error":{"message":"connection refused private"}}}));
    assert!(o.events.is_empty());
    assert!(matches!(o.account.as_slice(), [AgentEvent::Notice {severity: Severity::Error, text, ..}] if text.contains("network") && !text.contains("private")));
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"other","willRetry":false,"error":{"message":"connection refused"}}}));
    assert_eq!(o.account.len(), 1);
    assert!(matches!(o.events.as_slice(), [crate::Routed { session: SessionId(2), scope: Scope::Foreground, event: AgentEvent::Notice { severity: Severity::Error, .. } }]));
}

#[test]
fn interleaved_sessions_and_child_turns() {
    let (mut a, mut o) = ready();
    a.attach(SessionId(2), new_chat(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{"thread":{"id":"other"}}}));
    for id in ["main", "child", "other"] {
        feed(&mut a, &mut o, turn(id, "first", "inProgress"));
        feed(&mut a, &mut o, json!({"method":"item/agentMessage/delta","params":{"threadId":id,"turnId":"first","itemId":"i","delta":id}}));
    }
    feed(&mut a, &mut o, item("main", "first", true, json!({"type":"collabAgentToolCall","id":"spawn","tool":"spawnAgent","receiverThreadIds":["child"],"agentsStates":{"child":{"status":"pendingInit"}}})));
    feed(&mut a, &mut o, item("main", "first", true, json!({"type":"subAgentActivity","id":"seen","agentThreadId":"child","kind":"started","agentPath":"reviewer"})));
    feed(&mut a, &mut o, turn("child", "first", "completed"));
    feed(&mut a, &mut o, turn("child", "second", "inProgress"));
    for (name, session, scope) in [("main", SID, Scope::Foreground), ("other", SessionId(2), Scope::Foreground), ("child", SID, Scope::Worker("child".into()))] {
        assert!(o.events.iter().any(|r| r.session == session && r.scope == scope && matches!(&r.event,AgentEvent::TextDelta{text,..} if &**text==name)));
    }
    let state = apply(o);
    assert_eq!(state.status().turn.as_ref().unwrap().id.as_str(), "first");
    assert_eq!(state.workers().all().len(), 1);
    assert_eq!(state.workers().all()[0].run, 2);
    assert_eq!(state.workers().active().agents, 1);
}

fn approval(o: &Outbox) -> &ApprovalRequest {
    o.events.iter().rev().find_map(|r| if let AgentEvent::ApprovalRequested(q) = &r.event { Some(q) } else { None }).unwrap()
}

fn answer(id: ApprovalId, option: &str, answers: Answers) -> AgentCommand {
    AgentCommand::ResolveApproval { id, option: option.into(), answers, note: None }
}

#[test]
fn exact_decisions_types_and_single_resolution() {
    let (mut a, mut o) = ready();
    let rule = json!({"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["git","status"]}});
    for (id, option, decision) in [(json!(1), "accept", json!("accept")), (json!("1"), "decline", json!("decline")), (json!("cancel"), "cancel", json!("cancel")), (json!(4), "rule", rule.clone())] {
        let request = json!({"id":id,"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","approvalId":option,"availableDecisions":[decision],"command":"git status"}});
        feed(&mut a, &mut o, request.clone());
        let q = approval(&o);
        let key = q.id;
        assert_eq!(q.options.len(), 1);
        if option == "rule" {
            assert!(matches!(q.options[0].kind, ApprovalChoice::AllowRule { .. }));
        }
        feed(&mut a, &mut o, request.clone());
        assert_eq!(approval(&o).id, key);
        a.command(0, SID, answer(key, "acceptForSession", Answers::default()), &mut o);
        assert!(matches!(o.events.last().unwrap().event, AgentEvent::ApprovalReplyFailed { retryable: true, .. }));
        a.command(0, SID, answer(key, option, Answers::default()), &mut o);
        let line = o.lines.last().unwrap();
        assert_eq!(parse(line), json!({"id":id,"result":{"decision":decision}}));
        assert!(line.urgent);
        assert_eq!(line.only_during, Some("t".into()));
        let len = o.lines.len();
        feed(&mut a, &mut o, request);
        a.command(0, SID, answer(key, option, Answers::default()), &mut o);
        assert_eq!(o.lines.len(), len);
    }
    assert_eq!(o.lines.len(), 4);
}

#[test]
fn human_only_withdrawal_permissions_secret_and_forms() {
    let (mut a, mut o) = ready();
    feed(
        &mut a,
        &mut o,
        json!({"method":"item/commandExecution/requestApproval","id":"r","params":{"threadId":"main","kind":"humanCommand","itemId":"i","turnId":"t","networkApprovalContext":{"host":"example.org","protocol":"https"},"additionalPermissions":{"fileSystem":{"write":["/tmp"]}}}}),
    );
    assert_eq!(approval(&o).options.len(), 3);
    assert!(matches!(&approval(&o).subject,ApprovalSubject::Command{kind:CommandRequest::HumanOnly,extra,..} if extra.len()==2));
    feed(&mut a, &mut o, json!({"method":"serverRequest/resolved","params":{"threadId":"main","requestId":"r"}}));
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
    feed(&mut a, &mut o, json!({"method":"item/permissions/requestApproval","id":9,"params":{"threadId":"main","turnId":"t","itemId":"j","permissions":{"network":{"enabled":true},"fileSystem":null}}}));
    a.command(0, SID, answer(approval(&o).id, "turn", Answers::default()), &mut o);
    assert_eq!(parse(&o.lines[0])["result"], json!({"permissions":{"network":{"enabled":true}},"scope":"turn"}));
    feed(&mut a, &mut o, json!({"method":"item/tool/requestUserInput","id":10,"params":{"threadId":"main","turnId":"t","itemId":"q","isBlocking":false,"questions":[{"id":"x","question":"q","isSecret":true}]}}));
    assert!(!approval(&o).blocking);
    let answers = Answers(BTreeMap::from([("x".into(), vec!["private-value".into()])]));
    a.command(0, SID, answer(approval(&o).id, "answer", answers), &mut o);
    assert_eq!(parse(&o.lines[1])["result"]["answers"]["x"]["answers"][0], "private-value");
    assert!(!format!("{o:?}").contains("private-value"));
    feed(&mut a, &mut o, json!({"method":"mcpServer/elicitation/request","id":11,"params":{"threadId":"main","turnId":null,"mode":"form","message":"n","requestedSchema":{"properties":{"n":{"type":"integer"}}}}}));
    a.command(0, SID, answer(approval(&o).id, "answer", Answers(BTreeMap::from([("n".into(), vec!["7".into()])]))), &mut o);
    assert_eq!(parse(&o.lines[2])["result"], json!({"action":"accept","content":{"n":7},"_meta":null}));
}

#[test]
fn explicit_sign_in_check_waits_for_stale_limits_without_losing_the_request() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":3,"result":{"account":null,"requiresOpenaiAuth":true}}));
    assert!(matches!(o.account.as_slice(), [AgentEvent::Quota(q)] if q.availability == QuotaAvailability::SignedOut));
    a.refresh_account(80, &mut o);
    a.refresh_account(80, &mut o);
    assert!(o.lines.is_empty());
    feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"stale","rateLimits":{}}}));
    assert_eq!(o.account.len(), 1);
    assert_eq!(o.lines.len(), 2);
    assert_eq!(parse(&o.lines[0])["method"], "account/read");
    assert_eq!(parse(&o.lines[0])["params"]["refreshToken"], false);
    assert_eq!(parse(&o.lines[1])["method"], "account/rateLimits/read");
    feed(&mut a, &mut o, json!({"id":7,"result":{"accountId":"new","rateLimits":{}}}));
    assert_eq!(o.account.len(), 1);
    feed(&mut a, &mut o, json!({"id":6,"result":{"account":{"type":"chatgpt"}}}));
    assert!(matches!(o.account.last(), Some(AgentEvent::Quota(q)) if q.account.as_deref() == Some("new") && matches!(q.coverage, QuotaCoverage::Full{..})));
    assert!(o.events.is_empty());
}

#[test]
fn sparse_quota_and_signed_out() {
    let (mut a, mut o) = ready();
    a.refresh_account(81, &mut o);
    assert!(o.lines.is_empty());
    feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt","planType":"plus"}}}));
    feed(
        &mut a,
        &mut o,
        json!({"id":4,"result":{"accountId":"A","ordinaryUsageAllowed":false,"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":1,"windowDurationMins":300,"resetsAt":111},"secondary":{"usedPercent":70,"windowDurationMins":10080}},"other":{"primary":{"usedPercent":4}}}}}),
    );
    feed(&mut a, &mut o, json!({"method":"account/rateLimits/updated","params":{"rateLimits":{"limitId":"codex","primary":{"windowDurationMins":300,"usedPercent":2}}}}));
    let [AgentEvent::Quota(full), AgentEvent::Quota(patch)] = o.account.as_slice() else { panic!() };
    assert_eq!(full.coverage, QuotaCoverage::Full { asked_ms: 80 });
    assert_eq!(full.blocked, Some(true));
    assert_eq!(full.buckets.len(), 3);
    assert_eq!(full.buckets[0].resets_at_ms, Some(111000));
    assert_eq!(full.buckets[0].name, None);
    assert_eq!(full.buckets[2].name.as_deref(), Some("other"));
    assert_eq!(patch.account.as_deref(), Some("A"));
    assert_eq!(patch.coverage, QuotaCoverage::Patch);
    assert_eq!(patch.buckets[0].used_percent, Some(2.));
    assert_eq!(patch.blocked, None);
    a.refresh_account(100, &mut o);
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":null}}));
    feed(&mut a, &mut o, json!({"id":7,"result":{"accountId":"A","rateLimits":{}}}));
    assert!(matches!(o.account.last(),Some(AgentEvent::Quota(q)) if q.availability==QuotaAvailability::SignedOut));
}

#[test]
fn background_before_turn_end_and_only_confirmed_page_task_stopped() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"commandExecution","id":"i","command":"bash -lc 'sleep 10'","processId":"12"})));
    assert!(!o.events.iter().any(|r| matches!(r.event, AgentEvent::WorkerUpserted(_))));
    feed(&mut a, &mut o, turn("main", "a", "completed"));
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::TurnEnded { .. }));
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationUpdated{operation,..} if operation.background&&operation.title=="sleep 10")));
    feed(&mut a, &mut o, json!({"id":6,"result":{"data":[{"processId":"12","itemId":"i","command":"sleep 10"}],"nextCursor":"p"}}));
    assert_eq!(parse(o.lines.last().unwrap())["params"]["cursor"], "p");
    assert!(!o.events.iter().any(|r| matches!(r.event, AgentEvent::WorkersRunning { .. })));
    feed(&mut a, &mut o, json!({"id":7,"result":{"data":[{"processId":"13","itemId":"j","command":"run"}]}}));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::WorkersRunning{kind:Some(WorkerKind::Task),workers} if workers.len()==2 && workers.iter().all(|w|w.can_stop)));
    let confirmed = vec![WorkerRun { id: "12".into(), run: 1 }, WorkerRun { id: "13".into(), run: 2 }];
    a.command(90, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed }, &mut o);
    assert_eq!(o.lines.len(), 3);
    assert!(o.lines[2].urgent);
    assert_eq!(parse(&o.lines[2])["params"], json!({"threadId":"main","processId":"12"}));
    feed(&mut a, &mut o, json!({"id":8,"result":{"terminated":true}}));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::WorkerUpserted(w) if w.status==WorkerStatus::Stopped));
}

#[test]
fn unknown_request_malformed_lines_and_exit_mid_turn() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, json!({"id":"str","method":"unknown","params":{"threadId":"main"}}));
    assert_eq!(parse(&o.lines[0])["error"]["code"], -32601);
    assert_eq!(parse(&o.lines[0])["id"], "str");
    a.line(0, b"{", &mut o);
    a.line(0, b"{", &mut o);
    assert_eq!(a.diagnostics().malformed, 2);
    assert_eq!(a.unread().malformed, 2);
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { .. })).count(), 1);
    a.exited(Some(2), "sensitive stderr", &mut o);
    assert!(!format!("{o:?}").contains("sensitive stderr"));
    assert!(a.is_idle());
    assert_eq!(apply(o).status().last_outcome, Some(TurnOutcome::Unknown));
}

#[test]
fn unavailable_terminals_and_truncated_completion_preserve_deltas() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"commandExecution","id":"i","command":"bash -lc 'echo hello'"})));
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"main","turnId":"a","itemId":"i","delta":"long output"}}));
    feed(&mut a, &mut o, item("main", "a", true, json!({"type":"commandExecution","id":"i","command":"echo hello","processId":"p","exitCode":null,"aggregatedOutput":"long"})));
    assert_eq!(parse(&o.lines[0])["method"], "thread/backgroundTerminals/list");
    feed(&mut a, &mut o, json!({"id":6,"error":{"code":-32601,"message":"not supported"}}));
    a.refresh_terminals(SID, &mut o);
    a.command(1, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "p".into(), run: 1 }] }, &mut o);
    assert_eq!(o.lines.len(), 1);
    let state = apply(o);
    assert!(!state.workers().get(&"p".into()).unwrap().can_stop);
    assert!(state.transcript().live().any(|b| matches!(&b.body,Body::Work(g) if g.operations[0].output.text=="long output")));
}

#[test]
fn early_child_approval_survives_parent_turn_and_is_bound_to_child() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "parent", "inProgress"));
    feed(&mut a, &mut o, turn("child", "work", "inProgress"));
    feed(&mut a, &mut o, json!({"id":"req","method":"item/commandExecution/requestApproval","params":{"threadId":"child","turnId":"work","itemId":"i","kind":"writeStdin","command":"y"}}));
    assert!(o.lines.is_empty());
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"main","agentNickname":"alice"}}}));
    let q = approval(&o);
    let id = q.id;
    assert!(matches!(q.subject, ApprovalSubject::Command { kind: CommandRequest::WriteStdin, .. }));
    feed(&mut a, &mut o, turn("main", "parent", "completed"));
    assert!(!o.events.iter().any(|r| matches!(r.event, AgentEvent::ApprovalResolved { .. })));
    a.command(80, SID, answer(id, "decline", Answers::default()), &mut o);
    assert_eq!(o.lines.last().unwrap().only_during, Some("work".into()));
    assert_eq!(parse(o.lines.last().unwrap())["result"]["decision"], "decline");
}

#[test]
fn sparse_during_account_swap_cannot_resurrect_old_owner() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":"chatgpt","planType":"plus"}}));
    feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"old","rateLimits":{}}}));
    feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
    assert!(o.account.is_empty());
    assert_eq!(o.lines.len(), 2);
    feed(&mut a, &mut o, json!({"method":"account/rateLimits/updated","params":{"rateLimits":{"spendControlReached":true}}}));
    feed(&mut a, &mut o, json!({"id":7,"result":{"accountId":"new","rateLimits":{"credits":{"unlimited":true}}}}));
    feed(&mut a, &mut o, json!({"id":6,"result":{"account":{"type":"chatgpt","planType":"pro"}}}));
    assert!(matches!(&o.account[..],[AgentEvent::Quota(full),AgentEvent::Quota(patch)] if full.availability==QuotaAvailability::Unlimited&&patch.blocked==Some(true)&&patch.account.as_deref()==Some("new")));
}

#[test]
fn wrapped_commands_show_the_script_and_its_shell() {
    let wrapped = r#""C:\\Windows\\System32\\powershell.exe" -Command "Test-Path .\\notes.txt; echo \"a b\"""#;
    assert_eq!(super::shell::invocation(wrapped).unwrap(), r"C:\Windows\System32\powershell.exe -Command");
    assert_eq!(super::items::clean(wrapped), r#"Test-Path .\notes.txt; echo "a b""#);
    assert_eq!(super::shell::invocation("bash -lc 'ls -la'").unwrap(), "bash -lc");
    for visible in ["powershell -NoProfile -Command ls", "bash -lc 'open", "git status now", "sudo bash -c"] {
        assert!(super::shell::invocation(visible).is_none(), "{visible}");
    }
    assert_eq!(super::shell::joined(&["git".into(), "commit".into(), "a b".into()]), "git commit \"a b\"");
}

#[test]
fn retry_summary_images_plan_and_mcp_tool() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":true,"error":{"message":"retry"}}}));
    let shown = o.events.len();
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":true,"error":{"message":"retry 2/5"}}}));
    assert_eq!(o.events.len(), shown);
    feed(&mut a, &mut o, json!({"method":"item/reasoning/textDelta","params":{"threadId":"main","turnId":"a","itemId":"r","delta":"internal"}}));
    feed(&mut a, &mut o, json!({"method":"turn/plan/updated","params":{"threadId":"main","turnId":"a","plan":[{"step":"first","status":"inProgress"}]}}));
    for v in [
        json!({"type":"reasoning","id":"r","content":["internal"],"summary":["brief"]}),
        json!({"type":"imageView","id":"v","path":"/image.png"}),
        json!({"type":"imageGeneration","id":"g","result":"AQID"}),
        json!({"type":"mcpToolCall","id":"m","server":"s","tool":"test","arguments":{"q":1},"result":{"content":[{"type":"text","text":"ok"}]}}),
        json!({"type":"webSearch","id":"s","query":"q"}),
    ] {
        feed(&mut a, &mut o, item("main", "a", true, v));
    }
    assert!(!format!("{o:?}").contains("internal"));
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::ReasoningSummary{text,..} if &**text=="brief")));
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationFinished{result,..} if result.output.as_deref()==Some("ok"))));
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::Plan{steps,..} if steps[0].status==PlanStatus::Active)));
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::Image { .. } | AgentEvent::ImageViewed { .. })).count(), 2);
    assert_eq!(apply(o).status().turn.as_ref().unwrap().id.as_str(), "a");
}

#[test]
fn utf8_input_and_each_diff_are_bounded_after_counting() {
    let (mut a, mut o) = ready();
    let raw = "абв\n".repeat(50000);
    feed(&mut a, &mut o, item("main", "a", true, json!({"type":"fileChange","id":"c","changes":[{"path":"p","kind":{"type":"add"},"diff":raw},{"path":"q","kind":{"type":"delete"},"diff":raw}]})));
    let AgentEvent::OperationFinished { result, .. } = &o.events.last().unwrap().event else { panic!() };
    assert_eq!(result.changes[0].added, 50000);
    assert_eq!(result.changes[1].removed, 50000);
    for change in &result.changes {
        let text = change.diff.as_deref().unwrap();
        assert!(text.len() <= MAX_INPUT && text.contains("truncated"));
    }
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"commandExecution","id":"b","command":raw})));
    let AgentEvent::OperationStarted { operation, .. } = &o.events.last().unwrap().event else { panic!() };
    let input = operation.input.as_deref().unwrap();
    assert!(input.len() <= MAX_INPUT && input.contains("truncated"));
}

#[test]
fn refused_send_is_routed_to_owner_and_does_not_apply_settings() {
    let (mut a, mut o) = ready();
    let other = SessionId(8);
    a.attach(other, new_chat(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{"thread":{"id":"other"}}}));
    a.command(1, other, send(), &mut o);
    assert_eq!(o.lines.last().unwrap().session, Some(other));
    feed(&mut a, &mut o, json!({"id":7,"error":{"message":"refused"}}));
    let event = o.events.last().unwrap();
    assert_eq!(event.session, other);
    assert!(matches!(&event.event,AgentEvent::CommandRejected{message:Some(key),..} if key.as_str()=="client"));
    assert!(!o.events.iter().any(|r| matches!(r.event, AgentEvent::SettingsApplied(_))));
}

#[test]
fn read_only_and_plan_never_request_write_access() {
    for mode in [PermissionMode::ReadOnly, PermissionMode::Plan] {
        let mut open = new_chat();
        open.settings.permissions = mode;
        let (mut a, mut o) = initialized(open);
        assert_eq!(parse(&o.lines[5])["params"]["sandbox"], "read-only");
        feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"sandbox":{"type":"readOnly"}}}));
        let mut command = send();
        if let AgentCommand::Send { settings, .. } = &mut command {
            settings.permissions = mode;
        }
        a.command(1, SID, command, &mut o);
        assert_eq!(parse(o.lines.last().unwrap())["params"]["sandboxPolicy"], json!({"type":"readOnly","networkAccess":false}));
    }
}

#[test]
fn buffered_child_completion_is_one_run_even_if_parent_observed_it_finished() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("child", "work", "inProgress"));
    feed(&mut a, &mut o, turn("child", "work", "completed"));
    feed(&mut a, &mut o, item("main", "parent", true, json!({"type":"subAgentActivity","id":"child-done","kind":"completed","agentThreadId":"child"})));
    let state = apply(o);
    let agent = state.workers().get(&"child".into()).unwrap();
    assert_eq!(agent.run, 1);
    assert_eq!(agent.status, WorkerStatus::Completed);
}

#[test]
fn changed_request_under_same_rpc_id_invalidates_the_original_grant() {
    let (mut a, mut o) = ready();
    for command in ["first", "second"] {
        feed(&mut a, &mut o, json!({"id":"same","method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","command":command}}));
    }
    let id = approval(&o).id;
    a.command(1, SID, answer(id, "accept", Answers::default()), &mut o);
    assert_eq!(o.lines.len(), 1);
    assert!(parse(&o.lines[0])["error"].is_object());
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { reason: RejectReason::StaleApproval, .. }));
}

#[test]
fn model_pagination_and_diagnostics_do_not_consume_server_ids() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":2,"method":"future/request","params":[1,2]}));
    assert_eq!(parse(&o.lines[0])["error"]["code"], -32601);
    feed(&mut a, &mut o, json!({"method":"deprecationNotice","params":{"summary":"old"}}));
    assert_eq!(a.diagnostics().unknown, 1);
    assert_eq!(a.diagnostics().deprecated, 1);
    feed(&mut a, &mut o, json!({"id":2,"result":{"data":[{"id":"m","displayName":"Model","supportedReasoningEfforts":[{"reasoningEffort":"high"}]}],"nextCursor":"p"}}));
    assert_eq!(parse(&o.lines[1])["params"]["cursor"], "p");
    feed(&mut a, &mut o, json!({"id":6,"result":{"data":[{"id":"x","hidden":true},{"id":"n","isDefault":true}]}}));
    assert!(matches!(&o.account[..],[AgentEvent::ModelsListed{models}] if models.len()==2&&models[0].efforts==["high"]&&models[1].is_default));
}

#[test]
fn late_completion_and_reused_item_ids_stay_in_their_turns() {
    let (mut a, mut o) = ready();
    for (turn_id, done, text) in [("a", false, ""), ("b", false, ""), ("a", true, "first"), ("b", true, "second"), ("a", true, "first")] {
        feed(&mut a, &mut o, item("main", turn_id, done, json!({"id":"i","type":"agentMessage","text":text})));
    }
    let finished = o.events.iter().filter_map(|r| if let AgentEvent::TextFinished { key, text } = &r.event { Some((key.as_str(), &**text)) } else { None }).collect::<Vec<_>>();
    assert_eq!(finished, [("x7/4:main/1:a/i", "first"), ("x7/4:main/1:b/i", "second")]);
}

#[test]
fn stopped_process_does_not_return_from_an_older_list() {
    let (mut a, mut o) = ready();
    let list = json!({"data":[{"itemId":"cmd","processId":"7","command":"sleep 10"}]});
    a.refresh_terminals(SID, &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":list}));
    a.refresh_terminals(SID, &mut o);
    a.command(90, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "7".into(), run: 1 }] }, &mut o);
    feed(&mut a, &mut o, json!({"id":8,"result":{"terminated":true}}));
    feed(&mut a, &mut o, json!({"id":7,"result":list}));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::WorkersRunning{workers,..} if workers.is_empty()));
}

#[test]
fn detached_before_open_and_unexpected_sandbox_never_send_queued_text() {
    for detach in [false, true] {
        let (mut a, mut o) = initialized(new_chat());
        a.command(1, SID, send(), &mut o);
        if detach {
            a.detach(SID, &mut o);
        }
        feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"sandbox":{"type":"dangerFullAccess"}}}));
        assert_eq!(parse(o.lines.last().unwrap())["method"], "thread/unsubscribe");
        assert!(!o.lines.iter().any(|line| line.message.is_some()));
        assert!(a.is_idle());
    }
}

#[test]
fn review_settings_refusal_precedes_input() {
    let (mut a, mut o) = ready();
    a.command(1, SID, send(), &mut o);
    let request = parse(&o.lines[0]);
    assert_eq!(request["method"], "thread/settings/update");
    assert!(request["params"].get("input").is_none());
    feed(&mut a, &mut o, json!({"id":request["id"],"error":{"message":"unsupported"}}));
    assert!(o.lines.iter().all(|l| l.message.is_none()));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::CommandRejected{message:Some(k),..} if k.as_str()=="client"));
}

#[test]
fn review_compact_ack_is_not_completion() {
    let (mut a, mut o) = ready();
    a.command(1, SID, AgentCommand::Compact, &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    a.command(1, SID, send(), &mut o);
    assert_eq!(o.lines.len(), 1);
    feed(&mut a, &mut o, turn("main", "compact", "inProgress"));
    feed(&mut a, &mut o, item("main", "compact", true, json!({"type":"contextCompaction","id":"c"})));
    feed(&mut a, &mut o, turn("main", "compact", "completed"));
    o.lines.clear();
    a.command(1, SID, send(), &mut o);
    assert_eq!(o.lines.len(), 1);
}

#[test]
fn review_orphaned_approval_cannot_be_answered_after_end() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":"req","method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","command":"echo"}}));
    let id = approval(&o).id;
    feed(&mut a, &mut o, turn("main", "t", "completed"));
    o.lines.clear();
    a.command(1, SID, answer(id, "accept", Default::default()), &mut o);
    assert!(o.lines.is_empty());
}

#[test]
fn review_permissions_must_match_visible_scope() {
    for profile in [json!({"network":{"enabled":true,"other":true}}), json!({"fileSystem":{"read":["/a"],"entries":[{"access":"write","path":{"type":"path","path":"/b","another":"/c"}}]}})] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"id":1,"method":"item/permissions/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","permissions":profile}}));
        assert!(o.lines.iter().any(|l| parse(l)["error"].is_object()));
    }
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":2,"method":"item/fileChange/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"f","grantRoot":"/work"}}));
    assert!(approval(&o).reason.as_deref().is_some_and(|s| s.contains("session") && s.contains("/work")));
    assert!(!approval(&o).options.iter().any(|o| o.kind == ApprovalChoice::AllowOnce));
}

#[test]
fn review_decisions_cannot_smuggle_extra_fields() {
    let (mut a, mut o) = ready();
    let network = json!({"applyNetworkPolicyAmendment":{"network_policy_amendment":{"action":"allow","host":"test.example"}}});
    feed(
        &mut a,
        &mut o,
        json!({"id":1,"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","command":"echo","availableDecisions":[network,{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["echo",false]}},{"applyNetworkPolicyAmendment":{"network_policy_amendment":{"action":"unknown","host":"example"}}}]}}),
    );
    assert_eq!(approval(&o).options.len(), 1);
    a.command(1, SID, answer(approval(&o).id, "network", Default::default()), &mut o);
    assert_eq!(parse(&o.lines[0])["result"]["decision"], network);
}

#[test]
fn review_secret_echo_never_enters_notices() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":1,"method":"item/tool/requestUserInput","params":{"threadId":"main","turnId":"t","itemId":"i","questions":[{"id":"q","isSecret":true,"question":"Q"}]}}));
    a.command(1, SID, answer(approval(&o).id, "answer", Answers(BTreeMap::from([("q".into(), vec!["private-value".into()])]))), &mut o);
    feed(&mut a, &mut o, json!({"method":"warning","params":{"threadId":"main","message":"echo private-value","details":"private-value"}}));
    assert!(!format!("{o:?}").contains("private-value"));
}

#[test]
fn review_unknown_rpc_with_unexpected_params_and_unknown_thread() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"future","id":"abc","params":{"threadId":123}}));
    assert_eq!(parse(&o.lines[0])["id"], "abc");
    feed(&mut a, &mut o, json!({"method":"unknown","params":{"threadId":"unseen"}}));
    assert_eq!(a.diagnostics.unknown, 2);
}

#[test]
fn review_codex_keys_survive_resume_and_separate_threads() {
    let key = |n, thread: &str, t: &str, i: &str| {
        let mut a = CodexAdapter::new(ConnectionId(n), Target::Local);
        let mut o = Outbox::default();
        a.attach(SID, spec(Open::Resume(thread.into())), &mut o);
        a.opened(0, SID, &json!({"thread":{"id":thread}}), &mut o);
        feed(&mut a, &mut o, item(thread, t, true, json!({"id":i,"type":"agentMessage","text":"ok"})));
        let AgentEvent::TextFinished { key, .. } = &o.events.last().unwrap().event else { panic!() };
        key.clone()
    };
    let k = key(1, "main", "a", "b/c");
    assert_ne!(k, key(2, "main", "a", "b/c"));
    assert_ne!(k, key(1, "other", "a", "b/c"));
    assert_ne!(k, key(1, "main", "a/b", "c"));
}

#[test]
fn review_malformed_terminal_page_cannot_clear_roster() {
    let (mut a, mut o) = ready();
    for (id, page) in [(6, json!({"data":[{"itemId":"a","processId":"1","command":"ok"}]})), (7, json!({"data":[{"command":"broken"}]}))] {
        a.refresh_terminals(SID, &mut o);
        feed(&mut a, &mut o, json!({"id":id,"result":page}));
    }
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::WorkersRunning { .. })).count(), 1);
}

#[test]
fn review_reused_terminal_id_invalidates_confirmation() {
    let (mut a, mut o) = ready();
    for (id, key) in [(6, "old"), (7, "new")] {
        a.refresh_terminals(SID, &mut o);
        feed(&mut a, &mut o, json!({"id":id,"result":{"data":[{"itemId":key,"processId":"1","command":"cmd"}]}}));
    }
    a.command(1, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "1".into(), run: 1 }] }, &mut o);
    assert_eq!(o.lines.len(), 2);
}

#[test]
fn review_bad_percent_and_account_change() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
    feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"A","rateLimits":{"primary":{"usedPercent":-1},"secondary":{"usedPercent":123}}}}));
    assert!(matches!(&o.account[0],AgentEvent::Quota(q) if q.buckets.iter().all(|b|b.used_percent.is_none())));
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":"chatgpt"}}));
    assert!(matches!(&o.account[1],AgentEvent::Quota(q) if q.account.as_deref()!=Some("A") && q.buckets.is_empty()));
}

#[test]
fn review_delta_before_start_preserves_output() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"main","turnId":"t","itemId":"i","delta":"early"}}));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"commandExecution","id":"i","command":"cmd","aggregatedOutput":null})));
    let state = apply(o);
    assert!(state.transcript().live().any(|b| matches!(&b.body,Body::Work(g) if g.operations[0].output.text=="early")));
}

#[test]
fn review_codex_100000_operations() {
    let (mut a, mut o) = ready();
    for i in 0..100_000 {
        let v = json!({"id":i.to_string(),"type":"commandExecution","command":"date","status":"completed","exitCode":0});
        a.item(0, "main", "t", &v, false, &mut o);
        a.item(1, "main", "t", &v, true, &mut o);
        assert!(matches!(o.events.last().map(|r| &r.event), Some(AgentEvent::OperationFinished { .. })));
        o.events.clear();
    }
    assert_eq!(a.diagnostics.dropped, 0);
    assert!(a.streams["main"].items.lookup("t", "0").is_none());
    assert!(a.streams["main"].items.lookup("t", "99999").is_some());
}

#[test]
fn review_end_without_observed_start_rejects_late_grant() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "old", "completed"));
    feed(&mut a, &mut o, json!({"id":10,"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"old","itemId":"i","command":"cmd"}}));
    assert!(!o.events.iter().any(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))));
}

#[test]
fn review_approval_without_active_turn_cannot_outlive_child() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"main"}}}));
    feed(&mut a, &mut o, json!({"id":1,"method":"mcpServer/elicitation/request","params":{"threadId":"child","turnId":null,"mode":"url","serverName":"server","message":"sign in","url":"https://example.test"}}));
    let key = approval(&o).id;
    feed(&mut a, &mut o, turn("child", "work", "inProgress"));
    feed(&mut a, &mut o, turn("child", "work", "completed"));
    o.lines.clear();
    a.command(1, SID, answer(key, "accept", Default::default()), &mut o);
    assert!(o.lines.is_empty());
}

#[test]
fn review_message_tracking_survives_missing_client_echoes() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":2,"result":{"data":[]}}));
    for i in 0..300 {
        o.lines.clear();
        let id = i.to_string();
        a.command(1, SID, AgentCommand::Send { message: id.clone().into(), text: "message".into(), attachments: vec![], settings: Default::default() }, &mut o);
        assert_eq!(o.lines.len(), 1);
        let rpc = parse(&o.lines[0]);
        feed(&mut a, &mut o, json!({"id":rpc["id"],"result":{"turn":{"id":id}}}));
        feed(&mut a, &mut o, turn("main", &id, "completed"));
    }
}

#[test]
fn review_conflicting_rpc_method_withdraws_prompt_once() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","command":"date"},"id":"same"}));
    let id = approval(&o).id;
    feed(&mut a, &mut o, json!({"method":"future","params":{},"id":"same"}));
    a.command(1, SID, answer(id, "accept", Default::default()), &mut o);
    assert_eq!(o.lines.len(), 1);
    assert!(parse(&o.lines[0])["error"].is_object());
}

#[test]
fn review_contradictory_settings_do_not_release_message() {
    let (mut a, mut o) = ready();
    a.command(1, SID, send(), &mut o);
    feed(&mut a, &mut o, json!({"method":"thread/settings/updated","params":{"threadId":"main","threadSettings":{"model":"other","effort":"high","sandboxPolicy":{"type":"readOnly"},"approvalPolicy":"never"}}}));
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    assert!(o.lines.iter().all(|l| l.message.is_none()));
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { message: Some(_), .. }));
}

#[test]
fn review_settings_ack_cannot_release_an_interrupted_send() {
    let (mut a, mut o) = ready();
    a.command(1, SID, send(), &mut o);
    feed(&mut a, &mut o, turn("main", "worker", "inProgress"));
    feed(&mut a, &mut o, turn("main", "worker", "completed"));
    a.command(2, SID, send(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    assert!(o.lines.iter().all(|l| l.message.is_none()));
}

#[test]
fn review_child_thread_reuse_does_not_redirect_a_stop() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"main"}}}));
    for round in 0..2 {
        o.lines.clear();
        a.refresh_terminals(SID, &mut o);
        for rpc in o.lines.iter().map(parse).collect::<Vec<_>>() {
            let main = rpc["params"]["threadId"] == "main";
            let data = if main == (round == 0) { json!([{"itemId":"cmd","processId":"42","command":"date"}]) } else { json!([]) };
            feed(&mut a, &mut o, json!({"id":rpc["id"],"result":{"data":data}}));
        }
    }
    o.lines.clear();
    a.command(1, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "42".into(), run: 1 }] }, &mut o);
    assert!(o.lines.is_empty());
    let AgentEvent::WorkersRunning { workers, .. } = &o.events.iter().rev().find(|r| matches!(r.event, AgentEvent::WorkersRunning { .. })).unwrap().event else { panic!() };
    let confirmed = vec![WorkerRun { id: workers[0].id.clone(), run: workers[0].run }];
    a.command(2, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed }, &mut o);
    assert_eq!(parse(&o.lines[0])["params"], json!({"threadId":"child","processId":"42"}));
}

#[test]
fn review_edit_with_truncated_diff_is_not_approved() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, item("main", "t", false, json!({"type":"fileChange","id":"i","changes":[{"path":"file","kind":{"type":"add"},"diff":"x".repeat(MAX_INPUT+1)}]})));
    feed(&mut a, &mut o, json!({"method":"item/fileChange/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i"},"id":1}));
    assert!(o.lines.iter().any(|l| parse(l)["error"].is_object()));
}

#[test]
fn review_approval_fallback_uses_operation_cwd() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, item("main", "t", false, json!({"type":"commandExecution","id":"i","command":"date","cwd":"elsewhere"})));
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i"},"id":1}));
    assert!(matches!(&approval(&o).subject,ApprovalSubject::Command{cwd:Some(path),..} if path=="elsewhere"));
}

#[test]
fn review_offer_matrix_preserves_wire_decisions() {
    let rules = json!({"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["git","status"]}});
    let deny = json!({"applyNetworkPolicyAmendment":{"network_policy_amendment":{"host":"example.test","action":"deny"}}});
    for (method, params, expected) in [
        ("item/commandExecution/requestApproval", json!({"command":"date","availableDecisions":["accept","acceptForSession",rules,deny,"decline","cancel"]}), json!(["accept", "acceptForSession", rules, deny, "decline", "cancel"])),
        ("item/fileChange/requestApproval", json!({"changes":[{"path":"file","kind":{"type":"add"},"diff":"x"}]}), json!(["accept", "acceptForSession", "decline", "cancel"])),
        ("item/fileChange/requestApproval", json!({"grantRoot":"/work"}), json!(["acceptForSession", "decline", "cancel"])),
    ] {
        let mut params = params;
        params["threadId"] = json!("main");
        params["turnId"] = json!("t");
        params["itemId"] = json!("i");
        for (index, decision) in expected.as_array().unwrap().iter().enumerate() {
            let (mut a, mut o) = ready();
            feed(&mut a, &mut o, json!({"method":method,"id":u64::MAX,"params":params}));
            let q = approval(&o);
            assert_eq!(q.options.len(), expected.as_array().unwrap().len());
            a.command(1, SID, answer(q.id, &q.options[index].id, Default::default()), &mut o);
            assert_eq!(parse(&o.lines[0]), json!({"id":u64::MAX,"result":{"decision":decision}}));
        }
    }
}

#[test]
fn review_grant_and_elicitation_wire_shapes() {
    let profile = json!({"network":{"enabled":true},"fileSystem":{"read":["/a"],"write":["/b"]}});
    for (option, want) in [("turn", json!({"scope":"turn","permissions":profile})), ("session", json!({"scope":"session","permissions":profile})), ("decline", json!({"scope":"turn","permissions":{}}))] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"id":"p","method":"item/permissions/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","permissions":profile}}));
        a.command(1, SID, answer(approval(&o).id, option, Default::default()), &mut o);
        assert_eq!(parse(&o.lines[0]), json!({"id":"p","result":want}));
    }
    for action in ["accept", "decline", "cancel"] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"method":"mcpServer/elicitation/request","id":"e","params":{"threadId":"main","turnId":null,"mode":"url","serverName":"server","message":"sign in","url":"https://example.test"}}));
        a.command(1, SID, answer(approval(&o).id, action, Default::default()), &mut o);
        assert_eq!(parse(&o.lines[0]), json!({"id":"e","result":{"action":action,"content":null,"_meta":null}}));
    }
}

#[test]
fn review_form_rejects_non_offered_answer() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"mcpServer/elicitation/request","id":"e","params":{"threadId":"main","mode":"form","requestedSchema":{"properties":{"fruit":{"type":"string","enum":["apple","pear"]}},"required":["fruit"]}}}));
    let id = approval(&o).id;
    for fruit in ["wrong", "apple"] {
        a.command(1, SID, answer(id, "answer", Answers(BTreeMap::from([("fruit".into(), vec![fruit.into()])]))), &mut o);
    }
    assert_eq!(parse(&o.lines[0])["result"]["content"], json!({"fruit":"apple"}));
}

#[test]
fn opening_requests_explicit_effort_and_uses_only_the_confirmed_value() {
    for mut chat in [new_chat(), spec(Open::Resume("main".into()))] {
        chat.settings.effort = Some("xhigh".into());
        for reply in [json!("xhigh"), json!("low"), Value::Null] {
            let mut a = CodexAdapter::new(CONN, Target::Local);
            let mut o = Outbox::default();
            a.attach(SID, chat.clone(), &mut o);
            a.started(10, &mut o);
            feed(&mut a, &mut o, json!({"id":1,"result":{"userAgent":"syntra/0.177.4"}}));
            let open = parse(o.lines.last().unwrap());
            assert_eq!(open["params"]["config"], json!({"model_reasoning_effort":"xhigh","features.default_mode_request_user_input":true}));
            assert_eq!(open["params"]["approvalsReviewer"], "user");
            assert!(open["params"].get("input").is_none());
            feed(&mut a, &mut o, json!({"id":open["id"],"result":{"thread":{"id":"main"},"reasoningEffort":reply}}));
            o.lines.clear();
            a.command(1, SID, message("first", chat.settings.clone()), &mut o);
            assert_eq!(o.lines.len(), 1);
            let sent = parse(&o.lines[0]);
            assert_eq!(sent["params"]["effort"], "xhigh");
            if reply == "xhigh" {
                assert_eq!(sent["method"], "turn/start");
            } else {
                assert_eq!(sent["method"], "thread/settings/update");
                assert!(sent["params"].get("input").is_none());
            }
        }
    }
}

#[test]
fn review_effort_missing_from_open_response_needs_confirmation() {
    let mut spec = new_chat();
    spec.settings.effort = Some("low".into());
    let (mut a, mut o) = initialized(spec.clone());
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"}}}));
    a.command(1, SID, AgentCommand::Send { message: "m".into(), settings: spec.settings, text: "test".into(), attachments: vec![] }, &mut o);
    assert_eq!(parse(o.lines.last().unwrap())["method"], "thread/settings/update");
}

#[test]
fn review_malformed_partial_reply_does_not_consume_pending_init() {
    let mut a = CodexAdapter::new(CONN, Target::Local);
    let mut o = Outbox::default();
    a.attach(SID, new_chat(), &mut o);
    a.started(1, &mut o);
    feed(&mut a, &mut o, json!({"id":1}));
    feed(&mut a, &mut o, json!({"id":1,"result":{}}));
    assert_eq!(parse(o.lines.last().unwrap())["method"], "thread/start");
}

#[test]
fn review_sparse_patch_during_owner_refresh_uses_new_account() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
    feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"A","rateLimits":{"primary":{"usedPercent":11}}}}));
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":"chatgpt"}}));
    feed(&mut a, &mut o, json!({"method":"account/rateLimits/updated","params":{"rateLimits":{"primary":{"usedPercent":88}}}}));
    feed(&mut a, &mut o, json!({"id":6,"result":{"account":{"type":"chatgpt"}}}));
    feed(&mut a, &mut o, json!({"id":7,"result":{"accountId":"B","rateLimits":{"primary":{"usedPercent":22}}}}));
    assert!(matches!(o.account.last(),Some(AgentEvent::Quota(q)) if q.account.as_deref()==Some("B") && q.buckets[0].used_percent==Some(88.)));
}

#[test]
fn feedback31_codex_missing_account_id_does_not_reuse_the_last_verified_workspace() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":3,"result":{"userId":"demo","account":{"type":"chatgpt","planType":"plus"}}}));
    feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"A","rateLimits":{"primary":{"usedPercent":11}}}}));
    assert!(matches!(o.account.last(),Some(AgentEvent::Quota(q)) if q.account.as_deref()==Some("verified:demo:A:plus")));
    a.limits(110, &json!({"rateLimits":{"primary":{"usedPercent":55}}}), &mut o);
    assert!(matches!(o.account.last(),Some(AgentEvent::Quota(q)) if q.account.is_none() && q.buckets[0].used_percent==Some(55.)));
    feed(&mut a, &mut o, json!({"method":"account/rateLimits/updated","params":{"rateLimits":{"primary":{"usedPercent":77}}}}));
    assert!(matches!(o.account.last(),Some(AgentEvent::Quota(q)) if q.account.is_none() && q.buckets[0].used_percent==Some(77.)));
}

#[test]
fn review_compaction_without_turn_and_dual_boundaries() {
    let (mut a, mut o) = ready();
    a.command(1, SID, AgentCommand::Compact, &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    feed(&mut a, &mut o, item("main", "compact", true, json!({"type":"contextCompaction","id":"c"})));
    feed(&mut a, &mut o, json!({"method":"thread/compacted","params":{"threadId":"main","turnId":"compact"}}));
    assert_eq!(o.events.iter().filter(|e| matches!(e.event, AgentEvent::HistoryBoundary { .. })).count(), 1);
    o.lines.clear();
    a.command(1, SID, send(), &mut o);
    assert_eq!(o.lines.len(), 1);
}

#[test]
fn review_late_process_end_cannot_stop_new_item() {
    let (mut a, mut o) = ready();
    for (id, key) in [(6, "old"), (7, "new")] {
        a.refresh_terminals(SID, &mut o);
        feed(&mut a, &mut o, json!({"id":id,"result":{"data":[{"itemId":key,"processId":"1","command":"cmd"}]}}));
    }
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"commandExecution","id":"old","command":"date","processId":"1","exitCode":0})));
    o.lines.clear();
    a.command(1, SID, AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![WorkerRun { id: "1".into(), run: 2 }] }, &mut o);
    assert_eq!(o.lines.len(), 1);
}

#[test]
fn review_wrapped_windows_command_preserves_literal_path() {
    let (mut a, mut o) = ready();
    let command = r"cmd /c dir\notes";
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","id":13,"params":{"threadId":"main","turnId":"t","itemId":"i","command":command}}));
    assert!(matches!(&approval(&o).subject, ApprovalSubject::Command{command:shown,..} if shown==command));
}

#[test]
fn review_approval_preserves_program_flags_and_argument_boundaries() {
    let (mut a, mut o) = ready();
    let command = r#"'/project/tools/bash' -lc 'echo hello'"#;
    let rule = json!(["/project/tools/bash", "-lc", "echo hello"]);
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","id":13,"params":{"threadId":"main","turnId":"t","itemId":"i","command":command,"availableDecisions":[{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":rule}}]}}));
    assert!(matches!(&approval(&o).subject, ApprovalSubject::Command{command:shown,extra,..} if shown==command && extra[0].contains("/project/tools/bash -lc")));
    assert!(matches!(&approval(&o).options[0].kind, ApprovalChoice::AllowRule{rule:shown} if shown==r#"/project/tools/bash -lc "echo hello""#));
}

#[test]
fn review_cannot_approve_partial_file_list() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"item/fileChange/requestApproval","id":7,"params":{"threadId":"main","turnId":"t","itemId":"i","changes":[{"kind":{"type":"add"},"path":"one","diff":"visible"},{"kind":{"type":"add"},"diff":"missing path"}]}}));
    assert!(!o.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
    assert!(parse(&o.lines[0])["error"].is_object());
}

#[test]
fn review_detached_thread_cannot_replay_old_requests_into_reopened_session() {
    let (mut a, mut o) = ready();
    a.attach(SessionId(2), new_chat(), &mut o);
    a.detach(SID, &mut o);
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","id":13,"params":{"threadId":"main","turnId":"old","itemId":"i","command":"date"}}));
    a.attach(SID, spec(Open::Resume("main".into())), &mut o);
    let resume = parse(o.lines.last().unwrap());
    feed(&mut a, &mut o, json!({"id":resume["id"],"result":{"thread":{"id":"main"}}}));
    assert!(o.events.iter().any(|e| matches!(e.event, AgentEvent::Ready(_))));
    assert!(!o.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
    assert!(o.lines.iter().any(|l| parse(l)["id"] == 13 && parse(l)["error"].is_object()));
}

#[test]
fn rpc_and_turn_failures_preserve_safe_codes_and_drop_provider_text() {
    let (mut a, mut o) = ready();
    a.command(1, SID, send(), &mut o);
    let request = parse(&o.lines[0]);
    feed(&mut a, &mut o, json!({"id":request["id"], "error":{"code":-32602, "message":"invalid private config in /home/secret"}}));
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::CommandRejected { reason: RejectReason::Refused, detail: Some(text), .. } if text.contains("-32602") && text.contains("model") && text.contains("модел"))));
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    let mut completed = turn("main", "t", "failed");
    completed["params"]["turn"]["error"] = json!({"message":"private /home/secret", "codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":429}}});
    feed(&mut a, &mut o, completed);
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } if message.contains("HTTP 429") && message.contains("limit") && message.contains("лимит"))));
    assert!(!format!("{o:?}").contains("private"));
    assert!(!format!("{o:?}").contains("/home/secret"));
}

#[test]
fn codex_setup_rejection_is_reported_without_waiting_for_a_timeout() {
    let mut a = CodexAdapter::new(CONN, Target::Local);
    let mut o = Outbox::default();
    a.started(10, &mut o);
    feed(&mut a, &mut o, json!({"id":1, "error":{"code":-32601, "message":"private"}}));
    assert!(o.account.iter().any(|e| matches!(e, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail, .. } if detail.contains("CLI") && detail.contains("-32601") && !detail.contains("private"))));
}

#[test]
fn codex_diagnostics_distinguish_context_limits_network_and_unknown_tool_errors() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"error", "params":{"threadId":"main", "turnId":"t", "willRetry":true, "error":{"message":"connection refused private"}}}));
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::Notice { detail: Some(text), .. } if text.contains("proxy") && text.contains("прокси"))));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"mcpToolCall","id":"op","error":{"message":"invalid private"}})));
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::OperationFinished { result, .. } if result.error.as_deref().is_some_and(|text| text.contains("MCP")))));
    let mut failed = turn("main", "t", "failed");
    failed["params"]["turn"]["error"] = json!({"message":"private","codexErrorInfo":"contextWindowExceeded"});
    feed(&mut a, &mut o, failed);
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } if message.contains("context") && message.contains("контекст"))));
    a.exited(Some(12), "private /home/me", &mut o);
    assert!(!format!("{o:?}").contains("private"));
}

#[test]
fn review_diagnostics_keep_the_reason_but_never_credentials() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"warning","params":{"message":"model is not available"}}));
    assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::Notice { text, .. } if text == crate::diagnostic::MODEL)));
    let sensitive = "Authorization: Bearer synthetic-value";
    feed(&mut a, &mut o, json!({"method":"warning","params":{"message":"warning","details":sensitive}}));
    feed(&mut a, &mut o, json!({"id":2,"error":{"message":sensitive}}));
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"turn/completed","params":{"threadId":"main","turn":{"id":"t","status":"failed","error":{"message":sensitive}}}}));
    assert!(!format!("{o:?}").contains("synthetic-value"));
}

#[test]
fn review_approval_cannot_hide_text_as_translation() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"item/commandExecution/requestApproval","id":13,"params":{"threadId":"main","turnId":"t","itemId":"i","command":"date\u{1e}one\u{1f}two\u{1e}"}}));
    assert!(!o.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
}

#[test]
fn review_operation_error_cannot_echo_a_secret_answer() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"id":1,"method":"item/tool/requestUserInput","params":{"threadId":"main","turnId":"t","itemId":"i","questions":[{"id":"q","isSecret":true,"question":"Q"}]}}));
    a.command(1, SID, answer(approval(&o).id, "answer", Answers(BTreeMap::from([("q".into(), vec!["private-value".into()])]))), &mut o);
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"mcpToolCall","id":"op","error":{"message":"invalid private-value"}})));
    assert!(!format!("{o:?}").contains("private-value"));
}

#[test]
fn review_steer_reply_confirms_only_the_requested_turn_even_without_echo() {
    for returned in ["t", "other"] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, turn("main", "t", "inProgress"));
        a.command(1, SID, AgentCommand::Steer { turn: "t".into(), message: "m".into(), text: "edit".into(), attachments: vec![] }, &mut o);
        let id = parse(&o.lines[0])["id"].clone();
        feed(&mut a, &mut o, json!({"id":id,"result":{"turnId":returned}}));
        if returned == "t" {
            assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::MessageAccepted{key} if key.as_str()=="m")));
        } else {
            assert!(o.events.iter().any(|e| matches!(e.event, AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, .. })));
        }
    }
}

#[test]
fn delayed_start_confirms_only_matching_active_user_turn() {
    for returned in ["t", "other"] {
        let (mut a, mut o) = ready();
        a.command(1, SID, send(), &mut o);
        feed(&mut a, &mut o, json!({"id":6,"result":{}}));
        feed(&mut a, &mut o, turn("main", "t", "inProgress"));
        feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":returned,"status":"inProgress"}}}));
        assert_eq!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::UserTurnConfirmed{turn,..} if turn.as_str()=="t")), returned == "t");
        assert_eq!(o.events.iter().filter(|e| matches!(&e.event, AgentEvent::TurnStarted { .. })).count(), 1);
    }
}

#[test]
fn review_unsolicited_turn_before_refused_start_does_not_confirm_message() {
    let (mut a, mut o) = ready();
    a.command(1, SID, send(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{}}));
    assert_eq!(parse(o.lines.last().unwrap())["method"], "turn/start");
    feed(&mut a, &mut o, turn("main", "unrelated", "inProgress"));
    feed(&mut a, &mut o, json!({"id":7,"error":{"message":"busy"}}));
    assert!(!o.events.iter().any(|e| matches!(e.event, AgentEvent::TurnStarted { origin: TurnOrigin::User { .. }, .. } | AgentEvent::MessageAccepted { .. })));
}

#[test]
fn review_incomplete_cached_edit_cannot_grant_root_or_erase_known_history() {
    let (mut a, mut o) = ready();
    let changes = json!([{"path":"one","kind":{"type":"add"},"diff":"abc"},{"kind":{"type":"add"},"diff":"no path"}]);
    feed(&mut a, &mut o, item("main", "t", false, json!({"type":"fileChange","id":"i","changes":changes})));
    feed(&mut a, &mut o, json!({"id":20,"method":"item/fileChange/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","grantRoot":"/work"}}));
    assert!(!o.events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"fileChange","id":"i","changes":changes})));
    assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationFinished{result,..} if result.changes.len()==1 && result.changes[0].path=="one")));
}

#[test]
fn abandoned_items_leave_room_for_the_next_turn_and_accept_late_snapshots() {
    let (mut a, mut o) = ready();
    for n in 0..3 {
        let t = n.to_string();
        feed(&mut a, &mut o, turn("main", &t, "inProgress"));
        for i in 0..800 {
            a.item(0, "main", &t, &json!({"id":i.to_string(),"type":"agentMessage"}), false, &mut o);
        }
        feed(&mut a, &mut o, turn("main", &t, "completed"));
    }
    feed(&mut a, &mut o, item("main", "2", true, json!({"id":"799","type":"agentMessage","text":"late"})));
    feed(&mut a, &mut o, turn("main", "next", "inProgress"));
    feed(&mut a, &mut o, item("main", "next", true, json!({"id":"799","type":"agentMessage","text":"new"})));
    assert_eq!(a.diagnostics().dropped, 0);
    let texts: Vec<_> = o
        .events
        .iter()
        .filter_map(|r| match &r.event {
            AgentEvent::TextFinished { text, .. } => Some(text.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["late", "new"]);
}

#[test]
fn closed_turn_rejects_late_starts_but_keeps_background_output() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, item("main", "t", false, json!({"type":"commandExecution","id":"bg","command":"date"})));
    feed(&mut a, &mut o, turn("main", "t", "completed"));
    o.events.clear();
    feed(&mut a, &mut o, item("main", "t", false, json!({"type":"fileChange","id":"late"})));
    for id in ["late", "bg"] {
        feed(&mut a, &mut o, json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"main","turnId":"t","itemId":id,"delta":"ok"}}));
    }
    assert!(matches!(&o.events[..], [crate::Routed { event: AgentEvent::OperationOutput { key, .. }, .. }] if key.as_str().ends_with("/bg")));
}

#[test]
fn conflicting_rpc_does_not_suppress_the_invalid_line_notice() {
    let (mut a, mut o) = ready();
    for command in ["first", "second"] {
        feed(&mut a, &mut o, json!({"id":"same","method":"item/commandExecution/requestApproval","params":{"threadId":"main","turnId":"t","itemId":"i","command":command}}));
    }
    o.events.clear();
    for _ in 0..3 {
        a.line(1, b"{", &mut o);
    }
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { .. })).count(), 1);
}

#[test]
fn empty_turn_completed_before_start_reply_waits_for_matching_rpc() {
    for (status, expected) in [("completed", TurnOutcome::Completed), ("interrupted", TurnOutcome::Interrupted), ("failed", TurnOutcome::Failed { message: threads::TURN_FAILED.into() }), ("unknown", TurnOutcome::Unknown)] {
        let (mut a, mut o) = ready();
        a.command(1, SID, send(), &mut o);
        feed(&mut a, &mut o, json!({"id":6,"result":{}}));
        o.events.clear();
        let mut completed = turn("main", "next", status);
        completed["params"]["turn"]["error"] = json!({"message":"reason"});
        feed(&mut a, &mut o, completed.clone());
        feed(&mut a, &mut o, turn("main", "other", "completed"));
        feed(&mut a, &mut o, turn("main", "next", "inProgress"));
        assert!(o.events.is_empty());
        feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":"next"}}}));
        feed(&mut a, &mut o, completed);
        let events: Vec<_> = o.events.iter().map(|r| &r.event).collect();
        assert!(matches!(events.as_slice(), [AgentEvent::SettingsApplied(_), AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } }, AgentEvent::TurnEnded { turn: end, outcome }]
            if turn.as_str() == "next" && message.as_str() == "client" && end == turn && *outcome == expected));
        let state = apply(o);
        assert!(state.status().turn.is_none());
        assert_eq!(state.status().finished_turns, 1);
    }
}

#[test]
fn early_failed_completion_accepts_details_only_for_the_acknowledged_turn() {
    for (notification, matches_ack) in [(true, true), (false, true), (true, false), (false, false)] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"id":3,"result":{"account":{"type":"chatgpt"}}}));
        feed(&mut a, &mut o, json!({"id":4,"result":{"accountId":"owner","rateLimits":{}}}));
        a.command(1, SID, send(), &mut o);
        feed(&mut a, &mut o, json!({"id":6,"result":{}}));
        o = Outbox::default();
        for id in ["next", "other"] {
            feed(&mut a, &mut o, turn("main", id, "failed"));
        }
        let id = if matches_ack { "next" } else { "other" };
        let reason = json!({"codexErrorInfo":"usageLimitExceeded"});
        let detail = if notification {
            json!({"method":"error","params":{"threadId":"main","turnId":id,"willRetry":false,"error":reason}})
        } else {
            let mut detailed = turn("main", id, "failed");
            detailed["params"]["turn"]["error"] = reason;
            detailed
        };
        feed(&mut a, &mut o, detail.clone());
        feed(&mut a, &mut o, turn("main", id, "failed"));
        assert!(o.events.is_empty() && o.account.is_empty());
        feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":"next"}}}));
        feed(&mut a, &mut o, detail);
        assert_eq!(o.account.iter().filter(|e| matches!(e, AgentEvent::Quota(q) if q.blocked == Some(true))).count(), usize::from(matches_ack));
        let state = apply(o);
        assert_eq!(state.status().finished_turns, 1);
        assert_eq!(state.status().last_finished_turn.as_ref().map(NativeId::as_str), Some("next"));
        assert_eq!(state.status().failure == Some(syntra_core::failure::FailureKind::Quota), matches_ack);
        assert_eq!(state.transcript().len(), 1);
    }
}

#[test]
fn unrelated_empty_completion_does_not_confirm_or_end_the_requested_turn() {
    for accepted in [false, true] {
        let (mut a, mut o) = ready();
        a.command(1, SID, send(), &mut o);
        feed(&mut a, &mut o, json!({"id":6,"result":{}}));
        o.events.clear();
        feed(&mut a, &mut o, turn("main", "other", "completed"));
        assert!(o.events.is_empty());
        if accepted {
            feed(&mut a, &mut o, json!({"id":7,"result":{"turn":{"id":"next"}}}));
            let state = apply(o);
            assert_eq!(state.status().turn.as_ref().unwrap().id.as_str(), "next");
            assert_eq!(state.status().finished_turns, 0);
        } else {
            feed(&mut a, &mut o, json!({"id":7,"error":{"message":"busy"}}));
            assert!(matches!(&o.events[..], [crate::Routed { event: AgentEvent::CommandRejected { .. }, .. }]));
        }
    }
}

#[test]
fn observed_work_is_settled_when_the_turn_start_was_missing() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, item("main", "lost", false, json!({"type":"fileChange","id":"i"})));
    feed(&mut a, &mut o, turn("main", "lost", "interrupted"));
    feed(&mut a, &mut o, turn("main", "lost", "interrupted"));
    let state = apply(o);
    assert_eq!(state.status().finished_turns, 1);
    assert!(matches!(&state.transcript().live().next().unwrap().body, Body::Work(g) if g.operations[0].result.status == OperationStatus::Cancelled));
}

#[test]
fn shared_item_ids_and_turn_ids_keep_commands_on_the_selected_chat() {
    let (mut a, mut o) = ready();
    a.attach(SessionId(2), new_chat(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{"thread":{"id":"other"}}}));
    for thread in ["main", "other"] {
        feed(&mut a, &mut o, turn(thread, "same", "inProgress"));
        feed(&mut a, &mut o, item(thread, "same", true, json!({"type":"agentMessage","id":"i","text":thread})));
    }
    feed(&mut a, &mut o, turn("main", "same", "completed"));
    feed(&mut a, &mut o, turn("main", "next", "inProgress"));
    o.lines.clear();
    for session in [SID, SessionId(2), SessionId(99)] {
        a.command(1, session, AgentCommand::Interrupt { turn: "same".into() }, &mut o);
    }
    assert_eq!(o.lines.len(), 1);
    let line = &o.lines[0];
    assert_eq!(line.session, Some(SessionId(2)));
    assert_eq!(line.only_during, Some("same".into()));
    assert_eq!(parse(line)["params"], json!({"threadId":"other","turnId":"same"}));
    assert!(o.events.iter().any(|r| r.session == SID && matches!(r.event, AgentEvent::CommandRejected { reason: RejectReason::StaleTurn, .. })));
    assert!(o.events.iter().any(|r| r.session == SessionId(99) && matches!(r.event, AgentEvent::CommandRejected { reason: RejectReason::StaleConnection, .. })));
}

#[test]
fn missing_rollout_is_scoped_to_resume_and_redacts_identifiers() {
    for (message, reason) in [
        ("no rollout found for thread id gone", DisconnectReason::MissingHistory),
        ("permission denied", DisconnectReason::PermissionDenied),
        ("authentication required", DisconnectReason::SignedOut),
        ("connection reset", DisconnectReason::ProcessExited),
        ("no rollout found for thread id unrelated", DisconnectReason::ProtocolError),
    ] {
        let (mut a, mut o) = initialized(spec(Open::Resume("gone".into())));
        feed(&mut a, &mut o, json!({"id":5,"error":{"code":-32602,"message":message}}));
        assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::Disconnected { reason: r, detail, .. } if *r == reason && !detail.contains("gone"))));
        assert!(!o.lines.iter().any(|line| parse(line)["method"] == "turn/start"));
    }
}

#[test]
fn child_history_is_scoped_to_native_parent_and_reconciles_live_items() {
    let (mut a, mut out) = ready();
    feed(&mut a, &mut out, turn("main", "parent", "inProgress"));
    feed(&mut a, &mut out, item("main", "parent", true, json!({"type":"collabAgentToolCall","id":"spawn-tool","tool":"spawnAgent","receiverThreadIds":["kid"],"prompt":"Wait for a minute."})));
    for id in ["kid", "sibling"] {
        feed(&mut a, &mut out, item("main", "parent", true, json!({"type":"subAgentActivity","id":id,"kind":"started","agentThreadId":id,"agentPath":"/root/idle_minute"})));
    }
    let worker = WorkerRun { id: "kid".into(), run: 1 };
    for _ in 0..2 {
        a.command(1, SID, AgentCommand::ReadWorker { worker: worker.clone() }, &mut out);
    }
    assert_eq!(out.lines.len(), 1);
    let read = parse(&out.lines[0]);
    assert_eq!(read["method"], "thread/read");
    assert_eq!(read["params"], json!({"threadId":"kid","includeTurns":false}));
    feed(&mut a, &mut out, json!({"id":read["id"],"result":{"thread":{"id":"kid","parentThreadId":"main"}}}));
    let list = parse(&out.lines[1]);
    assert_eq!(list["method"], "thread/turns/list");
    assert_eq!(list["params"]["threadId"], "kid");
    assert_eq!(list["params"]["itemsView"], "full");
    let shell = json!({"type":"commandExecution","id":"sh","command":"echo after","status":"inProgress"});
    feed(&mut a, &mut out, turn("kid", "work", "inProgress"));
    feed(&mut a, &mut out, item("kid", "work", false, shell.clone()));
    feed(&mut a, &mut out, json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"kid","turnId":"work","itemId":"sh","delta":"after"}}));
    let assignment = json!({"type":"userMessage","id":"ask","content":[{"type":"text","text":"Wait for a minute."}]});
    feed(&mut a, &mut out, json!({"id":list["id"],"result":{"data":[{"id":"work","status":"inProgress","items":[assignment,shell]}]}}));
    feed(&mut a, &mut out, item("sibling", "other", true, json!({"id":"answer","type":"agentMessage","text":"sibling only"})));
    a.command(2, SID, AgentCommand::StopWorkers { kind: WorkerKind::Agent, confirmed: vec![worker.clone()] }, &mut out);
    let stop = parse(out.lines.last().unwrap());
    assert_eq!(stop["method"], "turn/interrupt");
    assert_eq!(stop["params"], json!({"threadId":"kid","turnId":"work"}));
    assert_eq!(out.lines.last().unwrap().scope, Scope::Worker("kid".into()));
    assert_eq!(out.lines.last().unwrap().only_during, Some("work".into()));
    assert_eq!(out.lines.last().unwrap().stop.as_ref(), Some(&worker));
    feed(&mut a, &mut out, json!({"method":"item/agentMessage/delta","params":{"threadId":"kid","turnId":"work","itemId":"answer","delta":"re"}}));
    a.command(3, SID, AgentCommand::ReadWorker { worker }, &mut out);
    let read = parse(out.lines.last().unwrap());
    feed(&mut a, &mut out, json!({"id":read["id"],"result":{"thread":{"id":"kid","parentThreadId":"main"}}}));
    let list = parse(out.lines.last().unwrap());
    let result = json!({"id":"answer","type":"agentMessage","text":"ready"});
    feed(&mut a, &mut out, json!({"id":list["id"],"result":{"data":[{"id":"work","status":"completed","items":[assignment,{"id":"sh","type":"commandExecution","command":"echo after","status":"completed","aggregatedOutput":"after","exitCode":0},result]}]}}));
    feed(&mut a, &mut out, item("kid", "work", true, result));
    let state = apply(out);
    assert_eq!(state.status().turn.as_ref().unwrap().id.as_str(), "parent");
    let kid = state.stream(&"kid".into()).unwrap();
    let blocks: Vec<_> = kid.live().map(|b| &b.body).collect();
    assert_eq!(blocks.len(), 3);
    assert!(matches!(blocks[0], Body::User {text,..} if text.as_ref()=="Wait for a minute."));
    assert!(matches!(blocks[1], Body::Work(g) if g.operations.len()==1 && g.operations[0].output.text=="after"));
    assert!(matches!(blocks[2], Body::Assistant {text, complete:true,..} if text=="ready"));
    assert_eq!(state.workers().get(&"kid".into()).unwrap().status, WorkerStatus::Completed);
    assert_eq!(state.workers().get(&"sibling".into()).unwrap().status, WorkerStatus::Running);
}

#[test]
fn child_history_denies_unknown_parent_wrong_scope_and_account_switch() {
    for case in ["wrong_parent", "unknown", "changed_account", "retry", "missing"] {
        let (mut a, mut out) = ready();
        feed(&mut a, &mut out, item("main", "p", true, json!({"id":"i","type":"subAgentActivity","agentThreadId":"kid","kind":"started"})));
        let id = if case == "unknown" { "guessed" } else { "kid" };
        a.command(1, SID, AgentCommand::ReadWorker { worker: WorkerRun { id: id.into(), run: 1 } }, &mut out);
        if case == "unknown" {
            assert!(out.lines.is_empty());
            continue;
        }
        let request = parse(&out.lines[0]);
        if case == "changed_account" {
            feed(&mut a, &mut out, json!({"method":"account/updated","params":{"authMode":null}}));
            feed(&mut a, &mut out, json!({"method":"item/agentMessage/delta","params":{"threadId":"kid","turnId":"t","itemId":"i","delta":"foreign"}}));
            assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::TextDelta { .. })));
        }
        if case == "retry" || case == "missing" {
            let code = if case == "retry" { -32000 } else { -32601 };
            feed(&mut a, &mut out, json!({"id":request["id"],"error":{"code":code,"message":"failure"}}));
        } else {
            let parent = if case == "wrong_parent" { "other" } else { "main" };
            feed(&mut a, &mut out, json!({"id":request["id"],"result":{"thread":{"id":"kid","parentThreadId":parent}}}));
        }
        assert_eq!(out.lines.len(), 1);
        let state = apply(out);
        let expected = if case == "retry" { WorkerHistory::Failed } else { WorkerHistory::Unavailable };
        assert_eq!(state.status().worker_history[&NativeId::from("kid")], (1, expected));
    }
}

fn skills_ready() -> (CodexAdapter, Outbox) {
    let target = Target::wsl("id", "lab", "user");
    let mut a = CodexAdapter::new(CONN, target.clone());
    let mut o = Outbox::default();
    let mut spec = new_chat();
    spec.cwd.target = target;
    a.attach(SID, spec, &mut o);
    a.started(0, &mut o);
    feed(&mut a, &mut o, json!({"id":1,"result":{}}));
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"},"cwd":"/project","model":"m","reasoningEffort":"high"}}));
    assert_eq!(parse(o.lines.last().unwrap()), json!({"id":6,"method":"skills/list","params":{"cwds":["/project"],"forceReload":false}}));
    (a, Outbox::default())
}

fn skill_reply(id: i64) -> Value {
    json!({"id":id,"result":{"data":[{"cwd":"/wrong","skills":[{"name":"other","enabled":true,"path":"/other"}]},{"cwd":"/project","skills":[
        {"name":"repo:check","path":"/home/user/skills/check/SKILL.md","enabled":true},
        {"name":"off","path":"/disabled","enabled":false},
        {"name":"relative","path":"relative/SKILL.md","enabled":true},
        {"name":"conflict","path":"/a","enabled":true},
        {"name":"conflict","path":"/b","enabled":true},
        {"name":"bad name","path":"/c","enabled":true}
    ]}]}})
}

#[test]
fn enabled_skills_are_typed_only_for_exact_leading_mentions_in_the_opened_cwd() {
    let (mut a, mut o) = skills_ready();
    feed(&mut a, &mut o, skill_reply(6));
    assert!(matches!(&o.events[0].event, AgentEvent::CommandsListed { names } if names == &["$repo:check"]));
    let settings = a.streams["main"].settings.clone();
    a.command(1, SID, AgentCommand::Send { message: "msg".into(), text: "$repo:check now".into(), settings, attachments: vec![] }, &mut o);
    let start = parse(o.lines.last().unwrap());
    assert_eq!(start["method"], "turn/start");
    assert_eq!(start["params"]["input"][0]["text"], "$repo:check now");
    let skill = json!({"type":"skill","name":"repo:check","path":"/home/user/skills/check/SKILL.md"});
    assert_eq!(start["params"]["input"][1], skill);
    feed(&mut a, &mut o, turn("main", "active", "inProgress"));
    for text in ["$HOME", "$repo:checkx", "$ repo:check", "use $repo:check", "$repo:check"] {
        a.command(2, SID, AgentCommand::Steer { message: text.into(), turn: "active".into(), text: text.into(), attachments: vec![] }, &mut o);
        let steer = parse(o.lines.last().unwrap());
        assert_eq!(steer["method"], "turn/steer");
        assert_eq!(steer["params"]["input"][0]["text"], text);
        assert_eq!(steer["params"]["input"][1], if text == "$repo:check" { skill.clone() } else { Value::Null });
    }
}

#[test]
fn skill_refresh_coalesces_and_rejects_stale_or_detached_replies() {
    let (mut a, mut o) = skills_ready();
    let changed = json!({"method":"skills/changed","params":{}});
    for _ in 0..10 {
        feed(&mut a, &mut o, changed.clone());
    }
    feed(&mut a, &mut o, skill_reply(6));
    assert_eq!(o.lines.len(), 1);
    assert_eq!(parse(&o.lines[0])["params"]["forceReload"], true);
    assert!(o.events.is_empty());
    feed(&mut a, &mut o, skill_reply(7));
    feed(&mut a, &mut o, changed);
    assert!(matches!(&o.events.last().unwrap().event, AgentEvent::CommandsListed { names } if names.is_empty()));
    a.detach(SID, &mut o);
    o = Outbox::default();
    feed(&mut a, &mut o, skill_reply(8));
    assert!(o.events.is_empty());
}

#[test]
fn skills_are_bounded_and_do_not_cross_session_cwd_or_account() {
    let (mut a, mut o) = skills_ready();
    let mut second = new_chat();
    second.cwd.target = a.target.clone();
    second.cwd.path = "/second".into();
    a.attach(SessionId(2), second, &mut o);
    feed(&mut a, &mut o, json!({"id":7,"result":{"thread":{"id":"second","cwd":"/second"}}}));
    assert_eq!(parse(o.lines.last().unwrap())["params"]["cwds"], json!(["/second"]));
    feed(&mut a, &mut o, skill_reply(8));
    let event = o.events.last().unwrap();
    assert_eq!(event.session, SessionId(2));
    assert!(matches!(&event.event, AgentEvent::CommandsListed { names } if names.is_empty()));
    let skills: Vec<_> = (0..300).map(|id| json!({"name":format!("tool-{id}"),"path":"/path/SKILL.md","enabled":true})).collect();
    feed(&mut a, &mut o, json!({"id":6,"result":{"data":[{"cwd":"/project","skills":skills}]}}));
    let event = o.events.last().unwrap();
    assert_eq!(event.session, SID);
    assert!(matches!(&event.event, AgentEvent::CommandsListed { names } if names.len()==256));
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":null}}));
    assert!(matches!(&o.events.last().unwrap().event, AgentEvent::CommandsListed { names } if names.is_empty()));
    assert!(a.sessions.values().all(|session| session.skills.is_none()));
    assert!(skills::Catalog::confirmed(&a.target, "/requested", "/different").is_none());
}

#[test]
fn daybreak_preferences_validate_arguments_and_thread_identity() {
    for (args, expected) in [("", None), ("on", Some(true)), ("off", Some(false)), ("other", None)] {
        let (mut a, mut out) = ready();
        a.command(1, SID, AgentCommand::Codex { request: 203, op: CodexOperation::Daybreak, args: args.into() }, &mut out);
        if args == "other" {
            assert!(out.lines.is_empty());
            assert!(matches!(out.events[0].event, AgentEvent::CommandResult { request: 203, rows: None }));
            continue;
        }
        let call = parse(&out.lines[0]);
        assert_eq!(call["params"]["threadId"], "main");
        if let Some(enabled) = expected {
            assert_eq!(call["method"], "thread/metadata/update");
            assert_eq!(call["params"]["daybreakEnabled"], enabled);
        } else {
            assert_eq!(call["method"], "thread/read");
            assert_eq!(call["params"]["includeTurns"], false);
        }
        feed(&mut a, &mut out, json!({"id":call["id"],"result":{"thread":{"id":"main","daybreakEnabled":expected}}}));
        assert!(matches!(&out.events[0].event,AgentEvent::CommandResult{request:203,rows:Some(data)} if !data.is_empty()));
    }
    let (mut a, mut out) = ready();
    a.command(1, SID, AgentCommand::Codex { request: 204, op: CodexOperation::Daybreak, args: String::new() }, &mut out);
    let id = parse(&out.lines[0])["id"].clone();
    feed(&mut a, &mut out, json!({"id":id,"result":{"thread":{"id":"other","daybreakEnabled":true}}}));
    assert!(matches!(out.events[0].event, AgentEvent::CommandResult { request: 204, rows: None }));
}

#[test]
fn stale_catalogue_after_account_switch_is_discarded() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"account/updated","params":{"authMode":"chatgpt"}}));
    feed(&mut a, &mut o, json!({"id":2,"result":{"data":[{"id":"previous"}]}}));
    assert!(o.account.is_empty());
    for id in [3, 4, 6, 7] {
        feed(&mut a, &mut o, json!({"id":id,"result":{"account":{"type":"chatgpt"},"accountId":"current","rateLimits":{}}}));
    }
    let list = o.lines.iter().map(parse).find(|rpc| rpc["method"] == "model/list").unwrap();
    feed(&mut a, &mut o, json!({"id":list["id"],"result":{"data":[{"id":"new","additionalSpeedTiers":["priority"]}]}}));
    assert!(matches!(o.account.last(),Some(AgentEvent::ModelsListed{models}) if models.len()==1 && models[0].id=="new" && models[0].supports_fast));
}

#[test]
fn turn_usage_computes_deltas_within_each_turn_and_ignores_duplicates_and_stale_events() {
    let (mut a, mut o) = ready();
    let usage = |id, base, i, n| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"total":{"inputTokens":base,"outputTokens":n},"last":{"inputTokens":i,"outputTokens":5}}}});
    feed(&mut a, &mut o, turn("main", "first", "inProgress"));
    feed(&mut a, &mut o, usage("first", 380, 80, 54));
    feed(&mut a, &mut o, usage("first", 380, 80, 54));
    feed(&mut a, &mut o, usage("wrong", 700, 320, 99));
    feed(&mut a, &mut o, usage("first", 480, 100, 59));
    feed(&mut a, &mut o, turn("main", "first", "completed"));
    feed(&mut a, &mut o, turn("main", "next", "inProgress"));
    feed(&mut a, &mut o, usage("first", 1050, 50, 82));
    feed(&mut a, &mut o, usage("next", 493, 13, 64));
    feed(&mut a, &mut o, turn("main", "next", "completed"));
    feed(&mut a, &mut o, turn("main", "reset", "inProgress"));
    feed(&mut a, &mut o, usage("reset", 508, 15, 69));
    feed(&mut a, &mut o, usage("reset", 0, 15, 74));
    feed(&mut a, &mut o, turn("main", "reset", "completed"));
    let readings = o
        .events
        .iter()
        .filter_map(|e| match &e.event {
            AgentEvent::TurnUsage { turn, usage } => Some((turn.as_str(), usage.input, usage.output, usage.partial)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(readings, [("first", Some(180), Some(10), false), ("next", Some(13), Some(5), false), ("reset", None, Some(10), true)]);
}

#[test]
fn usage_tracks_reasoning_and_cache_as_subsets_of_provider_totals() {
    let mut m = usage::Meter::default();
    let a = json!({"total":{"inputTokens":400,"outputTokens":50,"cachedInputTokens":170,"reasoningOutputTokens":24,"totalTokens":450},"last":{"inputTokens":100,"outputTokens":20,"cachedInputTokens":60,"reasoningOutputTokens":8,"totalTokens":120}});
    let b = json!({"total":{"inputTokens":500,"outputTokens":65,"cachedInputTokens":240,"reasoningOutputTokens":34,"totalTokens":565},"last":{"inputTokens":100,"outputTokens":15,"cachedInputTokens":70,"reasoningOutputTokens":10,"totalTokens":115}});
    for usage in [&a, &a, &b, &b, &a] {
        m.observe(usage);
    }
    let u = m.result().unwrap();
    assert_eq!((u.input, u.output, u.cached_input, u.reasoning, u.total), (Some(200), Some(35), Some(130), Some(18), Some(235)));
    assert_eq!((u.token_count(), u.hit_rate()), (Some(235), Some(65.)));
}

#[test]
fn current_usage_reports_effective_model_only_for_complete_request_counters() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "current", "inProgress"));
    for (id, model, last) in [("old", "stale", json!({"inputTokens":3,"outputTokens":2})), ("current", "context-only", json!({"totalTokens":15})), ("current", "reported", json!({"inputTokens":10,"outputTokens":5}))] {
        feed(&mut a, &mut o, json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"model":model,"last":last}}}));
    }
    let models = o
        .events
        .iter()
        .filter_map(|e| match &e.event {
            AgentEvent::EffectiveModel(id) => Some(id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(models, ["reported"]);
}

#[test]
fn context_can_arrive_after_turn_completion_but_cannot_replace_the_following_turn() {
    let (mut a, mut o) = ready();
    let reading = |turn, used| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":turn,"tokenUsage":{"last":{"totalTokens":used},"modelContextWindow":100}}});
    feed(&mut a, &mut o, turn("main", "prior", "inProgress"));
    feed(&mut a, &mut o, turn("main", "prior", "completed"));
    feed(&mut a, &mut o, reading("prior", 43));
    feed(&mut a, &mut o, turn("main", "next", "inProgress"));
    feed(&mut a, &mut o, reading("prior", 81));
    assert_eq!(apply(o).status().context, Some(ContextUsage { used_tokens: 43, window_tokens: Some(100) }));
}

#[test]
fn read_only_turn_probe_requires_an_exact_match_and_only_emits_one_terminal() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "current", "inProgress"));
    for id in ["old", "current"] {
        a.probe_turn(SID, &"current".into(), &mut o);
        let rpc = parse(o.lines.last().unwrap());
        assert_eq!(rpc["method"], "thread/turns/list");
        assert_eq!(rpc["params"]["threadId"], "main");
        feed(&mut a, &mut o, json!({"id":rpc["id"],"result":{"data":[{"id":id,"status":"completed"}]}}));
        assert_eq!(o.events.iter().filter(|e| matches!(e.event, AgentEvent::TurnEnded { .. })).count(), usize::from(id == "current"));
    }
    feed(&mut a, &mut o, turn("main", "current", "completed"));
    assert_eq!(apply(o).status().finished_turns, 1);
}

#[test]
fn context_accepts_only_the_current_turn_and_model_without_session_totals() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "current", "inProgress"));
    let update = |id, model, window| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"model":model,"total":{"totalTokens":9999},"last":{"totalTokens":82},"modelContextWindow":window}}});
    feed(&mut a, &mut o, update("current", "m", 100));
    feed(&mut a, &mut o, update("older", "m", 200));
    assert!(o.lines.is_empty());
    assert_eq!(apply(o).status().context, Some(ContextUsage { used_tokens: 82, window_tokens: Some(100) }));
    let mut o = Outbox::default();
    feed(&mut a, &mut o, update("current", "m", 0));
    assert_eq!(apply(o).status().context, Some(ContextUsage { used_tokens: 82, window_tokens: None }));
    let mut o = Outbox::default();
    feed(&mut a, &mut o, update("current", "m", 100));
    feed(&mut a, &mut o, update("current", "wrong", 200));
    assert_eq!(apply(o).status().context, Some(ContextUsage { used_tokens: 82, window_tokens: Some(100) }));
}

#[test]
fn turn_files_reject_late_edits_and_unconfirmed_file_changes() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "current", "inProgress"));
    for (id, turn, status) in [("other", "old", "completed"), ("missing", "current", ""), ("pending", "current", "inProgress"), ("denied", "current", "declined"), ("mine", "current", "completed")] {
        feed(&mut a, &mut o, item("main", turn, true, json!({"type":"fileChange","id":id,"changes":[{"path":id,"kind":{"type":"update"},"diff":"-foo\n+bar"}],"status":status})));
    }
    feed(&mut a, &mut o, turn("main", "current", "completed"));
    let state = apply(o);
    let files = &state.status().turn_files.as_ref().unwrap().files;
    assert_eq!(files.len(), 1);
    assert!(files.contains_key("mine"));
}

#[test]
fn captured_images_require_completed_view_or_image_tool_payload_and_prefer_returned_bytes() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"imageView","id":"start","path":"not-yet.png"})));
    for v in [
        json!({"type":"imageView","id":"failed","path":"failed.png","status":"failed"}),
        json!({"type":"imageView","id":"denied","path":"private.png","success":false}),
        json!({"type":"imageView","id":"valid","path":"source.png","result":"data:image/png;base64,eA=="}),
        json!({"type":"mcpToolCall","id":"m","server":"s","tool":"test","arguments":{"path":"forged.png"},"result":{"content":[{"type":"image","mimeType":"image/png","data":"eQ=="}]}}),
        json!({"type":"dynamicToolCall","id":"dyn","tool":"inspect","contentItems":[{"type":"outputImage","imageUrl":"data:image/png;base64,eg=="}]}),
        json!({"type":"mcpToolCall","id":"bad","tool":"view_image","result":{"isError":true,"content":[{"type":"image","mimeType":"image/png","data":"eQ=="}]}}),
        json!({"type":"mcpToolCall","id":"text","tool":"view_image","arguments":{"path":"fake.png"},"result":{"content":[{"type":"text","text":"![fake](fake.png)"}]}}),
    ] {
        feed(&mut a, &mut o, item("main", "a", true, v));
    }
    let captures: Vec<_> = o
        .events
        .iter()
        .filter_map(|r| match &r.event {
            AgentEvent::ImageViewed { image: ImageSource::Encoded { bytes, .. }, .. } => Some(bytes[0]),
            AgentEvent::ImageViewed { .. } => panic!(),
            _ => None,
        })
        .collect();
    assert_eq!(captures, b"xyz");
}

#[test]
fn browser_failure_is_scoped_to_the_call_and_progress_to_its_lifetime() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    let call = json!({"type":"mcpToolCall","id":"browser","server":"cua_repl","tool":"js"});
    feed(&mut a, &mut o, item("main", "t", false, call.clone()));
    let progress = json!({"method":"item/mcpToolCall/progress","params":{"threadId":"main","turnId":"t","itemId":"browser","message":"Waiting"}});
    feed(&mut a, &mut o, progress.clone());
    let mut end = call;
    end["status"] = json!("completed");
    end["result"] = json!({"content":[{"type":"text","text":"The browser access host is unavailable"}]});
    feed(&mut a, &mut o, item("main", "t", true, end));
    feed(&mut a, &mut o, progress);
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"mcpToolCall","id":"other","server":"other","tool":"read","status":"completed","result":{"isError":true}})));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"dynamicToolCall","id":"d","namespace":"lab","tool":"snapshot","contentItems":[{"type":"inputText","text":"sample"}],"success":true})));
    feed(&mut a, &mut o, turn("main", "t", "completed"));
    assert_eq!(o.events.iter().filter(|e| matches!(&e.event,AgentEvent::OperationOutput{chunk,..} if &**chunk=="Waiting\n")).count(), 1);
    let results: Vec<_> = o.events.iter().filter_map(|e| if let AgentEvent::OperationFinished { result, .. } = &e.event { Some(result) } else { None }).collect();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].status, OperationStatus::Failed);
    assert_eq!(results[1].status, OperationStatus::Failed);
    assert_eq!(results[2].output.as_deref(), Some("sample"));
    assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationStarted{operation,..} if operation.title=="lab/snapshot")));
}

#[test]
fn structured_display_events_are_scoped_to_active_turns() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    for id in ["old", "t"] {
        feed(&mut a, &mut o, json!({"method":"model/rerouted","params":{"threadId":"main","turnId":id,"toModel":"lab-model"}}));
    }
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"sleep","id":"sleep","durationMs":204})));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"webSearch","id":"search","action":{"type":"openPage","url":"https://example.org/doc"}})));
    assert_eq!(o.events.iter().filter(|e| matches!(&e.event,AgentEvent::Notice{text,..} if text.contains("lab-model"))).count(), 1);
    assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationFinished{result,..} if result.duration_ms==Some(204))));
    assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationStarted{operation,..} if operation.kind==OperationKind::WebFetch && operation.title=="https://example.org/doc")));
}

#[test]
fn mcp_diagnostics_do_not_repeat_credentials() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"mcpToolCall","id":"m","server":"test","tool":"test","arguments":{"value":"Authorization: Bearer synthetic"},"result":{"content":[{"type":"text","text":"Authorization: Bearer synthetic"}]}})));
    for event in &o.events {
        match &event.event {
            AgentEvent::OperationStarted { operation, .. } => assert!(operation.input.is_none()),
            AgentEvent::OperationFinished { result, .. } => assert!(!result.output.as_deref().unwrap_or_default().contains("synthetic")),
            _ => {}
        }
    }
}

#[test]
fn review_summary_and_browser_metadata_do_not_create_duplicate_items() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    for value in [
        json!({"id":"in","type":"enteredReviewMode","review":"Changes"}),
        json!({"id":"assistant","type":"agentMessage","text":"Done"}),
        json!({"id":"out","type":"exitedReviewMode","review":"Done"}),
        json!({"id":"b","type":"mcpToolCall","server":"node_repl","tool":"js","result":{"_meta":{"codex/toolSurface":{"kind":"browserUse"}}}}),
    ] {
        feed(&mut a, &mut o, item("main", "t", false, value.clone()));
        feed(&mut a, &mut o, item("main", "t", true, value.clone()));
        feed(&mut a, &mut o, item("main", "t", true, value));
    }
    assert_eq!(o.events.iter().filter(|e| matches!(&e.event, AgentEvent::Notice { .. })).count(), 2);
    assert!(!o.events.iter().any(|e| matches!(&e.event,AgentEvent::Notice{detail:Some(detail),..} if detail=="Done")));
    assert_eq!(o.events.iter().filter(|e| matches!(&e.event,AgentEvent::OperationUpdated{operation,..} if operation.kind==OperationKind::Browser)).count(), 1);
}

#[test]
fn feedback_06_22_scoped_titles_and_separate_outages() {
    let (mut a, mut out) = ready();
    feed(&mut a, &mut out, json!({"method":"thread/name/updated","params":{"threadId":"main","threadName":"Исправить восстановление"}}));
    assert_eq!(out.title.take().unwrap().1, "Исправить восстановление");
    feed(&mut a, &mut out, turn("main", "a", "inProgress"));
    let retry = json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":true,"error":{"message":"stream closed"}}});
    for i in 0..2 {
        feed(&mut a, &mut out, retry.clone());
        feed(&mut a, &mut out, retry.clone());
        assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { severity: Severity::Recovered, .. })).count(), i);
        feed(&mut a, &mut out, json!({"method":"item/agentMessage/delta","params":{"threadId":"main","turnId":"a","itemId":"answer","delta":"data"}}));
    }
    feed(&mut a, &mut out, retry.clone());
    feed(&mut a, &mut out, turn("main", "a", "interrupted"));
    feed(&mut a, &mut out, retry);
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { severity: Severity::Recovered, .. })).count(), 2);
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Notice { severity: Severity::Warning, .. })).count(), 3);
}

#[test]
fn feedback02_only_matching_structured_automation_results_expose_safe_fields() {
    for case in 0..7 {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, turn("main", "t", "inProgress"));
        let mut obj = json!({"type":"mcpToolCall","id":"automation","server":"codex_apps","tool":"automations_update","status":"completed","arguments":{"jawbone_id":"internal-only","prompt":"private text"},"result":{"content":[{"type":"text","text":"private text"}],"structuredContent":{"success":true,"automation":{"id":"internal-only","title":"Morning checks","is_enabled":true,"display_schedule":"09:00","default_timezone":"Europe/Moscow"}}}});
        let data = &mut obj["result"]["structuredContent"];
        match case {
            1 => data["success"] = json!(false),
            2 => data["display_to_user"] = json!(false),
            3 => data["automation"]["id"] = json!("invalid"),
            4 => data["automation"]["title"] = json!("Authorization: Bearer synthetic"),
            5 => data["automation"]["title"] = json!("a".repeat(9000)),
            6 => data["status"] = json!("ERROR"),
            _ => {}
        }
        feed(&mut a, &mut o, item("main", "t", true, obj));
        let op = o.events.iter().find_map(|e| if let AgentEvent::OperationStarted { operation, .. } = &e.event { Some(operation) } else { None }).unwrap();
        assert!(op.input.is_none());
        let title = syntra_core::phrase::pick(&op.title, true);
        assert_eq!(title, if case == 0 { "Автоматизация · Morning checks · Включена\n09:00 · Europe/Moscow" } else { "Автоматизация" }, "case {case}");
        let result = o.events.iter().find_map(|e| if let AgentEvent::OperationFinished { result, .. } = &e.event { Some(result) } else { None }).unwrap();
        assert!(result.output.is_none());
        assert_eq!(result.status == OperationStatus::Failed, matches!(case, 1 | 6));
    }
}

#[test]
fn repeated_counters_in_a_new_turn_are_not_charged_again() {
    let usage = |id: &str, input: u64, output: u64, last: (u64, u64)| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"total":{"inputTokens":input,"outputTokens":output},"last":{"inputTokens":last.0,"outputTokens":last.1,"totalTokens":last.0+last.1}}}});
    let spent = |o: &Outbox| o.events.iter().filter_map(|e| if let AgentEvent::TurnUsage { turn, usage } = &e.event { Some((turn.as_str().to_owned(), usage.input, usage.output)) } else { None }).collect::<Vec<_>>();
    for resumed in [false, true] {
        for grows in [false, true] {
            let (mut a, mut o) = ready();
            if resumed {
                feed(&mut a, &mut o, usage("t1", 201_000, 900, (101_000, 400)));
            } else {
                feed(&mut a, &mut o, turn("main", "t1", "inProgress"));
                feed(&mut a, &mut o, usage("t1", 100_000, 500, (100_000, 500)));
                feed(&mut a, &mut o, usage("t1", 201_000, 900, (101_000, 400)));
                feed(&mut a, &mut o, turn("main", "t1", "completed"));
                assert_eq!(spent(&o), [("t1".into(), Some(201_000), Some(900))]);
            }
            o.events.clear();
            feed(&mut a, &mut o, turn("main", "t2", "inProgress"));
            feed(&mut a, &mut o, usage("t2", 201_000, 900, (101_000, 400)));
            assert!(o.events.iter().any(|e| matches!(&e.event, AgentEvent::Context(c) if c.used_tokens == 101_400)));
            if grows {
                feed(&mut a, &mut o, usage("t2", 303_000, 1_300, (102_000, 400)));
            }
            feed(&mut a, &mut o, turn("main", "t2", if grows { "completed" } else { "interrupted" }));
            let expected = if grows { vec![("t2".into(), Some(102_000), Some(400))] } else { vec![] };
            assert_eq!(spent(&o), expected, "resumed {resumed}");
        }
    }
}

#[test]
fn requested_compaction_is_manual_even_inside_its_own_turn() {
    let boundary = |o: &Outbox| o.events.iter().filter_map(|e| if let AgentEvent::HistoryBoundary { automatic, .. } = e.event { Some(automatic) } else { None }).collect::<Vec<_>>();
    let compacted = |id: &str| item("main", id, true, json!({"type":"contextCompaction","id":"c"}));
    let (mut a, mut o) = ready();
    a.command(1, SID, AgentCommand::Compact, &mut o);
    let id = parse(o.lines.last().unwrap())["id"].clone();
    feed(&mut a, &mut o, json!({"id":id,"result":{}}));
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, compacted("t"));
    feed(&mut a, &mut o, turn("main", "t", "completed"));
    assert_eq!(boundary(&o), [false]);
    feed(&mut a, &mut o, turn("main", "u", "inProgress"));
    feed(&mut a, &mut o, compacted("u"));
    feed(&mut a, &mut o, turn("main", "u", "completed"));
    assert_eq!(boundary(&o), [false, true]);
    a.command(1, SID, AgentCommand::Compact, &mut o);
    let id = parse(o.lines.last().unwrap())["id"].clone();
    feed(&mut a, &mut o, json!({"id":id,"error":{"code":-32000,"message":"no"}}));
    feed(&mut a, &mut o, turn("main", "v", "inProgress"));
    feed(&mut a, &mut o, compacted("v"));
    assert_eq!(boundary(&o), [false, true, true]);
}

#[test]
fn counters_reset_by_compaction_are_charged_even_when_they_repeat_old_values() {
    let usage = |id: &str, input: u64, last: u64| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"total":{"inputTokens":input,"outputTokens":input / 100},"last":{"inputTokens":last,"outputTokens":last / 100,"totalTokens":last + last / 100}}}});
    let spent = |o: &Outbox| o.events.iter().filter_map(|e| if let AgentEvent::TurnUsage { usage, .. } = &e.event { Some((usage.input, usage.output, usage.partial)) } else { None }).collect::<Vec<_>>();
    let compacted = |id: &str| item("main", id, true, json!({"type":"contextCompaction","id":"c"}));
    for inside in [false, true] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, turn("main", "t1", "inProgress"));
        feed(&mut a, &mut o, usage("t1", 10_000, 10_000));
        feed(&mut a, &mut o, usage("t1", 30_000, 20_000));
        feed(&mut a, &mut o, compacted("t1"));
        feed(&mut a, &mut o, usage("t1", 30_000, 20_000));
        if !inside {
            feed(&mut a, &mut o, turn("main", "t1", "completed"));
            assert_eq!(spent(&o), [(Some(30_000), Some(300), false)]);
            o.events.clear();
            feed(&mut a, &mut o, turn("main", "t2", "inProgress"));
        }
        let id = if inside { "t1" } else { "t2" };
        feed(&mut a, &mut o, usage(id, 10_000, 10_000));
        feed(&mut a, &mut o, usage(id, 15_000, 5_000));
        feed(&mut a, &mut o, turn("main", id, "completed"));
        assert_eq!(spent(&o), [if inside { (Some(45_000), Some(450), false) } else { (Some(15_000), Some(150), false) }]);
    }
}

#[test]
fn active_model_reroute_keeps_the_matching_context_measurement() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"model/rerouted","params":{"threadId":"main","turnId":"t","toModel":"new"}}));
    feed(&mut a, &mut o, json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":"t","tokenUsage":{"model":"new","last":{"totalTokens":50,"inputTokens":40,"outputTokens":10},"modelContextWindow":200}}}));
    let state = apply(o);
    assert_eq!(state.status().effective_model.as_deref(), Some("new"));
    assert_eq!(state.status().context, Some(ContextUsage { used_tokens: 50, window_tokens: Some(200) }));
}

#[test]
fn cyber_warnings_resolve_per_turn_and_never_promote_unrelated_failures() {
    let (mut a, mut o) = ready();
    for (id, status) in [("one", "completed"), ("two", "failed"), ("three", "failed")] {
        feed(&mut a, &mut o, turn("main", id, "inProgress"));
        if id != "three" {
            feed(&mut a, &mut o, json!({"method":"warning","params":{"threadId":"main","turnId":id,"message":"This request was flagged for possible cybersecurity risk."}}));
        }
        let mut end = turn("main", id, status);
        if id == "two" {
            end["params"]["turn"]["error"] = json!({"message":"An image exceeded the maximum allowed size.","codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":403}}});
        }
        if id == "three" {
            end["params"]["turn"]["error"] = json!({"message":"This request was flagged for possible cybersecurity risk.","additionalDetails":"https://chatgpt.com/cyber"});
        }
        feed(&mut a, &mut o, end);
    }
    let state = apply(o);
    let blocks = state.transcript().live().map(|b| &b.body).collect::<Vec<_>>();
    assert!(
        matches!(blocks.as_slice(), [
        Body::Cybersecurity {severity:Severity::Info,..},
        Body::Cybersecurity {severity:Severity::Warning,..},
        Body::Notice {severity:Severity::Error,..},
        Body::Cybersecurity {severity:Severity::Error,detail:Some(detail),..}
    ] if detail.contains("https://chatgpt.com/cyber")),
        "{blocks:?}"
    );
}

#[test]
fn specific_codex_diagnostics_keep_guidance_and_deduplicate_repeated_notifications() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    let warning = json!({"method":"warning","params":{"threadId":"main","turnId":"t","message":"This request was flagged for possible cybersecurity risk.","details":"Contact support if you believe this was a mistake."}});
    feed(&mut a, &mut o, warning.clone());
    feed(&mut a, &mut o, warning);
    let mut failed = turn("main", "t", "failed");
    failed["params"]["turn"]["error"] = json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":403}},"message":"Your request was flagged for possible cybersecurity risk. Authorization: Bearer synthetic-value"});
    feed(&mut a, &mut o, failed.clone());
    feed(&mut a, &mut o, failed);
    assert!(!format!("{o:?}").contains("synthetic-value"));
    let state = apply(o);
    let notices: Vec<_> = state
        .transcript()
        .live()
        .filter_map(|b| match &b.body {
            Body::Cybersecurity { severity, text, detail, .. } | Body::Notice { severity, text, detail } => Some((*severity, text, detail)),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1);
    assert!(matches!(notices[0],(Severity::Error,text,Some(detail)) if text.contains("Codex blocked") && text.contains("Запрос заблокирован") && detail.contains("Contact support") && detail.contains("HTTP 403") && detail.matches("flagged").count()==1));
    assert!(state.transcript().live().any(|b| b.revision == 1 && matches!(b.body, Body::Cybersecurity { .. })));
    assert_eq!(rpc::cause(&json!({"message":"An image exceeded the maximum allowed size."}), false).as_deref(), Some("An image exceeded the maximum allowed size."));
    assert_eq!(rpc::cause(&json!({"message":"An image exceeded the maximum allowed size.", "codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":403}}}), false).as_deref(), Some("HTTP 403. An image exceeded the maximum allowed size."));
    assert!(rpc::cause(&json!({"message":"This request was flagged for possible cybersecurity risk.", "additionalDetails":"Contact support at https://help.openai.com/"}), false).is_some_and(|text| text.contains("https://help.openai.com/")));
    assert!(rpc::cause(&json!({"message":"This request was flagged for possible cybersecurity risk. Contact support at https://help.openai.com/"}), false).is_some_and(|text| text.contains("https://help.openai.com/")));
    for raw in [
        "OTP: 000000",
        "Your verification code is 000000",
        "Passcode: example",
        "Код подтверждения 000000",
        "Contact support at https://help.openai.com/?access=synthetic-value",
        "secret: synthetic-value",
        "token=synthetic-value",
        "Authorization: Bearer synthetic-value",
        "key: synthetic-value",
        "see /home/private",
        "open https://example.invalid/?access=synthetic-value",
        "invalid\u{1e}one\u{1f}two",
    ] {
        assert!(rpc::safe_message(raw).is_none());
    }
}

#[test]
fn counters_returning_to_the_last_total_after_a_reset_are_charged() {
    let usage = |id: &str, input: u64, last: u64| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"total":{"inputTokens":input,"outputTokens":input / 100},"last":{"inputTokens":last,"outputTokens":last / 100}}}});
    let spent = |o: &Outbox| o.events.iter().filter_map(|e| if let AgentEvent::TurnUsage { usage, .. } = &e.event { Some((usage.input, usage.output, usage.partial)) } else { None }).collect::<Vec<_>>();
    for (split_before_reset, split_after_reset) in [(false, false), (true, false), (false, true)] {
        let (mut a, mut o) = ready();
        let mut current = "t1";
        feed(&mut a, &mut o, turn("main", current, "inProgress"));
        feed(&mut a, &mut o, usage(current, 10_000, 10_000));
        feed(&mut a, &mut o, item("main", current, true, json!({"type":"contextCompaction","id":"c"})));
        feed(&mut a, &mut o, usage(current, 10_000, 10_000));
        let next = |a: &mut CodexAdapter, o: &mut Outbox| {
            feed(a, o, turn("main", "t1", "completed"));
            feed(a, o, turn("main", "t2", "inProgress"));
            "t2"
        };
        if split_before_reset {
            current = next(&mut a, &mut o);
        }
        feed(&mut a, &mut o, usage(current, 0, 0));
        if split_after_reset {
            current = next(&mut a, &mut o);
        }
        feed(&mut a, &mut o, usage(current, 10_000, 10_000));
        feed(&mut a, &mut o, usage(current, 10_000, 10_000));
        feed(&mut a, &mut o, turn("main", current, "completed"));
        let whole = (Some(20_000), Some(200), false);
        let half = (Some(10_000), Some(100), false);
        assert_eq!(spent(&o), if split_before_reset || split_after_reset { vec![half, half] } else { vec![whole] });
    }
}

#[test]
fn late_counters_of_an_old_turn_are_not_a_reset() {
    let usage = |id: &str, input: u64, last: u64| json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","turnId":id,"tokenUsage":{"total":{"inputTokens":input,"outputTokens":input / 100},"last":{"inputTokens":last,"outputTokens":last / 100}}}});
    for (after, last, spent) in [(35_000, 5_000, 5_000), (5_000, 5_000, 5_000)] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, turn("main", "t1", "inProgress"));
        feed(&mut a, &mut o, usage("t1", 10_000, 10_000));
        feed(&mut a, &mut o, usage("t1", 30_000, 20_000));
        feed(&mut a, &mut o, item("main", "t1", true, json!({"type":"contextCompaction","id":"c"})));
        feed(&mut a, &mut o, turn("main", "t1", "completed"));
        feed(&mut a, &mut o, turn("main", "t2", "inProgress"));
        o.events.clear();
        for (id, input, last) in [("t1", 10_000, 10_000), ("t2", 30_000, 20_000), ("t2", after, last), ("t1", 10_000, 10_000), ("t2", after, last)] {
            feed(&mut a, &mut o, usage(id, input, last));
        }
        feed(&mut a, &mut o, turn("main", "t2", "completed"));
        let charged: Vec<_> = o.events.iter().filter_map(|e| if let AgentEvent::TurnUsage { usage, .. } = &e.event { Some((usage.input, usage.output, usage.partial)) } else { None }).collect();
        assert_eq!(charged, [(Some(spent), Some(spent / 100), false)], "{after}");
    }
}

fn start_message(a: &mut CodexAdapter, o: &mut Outbox, message: &str) -> Value {
    let AgentCommand::Send { text, attachments, settings, .. } = send() else { panic!() };
    a.command(1, SID, AgentCommand::Send { message: message.into(), text, attachments, settings }, o);
    loop {
        let line = o.lines.iter().map(parse).rfind(|v| v["method"] == "turn/start" || v["method"] == "thread/settings/update").unwrap();
        if line["method"] == "turn/start" {
            assert_eq!(line["params"]["clientUserMessageId"], message);
            return line["id"].clone();
        }
        feed(a, o, json!({"id":line["id"],"result":{}}));
    }
}

#[test]
fn turns_from_before_a_reconnect_never_end_a_later_start() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Known {
        Ended,
        Active,
        WhileDetached,
        ReplyWhileDetached,
        ReplyAfter,
        Unknown,
    }
    for known in [Known::Ended, Known::Active, Known::WhileDetached, Known::ReplyWhileDetached, Known::ReplyAfter, Known::Unknown] {
        let (mut a, mut o) = ready();
        a.attach(SessionId(2), new_chat(), &mut o);
        let first = start_message(&mut a, &mut o, "first");
        let reply = json!({"id":first,"result":{"turn":{"id":"one","status":"inProgress"}}});
        if matches!(known, Known::Ended | Known::Active) {
            feed(&mut a, &mut o, turn("main", "one", "inProgress"));
        }
        if known == Known::Ended {
            feed(&mut a, &mut o, turn("main", "one", "completed"));
        }
        a.detach(SID, &mut o);
        if known == Known::WhileDetached {
            feed(&mut a, &mut o, turn("main", "one", "inProgress"));
        }
        if known == Known::ReplyWhileDetached {
            feed(&mut a, &mut o, reply.clone());
        }
        a.attach(SID, spec(Open::Resume("main".into())), &mut o);
        let resume = parse(o.lines.last().unwrap());
        feed(&mut a, &mut o, json!({"id":resume["id"],"result":{"thread":{"id":"main"}}}));
        let second = start_message(&mut a, &mut o, "second");
        o.events.clear();
        if known != Known::Unknown {
            feed(&mut a, &mut o, json!({"method":"thread/status/changed","params":{"threadId":"main","status":{"type":"active"}}}));
        }
        if known == Known::ReplyAfter {
            feed(&mut a, &mut o, reply);
        }
        feed(&mut a, &mut o, turn("main", "one", "completed"));
        let end = a.unanswered_end(SID, &"second".into()).map(|(turn, _)| turn);
        assert_eq!(end, (known == Known::Unknown).then(|| "one".into()), "{known:?}");
        assert!(o.events.is_empty(), "{known:?}");
        if known == Known::Unknown {
            a.forget_reply(SID, &"second".into());
        }
        feed(&mut a, &mut o, json!({"id":second,"result":{"turn":{"id":"two","status":"inProgress"}}}));
        feed(&mut a, &mut o, turn("main", "one", "completed"));
        assert!(matches!(&o.events.last().unwrap().event, AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } } if turn.as_str() == "two" && message.as_str() == "second"), "{known:?}");
    }
}

#[test]
fn a_turn_still_running_after_a_reconnect_is_followed_to_its_end() {
    for named in [false, true] {
        let (mut a, mut o) = ready();
        a.attach(SessionId(2), new_chat(), &mut o);
        feed(&mut a, &mut o, turn("main", "one", "inProgress"));
        a.detach(SID, &mut o);
        a.attach(SID, spec(Open::Resume("main".into())), &mut o);
        let resume = parse(o.lines.last().unwrap());
        o.events.clear();
        let turns = if named { json!([{"id":"one","status":"inProgress"}]) } else { json!([]) };
        feed(&mut a, &mut o, json!({"id":resume["id"],"result":{"thread":{"id":"main","status":{"type":"active"},"turns":turns}}}));
        feed(&mut a, &mut o, item("main", "one", false, json!({"type":"commandExecution","id":"c","command":"date"})));
        feed(&mut a, &mut o, turn("main", "one", "completed"));
        assert_eq!(o.events.iter().filter(|r| matches!(&r.event, AgentEvent::TurnStarted { turn, .. } | AgentEvent::TurnEnded { turn, .. } if turn.as_str() == "one")).count(), 2);
    }
}

#[test]
fn a_late_reply_is_matched_to_its_own_turn_after_a_following_start() {
    for ended in [false, true] {
        let (mut a, mut o) = ready();
        let first = start_message(&mut a, &mut o, "first");
        feed(&mut a, &mut o, turn("main", "stray", "completed"));
        a.forget_reply(SID, &"first".into());
        let second = start_message(&mut a, &mut o, "second");
        feed(&mut a, &mut o, turn("main", "stray", "completed"));
        assert!(a.unanswered_end(SID, &"second".into()).is_none());
        if ended {
            feed(&mut a, &mut o, turn("main", "one", "completed"));
            assert!(a.unanswered_end(SID, &"second".into()).is_some());
        }
        o.events.clear();
        feed(&mut a, &mut o, json!({"id":first,"result":{"turn":{"id":"one","status":"inProgress"}}}));
        assert!(a.unanswered_end(SID, &"second".into()).is_none());
        let started = |o: &Outbox, id: &str, key: &str| o.events.iter().any(|r| matches!(&r.event, AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } } if turn.as_str() == id && message.as_str() == key));
        assert_eq!(started(&o, "one", "first"), !ended);
        feed(&mut a, &mut o, turn("main", "one", "completed"));
        feed(&mut a, &mut o, json!({"id":second,"result":{"turn":{"id":"two","status":"inProgress"}}}));
        assert!(started(&o, "two", "second"));
    }
}

#[test]
fn interrupt_error_identifies_the_turn() {
    let (mut a, mut out) = ready();
    feed(&mut a, &mut out, turn("main", "active", "inProgress"));
    a.command(90, SID, AgentCommand::Interrupt { turn: "active".into() }, &mut out);
    let id = parse(out.lines.last().unwrap())["id"].clone();
    feed(&mut a, &mut out, json!({"id":id,"error":{"code":-32000,"message":"failed"}}));
    assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::InterruptRejected {turn,..} if turn.as_str()=="active")));
}

#[test]
fn resumed_children_require_confirmed_work_and_reject_late_completions() {
    let (mut a, mut o) = ready();
    a.set_worker_run_floor(SID, 7);
    feed(&mut a, &mut o, turn("main", "parent", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"main","agentNickname":"Research"}}}));
    for index in 0..2 {
        let id = format!("turn-{index}");
        feed(&mut a, &mut o, turn("child", &id, "inProgress"));
        let mut failure = turn("child", &id, "failed");
        failure["params"]["turn"]["error"] = json!({"codexErrorInfo":"usageLimitExceeded"});
        feed(&mut a, &mut o, failure.clone());
        feed(&mut a, &mut o, item("main", "parent", true, json!({"type":"collabAgentToolCall","id":format!("send-{index}"),"tool":"sendInput","receiverThreadIds":["child"]})));
        assert_eq!(a.streams["child"].agent.as_ref().unwrap().status, WorkerStatus::Paused);
        feed(&mut a, &mut o, json!({"method":"thread/status/changed","params":{"threadId":"child","status":{"type":"active"}}}));
        feed(&mut a, &mut o, turn("child", &format!("turn-{}", index + 1), "inProgress"));
        feed(&mut a, &mut o, failure);
        let agent = a.streams["child"].agent.as_ref().unwrap();
        assert_eq!((agent.status, agent.run), (WorkerStatus::Running, 9 + index));
    }
    let state = apply(o);
    assert_eq!(state.workers().active().agents, 1);
    assert_eq!(state.workers().all().len(), 1);
    assert_eq!(state.workers().all()[0].title, "Research");
}

#[test]
fn exit_during_a_turn_leaves_one_unknown_record() {
    let (mut a, mut began) = ready();
    feed(&mut a, &mut began, turn("main", "a", "inProgress"));
    let mut exited = Outbox::default();
    a.exited(Some(1), "", &mut exited);
    crate::tests::assert_exit_closes_the_turn_once(SID, CONN, vec![began, exited]);
}
