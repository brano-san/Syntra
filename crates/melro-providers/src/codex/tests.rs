#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use melro_core::session::{Resume, SessionState};
use melro_core::transcript::Body;
use melro_core::target::TargetPath;

const SID: SessionId = SessionId(1);
const CONN: ConnectionId = ConnectionId(7);
const RUN: &[u8] = include_bytes!("../../fixtures/codex/run1.jsonl");

fn spec(open: Open) -> SessionSpec {
    SessionSpec { open, settings: ProviderSettings::default(), cwd: TargetPath { target: Target::Local, path: "/project".into() } }
}

fn new_chat() -> SessionSpec {
    spec(Open::New { wanted: "ignored".into() })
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
    AgentCommand::Send { message: "client".into(), text: "hello".into(), attachments: vec![], settings: ProviderSettings { model: Some("m".into()), effort: Some("low".into()), permissions: PermissionMode::AcceptEdits } }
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
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::TextDelta{key,..} if key.as_str()=="t/i1")));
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
    assert_eq!(calls.iter().map(|v| v["method"].as_str().unwrap()).collect::<Vec<_>>(), ["initialize", "initialized", "model/list", "account/read", "account/rateLimits/read", "thread/start"]);
    assert_eq!(calls[5]["params"], json!({"model":null,"cwd":"/project","approvalPolicy":"untrusted","sandbox":"workspace-write","ephemeral":false}));
    feed(&mut a, &mut o, json!({"id":5,"result":{"thread":{"id":"main"}}}));
    let line = &o.lines[6];
    assert_eq!(line.message, Some("client".into()));
    let params = &parse(line)["params"];
    assert_eq!(params["clientUserMessageId"], "client");
    assert_eq!(params["model"], "m");
    assert_eq!(params["effort"], "low");
    assert_eq!(params["approvalPolicy"], "on-request");
    assert_eq!(params["sandboxPolicy"]["type"], "workspaceWrite");
    a.command(90, SID, send(), &mut o);
    assert!(matches!(o.events.last().unwrap().event, AgentEvent::CommandRejected { reason: RejectReason::Busy, .. }));
    feed(&mut a, &mut o, json!({"id":6,"result":{"turn":{"id":"a","status":"inProgress"}}}));
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, item("main", "a", false, json!({"type":"userMessage","clientId":"client","id":"u"})));
    assert!(matches!(&o.events.last().unwrap().event,AgentEvent::MessageAccepted{key} if key.as_str()=="client"));
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::TurnStarted { .. })).count(), 1);
    assert!(o.events.iter().any(|r| matches!(&r.event,AgentEvent::SettingsApplied(s) if s.permissions==PermissionMode::AcceptEdits)));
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
    a.attach(SessionId(2), spec(Open::Fork { source: "main".into() }), &mut o);
    let fork = parse(o.lines.last().unwrap());
    assert_eq!(fork["method"], "thread/fork");
    assert_eq!(fork["params"]["excludeTurns"], true);
    a.detach(SID, &mut o);
    assert_eq!(parse(o.lines.last().unwrap())["method"], "thread/unsubscribe");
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
fn retry_summary_images_plan_and_mcp_tool() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "a", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"main","turnId":"a","willRetry":true,"error":{"message":"retry"}}}));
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
    assert_eq!(o.events.iter().filter(|r| matches!(r.event, AgentEvent::Image { .. })).count(), 2);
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
    assert_eq!(finished, [("a/i", "first"), ("b/i", "second")]);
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
