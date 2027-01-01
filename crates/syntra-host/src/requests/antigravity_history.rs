use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Instant;

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "agy history unavailable")
}

fn oversized() -> HostError {
    HostError::new(HostErrorKind::TooLarge, "command output too large")
}

fn request(query: &AntigravityHistory) -> Result<Value, HostError> {
    let (method, params) = match query {
        AntigravityHistory::List { cursor: None } => ("session/list", json!({})),
        AntigravityHistory::List { cursor: Some(cursor) } if !cursor.is_empty() && cursor.len() <= 8192 => ("session/list", json!({"cursor":cursor})),
        AntigravityHistory::Load { id, cwd }
            if !id.is_empty()
                && id.len() <= 256
                && !matches!(id.as_str(), "." | "..")
                && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
                && cwd.len() <= 32768
                && !cwd.chars().any(char::is_control)
                && Path::new(cwd).is_absolute()
                && !Path::new(cwd).components().any(|c| c == std::path::Component::ParentDir) =>
        {
            ("session/load", json!({"sessionId":id, "cwd":cwd,"mcpServers":[]}))
        }
        _ => return Err(unavailable()),
    };
    Ok(json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}))
}

fn retain_content(content: &mut Value) {
    if let Some(fields) = content.as_object_mut() {
        fields.retain(|name, _| matches!(name.as_str(), "type" | "text"));
    }
}

fn replay_update(params: &mut Value, replay: &mut Vec<u8>) -> Result<(), HostError> {
    if let Some(fields) = params.as_object_mut() {
        fields.retain(|name, _| matches!(name.as_str(), "sessionId" | "update"));
    }
    let update = &mut params["update"];
    match update["sessionUpdate"].as_str() {
        Some("user_message_chunk" | "agent_message_chunk") => {
            let fields = update.as_object_mut().ok_or_else(unavailable)?;
            fields.retain(|name, _| matches!(name.as_str(), "sessionUpdate" | "messageId" | "content"));
            retain_content(&mut update["content"]);
        }
        Some("tool_call" | "tool_call_update") => {
            let fields = update.as_object_mut().ok_or_else(unavailable)?;
            fields.retain(|name, _| matches!(name.as_str(), "sessionUpdate" | "toolCallId" | "kind" | "status" | "title" | "rawInput" | "content"));
            if let Some(parts) = fields.get_mut("content").and_then(Value::as_array_mut) {
                for part in parts {
                    if let Some(fields) = part.as_object_mut() {
                        fields.retain(|name, _| matches!(name.as_str(), "type" | "content"));
                        if let Some(content) = fields.get_mut("content") {
                            retain_content(content);
                        }
                    }
                }
            }
        }
        Some(_) => return Ok(()),
        None => return Err(unavailable()),
    }
    serde_json::to_writer(&mut *replay, params).map_err(|_| unavailable())?;
    replay.push(b'\n');
    if replay.len() > RESPONSE {
        return Err(oversized());
    }
    Ok(())
}

pub(super) fn exchange(input: &mut impl Write, output: &mut impl BufRead, frame: &Value, replay: &mut Vec<u8>) -> Result<Value, HostError> {
    writeln!(input, "{frame}")?;
    input.flush()?;
    let mut buffer = Vec::new();
    let mut remaining = 16 << 20;
    for _ in 0..32768 {
        buffer.clear();
        let size = output.by_ref().take((remaining.min(RESPONSE) + 1) as u64).read_until(b'\n', &mut buffer)?;
        if size > remaining.min(RESPONSE) {
            return Err(oversized());
        }
        remaining -= size;
        if !buffer.ends_with(b"\n") {
            return Err(unavailable());
        }
        let mut reply: Value = serde_json::from_slice(&buffer).map_err(|_| unavailable())?;
        if reply["jsonrpc"] != "2.0" {
            return Err(unavailable());
        }
        if let Some(method) = reply.get("method") {
            if reply.get("id").is_some() || !method.is_string() {
                return Err(unavailable());
            }
            if method == "session/update" && frame["method"] == "session/load" {
                let params = &mut reply["params"];
                if params["sessionId"] != frame["params"]["sessionId"] {
                    return Err(unavailable());
                }
                replay_update(params, replay)?;
            }
            continue;
        }
        if reply["id"] != frame["id"] {
            return Err(unavailable());
        }
        if reply["error"]["code"] == -32000 {
            return Err(HostError::new(HostErrorKind::PermissionDenied, "agy history sign in"));
        }
        if reply.get("error").is_some() || !reply["result"].is_object() {
            return Err(unavailable());
        }
        return Ok(reply["result"].take());
    }
    Err(oversized())
}

fn read_only(mut input: impl Write, mut output: impl BufRead, query: &Value) -> Result<Reply, HostError> {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}});
    let mut bytes = Vec::new();
    let response = exchange(&mut input, &mut output, &init, &mut bytes)?;
    let capabilities = &response["agentCapabilities"];
    let load = query["method"] == "session/load";
    if response["protocolVersion"] != 1 || response["agentInfo"]["name"] != "Antigravity ACP Server" || load && capabilities["loadSession"] != true || !load && !capabilities["sessionCapabilities"]["list"].is_object() {
        return Err(unavailable());
    }
    let mut result = exchange(&mut input, &mut output, query, &mut bytes)?;
    if load {
        if result.get("sessionId").is_some_and(|id| id != &query["params"]["sessionId"]) {
            return Err(unavailable());
        }
    } else {
        let sessions = result["sessions"].as_array_mut().ok_or_else(unavailable)?;
        for row in sessions {
            if let Some(row) = row.as_object_mut() {
                row.retain(|key, _| matches!(key.as_str(), "sessionId" | "cwd" | "updatedAt" | "title"));
            }
        }
        if let Some(object) = result.as_object_mut() {
            object.retain(|key, _| matches!(key.as_str(), "sessions" | "nextCursor"));
        }
        bytes = serde_json::to_vec(&result).map_err(|_| unavailable())?;
    }
    if bytes.len() > RESPONSE {
        return Err(oversized());
    }
    Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
}

pub(super) fn history(launcher: Option<String>, query: AntigravityHistory, stop: &AtomicBool) -> Result<Reply, HostError> {
    let request = request(&query)?;
    let mut launch = Launch { program: Program::Named("agy".into()), cwd: resolve::facts().home, args: vec!["acp".into()], env: vec![] };
    if let Some(path) = launcher {
        launch.env.push(("SYNTRA_AGY_PATH".into(), Some(path)));
    }
    check(stop)?;
    let exe = resolve::prepare(&mut launch)?;
    check(stop)?;
    let mut tree = process::Tree::start(&exe, &launch, true, false)?;
    let input = tree.child.stdin.take().ok_or_else(unavailable)?;
    let output = tree.child.stdout.take().ok_or_else(unavailable)?;
    let (sender, receiver) = bounded(1);
    std::thread::Builder::new().name("agy-history".into()).spawn(move || {
        let _ = sender.send(read_only(input, BufReader::new(output), &request));
    })?;
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if stop.load(Ordering::Acquire) || Instant::now() >= end {
            tree.stop(true);
            check(stop)?;
            return Err(HostError::new(HostErrorKind::Io, "command timed out"));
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
