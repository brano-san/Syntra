use super::{
    usage::{Fed, Ledger, Tail},
    *,
};
use serde_json::json;
use syntra_core::{
    event::{ApprovalSubject, TurnOrigin, TurnOutcome},
    target::Target,
};

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn parser(session: &str) -> Parser {
    let path = format!("/data/sessions/work/{}", suffix(session));
    Format::Kimi.preview(TargetPath { target: Target::Local, path: path.into() }, 1, 0)
}

fn read(session: &str, lines: &[Value]) -> (Archive, Extras) {
    let mut parser = parser(session);
    for line in std::iter::once(&json!({"type":"metadata","protocol_version":"1.5","created_at":1000})).chain(lines) {
        parser.line(line.to_string().as_bytes()).unwrap();
    }
    parser.finish_with_extras().unwrap()
}

fn prompt(id: &str, turn: u64) -> Value {
    json!({"type":"turn.prompt","time":2000 + turn,"input":[],"origin":{"kind":"user"},"promptId":id,"turnId":turn,"trigger":"normal"})
}

fn user(id: &str, text: &str) -> Value {
    json!({"type":"context.append_message","time":2000,"message":{"role":"user","id":id,"content":[{"type":"text","text":text}],"origin":{"kind":"user"}}})
}

fn event(event: Value) -> Value {
    json!({"type":"context.append_loop_event","time":3000,"event":event})
}

fn reply(step: &str, text: &str) -> [Value; 3] {
    [
        event(json!({"type":"step.begin","uuid":step,"turnId":"0","step":1})),
        event(json!({"type":"content.part","uuid":format!("{step}-p"),"stepUuid":step,"block":0,"part":{"type":"text","text":text}})),
        event(json!({"type":"step.end","uuid":step,"finishReason":"end_turn","model":"m","usage":{"inputOther":10,"inputCacheRead":5,"inputCacheCreation":1,"output":4}})),
    ]
}

fn ended(turn: u64, reason: &str) -> Value {
    json!({"type":"turn.ended","time":4000 + turn,"turnId":turn,"reason":reason,"continuation":"none"})
}

fn exchange(turn: u64, text: &str) -> Vec<Value> {
    let id = format!("p{turn}");
    let mut lines = vec![prompt(&id, turn), user(&id, text)];
    lines.extend(reply(&format!("s{turn}"), &format!("answer {text}")));
    lines.push(ended(turn, "completed"));
    lines
}

fn texts(archive: &Archive) -> Vec<String> {
    let text = |record: &Record| match record {
        Record::User { text, .. } => Some(text.to_string()),
        Record::Assistant { text, .. } => Some(text.clone()),
        _ => None,
    };
    archive.records.iter().filter_map(|(_, record)| text(record)).collect()
}

fn events(extras: &Extras) -> Vec<&AgentEvent> {
    let event = |mark: &'_ Mark| matches!(mark.action, Action::Event(_));
    extras.marks.iter().filter(|mark| event(mark)).filter_map(|mark| if let Action::Event(event) = &mark.action { Some(event) } else { None }).collect()
}

fn usages(extras: &Extras) -> Vec<TurnUsage> {
    events(extras).into_iter().filter_map(|event| if let AgentEvent::TurnUsage { usage, .. } = event { Some(*usage) } else { None }).collect()
}

#[test]
fn a_turn_keeps_stable_keys_usage_and_outcome() {
    let (archive, extras) = read("ses_old", &exchange(0, "one"));
    assert!(matches!(archive.records.as_slice(), [(_, Record::User { key, .. }), (_, Record::Assistant { key: reply, .. })] if key.as_str() == "archive/user/p0" && reply.as_str() == "archive/text/s0/0"));
    assert_eq!(archive.preview.source.session.as_str(), "ses_old");
    assert!(events(&extras).iter().any(|event| matches!(event, AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message } } if turn.as_str() == "archive/turn/p0" && message.as_str() == "archive/user/p0")));
    assert!(events(&extras).iter().any(|event| matches!(event, AgentEvent::TurnEnded { outcome: TurnOutcome::Completed, .. })));
    let [usage] = usages(&extras)[..] else { panic!() };
    assert_eq!((usage.input, usage.cached_input, usage.cache_write, usage.output, usage.reasoning, usage.total, usage.partial), (Some(16), Some(5), Some(1), Some(4), None, Some(20), false));
}

