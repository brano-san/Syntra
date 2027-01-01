use super::*;

const LINK: ConnectionId = ConnectionId(42);

fn active() -> Feed {
    let mut feed = Feed::new(LINK, SessionId(1), "ses_A".into());
    feed.begin("turn".into(), "msg_prompt".into());
    feed
}

fn assistant(id: &str) -> Value {
    json!({"id":id,"sessionID":"ses_A","role":"assistant","parentID":"msg_prompt","modelID":"tiny","providerID":"local","path":{"cwd":"E:/sample"},"time":{"created":10,"completed":110},"cost":0.012345,"tokens":{"input":10,"output":5,"reasoning":2,"cache":{"read":6,"write":2},"total":25}})
}

fn event(name: &str, properties: Value) -> Value {
    json!({"type":name,"properties":properties})
}

fn stream(feed: &mut Feed, out: &mut Outbox) {
    let mut info = assistant("msg_answer");
    info["time"] = json!({"created":1});
    feed.event(&event("message.updated", json!({"info":info})), out);
}

fn request(out: &Outbox) -> &ApprovalRequest {
    out.events.iter().rev().find_map(|r| if let AgentEvent::ApprovalRequested(a) = &r.event { Some(a) } else { None }).unwrap()
}

fn ask() -> Value {
    json!({"id":"per_1","sessionID":"ses_A","permission":"edit","patterns":["file.rs"],"always":["*"],"metadata":{"files":[{"file":"file.rs","patch":"@@ -1 +1 @@\n-old\n+new\n","additions":1,"deletions":1,"status":"modified"}]},"tool":{"messageID":"msg_answer","callID":"call_1"}})
}

fn form() -> Value {
    json!({"sessionID":"ses_A","id":"que_1","questions":[
        {"header":"Format","question":"Which format?","options":[{"label":"A","description":"First"},{"label":"B","description":"Second"}],"multiple":true,"custom":false},
        {"header":"Other","question":"What else?","options":[]}
    ]})
}

#[test]
fn gap_replaces_text_once_and_counts_latest_per_message_without_reasoning_content() {
    let mut feed = active();
    let mut out = Outbox::default();
    stream(&mut feed, &mut out);
    let mut part = json!({"id":"prt_0","sessionID":"ses_A","messageID":"msg_answer","type":"reasoning","text":"hidden"});
    feed.event(&event("message.part.updated", json!({"part":part})), &mut out);
    let mut delta = event("message.part.delta", json!({"sessionID":"ses_A","messageID":"msg_answer","partID":"prt_0","field":"text","delta":"hidden"}));
    feed.event(&delta, &mut out);
    part["type"] = json!("text");
    part["id"] = json!("prt_1");
    part["text"] = json!("");
    feed.event(&event("message.part.updated", json!({"part":part})), &mut out);
    delta["id"] = json!("evt_1");
    delta["properties"]["partID"] = json!("prt_1");
    delta["properties"]["delta"] = json!("Прив");
    feed.event(&delta, &mut out);
    feed.event(&delta, &mut out);
    part["text"] = json!("Привет 🐈");
    let body = json!([{"info":assistant("msg_answer"),"parts":[part]},{"info":assistant("msg_final"),"parts":[]}]);
    feed.snapshot("/session/ses_A/message?limit=16", &body, &mut out);
    feed.snapshot("/session/ses_A/message", &body, &mut out);
    feed.end(&mut out);
    let events = out.events.iter().map(|r| &r.event).collect::<Vec<_>>();
    assert_eq!(events.len(), 4);
    assert!(matches!(events[0],AgentEvent::EffectiveModel(m) if m=="local/tiny"));
    assert!(matches!(events[1],AgentEvent::TextDelta{text,..} if &**text=="Прив"));
    assert!(matches!(events[2],AgentEvent::TextFinished{text,..} if &**text=="Привет 🐈"));
    let AgentEvent::TurnUsage { usage, .. } = events[3] else { unreachable!() };
    assert_eq!((usage.input, usage.output, usage.cached_input, usage.cache_write, usage.total, usage.reasoning), (Some(36), Some(14), Some(12), Some(4), Some(50), Some(4)));
    assert_eq!(usage.api_list_usd_micros, Some(24690));
    assert!(!usage.partial);
}

