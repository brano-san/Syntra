use super::*;

fn slash(key: &str, text: &str) -> AgentCommand {
    AgentCommand::ClaudeSlash { connection: CONNECTION, message: key.into(), text: text.into(), settings: Default::default() }
}

fn catalogue(a: &mut ClaudeAdapter, names: Value) {
    input(a, json!({"type":"system","subtype":"commands_changed","commands":names}));
}

#[test]
fn slash_is_connection_bound_and_written_once_verbatim() {
    let mut a = initialized();
    input(&mut a, json!({"type":"system","subtype":"init","slash_commands":["tool:check","mcp__test__prompt","verify"],"terminal_slash_commands":["theme"],"skills":["verify","internal"]}));
    input(&mut a, json!({"type":"result","subtype":"success"}));
    for text in ["/TOOL:CHECK", "/tool", "/tool:checkx", "/theme", "/internal", "/unknown /verify", " /verify", "/verify/tools"] {
        rejected(&cmd(&mut a, slash("deny", text)), RejectReason::Unsupported);
    }
    let mut stale = slash("stale", "/verify");
    if let AgentCommand::ClaudeSlash { connection, .. } = &mut stale {
        *connection = ConnectionId(4);
    }
    rejected(&cmd(&mut a, stale), RejectReason::StaleConnection);
    let text = "/tool:check  \"имя файла\" --test\nстрока 2  ";
    let request = slash("key", text);
    let out = cmd(&mut a, request.clone());
    assert_eq!(out.lines.len(), 1);
    assert_eq!(parsed(&out.lines[0])["message"]["content"], text);
    assert_eq!(out.lines[0].slash.as_deref(), Some("tool:check"));
    assert_eq!(out.lines[0].message, Some("key".into()));
    rejected(&cmd(&mut a, slash("other", "/verify")), RejectReason::Busy);
    let out = input(&mut a, json!({"type":"result","subtype":"success","result":"checked"}));
    assert!(out.events.iter().any(|e| matches!(&e.event, AgentEvent::TextFinished { text, .. } if text.as_ref() == "checked")));
    rejected(&cmd(&mut a, request), RejectReason::Refused);
    assert_eq!(cmd(&mut a, slash("new", "/mcp__test__prompt")).lines.len(), 1);
    input(&mut a, assistant("m", json!([{"type":"text","text":"ok"}])));
    let out = input(&mut a, json!({"type":"result","subtype":"success","result":"ok"}));
    assert!(!out.events.iter().any(|e| matches!(e.event, AgentEvent::TextFinished { .. })));
}

#[test]
fn slash_rechecks_after_model_change_and_rejects_normal_prompt_bypass() {
    let mut a = initialized();
    catalogue(&mut a, json!(["verify", "compact"]));
    let mut request = slash("changing", "/verify");
    if let AgentCommand::ClaudeSlash { settings, .. } = &mut request {
        settings.model = Some("new".into());
    }
    let pending = cmd(&mut a, request);
    assert_eq!(parsed(&pending.lines[0])["request"]["subtype"], "set_model");
    catalogue(&mut a, json!([]));
    let out = reply(&mut a, &parsed(&pending.lines[0])["request_id"], json!({}));
    rejected(&out, RejectReason::Unsupported);
    assert!(out.lines.is_empty());
    rejected(&cmd(&mut a, AgentCommand::Compact), RejectReason::Unsupported);
    for text in ["/verify", "/unknown"] {
        let c = AgentCommand::Send { message: "bypass".into(), text: text.into(), attachments: vec![], settings: Default::default() };
        rejected(&cmd(&mut a, c), RejectReason::Refused);
    }
}

#[test]
fn slash_hides_sensitive_or_unavailable_entries_even_when_listed() {
    let mut a = initialized();
    catalogue(&mut a, json!(["design", "feedback", "HEAPDUMP", "logout", "ship", "restart", "fork", "vim", "bad name", {"name":"off","enabled":false},{"name":"hidden","hidden":true},{"name":"private","userInvocable":false}]));
    assert_eq!(a.commands, ["design"]);
    for text in ["/design consent", "/design   Revoke", "/logout", "/private", "/off", "/hidden"] {
        rejected(&cmd(&mut a, slash("deny", text)), RejectReason::Unsupported);
    }
    assert_eq!(cmd(&mut a, slash("run", "/design panel")).lines.len(), 1);
}
