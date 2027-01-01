#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::target::Target;

const ID: &str = "12345678-1000-4000-8000-000000000001";

#[test]
fn explicit_null_prompt_rewinds_to_a_new_root() {
    let mut parser = claude_parser();
    for line in [
        r#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"old answer"}}"#,
        r#"{"type":"user","uuid":"c","parentUuid":null,"message":{"content":"new prompt"}}"#,
        r#"{"type":"assistant","uuid":"d","parentUuid":"c","message":{"content":"new answer"}}"#,
    ] {
        parser.line(line.as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.count, Some(2));
    assert_eq!(archive.preview.title, "new prompt");
    assert_eq!(archive.warnings, 0);
    assert!(matches!(archive.records.as_slice(), [(_,Record::User{text:prompt,..}),(_,Record::Assistant{text,..})] if prompt.as_ref()=="new prompt" && text=="new answer"));
}

#[test]
fn service_roots_do_not_damage_claude_history() {
    use serde_json::json;
    for kind in ["user", "system", "progress", "attachment"] {
        let mut parser = Format::Claude.preview(TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() }, 1, 0);
        for (uuid, parent) in [("s1", None), ("s2", Some("s1")), ("s3", Some("s2"))] {
            let item = json!({"sessionId":ID,"type":kind,"isMeta":kind=="user","uuid":uuid,"parentUuid":parent});
            parser.line(item.to_string().as_bytes()).unwrap();
        }
        parser.line(br#"{"type":"user","uuid":"a","parentUuid":"s3","message":{"content":"first"}}"#).unwrap();
        parser.line(br#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"reply"}}"#).unwrap();
        let data = parser.import().unwrap();
        assert_eq!(data.records.len(), 2);
        assert_eq!(data.warnings, 0, "{kind}");
        assert!(!data.preview.damaged);
    }
}

#[test]
fn compaction_without_logical_parent_keeps_the_earlier_conversation() {
    let mut parser = claude_parser();
    parser.line(br#"{"type":"system","uuid":"s","subtype":"compact_boundary","parentUuid":null}"#).unwrap();
    parser.line(br#"{"type":"user","uuid":"b","isCompactSummary":true,"parentUuid":"s","message":{"content":"summary"}}"#).unwrap();
    parser.line(br#"{"type":"user","uuid":"c","parentUuid":"b","message":{"content":"later"}}"#).unwrap();
    let data = parser.import().unwrap();
    assert_eq!(data.preview.title, "first");
    assert_eq!(data.records.len(), 3);
    assert_eq!(data.warnings, 0);
}

fn claude_parser() -> Parser {
    let mut parser = Format::Claude.preview(TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() }, 1, 0);
    parser.line(serde_json::json!({"sessionId":ID,"type":"user","uuid":"a","message":{"content":"first"}}).to_string().as_bytes()).unwrap();
    parser
}

#[test]
fn parallel_tool_calls_and_results_keep_file_order() {
    use serde_json::json;
    let mut observed = Vec::new();
    for (first, last) in [("t1", "t2"), ("t2", "t1")] {
        let mut parser = claude_parser();
        for (id, parent) in [("t1", "a"), ("t2", "t1")] {
            let item = json!({"uuid":id,"parentUuid":parent,"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":id,"name":"Read"}]}});
            parser.line(item.to_string().as_bytes()).unwrap();
        }
        for id in [first, last] {
            let item = json!({"uuid":format!("r-{id}"),"parentUuid":id,"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}});
            parser.line(item.to_string().as_bytes()).unwrap();
        }
        let answer = json!({"uuid":"end","parentUuid":format!("r-{last}"),"type":"assistant","message":{"content":"done"}});
        parser.line(answer.to_string().as_bytes()).unwrap();
        let archive = parser.import().unwrap();
        let keys = archive
            .records
            .iter()
            .filter_map(|(_, r)| match r {
                Record::Tool { key, .. } => Some(format!("call {}", key.as_str())),
                Record::Result { key, .. } => Some(format!("result {}", key.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        observed.push(keys);
    }
    assert_eq!(observed, [["call archive/tool/t1", "call archive/tool/t2", "result archive/tool/t1", "result archive/tool/t2"], ["call archive/tool/t1", "call archive/tool/t2", "result archive/tool/t2", "result archive/tool/t1"],]);
}

#[test]
fn missing_damaged_and_skipped_parents_keep_prior_messages() {
    let mut counts = Vec::new();
    for middle in ["", "{", r#"{"type":"user","uuid":"c","parentUuid":"b","isSidechain":true,"message":{"content":"skip"}}"#, r#"{"type":"user","uuid":"c","parentUuid":"b","teamName":"x","message":{"content":"skip"}}"#] {
        let mut parser = claude_parser();
        parser.line(br#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"second"}}"#).unwrap();
        parser.line(middle.as_bytes()).unwrap();
        parser.line(br#"{"type":"user","uuid":"d","parentUuid":"c","message":{"content":"later"}}"#).unwrap();
        let data = parser.import().unwrap();
        counts.push((data.records.len(), data.warnings > 0));
    }
    assert_eq!(counts, [(3, true); 4]);
}

#[test]
fn compaction_follows_logical_parent_and_keeps_real_title() {
    let mut parser = claude_parser();
    for line in [
        r#"{"type":"assistant","uuid":"b","parentUuid":"a","message":{"content":"reply"}}"#,
        r#"{"type":"user","uuid":"gone","parentUuid":"b","message":{"content":"abandoned"}}"#,
        r#"{"type":"system","subtype":"compact_boundary","uuid":"c","parentUuid":null,"logicalParentUuid":"b"}"#,
        r#"{"type":"user","uuid":"d","parentUuid":"c","isCompactSummary":true,"message":{"content":"summary"}}"#,
        r#"{"type":"user","uuid":"e","parentUuid":"d","message":{"content":"later"}}"#,
    ] {
        parser.line(line.as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.title, "first");
    assert_eq!(archive.preview.count, Some(4));
    assert_eq!(archive.warnings, 0);
    assert!(!archive.records.iter().any(|(_, r)| matches!(r, Record::User {text,..} if text.as_ref() == "abandoned")));
}

#[test]
fn progress_does_not_consume_message_budget() {
    let mut parser = claude_parser();
    for i in 0..33000 {
        let line = format!(r#"{{"type":"progress","uuid":"p{i}"}}"#);
        parser.line(line.as_bytes()).unwrap();
    }
    parser.line(br#"{"type":"assistant","uuid":"end","parentUuid":"p32999","message":{"content":"last"}}"#).unwrap();
    assert_eq!(parser.import().unwrap().preview.count, Some(2));
}

const BASE_MASKS: &[(&str, &str)] = &[
    ("-token mysql -psample", "sample"),
    ("-password Authorization: Basic sample", "sample"),
    ("Password={abc}}def}; TAIL", "def"),
    ("password={abc}def TAIL", "def"),
    ("password=[abc]def TAIL", "def"),
    ("password={\n // don't share\n value: 'sample'\n} TAIL", "sample"),
    ("password=[abc\nsample", "sample"),
    ("password=\"abc\nsample", "sample"),
    ("password='abc\nsample", "sample"),
    ("password=\x60abc\nsample", "sample"),
    ("sk-tiny", "sk-tiny"),
    ("sk-container-id-1", "sk-container-id-1"),
    ("sk-learn-extra", "sk-learn-extra"),
    ("password=sample", "sample"),
    ("Authorization: Bearer sample", "sample"),
    ("cookie: sample", "sample"),
    ("https://user:sample@example.test/", "sample"),
    ("mysql -psample", "sample"),
    ("<token>sample</token>", "sample"),
    ("clientSecret: |\n  sample\nTAIL", "sample"),
];

fn base_inputs() -> Vec<Value> {
    use serde_json::json;
    let mut cases: Vec<_> =
        ["db.password", "spring.datasource.password", "headers.Authorization", "github.token", "user password", "$password", "next_token", "max_token", "password", "accessToken", "db.password "].into_iter().map(|field| json!({field:"sample"})).collect();
    cases.push(json!({"lines":[concat!("-----BEGIN ", "PRIVATE KEY-----"),"sample",concat!("-----END ", "PRIVATE KEY-----"),"TAIL"]}));
    cases.extend([
        json!({"command":"tool --password \\\nsample"}),
        json!({"command":"tool --password \\\r\n  sample"}),
        json!({"headers":"Authorization: Basic\n sample"}),
        json!({"headers":"Authorization: Basic\nsample"}),
        json!({"headers":"Cookie: a=1;\r\n b=sample"}),
        json!({"headers":"Cookie: a=1;\nb=sample"}),
        json!({"<password>":"sample"}),
    ]);
    cases
}

#[test]
fn text_keeps_f290fe6_secret_coverage() {
    let exposed: Vec<_> = BASE_MASKS
        .iter()
        .enumerate()
        .filter_map(|(i, (text, hidden))| {
            let mut warnings = 0;
            let masked = visible(text, &mut warnings);
            (masked.contains(hidden) || warnings == 0).then_some(i)
        })
        .collect();
    assert!(exposed.is_empty(), "{exposed:?}");
}

#[test]
fn ordinary_lines_keep_the_rest_of_the_text() {
    let lines = ["const cookie = parse(req);", "if cookie == None:", "def f(cookie: str)", r#""Authorization": f"Bearer {t}","#, "-token = x", "-token refresh is broken", "Authorization: Basic", "Cookie: a=1;", "Cookie: value"];
    let mut lost = Vec::new();
    for (i, line) in lines.into_iter().enumerate() {
        let tail = if line == "Authorization: Basic" { "NEXT\nTAIL" } else { "  NEXT\nTAIL" };
        let text = format!("{line}\n{tail}");
        let args = redaction::input(serde_json::json!({"command":text}), &mut 0);
        if !visible(&text, &mut 0).ends_with(tail) || !args.contains(&tail.replace('\n', "\\n")) {
            lost.push(i);
        }
    }
    assert!(lost.is_empty(), "{lost:?}");
}

#[test]
fn continuations_hide_only_the_immediately_following_line() {
    let mut lost = Vec::new();
    for (i, line) in ["curl -H \"Authorization: Bearer mock \\", "curl -H 'Authorization: Digest username=\"mock\", \\", "tool --password \\", "tool --password part\\", "Authorization: Basic", "Proxy-Authorization: Bearer", "Cookie:"].into_iter().enumerate() {
        for newline in ["\n", "\r\n"] {
            let text = format!("{line}{newline}\tmock-value{newline}  NEXT{newline}TAIL");
            let masked = visible(&text, &mut 0);
            let args = redaction::input(serde_json::json!({"command":text}), &mut 0);
            if masked.contains("mock-value") || !masked.ends_with(&format!("{newline}  NEXT{newline}TAIL")) || args.contains("mock-value") || !args.contains("  NEXT") || !args.contains("TAIL") {
                lost.push(i);
            }
        }
    }
    assert!(lost.is_empty(), "{lost:?}");
}

#[test]
fn a_command_keeps_the_line_after_a_closed_header() {
    for line in [
        r#"curl -H "Authorization: Bearer mock-value" \"#,
        r#"curl -H "Authorization: Bearer mock-value" -k \"#,
        r#"curl -H 'Cookie: a=mock-value' \"#,
        r#"curl -H 'Authorization: Digest username="mock-value"' \"#,
        r#"tool -password "mock-value" \"#,
        r#"tool --password "mock-value" \"#,
    ] {
        for next in ["  https://example.test/path", "  -d '{\"a\":1}'", "  -X POST https://example.test/path"] {
            let masked = visible(&format!("{line}\n{next}\nTAIL"), &mut 0);
            assert!(!masked.contains("mock-value"), "{masked}");
            assert!(masked.ends_with(&format!("\n{next}\nTAIL")), "{masked}");
        }
    }
}

#[test]
fn values_on_the_line_below_their_name_stay_hidden() {
    for name in ["Here is my cookie:", "authorization:", "Proxy-Authorization:", "const cookie =", "let authorization =", "\"cookie\":", "tool --password", "password:"] {
        for (value, end) in [("mock-value", ""), ("\"mock-value\"", "\""), ("sid=mock-value", "")] {
            for gap in ["\n", "\r\n", "\n  ", " \n\t"] {
                let text = format!("{name}{gap}{value}\nNEXT\nTAIL");
                let masked = visible(&text, &mut 0);
                let args = redaction::input(serde_json::json!({"command":text}), &mut 0);
                assert!(!masked.contains("mock-value") && !args.contains("mock-value"), "{text:?}");
                assert!(masked.ends_with(&format!("{end}\nNEXT\nTAIL")) && args.contains("NEXT\\nTAIL"), "{text:?}");
            }
        }
    }
}

#[test]
fn split_values_in_headers_keep_the_next_header() {
    for header in ["Cookie: a=1;\r\n b=sample", "Cookie: a=1;\nb=sample", "Authorization: Basic\nsample"] {
        for prefix in ["", "From: example\n"] {
            let value = serde_json::json!({"headers":format!("{prefix}{header}\nAccept: text/plain")});
            let masked = redaction::input(value, &mut 0);
            assert!(!masked.contains("sample"));
            assert!(masked.contains("Accept: text/plain"));
        }
    }
}

#[test]
fn split_keys_stay_masked_when_the_header_is_itself_a_hidden_field() {
    use serde_json::json;
    let begin = concat!("-----BEGIN ", "TEST PRIVATE KEY-----");
    let end = concat!("-----END ", "TEST PRIVATE KEY-----");
    for data in [json!({"password":begin,"parts":["mock-sensitive",end,"TAIL"]}), json!(["--password", begin, "mock-sensitive", end, "TAIL"]), json!({"cookies":["mock-sensitive"],"other":"TAIL"})] {
        let masked = redaction::input(data, &mut 0);
        assert!(!masked.contains("mock-sensitive"));
        assert!(masked.contains("TAIL"));
    }
}

#[test]
fn tool_inputs_keep_f290fe6_secret_coverage() {
    let mut exposed = Vec::new();
    for (i, case) in base_inputs().into_iter().enumerate() {
        let mut warnings = 0;
        let input = redaction::input(case.clone(), &mut warnings);
        if input.contains("sample") || warnings == 0 || redaction::arguments(&case.to_string(), &mut 0).contains("sample") {
            exposed.push(i);
        }
        if case.get("lines").is_some() {
            assert!(input.contains("TAIL"));
        }
    }
    assert!(exposed.is_empty(), "{exposed:?}");
}

fn codex_parser() -> Parser {
    let path = format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl");
    Format::Codex.preview(TargetPath { target: Target::Local, path: path.into() }, 1, 0)
}

#[test]
fn codex_import_event_only_and_mirrored_messages() {
    let mut parser = codex_parser();
    for line in [
        r#"{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000001","thread_name":"none"}}"#,
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>mock</environment_context>"}]}}"#,
        r#"{"type":"event_msg","timestamp":"2026-01-01T10:00:00.123Z","payload":{"type":"user_message","message":"Explain password validation for <task-list> or sk-"}}"#,
        r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Answer"}}"#,
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Answer"}]}}"#,
    ] {
        parser.line(line.as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.title, "Explain password validation for <task-list> or sk-");
    assert_eq!(archive.preview.count, Some(2));
    assert!(matches!(archive.records.as_slice(), [(1767261600123, Record::User{text:prompt,..}),(_,Record::Assistant{text,..})] if prompt.as_ref()==archive.preview.title && text=="Answer"));
}

#[test]
fn records_after_a_stop_are_told_apart() {
    use EntryKind::*;
    use Turn::*;
    let claude = |kind: &str, rest: &str| (Format::Claude, format!(r#"{{"type":"{kind}",{rest}}}"#));
    let user = |content: &str| claude("user", &format!(r#""message":{{"role":"user","content":{content}}}"#));
    let assistant = |rest: &str| claude("assistant", &format!(r#""message":{{"role":"assistant",{rest}}}"#));
    let codex = |kind: &str, payload: &str| (Format::Codex, format!(r#"{{"type":"{kind}","payload":{{{payload}}}}}"#));
    for ((format, line), kind, turn) in [
        (user(r#""Go on""#), Prompt, Some(Open)),
        (user(r#"[{"type":"image","source":{"type":"base64"}}]"#), Prompt, Some(Open)),
        (user(r#"[{"type":"document"},{"type":"tool_result"}]"#), Prompt, Some(Open)),
        (user(r#"[{"type":"tool_result"}]"#), Other, Some(Open)),
        (user(r#"[{"type":"text","text":"[Request interrupted by user for tool use]"}]"#), Other, Some(Closed)),
        (user(r#""<command-name>/model</command-name>""#), Command, Some(Unclear)),
        (user(r#""<task-notification>done</task-notification>""#), Command, Some(Unclear)),
        (user(r#""<local-command-stdout>ok</local-command-stdout>""#), Other, Some(Closed)),
        (claude("user", r#""isCompactSummary":true,"message":{"role":"user","content":"Earlier work"}"#), Other, None),
        (claude("user", r#""isMeta":true,"message":{"role":"user","content":"Continue"}"#), Other, None),
        (claude("user", r#""isSidechain":true,"message":{"role":"user","content":"Explore"}"#), Other, None),
        (assistant(r#""stop_reason":"end_turn","content":[]"#), Answer, Some(Closed)),
        (assistant(r#""stop_reason":"tool_use","content":[]"#), Answer, Some(Open)),
        (assistant(r#""stop_reason":null,"content":[{"type":"tool_use"}]"#), Answer, Some(Open)),
        (assistant(r#""stop_reason":null,"content":[{"type":"text","text":"So"}]"#), Answer, Some(Unclear)),
        (assistant(r#""model":"<synthetic>","content":[]"#), Other, Some(Closed)),
        (claude("system", r#""subtype":"turn_duration""#), Other, Some(Closed)),
        (claude("system", r#""subtype":"compact_boundary""#), Other, None),
        (claude("file-history-snapshot", r#""messageId":"a""#), Other, None),
        (codex("event_msg", r#""type":"user_message","message":"","images":["data:"]"#), Prompt, Some(Open)),
        (codex("event_msg", r#""type":"task_started""#), Started, Some(Open)),
        (codex("event_msg", r#""type":"agent_message","message":"Done""#), Answer, None),
        (codex("event_msg", r#""type":"task_complete""#), Other, Some(Closed)),
        (codex("event_msg", r#""type":"turn_aborted""#), Other, Some(Closed)),
        (codex("event_msg", r#""type":"token_count""#), Other, None),
        (codex("event_msg", r#""type":"future""#), Other, None),
        (codex("response_item", r#""type":"message","role":"user","content":[{"type":"input_image","image_url":"data:"}]"#), Prompt, Some(Open)),
        (codex("response_item", r#""type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>mock</environment_context>"}]"#), Other, None),
        (codex("response_item", r#""type":"message","role":"assistant","content":[]"#), Answer, None),
        (codex("response_item", r#""type":"function_call""#), Other, None),
        (codex("compacted", r#""message":"Earlier work""#), Other, None),
        (codex("session_meta", r#""id":"a""#), Other, None),
    ] {
        assert_eq!(format.entry(line.as_bytes()), Ok(Entry { at_ms: None, kind, turn }), "{line}");
    }
    let dated = r#"{"timestamp":"2026-01-01T10:00:00.123Z","type":"event_msg","payload":{"type":"task_complete"}}"#;
    assert_eq!(Format::Codex.entry(dated.as_bytes()).map(|entry| entry.at_ms), Ok(Some(1767261600123)));
    for broken in ["{\"type\":\"user\",", "[]", "{}", "null"] {
        assert_eq!(Format::Claude.entry(broken.as_bytes()), Err(Issue::Invalid));
    }
    assert_eq!(Format::Kimi.entry(b"{\"type\":\"user\"}"), Err(Issue::Invalid));
}

#[test]
fn only_a_prompt_or_an_answered_command_continues_a_session() {
    use EntryKind::*;
    use Turn::*;
    let seen = |entries: &[(EntryKind, Option<Turn>)]| {
        let mut activity = Activity::default();
        entries.iter().for_each(|&(kind, turn)| activity.observe(Entry { at_ms: None, kind, turn }));
        (activity.prompts, activity.steps, activity.turn)
    };
    assert_eq!(seen(&[(Answer, Some(Open)), (Other, Some(Open)), (Other, None)]), (0, 0, None));
    assert_eq!(seen(&[(Answer, Some(Closed)), (Prompt, Some(Open)), (Other, None)]), (1, 1, Some(Open)));
    assert_eq!(seen(&[(Prompt, Some(Open)), (Answer, None), (Other, Some(Closed))]), (1, 3, Some(Closed)));
    assert_eq!(seen(&[(Command, Some(Unclear)), (Other, Some(Closed))]), (0, 2, Some(Closed)));
    assert_eq!(seen(&[(Command, Some(Unclear)), (Answer, Some(Closed))]), (1, 2, Some(Closed)));
    assert_eq!(seen(&[(Started, Some(Open)), (Answer, None), (Other, Some(Closed))]), (0, 3, Some(Closed)));
}

#[test]
fn codex_import_filters_only_secrets() {
    for prose in ["Change password validation", "<task-list>process</task-list>", "Which strings start with sk-?", "Cookie support", "authorization dialog"] {
        assert_eq!(visible(prose, &mut 0), prose);
    }
    for (value, secret) in [
        ("before password=fixture-only after", "fixture-only"),
        ("before JWT=fixture-only after", "fixture-only"),
        ("before mysql -P3306 -pfixture-only after", "fixture-only"),
        ("before mysqldump -p'fixture only' after", "fixture only"),
        ("before <password>fixture-only</password> after", "fixture-only"),
        ("before <access_token type='x'>fixture-only</access_token> after", "fixture-only"),
        ("before connectionPassword=fixture-only after", "fixture-only"),
        ("before password: |\n  fixture-only\n  second\nafter", "fixture-only"),
        ("before https://user:fixture-only@localhost/x after", "fixture-only"),
        (concat!("before -----BEGIN ", "TEST PRIVATE KEY-----\nfixture-only\n-----END TEST PRIVATE KEY----- after"), "fixture-only"),
        (concat!("before password=-----BEGIN ", "TEST PRIVATE KEY-----\nfixture-only\n-----END TEST PRIVATE KEY----- after"), "fixture-only"),
        (concat!("before password=\"-----BEGIN ", "TEST PRIVATE KEY-----\nfixture-only\n-----END TEST PRIVATE KEY-----\"\nafter"), "fixture-only"),
        ("before password=\"first\nfixture-only\" after", "fixture-only"),
        ("before token={\"value\":\n\"fixture-only\"} after", "fixture-only"),
        (r#"before {"client_secret":"fixture only"} after"#, "fixture only"),
        (r#"before {"clientSecret":{"value":"fixture only"}} after"#, "fixture only"),
        ("before Authorization: Bearer fixture-only\nafter", "fixture-only"),
        ("before sk-abcdefghijklmnopqrstuvwxyz0123456789 after", "abcdefghijklmnopqrstuvwxyz"),
        ("before Cookie: user=fixture; other=private\nafter", "private"),
    ] {
        let mut warnings = 0;
        let masked = visible(value, &mut warnings);
        assert_eq!(warnings, 1);
        assert!(!masked.contains(secret));
        assert!(masked.contains("before") && masked.contains("after"));
        assert_eq!(syntra_core::phrase::pick(&masked, false).matches("[Sensitive field omitted]").count(), 1);
    }
}

#[test]
fn import_masks_individual_values_and_counts_every_warning() {
    let mut parser = codex_parser();
    parser.line(serde_json::json!({"type":"session_meta","payload":{"id":ID}}).to_string().as_bytes()).unwrap();
    let normal = "Rename the task-list widget. Check disk-usage of the build folder. Add a password field. Explain how a cookie banner works.";
    let mut lines = vec![normal, "token: { type: String, data: '}' } TAIL", "let token = [first, second]; TAIL", "password={value} TAIL", "password=\"synthetic\"\nTAIL", "before sk-synthetic-value TAIL", "password: \"synthetic\" TAIL"];
    for text in &lines {
        parser.line(serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":text}}).to_string().as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert!(archive.preview.damaged);
    assert_eq!(archive.warnings as usize, lines.len() - 1);
    for ((_, record), original) in archive.records.iter().zip(lines.drain(..)) {
        let Record::User { text, .. } = record else { panic!() };
        if original == normal {
            assert_eq!(text.as_ref(), normal);
        } else {
            assert!(text.contains("TAIL") && !text.contains("synthetic") && text.contains('\u{1e}'));
        }
    }
}

#[test]
fn tool_input_is_redacted_before_encoding_and_keeps_paths_and_line_breaks() {
    use serde_json::json;
    let input = json!({"content":"const password = \"synthetic\";\n// Authorization: Bearer synthetic\nTAIL","file_path":"src/task-list.rs","fields":[{"client_secret":"synthetic"}],"args":["--password","synthetic","other"]});
    for format in [Format::Claude, Format::Codex] {
        let mut parser = if format == Format::Claude {
            let mut parser = format.preview(TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() }, 1, 0);
            parser.line(json!({"type":"user","sessionId":ID,"message":{"content":"Write file"}}).to_string().as_bytes()).unwrap();
            parser
        } else {
            let mut parser = codex_parser();
            parser.line(json!({"type":"session_meta","payload":{"id":ID}}).to_string().as_bytes()).unwrap();
            parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Write file"}}"#).unwrap();
            parser
        };
        let row = if format == Format::Claude {
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"write","name":"Write","input":input}]}})
        } else {
            json!({"type":"response_item","payload":{"type":"function_call","name":"Write","call_id":"write","arguments":input.to_string()}})
        };
        parser.line(row.to_string().as_bytes()).unwrap();
        let archive = parser.import().unwrap();
        assert_eq!(archive.warnings, 4);
        let Record::Tool { operation, .. } = &archive.records[1].1 else { panic!() };
        let value = syntra_core::phrase::pick(operation.input.as_deref().unwrap(), false);
        assert!(!value.contains("synthetic"));
        let parsed: Value = serde_json::from_str(&value).unwrap();
        assert_eq!(parsed["file_path"], "src/task-list.rs");
        assert_eq!(parsed["args"][2], "other");
        assert!(parsed["content"].as_str().unwrap().ends_with("\nTAIL"));
    }
}

#[test]
fn claude_rewind_keeps_only_the_last_main_chain_including_tool_records() {
    use serde_json::json;
    let mut parser = Format::Claude.preview(TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() }, 1, 0);
    for (id, parent, role, content) in [
        ("a", None, "user", json!("first")),
        ("b", Some("a"), "assistant", json!("answer")),
        ("c", Some("b"), "user", json!("ABANDONED")),
        ("d", Some("c"), "assistant", json!([{"type":"tool_use","id":"gone","name":"Write"}])),
        ("e", Some("b"), "user", json!("kept prompt")),
        ("f", Some("e"), "assistant", json!([{"type":"tool_use","id":"kept","name":"Read"},{"type":"text","text":"kept answer"}])),
        ("g", Some("b"), "user", json!("SUBAGENT PROMPT")),
        ("h", Some("b"), "user", json!("TEAM MESSAGE")),
    ] {
        let row = json!({"type":role,"sessionId":ID,"uuid":id,"parentUuid":parent,"message":{"role":role,"content":content},"isSidechain":id=="g","teamName":(id=="h").then_some("group")});
        parser.line(row.to_string().as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.count, Some(4));
    assert_eq!(archive.records.len(), 5);
    assert!(matches!(&archive.records[3].1, Record::Tool { operation, .. } if operation.title == "Read"));
    let messages: Vec<_> = archive
        .records
        .iter()
        .filter_map(|(_, r)| match r {
            Record::User { text, .. } => Some(text.as_ref()),
            Record::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["first", "answer", "kept prompt", "kept answer"]);
}

#[test]
fn codex_combined_context_is_not_a_prompt_but_similar_user_text_survives() {
    let mut parser = codex_parser();
    let instructions = "# AGENTS.md instructions for /work\n<INSTRUCTIONS>Test</INSTRUCTIONS>";
    let env = "<environment_context>mock</environment_context>";
    let context = serde_json::json!({"type":"response_item","payload":{"role":"user","content":[{"type":"input_text","text":instructions},{"type":"input_text","text":env}]}});
    parser.line(context.to_string().as_bytes()).unwrap();
    parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Fix the parser"}}"#).unwrap();
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.title, "Fix the parser");
    assert_eq!(archive.preview.count, Some(1));
    assert!(!injected_context(&format!("{instructions} Please explain {env}")));
    assert!(!injected_context(&format!("{env} explain")));
}

#[test]
fn codex_import_reads_exit_codes() {
    let mut parser = codex_parser();
    for line in include_str!("../../fixtures/codex/history.jsonl").lines() {
        parser.line(line.replace("Done", "Process exited with code 7\\nOutput:").as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert!(archive.records.iter().any(|(_, r)| matches!(r, Record::Result{result,..} if result.status == OperationStatus::Failed && result.exit_code == Some(7))));
}

#[test]
fn codex_import_recovers_missing_metadata_but_rejects_mismatches() {
    let mut parser = codex_parser();
    parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Surviving prompt"}}"#).unwrap();
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.source.session.as_str(), ID);
    assert_eq!(archive.warnings, 1);
    let mut parser = codex_parser();
    parser.line(br#"{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000003"}}"#).unwrap();
    assert!(matches!(parser.finish_preview(true), Err(Issue::Invalid)));
}

#[test]
fn codex_import_redacts_split_text_and_preserves_distinct_repeated_prompts() {
    let mut parser = codex_parser();
    for _ in 0..2 {
        parser.line(br#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Check pass"},{"type":"input_text","text":"word=synthetic-value now"}]}}"#).unwrap();
    }
    let archive = parser.import().unwrap();
    assert_eq!(archive.preview.count, Some(2));
    assert!(!archive.preview.title.contains("synthetic-value"));
    for (_, record) in archive.records {
        let Record::User { text, .. } = record else { panic!() };
        assert_eq!(syntra_core::phrase::pick(&text, false), "Check password=[Sensitive field omitted] now");
        assert_eq!(syntra_core::phrase::pick(&text, true), "Check password=[Конфиденциальное поле скрыто] now");
    }
}

#[test]
fn agent_discovery_excludes_other_logs_profiles_and_nested_agents() {
    for (f, file) in [
        (Format::Qwen, "projects/-work/chats/auth.jsonl"),
        (Format::Kimi, "sessions/work/session_demo/agents/sub/wire.jsonl"),
        (Format::Kimi, "sessions/work/session_demo/agents/main/config.jsonl"),
        (Format::Vibe, "logs/session/session_20260101_100000_1234abcd/meta.json"),
        (Format::Vibe, "logs/session/session_20260230_100000_1234abcd/messages.jsonl"),
    ] {
        assert!(!f.discover(file, false), "{file}");
    }
    let file = TargetPath { target: Target::Local, path: format!("projects/-work/chats/{ID}.jsonl").into() };
    let mut parser = Format::Qwen.preview(file, 1, 0);
    parser.line(QWEN.lines().next().unwrap().as_bytes()).unwrap();
    assert!(parser.line(QWEN.lines().last().unwrap().replace(ID, "12345678-1000-4000-8000-000000000009").as_bytes()).is_err());
}

#[test]
fn qwen_mid_turn_answers_are_readable_once_and_private_model_context_is_excluded() {
    let file = TargetPath { target: Target::Local, path: format!("projects/-work/chats/{ID}.jsonl").into() };
    let mut parser = Format::Qwen.preview(file, 1, 0);
    parser.line(QWEN.lines().next().unwrap().as_bytes()).unwrap();
    let body = r#"<ask_user_reply>{"toolUseId":"call_2","answers":[{"questionIndex":0,"answer":"Local, Remote"},{"questionIndex":1,"answer":"Other \u003cтест>"}]}</ask_user_reply>"#;
    let row = serde_json::json!({"sessionId":ID,"type":"user","subtype":"mid_turn_user_message","uuid":"12345678-1000-4000-8000-000000000005","message":{"role":"user","parts":[{"text":"private context"}]},"systemPayload":{"displayText":body}});
    for _ in 0..2 {
        parser.line(&serde_json::to_vec(&row).unwrap()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert!(matches!(archive.records.as_slice(), [(_,Record::User{..}),(_,Record::User{text,..})] if text.as_ref()=="Local, Remote\nOther <тест>"));
    let mut warnings = 0;
    for text in [body.replace("\"questionIndex\":0", "\"questionIndex\":5"), body.replace("Local, Remote", "Authorization: Bearer fixture-placeholder")] {
        let visible = super::qwen::user_text(&text, &mut warnings);
        assert!(!visible.contains("fixture-placeholder") && !visible.contains("ask_user_reply"));
    }
    assert_eq!(warnings, 2);
}

#[test]
fn qwen_native_archive_deduplicates_visible_tool_pairs_and_omits_hidden_parts() {
    let file = TargetPath { target: Target::Local, path: format!("projects/-work/chats/{ID}.jsonl").into() };
    let mut parser = Format::Qwen.preview(file, 1, 0);
    parser.line(QWEN.lines().next().unwrap().as_bytes()).unwrap();
    for row in [
        serde_json::json!({"sessionId":ID,"type":"assistant","provenance":"assistant_output","uuid":"12345678-1000-4000-8000-000000000005","message":{"role":"model","parts":[{"thought":true,"functionCall":{"id":"hidden","name":"read_file","args":{}}},{"functionCall":{"id":"call_0","name":"write_file","args":{"file_path":"demo.txt"}}}]}}),
        serde_json::json!({"sessionId":ID,"type":"tool_result","provenance":"tool_result","uuid":"12345678-1000-4000-8000-000000000006","message":{"role":"user","parts":[{"functionResponse":{"id":"call_0","name":"write_file","response":{"output":"saved"}}}]}}),
    ] {
        for _ in 0..2 {
            parser.line(&serde_json::to_vec(&row).unwrap()).unwrap();
        }
    }
    let archive = parser.import().unwrap();
    assert!(matches!(archive.records.as_slice(), [(_, Record::User { .. }), (_, Record::Tool { key, operation }), (_, Record::Result { key: other, result })] if key == other && operation.title == "write_file" && result.output.as_deref() == Some("saved")));
}

#[test]
fn kimi_only_publishes_closed_steps_without_replaying_final_messages() {
    for definitive in [false, true] {
        let file = TargetPath { target: Target::Local, path: "sessions/work/session_demo/agents/main/wire.jsonl".into() };
        let mut parser = Format::Kimi.preview(file, 1, 0);
        for line in [
            r#"{"type":"metadata","protocol_version":"1.1","created_at":1767261600123}"#,
            r#"{"type":"context.append_loop_event","event":{"type":"step.begin","uuid":"a"}}"#,
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","stepUuid":"a","part":{"type":"text","text":"Authorization: Bea"}}}"#,
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","stepUuid":"a","part":{"type":"text","text":"rer fixture-placeholder"}}}"#,
            r#"{"type":"context.append_loop_event","event":{"type":"step.end","uuid":"a"}}"#,
        ] {
            parser.line(line.as_bytes()).unwrap();
        }
        if definitive {
            parser.line(KIMI.lines().last().unwrap().as_bytes()).unwrap();
        }
        let archive = parser.import().unwrap();
        assert!(matches!(archive.records.as_slice(), [(_,Record::Assistant{text,..})] if !text.contains("fixture-placeholder") && (text=="_Answer_")==definitive));
    }
}
const QWEN: &str = r#"{"type":"user","uuid":"12345678-1000-4000-8000-000000000003","sessionId":"12345678-1000-4000-8000-000000000001","cwd":"/work/Пример","timestamp":"2026-01-01T10:00:00.123Z","message":{"role":"user","parts":[{"text":"private hooks"}]},"systemPayload":{"displayText":"**Hello**"}}
{"type":"assistant","uuid":"12345678-1000-4000-8000-000000000004","sessionId":"12345678-1000-4000-8000-000000000001","timestamp":"2026-01-01T10:00:02Z","message":{"role":"model","parts":[{"thought":true,"text":"private"},{"functionCall":{"args":{"secret":"private"}}},{"text":"_Answer_"}]}}"#;
const KIMI: &str = r#"{"type":"metadata","protocol_version":"1.5","created_at":1767261600123}
{"type":"config.update","cwd":"/work/Пример","systemPrompt":"private"}
{"type":"agent.message.appended","message":{"message":{"role":"user","content":[{"type":"text","text":"**Hello**"}]}}}
{"type":"agent.message.appended","message":{"role":"tool","content":[{"type":"text","text":"private"}]}}
{"type":"agent.message.appended","message":{"role":"assistant","content":[{"type":"think","text":"private"},{"type":"text","text":"_Answer_"}]}}"#;
const VIBE: &str = r#"{"role":"system","content":"private"}
{"role":"user","input_text":"**Hello**","content":"private"}
{"role":"user","injected":true,"content":"private"}
{"role":"assistant","content":"_Answer_","reasoning_content":"private","tool_calls":[{"args":"private"}]}"#;

#[test]
fn every_provider_decides_how_history_is_handled() {
    for provider in ProviderKind::all_providers() {
        assert_eq!(provider.has_local_history(), matches!(capability(provider), Capability::Local { .. }));
        let Capability::Local { format, resume: Resume::NewThread } = capability(provider) else {
            assert!(matches!(capability(provider), Capability::Unsupported { reason } if !reason.trim().is_empty()));
            continue;
        };
        let (file, data) = match format {
            Format::OpenCode => {
                assert!(provider.is_opencode());
                assert!(!format.discover("session/ses_local", false));
                continue;
            }
            Format::Antigravity => {
                let root = TargetPath { target: Target::Local, path: "/home".into() };
                let response = serde_json::json!({"sessions":[{"sessionId":"exact","title":"**Hello**","cwd":"/work","updatedAt":"2026-01-01T10:00:00.123Z"}],"nextCursor":"opaque=="});
                let (listing, cursor) = antigravity::page(&root, 11, response.to_string().as_bytes()).unwrap();
                assert_eq!(cursor.as_deref(), Some("opaque=="));
                assert!(!format.discover("antigravity/session/exact", false));
                let row = &listing.rows[0];
                assert_eq!(row.source.session.as_str(), "exact");
                assert_eq!(row.source.directory, "/work");
                assert_eq!(row.last_activity_ms, 1767261600123);
                assert_eq!(row.title, "**Hello**");
                let replay = [
                    serde_json::json!({"sessionUpdate":"user_message_chunk","messageId":"m1","content":{"type":"text","text":"**Hello**"}}),
                    serde_json::json!({"sessionUpdate":"tool_call","toolCallId":"t","kind":"execute","title":"Check","rawInput":{"command":"check"}}),
                    serde_json::json!({"sessionUpdate":"tool_call_update","toolCallId":"t","content":[{"type":"content","content":{"type":"text","text":"ok"}}]}),
                    serde_json::json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":"completed"}),
                    serde_json::json!({"sessionUpdate":"agent_message_chunk","messageId":"m2","content":{"type":"text","text":"_An"}}),
                    serde_json::json!({"sessionUpdate":"agent_message_chunk","messageId":"m2","content":{"type":"text","text":"swer_"}}),
                ]
                .map(|update| serde_json::json!({"sessionId":"exact","update":update}).to_string())
                .join("\n");
                let archive = antigravity::replay(row, replay.as_bytes()).unwrap();
                assert_eq!(archive.preview.provider, provider);
                assert_eq!(archive.preview.count, Some(2));
                assert!(matches!(archive.records.as_slice(), [(_,Record::User{text,..}),(_,Record::Tool{operation,..}),(_,Record::Result{result,..}),(_,Record::Assistant{text:answer,..})]
                    if text.as_ref()=="**Hello**" && operation.kind==OperationKind::Command && result.output.as_deref()==Some("ok") && answer=="_Answer_"));
                assert!(antigravity::replay(row, replay.replacen("exact", "other", 1).as_bytes()).is_err());
                assert!(antigravity::replay(row, format!("{replay}\n{replay}").as_bytes()).is_err());
                continue;
            }
            Format::ZCode => {
                let (row, page) = zcode_example();
                assert!(!format.discover("session/ses_test", false));
                assert_eq!(format.page(8), 8..28);
                let mut parser = zcode::parser(&row);
                assert!(parser.zcode_page(&page, 64).unwrap().is_none());
                let archive = parser.import().unwrap();
                assert_eq!(archive.preview.provider, provider);
                assert_eq!(archive.preview.title, "**Hello**");
                assert_eq!(archive.preview.count, Some(2));
                assert_eq!(archive.preview.at_ms, 1767261600123);
                assert_eq!(archive.warnings, 1);
                assert!(
                    matches!(archive.records.as_slice(), [(_, Record::User { text, .. }), (_,Record::Tool{..}), (_,Record::Result{result,..}), (_, Record::Assistant { text: answer, .. })] if text.as_ref()=="**Hello**" && answer=="_Answer_" && result.duration_ms == Some(103) && result.output.as_ref().is_some_and(|s| !s.contains("private")))
                );
                continue;
            }
            Format::Claude => (format!("projects/-sandbox-project/{ID}.jsonl"), include_str!("../../fixtures/claude/history.jsonl")),
            Format::Codex => (format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl"), include_str!("../../fixtures/codex/history.jsonl")),
            Format::Qwen => (format!("projects/-work/chats/{ID}.jsonl"), QWEN),
            Format::Kimi => ("sessions/work/session_demo/agents/main/wire.jsonl".into(), KIMI),
            Format::Vibe => ("logs/session/session_20260101_100000_1234abcd/messages.jsonl".into(), VIBE),
        };
        assert!(format.discover(&file, false));
        assert!(!format.discover("projects/../auth.json", false));
        assert_eq!(format.page(8), 8..28);
        let mut parser = format.preview(TargetPath { target: Target::Local, path: file.into() }, 1, data.len() as u64);
        for line in data.lines() {
            parser.line(line.as_bytes()).unwrap();
        }
        parser.line(b"{bad").unwrap();
        let archive = parser.import().unwrap();
        assert_eq!(archive.preview.provider, provider);
        assert_eq!(archive.preview.title, "**Hello**");
        assert_eq!(archive.preview.count, Some(2));
        assert_eq!(archive.preview.at_ms, if format == Format::Vibe { 1767261600000 } else { 1767261600123 });
        assert_eq!(archive.warnings, 1);
        if matches!(format, Format::Qwen | Format::Kimi | Format::Vibe) {
            assert_eq!(archive.preview.date.as_deref(), Some("2026-01-01"));
            assert!(matches!(archive.records.as_slice(), [(_,Record::User{text:prompt,attachments,..}),(_,Record::Assistant{text,..})] if &**prompt=="**Hello**" && attachments.is_empty() && text=="_Answer_"));
            continue;
        }
        assert!(matches!(archive.records.as_slice(), [(_,Record::User{..}),(_,Record::Tool{..}),(_,Record::Result{..}),(_,Record::Assistant{text,..})] if text == "_Answer_"));
    }
}

#[test]
fn offset_time_and_damaged_history_have_no_fabricated_date() {
    assert_eq!(timestamp("2026-01-01T13:00:00.123+03:00"), Some(1767261600123));
    assert_eq!(timestamp("2026-02-29T13:00:00Z"), None);
    assert_eq!(timestamp(""), None);
}

#[test]
fn local_media_attaches_to_adjacent_codex_message_without_replaying_it() {
    let file = format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl");
    let data = include_str!("../../fixtures/codex/history.jsonl");
    let mut lines = data.lines();
    let header = lines.next().unwrap();
    let event = r#"{"type":"event_msg","payload":{"type":"user_message","message":"**Hello**","local_images":["/sandbox/missing.png"],"local_audio":["/sandbox/voice.wav"]}}"#;
    let message = lines.nth(1).unwrap();
    for records in [[header, event, message], [header, message, event]] {
        let mut parser = Format::Codex.preview(TargetPath { target: Target::Local, path: file.as_str().into() }, 1, 0);
        for line in records {
            parser.line(line.as_bytes()).unwrap();
        }
        let archive = parser.import().unwrap();
        assert_eq!(archive.preview.count, Some(1));
        assert!(matches!(archive.records.as_slice(), [(_,Record::User{attachments,..})] if attachments.len()==2 && attachments[0].image && attachments[1].source.path.as_ref()=="/sandbox/voice.wav"));
    }
}

#[test]
fn image_only_messages_are_importable_without_empty_bubbles() {
    use serde_json::json;
    for format in [Format::Claude, Format::Codex] {
        let file = TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() };
        let mut parser = format.preview(file, 1, 1000);
        let row = if format == Format::Claude {
            json!({"type":"user","uuid":"1","sessionId":ID,"message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"eA=="}}]}})
        } else {
            parser.line(&serde_json::to_vec(&json!({"type":"session_meta","payload":{"id":ID}})).unwrap()).unwrap();
            json!({"type":"response_item","payload":{"role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,eA=="}]}})
        };
        parser.line(&serde_json::to_vec(&row).unwrap()).unwrap();
        let archive = parser.import().unwrap();
        assert_eq!(archive.preview.count, Some(1));
        assert!(matches!(archive.records.as_slice(), [(_, Record::Image { .. })]));
    }
}

#[test]
fn captured_images_import_only_native_payloads_and_never_promote_tool_arguments_to_file_access() {
    use serde_json::json;
    for format in [Format::Claude, Format::Codex] {
        let file = TargetPath { target: Target::Local, path: format!("history/{ID}.jsonl").into() };
        let mut parser = format.preview(file, 1, 1000);
        let rows = if format == Format::Claude {
            vec![
                json!({"type":"user","uuid":"1","sessionId":ID,"message":{"role":"user","content":"look"}}),
                json!({"type":"assistant","uuid":"2","message":{"role":"assistant","content":[{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"/tmp/unsafe.png"}}]}}),
                json!({"type":"user","uuid":"3","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"read","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"eA=="}}]}]}}),
            ]
        } else {
            vec![
                json!({"type":"session_meta","payload":{"id":ID}}),
                json!({"type":"response_item","payload":{"role":"user","content":"look"}}),
                json!({"type":"response_item","payload":{"type":"function_call","call_id":"read","name":"view_image","arguments":"{\"path\":\"/tmp/unsafe.png\"}"}}),
                json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"read","output":[{"type":"input_image","image_url":"data:image/png;base64,eA=="}]}}),
            ]
        };
        for row in rows {
            parser.line(&serde_json::to_vec(&row).unwrap()).unwrap();
        }
        let archive = parser.import().unwrap();
        assert_eq!(archive.records.iter().filter(|(_, r)| matches!(r, Record::Image { .. })).count(), 1);
        assert!(archive.records.iter().any(|(_, r)| matches!(r,Record::Image{operation:Some(_),image:ImageSource::Encoded{bytes,..},..} if &**bytes==b"x")));
    }
}

#[test]
fn desktop_browser_marker_and_namespace_survive_import() {
    let path = format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl");
    let mut parser = Format::Codex.preview(TargetPath { target: Target::Local, path: path.into() }, 1, 0);
    for line in include_str!("../../fixtures/codex/history.jsonl").lines().take(3) {
        parser.line(line.as_bytes()).unwrap();
    }
    let marker = r#"::browser-complete{title="Обнаружил недоступность браузерного подключения"}"#;
    for payload in [
        serde_json::json!({"type":"function_call","namespace":"mcp__cua_repl","name":"js","arguments":"{}","call_id":"cua"}),
        serde_json::json!({"type":"function_call_output","output":"The browser access host is unavailable","call_id":"cua"}),
        serde_json::json!({"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":marker}]}),
    ] {
        parser.line(serde_json::json!({"type":"response_item","payload":payload}).to_string().as_bytes()).unwrap();
    }
    let archive = parser.import().unwrap();
    assert!(archive.records.iter().any(|(_, r)| matches!(r,Record::Tool{operation,..} if operation.title=="cua_repl/js")));
    assert!(archive.records.iter().any(|(_, r)| matches!(r,Record::Assistant{text,..} if text==marker && syntra_core::directives::readable(text)=="Обнаружил недоступность браузерного подключения")));
}

#[test]
fn import_titles_exclude_internal_markup_and_never_expose_raw_ids() {
    let mut parser = codex_parser();
    for line in [
        r#"{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000001"}}"#,
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"<system-reminder>internal text</system-reminder>"}}"#,
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"<environment_context>internal</environment_context>\nПодготовить отчёт"}}"#,
    ] {
        parser.line(line.as_bytes()).unwrap();
    }
    assert_eq!(parser.finish_preview(true).unwrap().title, "Подготовить отчёт");
    let mut parser = codex_parser();
    parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"<system-reminder>hidden"}}"#).unwrap();
    assert!(parser.finish_preview(true).unwrap().title.is_empty());
    let mut parser = codex_parser();
    parser.line(br#"{"type":"event_msg","payload":{"type":"user_message","message":"Earlier prompt"}}"#).unwrap();
    parser.line(br#"{"type":"session_meta","payload":{"id":"12345678-1000-4000-8000-000000000001","thread_name":"Saved title"}}"#).unwrap();
    assert_eq!(parser.finish_preview(true).unwrap().title, "Saved title");
}

fn zcode_example() -> (std::sync::Arc<Preview>, Vec<u8>) {
    use serde_json::json;
    let root = TargetPath { target: Target::Local, path: "/test/.zcode".into() };
    let sessions = json!({"sessions":[{"sessionId":"ses_test","workspace":{"workspacePath":"/sandbox"},"createdAt":1767261600123i64,"updatedAt":1767261610123i64,"title":"**Hello**"}]});
    let row = zcode::listing(&root, 1, &serde_json::to_vec(&sessions).unwrap()).unwrap().rows.remove(0);
    let messages = json!({"messages":[
        {"info":{"sessionId":"ses_test","messageId":"m0","role":"user","visibility":"model-only"},"parts":[]},
        {"info":{"sessionId":"ses_test","messageId":"m1","role":"user","time":{"created":1767261600123i64}},"parts":[
            {"sessionId":"ses_test","messageId":"m1","partId":"p1","type":"text","text":"**Hello**"},
            {"sessionId":"ses_test","messageId":"m1","partId":"p2","type":"text","text":"private","synthetic":true}]},
        {"info":{"sessionId":"ses_test","messageId":"m2","role":"assistant","time":{"created":1767261610123i64}},"parts":[
            {"sessionId":"ses_test","messageId":"m2","partId":"p3","type":"reasoning","text":"private"},
            {"sessionId":"ses_test","messageId":"m2","partId":"p4","type":"tool","tool":"Read","callId":"call_test","state":{"status":"completed","startedAt":1767261610123i64,"completedAt":1767261610226i64,"input":{"file":"a.txt"},"output":"password=private"}},
            {"sessionId":"ses_test","messageId":"m2","partId":"p5","type":"text","text":"_Answer_"}]}
    ]});
    (row, serde_json::to_vec(&messages).unwrap())
}

#[test]
fn zcode_rejects_mixed_sessions_repeated_pages_and_invalid_cursors() {
    let (row, data) = zcode_example();
    let mut parser = zcode::parser(&row);
    let unfinished = String::from_utf8(data.clone()).unwrap().replacen('{', r#"{"more":true,"#, 1);
    assert_eq!(parser.zcode_page(unfinished.as_bytes(), 3).unwrap().as_deref(), Some("m2"));
    assert_eq!(parser.zcode_page(&data, 3), Err(Issue::Invalid));
    assert_eq!(zcode::parser(&row).zcode_page(&data, 3), Ok(None));
    assert_eq!(zcode::parser(&row).zcode_page(br#"{"messages":[],"more":true}"#, 3), Err(Issue::Invalid));
    for malformed in [String::from_utf8(data.clone()).unwrap().replace("ses_test", "another"), String::from_utf8(data.clone()).unwrap().replace("m2", "../cursor")] {
        assert_eq!(zcode::parser(&row).zcode_page(malformed.as_bytes(), 3), Err(Issue::Invalid));
    }
}
