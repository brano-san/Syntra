use super::provider_default;

#[test]
fn claude_autocompact_skips_overrides_if_inherited_policy_is_unknown_or_active() {
    let response = |source: &str| serde_json::json!({"type":"control_response","response":{"request_id":"window","subtype":"success","response":{"autocompactSource":source}}}).to_string();
    assert!(provider_default(response("model-default").as_bytes()));
    for source in ["settings", "environment", "managed", "unknown", ""] {
        assert!(!provider_default(response(source).as_bytes()));
    }
    assert!(!provider_default(b"{}\ninvalid"));
}
