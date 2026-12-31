use super::*;

fn slash(key: &str, text: &str) -> AgentCommand {
    AgentCommand::ConfirmedSlash { connection: CONNECTION, message: key.into(), text: text.into(), settings: Default::default() }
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
    if let AgentCommand::ConfirmedSlash { connection, .. } = &mut stale {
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
    if let AgentCommand::ConfirmedSlash { settings, .. } = &mut request {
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
    catalogue(&mut a, json!(["design", "feedback", "HEAPDUMP", "logout", {"name":"ship","builtin":false}, "restart", "fork", "vim", "bad name", {"name":"off","enabled":false},{"name":"hidden","hidden":true},{"name":"private","userInvocable":false}]));
    assert_eq!(a.commands, ["design"]);
    for text in ["/design consent", "/design   Revoke", "/logout", "/private", "/off", "/hidden"] {
        rejected(&cmd(&mut a, slash("deny", text)), RejectReason::Unsupported);
    }
    assert_eq!(cmd(&mut a, slash("run", "/design panel")).lines.len(), 1);
}

#[test]
fn setup_flags_and_credit_usage_are_read_without_extra_transcript_scans() {
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    let out = reply(&mut a, &json!("init"), json!({"sandbox_enabled":false,"remote_control_available":true,"remote_control_auto_enable":"invalid","capabilities":["get_usage_detached_v1"]}));
    let AgentEvent::Ready(ready) = &out.events[0].event else { panic!() };
    assert_eq!(ready.capabilities.sandbox_enabled, Some(false));
    assert_eq!(ready.capabilities.remote_control_available, Some(true));
    assert_eq!(ready.capabilities.remote_control_auto_enable, None);
    let mut out = Outbox::default();
    a.refresh_account(123, &mut out);
    let sent = parsed(&out.lines[0]);
    assert_eq!(sent["request"], json!({"subtype":"get_usage","skip_behaviors":true}));
    let out = reply(&mut a, &sent["request_id"], json!({"rate_limits":{"extra_usage":{"is_enabled":true,"utilization":24.5,"used_credits":500,"currency":"private"}}}));
    let [AgentEvent::Quota(q)] = out.account.as_slice() else { panic!() };
    assert_eq!(q.buckets.len(), 1);
    assert_eq!(q.buckets[0].id, "extra_usage");
    assert_eq!(q.buckets[0].used_percent, Some(24.5));
    assert!(!format!("{q:?}").contains("private"));
}

#[test]
fn only_advertised_skills_and_auto_mode_proposals_can_run() {
    let mut a = initialized();
    let setup = "/auto-mode-setup --wizard posture=personal scope=project depth=here --propose";
    rejected(&cmd(&mut a, slash("deny", "/ship")), RejectReason::Unsupported);
    catalogue(&mut a, json!(["ship","schedule","routines",{"name":"auto-mode-setup","builtin":true},"Ship","sandbox","remote-control","usage-credits","passes","access","upgrade"]));
    assert_eq!(a.commands, ["auto-mode-setup", "routines", "schedule", "ship"]);
    for text in ["/auto-mode-setup", "/auto-mode-setup --apply-file a", "/auto-mode-setup --wizard posture=mixed scope=project depth=here --propose --apply-file b"] {
        rejected(&cmd(&mut a, slash("deny", text)), RejectReason::Unsupported);
    }
    for text in ["/ship stop", "/schedule list", "/routines list", setup] {
        let out = cmd(&mut a, slash(text, text));
        assert_eq!(out.lines.len(), 1);
        assert_eq!(parsed(&out.lines[0])["message"]["content"], text);
        input(&mut a, json!({"type":"result","subtype":"success","result":"ok"}));
    }
}

#[test]
fn remote_control_uses_sdk_frames_only_and_drops_private_urls() {
    let remote = |request, enabled| AgentCommand::ClaudeRemote { request, enabled, profile: Default::default() };
    let mut unsupported = initialized();
    let out = cmd(&mut unsupported, remote(7, true));
    assert!(out.lines.is_empty());
    assert!(matches!(out.events[0].event, AgentEvent::CommandResult { request: 7, rows: None }));
    let mut a = adapter();
    a.started(0, &mut Outbox::default());
    reply(&mut a, &json!("init"), json!({"remote_control_available":true}));
    for enabled in [true, false] {
        let out = cmd(&mut a, remote(10, enabled));
        assert_eq!(out.lines.len(), 1);
        let frame = parsed(&out.lines[0]);
        assert_eq!(frame["type"], "control_request");
        assert_eq!(frame["request"], json!({"subtype":"remote_control","enabled":enabled}));
        assert!(cmd(&mut a, remote(11, enabled)).lines.is_empty());
        let response = reply(&mut a, &frame["request_id"], json!({"url":"https://example.invalid/private"}));
        assert_eq!(a.is_idle(), !enabled);
        assert!(matches!(&response.events[0].event, AgentEvent::CommandResult {request:10,rows:Some(data)} if data.is_empty()));
    }
    let out = cmd(&mut a, remote(12, true));
    let frame = parsed(&out.lines[0]);
    let response = input(&mut a, json!({"type":"control_response","response":{"request_id":frame["request_id"],"subtype":"error","error":"private"}}));
    assert!(matches!(response.events[0].event, AgentEvent::CommandResult { request: 12, rows: None }));
    assert!(a.is_idle());
}

#[test]
fn ready_exposes_api_key_source_without_account_data() {
    for (account, api) in
        [(json!({"apiProvider":"firstParty","tokenSource":"none","apiKeySource":"ANTHROPIC_API_KEY"}), true), (json!({"subscriptionType":"pro","apiKeySource":"ANTHROPIC_API_KEY"}), true), (json!({"subscriptionType":"pro","tokenSource":"oauth"}), false)]
    {
        let mut a = adapter();
        a.started(0, &mut Outbox::default());
        let out = reply(&mut a, &json!("init"), json!({"account":account}));
        let AgentEvent::Ready(ready) = &out.events[0].event else { panic!() };
        assert_eq!(ready.capabilities.api_key_billing, api);
    }
}

#[test]
fn rejected_interrupt_is_tagged_and_retryable() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([{"type":"text","text":"running"}])));
    let turn = a.turn(&Scope::Foreground).unwrap().clone();
    let command = AgentCommand::Interrupt { turn: turn.clone() };
    let request = parsed(&cmd(&mut a, command.clone()).lines[0]);
    let response = input(&mut a, json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"error","error":"private"}}));
    assert!(matches!(&response.events[0].event,AgentEvent::InterruptRejected {turn:id,..} if id==&turn));
    assert_eq!(cmd(&mut a, command).lines.len(), 1);
}

