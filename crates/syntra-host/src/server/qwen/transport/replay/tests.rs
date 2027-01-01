#![allow(clippy::unwrap_used)]
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[test]
fn cursor_is_bound_to_session_workspace_and_daemon_generation() {
    let mut op: Opening = serde_json::from_value(json!({"probe":false,"resume":"session","cursor":{"generation":"a","workspace":"w","external":"session","epoch":"one","id":"opaque/1=="}})).unwrap();
    assert_eq!(op.checkpoint("a", "w").unwrap().unwrap().id, "opaque/1==");
    assert!(op.checkpoint("b", "w").unwrap().is_none());
    assert!(op.checkpoint("a", "other").is_err());
    op.cursor.as_mut().unwrap().id = "bad\r\nX-Other: yes".into();
    assert!(op.checkpoint("a", "w").unwrap().is_none());
    op.resume = Some("other".into());
    assert!(op.checkpoint("a", "w").is_err());
}

fn chat(turn: &str, text: &str, answer: &str) -> [Value; 2] {
    [
        json!({"type":"session_update","data":{"sessionUpdate":"user_message_chunk","_meta":{"promptId":turn,"qwenTranscript":{"segmentId":format!("{turn}:u")}},"content":{"type":"text","text":text}}}),
        json!({"type":"session_update","data":{"sessionUpdate":"agent_message_chunk","_meta":{"qwenTranscript":{"segmentId":format!("{turn}:a"),"branchRecordId":format!("record-{turn}")}},"content":{"type":"text","text":answer}}}),
    ]
}

#[test]
fn legacy_acp_accepts_empty_lifecycle_messages_but_rejects_unidentifiable_or_conflicting_text() {
    let [user, answer] = chat("one", "question", "answer");
    let timing = json!({"type":"session_update","data":{"sessionUpdate":"agent_message_chunk","_meta":{"timing":{}},"content":{"type":"text","text":""}}});
    let mut page = json!({"events":[user,timing,answer,answer]});
    let pair = ["question".to_owned(), "answer".to_owned()];
    assert!(verify(&page, Some(&pair)).is_ok());
    page["events"][1]["data"]["content"]["text"] = json!("unidentified");
    assert!(verify(&page, Some(&pair)).is_err());
    page["events"][1] = timing;
    page["events"][3]["data"]["content"]["text"] = json!("different");
    assert!(verify(&page, Some(&pair)).is_err());
    assert!(branch_record(&page, "one").is_err());
}

#[test]
fn branch_selects_the_final_answer_after_resources_and_mid_turn_input() {
    let [mut user, interim] = chat("one", "question", "progress");
    user["data"]["_meta"]["qwenTranscript"]["sourceRecordIds"] = json!(["source"]);
    let mut resource = user.clone();
    resource["data"]["_meta"]["qwenTranscript"]["segmentId"] = json!("one:file");
    resource["data"]["content"] = json!({"type":"resource_link","uri":"file:///sample"});
    let injected = json!({"type":"session_update","data":{"sessionUpdate":"user_message_chunk","_meta":{"source":"mid_turn_message_injected","qwenDiscreteMessage":true,"qwenTranscript":{"segmentId":"mid"}},"content":{"type":"text","text":"choice"}}});
    let [_, answer] = chat("final", "unused", "done");
    let [other, end] = chat("two", "other", "different");
    let mut page = json!({"events":[user,resource,interim,injected,answer,other,end]});
    assert_eq!(branch_record(&page, "one").unwrap(), "record-final");
    page["events"][5]["data"]["_meta"]["promptId"] = json!("one");
    assert!(branch_record(&page, "one").is_err());
    page["events"][5] = other;
    page["events"][1]["data"]["_meta"]["qwenTranscript"]["sourceRecordIds"] = json!(["different"]);
    assert!(branch_record(&page, "one").is_err());
}

