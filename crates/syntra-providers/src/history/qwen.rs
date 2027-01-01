use super::*;
use std::collections::HashMap;
use std::sync::Arc;
use syntra_core::history::Listing;
use syntra_core::target::PathStyle;

#[cfg(test)]
mod tests;

fn decode_path(raw: &str) -> Option<String> {
    let mut bytes = raw.bytes();
    let mut decoded = Vec::with_capacity(raw.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            let value = (high * 16 + low) as u8;
            if matches!(value, b'/' | b'\\') {
                return None;
            }
            decoded.push(value);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

fn encoded(raw: &str) -> bool {
    raw.contains('%') && raw.is_ascii() && !raw.contains([' ', '?', '#']) && decode_path(raw).is_some()
}

fn resource_path(uri: &str, style: PathStyle, name: Option<&str>) -> Option<String> {
    let raw = uri.strip_prefix("file://")?;
    if raw.len() > 3 * 4096 || raw.starts_with("//") {
        return None;
    }
    let named = name.filter(|name| raw.rsplit('/').next() == Some(*name));
    let literal = match style {
        PathStyle::Windows => !raw.starts_with('/'),
        PathStyle::Posix => named.is_some_and(|name| name.contains('%') || !encoded(raw)),
    };
    if raw.contains('?') && !(literal && style == PathStyle::Posix) || raw.contains('#') && !(literal && named.is_some()) {
        return None;
    }
    let path = if literal { raw.to_owned() } else { decode_path(raw)? };
    if path.len() > 4096 || path.ends_with(['/', '\\']) || path.chars().any(char::is_control) || path.split(['/', '\\']).any(|s| matches!(s, "." | "..")) || visible(&path, &mut 0) != path || crate::acp::credentials(&path) {
        return None;
    }
    match style {
        PathStyle::Windows => {
            let path = path.strip_prefix('/').unwrap_or(&path);
            if !matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()) || path[2..].contains(':') {
                return None;
            }
            Some(path.replace('/', "\\"))
        }
        PathStyle::Posix => (path.starts_with('/') && !path.contains([':', '\\'])).then_some(path),
    }
}

impl Parser {
    pub(super) fn qwen_resource(&mut self, index: usize, at: i64, id: &str, content: &Value) -> Result<(), Issue> {
        if index == self.records.len() {
            let key = format!("archive/message/{id}/attachments");
            if !self.seen.insert(key.clone()) {
                return Err(Issue::Invalid);
            }
            self.push(at, Record::User { key: key.into(), text: "".into(), attachments: vec![] })?;
            *self.preview.count.get_or_insert(0) += 1;
        }
        let Some((_, Record::User { text, attachments, .. })) = self.records.get_mut(index) else { return Err(Issue::Invalid) };
        let target = &self.preview.file.target;
        let Some(path) = field(content, "uri").and_then(|uri| resource_path(uri, target.path_style(), field(content, "name"))) else {
            self.warnings += 1;
            let note = syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]");
            if !text.ends_with(note) {
                *text = if text.is_empty() { note.into() } else { format!("{text}\n{note}").into() };
                self.bytes += note.len() + 1;
            }
            return if self.bytes > MAX_CONTENT { Err(Issue::Limit) } else { Ok(()) };
        };
        if attachments.iter().any(|a| a.source.path.as_ref() == path) {
            return Ok(());
        }
        let mime = field(content, "mimeType")
            .filter(|s| s.len() <= 128 && s.split_once('/').is_some_and(|(kind, sub)| !kind.is_empty() && !sub.is_empty() && !sub.contains('/')) && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'-' | b'.' | b'+' | b'_')))
            .unwrap_or("application/octet-stream");
        self.bytes += path.len() + mime.len() + 128;
        if attachments.len() >= 64 || self.bytes > MAX_CONTENT {
            return Err(Issue::Limit);
        }
        attachments.push(Attachment { source: TargetPath { target: target.clone(), path: path.into() }, media_type: mime.into(), image: mime.starts_with("image/") });
        Ok(())
    }
}

pub(super) fn user_text(text: &str, warnings: &mut u32) -> String {
    if !text.starts_with(crate::qwen::ASYNC_REPLY_START) {
        return visible(text, warnings);
    }
    if let Some((_, answer)) = crate::qwen::parse_async_reply(text).filter(|(_, answer)| !syntra_core::command::credential_marker(answer)) {
        return visible(&answer, warnings);
    }
    *warnings = warnings.saturating_add(1);
    syntra_core::phrase!("[Answer unavailable]", "[Ответ недоступен]").into()
}

fn token(value: &Value) -> Result<Option<String>, Issue> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if !s.is_empty() && s.len() <= 65536 && !s.chars().any(char::is_control) => Ok(Some(s.clone())),
        _ => Err(Issue::Invalid),
    }
}