#[test]
fn wakeup_uses_the_confirmed_deadline_when_the_cli_adjusts_the_delay() {
    for (seconds, scheduled, failed, expected) in
        [(json!(60), 60, false, true), (json!(3600), 3600, false, true), (json!(7200), 3600, false, true), (json!(90.5), 90, false, true), (json!(5), 60, false, true), (json!(7200), 7200, false, false), (json!(900), 900, true, false)]
    {
        let mut a = initialized();
        input(&mut a, assistant("m", json!([tool("id", "ScheduleWakeup", json!({"delaySeconds":seconds}))])));
        let due = scheduled * 1000 + 1;
        let mut result = result("id", json!("result"), json!({"scheduledFor":due}));
        result["message"]["content"][0]["is_error"] = json!(failed);
        let response = input(&mut a, result);
        assert_eq!(response.events.iter().any(|r| matches!(r.event, AgentEvent::WakeupScheduled { at_ms } if at_ms == due)), expected);
    }
}

#[test]
fn review_remote_auto_enable_is_only_a_hint() {
    for available in [false, true] {
        let mut a = adapter();
        a.started(0, &mut Outbox::default());
        reply(&mut a, &json!("init"), json!({"remote_control_available":available,"remote_control_auto_enable":true}));
        assert!(a.is_idle());
    }
}

#[test]
fn review_schedule_wakeup_uses_cli_deadline() {
    let mut a = initialized();
    input(&mut a, assistant("m", json!([tool("id", "ScheduleWakeup", json!({"delaySeconds":900}))])));
    let response = input(&mut a, result("id", json!("ok"), json!({"scheduledFor":"1970-01-01T00:15:00.000Z"})));
    assert!(response.events.iter().any(|r| matches!(r.event, AgentEvent::WakeupScheduled { at_ms: 900000 })));
}

#[test]
fn wakeup_stop_requires_a_matching_successful_result() {
    for (id, failed, cancelled) in [("s", false, true), ("s", true, false), ("other", false, false)] {
        let mut a = initialized();
        input(&mut a, assistant("m", json!([tool("s", "ScheduleWakeup", json!({"stop":true}))])));
        let mut reply = result(id, json!("ok"), json!({}));
        reply["message"]["content"][0]["is_error"] = json!(failed);
        let response = input(&mut a, reply);
        assert_eq!(response.events.iter().any(|r| matches!(r.event, AgentEvent::WakeupCancelled)), cancelled);
    }
}