#[test]
fn unrelated_sessions_other_parents_and_untrusted_nested_parts_are_ignored() {
    let mut feed = active();
    let mut out = Outbox::default();
    let mut info = assistant("msg_1");
    info["parentID"] = json!("msg_old");
    feed.event(&event("message.updated", json!({"info":info})), &mut out);
    feed.snapshot("/session/ses_foreign/message", &json!([{"info":assistant("msg_2")}]), &mut out);
    feed.event(&event("message.updated", json!({"sessionID":"ses_A","info":{"sessionID":"ses_other","role":"assistant","id":"msg_2","parentID":"msg_prompt"}})), &mut out);
    feed.snapshot("/permission", &json!([{"id":"per_1","sessionID":"ses_other","permission":"edit","patterns":["file.rs"]}]), &mut out);
    feed.snapshot("/question", &json!([{"id":"que_1","sessionID":"ses_other","questions":form()["questions"]}]), &mut out);
    feed.snapshot("/session/ses_A/children", &json!([{"id":"ses_1","parentID":"ses_other"}]), &mut out);
    feed.event(&event("message.part.updated", json!({"part":{"sessionID":"ses_A","id":"prt_1","messageID":"msg_1","type":"text","text":"wrong"}})), &mut out);
    feed.end(&mut out);
    assert!(out.events.is_empty());
    assert!(feed.children().is_empty());
}

#[test]
fn permission_requires_current_message_only_offers_enforceable_options_and_withdraws_queued_reply() {
    let mut feed = active();
    let mut out = Outbox::default();
    feed.event(&event("permission.asked", ask()), &mut out);
    assert!(out.events.is_empty());
    stream(&mut feed, &mut out);
    feed.snapshot("/permission", &json!([ask()]), &mut out);
    let req = request(&out);
    assert!(matches!(&req.subject,ApprovalSubject::Edit{changes} if changes.len()==1 && changes[0].path=="file.rs" && changes[0].added==1));
    assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["once", "reject"]);
    let id = req.id;
    assert!(feed.reply(id, "always", &Answers::default()).is_none());
    assert!(feed.reply(ApprovalId { connection: ConnectionId(999), ..id }, "once", &Answers::default()).is_none());
    assert_eq!(feed.reply(id, "once", &Answers::default()), Some(("/permission/per_1/reply".into(), json!({"reply":"once","sessionID":"ses_A"}), Scope::Foreground)));
    assert!(feed.reply(id, "once", &Answers::default()).is_none());
    feed.event(&event("permission.replied", json!({"sessionID":"ses_A","requestID":"per_1","reply":"reject"})), &mut out);
    feed.snapshot("/permission", &json!([ask()]), &mut out);
    assert_eq!(out.withdrawn.len(), 1);
    assert!(feed.denied());
    assert!(matches!(&out.withdrawn[0],ReplyKey::OpenCode(value) if value==&json!(id)));
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))).count(), 1);
}

