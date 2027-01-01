#![allow(clippy::unwrap_used)]
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[test]
fn qwen_history_routes_only_trusted_workspace_reads_and_encodes_opaque_cursors() {
    use crate::proto::QwenPage;
    let caps = json!({"v":1,"features":["session_turn_navigation","session_transcript_pagination","workspace_persisted_transcript"],"workspaces":[
        {"id":"ws","cwd":"/work","trusted":true,"workspaceGeneration":"epoch"},
        {"id":"other","cwd":"/other","trusted":true,"workspaceGeneration":"epoch"},
        {"id":"unsafe","cwd":"/work","trusted":false,"workspaceGeneration":"epoch"},
        {"id":"remote","cwd":"/work","trusted":true,"ssh":{},"workspaceGeneration":"epoch"}
    ]});
    let scopes = history::scopes(&caps, "generation", &["/work".into()]);
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].generation, "generation/epoch");
    let query = QwenPage::Transcript { id: "session".into(), cursor: Some("a+b&c=/".into()) };
    assert_eq!(history::route("ws", &query).unwrap(), "/workspaces/ws/session/session/transcript?limit=32&cursor=a%2Bb%26c%3D%2F");
    assert!(history::route("ws/../x", &query).is_err());
    assert!(history::route("ws", &QwenPage::Turns { id: "session".into(), snapshot: None, start: 1 }).is_err());
    assert!(history::route("ws", &QwenPage::Transcript { id: "../prompt".into(), cursor: None }).is_err());
}

#[test]
fn routes_reject_path_injection_and_unrelated_mutations() {
    for path in ["/permission/../cancel", "//prompt", "/prompt?x", "/permission/%2f", "/workspaces", "/model/", "/permission/", "/permission/a\nb", "/cancel#x"] {
        assert!(!allowed(&Method::Post, path));
    }
    assert!(allowed(&Method::Post, "/permission/r-001"));
    assert!(!allowed(&Method::Get, "/cancel"));
    assert!(!allowed(&Method::Post, "/cancel"));
    assert!(allowed(&Method::Delete, "/pending-prompts/prompt"));
    assert!(!allowed(&Method::Delete, "/pending-prompts/.."));
    assert!(!allowed(&Method::Delete, "/tasks/other"));
}

#[test]
fn authenticated_stream_precedes_prompt_and_recovers_with_opaque_cursor_once() {
    exercise_stream(false, false);
    exercise_stream(true, false);
    exercise_stream(false, true);
}

fn stream_task_hint(stream: &mut std::net::TcpStream) {
    stream.write_all(b"event: sub_session_task_changed\ndata: {\"type\":\"sub_session_task_changed\",\"data\":{\"sessionId\":\"another\"}}\n\n").unwrap();
}

