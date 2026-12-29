use super::*;

const YES: &str = "Да, готов подтвердить UAC";
const NO: &str = "Нет, оставь защищённые файлы";

fn question(thread: &str, rpc: Value) -> Value {
    json!({"method":"item/tool/requestUserInput","id":rpc,"params":{"threadId":thread,"turnId":"t","itemId":"elevation","questions":[
        {"id":"elevation?","question":"Запросить повышение прав?","options":[{"label":YES},{"label":NO}]},
        {"id":"note","question":"Reason?","options":null},
        {"id":"other","question":"Which language?","options":[{"label":"English"}],"isOther":true}
    ]}})
}

fn reply(id: ApprovalId, value: &str) -> AgentCommand {
    answer(id, "codex-input", Answers(BTreeMap::from([("elevation?".into(), vec![value.into()]), ("note".into(), vec!["Keep".into()]), ("other".into(), vec!["Italian".into()])])))
}

#[test]
fn live_questions_keep_wire_id_labels_and_owner_once() {
    let (mut a, mut o) = ready();
    a.attach(SessionId(2), new_chat(), &mut o);
    feed(&mut a, &mut o, json!({"id":6,"result":{"thread":{"id":"other"}}}));
    o.lines.clear();
    feed(&mut a, &mut o, question("main", json!("7")));
    let first = approval(&o).id;
    let ApprovalSubject::Questions(q) = &approval(&o).subject else { panic!() };
    assert_eq!((q[0].choices[0].label.as_str(), q[0].choices[1].label.as_str()), (YES, NO));
    assert!(!q[0].free_text && q[1].free_text && q[2].free_text);
    feed(&mut a, &mut o, question("other", json!(7)));
    let second = approval(&o).id;
    assert_ne!(first, second);
    a.command(1, SessionId(2), reply(first, YES), &mut o);
    a.command(1, SID, reply(first, "other"), &mut o);
    assert!(o.lines.is_empty());
    a.command(1, SID, reply(first, NO), &mut o);
    a.command(1, SID, reply(first, YES), &mut o);
    a.command(1, SessionId(2), answer(second, "decline", Answers::default()), &mut o);
    assert_eq!(o.lines.len(), 2);
    assert_eq!(parse(&o.lines[0]), json!({"id":"7","result":{"answers":{"elevation?":{"answers":[NO]},"note":{"answers":["Keep"]},"other":{"answers":["Italian"]}}}}));
    assert_eq!(parse(&o.lines[1]), json!({"id":7,"result":{"answers":{}}}));
    feed(&mut a, &mut o, question("main", json!("7")));
    assert_eq!(o.events.iter().filter(|e| matches!(e.event, AgentEvent::ApprovalRequested(_))).count(), 2);
}

#[test]
fn malformed_options_cannot_become_free_text_and_withdrawal_is_terminal() {
    let (mut a, mut o) = ready();
    let mut invalid = question("main", json!("broken"));
    invalid["params"]["questions"][0]["options"] = json!([{"label":" "}, {"value":"bad"}]);
    feed(&mut a, &mut o, invalid);
    assert_eq!(parse(&o.lines[0])["error"]["code"], -32602);
    feed(&mut a, &mut o, question("main", json!("old")));
    let old = approval(&o).id;
    feed(&mut a, &mut o, json!({"method":"serverRequest/resolved","params":{"threadId":"main","requestId":"old"}}));
    a.command(1, SID, reply(old, YES), &mut o);
    assert_eq!(o.lines.len(), 1);
    assert!(apply(o).status().approvals.is_empty());
}

#[test]
fn transient_status_is_distinct_from_persistent_questions() {
    for reconnect in [true, false] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, turn("main", "t", "inProgress"));
        feed(&mut a, &mut o, item("main", "t", true, json!({"type":"agentMessage","id":"q","text":"","delivery":"async","questions":[{"title":"Elevate?", "options":[YES,NO]},{"title":"Notes?", "options":null}]})));
        feed(&mut a, &mut o, turn("main", "t", "completed"));
        assert!(o.lines.iter().all(|l| parse(l).get("result").is_none()));
        let mut state = apply(o);
        let (block, questions) = state.status().async_questions.as_ref().unwrap();
        assert_eq!(questions[0].choices[1].label, NO);
        assert!(questions[1].choices.is_empty() && questions[1].free_text);
        assert!(matches!(&state.transcript().block(*block).unwrap().body, Body::Assistant { text, .. } if text.contains("Elevate?")));
        assert!(state.status().approvals.is_empty());
        if reconnect {
            state.connecting(ConnectionId(9));
        } else {
            state.queue_message(95, "next".into(), "next".into(), vec![], false);
        }
        assert!(state.status().async_questions.is_none());
    }
}

#[test]
fn plain_markdown_never_creates_question_or_permission_actions() {
    let (mut a, mut o) = ready();
    let text = format!("Запросить повышение прав?\n\n- {YES}\n- {NO}");
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, item("main", "t", true, json!({"type":"agentMessage","id":"q","text":text})));
    feed(&mut a, &mut o, turn("main", "t", "completed"));
    let state = apply(o);
    assert!(state.status().async_questions.is_none());
    assert!(state.status().approvals.is_empty());
    assert!(state.transcript().live().any(|b| matches!(&b.body,Body::Assistant{text:actual,..} if text==*actual)));
}

#[test]
fn no_local_minute_deadline_and_completed_choices_survive_a_single_batch() {
    use syntra_core::session::{Change, QuestionChange};
    let (mut a, mut out) = ready();
    feed(&mut a, &mut out, question("main", json!(105)));
    let req = approval(&out);
    assert!(req.pinned_question());
    a.command(65_111, SID, reply(req.id, NO), &mut out);
    assert_eq!(parse(&out.lines[0])["result"]["answers"]["elevation?"]["answers"][0], NO);
    let text = "Which release policy?\n\n- Weekly\n- Monthly";
    let msg = item("main", "t", true, json!({"type":"agentMessage","id":"policy","text":text}));
    feed(&mut a, &mut out, msg.clone());
    feed(&mut a, &mut out, msg);
    feed(&mut a, &mut out, item("main", "t", true, json!({"type":"agentMessage","id":"later","text":"Done."})));
    feed(&mut a, &mut out, turn("main", "t", "completed"));
    let mut state = apply(out);
    let batch = state.take_batch().unwrap();
    assert_eq!(batch.changes.iter().filter(|ch| matches!(ch, Change::Question(QuestionChange::Asked { .. }))).count(), 2);
    assert!(state.status().async_questions.is_none());
}

#[test]
fn secret_and_mcp_forms_never_become_conversational_cards() {
    let (mut a, mut out) = ready();
    let mut private = question("main", json!(60));
    private["params"]["questions"][1]["isSecret"] = json!(true);
    feed(&mut a, &mut out, private);
    assert!(!approval(&out).pinned_question());
    out.events.clear();
    feed(&mut a, &mut out, json!({"method":"mcpServer/elicitation/request","id":61,"params":{"threadId":"main","mode":"form","message":"Choose","requestedSchema":{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}}}));
    assert!(!approval(&out).pinned_question());
}