#[test]
fn release_write_patch_links_only_to_current_prompt() {
    let mut feed = active();
    let mut out = Outbox::default();
    stream(&mut feed, &mut out);
    let mut permission = ask();
    let patch = "--- file.rs\n+++ file.rs\n@@ -0,0 +1,1 @@\n+hello\n";
    permission["metadata"] = json!({"filepath":"E:\\sample\\file.rs","diff":patch});
    feed.event(&event("permission.asked", permission), &mut out);
    assert!(matches!(&request(&out).subject,ApprovalSubject::Edit{changes} if changes[0].added==1 && changes[0].removed==0));
    feed.event(&event("permission.replied", json!({"sessionID":"ses_A","requestID":"per_1","reply":"once"})), &mut out);
    let part = json!({"id":"prt_0","sessionID":"ses_A","messageID":"msg_answer","type":"tool","callID":"call_1","tool":"write","state":{"status":"completed","input":{"filePath":"E:\\sample\\file.rs"},"metadata":{"filepath":"E:\\sample\\file.rs","exists":false},"output":"Written"}});
    feed.event(&event("message.part.updated", json!({"part":part})), &mut out);
    let mut summary = json!({"sessionID":"ses_A","id":"msg_prompt","role":"user","summary":{"diffs":[{"file":"file.rs","patch":patch,"additions":1,"deletions":0,"status":"added"}]}});
    feed.snapshot("/session/ses_A/message", &json!([{"info":summary}]), &mut out);
    summary["id"] = json!("msg_old");
    summary["summary"]["diffs"][0]["additions"] = json!(50);
    feed.event(&event("message.updated", json!({"info":summary})), &mut out);
    assert!(!feed.denied());
    feed.end(&mut out);
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::OperationFinished{result,..} if result.changes.len()==1 && result.changes[0].kind==ChangeKind::Add && result.changes[0].added==1)));
}

#[test]
fn forms_validate_each_field_and_keep_question_order() {
    let mut feed = active();
    let mut out = Outbox::default();
    feed.snapshot("/question", &json!([form()]), &mut out);
    let req = request(&out);
    assert!(req.pinned_question());
    let id = req.id;
    let mut answers = Answers::default();
    answers.0.insert("1".into(), vec!["Custom".into()]);
    assert!(feed.reply(id, "accept", &answers).is_none());
    answers.0.insert("0".into(), vec!["Other".into()]);
    assert!(feed.reply(id, "accept", &answers).is_none());
    answers.0.insert("0".into(), vec!["B".into(), "A".into()]);
    assert_eq!(feed.reply(id, "accept", &answers), Some(("/question/que_1/reply".into(), json!({"sessionID":"ses_A","answers":[["B","A"],["Custom"]]}), Scope::Foreground)));
    feed.replied(id, true, &mut out);
    assert_eq!(out.confirmed_input, [(SessionId(1), id)]);
    assert!(feed.reply(id, "accept", &answers).is_none());
}

#[test]
fn form_and_permission_ownership_survives_parallel_chats_and_stop() {
    let mut a = active();
    let mut b = Feed::new(LINK, SessionId(2), "ses_B".into());
    b.begin("other".into(), "msg_B".into());
    let mut out = Outbox::default();
    let mut second = form();
    second["sessionID"] = json!("ses_B");
    second["id"] = json!("que_2");
    let rows = json!([form(), second]);
    a.snapshot("/question", &rows, &mut out);
    let first = request(&out).id;
    b.snapshot("/question", &rows, &mut out);
    let second = request(&out).id;
    assert_ne!(first, second);
    assert!(a.reply(second, "reject", &Answers::default()).is_none());
    a.stop(&mut out);
    a.snapshot("/question", &rows, &mut out);
    assert!(a.reply(first, "reject", &Answers::default()).is_none());
    assert_eq!(b.reply(second, "reject", &Answers::default()), Some(("/question/que_2/reject".into(), json!({"sessionID":"ses_B"}), Scope::Foreground)));
    b.replied(second, false, &mut out);
    assert!(b.reply(second, "reject", &Answers::default()).is_none());
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))).count(), 2);
}

