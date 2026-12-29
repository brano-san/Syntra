use super::*;
use syntra_core::quota::LimitState;

const NOW: i64 = 1_798_000_000_000;

fn live() -> ClaudeAdapter {
    let mut a = adapter();
    a.started(NOW, &mut Outbox::default());
    reply(&mut a, &json!("init"), json!({"capabilities":["get_usage_detached_v1"],"account":{"subscriptionType":"team","apiProvider":"firstParty","email":"test@example.invalid"}}));
    assert_eq!(cmd(&mut a, send("root", Default::default())).lines.len(), 1);
    input(&mut a, json!({"type":"system","subtype":"init"}));
    a
}

fn event(a: &mut ClaudeAdapter, mut data: Value) -> Outbox {
    data["session_id"] = json!(a.external);
    let mut out = Outbox::default();
    a.line(NOW, &encode(data), &mut out);
    out
}

fn fail(a: &mut ClaudeAdapter, message: &str) -> Outbox {
    event(a, json!({"type":"result","subtype":"error","is_error":true,"api_error_status":429,"errors":[message]}))
}

#[test]
fn renewable_failure_matches_provider_turn_and_rechecks_weekly_reset() {
    let mut a = live();
    let rate = json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":1798001000,"unifiedWindows":{"seven_day":{"status":"rejected","resetsAt":1798500000}}}});
    assert!(event(&mut a, rate).events.is_empty());
    let out = fail(&mut a, "usage limit reached");
    let limit = out.events.iter().find_map(|e| if let AgentEvent::UsageLimit(l) = &e.event { Some(l) } else { None }).unwrap();
    assert!(limit.resumable);
    assert_eq!(limit.resets_at_ms, Some(1_798_500_000_000));
    assert!(matches!(&out.events.last().unwrap().event,AgentEvent::TurnEnded{turn,outcome:TurnOutcome::Failed{..}} if turn==&limit.turn));
    assert!(fail(&mut a, "usage limit reached").events.is_empty());
    let mut out = Outbox::default();
    a.usage(NOW, true, &json!({"rate_limits":{"five_hour":{"utilization":0},"seven_day":{"utilization":100,"resets_at":1798600000}}}), "", &mut out);
    let AgentEvent::Quota(view) = &out.account[0] else { panic!() };
    assert_eq!(limit.assess(ProviderKind::Claude, None, view, NOW), LimitState::Waiting(1_798_600_000_000));
    let mut scoped = limit.clone();
    let mut partial = view.clone();
    partial.buckets.iter_mut().find(|b| b.id == "seven_day").unwrap().id = "seven_day_opus".into();
    scoped.remember_windows(ProviderKind::Claude, Some("opus"), &partial);
    let mut normal = Outbox::default();
    a.usage(NOW, true, &json!({"rate_limits":{"five_hour":{"utilization":1},"seven_day":{"utilization":1}}}), "", &mut normal);
    let AgentEvent::Quota(clear) = &normal.account[0] else { panic!() };
    assert_eq!(scoped.assess(ProviderKind::Claude, Some("opus"), clear, NOW), LimitState::Unknown);
}

#[test]
fn exhausted_without_reset_is_unknown_and_warnings_credits_or_retry_are_not_scheduled() {
    for (status, kind, message, expect) in [
        ("allowed_warning", "five_hour", "usage limit reached", false),
        ("rejected", "five_hour", "credits_required", false),
        ("rejected", "seven_day", "overloaded", false),
        ("rejected", "extra_usage", "usage limit reached", false),
        ("rejected", "five_hour", "usage limit reached", true),
    ] {
        let mut a = live();
        event(&mut a, json!({"type":"rate_limit_event","rate_limit_info":{"status":status,"rateLimitType":kind}}));
        let out = fail(&mut a, message);
        assert_eq!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::UsageLimit(l) if l.resets_at_ms.is_none())), expect);
    }
    let mut a = live();
    assert!(!fail(&mut a, "HTTP 429").events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_))));
}

#[test]
fn permission_change_rejects_stale_turn_and_never_resolves_pending_approval() {
    let mut a = live();
    event(&mut a, json!({"type":"control_request","request_id":"pending","request":{"subtype":"can_use_tool","tool_name":"Edit","tool_use_id":"op","input":{"file_path":"demo","old_string":"a","new_string":"b"}}}));
    assert!(!a.approvals.is_empty());
    let change = |id: &str, mode| AgentCommand::ChangePermission { turn: id.into(), mode, request: 12 };
    assert!(cmd(&mut a, change("stale", PermissionMode::Full)).lines.is_empty());
    for (mode, wire) in [(PermissionMode::Full, "bypassPermissions"), (PermissionMode::Ask, "default")] {
        let out = cmd(&mut a, change("t1", mode));
        assert_eq!(out.lines.len(), 1);
        let line = parsed(&out.lines[0]);
        assert_eq!(line["request"], json!({"subtype":"set_permission_mode","mode":wire}));
        assert!(cmd(&mut a, change("t1", mode)).lines.is_empty());
        let response = reply(&mut a, &line["request_id"], json!({"mode":wire}));
        assert!(response.lines.is_empty());
        assert_eq!(a.applied.permissions, mode);
        assert!(!a.approvals.is_empty());
        assert!(matches!(&response.events.last().unwrap().event, AgentEvent::CommandResult { request: 12, rows: Some(_) }));
        assert!(reply(&mut a, &line["request_id"], json!({"mode":wire})).events.is_empty());
    }
    let out = cmd(&mut a, change("t1", PermissionMode::Full));
    let line = parsed(&out.lines[0]);
    let response = reply(&mut a, &line["request_id"], json!({"mode":"default"}));
    assert!(matches!(response.events[0].event, AgentEvent::CommandResult { request: 12, rows: None }));
    assert_eq!(a.applied.permissions, PermissionMode::Ask);
    assert!(!a.approvals.is_empty());
}

#[test]
fn confirmed_slash_does_not_authorize_an_ordinary_continuation() {
    let mut a = live();
    event(&mut a, json!({"type":"result","subtype":"success"}));
    input(&mut a, json!({"type":"system","subtype":"commands_changed","commands":["verify"]}));
    let slash = AgentCommand::ConfirmedSlash { connection: CONNECTION, message: "check".into(), text: "/verify".into(), settings: Default::default() };
    assert_eq!(cmd(&mut a, slash).lines.len(), 1);
    event(&mut a, json!({"type":"system","subtype":"init"}));
    event(&mut a, json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":1798001000}}));
    assert!(!fail(&mut a, "usage limit reached").events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_))));
}
