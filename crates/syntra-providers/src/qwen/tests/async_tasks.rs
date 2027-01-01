use super::*;

fn async_running() -> QwenAdapter {
    let mut a = ready();
    a.features.insert("session_async_user_questions".into());
    let request = wire(&send(&mut a, Default::default()));
    assert_eq!(request["body"]["_meta"]["qwen.asyncUserQuestions"], true);
    response(&mut a, &request, 202, json!({"promptId":PROMPT}));
    a
}

fn form(id: &str) -> Value {
    json!({"sessionUpdate":"tool_call","toolCallId":id,"status":"completed","_meta":{"toolName":"ask_user_question_async","promptId":PROMPT},"rawInput":{"questions":[{"header":"Build","question":"Which?","multiSelect":true,"options":[{"label":"A"},{"label":"B"}]},{"header":"Other","question":"Why?"}]}})
}

fn answer_form(a: &mut QwenAdapter, q: &ApprovalRequest) -> Value {
    let answers = Answers([("0".into(), vec!["A".into(), "B".into()]), ("1".into(), vec!["</ask_user_reply>".into()])].into());
    wire(&cmd(a, vote(q.id, "accept", answers)))
}

#[test]
fn async_form_tracks_split_updates_and_waits_for_matching_enqueue_receipt() {
    let mut a = async_running();
    let mut start = form("ask");
    start["status"] = json!("in_progress");
    assert!(!line(&mut a, update("start", start)).events.iter().any(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))));
    let q = decision(line(&mut a, update("ready", json!({"sessionUpdate":"tool_call_update","toolCallId":"ask","status":"completed"}))));
    assert!(q.pinned_question() && !q.blocking && q.operation.is_some());
    line(&mut a, delta("later", "more text"));
    a.pending_snapshot(&json!([]), &mut Outbox::default());
    let req = answer_form(&mut a, &q);
    assert_eq!(req["path"], "/mid-turn-message");
    let message = req["body"]["message"].as_str().unwrap();
    assert!(message.contains("\\u003c/ask_user_reply>"));
    let data: Value = serde_json::from_str(message.strip_prefix("<ask_user_reply>").unwrap().strip_suffix("</ask_user_reply>").unwrap()).unwrap();
    assert_eq!(data, json!({"toolUseId":"ask","answers":[{"questionIndex":0,"answer":"A, B"},{"questionIndex":1,"answer":"</ask_user_reply>"}]}));
    assert!(cmd(&mut a, vote(q.id, "accept", Answers::default())).lines.is_empty());
    let out = response(&mut a, &req, 200, json!({"accepted":true,"messageId":req["body"]["messageId"]}));
    assert!(out.lines.is_empty());
    assert_eq!(out.confirmed_input, vec![(S, q.id)]);
    assert!(line(&mut a, update("again", form("ask"))).events.is_empty());
}

#[test]
fn async_receipts_and_other_clients_cannot_confirm_the_wrong_form() {
    let mut a = async_running();
    let q = decision(line(&mut a, update("q1", form("one"))));
    let second = decision(line(&mut a, update("q2", form("two"))));
    let req = answer_form(&mut a, &q);
    let out = response(&mut a, &req, 200, json!({"accepted":true,"messageId":"wrong"}));
    assert!(out.confirmed_input.is_empty());
    assert_eq!(wire(&out)["path"], "/status");
    let text = req["body"]["message"].as_str().unwrap().replace("\"one\"", "\"two\"");
    let out = line(&mut a, event("injected", "mid_turn_message_injected", json!({"sessionId":ID,"messages":[text],"messageIds":["other"]})));
    assert!(out.confirmed_input.is_empty());
    assert!(matches!(out.events[0].event,AgentEvent::ApprovalResolved{id,resolution:ApprovalResolution::Withdrawn} if id == second.id));
    assert!(cmd(&mut a, vote(second.id, "accept", Answers::default())).lines.is_empty());
}