#[test]
fn missing_or_sensitive_questions_and_malformed_request_ids_fail_closed() {
    let mut feed = active();
    let mut out = Outbox::default();
    let mut q = form();
    q["id"] = json!("../invalid");
    feed.event(&event("question.asked", q.clone()), &mut out);
    assert!(out.events.is_empty());
    q["id"] = json!("que_1");
    q["questions"][1]["question"] = json!("Enter password");
    feed.event(&event("question.asked", q), &mut out);
    let req = request(&out);
    assert_eq!(req.options.len(), 1);
    assert_eq!(req.options[0].kind, ApprovalChoice::Deny);
    assert!(feed.reply(req.id, "accept", &Answers::default()).is_none());
    feed.snapshot("/question", &json!([]), &mut out);
    assert!(matches!(out.events.last().unwrap().event, AgentEvent::ApprovalResolved { resolution: ApprovalResolution::Withdrawn, .. }));
}

#[test]
fn child_can_still_work_and_ask_after_parent_turn_ended() {
    let mut feed = active();
    let mut out = Outbox::default();
    feed.snapshot("/session/ses_A/children", &json!([{"id":"ses_child","parentID":"ses_A","title":"Worker","time":{"created":25}}]), &mut out);
    feed.snapshot("/session/status", &json!({"ses_child":{"type":"busy"}}), &mut out);
    feed.end(&mut out);
    assert_eq!(feed.children(), ["ses_child"]);
    let mut child = form();
    child["sessionID"] = json!("ses_child");
    feed.event(&event("question.asked", child), &mut out);
    let id = request(&out).id;
    assert!(matches!(&out.events.last().unwrap().scope,Scope::Worker(key) if key.as_str()=="ses_child"));
    assert!(!out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { .. })));
    feed.event(&event("session.idle", json!({"sessionID":"ses_child"})), &mut out);
    assert!(feed.reply(id, "reject", &Answers::default()).is_none());
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnEnded { .. })));
}

