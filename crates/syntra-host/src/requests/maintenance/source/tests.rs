#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn antigravity_uses_only_an_official_single_version_manifest() {
    let mut manifest = serde_json::json!({"version":"1.6.7", "url":"https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.7-test/windows-x64/cli_windows_x64.exe", "sha512":"a".repeat(128)});
    assert_eq!(agy_release(&serde_json::to_vec(&manifest).unwrap()).as_deref(), Some("1.6.7"));
    for (key, value) in [("version", "1.6.7\nother"), ("url", "https://example.invalid/agy"), ("sha512", "invalid")] {
        let previous = manifest[key].take();
        manifest[key] = value.into();
        assert!(agy_release(&serde_json::to_vec(&manifest).unwrap()).is_none());
        manifest[key] = previous;
    }
}

#[test]
fn respects_claude_stable_floor_and_explicit_disable() {
    let pick = |json| selected(serde_json::from_str(json).unwrap(), "2.1.347");
    assert_eq!(pick("{}"), Some("latest"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.347"}"#), Some("stable"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.350"}"#), None);
    assert_eq!(pick(r#"{"autoUpdatesChannel":"custom"}"#), None);
    assert_eq!(pick(r#"{"env":{"DISABLE_UPDATES":"1"}}"#), None);
}