#[test]
fn resync_only_recovers_current_unanswered_builtin_forms() {
    let mut a = async_running();
    let mut stale = form("stale");
    stale["_meta"]["promptId"] = json!("old");
    let mut mcp = form("mcp");
    mcp["_meta"]["provenance"] = json!("mcp");
    let mut secret = form("secret");
    secret["rawInput"]["questions"][0]["isSecret"] = json!(true);
    let mut child = form("child");
    child["_meta"]["parentToolCallId"] = json!("sub");
    let events = [stale, mcp, child, secret, form("answered"), form("open")].map(|v| json!({"type":"session_update","data":v}));
    let queue = json!({"midTurn":{"messages":[{"messageId":"m","text":"<ask_user_reply>{\"toolUseId\":\"answered\",\"answers\":[{\"questionIndex\":0,\"answer\":\"x\"}]}</ask_user_reply>"}]}});
    let mut out = Outbox::default();
    a.reconcile_questions(&json!({"events":events}), &queue, &mut out);
    assert_eq!(a.decisions.pending.len(), 1);
    assert!(a.decisions.pending.contains_key("async:open"));
    let q = decision(out);
    let ended = line(&mut a, done());
    assert!(ended.events.iter().any(|e| matches!(e.event,AgentEvent::ApprovalResolved{id,resolution:ApprovalResolution::Withdrawn} if id==q.id)));
}

fn workers(out: &Outbox) -> Vec<Worker> {
    out.events
        .iter()
        .filter_map(|row| match &row.event {
            AgentEvent::WorkerUpserted(w) => Some(w.clone()),
            _ => None,
        })
        .collect()
}

fn tasks_ready() -> QwenAdapter {
    let mut a = opening(spec());
    a.set_worker_run_floor(S, 41);
    let mut h = hello();
    h["capabilities"]["features"].as_array_mut().unwrap().push(json!("session_tasks"));
    let out = line(&mut a, h);
    assert!(matches!(&out.events[0].event,AgentEvent::Ready(r) if r.capabilities.stop_worker));
    let req = wire(&out);
    assert_eq!(req["path"], "/tasks?includeSubSessions=true");
    response(&mut a, &req, 200, json!({"sessionId":ID,"tasks":[]}));
    a
}

#[test]
fn task_tree_correlates_agent_tools_and_keeps_background_work_after_parent() {
    let mut a = tasks_ready();
    let req = wire(&send(&mut a, Default::default()));
    response(&mut a, &req, 202, json!({"promptId":PROMPT}));
    let out = line(&mut a, update("a", json!({"sessionUpdate":"tool_call","toolCallId":"launch","title":"Review","_meta":{"toolName":"agent"},"status":"in_progress"})));
    let child = workers(&out).remove(0);
    assert!(child.run > 41);
    let mut changes = Outbox::default();
    let snapshot = json!({"sessionId":ID,"now":100,"tasks":[
        {"id":"child","kind":"agent","toolUseId":"launch","label":"Review","status":"running","isBackgrounded":true,"startTime":11},
        {"id":"nested","kind":"agent","parentAgentId":"child","label":"Inspect","status":"running","isIdle":true,"startTime":14}
    ],"subSessions":[
        {"id":"sub","kind":"session","sessionId":"side","workspaceCwd":"/project","label":"Side job","status":"running","waitingForInput":true,"startTime":19},
        {"id":"remote","kind":"session","sessionId":"other","workspaceCwd":"/project","daemonLink":"remote","label":"Other","status":"running"}
    ]});
    a.task_update(&snapshot, &mut changes);
    let rows = workers(&changes);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().any(|w| w.id == child.id && w.run == child.run && w.can_stop));
    assert!(rows.iter().any(|w| w.parent.as_ref() == Some(&child.id) && w.status == WorkerStatus::Idle));
    assert!(rows.iter().any(|w| w.title == "Side job" && !w.can_stop && w.role.as_deref() == Some("/project")));
    let end = line(&mut a, done());
    assert!(workers(&end).is_empty());
    assert!(!a.is_idle());
    let refresh = wire(&end);
    let out = response(&mut a, &refresh, 200, snapshot);
    assert!(workers(&out).is_empty());
    let mut stale = Outbox::default();
    a.task_update(&json!({"now":99,"tasks":[]}), &mut stale);
    assert!(stale.events.is_empty());
    let mut poll = Outbox::default();
    a.expire_response(Instant::now() + Duration::from_secs(8), &mut poll);
    let out = response(&mut a, &wire(&poll), 200, json!({"now":101,"tasks":[]}));
    assert!(workers(&out).iter().all(|w| w.status == WorkerStatus::Lost && !w.can_stop));
    assert!(a.is_idle());
}