#[test]
fn tool_output_links_to_command_and_replayed_edits_do_not_double_count() {
    let mut feed = active();
    let mut out = Outbox::default();
    stream(&mut feed, &mut out);
    let command = json!({"id":"prt_1","sessionID":"ses_A","messageID":"msg_answer","type":"tool","callID":"call_bash","tool":"bash","state":{"status":"completed","input":{"command":"echo 1","workdir":"E:/demo"},"output":"1\n","time":{"start":100,"end":105},"metadata":{"exit":0}}});
    let edit = json!({"id":"prt_2","sessionID":"ses_A","messageID":"msg_answer","type":"tool","callID":"call_edit","tool":"edit","state":{"status":"completed","input":{"filePath":"file.rs"},"metadata":ask()["metadata"]}});
    feed.event(&event("message.part.updated", json!({"part":command})), &mut out);
    let rows = json!([{"info":assistant("msg_answer"),"parts":[edit,command]}]);
    feed.snapshot("/session/ses_A/message", &rows, &mut out);
    feed.snapshot("/session/ses_A/message", &rows, &mut out);
    let ops = out
        .events
        .iter()
        .filter_map(|r| match &r.event {
            AgentEvent::OperationStarted { key, operation } => Some((key, operation)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let results = out
        .events
        .iter()
        .filter_map(|r| match &r.event {
            AgentEvent::OperationFinished { key, result } => Some((key, result)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!((ops.len(), results.len()), (2, 2));
    assert_eq!(ops[0].0, results[0].0);
    assert_eq!(ops[0].1.title, "echo 1");
    assert_eq!(ops[0].1.cwd.as_deref(), Some("E:/demo"));
    assert_eq!(results[0].1.exit_code, Some(0));
    assert_eq!(results[0].1.output.as_deref(), Some("1\n"));
    assert_eq!(results[0].1.duration_ms, Some(5));
    assert_eq!(ops[1].0, results[1].0);
    assert_eq!(results[1].1.changes[0].path, "file.rs");
}

#[test]
fn different_answer_from_another_client_invalidates_even_a_late_success() {
    let mut feed = active();
    let mut out = Outbox::default();
    feed.snapshot("/question", &json!([form()]), &mut out);
    let id = request(&out).id;
    let mut answers = Answers::default();
    answers.0.insert("0".into(), vec!["A".into()]);
    answers.0.insert("1".into(), vec!["Custom".into()]);
    assert!(feed.reply(id, "accept", &answers).is_some());
    let other = event("question.replied", json!({"sessionID":"ses_A","requestID":"que_1","answers":[["B"],["Custom"]]}));
    feed.event(&other, &mut out);
    feed.replied(id, true, &mut out);
    feed.snapshot("/question", &json!([form()]), &mut out);
    assert_eq!(out.opencode_receipts, [(SessionId(1), id, false)]);
    assert!(out.confirmed_input.is_empty());
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))).count(), 1);
}

fn measured() -> Feed {
    let mut feed = active();
    let models = super::super::catalog::models(&json!({"connected":["local"],"all":[{"id":"local","models":{"tiny":{"id":"tiny","limit":{"context":16384}}}}]})).unwrap();
    feed.set_models(&models);
    feed
}

#[test]
fn latest_context_uses_actual_backend_and_last_assistant_only() {
    let mut feed = measured();
    let mut out = Outbox::default();
    let mut last = assistant("msg_last");
    last["time"]["created"] = json!(50);
    last["tokens"] = json!({"total":75,"input":11,"output":2,"reasoning":0,"cache":{"read":0,"write":0}});
    let body = json!([{"info":assistant("msg_first")},{"info":last}]);
    feed.snapshot("/session/ses_A/message", &body, &mut out);
    feed.snapshot("/session/ses_A/message", &body, &mut out);
    feed.end(&mut out);
    let readings = out
        .events
        .iter()
        .filter_map(|r| match r.event {
            AgentEvent::Context(c) => Some((c.used_tokens, c.window_tokens)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(readings, [(25, Some(16384)), (13, Some(16384))]);
    assert!(out.events.iter().any(|r| matches!(r.event, AgentEvent::TurnUsage { usage: TurnUsage { input: Some(29), output: Some(9), total: Some(100), .. }, .. })));
    let mut restored = measured();
    restored.turn = None;
    let mut out = Outbox::default();
    restored.snapshot("/session/ses_A/message", &body, &mut out);
    restored.snapshot("/session/ses_A/message", &body, &mut out);
    assert_eq!(out.events.len(), 2);
    assert!(matches!(out.events[1].event, AgentEvent::Context(ContextUsage { used_tokens: 13, window_tokens: Some(16384) })));
}

#[test]
fn manual_compact_and_late_stream_notification_produce_one_boundary() {
    let mut feed = measured();
    let mut out = Outbox::default();
    feed.end(&mut out);
    let done = event("session.compacted", json!({"sessionID":"ses_A"}));
    feed.event(&done, &mut out);
    feed.manual_compaction(&mut out);
    feed.begin("turn-next".into(), "msg_next".into());
    feed.event(&done, &mut out);
    assert_eq!(out.events.len(), 1);
    assert!(matches!(out.events[0].event, AgentEvent::HistoryBoundary { automatic: false, .. }));
}

#[test]
fn child_created_during_gap_keeps_answers_until_deletion_and_ignores_late_updates() {
    let mut feed = active();
    let mut out = Outbox::default();
    let child = json!({"id":"ses_child","parentID":"ses_A","time":{"created":1}});
    feed.snapshot("/session/ses_A/children", &json!([child]), &mut out);
    let row = json!({"info":{"sessionID":"ses_child","id":"msg_child","role":"assistant","time":{"created":3}}});
    feed.snapshot("/session/ses_child/message", &json!([row]), &mut out);
    assert_eq!(feed.active_children(), ["ses_child"]);
    let mut ask = form();
    ask["sessionID"] = json!("ses_child");
    feed.snapshot("/question", &json!([ask]), &mut out);
    let id = request(&out).id;
    feed.end(&mut out);
    feed.event(&event("session.deleted", json!({"info":child})), &mut out);
    assert!(feed.reply(id, "reject", &Answers::default()).is_none());
    let before = out.events.len();
    feed.snapshot("/question", &json!([ask]), &mut out);
    feed.snapshot("/session/status", &json!({"ses_child":{"type":"busy"}}), &mut out);
    assert!(feed.active_children().is_empty());
    assert_eq!(before, out.events.len());
    assert!(matches!(out.events.last().unwrap().event, AgentEvent::TurnEnded { outcome: TurnOutcome::Interrupted, .. }));
}

#[test]
fn automatic_compaction_resets_measurement_and_ignores_pre_boundary_replay() {
    let mut feed = measured();
    let mut out = Outbox::default();
    let rows = json!([{"info":assistant("msg_first")}]);
    feed.snapshot("/session/ses_A/message", &rows, &mut out);
    let part = event("message.part.updated", json!({"part":{"sessionID":"ses_A","id":"prt_compact","type":"compaction","auto":true}}));
    feed.event(&part, &mut out);
    feed.event(&part, &mut out);
    let done = event("session.compacted", json!({"sessionID":"ses_A"}));
    feed.event(&done, &mut out);
    feed.event(&done, &mut out);
    feed.snapshot("/session/ses_A/message", &rows, &mut out);
    feed.end(&mut out);
    feed.manual_compaction(&mut out);
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Compacting(true))).count(), 1);
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::HistoryBoundary { automatic: true, .. })).count(), 1);
    assert!(matches!(out.events.last().unwrap().event, AgentEvent::HistoryBoundary { automatic: false, .. }));
    assert_eq!(out.events.iter().filter(|r| matches!(r.event, AgentEvent::Context(_))).count(), 1);
}

