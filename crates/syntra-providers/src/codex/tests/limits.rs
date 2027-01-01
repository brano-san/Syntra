use super::*;
use syntra_core::quota::LimitState;

const NOW: i64 = 1_798_000_000_000;

fn send_event(a: &mut CodexAdapter, data: Value) -> Outbox {
    let mut out = Outbox::default();
    a.line(NOW, &serde_json::to_vec(&data).unwrap(), &mut out);
    out
}

fn live(account: &str, restriction: Value) -> CodexAdapter {
    let (mut a, _) = ready();
    send_event(&mut a, json!({"id":3,"result":{"account":{"type":account,"planType":"pro","email":"lab@example.invalid"}}}));
    send_event(
        &mut a,
        json!({"id":4,"result":{"accountId":"owner","rateLimitsByLimitId":{
            "codex":{"primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":1798001000}},
            "model-meter":{"normalModelSlug":"m","rateLimitReachedType":restriction,"primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":1798001500},"secondary":{"usedPercent":100,"windowDurationMins":10080,"resetsAt":1798500000}}
        }}}),
    );
    send_event(&mut a, turn("main", "active", "inProgress"));
    a
}

fn fail(a: &mut CodexAdapter, code: &str) -> Outbox {
    let mut data = turn("main", "active", "failed");
    data["params"]["turn"]["error"] = json!({"codexErrorInfo":code,"message":"HTTP 429"});
    send_event(a, data)
}

#[test]
fn usage_limit_only_applies_to_the_foreground_chatgpt_model_and_all_blocking_windows() {
    let mut a = live("chatgpt", json!("rate_limit_reached"));
    let out = fail(&mut a, "usageLimitExceeded");
    let limit = out.events.iter().find_map(|e| if let AgentEvent::UsageLimit(l) = &e.event { Some(l) } else { None }).unwrap();
    assert!(matches!(&out.events.last().unwrap().event,AgentEvent::TurnEnded{turn,outcome:TurnOutcome::Failed{..}} if turn==&limit.turn));
    assert_eq!(limit.account.as_deref(), Some("owner"));
    assert_eq!(limit.limit_id, "model-meter");
    assert_eq!(limit.resets_at_ms, Some(1_798_500_000_000));
    assert!(limit.resumable);
    assert!(!fail(&mut a, "usageLimitExceeded").events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_))));
    let mut report = Outbox::default();
    a.limits(NOW, &json!({"accountId":"owner","rateLimits":{"limitId":"model-meter","primary":{"windowDurationMins":300,"usedPercent":10},"secondary":{"windowDurationMins":10080,"usedPercent":10}}}), &mut report);
    let AgentEvent::Quota(view) = &mut report.account[0] else { panic!() };
    let assess = |view: &QuotaObservation| limit.assess(ProviderKind::Codex, Some("m"), view, NOW);
    assert_eq!(assess(view), LimitState::Available);
    view.buckets.pop();
    assert_eq!(assess(view), LimitState::Unknown);
    view.account = Some("other".into());
    assert_eq!(assess(view), LimitState::Unsafe);
    view.account = Some("owner".into());
    for provider in ProviderKind::all_providers().filter(|p| p.uses_acp()) {
        assert_eq!(limit.assess(provider, None, view, NOW), LimitState::Unsafe);
    }
}

#[test]
fn credit_billing_auth_and_server_retry_are_not_renewable_interruption_events() {
    for code in ["rateLimitExceeded", "apiKeySpendLimitExceeded", "serverOverloaded", "sessionBudgetExceeded", "projectSpendLimitExceeded", "organizationSpendLimitExceeded", "unauthorized"] {
        let mut a = live("chatgpt", Value::Null);
        assert!(!fail(&mut a, code).events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_))));
    }
    for (account, reason) in [("apiKey", Value::Null), ("chatgpt", json!("workspace_member_credits_depleted"))] {
        let mut a = live(account, reason);
        assert!(!fail(&mut a, "usageLimitExceeded").events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_))));
    }
    let mut a = live("chatgpt", Value::Null);
    let retry = send_event(&mut a, json!({"method":"error","params":{"threadId":"main","turnId":"active","willRetry":true,"error":{"codexErrorInfo":"usageLimitExceeded"}}}));
    assert!(!retry.events.iter().any(|e| matches!(e.event, AgentEvent::UsageLimit(_) | AgentEvent::TurnEnded { .. })));
}

#[test]
fn failed_identity_refresh_cannot_authorize_a_continuation_from_cached_data() {
    for limits_first in [true, false] {
        let mut a = live("chatgpt", Value::Null);
        assert!(a.continuation_account().is_some());
        a.read_account(NOW, &mut Outbox::default());
        let limits = json!({"id":7,"result":{"accountId":"owner","rateLimits":{"limitId":"codex","primary":{"windowDurationMins":300,"usedPercent":10}}}});
        let error = json!({"id":6,"error":{"code":-1,"message":"offline"}});
        for response in if limits_first { [limits, error] } else { [error, limits] } {
            send_event(&mut a, response);
            assert!(a.continuation_account().is_none());
        }
        assert!(!a.pending.values().any(|p| matches!(p, Pending::Account | Pending::Limits(_))));
        assert!(a.account_tag().is_some());
    }
}

#[test]
fn an_abandoned_refresh_is_replaced_and_its_late_limits_are_ignored() {
    let mut a = live("chatgpt", Value::Null);
    let mut out = Outbox::default();
    a.refresh_account(NOW, &mut out);
    a.refresh_account(NOW + 1, &mut out);
    assert_eq!(out.lines.len(), 2);
    a.abandon_refresh();
    let limits = |id: i64| json!({"id":id,"result":{"accountId":"owner","rateLimits":{"limitId":"codex","primary":{"windowDurationMins":300,"usedPercent":10}}}});
    assert!(send_event(&mut a, limits(7)).account.is_empty());
    assert!(a.account_unconfirmed() && a.continuation_account().is_none());
    a.refresh_account(NOW - 5000, &mut out);
    assert_eq!(out.lines.len(), 4);
    let account = |id: i64| json!({"id":id,"result":{"account":{"type":"chatgpt","planType":"pro","email":"lab@example.invalid"}}});
    assert!(send_event(&mut a, account(6)).account.is_empty());
    assert!(a.account_unconfirmed());
    send_event(&mut a, account(8));
    let fresh = send_event(&mut a, limits(9));
    assert!(matches!(fresh.account.as_slice(), [AgentEvent::Quota(q)] if q.coverage == QuotaCoverage::Full { asked_ms: NOW - 5000 }));
    assert!(!a.account_unconfirmed() && a.continuation_account().is_some());
}
