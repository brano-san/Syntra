use super::*;

#[test]
fn cold_history_requires_known_capabilities_and_never_activates_or_writes() {
    let query = request(ZCodeHistory::Messages { id: "ses_cli-1".into(), after: Some("msg_2".into()), limit: 32 }).unwrap();
    let mut sent = vec![];
    let input = concat!(
        r#"{"method":"startup/storageState","params":{}}"#,
        "\n",
        r#"{"id":1,"result":{"historyFirst":true,"sessionLifecycleWorkspace":true,"independentPlanState":true}}"#,
        "\n",
        r#"{"id":2,"result":{"messages":[{"info":{"system":"private system prompt"},"parts":[{"type":"reasoning","text":"private"},{"type":"text","text":"visible","metadata":{"id":"private"}}]}]}}"#,
        "\n"
    );
    let Reply::Bytes { bytes, .. } = read_only(&mut sent, input.as_bytes(), &query).unwrap() else { unreachable!() };
    let text = String::from_utf8(bytes.0).unwrap();
    assert!(text.contains("visible") && !text.contains("private"));
    let requests: Vec<Value> = String::from_utf8(sent).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(requests, [json!({"id":1,"method":"runtime/capabilities","params":{}}), json!({"id":2,"method":"session/messages","params":{"sessionId":"ses_cli-1","direction":"forward","afterMessageId":"msg_2","limit":32}})]);
    for invalid in [r#"{"id":1,"result":{"historyFirst":true}}"#, r#"{"id":1,"method":"permission/ask","params":{}}"#, r#"{"id":2,"result":{}}"#, r#"{"id":1,"result""#] {
        let mut sent = vec![];
        assert!(read_only(&mut sent, format!("{invalid}\n").as_bytes(), &query).is_err());
        assert_eq!(sent.iter().filter(|c| **c == b'\n').count(), 1);
    }
    assert!(request(ZCodeHistory::Messages { id: "../other".into(), after: None, limit: 10 }).is_err());
}

#[test]
#[ignore = "requires an isolated ZCode profile and compatible app-server"]
fn packaged_zcode_reads_cold_listing_and_exits() {
    let path = std::env::var("ZCODE_DATA_BASE_DIR").unwrap();
    assert!(Path::new(&path).canonicalize().unwrap().starts_with(std::env::temp_dir().canonicalize().unwrap()));
    let Reply::Bytes { bytes, .. } = history(None, ZCodeHistory::List { id: None }, &AtomicBool::new(false)).unwrap() else { unreachable!() };
    let result: Value = serde_json::from_slice(&bytes.0).unwrap();
    assert!(result["sessions"].is_array());
}
