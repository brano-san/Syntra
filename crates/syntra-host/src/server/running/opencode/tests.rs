#![allow(clippy::unwrap_used)]
use super::*;
use std::net::TcpStream;

const HEALTH: &str = r#"{"pid":35,"version":"2.7.0"}"#;

#[test]
fn second_long_request_is_rejected_without_delaying_abort_or_permission() {
    let (frames, input) = bounded(1);
    let (send, dispatched) = bounded(2);
    let (long, control) = bounded(1);
    let mut commands = Commands { buffer: Vec::new(), send, long, busy: Arc::new(AtomicBool::new(false)), output: Output { frames, cancelled: never() } };
    for (id, path) in [(1, "/session/ses_a/command"), (2, "/session/ses_b/summarize"), (3, "/session/ses_a/abort"), (4, "/permission/per_b/reply")] {
        writeln!(commands, "{}", json!({"id":id,"method":"POST","path":path})).unwrap();
    }
    assert_eq!(control.try_recv().unwrap().id, 1);
    assert_eq!(serde_json::from_slice::<Value>(&input.try_recv().unwrap()).unwrap(), json!({"id":2,"status":409}));
    assert_eq!(dispatched.try_recv().unwrap().id, 3);
    assert_eq!(dispatched.try_recv().unwrap().id, 4);
}
const CONNECTED: &str = "data: {\"type\":\"server.connected\",\"data\":{}}\n\n";

fn launch() -> Launch {
    Launch { program: Program::Named("opencode".into()), args: ["serve", "--hostname", "127.0.0.1", "--port", "0"].map(String::from).into(), cwd: String::new(), env: vec![] }
}

fn server() -> (TcpListener, Client) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut random = [0; 32];
    getrandom::fill(&mut random).unwrap();
    let client = Client::new(listener.local_addr().unwrap().port(), format!("Basic {}", STANDARD.encode(random))).unwrap();
    (listener, client)
}

fn receive(listener: &TcpListener, authorized: bool) -> (TcpStream, String) {
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = BufReader::new(&stream);
    let mut path = String::new();
    reader.read_line(&mut path).unwrap();
    let mut auth = false;
    let mut length = 0;
    for line in reader.by_ref().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        let (key, value) = line.split_once(':').unwrap();
        if key.eq_ignore_ascii_case("authorization") {
            auth = value.trim().starts_with("Basic ");
        }
        if key.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
    }
    assert_eq!(auth, authorized);
    reader.read_exact(&mut vec![0; length]).unwrap();
    (stream, path)
}

