use super::*;
use std::collections::HashMap;
use std::sync::Arc;
use syntra_core::history::Listing;

fn id<'a>(value: &'a Value, key: &str) -> Result<&'a str, Issue> {
    field(value, key).filter(|s| s.len() <= 256 && !matches!(*s, "." | "..") && !crate::acp::credentials(s) && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))).ok_or(Issue::Invalid)
}

fn sign_in(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["accounts.google.com/", "oauth2.googleapis.com/", "authorization_code", "authorization code:", "?code=", "&code="].iter().any(|key| lower.contains(key))
}

fn sanitized(text: &str, warnings: &mut u32) -> String {
    if sign_in(text) {
        *warnings += 1;
        return redaction::HIDDEN.into();
    }
    visible(text, warnings)
}

fn preview(root: &TargetPath, profile: u64, row: &Value) -> Result<Preview, Issue> {
    let session = id(row, "sessionId")?;
    let directory = field(row, "cwd").filter(|s| s.len() <= 32768 && !s.chars().any(char::is_control) && visible(s, &mut 0) == *s).ok_or(Issue::Invalid)?;
    let file = TargetPath { target: root.target.clone(), path: format!("{}/{}", root.path, Format::Antigravity.suffix(session)).into() };
    let mut result = Format::Antigravity.preview(file, profile, 0).preview;
    result.source.session = session.into();
    result.source.directory = directory.into();
    if let Some(at) = field(row, "updatedAt").and_then(timestamp) {
        result.at_ms = at;
        result.last_activity_ms = at;
        result.date = Some(agents::date_utc(at));
    }
    let mut warnings = 0;
    result.title = field(row, "title").and_then(|s| redaction::title(&sanitized(s, &mut warnings))).unwrap_or_else(|| session.to_owned());
    result.count = None;
    result.damaged = warnings != 0;
    Ok(result)
}

pub fn page(root: &TargetPath, profile: u64, bytes: &[u8]) -> Result<(Listing, Option<String>), Issue> {
    let response: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
    let cursor = match &response["nextCursor"] {
        Value::Null => None,
        Value::String(value) if !value.is_empty() && value.len() <= 8192 => Some(value.clone()),
        _ => return Err(Issue::Invalid),
    };
    let sessions = response["sessions"].as_array().ok_or(Issue::Invalid)?;
    let mut listing = Listing { truncated: sessions.len() > 8192, ..Default::default() };
    for row in sessions.iter().take(8192) {
        match preview(root, profile, row) {
            Ok(row) => listing.rows.push(Arc::new(row)),
            Err(_) => listing.unreadable += 1,
        }
    }
    Ok((listing, cursor))
}

struct Message {
    user: bool,
    id: Option<String>,
    text: String,
    omitted: bool,
}

fn emit(parser: &mut Parser, message: Message) -> Result<(), Issue> {
    if message.text.is_empty() && !message.omitted {
        return Ok(());
    }
    let key = match message.id {
        Some(id) => format!("archive/message/{id}"),
        None => format!("archive/row/{}", parser.records.len()),
    };
    if !parser.seen.insert(key.clone()) {
        return Err(Issue::Invalid);
    }
    let mut text = sanitized(&message.text, &mut parser.warnings);
    if message.omitted {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"));
    }
    parser.bytes += text.len();
    let record = if message.user { Record::User { key: key.into(), text: text.into(), attachments: Vec::new() } } else { Record::Assistant { key: key.into(), text } };
    *parser.preview.count.get_or_insert(0) += 1;
    parser.push(0, record)
}

