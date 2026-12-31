use super::*;

const FEATURE: &str = "Under-development features enabled: default_mode_request_user_input. Under-development features are incomplete and may behave unpredictably.";

#[test]
fn only_the_integration_notice_is_silent() {
    let (mut a, mut o) = ready();
    a.supports_177 = true;
    for path in [r"C:\Fixture\.codex\config.toml", "/fixture/.codex/config.toml"] {
        let message = format!("{FEATURE} To suppress this warning, set `suppress_unstable_features_warning = true` in {path}.");
        for thread in ["main", "worker"] {
            feed(&mut a, &mut o, json!({"method":"warning","params":{"threadId":thread,"message":message}}));
        }
    }
    feed(&mut a, &mut o, json!({"method":"warning","params":{"message":FEATURE}}));
    assert!(o.events.is_empty() && o.account.is_empty() && o.lines.is_empty() && a.buffered.is_empty());
    for (enabled, method, params) in [
        (false, "warning", json!({"message":FEATURE})),
        (true, "warning", json!({"message":FEATURE.replace("user_input.", "user_input, another_feature.")})),
        (true, "warning", json!({"message":FEATURE,"details":"The selected file was skipped."})),
        (true, "warning", json!({"threadId":"main","turnId":"t","message":FEATURE})),
        (true, "guardianWarning", json!({"message":FEATURE})),
        (true, "configWarning", json!({"message":FEATURE})),
        (true, "warning", json!({"message":format!("{FEATURE} Check the permissions.")})),
    ] {
        let (mut a, mut o) = ready();
        a.supports_177 = enabled;
        feed(&mut a, &mut o, json!({"method":method,"params":params}));
        assert!(matches!(&o.events[..], [crate::Routed { event: AgentEvent::Notice { severity: Severity::Warning, .. }, .. }]));
    }
}

#[test]
fn cli_deprecations_are_scoped_but_request_and_safety_warnings_stay_in_chat() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"deprecationNotice","params":{"summary":"Old option is deprecated.","details":"Choose the new option. File: /example/config.toml"}}));
    assert_eq!(o.codex_deprecations, [("Old option is deprecated.".to_owned(), Some("Choose the new option.".to_owned()))]);
    assert!(o.events.is_empty());
    feed(&mut a, &mut o, json!({"method":"deprecationNotice","params":{"threadId":"main","turnId":"t","summary":"This operation is deprecated."}}));
    feed(&mut a, &mut o, json!({"method":"guardianWarning","params":{"threadId":"main","message":"Review the action before continuing."}}));
    feed(&mut a, &mut o, json!({"method":"deprecationNotice","params":{"summary":"This request was flagged for possible cybersecurity risk."}}));
    assert_eq!(o.events.len(), 3);
    assert_eq!(o.codex_deprecations.len(), 1);
}

#[test]
fn repeated_warnings_are_combined_only_within_the_same_turn() {
    let (mut a, mut o) = ready();
    let first = json!({"method":"warning","params":{"threadId":"main","message":"Missing project instructions. File: /fixture/instructions.md","details":"Check the project folder. Token: synthetic-value"}});
    let other = json!({"method":"warning","params":{"message":"Another warning."}});
    for _ in 0..2 {
        feed(&mut a, &mut o, first.clone());
        feed(&mut a, &mut o, other.clone());
    }
    assert_eq!(o.events.len(), 2);
    assert!(matches!(&o.events[0].event, AgentEvent::Notice { text, detail: Some(detail), .. } if text == "Missing project instructions." && detail == "Check the project folder."));
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    o.events.clear();
    feed(&mut a, &mut o, first);
    assert_eq!(o.events.len(), 1);
    for raw in ["Authorization: Bearer synthetic-value", "Private value: synthetic-value", "OTP: 000000", "Credential: test", "Invalid\u{1e}text. More details.", "Path /fixture/config.toml. More details."] {
        assert!(crate::diagnostic::warnings::warning_prefix(raw).is_none());
    }
}

#[test]
fn config_location_uses_one_based_positions_and_never_the_directory() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, json!({"method":"configWarning","params":{"summary":"Invalid value for `model_reasoning_effort`.","details":"Choose a supported effort level.","path":r"C:\fixture\config.toml","range":{"start":{"line":18,"column":3}}}}));
    assert!(
        matches!(&o.events[0].event,AgentEvent::Notice{text,detail:Some(detail),..} if text.contains("строка") && text.contains("18") && text.contains("столбец") && text.contains("config.toml") && text.contains("model_reasoning_effort") && detail.contains("Choose"))
    );
    feed(&mut a, &mut o, json!({"method":"windows/worldWritableWarning","params":{"samplePaths":["/fixture/a","/fixture/b"],"extraCount":5,"failedScan":false}}));
    assert!(matches!(&o.events[1].event,AgentEvent::Notice{severity:Severity::Warning,text,..} if text.contains("Windows") && text.contains('7')));
    assert!(!format!("{o:?}").contains("fixture"));
}

#[test]
fn retry_does_not_invent_network_problems_for_http_responses() {
    let (mut a, mut o) = ready();
    feed(&mut a, &mut o, turn("main", "t", "inProgress"));
    feed(&mut a, &mut o, json!({"method":"error","params":{"threadId":"main","turnId":"t","willRetry":true,"error":{"message":"Too many requests","codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":429}}}}}));
    assert!(o.events.iter().any(|e| matches!(&e.event,AgentEvent::Notice{text,..} if text.contains("HTTP 429") && text.contains("частота") && !text.contains("lost"))));
    assert!(o.retrying);
}