#[test]
fn undo_and_switched_branches_keep_only_the_active_conversation() {
    let mut lines = [exchange(0, "one"), exchange(1, "two"), exchange(2, "three")].concat();
    lines.push(json!({"type":"context.undo","count":2}));
    lines.extend(exchange(3, "four"));
    assert_eq!(texts(&read("session_a", &lines).0), ["one", "answer one", "four", "answer four"]);

    let mut lines = [exchange(0, "one"), exchange(1, "two")].concat();
    let undo = lines.len() as u64 + 3;
    lines.push(json!({"type":"agent.switched","branch":"b2","base":{"branch":"main","line":7},"legacyUndoLine":undo}));
    lines.push(json!({"type":"context.undo","count":1}));
    lines.extend(exchange(2, "three"));
    let (archive, extras) = read("session_a", &lines);
    assert_eq!(texts(&archive), ["one", "answer one", "three", "answer three"]);
    assert_eq!((archive.warnings, usages(&extras).len()), (0, 2));
}

#[test]
fn clearing_keeps_messages_and_bounds_a_later_undo() {
    let mut lines = exchange(0, "one");
    lines.push(json!({"type":"context.clear"}));
    lines.extend(exchange(1, "two"));
    lines.push(json!({"type":"context.undo","count":2}));
    let (archive, _) = read("session_a", &lines);
    assert_eq!(texts(&archive), ["one", "answer one", "two", "answer two"]);
    assert!(archive.records.iter().any(|(_, record)| matches!(record, Record::Notice(_))));
}

#[test]
fn forks_count_only_their_own_usage() {
    let mut lines = exchange(0, "one");
    lines.push(json!({"type":"forked","time":3500}));
    lines.extend(exchange(1, "two"));
    let (archive, extras) = read("session_a", &lines);
    assert_eq!((texts(&archive).len(), usages(&extras).len()), (4, 1));
    let mut ledger = Ledger::default();
    lines.iter().for_each(|line| ledger.main_line(line.to_string().as_bytes()));
    assert_eq!(ledger.take().iter().map(|spend| spend.first_turn).collect::<Vec<_>>(), [Some(1)]);
}

#[test]
fn mirrored_messages_never_duplicate_canonical_ones() {
    let mirror = |role: &str, text: &str| json!({"type":"agent.message.appended","message":{"role":role,"content":[{"type":"text","text":text}]}});
    let mut lines = vec![mirror("user", "one")];
    lines.extend(exchange(0, "one"));
    lines.push(mirror("assistant", "answer one"));
    assert_eq!(texts(&read("session_a", &lines).0), ["one", "answer one"]);
}

#[test]
fn a_retried_step_leaves_no_partial_answer_and_secrets_split_across_parts_stay_hidden() {
    let part = |step: &str, text: &str| event(json!({"type":"content.part","stepUuid":step,"block":0,"part":{"type":"text","text":text}}));
    let begin = |step: &str| event(json!({"type":"step.begin","uuid":step,"step":1}));
    let (archive, _) = read("session_a", &[prompt("p", 0), user("p", "go"), begin("a"), part("a", "half"), begin("b"), part("b", "Authorization: Bea"), part("b", "rer fixture-placeholder")]);
    let texts = texts(&archive);
    assert_eq!(texts.len(), 2);
    assert!(!texts[1].contains("half") && !texts[1].contains("fixture-placeholder"));
}

