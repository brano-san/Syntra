#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;

#[test]
fn acp_usage_identifies_windows_and_unix_launchers() {
    for line in ["Usage: agy.exe acp [flags]", "Usage: agy acp [flags]", "Usage: agy acp"] {
        assert!(acp_usage(line));
    }
    for line in ["Usage: agy.exe acp-other", "Usage: agy login", "Usage: other acp", "Usage: agy.exe.cmd acp"] {
        assert!(!acp_usage(line));
    }
}

fn sample() -> serde_json::Value {
    let gemini = json!({"id":"gemini-5h","name":"Five Hour Limit","window":"5h","remaining_fraction":0.375,"reset_time":"2027-01-01T00:00:00Z"});
    let third_party = json!({"id":"3p-weekly","name":"Weekly Limit","window":"weekly","remaining_amount":0,"reset_time":"1970-01-01T00:00:00Z"});
    json!({"status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[gemini]}, {"name":"Claude and GPT","buckets":[third_party]}]}}})
}

#[test]
fn antigravity_quota_preserves_groups_counts_and_exact_utc_reset() {
    let mut json = sample();
    let (buckets, blocked) = usage(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(!blocked);
    assert_eq!(buckets.len(), 2);
    assert_eq!(buckets[0].used_percent, Some(62.5));
    assert_eq!(buckets[0].resets_at_ms, Some(1798761600000));
    assert_eq!(buckets[1].status, BucketStatus::Remaining(0));
    assert_eq!(buckets[1].used_percent, None);
    assert_eq!(buckets[1].resets_at_ms, None);
    assert_eq!(buckets[1].name.as_deref(), Some("Claude and GPT"));
    json["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] = 0.into();
    assert!(usage(&serde_json::to_vec(&json).unwrap()).unwrap().1);
}

#[test]
fn antigravity_unknown_missing_or_malformed_usage_never_invents_a_quota_or_reset() {
    let read = |json: &serde_json::Value| usage(&serde_json::to_vec(json).unwrap()).unwrap();
    for (field, value) in [("remaining_fraction", json!(1.1)), ("remaining_fraction", json!(null)), ("remaining_amount", json!(0))] {
        let mut json = sample();
        json["command"]["data"]["groups"][0]["buckets"][0][field] = value;
        let (buckets, blocked) = read(&json);
        assert!(!blocked);
        assert_eq!(buckets.len(), 2);
        assert_eq!((buckets[0].used_percent, buckets[0].status), (None, BucketStatus::Normal));
        assert_eq!(buckets[1].status, BucketStatus::Remaining(0));
    }
    for (field, value) in [("id", json!("https://example.invalid")), ("window", json!(5)), ("remaining_fraction", json!("full"))] {
        let mut json = sample();
        json["command"]["data"]["groups"][0]["buckets"][0][field] = value;
        let (buckets, blocked) = read(&json);
        assert!(!blocked);
        assert_eq!(buckets.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["3p-weekly"]);
    }
    let mut json = sample();
    json["command"]["data"]["groups"][0]["buckets"][0]["name"] = json!("https://example.invalid");
    assert_eq!(read(&json).0[0].name.as_deref(), Some("Gemini Models"));
    json["command"]["data"]["groups"][0] = json!("unexpected");
    assert_eq!((read(&json).0.len(), read(&json).1), (1, false));
    let mut json = sample();
    json["command"]["data"]["groups"][0]["buckets"][0]["reset_time"] = json!("2027-02-29T00:00:00Z");
    assert_eq!(usage(&serde_json::to_vec(&json).unwrap()).unwrap().0[0].resets_at_ms, None);
    json["status"] = json!("ERROR");
    assert!(usage(&serde_json::to_vec(&json).unwrap()).is_none());
}

#[test]
fn antigravity_incomplete_bucket_keeps_the_others_and_stays_unknown() {
    let mut json = sample();
    let bucket = json["command"]["data"]["groups"][1]["buckets"][0].as_object_mut().unwrap();
    bucket.remove("remaining_amount");
    bucket.remove("id");
    let (buckets, blocked) = usage(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(!blocked);
    assert_eq!(buckets.len(), 2);
    assert_eq!(buckets[0].used_percent, Some(62.5));
    assert_eq!(buckets[1].id, "Claude and GPT/Weekly Limit/weekly");
    assert_eq!((buckets[1].used_percent, buckets[1].status), (None, BucketStatus::Normal));
    json["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] = 0.into();
    assert!(!usage(&serde_json::to_vec(&json).unwrap()).unwrap().1);
}

#[test]
fn antigravity_account_tag_matches_the_tags_already_saved_with_chats() {
    for (user, saved) in [("test@example.invalid", "agy:40bf5cfdc452cb94"), ("A@b", "agy:6e6288b9a7c09897"), ("someone.longer@example.invalid", "agy:a8b5d0a4cd865cff")] {
        assert_eq!(account(&format!("Signed in as {user} (Google OAuth).")).as_deref(), Some(saved));
    }
}

#[test]
fn antigravity_account_status_is_local_opaque_and_does_not_accept_unstructured_output() {
    let tag = account("Signed in as test@example.invalid (Google OAuth).").unwrap();
    assert!(!tag.contains("test"));
    assert_eq!(Some(tag.clone()), account("Signed in as Test@example.invalid (Google OAuth)."));
    assert_ne!(Some(tag), account("Signed in as other@example.invalid (Google OAuth)."));
    for line in ["Signed in.", "Signed in as user (Google OAuth).", "Note: Signed in as test@example.invalid (Google OAuth).", "Signed in as https://example.invalid/?p=a@b (Google OAuth)."] {
        assert_eq!(account(line), None);
    }
    for (line, state) in [
        ("not signed in", Health::SignedOut),
        ("token expired", Health::Expired),
        ("connection refused", Health::Offline),
        ("quota exceeded", Health::QuotaExhausted),
        ("not eligible for Antigravity", Health::AccessDenied),
        ("Error: Your account is not eligible for this service.", Health::AccessDenied),
    ] {
        assert_eq!(login(&Capture { code: Some(1), output: vec![], error: line.as_bytes().into() }), (state, None));
    }
}

#[test]
fn antigravity_catalog_keeps_only_valid_unique_cli_rows() {
    let data = b"Available models\nfoo\tbar\ngemini-1\tGemini 1 (High)\ngemini-1\tGemini 1 (High)\nhttps://invalid/\n";
    let catalog = models(data);
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].id, "gemini-1");
    assert_eq!(catalog[0].label, "Gemini 1 (High)");
    assert!(!catalog[0].is_default);
}