#[test]
fn multiple_pages_keep_order_and_select_the_exact_legacy_tail_and_branch_record() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Endpoint { port: server.local_addr().unwrap().port(), generation: "g".into(), token: "local-fixture".into() };
    let worker = std::thread::spawn(move || {
        let first = chat("one", "q1", "a1");
        let last = chat("two", "q2", "a2");
        for (cursor, page) in [
            ("", json!({"v":1,"sessionId":"s","events":first,"nextCursor":"abc/+?=","hasMore":true})),
            ("&cursor=abc%2F%2B%3F%3D", json!({"v":1,"sessionId":"s","events":[first[1],last[0],last[1]],"hasMore":false})),
            ("", json!({"v":1,"sessionId":"other","events":last,"hasMore":false})),
            ("", json!({"v":1,"sessionId":"s","events":last,"hasMore":false,"partial":true})),
        ] {
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut request).unwrap(), 0);
            }
            assert!(request.starts_with(&format!("GET /workspaces/w/session/s/transcript?limit=32{cursor} ")));
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.to_string().len()).unwrap();
        }
    });
    let (_tx, rx) = bounded(1);
    let mut http = Http::new(&endpoint, rx).unwrap();
    http.workspace = "w".into();
    http.features = vec!["workspace_persisted_transcript".into(), "session_transcript_pagination".into()];
    let transcript = http.transcript("s").unwrap();
    assert_eq!(branch_record(&transcript, "one").unwrap(), "record-one");
    assert!(branch_record(&transcript, "absent").is_err());
    assert!(verify(&transcript, Some(&["q2".into(), "a2".into()])).is_ok());
    for pair in [["q1", "a1"], ["q2", "other"], ["other", "a2"]] {
        assert!(verify(&transcript, Some(&pair.map(String::from))).is_err());
    }
    assert!(http.transcript("s").is_err());
    assert!(http.transcript("s").is_err());
    worker.join().unwrap();
}

fn fixture(replies: Vec<(u16, String)>) -> (Http, Sender<()>, std::thread::JoinHandle<()>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Endpoint { port: server.local_addr().unwrap().port(), generation: "g".into(), token: "local-fixture".into() };
    let worker = std::thread::spawn(move || {
        for (status, body) in replies {
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut request).unwrap(), 0);
            }
            write!(socket, "HTTP/1.1 {status} Result\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let (keep, stop) = bounded(1);
    let mut http = Http::new(&endpoint, stop).unwrap();
    http.workspace = "w".into();
    http.session = "s".into();
    http.features = vec!["workspace_persisted_transcript".into(), "session_transcript_pagination".into()];
    (http, keep, worker)
}

fn long_history() -> Vec<(u16, String)> {
    (0..4)
        .map(|n| {
            let mut events = chat(&format!("t{n}"), &format!("q{n}"), &format!("a{n}")).to_vec();
            events.insert(1, json!({"type":"session_update","data":{"sessionUpdate":"tool_call_update","output":"x".repeat(5 << 20)}}));
            (200, json!({"v":1,"sessionId":"s","events":events,"nextCursor":format!("c{n}"),"hasMore":n < 3}).to_string())
        })
        .collect()
}

#[test]
fn long_history_keeps_a_bounded_recent_window_for_resume_and_sync() {
    let (http, _keep, worker) = fixture(long_history());
    let recent = http.recent("s").unwrap();
    worker.join().unwrap();
    assert!(serde_json::to_vec(&recent).unwrap().len() <= MAX_BODY);
    assert_eq!(recent["events"].as_array().unwrap().len(), 6);
    assert!(verify(&recent, Some(&["q3".into(), "a3".into()])).is_ok());
    assert!(verify(&recent, Some(&["q0".into(), "a0".into()])).is_err());
    let (http, _keep, worker) = fixture(long_history().into_iter().take(3).collect());
    assert_eq!(http.transcript("s").unwrap_err(), "history_limit");
    worker.join().unwrap();
    let page = |cursor: &str| (200, json!({"v":1,"sessionId":"s","events":chat("t", "q", "a"),"nextCursor":cursor,"hasMore":true}).to_string());
    let (http, _keep, worker) = fixture(vec![page("a"), page("a")]);
    assert_eq!(http.recent("s").unwrap_err(), INVALID);
    worker.join().unwrap();
}

#[test]
fn unavailable_transcript_does_not_fail_a_sync_but_a_foreign_one_does() {
    let snapshot = || vec![(200, r#"{"sessionId":"s","hasActivePrompt":true,"pendingInteractions":[]}"#.to_owned()), (200, r#"{"tasks":[]}"#.to_owned()), (200, r#"{"pendingPrompts":[]}"#.to_owned())];
    for status in [429, 500, 503] {
        let (http, _keep, worker) = fixture(snapshot().into_iter().chain([(status, "{}".to_owned())]).collect());
        let frame = http.sync().unwrap();
        worker.join().unwrap();
        assert_eq!(frame["transcript"], json!({"sessionId":"s","events":[]}));
        assert_eq!(frame["status"]["hasActivePrompt"], true);
    }
    let foreign = json!({"v":1,"sessionId":"other","events":[],"hasMore":false}).to_string();
    let (http, _keep, worker) = fixture(snapshot().into_iter().chain([(200, foreign)]).collect());
    assert_eq!(http.sync().unwrap_err(), INVALID);
    worker.join().unwrap();
}
