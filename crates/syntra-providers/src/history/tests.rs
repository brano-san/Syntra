#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::target::Target;

const ID: &str = "12345678-1000-4000-8000-000000000001";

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
fn only_known_service_records_are_told_apart_from_activity() {
    use EntryKind::*;
    for (format, line, kind) in [
        (Format::Claude, r#"{"type":"user","message":{"role":"user","content":"Go on"}}"#, Prompt),
        (Format::Claude, r#"{"type":"user","message":{"role":"user","content":[{"type":"image","source":{"type":"base64"}}]}}"#, Prompt),
        (Format::Claude, r#"{"type":"user","message":{"role":"user","content":[{"type":"document"},{"type":"tool_result"}]}}"#, Prompt),
        (Format::Claude, r#"{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"Earlier work"}}"#, Prompt),
        (Format::Claude, r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result"}]}}"#, Other),
        (Format::Claude, r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"Continue"}}"#, Other),
        (Format::Claude, r#"{"type":"assistant","message":{"role":"assistant","content":[]}}"#, Answer),
        (Format::Claude, r#"{"type":"file-history-snapshot"}"#, Other),
        (Format::Claude, r#"{"type":"system","subtype":"compact_boundary"}"#, Other),
        (Format::Claude, r#"{"type":"future"}"#, Other),
        (Format::Codex, r#"{"type":"event_msg","payload":{"type":"user_message","message":"","images":["data:"]}}"#, Prompt),
        (Format::Codex, r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, Prompt),
        (Format::Codex, r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:"}]}}"#, Prompt),
        (Format::Codex, r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>mock</environment_context>"}]}}"#, Other),
        (Format::Codex, r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[]}}"#, Answer),
        (Format::Codex, r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Done"}}"#, Answer),
        (Format::Codex, r#"{"type":"event_msg","payload":{"type":"token_count"}}"#, Service),
        (Format::Codex, r#"{"type":"event_msg","payload":{"type":"future"}}"#, Other),
        (Format::Codex, r#"{"type":"response_item","payload":{"type":"function_call"}}"#, Other),
        (Format::Codex, r#"{"type":"response_item","payload":{"type":"function_call_output","output":"ok"}}"#, Other),
        (Format::Codex, r#"{"type":"compacted","payload":{"message":"Earlier work"}}"#, Other),
        (Format::Codex, r#"{"type":"turn_context","payload":{}}"#, Other),
        (Format::Codex, r#"{"type":"session_meta","payload":{}}"#, Other),
    ] {
        assert_eq!(format.entry(line.as_bytes()), Ok(Entry { at_ms: None, kind }), "{line}");
    }
    let dated = r#"{"timestamp":"2026-01-01T10:00:00.123Z","type":"event_msg","payload":{"type":"task_complete"}}"#;
    assert_eq!(Format::Codex.entry(dated.as_bytes()), Ok(Entry { at_ms: Some(1767261600123), kind: Answer }));
    for broken in ["{\"type\":\"user\",", "[]", "{}", "null"] {
        assert_eq!(Format::Claude.entry(broken.as_bytes()), Err(Issue::Invalid));
    }
    assert_eq!(Format::Kimi.entry(b"{\"type\":\"user\"}"), Err(Issue::Invalid));
}

#[test]
fn codex_import_filters_only_secrets() {
    for prose in ["Change password validation", "<task-list>process</task-list>", "Which strings start with sk-?", "Cookie support", "authorization dialog"] {
        assert_eq!(visible(prose), prose);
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
        (r#"before {"client_secret":"fixture only"} after"#, "fixture only"),
        (r#"before {"clientSecret":{"value":"fixture only"}} after"#, "fixture only"),
        ("before Authorization: Bearer fixture-only\nafter", "fixture-only"),
        ("before sk-abcdefghijklmnopqrstuvwxyz0123456789 after", "abcdefghijklmnopqrstuvwxyz"),
        ("before Cookie: user=fixture; other=private\nafter", "private"),
    ] {
        let masked = visible(value);
        assert!(!masked.contains(secret));
        assert!(masked.contains("before") && masked.contains("after"));
        assert_eq!(syntra_core::phrase::pick(&masked, false).matches("[Sensitive field omitted]").count(), 1);
    }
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
    for provider in ProviderKind::ALL.into_iter().chain(syntra_core::event::AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)) {
        assert_eq!(provider.has_local_history(), matches!(capability(provider), Capability::Local { .. }));
        let Capability::Local { format, resume: Resume::NewThread } = capability(provider) else {
            assert!(matches!(capability(provider), Capability::Unsupported { reason } if !reason.trim().is_empty()));
            continue;
        };
        let (file, data) = match format {
            Format::Claude => (format!("projects/-sandbox-project/{ID}.jsonl"), include_str!("../../fixtures/claude/history.jsonl")),
            Format::Codex => (format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl"), include_str!("../../fixtures/codex/history.jsonl")),
            Format::Qwen => (format!("projects/-work/chats/{ID}.jsonl"), QWEN),
            Format::Kimi => ("sessions/work/session_demo/agents/main/wire.jsonl".into(), KIMI),
            Format::Vibe => ("logs/session/session_20260101_100000_1234abcd/messages.jsonl".into(), VIBE),
        };
        assert!(format.discover(&file, false));
        assert!(!format.discover("projects/../auth.json", false));
        assert_eq!(format.page(8), 8..16);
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
        if provider.is_acp() {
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