#[test]
fn tools_match_live_chats() {
    let call = |id: &str, name: &str, args: Value, display: Value| event(json!({"type":"tool.call","uuid":format!("u-{id}"),"stepUuid":"s","toolCallId":id,"name":name,"args":args,"display":display}));
    let result = |id: &str, output: Value, failed: bool| event(json!({"type":"tool.result","parentUuid":format!("u-{id}"),"toolCallId":id,"result":{"output":output,"isError":failed,"durationMs":12.6}}));
    let picture = format!("blobref:image/png;{HASH}");
    let (archive, extras) = read(
        "session_a",
        &[
            prompt("p", 0),
            user("p", "go"),
            call("1", "Bash", json!({"command":"false","description":"Run it"}), json!({"kind":"command","command":"false","cwd":"/work"})),
            result("1", json!("no\nCommand failed with exit code: 2."), true),
            call("2", "Edit", json!({"path":"a.txt"}), json!({"kind":"diff","path":"/work/a.txt","before":"old\n","after":"new\n"})),
            result("2", json!("done"), false),
            json!({"type":"permission.record_approval_result","toolCallId":"3","result":{"decision":"rejected"}}),
            call("3", "Write", json!({"path":"b.txt","content":"x"}), Value::Null),
            result("3", json!("rejected"), true),
            call("4", "ReadMediaFile", json!({"path":"i.png"}), Value::Null),
            result("4", json!([{"type":"text","text":"<image path=\"i.png\">"},{"type":"image_url","imageUrl":{"url":picture}},{"type":"text","text":"</image>"}]), false),
            call("5", "TodoList", json!({"todos":[]}), Value::Null),
            json!({"type":"tools.update_store","key":"todo","value":[{"title":"First","status":"done"},{"title":"Second","status":"in_progress"}]}),
            result("5", json!("ok"), false),
            call("6", "ExitPlanMode", json!({}), json!({"kind":"plan_review","plan":"# Plan"})),
            result("6", json!("ok"), false),
        ],
    );
    let operations: Vec<_> = archive.records.iter().filter_map(|(_, record)| if let Record::Tool { operation, .. } = record { Some((operation.kind, operation.title.as_str())) } else { None }).collect();
    assert_eq!(operations, [(OperationKind::Command, "Run it"), (OperationKind::Edit, "/work/a.txt"), (OperationKind::Edit, "b.txt"), (OperationKind::Read, "i.png")]);
    let results: Vec<_> = archive.records.iter().filter_map(|(_, record)| if let Record::Result { result, .. } = record { Some(result) } else { None }).collect();
    assert_eq!(results.iter().map(|result| (result.status, result.exit_code)).collect::<Vec<_>>(), [(OperationStatus::Failed, Some(2)), (OperationStatus::Succeeded, None), (OperationStatus::Denied, None), (OperationStatus::Succeeded, None)]);
    assert_eq!((results[0].duration_ms, results[1].changes.len(), results[1].changes[0].added, results[2].changes.len()), (Some(13), 1, 1, 0));
    assert!(results[3].output.is_none());
    assert!(archive.records.iter().any(|(_, record)| matches!(record, Record::Image { image: ImageSource::Remote(url), operation: Some(key), .. } if *url == picture && key.as_str() == "archive/tool/u-4")));
    assert!(events(&extras).iter().any(|event| matches!(event, AgentEvent::Plan { key, steps } if key.as_str() == "archive/turn/p" && steps[0].status == PlanStatus::Done && steps[1].status == PlanStatus::Active)));
    assert!(events(&extras).iter().any(|event| matches!(event, AgentEvent::PlanProposed { text, .. } if &**text == "# Plan")));
}

