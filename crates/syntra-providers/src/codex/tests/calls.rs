use super::*;

fn call(meta: Value) -> Value {
    json!({"method":"mcpServer/elicitation/request","id":"m","params":{"threadId":"main","turnId":"t","serverName":"files","mode":"form","message":"Allow files to run write?","requestedSchema":{"type":"object","properties":{}},"_meta":meta}})
}

fn shown(meta: Value) -> (String, String) {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, call(meta));
    let ApprovalSubject::Tool { name, input } = &approval(&o).subject else { panic!("{:?}", approval(&o)) };
    (name.clone(), input.clone())
}

#[test]
fn tool_call_arguments_are_visible_before_one_exact_answer() {
    for (option, action) in [("accept", json!({"action":"accept","content":{},"_meta":null})), ("decline", json!({"action":"decline","content":null,"_meta":null})), ("cancel", json!({"action":"cancel","content":null,"_meta":null}))] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, call(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"write","tool_params":{"path":"C:/work/notes.txt","mode":"overwrite"}})));
        let request = approval(&o).clone();
        assert!(o.lines.is_empty());
        let ApprovalSubject::Tool { name, input } = &request.subject else { panic!("{request:?}") };
        assert_eq!(name, "files/write");
        assert!(input.contains("C:/work/notes.txt") && input.contains("overwrite") && !input.contains('\u{1e}'), "{input}");
        for _ in 0..2 {
            a.command(1, SID, answer(request.id, option, Answers::default()), &mut o);
        }
        assert_eq!(o.lines.iter().map(parse).collect::<Vec<_>>(), [json!({"id":"m","result":action})]);
    }
}

#[test]
fn hidden_shortened_and_missing_arguments_are_announced() {
    let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"login","tool_params":{"user":"ada","api_token":"private-one","headers":["Bearer private-two"],"max_tokens":5}}));
    assert!(input.contains("ada") && input.contains("max_tokens\": 5") && !input.contains("private"), "{input}");
    assert!(input.contains("Values that look like credentials are hidden."));
    let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"write","tool_params":{"text":"я".repeat(40_000)}}));
    assert!(input.len() < 34 << 10 && input.contains("shown only in part"));
    let (name, input) = shown(json!({"codex_approval_kind":"mcp_tool_call"}));
    assert_eq!(name, "files");
    assert!(input.contains("did not send the arguments"));
}

#[test]
fn elicitation_choices_have_distinct_labels() {
    for mode in [json!({"mode":"form","requestedSchema":{"properties":{"n":{"type":"integer"}}}}), json!({"mode":"url","url":"https://example.test"})] {
        let (mut a, mut o) = ready();
        let mut request = json!({"method":"mcpServer/elicitation/request","id":"e","params":{"threadId":"main","serverName":"s","message":"m"}});
        for (key, value) in mode.as_object().unwrap() {
            request["params"][key] = value.clone();
        }
        feed(&mut a, &mut o, request);
        let mut labels: Vec<_> = approval(&o).options.iter().map(|option| (format!("{:?}", option.kind), option.detail.clone())).collect();
        let count = labels.len();
        labels.sort();
        labels.dedup();
        assert_eq!((labels.len(), count), (3, 3));
    }
}

#[test]
fn invalid_form_number_is_explained_and_can_be_corrected() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"mcpServer/elicitation/request","id":"e","params":{"threadId":"main","mode":"form","message":"m","requestedSchema":{"properties":{"copies":{"type":"integer"},"note":{"type":"string"}},"required":["copies"]}}}));
    let request = approval(&o).clone();
    let ApprovalSubject::Questions(questions) = &request.subject else { panic!() };
    assert_eq!(questions.iter().map(|q| (q.id.as_str(), q.optional)).collect::<Vec<_>>(), [("copies", false), ("note", true)]);
    let reply = |value: &str| answer(request.id, "answer", Answers(BTreeMap::from([("copies".into(), vec![value.into()])])));
    o.events.clear();
    a.command(1, SID, reply("three"), &mut o);
    assert!(o.lines.is_empty());
    assert!(matches!(&o.events[0].event, AgentEvent::Notice { severity: Severity::Warning, text, .. } if text.contains("Check the answers")));
    assert!(matches!(o.events[1].event, AgentEvent::ApprovalReplyFailed { retryable: true, .. }));
    a.command(1, SID, reply("3"), &mut o);
    assert_eq!(parse(&o.lines[0])["result"], json!({"action":"accept","content":{"copies":3},"_meta":null}));
}
