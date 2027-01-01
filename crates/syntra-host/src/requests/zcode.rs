use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Instant;

const MAX_HISTORY_FRAME: usize = 16 << 20;

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "zcode history unavailable")
}

fn oversized() -> HostError {
    HostError::new(HostErrorKind::TooLarge, "command output too large")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
}

fn request(query: ZCodeHistory) -> Result<Value, HostError> {
    let (method, params) = match query {
        ZCodeHistory::List { id: None } => ("session/list", json!({"limit": 501})),
        ZCodeHistory::List { id: Some(id) } if valid_id(&id) => ("session/list", json!({"sessionIds":[id]})),
        ZCodeHistory::Messages { id, after, limit } if valid_id(&id) && after.as_deref().is_none_or(valid_id) && (1..=64).contains(&limit) => {
            let mut params = json!({"sessionId":id, "direction":"forward", "limit":limit});
            if let Some(after) = after {
                params["afterMessageId"] = Value::String(after);
            }
            ("session/messages", params)
        }
        _ => return Err(unavailable()),
    };
    Ok(json!({"id":2,"method":method,"params":params}))
}

fn exchange(input: &mut impl Write, output: &mut impl BufRead, frame: &Value, limit: usize) -> Result<Value, HostError> {
    writeln!(input, "{frame}")?;
    input.flush()?;
    let mut buffer = Vec::new();
    for _ in 0..128 {
        buffer.clear();
        let size = output.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut buffer)?;
        if size > limit {
            return Err(oversized());
        }
        if !buffer.ends_with(b"\n") {
            return Err(unavailable());
        }
        let mut reply: Value = serde_json::from_slice(&buffer).map_err(|_| unavailable())?;
        if reply.get("id").is_none() && reply["method"].is_string() {
            continue;
        }
        if reply["id"] != frame["id"] || reply.get("method").is_some() || !reply["result"].is_object() || reply.get("error").is_some() {
            return Err(unavailable());
        }
        return Ok(reply["result"].take());
    }
    Err(unavailable())
}

fn read_only(mut input: impl Write, mut output: impl BufRead, query: &Value) -> Result<Reply, HostError> {
    let caps = exchange(&mut input, &mut output, &json!({"id":1,"method":"runtime/capabilities","params":{}}), MAX_CHUNK)?;
    if caps["historyFirst"] != true || caps["sessionLifecycleWorkspace"] != true || caps["independentPlanState"] != true {
        return Err(unavailable());
    }
    let mut result = exchange(&mut input, &mut output, query, MAX_HISTORY_FRAME)?;
    drop(input);
    if let Some(messages) = result["messages"].as_array_mut() {
        for message in messages {
            if let Some(info) = message["info"].as_object_mut() {
                info.retain(|name, _| matches!(name.as_str(), "messageId" | "sessionId" | "role" | "time" | "model" | "semantics" | "synthetic" | "visibility"));
            }
            if let Some(parts) = message["parts"].as_array_mut() {
                parts.retain(|part| matches!(part["type"].as_str(), Some("text" | "tool" | "file")));
                for part in parts {
                    if part["type"] == "file" && part["url"].as_str().is_some_and(|url| url.starts_with("data:")) {
                        part["url"] = Value::Null;
                    }
                    if let Some(object) = part.as_object_mut() {
                        object.remove("metadata");
                        if let Some(state) = object.get_mut("state").and_then(Value::as_object_mut) {
                            state.remove("raw");
                            state.remove("metadata");
                        }
                    }
                }
            }
        }
    }
    let bytes = serde_json::to_vec(&result).map_err(|_| unavailable())?;
    if bytes.len() > RESPONSE {
        return Err(oversized());
    }
    Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
}

pub(super) fn history(launcher: Option<String>, query: ZCodeHistory, stop: &AtomicBool) -> Result<Reply, HostError> {
    let request = request(query)?;
    let mut launch = Launch { program: Program::Named("zcode".into()), cwd: resolve::facts().home, args: vec!["app-server".into(), "--stdio".into()], env: Vec::new() };
    if let Some(path) = launcher {
        launch.env.push(("SYNTRA_ZCODE_PATH".into(), Some(path)));
    }
    let exe = resolve::prepare(&mut launch)?;
    check(stop)?;
    let mut tree = process::Tree::start(&exe, &launch, true, false)?;
    let input = tree.child.stdin.take().ok_or_else(unavailable)?;
    let output = tree.child.stdout.take().ok_or_else(unavailable)?;
    let (sender, receiver) = bounded(1);
    std::thread::Builder::new().name("zcode-history".into()).spawn(move || {
        let _ = sender.send(read_only(input, BufReader::new(output), &request));
    })?;
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if stop.load(Ordering::Acquire) || Instant::now() >= end {
            tree.stop(true);
            check(stop)?;
            return Err(unavailable());
        }
        if let Some(exit) = tree.poll()? {
            let reply = receiver.recv_timeout(Duration::from_secs(1)).map_err(|_| unavailable())??;
            return if exit.code == Some(0) { Ok(reply) } else { Err(unavailable()) };
        }
        std::thread::park_timeout(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests;
