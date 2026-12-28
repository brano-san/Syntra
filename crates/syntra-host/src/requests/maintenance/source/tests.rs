#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn respects_claude_stable_floor_and_explicit_disable() {
    let pick = |json| selected(serde_json::from_str(json).unwrap(), "2.1.347");
    assert_eq!(pick("{}"), Some("latest"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.347"}"#), Some("stable"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.350"}"#), None);
    assert_eq!(pick(r#"{"autoUpdatesChannel":"custom"}"#), None);
    assert_eq!(pick(r#"{"env":{"DISABLE_UPDATES":"1"}}"#), None);
}