fn preview(root: &TargetPath, profile: u64, cwd: &str, workspace: &str, row: &Value) -> Result<Preview, Issue> {
    let id = field(row, "sessionId").filter(|s| uuid(s)).ok_or(Issue::Invalid)?;
    if row["workspaceCwd"] != cwd || cwd.len() > 32768 || cwd.chars().any(char::is_control) || visible(cwd, &mut 0) != cwd {
        return Err(Issue::Invalid);
    }
    let file = TargetPath { target: root.target.clone(), path: format!("{}/@qwen/{workspace}/{id}.jsonl", root.path).into() };
    let mut result = Format::Qwen.preview(file, profile, 0).preview;
    result.source.session = id.into();
    result.source.directory = cwd.into();
    result.at_ms = field(row, "createdAt").and_then(timestamp).ok_or(Issue::Invalid)?;
    result.last_activity_ms = field(row, "updatedAt").and_then(timestamp).ok_or(Issue::Invalid)?;
    result.date = Some(agents::date_utc(result.at_ms));
    result.lineage.parent = field(row, "parentSessionId").filter(|s| uuid(s) && *s != id).map(Into::into);
    result.lineage.forked_from = field(&row["forkedFrom"], "sessionId").filter(|s| uuid(s) && *s != id).map(Into::into);
    let mut warnings = 0;
    result.title = field(row, "displayName").or_else(|| field(row, "title")).and_then(|s| redaction::title(&visible(s, &mut warnings))).unwrap_or_else(|| id.to_owned());
    result.damaged = warnings != 0;
    result.count = None;
    Ok(result)
}

pub fn page(root: &TargetPath, profile: u64, cwd: &str, workspace: &str, bytes: &[u8]) -> Result<(Listing, Option<String>), Issue> {
    if workspace.is_empty() || workspace.len() > 256 || !workspace.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return Err(Issue::Invalid);
    }
    let page: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
    let mut listing = Listing::default();
    for row in page["sessions"].as_array().ok_or(Issue::Invalid)? {
        match preview(root, profile, cwd, workspace, row) {
            Ok(preview) => listing.rows.push(Arc::new(preview)),
            Err(_) => listing.unreadable += 1,
        }
    }
    Ok((listing, token(&page["nextCursor"])?))
}

pub struct Replay {
    parser: Parser,
    last_user: Option<(String, usize)>,
    outputs: HashMap<String, String>,
    turns: HashMap<String, Option<i64>>,
    total: Option<usize>,
    snapshot: Option<String>,
    times: Option<(i64, i64)>,
    finished: bool,
}