#[test]
fn scoped_task_stop_and_output_reject_stale_duplicate_and_reused_ids() {
    let mut a = tasks_ready();
    let mut out = Outbox::default();
    let mut snapshot = json!({"sessionId":ID,"tasks":[{"id":"job","label":"Build","kind":"shell","isBackgrounded":true,"status":"running","startTime":8}]});
    a.task_update(&snapshot, &mut out);
    let w = workers(&out).remove(0);
    let run = WorkerRun { id: w.id, run: w.run };
    let stop = AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![run.clone()] };
    let duplicate = AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed: vec![run.clone(), run.clone()] };
    assert!(cmd(&mut a, duplicate).lines.is_empty());
    let out = cmd(&mut a, stop.clone());
    let cancel = wire(&out);
    assert_eq!(out.lines[0].stop, Some(run.clone()));
    assert_eq!(cancel["path"], "/tasks/job/cancel");
    assert_eq!(cancel["body"], json!({"kind":"shell"}));
    assert!(cmd(&mut a, stop.clone()).lines.is_empty());
    let refresh = wire(&response(&mut a, &cancel, 200, json!({"cancelled":true})));
    snapshot["tasks"][0]["status"] = json!("cancelled");
    let out = response(&mut a, &refresh, 200, snapshot.clone());
    assert_eq!(workers(&out)[0].status, WorkerStatus::Stopped);
    let runtime = wire(&out);
    assert_eq!(runtime["path"], "/tasks/job/runtime");
    snapshot["tasks"][0]["status"] = json!("running");
    snapshot["tasks"][0]["startTime"] = json!(30);
    a.task_update(&snapshot, &mut Outbox::default());
    assert!(cmd(&mut a, stop).lines.is_empty());
    let out = response(&mut a, &runtime, 200, json!({"taskId":"job","runtime":{"outputTail":"old output"}}));
    assert!(out.events.is_empty());
}

#[test]
fn streaming_snapshots_keep_partial_output_and_stream_boundaries_when_stopped() {
    let mut a = running();
    for (i, text, added) in [("show", "one", "one"), ("more", "one two", " two")] {
        let v = json!({"sessionUpdate":"tool_call_update","kind":"execute","toolCallId":"sh","status":"in_progress","rawOutput":{"stdout":text,"stderr":""}});
        let out = line(&mut a, update(i, v));
        assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationOutput{chunk,..} if chunk.as_ref()==added)));
    }
    let out = line(&mut a, event("end", "turn_complete", json!({"promptId":PROMPT,"promptCancelled":true})));
    assert!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::OperationFinished{result,..} if result.status==OperationStatus::Cancelled && result.output.as_deref()==Some("one two") && result.streams.unwrap().stdout_end==7)));
}

#[test]
fn round_identity_and_missing_usage_preserve_reported_zeroes_only() {
    let mut a = running();
    let frame = json!({"sessionUpdate":"agent_message_chunk","_meta":{"qwenTranscript":{"segmentId":"round"},"usageMissing":["input"],"usage":{"inputTokens":0,"outputTokens":0,"thoughtTokens":4,"totalTokens":0}}});
    for id in ["one", "retry"] {
        line(&mut a, update(id, frame.clone()));
    }
    let out = line(&mut a, done());
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::TurnUsage{usage,..} if usage.input.is_none() && usage.output==Some(0) && usage.total.is_none() && usage.reasoning==Some(4) && usage.partial)));
}
