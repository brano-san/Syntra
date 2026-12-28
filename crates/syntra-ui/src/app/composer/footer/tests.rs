use super::*;

#[test]
fn editor_feedback_context_percentage_matches_remaining_tokens_and_is_localized() {
    let id = SessionId(1);
    let usage = Some(ContextUsage { used_tokens: 757, window_tokens: Some(1000) });
    for (russian, value) in [(true, "24,3%"), (false, "24.3%")] {
        let c = Control::context(id, Lang(russian), usage);
        assert_eq!(c.label, value);
        assert!(c.name.contains(value) && c.help.unwrap().contains(value));
        assert!(matches!(c.icon, Some(Icon::Context(Some(v))) if (v - 0.243).abs() < 0.001));
    }
    assert_eq!(Control::context(id, Lang(false), None).label, "—");
    assert_eq!(Control::context(id, Lang(false), Some(ContextUsage { used_tokens: 1000, window_tokens: Some(1000) })).label, "0%");
}
