#![allow(clippy::unwrap_used)]

use super::*;

fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":1,"result":{"agentInfo":{"name":"Antigravity ACP Server","version":"1.6.7"},"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"list":{},"resume":{}}}}})
}

fn load() -> Value {
    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    request(&AntigravityHistory::Load { id: "chosen".into(), cwd }).unwrap()
}

fn run(frames: &[Value], query: &Value) -> Result<(Vec<Value>, Vec<u8>), HostError> {
    let mut input = Vec::new();
    let mut reply = Vec::new();
    for frame in frames {
        writeln!(reply, "{frame}").unwrap();
    }
    let bytes = match read_only(&mut input, BufReader::with_capacity(2, reply.as_slice()), query)? {
        Reply::Bytes { bytes, .. } => bytes.0,
        _ => return Err(unavailable()),
    };
    let written = input.split(|c| *c == b'\n').filter(|s| !s.is_empty()).map(|s| serde_json::from_slice(s).unwrap()).collect();
    Ok((written, bytes))
}

#[test]
fn preview_negotiates_list_only_and_never_opens_a_chat() {
    let query = request(&AntigravityHistory::List { cursor: Some("opaque==".into()) }).unwrap();
    let success = json!({"jsonrpc":"2.0","id":2,"result":{"sessions":[{"sessionId":"chosen","cwd":"/source","title":"Привет","_meta":{"ignore":true}}],"nextCursor":"page2"}});
    let (sent, listing) = run(&[initialize(), success.clone()], &query).unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["params"]["clientCapabilities"], json!({}));
    assert_eq!(sent[1]["method"], "session/list");
    assert_eq!(sent[1]["params"], json!({"cursor":"opaque=="}));
    let listing: Value = serde_json::from_slice(&listing).unwrap();
    assert_eq!(listing["sessions"][0]["title"], "Привет");
    assert!(listing["sessions"][0].get("_meta").is_none());
    assert_eq!(listing["nextCursor"], "page2");
    let mut unsupported = initialize();
    unsupported["result"]["agentCapabilities"]["sessionCapabilities"]["list"] = Value::Null;
    assert!(run(&[unsupported, success], &query).is_err());
}

#[test]
fn history_load_accepts_only_the_exact_session_and_refuses_callbacks() {
    let query = load();
    let update = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"chosen","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"⚡"}}}});
    let done = json!({"jsonrpc":"2.0","id":2,"result":{}});
    let (sent, body) = run(&[initialize(), update.clone(), done.clone()], &query).unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["method"], "session/load");
    assert_eq!(sent[1]["params"]["sessionId"], "chosen");
    assert_eq!(sent[1]["params"]["mcpServers"], json!([]));
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), update["params"]);
    let mut other = update;
    other["params"]["sessionId"] = json!("other");
    let permission = json!({"jsonrpc":"2.0","id":3,"method":"session/request_permission","params":{"sessionId":"chosen"}});
    for frame in [other, permission, json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"other"}}), json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000}})] {
        assert!(run(&[initialize(), frame, done.clone()], &query).is_err());
    }
    let mut unsupported = initialize();
    unsupported["result"]["agentCapabilities"]["loadSession"] = json!(false);
    assert!(run(&[unsupported, done], &query).is_err());
}

#[test]
fn replay_rejects_oversize_or_incomplete_responses_and_invalid_paths() {
    assert!(request(&AntigravityHistory::Load { id: "chosen".into(), cwd: "../elsewhere".into() }).is_err());
    assert!(run(&[initialize()], &load()).is_err());
    let large = json!({"jsonrpc":"2.0","id":2,"result":{"data":"x".repeat(RESPONSE)}});
    assert_eq!(run(&[initialize(), large], &load()).unwrap_err().kind, HostErrorKind::TooLarge);
}