#[test]
fn questions_keep_their_answers() {
    let ask = |id: &str, output: &str| {
        let questions = json!([{"question":"Which?","header":"Pick","options":[{"label":"A"},{"label":"B"}],"multi_select":true}]);
        [event(json!({"type":"tool.call","uuid":id,"toolCallId":id,"name":"AskUserQuestion","args":{"questions":questions}})), event(json!({"type":"tool.result","parentUuid":id,"result":{"output":output}}))]
    };
    let mut lines = vec![prompt("p", 0), user("p", "go")];
    lines.extend(ask("a", r#"{"answers":{"Which?":"A, B"}}"#));
    lines.extend(ask("b", r#"{"answers":{},"note":"dismissed"}"#));
    let (archive, extras) = read("session_a", &lines);
    assert_eq!(archive.records.len(), 1);
    let replies: Vec<_> = extras.marks.iter().filter_map(|mark| if let Action::Question { request, reply } = &mark.action { Some((request, reply)) } else { None }).collect();
    assert!(matches!(&replies[0].0.subject, ApprovalSubject::Questions(questions) if questions[0].text == "Which?" && questions[0].header == "Pick"));
    assert!(matches!(replies[0].1, Reply::Answered(answers) if answers.0["q0"] == ["A", "B"]));
    assert_eq!(replies[1].1, &Reply::Dismissed);
}

#[test]
fn skills_show_the_typed_command_and_automatic_turns_stay_without_a_message() {
    let skill = json!({"type":"context.append_message","message":{"role":"user","id":"p","content":[{"type":"text","text":"loaded body","meta":{"source":"skill activation"}}],"origin":{"kind":"skill_activation","trigger":"user-slash","skillName":"tidy","skillArgs":"the note"}}});
    let mut lines = vec![prompt("p", 0), skill, ended(0, "completed")];
    lines.push(json!({"type":"turn.prompt","time":5000,"input":[],"origin":{"kind":"task","taskId":"bash-1"},"promptId":"t","turnId":1,"trigger":"notify"}));
    lines.push(json!({"type":"context.append_message","message":{"role":"user","id":"t","content":[{"type":"text","text":"internal"}],"origin":{"kind":"task"}}}));
    lines.extend(reply("s", "noted"));
    lines.push(ended(1, "completed"));
    let (archive, extras) = read("session_a", &lines);
    assert_eq!(texts(&archive), ["/skill:tidy the note", "noted"]);
    assert!(events(&extras).iter().any(|event| matches!(event, AgentEvent::TurnStarted { origin: TurnOrigin::Unknown, .. })));
}

#[test]
fn failed_cancelled_and_unfinished_turns_keep_their_outcome() {
    let mut lines = vec![prompt("a", 0), user("a", "one"), json!({"type":"turn.ended","turnId":0,"reason":"failed","error":{"message":"boom","code":"provider.rate_limit"}})];
    lines.extend([prompt("b", 1), user("b", "two"), ended(1, "cancelled"), prompt("c", 2), user("c", "three")]);
    let (_, extras) = read("session_a", &lines);
    let outcomes: Vec<_> = events(&extras).into_iter().filter_map(|event| if let AgentEvent::TurnEnded { outcome, .. } = event { Some(outcome) } else { None }).collect();
    assert!(matches!(outcomes[..], [TurnOutcome::Failed { .. }, TurnOutcome::Interrupted, TurnOutcome::Unknown]));
}

#[test]
fn subagents_are_listed_and_read_from_their_own_file() {
    let lines = [
        prompt("p", 0),
        user("p", "go"),
        event(json!({"type":"tool.call","uuid":"u","toolCallId":"c","name":"Agent","args":{"description":"Look"}})),
        json!({"type":"subagent.spawned","time":3100,"subagentId":"agent-0","subagentName":"coder","parentToolCallId":"c","description":"Look"}),
        json!({"type":"subagent.completed","time":3200,"subagentId":"agent-0","resultSummary":"Found"}),
        json!({"type":"subagent.spawned","time":3300,"subagentId":"../agent-9"}),
    ];
    let (_, extras) = read("session_a", &lines);
    let [spawn] = &extras.spawns[..] else { panic!() };
    assert_eq!((spawn.agent.as_str(), spawn.status, spawn.summary.as_deref(), spawn.operation.as_ref().map(NativeId::as_str)), ("agent-0", WorkerStatus::Completed, Some("Found"), Some("archive/tool/u")));
    let briefing = json!({"type":"context.append_message","message":{"role":"user","id":"b","content":[{"type":"text","text":"Look"}],"origin":{"kind":"system_trigger","name":"subagent"}}});
    let (archive, extras) = read("session_a/agent-0", &[vec![prompt("b", 0), briefing], reply("s", "Found").to_vec()].concat());
    assert_eq!((texts(&archive), extras.marks.len()), (vec!["Look".to_owned(), "Found".to_owned()], 0));
}

#[test]
fn newer_formats_are_refused_and_broken_lines_are_skipped() {
    for (line, refused) in [(json!({"type":"metadata","protocol_version":"1.9","min_protocol_version":"1.6"}), true), (json!({"type":"metadata","protocol_version":"2.0"}), true), (json!({"type":"metadata","protocol_version":"1.9","min_protocol_version":"1.4"}), false)]
    {
        assert_eq!(parser("session_a").line(line.to_string().as_bytes()) == Err(Issue::Newer), refused);
    }
    let mut parser = parser("session_a");
    for line in exchange(0, "one") {
        parser.line(line.to_string().as_bytes()).unwrap();
    }
    parser.line(br#"{"type":"context.append_mess"#).unwrap();
    let archive = parser.import().unwrap();
    assert_eq!((texts(&archive).len(), archive.warnings, archive.preview.damaged), (2, 1, true));
}

#[test]
fn state_supplies_folder_title_archive_flag_and_origin() {
    let state = json!({"id":"session_a","title":"Named","archived":true,"clientKind":"vscode","cwd":"/work","forkedFrom":"session_b","createdAt":1767261600123i64});
    let parsed = State::parse(state.to_string().as_bytes(), "session_a").unwrap();
    assert!(State::parse(state.to_string().as_bytes(), "session_z").is_none());
    let mut parser = parser("session_a");
    parser.describe(&parsed);
    for line in exchange(0, "one") {
        parser.line(line.to_string().as_bytes()).unwrap();
    }
    assert!(parser.matches_source(&HistorySource { session: "session_a".into(), directory: String::new(), profile: 1, agent: None }));
    assert!(!parser.matches_source(&HistorySource { session: "session_a".into(), directory: "/else".into(), profile: 1, agent: None }));
    let preview = parser.finish_preview(true).unwrap();
    assert_eq!((preview.title.as_str(), preview.source.directory.as_str(), preview.lineage.archived, preview.lineage.client.as_deref()), ("Named", "/work", true, Some("vscode")));
    assert_eq!(preview.lineage.forked_from.as_ref().map(NativeId::as_str), Some("session_b"));
    let remote = json!({"id":"session_a","cwd":"/work","environmentId":"cloud-1"});
    let mut parser = self::parser("session_a");
    parser.describe(&State::parse(remote.to_string().as_bytes(), "session_a").unwrap());
    assert_eq!(parser.preview_directory(), None);
}

#[test]
fn media_references_cannot_leave_the_session() {
    let file = format!("f_{HASH}");
    assert_eq!(media(&format!("blobref:image/png;{HASH}")), Some(Media::Blob { media_type: "image/png", hash: HASH }));
    assert_eq!(media(&format!("kimi-file://{file}?budget=original")), Some(Media::File(&file)));
    for url in ["blobref:image/png;../../config.toml", "blobref:text/plain;0123", "kimi-file://f_../x", "https://example.com/a.png"] {
        assert_eq!(media(url), None);
    }
    assert_eq!(media_file(&file, &json!({"key":format!("{file}.png"),"mediaType":"image/png"})), Some((format!("{file}.png").as_str(), "image/png")));
    assert_eq!(media_file(&file, &json!({"key":format!("{file}/../../x"),"mediaType":"image/png"})), None);
}

#[test]
fn a_partial_last_line_waits_and_a_rewritten_file_is_noticed() {
    let mut tail = Tail::default();
    let mut lines = Vec::new();
    assert_eq!(tail.feed(b"one\ntw", |line| lines.push(line.to_vec())), Fed::Read { skipped: false });
    assert_eq!((lines.len(), tail.start(), tail.offset()), (1, 0, 6));
    assert_eq!(tail.feed(b"one\ntwo\n", |line| lines.push(line.to_vec())), Fed::Read { skipped: false });
    assert_eq!(lines, [b"one\n".to_vec(), b"two\n".to_vec()]);
    assert_eq!(tail.feed(b"new\ntext\n", |_| panic!()), Fed::Rewritten);
    let mut tail = Tail::end(10, b"half a lin");
    tail.feed(b"half a line\nnext\n", |line| assert_eq!(line, b"next\n"));
}

#[test]
fn live_usage_joins_steering_and_subagents_without_counting_twice() {
    let mut ledger = Ledger::default();
    let mut feed = |line: &Value| ledger.main_line(line.to_string().as_bytes());
    feed(&prompt("p", 0));
    reply("a", "x").iter().for_each(&mut feed);
    reply("a", "x").iter().for_each(&mut feed);
    feed(&json!({"type":"turn.ended","time":4000,"turnId":0,"reason":"completed","continuation":"turn"}));
    feed(&json!({"type":"turn.prompt","turnId":1,"trigger":"notify"}));
    reply("b", "x").iter().for_each(&mut feed);
    assert!(!ledger.finished());
    ledger.main_line(ended(1, "completed").to_string().as_bytes());
    let agent = |id: &str, at: i64| json!({"type":"context.append_loop_event","time":at,"event":{"type":"step.end","uuid":id,"usage":{"inputOther":100,"output":1,"inputCacheRead":0,"inputCacheCreation":0}}});
    for line in [agent("c", 3500), agent("c", 3500), agent("d", 9000)] {
        ledger.agent_line(line.to_string().as_bytes());
    }
    let [spend] = &ledger.take()[..] else { panic!() };
    assert_eq!((spend.first_turn, spend.last_turn), (Some(0), Some(1)));
    assert_eq!((spend.usage.total, spend.usage.main_agent_tokens, spend.usage.partial), (Some(141), Some(40), false));
    assert!(ledger.take().is_empty());
    ledger.main_line(json!({"type":"turn.prompt","turnId":2,"trigger":"notify","origin":{"kind":"task"}}).to_string().as_bytes());
    ledger.main_line(json!({"type":"turn.ended","time":9500,"turnId":2,"continuation":"none"}).to_string().as_bytes());
    let [late] = &ledger.take()[..] else { panic!() };
    assert_eq!((late.usage.total, late.usage.main_agent_tokens), (Some(101), Some(0)));
}

#[test]
fn live_usage_of_a_turn_cut_off_by_a_crash_never_joins_the_next_one() {
    let mut ledger = Ledger::default();
    let mut feed = |line: &Value| ledger.main_line(line.to_string().as_bytes());
    feed(&prompt("p", 4));
    reply("a", "x").iter().for_each(&mut feed);
    feed(&prompt("q", 5));
    reply("b", "x").iter().for_each(&mut feed);
    feed(&ended(5, "completed"));
    let [spend] = &ledger.take()[..] else { panic!() };
    assert_eq!((spend.first_turn, spend.last_turn), (Some(5), Some(5)));
    assert_eq!((spend.usage.total, spend.usage.partial), (Some(20), false));
}