fn respond(mut stream: TcpStream, status: u16, mime: &str, body: &str) {
    write!(stream, "HTTP/1.1 {status} Response\r\nContent-Type: {mime}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
}

fn handshake(listener: &TcpListener) {
    let (stream, path) = receive(listener, false);
    assert!(path.starts_with("GET /api/info "));
    respond(stream, 401, "text/plain", "");
    let (stream, path) = receive(listener, true);
    assert!(path.starts_with("GET /api/info "));
    respond(stream, 200, "application/json; charset=utf-8", HEALTH);
}

#[test]
fn legacy_acp_and_custom_launchers_do_not_start_http_servers() {
    let mut plan = launch();
    assert!(plan.opencode_native());
    plan.args = vec!["acp".into()];
    assert!(!plan.opencode_native());
    let mut plan = launch();
    plan.program = Program::Path("/path/to/opencode".into());
    assert!(!plan.opencode_native());
}

#[test]
fn private_profile_lease_releases_on_drop_and_blocks_service_registration() {
    let mut bytes = [0; 12];
    getrandom::fill(&mut bytes).unwrap();
    let data = std::env::temp_dir().join(format!("syntra-oc-{}", URL_SAFE_NO_PAD.encode(bytes)));
    let first = claim(&data, &data).unwrap();
    assert_eq!(claim(&data, &data).unwrap_err().message, "opencode profile busy");
    drop(first);
    drop(claim(&data, &data).unwrap());
    File::create(data.join("service.json")).unwrap();
    assert_eq!(claim(&data, &data).unwrap_err().message, "opencode service registered");
    std::fs::remove_file(data.join("service.json")).unwrap();
    std::fs::write(data.join("syntra-http.lock"), b"unrelated").unwrap();
    assert_eq!(claim(&data, &data).unwrap_err(), profile_denied());
    assert_eq!(std::fs::read(data.join("syntra-http.lock")).unwrap(), b"unrelated");
    std::fs::remove_file(data.join("syntra-http.lock")).unwrap();
    std::fs::remove_dir(data).unwrap();
}

#[test]
fn malformed_profile_and_custom_database_do_not_start_a_server() {
    let mut plan = launch();
    plan.env.push(("XDG_STATE_HOME".into(), Some("../relative".into())));
    assert_eq!(profile(&plan, "XDG_STATE_HOME", ".local/state"), Err(profile_denied()));
    plan.env.push(("OPENCODE_DB".into(), Some(":memory:".into())));
    assert!(matches!(Managed::prepare(&mut plan), Err(e) if e.message == "opencode custom database"));
    assert!(plan.opencode_native());
}

#[test]
fn occupied_port_and_mismatched_listening_address_have_distinct_errors() {
    let (listener, client) = server();
    let port = listener.local_addr().unwrap().port();
    assert_eq!(check_banner("", &client.origin, port), Err(port_unavailable()));
    assert_eq!(check_banner("server listening on http://0.0.0.0:1234", &client.origin, port), Err(incompatible()));
    assert_eq!(check_banner(&format!("server listening on {}\r\n", client.origin), &client.origin, port), Ok(()));
}

#[test]
fn private_server_must_report_the_spawned_process() {
    let (listener, client) = server();
    let service = thread::spawn(move || {
        handshake(&listener);
        handshake(&listener);
    });
    assert_eq!(client.verify(99), Err(incompatible()));
    assert_eq!(client.verify(35), Ok(()));
    service.join().unwrap();
}

#[test]
fn minimum_opencode_version_is_numeric_and_fails_closed() {
    for s in ["2.7.0", "2.7.1", "2.10.0", "3.0.0"] {
        assert!(syntra_core::maintenance::supported_opencode_version(s))
    }
    for s in ["2.6.99", "1.19.6", "2.7.0-beta.2", "2.7", "2.07.0", "unknown", "2.8.x"] {
        assert!(!syntra_core::maintenance::supported_opencode_version(s))
    }
}

#[test]
fn sse_joins_multiline_crlf_and_split_utf8_and_rejects_partial_frames() {
    let data = ": heartbeat\r\n\r\nid: 44\r\ndata: {\"payload\":\r\ndata:{\"type\":\"текст 🐕\"}}\r\n\r\ndata: {\"payload\":{}}\n";
    let mut reader = BufReader::with_capacity(1, data.as_bytes());
    assert_eq!(events::frame(&mut reader).unwrap()["payload"]["type"], "текст 🐕");
    assert!(events::frame(&mut reader).is_err());
    let mut over = BufReader::new(io::repeat(b'A').take(MAX_BODY as u64 + 1));
    assert!(events::frame(&mut over).is_err());
}

#[test]
fn unauthenticated_and_incompatible_services_are_rejected_before_subscription() {
    let (listener, client) = server();
    let service = thread::spawn(move || {
        respond(receive(&listener, false).0, 200, "application/json", HEALTH);
        respond(receive(&listener, false).0, 401, "text/plain", "");
        respond(receive(&listener, true).0, 200, "application/json", &HEALTH.replace("2.7.0", "0.1.0"));
        respond(receive(&listener, true).0, 200, "text/html", CONNECTED);
    });
    assert_eq!(client.verify(35), Err(authentication()));
    assert_eq!(client.verify(35), Err(incompatible()));
    assert!(matches!(client.subscribe(), Err(e) if e == incompatible()));
    service.join().unwrap();
}

#[test]
fn reconnect_marks_boundary_before_events_and_lost_post_is_never_replayed() {
    let (listener, client) = server();
    let service = thread::spawn(move || {
        handshake(&listener);
        let (stream, path) = receive(&listener, true);
        assert!(path.starts_with("GET /api/event "));
        respond(stream, 200, "text/event-stream; charset=utf-8", &format!("{CONNECTED}data: {{"));
        let (stream, path) = receive(&listener, true);
        assert!(path.starts_with("GET /api/session/ses_test "));
        respond(stream, 200, "application/json", &json!({"data":{"id":"ses_test","location":{"directory":"/work &other=1"},"permissions":v2::rules(),"model":{"id":"m","providerID":"p"}}}).to_string());
        let (stream, path) = receive(&listener, true);
        assert!(path.starts_with("POST /api/session/ses_test/prompt "));
        drop(stream);
        let (stream, path) = receive(&listener, true);
        assert!(path.starts_with("GET /api/event "));
        let payload = json!({"location":{"directory":"/d"},"id":"evt_a","type":"permission.asked","data":{"id":"per_1","sessionID":"ses_test"}});
        respond(stream, 200, "text/event-stream", &format!("{CONNECTED}data: {payload}\n\n"));
    });
    client.verify(35).unwrap();
    let first = client.subscribe().unwrap();
    let request = serde_json::from_value(json!({"path":"/session/ses_test/prompt_async", "id":33,"method":"POST","directory":"/work &other=1","body":{"parts":[{"type":"text","text":"test"}],"model":{"providerID":"p","modelID":"m"},"messageID":"msg_x"}})).unwrap();
    assert_eq!(client.execute(request, false), json!({"id":33, "status":0}));
    let (frames, input) = bounded(1);
    let (cancel, cancelled) = bounded(0);
    let shared = Arc::new(Shared { stdout: Window::new(10), stderr: Window::new(10), input: Mutex::default(), wake: bounded(1).0, stop: bounded(1).0 });
    let worker = thread::spawn(move || events::listen(first, &client, &Output { frames, cancelled }, &shared));
    let next = || serde_json::from_slice::<Value>(&input.recv_timeout(Duration::from_secs(3)).unwrap()).unwrap();
    assert_eq!(next(), json!({"reconnect":true}));
    let event = next();
    assert_eq!(event["directory"], "/d");
    assert_eq!(event["event"]["properties"]["sessionID"], "ses_test");
    drop(cancel);
    worker.join().unwrap();
    service.join().unwrap();
}

#[test]
fn private_catalog_fields_error_bodies_and_redirects_do_not_reach_the_adapter() {
    let (listener, client) = server();
    let service = thread::spawn(move || {
        let model = json!({"id":"m","providerID":"b","name":"same","enabled":true,"capabilities":{"input":["text"]},"limit":{"context":100},"variants":[{"id":"high","private":"omit"}],"headers":{"private":"omit"}});
        let catalog = json!({"data":[model]});
        for _ in 0..3 {
            respond(receive(&listener, true).0, 200, "application/json", &catalog.to_string());
        }
        respond(receive(&listener, true).0, 200, "application/json", r#"{"data":null}"#);

        respond(receive(&listener, true).0, 500, "application/json", r#"{"error":"omit"}"#);
        let (mut stream, _) = receive(&listener, true);
        stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /provider\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
    });
    let request = |path| client.execute(serde_json::from_value(json!({"id":1, "path":path, "method":"GET"})).unwrap(), false);
    for route in ["//outside", "/api/info", "/session/../config", "/config", "/auth/backend", "/global/config"] {
        assert_eq!(request(route)["status"], 0);
    }
    let catalog = request("/provider");
    assert!(!catalog.to_string().contains("omit"));
    assert_eq!(catalog["body"]["all"][0]["models"]["m"]["limit"]["context"], 100);
    assert_eq!(request("/session/status"), json!({"id":1,"status":500}));
    assert_eq!(request("/session"), json!({"id":1,"status":302}));
    service.join().unwrap();
}

#[test]
fn slow_consumer_preserves_semantic_frames_and_allows_cancellation() {
    let (frames, input) = bounded(1);
    let (cancel, cancelled) = bounded(1);
    let output = Output { frames, cancelled };
    assert!(output.send(json!({"event":"text"})));
    let (entered, started) = bounded(1);
    let worker = std::thread::spawn(move || {
        entered.send(()).unwrap();
        assert!(output.send(json!({"event":"permission"})));
        assert!(output.send(json!({"event":"terminal"})));
        entered.send(()).unwrap();
        output.send(json!({"event":"after close"}))
    });
    let timeout = Duration::from_secs(5);
    started.recv_timeout(timeout).unwrap();
    assert_eq!(input.len(), 1);
    for expected in ["text", "permission"] {
        let frame = input.recv_timeout(timeout).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&frame).unwrap()["event"], expected);
    }
    started.recv_timeout(timeout).unwrap();
    cancel.send(()).unwrap();
    assert!(!worker.join().unwrap());
    assert_eq!(serde_json::from_slice::<Value>(&input.recv_timeout(timeout).unwrap()).unwrap()["event"], "terminal");
}

#[test]
fn v2_history_keeps_sessions_and_turns_separate_and_skips_private_fields() {
    let messages = vec![
        json!({"id":"msg_a","type":"user","text":"first"}),
        json!({"id":"msg_b","type":"assistant","model":{"providerID":"local","id":"tiny"},"content":[{"type":"reasoning","text":"omit"},{"type":"text","text":"first reply"}],"native":{"private":"omit"},"credentialID":"omit"}),
        json!({"id":"msg_c","type":"idle","outcome":"interrupted"}),
        json!({"id":"msg_d","type":"user","text":"second"}),
        json!({"id":"msg_e","type":"assistant","content":[{"type":"text","text":"second reply"}]}),
    ];
    let normalized = v2::messages::normalize("ses_chat", "/work", messages).unwrap();
    assert_eq!(normalized[1]["info"]["parentID"], "msg_a");
    assert_eq!(normalized[1]["info"]["error"]["name"], "MessageAbortedError");
    assert_eq!(normalized[1]["parts"][0]["id"], "prt_1");
    assert_eq!(normalized[3]["info"]["parentID"], "msg_d");
    assert_eq!(normalized[3]["parts"][0]["sessionID"], "ses_chat");
    assert!(!normalized.to_string().contains("omit"));
}

#[test]
fn v2_catalog_and_permission_routes_never_accept_unscoped_decisions() {
    let (_listener, client) = server();
    for sid in ["", "../other", "ses_../other", "ses_id?key=1"] {
        let req = serde_json::from_value(json!({"path":"/permission/per_a/reply","id":3,"method":"POST","body":{"sessionID":sid,"reply":"once"}})).unwrap();
        assert_eq!(client.execute(req, false)["status"], 400);
    }
    let form = json!({"fields":[{"key":"fmt","type":"string","options":[{"label":"Plain","value":"plain_id"}]},{"key":"files","type":"multiselect","options":[{"label":"A","value":"a"}]}]});
    assert_eq!(v2::answer(&form, &json!({"answers":[["Plain"],["A"]]})), Some(json!({"answer":{"fmt":"plain_id","files":["a"]}})));
    assert!(v2::answer(&form, &json!({"answers":[["Plain"],["B"]]})).is_none());
}

#[test]
fn management_rechecks_mcp_status_and_only_calls_named_servers() {
    let (listener, client) = server();
    let service = thread::spawn(move || {
        for (route, data) in [
            ("GET /api/mcp?", json!({"data":[{"name":"test","status":{"status":"connected"}}]})),
            ("POST /api/experimental/mcp/test/disconnect?", Value::Null),
            ("GET /api/mcp?", json!({"data":[{"name":"test","status":{"status":"disabled"}}]})),
            ("GET /api/info ", json!({"version":"2.7.0"})),
            ("GET /api/agent?", json!({"data":[{"id":"build","mode":"primary"},{"id":"hidden","hidden":true}]})),
            ("GET /api/model?", json!({"data":[{"enabled":true}]})),
            ("GET /api/integration?", json!({"data":[]})),
            ("GET /api/mcp?", json!({"data":[{"name":"test","status":{"status":"disabled"}}]})),
        ] {
            let (stream, path) = receive(&listener, true);
            assert!(path.starts_with(route), "{path}");
            respond(stream, 200, "application/json", &data.to_string());
        }
    });
    let request = || serde_json::from_value::<Request>(json!({"id":1,"method":"POST","directory":"/work","path":"/control","body":{"Mcp":{"server":"test","connect":false}}})).unwrap();
    let result = client.execute(request(), false);
    assert_eq!(result["body"]["agents"], json!(["build"]));
    assert_eq!(result["body"]["mcp"], json!([["test", "disabled"]]));
    assert_eq!(client.execute(request(), false)["status"], 409);
    service.join().unwrap();
}