#[test]
fn server_retry_is_not_a_quota_reset_or_a_continuation() {
    for (retrying, code, limit) in [(true, "insufficient_quota", false), (false, "rate_limit_exceeded", false), (false, "insufficient_quota", true)] {
        let mut feed = active();
        let mut out = Outbox::default();
        if retrying {
            let status = event("session.status", json!({"sessionID":"ses_A","status":{"type":"retry","attempt":3,"next":123,"message":"private"}}));
            feed.event(&status, &mut out);
            feed.event(&status, &mut out);
            assert!(out.retrying);
            assert_eq!(out.events.len(), 1);
            assert!(matches!(&out.events[0].event, AgentEvent::Notice { text, .. } if !text.contains("private")));
        }
        let mut info = assistant("msg_limited");
        info["error"] = json!({"name":"APIError","data":{"isRetryable":false,"statusCode":429,"responseBody":json!({"error":{"code":code}}).to_string()}});
        feed.snapshot("/session/ses_A/message", &json!([{"info":info}]), &mut out);
        feed.end(&mut out);
        assert_eq!(out.events.iter().any(|r| matches!(&r.event,AgentEvent::UsageLimit(l) if l.resets_at_ms.is_none() && !l.resumable && l.account.is_none())), limit);
        assert!(out.lines.is_empty());
    }
}

#[test]
fn missing_commands_and_incomplete_edits_never_fall_back_to_generic_grants() {
    for name in ["bash", "powershell", "shell", "edit"] {
        let request = json!({"permission":name,"patterns":["*"],"metadata":{}});
        assert!(approvals::subject(&request, false, None).is_none());
    }
}

#[test]
fn aborted_edit_still_listed_by_the_server_never_reappears() {
    let mut feed = active();
    let mut out = Outbox::default();
    stream(&mut feed, &mut out);
    feed.event(&event("permission.asked", ask()), &mut out);
    let id = request(&out).id;
    feed.stop(&mut out);
    feed.snapshot("/permission", &json!([ask()]), &mut out);
    feed.end(&mut out);
    feed.begin("next".into(), "msg_next".into());
    feed.snapshot("/permission", &json!([ask()]), &mut out);
    assert!(feed.reply(id, "once", &Answers::default()).is_none());
    assert_eq!(out.events.iter().filter(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))).count(), 1);
}