fn exercise_stream(eviction: bool, gap: bool) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Endpoint { port: server.local_addr().unwrap().port(), generation: "g".into(), token: "local-fixture".into() };
    let worker = std::thread::spawn(move || {
        let mut events = None;
        let routes = [
            ("GET /health", 401, "{}"),
            ("GET /health", 200, r#"{"status":"ok"}"#),
            (
                "GET /capabilities",
                200,
                r#"{"v":1,"features":["session_scope_override","session_create","session_prompt","non_blocking_prompt","caller_prompt_id","session_status","session_cancel","session_permission_vote","session_events","client_identity"],"workspaces":[{"cwd":"/work","id":"w1","trusted":true}]}"#,
            ),
            ("POST /session", 200, r#"{"sessionId":"chat","workspaceCwd":"/work","attached":false,"clientId":"client_a"}"#),
            ("GET /session/chat/status", 200, r#"{"sessionId":"chat","workspaceCwd":"/work","hasActivePrompt":false,"pendingPromptCount":0}"#),
            ("GET /session/chat/context", 200, r#"{"sessionId":"chat","state":{}}"#),
            ("GET /session/chat/events", 200, ""),
            ("POST /session/chat/prompt", 202, r#"{"promptId":"p"}"#),
            ("GET /session/chat/events", 200, ""),
        ];
        let snapshot = [
            ("GET /session/chat/status", 200, r#"{"sessionId":"chat","pendingInteractions":[]}"#),
            ("GET /session/chat/tasks", 200, r#"{"tasks":[]}"#),
            ("GET /session/chat/pending-prompts", 200, r#"{"pendingPrompts":[]}"#),
            ("GET /session/chat/transcript", 200, r#"{"sessionId":"chat","events":[]}"#),
        ];
        for (i, (path, status, body)) in routes.into_iter().chain(snapshot.into_iter().filter(|_| eviction || gap)).enumerate() {
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut headers).unwrap(), 0)
            }
            assert!(headers.starts_with(path));
            let headers = headers.to_ascii_lowercase();
            assert_eq!(headers.contains("authorization: bearer local-fixture"), i > 0);
            if i >= 4 {
                assert!(headers.contains("x-qwen-client-id: client_a"))
            }
            if let Some(size) = headers.lines().find_map(|s| s.strip_prefix("content-length: ")) {
                let mut bytes = vec![0; size.parse::<usize>().unwrap()];
                reader.read_exact(&mut bytes).unwrap();
                if i == 3 {
                    let value: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(value["cwd"], "/work");
                    assert_eq!(value["sessionScope"], "thread");
                }
            }
            if body.is_empty() {
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Qwen-Event-Epoch: e1\r\nConnection: close\r\n\r\n").unwrap();
                if i == 8 {
                    assert!(headers.contains("last-event-id: opaque-a"));
                    assert!(headers.contains("x-qwen-event-epoch: e1"));
                    if gap {
                        write!(socket, "event: state_resync_required\ndata: {{\"data\":{{\"reason\":\"ring_evicted\"}}}}\n\n").unwrap();
                        stream_task_hint(&mut socket);
                        write!(socket, "id: stale\nevent: permission_request\ndata: {{\"sessionId\":\"chat\"}}\n\nevent: replay_complete\ndata: {{}}\n\n").unwrap();
                    }
                    write!(socket, "id: opaque-A\nevent: session_update\ndata: {{}}\n\nid: z\nevent: turn_complete\ndata: {{\"promptId\":\"p\"}}\n\n").unwrap();
                }
                events = Some(socket);
            } else {
                write!(socket, "HTTP/1.1 {status} Result\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                if i == 7 {
                    let mut stream = events.take().unwrap();
                    stream_task_hint(&mut stream);
                    for byte in ": ping\r\n\r\nid: opaque-A\r\nevent: session_update\r\ndata: {\"text\":\r\ndata: \"Привет\"}\r\n\r\n".as_bytes() {
                        stream.write_all(&[*byte]).unwrap()
                    }
                    stream.write_all(b"event: ping\ndata: {}\n\n").unwrap();
                    if eviction {
                        stream.write_all(b"event: client_evicted\ndata: {\"type\":\"client_evicted\"}\n\n").unwrap();
                    } else {
                        stream.write_all(b"id: partial\ndata: {").unwrap();
                    }
                }
            }
        }
    });
    let (send, commands) = bounded(2);
    let (output, lines) = bounded(2);
    let (kill, stop) = bounded(0);
    let (registered, identity) = bounded(1);
    let task = std::thread::spawn(move || run(endpoint, "/work".into(), commands, output, stop, registered));
    let read = || serde_json::from_slice::<Value>(&lines.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
    send.send(br#"{"op":"open","probe":false}"#.to_vec()).unwrap();
    assert_eq!(read()["type"], "ready");
    assert_eq!(identity.try_recv().unwrap(), ("chat".into(), "client_a".into()));
    send.send(br#"{"op":"request","id":9,"method":"POST","path":"/prompt","body":{"promptId":"p"}}"#.to_vec()).unwrap();
    assert_eq!(read()["status"], 202);
    let event = read();
    assert_eq!(event["data"]["text"], "Привет");
    assert_eq!(event["id"], "opaque-A");
    assert_eq!(read()["event"], "ping");
    if eviction || gap {
        assert_eq!(read()["type"], "resync");
    }
    assert_eq!(read()["event"], "turn_complete");
    drop(kill);
    worker.join().unwrap();
    task.join().unwrap().unwrap();
}
