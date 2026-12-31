use super::*;

#[test]
fn keep_public_settings_and_explanations_without_revealing_file_names_or_auth_data() {
    for s in
        [r"Could not load rules from C:\Example User\Documents\internal.md", "Could not load rules from /fixture/internal.md", "Could not load rules. Authorization: Bearer synthetic-value", "Could not load rules. Open https://example.invalid/?access=synthetic-value"]
    {
        let detail = readable(s).unwrap_or_default();
        assert!(detail.starts_with("Could not load rules"));
        assert!(!detail.contains("User") && !detail.contains("internal") && !detail.contains("synthetic-value"));
    }
    for text in ["Your verification code is 123456", "Password: example", "Authorization: Bearer synthetic-value", "Raw \u{1e}injection\u{1f}text\u{1e}", "Unknown field `synthetic_value` in settings"] {
        assert!(readable(text).is_none());
    }
    assert!(readable("Use `approval_policy` instead.").is_some());
    assert!(readable(&"example ".repeat(600)).is_none());
}

#[test]
fn retry_explains_timing_without_telling_the_user_to_send_a_second_request() {
    let event = retry("Claude Code", Some(529), Some("overloaded_error"), Some(2), Some(3000));
    assert!(matches!(event, AgentEvent::Notice { .. }));
    let AgentEvent::Notice { text, detail, .. } = event else { return };
    assert!(text.contains("HTTP 529"));
    let detail = syntra_core::phrase::pick(detail.as_deref().unwrap_or_default(), true);
    assert_eq!(detail, "Попытка 2 · Задержка 3 с");
    assert!(matches!(retry("OpenCode",None,Some("connection reset"),None,None),AgentEvent::Notice{ text, detail:Some(detail), .. } if text.contains("прервано") && detail.contains("прокси")));
    assert!(explanation("Network access enabled").is_none());
    assert!(explanation("Context window has changed").is_none());
}
