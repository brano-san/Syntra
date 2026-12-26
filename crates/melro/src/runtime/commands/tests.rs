use super::*;
#[test]
fn command_lists_require_provider_envelopes_and_current_session() {
    let init = br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{"commands":[{"name":"explain"},{"name":"project:review"},{"name":"wrong\nargs"}]}}}"#;
    assert_eq!(reported(init, "s", true), Some(vec!["explain".into(), "project:review".into()]));
    assert_eq!(reported(init, "s", false), None);
    let list = br#"{"type":"system","session_id":"s","subtype":"init","slash_commands":["help","help"],"terminal_slash_commands":["terminal"]}"#;
    assert_eq!(reported(list, "s", false), Some(vec!["help".into()]));
    assert_eq!(reported(list, "t", false), None);
    assert_eq!(reported(br#"{"type":"assistant","slash_commands":["bad"]}"#, "s", false), None);
}