impl Replay {
    pub fn new(row: &Preview) -> Self {
        let mut parser = Format::Qwen.preview(row.file.clone(), row.source.profile, 0);
        parser.preview = row.clone();
        parser.preview.count = Some(0);
        parser.warnings = u32::from(row.damaged);
        Self { parser, last_user: None, outputs: HashMap::new(), turns: HashMap::new(), total: None, snapshot: None, times: None, finished: false }
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<Value, Issue> {
        self.parser.bytes += bytes.len();
        if self.parser.bytes > MAX_CONTENT {
            return Err(Issue::Limit);
        }
        let page: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
        if page.get("workspaceCwd").is_some_and(|cwd| cwd != self.parser.preview.source.directory.as_str())
            || self.finished
            || page["v"] != 1
            || page["sessionId"] != self.parser.preview.source.session.as_str()
            || page["partial"] == true
            || !page["replayError"].is_null()
        {
            return Err(Issue::Invalid);
        }
        let times = (field(&page, "startTime").and_then(timestamp).ok_or(Issue::Invalid)?, field(&page, "lastUpdated").and_then(timestamp).ok_or(Issue::Invalid)?);
        if self.times.replace(times).is_some_and(|previous| previous != times) {
            return Err(Issue::Invalid);
        }
        Ok(page)
    }

    pub fn index(&mut self, bytes: &[u8]) -> Result<Option<(String, u32)>, Issue> {
        let page = self.decode(bytes)?;
        let snapshot = token(&page["snapshot"])?.ok_or(Issue::Invalid)?;
        let total = page["totalTurns"].as_u64().filter(|n| *n <= MAX_RECORDS as u64).ok_or(Issue::Invalid)? as usize;
        let initial = self.snapshot.is_none();
        if self.total.replace(total).is_some_and(|previous| previous != total) || self.snapshot.replace(snapshot.clone()).is_some_and(|previous| previous != snapshot) {
            return Err(Issue::Invalid);
        }
        let turns = page["turns"].as_array().ok_or(Issue::Invalid)?;
        let start = page["start"].as_u64().filter(|n| *n <= total as u64).ok_or(Issue::Invalid)? as usize;
        if initial && start > 0 && !turns.is_empty() && start + turns.len() == total && turns.iter().enumerate().all(|(i, turn)| turn["ordinal"] == start + i) {
            return Ok(Some((snapshot, 0)));
        }
        if start != self.turns.len() || turns.is_empty() && start < total || start + turns.len() > total {
            return Err(Issue::Invalid);
        }
        for turn in turns {
            let id = field(turn, "turnId").filter(|s| uuid(s)).ok_or(Issue::Invalid)?;
            if turn["ordinal"] != self.turns.len() || self.turns.insert(id.into(), field(turn, "timestamp").and_then(timestamp)).is_some() {
                return Err(Issue::Invalid);
            }
        }
        Ok((self.turns.len() < total).then_some((snapshot, self.turns.len() as u32)))
    }

    pub fn transcript(&mut self, bytes: &[u8]) -> Result<Option<String>, Issue> {
        let page = self.decode(bytes)?;
        let cursor = token(&page["nextCursor"])?;
        if page["hasMore"] != cursor.is_some() || self.total != Some(self.turns.len()) {
            return Err(Issue::Invalid);
        }
        for event in page["events"].as_array().ok_or(Issue::Invalid)? {
            if event["v"] != 1 || event["type"] != "session_update" || [event.get("sessionId"), event["data"].get("sessionId")].into_iter().flatten().any(|id| id != &page["sessionId"]) {
                return Err(Issue::Invalid);
            }
            self.update(&event["data"])?;
        }
        self.finished = cursor.is_none();
        Ok(cursor)
    }

    fn update(&mut self, data: &Value) -> Result<(), Issue> {
        let meta = &data["_meta"];
        let origin = &meta["qwenTranscript"];
        let source = origin["sourceRecordIds"][0].as_str().or_else(|| field(meta, "qwen.session.recordId")).filter(|s| uuid(s));
        let at = data["timestamp"].as_i64().or_else(|| meta["timestamp"].as_i64()).filter(|n| (1..=253402300799999).contains(n)).or_else(|| self.turns.get(source?).copied().flatten()).unwrap_or(self.parser.preview.at_ms);
        let parser = &mut self.parser;
        if let Some(model) = field(&meta["executionLifecycle"], "model").filter(|s| s.len() <= 256 && visible(s, &mut 0) == *s) {
            parser.preview.model = Some(model.into());
        }
        match field(data, "sessionUpdate") {
            Some(kind @ ("user_message_chunk" | "agent_message_chunk")) => {
                let content = &data["content"];
                if content["type"] == "text" && content["text"] == "" {
                    return Ok(());
                }
                if kind == "user_message_chunk" && content["type"] == "resource_link" {
                    if let Some(id) = source {
                        let index = self.last_user.as_ref().filter(|(previous, _)| previous == id).map_or(parser.records.len(), |(_, index)| *index);
                        self.last_user = Some((id.into(), index));
                        return parser.qwen_resource(index, at, id, content);
                    }
                }
                let identity = field(origin, "segmentId").filter(|id| id.len() <= 192 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')) && !crate::acp::credentials(id)).or(source).ok_or(Issue::Invalid)?;
                let key = format!("archive/message/{identity}");
                if !parser.seen.insert(key.clone()) {
                    return Err(Issue::Invalid);
                }
                *parser.preview.count.get_or_insert(0) += 1;
                if let Some(image) = crate::images::part(content) {
                    return parser.picture(at, key, image, None);
                }
                let text = if content["type"] == "text" {
                    let text = content["text"].as_str().ok_or(Issue::Invalid)?;
                    if kind == "user_message_chunk" {
                        user_text(text, &mut parser.warnings)
                    } else {
                        visible(text, &mut parser.warnings)
                    }
                } else {
                    parser.warnings += 1;
                    syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]").to_owned()
                };
                let record = if kind == "user_message_chunk" {
                    self.last_user = source.map(|id| (id.into(), parser.records.len()));
                    Record::User { key: key.into(), text: text.into(), attachments: vec![] }
                } else {
                    self.last_user = None;
                    Record::Assistant { key: key.into(), text }
                };
                parser.push(at, record)?;
            }
            Some("tool_call" | "tool_call_update") => {
                antigravity::tool(parser, data, &mut self.outputs, at)?;
            }
            Some("agent_thought_chunk" | "usage_update" | "session_info_update") => {}
            _ => parser.warnings += 1,
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Archive, Issue> {
        if !self.finished {
            return Err(Issue::Invalid);
        }
        self.parser.preview.size = self.parser.bytes as u64;
        self.parser.import()
    }
}
