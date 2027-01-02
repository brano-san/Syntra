use super::*;

#[test]
fn cold_history_requires_known_capabilities_and_never_activates_or_writes() {
    let query = checked(ZCodeHistory::Messages { id: "ses_cli-1".into(), after: Some("msg_2".into()), limit: 32 }).unwrap();
    let replies = AtomicUsize::new(0);
    let mut sent = vec![];
    let input = concat!(
        r#"{"method":"startup/storageState","params":{}}"#,
        "\n",
        r#"{"id":1,"result":{"historyFirst":true,"sessionLifecycleWorkspace":true,"independentPlanState":true}}"#,
        "\n",
        r#"{"id":2,"result":{"messages":[{"info":{"messageId":"msg_3","system":"private system prompt"},"parts":[{"type":"reasoning","text":"private"},{"type":"text","text":"visible","metadata":{"id":"private"}}]}]}}"#,
        "\n"
    );
    let Reply::Bytes { bytes, .. } = read_only(&mut sent, input.as_bytes(), query.clone(), &replies).unwrap() else { unreachable!() };
    let text = String::from_utf8(bytes.0).unwrap();
    assert!(text.contains("visible") && !text.contains("private"));
    let requests: Vec<Value> = String::from_utf8(sent).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(requests, [json!({"id":1,"method":"runtime/capabilities","params":{}}), json!({"id":2,"method":"session/messages","params":{"sessionId":"ses_cli-1","direction":"forward","afterMessageId":"msg_2","limit":32}})]);
    for invalid in [r#"{"id":1,"result":{"historyFirst":true}}"#, r#"{"id":1,"method":"permission/ask","params":{}}"#, r#"{"id":2,"result":{}}"#, r#"{"id":1,"result""#] {
        let mut sent = vec![];
        assert!(read_only(&mut sent, format!("{invalid}\n").as_bytes(), query.clone(), &replies).is_err());
        assert_eq!(sent.iter().filter(|c| **c == b'\n').count(), 1);
    }
    assert!(checked(ZCodeHistory::Messages { id: "../other".into(), after: None, limit: 10 }).is_err());
}

const READY: &str = "{\"id\":1,\"result\":{\"historyFirst\":true,\"sessionLifecycleWorkspace\":true,\"independentPlanState\":true}}\n";

fn page(id: usize, messages: std::ops::Range<usize>, text: &str) -> String {
    let messages: Vec<_> = messages.map(|n| json!({"info":{"messageId":format!("m{n}")},"parts":[{"type":"text","text":text}]})).collect();
    format!("{}\n", json!({"id":id,"result":{"messages":messages}}))
}

fn batch(output: &str, limit: u16) -> (Value, Vec<Value>) {
    let mut sent = vec![];
    let replies = AtomicUsize::new(0);
    let query = checked(ZCodeHistory::Messages { id: "session".into(), after: None, limit }).unwrap();
    let Reply::Bytes { bytes, total } = read_only(&mut sent, output.as_bytes(), query, &replies).unwrap() else { unreachable!() };
    assert!(total as usize <= RESPONSE);
    let sent: Vec<Value> = String::from_utf8(sent).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(replies.into_inner(), sent.len());
    (serde_json::from_slice(&bytes.0).unwrap(), sent[1..].iter().map(|frame| frame["params"].clone()).collect())
}

#[test]
fn one_process_reads_every_page_of_a_conversation() {
    let output = [READY.to_owned(), page(2, 0..64, "a"), page(3, 64..128, "b"), page(4, 128..150, "c")].concat();
    let (result, asked) = batch(&output, MAX_MESSAGES);
    assert_eq!(result["messages"].as_array().unwrap().len(), 150);
    assert_eq!(result["messages"][149]["info"]["messageId"], "m149");
    assert!(result.get("more").is_none());
    assert_eq!(asked.iter().map(|params| params["afterMessageId"].as_str()).collect::<Vec<_>>(), [None, Some("m63"), Some("m127")]);
    let (result, asked) = batch(&[READY.to_owned(), page(2, 0..64, "a"), page(3, 64..70, "b")].concat(), 70);
    assert_eq!((result["messages"].as_array().unwrap().len(), &result["more"], &asked[1]["limit"]), (70, &json!(true), &json!(6)));
    let query = checked(ZCodeHistory::Messages { id: "session".into(), after: None, limit: MAX_MESSAGES }).unwrap();
    assert!(read_only(vec![], [READY.to_owned(), page(2, 0..65, "a")].concat().as_bytes(), query, &AtomicUsize::new(0)).is_err());
}

#[test]
fn a_batch_stops_before_the_reply_limit_and_says_that_more_follows() {
    let (result, _) = batch(&[READY.to_owned(), page(2, 0..64, &"x".repeat(100_000))].concat(), MAX_MESSAGES);
    assert_eq!(result["messages"].as_array().unwrap().len(), 10);
    assert_eq!(result["more"], true);
}

#[test]
fn an_oversized_page_is_read_again_in_smaller_parts_by_the_same_process() {
    let large = format!("{{\"id\":2,\"result\":{{\"filler\":\"{}\"}}}}\n", "x".repeat(MAX_HISTORY_FRAME));
    let (result, asked) = batch(&[READY.to_owned(), large, page(3, 0..5, "a")].concat(), MAX_MESSAGES);
    assert_eq!(result["messages"].as_array().unwrap().len(), 5);
    assert_eq!(asked.iter().map(|params| params["limit"].as_u64()).collect::<Vec<_>>(), [Some(64), Some(32)]);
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