pub(super) fn tool(parser: &mut Parser, update: &Value, outputs: &mut HashMap<String, String>, at: i64) -> Result<(), Issue> {
    let call = id(update, "toolCallId")?;
    let key = format!("archive/tool/{call}");
    if parser.seen.insert(key.clone()) {
        let kind = match field(update, "kind") {
            Some("read") => OperationKind::Read,
            Some("edit" | "move") => OperationKind::Edit,
            Some("delete") => OperationKind::Delete,
            Some("search") => OperationKind::Search,
            Some("execute") => OperationKind::Command,
            Some("fetch") => OperationKind::WebFetch,
            _ => OperationKind::Tool,
        };
        let title = sanitized(field(update, "title").unwrap_or("Tool"), &mut parser.warnings).replace(redaction::HIDDEN, "…");
        let input = update.get("rawInput").filter(|v| !v.is_null()).map(|v| {
            let raw = redaction::input(v.clone(), &mut parser.warnings);
            if sign_in(&raw) {
                parser.warnings += 1;
                redaction::HIDDEN.to_owned()
            } else {
                raw
            }
        });
        parser.bytes += title.len() + input.as_ref().map_or(0, String::len);
        let operation = Operation { invocation: None, kind, title, input: input.map(Into::into), cwd: None, paths: vec![], background: false };
        parser.push(at, Record::Tool { key: key.clone().into(), operation })?;
    }
    if let Some(content) = update["content"].as_array() {
        let mut output = String::new();
        for item in content {
            if item["type"] == "content" && item["content"]["type"] == "text" {
                if let Some(text) = field(&item["content"], "text") {
                    if !output.is_empty() {
                        output.push('\n');
                    }
                    output.push_str(text);
                }
            } else {
                parser.warnings += 1;
            }
        }
        if !output.is_empty() {
            outputs.insert(key.clone(), output);
        }
    }
    let status = match field(update, "status") {
        Some("completed") => OperationStatus::Succeeded,
        Some("failed") => OperationStatus::Failed,
        _ => return Ok(()),
    };
    if parser.seen.insert(format!("result/{key}")) {
        let output = outputs.remove(&key).map(|s| sanitized(&s, &mut parser.warnings));
        parser.bytes += output.as_ref().map_or(0, String::len);
        let result = OperationResult { streams: None, output: output.map(Into::into), status, exit_code: None, duration_ms: None, changes: vec![], error: None };
        parser.push(at, Record::Result { key: key.into(), result })?;
    }
    Ok(())
}

pub fn replay(row: &Preview, bytes: &[u8]) -> Result<Archive, Issue> {
    if row.provider != ProviderKind::Antigravity || bytes.len() > MAX_CONTENT {
        return Err(Issue::Invalid);
    }
    let mut parser = Format::Antigravity.preview(row.file.clone(), row.source.profile, bytes.len() as u64);
    parser.preview = row.clone();
    parser.preview.size = bytes.len() as u64;
    parser.preview.count = Some(0);
    parser.warnings = u32::from(row.damaged);
    let mut current = None::<Message>;
    let mut outputs = HashMap::new();
    for line in bytes.split(|c| *c == b'\n').filter(|line| !line.is_empty()) {
        let params: Value = serde_json::from_slice(line).map_err(|_| Issue::Invalid)?;
        if field(&params, "sessionId") != Some(row.source.session.as_str()) {
            return Err(Issue::Invalid);
        }
        let update = &params["update"];
        match field(update, "sessionUpdate") {
            Some(kind @ ("user_message_chunk" | "agent_message_chunk")) => {
                let user = kind == "user_message_chunk";
                let message_id = if update["messageId"].is_null() { None } else { Some(id(update, "messageId")?.to_owned()) };
                if current.as_ref().is_some_and(|m| m.user != user || m.id != message_id) {
                    if let Some(previous) = current.take() {
                        emit(&mut parser, previous)?;
                    }
                }
                let message = current.get_or_insert_with(|| Message { user, id: message_id, text: String::new(), omitted: false });
                if update["content"]["type"] == "text" {
                    message.text.push_str(update["content"]["text"].as_str().ok_or(Issue::Invalid)?);
                } else {
                    parser.warnings += 1;
                    message.omitted = true;
                }
            }
            Some("tool_call" | "tool_call_update") => {
                if let Some(previous) = current.take() {
                    emit(&mut parser, previous)?;
                }
                tool(&mut parser, update, &mut outputs, 0)?;
            }
            _ => parser.warnings += 1,
        }
    }
    if let Some(previous) = current {
        emit(&mut parser, previous)?;
    }
    parser.import()
}
