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
    let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"login","tool_params":{"user":"ada","api_token":"private-one","max_tokens":5}}));
    assert!(input.contains("ada") && input.contains("max_tokens\": 5") && !input.contains("private"), "{input}");
    assert!(input.contains("Values that look like credentials are hidden."));
    let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"login","tool_params":{"user":"private-one","headers":["Bearer private-two"]}}));
    assert!(input.contains("look") && !input.contains("private"), "{input}");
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

#[test]
fn values_next_to_a_credential_name_are_hidden() {
    for params in [
        json!({"url":"https://example.test","headers":[{"name":"Authorization","value":"Basic cHJpdmF0ZQ"}]}),
        json!({"headers":[{"value":["cHJpdmF0ZQ"],"name":"X-Api-Key"}]}),
        json!({"headers":[["X-Auth-Token","cHJpdmF0ZQ"]]}),
        json!({"args":["--api-key","cHJpdmF0ZQ"]}),
        json!({"names":["Cookie"],"values":["cHJpdmF0ZQ"]}),
        json!({"Authorization":{"scheme":"Basic","parts":["cHJpdmF0ZQ", 4711]}}),
        json!({"password for cHJpdmF0ZQ":true}),
        json!({"text":"ghp_cHJpdmF0ZQ"}),
    ] {
        let (name, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"send","tool_params":params}));
        assert_eq!(name, "files/send");
        assert!(!input.contains("cHJpdmF0ZQ") && !input.contains("4711"), "{input}");
        assert!(input.contains("Values that look like credentials are hidden.") || input.contains("data that looks like credentials"), "{input}");
    }
    let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"send","tool_params":{"to":[{"name":"path","value":"C:/work/notes.txt"}],"limit":3}}));
    assert!(input.contains("C:/work/notes.txt") && input.contains("\"limit\": 3") && !input.contains("•••"), "{input}");
}

#[test]
fn only_a_sent_secret_hides_later_arguments() {
    for filled in [false, true] {
        let (mut a, mut o) = ready();
        feed(&mut a, &mut o, json!({"method":"mcpServer/elicitation/request","id":"e","params":{"threadId":"main","mode":"form","message":"m","requestedSchema":{"properties":{"code":{"type":"string","format":"password"}}}}}));
        let id = approval(&o).id;
        let answers = if filled { BTreeMap::from([("code".into(), vec!["2468".into()])]) } else { BTreeMap::new() };
        a.command(1, SID, answer(id, "answer", Answers(answers)), &mut o);
        assert_eq!(o.lines.len(), 1);
        o.events.clear();
        feed(&mut a, &mut o, call(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"write","tool_params":{"path":"notes.txt"}})));
        let ApprovalSubject::Tool { input, .. } = &approval(&o).subject else { panic!() };
        assert_eq!(input.contains("notes.txt"), !filled, "{input}");
    }
}

fn leaves(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| leaves(value, found)),
        Value::Object(fields) => {
            for (key, value) in fields {
                found.push(key.clone());
                leaves(value, found);
            }
        }
        Value::String(text) => found.push(text.clone()),
        value => found.push(value.to_string()),
    }
}

#[test]
fn arguments_hidden_by_the_previous_rule_are_never_shown() {
    let previous = |params: &Value| {
        let text = params.to_string().to_ascii_lowercase();
        ["bearer ", "authorization", "cookie", "sk-", "password", "access_token", "refresh_token", "client_secret"].iter().any(|word| text.contains(word))
    };
    let table = [
        (true, json!({"password":{"k3y-zq":"v4lue-zq"}})),
        (true, json!({"password":{"k3y-zq":{"n3sted-zq":[4711]}},"path":"C:/zq/notes.txt"})),
        (true, json!({"options":{"client_secret":["v4lue-zq"]},"k3y-zq":true})),
        (true, json!({"headers":[{"name":"Authorization","value":"Basic v4lue-zq"}]})),
        (true, json!({"headers":[["Cookie","v4lue-zq"]]})),
        (true, json!({"text":"Bearer v4lue-zq"})),
        (true, json!({"sk-k3y-zq":"v4lue-zq"})),
        (true, json!({"names":["access_token"],"values":["v4lue-zq"]})),
        (true, json!(["Password", "v4lue-zq"])),
        (true, json!("refresh_token v4lue-zq")),
        (true, json!({"task":"task-zq","limit":4711})),
        (false, json!({"api_token":{"k3y-zq":"v4lue-zq"}})),
        (false, json!({"secret":{"k3y-zq":["v4lue-zq"]}})),
        (false, json!({"ghp_k3y-zq":"v4lue-zq"})),
        (false, json!({"headers":[{"name":"X-Auth-Token","k3y-zq":"v4lue-zq"}]})),
        (false, json!({"headers":[["X-Api-Key",{"k3y-zq":4711}]]})),
    ];
    for (hidden, params) in table {
        assert_eq!(previous(&params), hidden, "{params}");
        let (_, input) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":"send","tool_params":params}));
        let mut found = Vec::new();
        leaves(&params, &mut found);
        for leaf in found.iter().filter(|leaf| hidden || leaf.contains("zq") || *leaf == "4711") {
            assert!(!input.contains(leaf.as_str()), "{params} shows {leaf}: {input}");
        }
        assert!(!input.contains("zq") && input.contains("credentials"), "{input}");
    }
}

#[test]
fn tool_names_are_hidden_only_for_real_credentials() {
    for (tool, title, expected) in [
        (json!("task-create"), json!("Create a task"), "files/task-create"),
        (json!("reset_password"), Value::Null, "files/reset_password"),
        (json!("sk-private"), json!("Create a task"), "files/Create a task"),
        (json!(""), json!("Create a task"), "files/Create a task"),
        (json!("password=private"), json!("Bearer private"), "files"),
        (Value::Null, Value::Null, "files"),
    ] {
        let (name, _) = shown(json!({"codex_approval_kind":"mcp_tool_call","tool_name":tool,"tool_title":title,"tool_params":{"path":"notes.txt"}}));
        assert_eq!(name, expected);
    }
}

#[test]
fn typed_review_branch_is_sent_only_without_a_credential_marker() {
    for (args, branch) in [
        ("--base task-42", Some("task-42")),
        ("--base fix/password-reset", Some("fix/password-reset")),
        ("--base password=synthetic-marker", None),
        ("--base sk-synthetic-marker", None),
        ("--base ghp_synthetic-marker", None),
        ("--base authorization:synthetic-marker", None),
        ("--base Bearer synthetic-marker", None),
    ] {
        let (mut a, mut o) = ready();
        o.lines.clear();
        a.command(1, SID, AgentCommand::Codex { request: 7, op: CodexOperation::Review, args: args.into() }, &mut o);
        let sent: Vec<_> = o.lines.iter().map(parse).map(|call| call["params"]["target"].clone()).collect();
        assert_eq!(sent, branch.map(|branch| json!({"type":"baseBranch","branch":branch})).into_iter().collect::<Vec<_>>(), "{args}");
    }
}
