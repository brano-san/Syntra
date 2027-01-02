use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

const MAX_HISTORY_FRAME: usize = 16 << 20;
const PAGE: u16 = 64;
const MAX_MESSAGES: u16 = 128 * PAGE;

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "zcode history unavailable")
}

fn oversized() -> HostError {
    HostError::new(HostErrorKind::TooLarge, "command output too large")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
}

fn checked(query: ZCodeHistory) -> Result<ZCodeHistory, HostError> {
    let valid = match &query {
        ZCodeHistory::List { id } => id.as_deref().is_none_or(valid_id),
        ZCodeHistory::Messages { id, after, limit } => valid_id(id) && after.as_deref().is_none_or(valid_id) && (1..=MAX_MESSAGES).contains(limit),
    };
    valid.then_some(query).ok_or_else(unavailable)
}

struct Server<'a, I, O> {
    input: I,
    output: O,
    serial: u64,
    replies: &'a AtomicUsize,
}

impl<I: Write, O: BufRead> Server<'_, I, O> {
    fn call(&mut self, method: &str, params: Value, limit: usize) -> Result<Value, HostError> {
        self.serial += 1;
        let result = exchange(&mut self.input, &mut self.output, &json!({"id":self.serial,"method":method,"params":params}), limit);
        self.replies.fetch_add(1, Ordering::Release);
        result
    }

    fn messages(&mut self, id: &str, mut after: Option<String>, limit: u16) -> Result<Vec<u8>, HostError> {
        let mut result = br#"{"messages":["#.to_vec();
        let closing = br#"],"more":true}"#.len();
        let mut left = limit;
        let mut size = PAGE;
        let more = loop {
            let wanted = size.min(left);
            let mut params = json!({"sessionId":id, "direction":"forward", "limit":wanted});
            if let Some(after) = &after {
                params["afterMessageId"] = Value::from(after.as_str());
            }
            let mut page = match self.call("session/messages", params, MAX_HISTORY_FRAME) {
                Err(error) if error.kind == HostErrorKind::TooLarge && wanted > 1 => {
                    size = wanted / 2;
                    continue;
                }
                page => page?,
            };
            let messages = page["messages"].as_array_mut().filter(|messages| messages.len() <= usize::from(wanted)).ok_or_else(unavailable)?;
            let mut full = false;
            for message in messages.iter_mut() {
                strip(message);
                let bytes = serde_json::to_vec(message).map_err(|_| unavailable())?;
                if result.len() + bytes.len() + 1 + closing > RESPONSE {
                    full = true;
                    break;
                }
                if left < limit {
                    result.push(b',');
                }
                result.extend(bytes);
                left -= 1;
                after = Some(message["info"]["messageId"].as_str().filter(|id| valid_id(id)).ok_or_else(unavailable)?.to_owned());
            }
            if full && left == limit {
                return Err(oversized());
            }
            if full || left == 0 {
                break true;
            }
            if messages.len() < usize::from(wanted) {
                break false;
            }
        };
        result.extend_from_slice(if more { br#"],"more":true}"# } else { b"]}" });
        Ok(result)
    }
}

fn exchange(input: &mut impl Write, output: &mut impl BufRead, frame: &Value, limit: usize) -> Result<Value, HostError> {
    writeln!(input, "{frame}")?;
    input.flush()?;
    let mut buffer = Vec::new();
    for _ in 0..128 {
        buffer.clear();
        let size = output.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut buffer)?;
        if size > limit {
            if !buffer.ends_with(b"\n") {
                output.skip_until(b'\n')?;
            }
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

fn strip(message: &mut Value) {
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

fn read_only(input: impl Write, output: impl BufRead, query: ZCodeHistory, replies: &AtomicUsize) -> Result<Reply, HostError> {
    let mut server = Server { input, output, serial: 0, replies };
    let caps = server.call("runtime/capabilities", json!({}), MAX_CHUNK)?;
    if caps["historyFirst"] != true || caps["sessionLifecycleWorkspace"] != true || caps["independentPlanState"] != true {
        return Err(unavailable());
    }
    let bytes = match query {
        ZCodeHistory::List { id } => {
            let params = id.map_or_else(|| json!({"limit": 501}), |id| json!({"sessionIds":[id]}));
            serde_json::to_vec(&server.call("session/list", params, MAX_HISTORY_FRAME)?).map_err(|_| unavailable())?
        }
        ZCodeHistory::Messages { id, after, limit } => server.messages(&id, after, limit)?,
    };
    if bytes.len() > RESPONSE {
        return Err(oversized());
    }
    Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
}

pub(super) fn history(launcher: Option<String>, query: ZCodeHistory, stop: &AtomicBool) -> Result<Reply, HostError> {
    let query = checked(query)?;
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
    let replies = Arc::new(AtomicUsize::new(0));
    let progress = replies.clone();
    std::thread::Builder::new().name("zcode-history".into()).spawn(move || {
        let _ = sender.send(read_only(input, BufReader::new(output), query, &progress));
    })?;
    let mut seen = 0;
    let mut end = Instant::now() + Duration::from_secs(20);
    loop {
        let answered = replies.load(Ordering::Acquire);
        if answered != seen {
            seen = answered;
            end = Instant::now() + Duration::from_secs(20);
        }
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
