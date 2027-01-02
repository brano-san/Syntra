use super::*;
use std::sync::Arc;
use syntra_core::history::Listing;

fn identifier<'a>(value: &'a Value, key: &str) -> Result<&'a str, Issue> {
    field(value, key).filter(|id| id.len() <= 256 && !crate::credential(id) && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))).ok_or(Issue::Invalid)
}

fn time(value: &Value) -> Result<i64, Issue> {
    value.as_i64().filter(|n| (0..=253402300799999).contains(n)).ok_or(Issue::Invalid)
}

fn preview(root: &TargetPath, profile: u64, row: &Value) -> Result<Preview, Issue> {
    let id = identifier(row, "sessionId")?;
    let directory = field(&row["workspace"], "workspacePath").filter(|s| s.len() <= 32768 && !s.chars().any(char::is_control) && visible(s, &mut 0) == *s).ok_or(Issue::Invalid)?;
    let file = TargetPath { target: root.target.clone(), path: format!("{}/{}", root.path, Format::ZCode.suffix(id)).into() };
    let mut result = Format::ZCode.preview(file, profile, 0).preview;
    result.source.session = id.into();
    result.source.directory = directory.into();
    result.at_ms = time(&row["createdAt"])?;
    result.last_activity_ms = time(&row["updatedAt"])?.max(result.at_ms);
    result.date = Some(agents::date_utc(result.at_ms));
    result.count = None;
    let mut warnings = 0;
    result.title = field(row, "title").and_then(|s| redaction::title(&visible(s, &mut warnings))).unwrap_or_else(|| id.into());
    result.damaged = warnings != 0;
    Ok(result)
}

pub fn listing(root: &TargetPath, profile: u64, bytes: &[u8]) -> Result<Listing, Issue> {
    let result: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
    let sessions = result["sessions"].as_array().ok_or(Issue::Invalid)?;
    let mut listing = Listing { truncated: sessions.len() > 500, ..Default::default() };
    let mut ids = HashSet::new();
    for row in sessions.iter().take(500) {
        match preview(root, profile, row) {
            Ok(p) if ids.insert(p.source.session.clone()) => listing.rows.push(Arc::new(p)),
            _ => listing.unreadable += 1,
        }
    }
    listing.rows.sort_by_key(|row| std::cmp::Reverse(row.last_activity_ms));
    Ok(listing)
}

pub fn parser(row: &Preview) -> Parser {
    let mut parser = Format::ZCode.preview(row.file.clone(), row.source.profile, 0);
    parser.preview = row.clone();
    parser.preview.count = Some(0);
    parser
}

impl Parser {
    pub fn zcode_page(&mut self, bytes: &[u8], limit: u16) -> Result<Option<String>, Issue> {
        if self.format != Format::ZCode || self.preview.provider != ProviderKind::ZCode || limit == 0 {
            return Err(Issue::Invalid);
        }
        let page: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
        let messages = page["messages"].as_array().filter(|v| v.len() <= usize::from(limit)).ok_or(Issue::Invalid)?;
        let more = page["more"] == true;
        if more && messages.is_empty() {
            return Err(Issue::Invalid);
        }
        let mut last = None;
        for message in messages {
            let info = &message["info"];
            let id = identifier(info, "messageId")?;
            if identifier(info, "sessionId")? != self.preview.source.session.as_str() || !self.seen.insert(format!("message/{id}")) {
                return Err(Issue::Invalid);
            }
            last = Some(id.to_owned());
            if info["synthetic"] == true || info["visibility"] == "model-only" || info["semantics"]["uiVisibility"].as_str().is_some_and(|s| s != "visible") || info["semantics"]["transcriptVisibility"] == "hidden" {
                continue;
            }
            let at = time(&info["time"]["created"])?;
            let user = match field(info, "role") {
                Some("user") => true,
                Some("assistant") => false,
                _ => return Err(Issue::Invalid),
            };
            let mut text = String::new();
            let mut attachments = Vec::new();
            for part in message["parts"].as_array().ok_or(Issue::Invalid)? {
                if identifier(part, "messageId")? != id || identifier(part, "sessionId")? != self.preview.source.session.as_str() {
                    return Err(Issue::Invalid);
                }
                let part_id = identifier(part, "partId")?;
                if !self.seen.insert(format!("part/{id}/{part_id}")) || self.seen.len() > MAX_RECORDS {
                    return Err(Issue::Invalid);
                }
                match field(part, "type") {
                    Some("text") if part["synthetic"] != true && part["ignored"] != true => {
                        let visible = visible(part["text"].as_str().ok_or(Issue::Invalid)?, &mut self.warnings);
                        self.bytes += visible.len();
                        if user {
                            text.push_str(&visible);
                        } else if !visible.is_empty() {
                            *self.preview.count.get_or_insert(0) += 1;
                            self.push(at, Record::Assistant { key: format!("archive/{id}/{part_id}").into(), text: visible })?;
                        }
                    }
                    Some("file") if user => {
                        if attachments.len() >= 64 {
                            return Err(Issue::Limit);
                        }
                        let path = field(part, "url").filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control) && !s.contains("://") && !s.starts_with("data:") && visible(s, &mut self.warnings) == *s);
                        if let Some(path) = path {
                            let media_type = field(part, "mime").filter(|s| s.len() <= 128 && !s.chars().any(char::is_control)).unwrap_or("application/octet-stream");
                            self.bytes += path.len() + 128;
                            attachments.push(Attachment { source: TargetPath { target: self.preview.file.target.clone(), path: path.into() }, media_type: media_type.into(), image: media_type.starts_with("image/") });
                        } else {
                            self.warnings += 1;
                            text.push_str(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"));
                        }
                    }
                    Some("tool") if !user => self.zcode_tool(at, part)?,
                    _ => {}
                }
            }
            if user && (!text.is_empty() || !attachments.is_empty()) {
                *self.preview.count.get_or_insert(0) += 1;
                self.push(at, Record::User { key: format!("archive/{id}").into(), text: text.into(), attachments })?;
            }
        }
        self.preview.size += bytes.len() as u64;
        Ok(last.filter(|_| more))
    }

    fn zcode_tool(&mut self, at: i64, part: &Value) -> Result<(), Issue> {
        let call = identifier(part, "callId")?;
        let state = &part["state"];
        let start = time(&state["startedAt"]).unwrap_or(at);
        let end = time(&state["completedAt"]).unwrap_or(start).max(start);
        let name = field(part, "tool").map(|s| visible(s, &mut self.warnings)).ok_or(Issue::Invalid)?;
        let operation = serde_json::json!({"id": call, "name": name, "input":state["input"]});
        self.tool(start, &operation, false, &Value::Null)?;
        let status = field(state, "status").ok_or(Issue::Invalid)?;
        let result = serde_json::json!({"id":call, "status":status, "output":state.get("output").or_else(|| state.get("error")), "is_error":status=="error"});
        self.tool(end, &result, true, &Value::Null)?;
        if let Some((_, Record::Result { result, .. })) = self.records.last_mut() {
            if state["completedAt"].is_number() && state["startedAt"].is_number() {
                result.duration_ms = Some((end - start) as u64);
            }
        }
        Ok(())
    }
}
