#![allow(clippy::unwrap_used)]
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[test]
fn qwen_device_flow_owns_only_its_fresh_request_and_cancels_on_disconnect() {
    for mode in ["finish", "cancel", "attached", "unsafe"] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = Endpoint { port: server.local_addr().unwrap().port(), generation: "g".into(), token: "local-fixture".into() };
        let (cancel, stop) = bounded(0);
        let (output, events) = bounded(2);
        let mut http = Http::new(&endpoint, stop.clone()).unwrap();
        let worker = std::thread::spawn(move || http.login("/home", &Sink { output: &output, stop: &stop }));
        let mut owner = String::new();
        for request in 0..if mode == "attached" { 2 } else { 3 } {
            server.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                if let Ok((socket, _)) = server.accept() {
                    break socket;
                }
                assert!(Instant::now() < deadline && !worker.is_finished());
                std::thread::sleep(Duration::from_millis(10));
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut length = 0;
            let mut client = String::new();
            for h in reader.by_ref().lines().map_while(|line| line.ok()).take_while(|line| !line.is_empty()) {
                let Some((name, value)) = h.split_once(": ") else { continue };
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.parse().unwrap();
                }
                if name.eq_ignore_ascii_case("x-qwen-client-id") {
                    client = value.to_owned();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let (status, response) = match request {
                0 => {
                    assert!(line.starts_with("GET /workspace/auth/status "));
                    (200, json!({"v":1,"workspaceCwd":"/home","supportedDeviceFlowProviders":[PROVIDER],"pendingDeviceFlows":[]}))
                }
                1 => {
                    assert!(line.starts_with("POST /workspace/auth/device-flow "));
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"providerId":PROVIDER}));
                    assert!(key(&client));
                    owner.clone_from(&client);
                    let url = if mode == "unsafe" { "https://invalid.invalid/authorize?user_code=TEST" } else { "https://chat.qwen.ai/authorize?user_code=TEST" };
                    (if mode == "attached" { 200 } else { 201 }, json!({"attached":mode=="attached","providerId":PROVIDER,"deviceFlowId":"fixture","status":"pending","intervalMs":1000,"initiatorClientId":client,"verificationUriComplete":url}))
                }
                _ => {
                    assert_eq!(client, owner);
                    if mode == "finish" {
                        assert!(line.starts_with("GET /workspace/auth/device-flow/fixture "));
                        (200, json!({"deviceFlowId":"fixture","providerId":PROVIDER,"initiatorClientId":client,"status":"authorized"}))
                    } else {
                        assert!(line.starts_with("DELETE /workspace/auth/device-flow/fixture "));
                        (204, Value::Null)
                    }
                }
            };
            let body = if response.is_null() { String::new() } else { response.to_string() };
            write!(socket, "HTTP/1.1 {status} OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            if request == 1 && mode == "cancel" {
                assert!(events.recv_timeout(Duration::from_secs(2)).is_ok());
                cancel.send_timeout((), Duration::from_secs(2)).unwrap();
            }
        }
        let result = worker.join().unwrap();
        match mode {
            "finish" => {
                assert!(result.is_ok());
                let frames: Vec<Value> = events.try_iter().map(|bytes| serde_json::from_slice(&bytes).unwrap()).collect();
                assert_eq!(frames[0]["status"], "pending");
                assert_eq!(frames[1], json!({"type":"login","status":"authorized"}));
            }
            "attached" => assert_eq!(result, Err("busy")),
            "cancel" => assert_eq!(result, Err("closed")),
            _ => assert_eq!(result, Err("unsupported")),
        }
        assert!(events.is_empty());
    }
}

#[test]
fn scoped_qwen_status_does_not_conflate_the_daemon_with_model_sign_in() {
    let v = json!({"v":1,"workspaceCwd":"/home","providers":[],"supportedDeviceFlowProviders":["qwen-oauth"]});
    assert!(available(&v, "/home"));
    assert!(!available(&v, "/other"));
    assert!(!available(&json!({"v":1,"workspaceCwd":"/home"}), "/home"));
    let data = json!({"tools":[{"name":"read_file","details":"untrusted instruction"},{"name":"read_file"},{"name":"../foo"},{"name":"bad\nname"},{"name":"https://example.invalid"}]});
    assert_eq!(names(&data, "tools").unwrap(), ["read_file"]);
    assert_eq!(names(&data, "skills"), None);
    assert_eq!(names(&json!({"tools":[],"errors":[{"kind":"not_initialized"}]}), "tools"), None);
    assert_eq!(names(&json!({"skills":[]}), "skills"), Some(Vec::new()));
}

#[test]
fn qwen_device_flow_fails_closed_for_wrong_origin_and_unknown_terminal_states() {
    assert!(QwenInventory::verification_url("https://chat.qwen.ai/authorize?user_code=TEST-CODE&entry=qwen_code"));
    for url in [
        "https://chat.qwen.ai.invalid/authorize?user_code=TEST",
        "http://chat.qwen.ai/authorize?user_code=TEST",
        "https://chat.qwen.ai/authorize?other=1",
        "https://chat.qwen.ai/authorize?user_code=TEST#ignored",
        "https://chat.qwen.ai/authorize?user_code=TEST&redirect=https://example.invalid",
        "https://chat.qwen.ai/authorize?user_code=TEST&user_code=OTHER",
        "https://chat.qwen.ai/authorize?user_code=TEST&redirect=other",
    ] {
        assert!(!QwenInventory::verification_url(url));
    }
    assert_eq!(outcome(&json!({"status":"authorized"})), "authorized");
    assert_eq!(outcome(&json!({"status":"error","errorKind":"access_denied"})), "denied");
    assert_eq!(outcome(&json!({"status":"error","errorKind":"expired_token"})), "expired");
    assert_eq!(outcome(&json!({"status":"error","errorKind":"persist_failed"})), "failed");
    assert_eq!(outcome(&json!({"status":"cancelled"})), "cancelled");
    assert_eq!(outcome(&json!({"status":"unknown"})), "failed");
}