#[test]
fn wakeup_ignores_invalid_or_unconfirmed_deadlines() {
    for data in [json!({}), json!({"scheduledFor":1}), json!({"scheduledFor":3600003}), json!({"scheduledFor":"invalid"}), json!({"success":false,"scheduledFor":900000})] {
        let mut a = initialized();
        input(&mut a, assistant("m", json!([tool("id", "ScheduleWakeup", json!({"delaySeconds":900}))])));
        let response = input(&mut a, result("id", json!("ok"), data));
        assert!(!response.events.iter().any(|r| matches!(r.event, AgentEvent::WakeupScheduled { .. })));
    }
}

#[test]
fn autocompact_handles_units_and_rejects_malformed_or_below_minimum_values() {
    for s in ["400000", "400k", "400K", "400", "0.4M", "0.400000m"] {
        assert_eq!(AutoCompact::parse(s), Some(AutoCompact::Tokens(400000)));
    }
    assert_eq!(AutoCompact::parse("auto"), Some(AutoCompact::Auto));
    assert_eq!(AutoCompact::parse("400.5k"), Some(AutoCompact::Tokens(400500)));
    for s in ["", "0", "99", "99999", "-400000", "4e5", "+400k", "auto 400000", "4294967296", "200\n/exit", "400000M", "0.01M", "400k tokens"] {
        assert_eq!(AutoCompact::parse(s), None, "{s}");
        assert_eq!(claude_slash_invocation(&format!("/autocompact {s}")), None);
    }
}

#[test]
fn autocompact_requires_native_capabilities_and_reports_effective_window_and_threshold() {
    let mut a = initialized();
    catalogue(&mut a, json!(["__remote-workflow", "workflow-launch-exec", "color", "focus", "reload-plugins", "terminal-setup"]));
    assert!(a.commands.is_empty());
    let command = || slash("key", "/autocompact 400000");
    rejected(&cmd(&mut a, command()), RejectReason::Unsupported);
    catalogue(&mut a, json!([{"name":"autocompact","builtin":false}]));
    rejected(&cmd(&mut a, command()), RejectReason::Unsupported);
    catalogue(&mut a, json!([{"name":"autocompact","builtin":true,"hostLineRunsOwn":true}]));
    let rev = a.slash_revision();
    rejected(&cmd(&mut a, slash("bad", "/autocompact 99k")), RejectReason::Unsupported);
    let send = cmd(&mut a, command());
    assert_eq!(parsed(&send.lines[0])["message"]["content"], "/autocompact 400000");
    let result = input(&mut a, json!({"type":"result","subtype":"success","num_turns":0,"local_command":true,"result":"Auto-compact window set to 400k tokens"}));
    assert!(result.events.iter().any(|e| matches!(&e.event,AgentEvent::TextFinished{text,..} if text.contains("400k"))));
    let mut out = Outbox::default();
    assert!(a.refresh_context(SESSION, &mut out));
    let out = reply(&mut a, &parsed(&out.lines[0])["request_id"], json!({"model":"opus","maxTokens":400000,"autoCompactThreshold":367000,"totalTokens":0}));
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::AutoCompactWindow { window: 400000, threshold: Some(367000) })));
    catalogue(&mut a, json!([]));
    catalogue(&mut a, json!(["autocompact"]));
    assert!(a.slash_revision() > rev);
}

#[test]
fn autocompact_overrides_only_the_same_resumed_external_session() {
    let mut s = spec();
    s.settings.resume_window = Some(Arc::new(ResumeWindow { external: "same".into(), tokens: 400000 }));
    let restored: ProviderSettings = serde_json::from_slice(&serde_json::to_vec(&s.settings).unwrap()).unwrap();
    assert_eq!(restored, s.settings);
    for open in [s.open.clone(), Open::Resume("other".into()), Open::Resume("same".into())] {
        s.open = open.clone();
        let launch = ClaudeAdapter::new(CONNECTION, SESSION, s.clone()).launch();
        assert_eq!(launch.args.iter().any(|arg| arg == "--autocompact"), open == Open::Resume("same".into()));
        if open == Open::Resume("same".into()) {
            assert!(launch.args.windows(4).any(|args| args == ["--autocompact", "400000", "--resume", "same"]));
        }
    }
    s.settings.resume_window = None;
    assert!(!ClaudeAdapter::new(CONNECTION, SESSION, s).launch().args.iter().any(|arg| arg == "--autocompact"));
}
