use super::*;

impl Format {
    pub fn suffix(self, session: &str) -> String {
        match self {
            Self::ZCode => format!("session/{session}"),
            Self::Antigravity => format!("antigravity/session/{session}"),
            Self::Kimi => kimi::suffix(session),
            Self::Vibe => format!("{session}/messages.jsonl"),
            _ => format!("{session}.jsonl"),
        }
    }
}

pub(super) fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.starts_with('.') && !s.ends_with(['.', ' ']) && !crate::acp::credentials(s)
}

pub(super) fn qwen_path(rest: &[&str], file: Option<&str>) -> bool {
    match rest {
        [project] => file.is_none() && safe_name(project),
        [project, "chats"] => safe_name(project) && file.is_none_or(uuid),
        _ => false,
    }
}

fn vibe_start(id: &str) -> Option<(String, i64)> {
    let mut parts = id.strip_prefix("session_")?.split('_');
    let (d, t, key) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || d.len() != 8 || t.len() != 6 || !d.bytes().chain(t.bytes()).all(|b| b.is_ascii_digit()) || key.len() != 8 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let date = format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]);
    let at = timestamp(&format!("{date}T{}:{}:{}Z", &t[..2], &t[2..4], &t[4..]))?;
    Some((date, at))
}

pub(super) fn vibe_path(rest: &[&str], file: Option<&str>) -> bool {
    matches!(rest,["session",id] if vibe_start(id).is_some()) && matches!(file, None | Some("messages"))
}

pub(super) fn date_utc(ms: i64) -> String {
    let day = ms.div_euclid(86_400_000) + 719468;
    let era = day.div_euclid(146097);
    let offset = day.rem_euclid(146097);
    let year = (offset - offset / 1460 + offset / 36524 - offset / 146096) / 365;
    let ordinal = offset - (365 * year + year / 4 - year / 100);
    let month = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * month + 2) / 5 + 1;
    let y = year + era * 400 + i64::from(month >= 10);
    let m = if month < 10 { month + 3 } else { month - 9 };
    format!("{y:04}-{m:02}-{d:02}")
}

fn clean(text: &str) -> String {
    if crate::acp::credentials(text) {
        syntra_core::phrase!("[Sensitive field omitted]", "[Конфиденциальное поле скрыто]").into()
    } else {
        text.replace(['\u{1e}', '\u{1f}'], "")
    }
}

fn parts(value: &Value) -> String {
    let mut output = String::new();
    for part in value.as_array().into_iter().flatten() {
        if part.get("thought").is_none_or(|v| v == false) && part.get("functionCall").is_none() && part.get("functionResponse").is_none() {
            if let Some(text) = field(part, "text") {
                output.push_str(text);
            }
        }
    }
    output
}

impl Parser {
    pub(super) fn agent_line(&mut self, kind: &str, v: &Value) -> Result<(), Issue> {
        match self.format {
            Format::Qwen => self.qwen(kind, v),
            Format::Kimi => self.kimi(kind, v),
            Format::Vibe => self.vibe(v),
            _ => Err(Issue::Invalid),
        }
    }

    pub(super) fn finish_agent(&mut self) -> Result<(), Issue> {
        if self.format == Format::Kimi {
            return self.finish_kimi();
        }
        if self.mixed || self.preview.count == Some(0) {
            return Err(Issue::Invalid);
        }
        Ok(())
    }

    fn emit_text(&mut self, user: bool, text: &str, at: i64) -> Result<(), Issue> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let text = clean(text);
        if self.preview.title.is_empty() && user {
            self.preview.title = super::redaction::title(&text).unwrap_or_default();
        }
        self.bytes += text.len();
        *self.preview.count.get_or_insert(0) += 1;
        let key = format!("archive/text/{}", self.records.len()).into();
        let record = if user { Record::User { key, text: text.into(), attachments: vec![] } } else { Record::Assistant { key, text } };
        self.push(at, record)
    }

    fn qwen(&mut self, kind: &str, v: &Value) -> Result<(), Issue> {
        let session = field(v, "sessionId").filter(|id| uuid(id)).ok_or(Issue::Invalid)?;
        if self.preview.source.session.as_str().is_empty() {
            self.preview.source.session = session.into();
        } else if self.preview.source.session.as_str() != session {
            return Err(Issue::Invalid);
        }
        if v["isSidechain"] == true || matches!(field(v, "subtype"), Some("session_clear" | "rewind" | "managed_session_header_v1")) {
            return Err(Issue::Invalid);
        }
        let at = field(v, "timestamp").and_then(timestamp).unwrap_or_default();
        if self.preview.at_ms == 0 && at > 0 {
            self.preview.at_ms = at;
            self.preview.date = field(v, "timestamp").and_then(|s| s.get(..10)).map(str::to_owned);
        }
        if self.preview.source.directory.is_empty() {
            self.preview.source.directory = field(v, "cwd").filter(|s| !crate::acp::credentials(s)).map(|s| short(s, 1024)).unwrap_or_default();
        }
        if self.preview.lineage.parent.is_none() {
            self.preview.lineage.parent = field(v, "parentSessionId").filter(|s| uuid(s) && *s != session).map(Into::into);
        }
        if kind == "system" && v["subtype"] == "custom_title" {
            if let Some(title) = field(&v["systemPayload"], "customTitle") {
                self.preview.title = super::redaction::title(&clean(title)).unwrap_or_default();
            }
        }
        if kind == "tool_result" && v["provenance"] == "tool_result" && v["message"]["role"] == "user" {
            return self.qwen_tools(&v["message"], at, true);
        }
        let user = kind == "user";
        let mid_turn = user && v["subtype"] == "mid_turn_user_message";
        if (!user && kind != "assistant") || !mid_turn && !v["subtype"].is_null() || !v["provenance"].is_null() && v["provenance"] != if user { "real_user" } else { "assistant_output" } {
            return Ok(());
        }
        let id = field(v, "uuid").filter(|s| uuid(s)).ok_or(Issue::Invalid)?;
        if !self.seen.insert(id.into()) {
            return Ok(());
        }
        let msg = &v["message"];
        if user && msg["role"] != "user" || !user && msg["role"] != "model" {
            return Ok(());
        }
        let display = field(&v["systemPayload"], "displayText").filter(|_| user);
        let text = if let Some(display) = display {
            super::qwen::user_text(display, &mut self.warnings)
        } else if mid_turn {
            String::new()
        } else {
            parts(&msg["parts"])
        };
        let index = self.records.len();
        self.emit_text(user, &text, at)?;
        if user {
            for link in v["systemPayload"]["resourceLinks"].as_array().into_iter().flatten().filter(|link| link["type"] == "resource_link") {
                self.qwen_resource(index, at, id, link)?;
            }
        }
        let mut image_only = self.records.len() == index;
        for (index, part) in msg["parts"].as_array().into_iter().flatten().enumerate() {
            if part.get("thought").is_some_and(|v| v != false) || part.get("functionCall").is_some() || part.get("functionResponse").is_some() {
                continue;
            }
            if let Some(inline) = part.get("inlineData") {
                if let Some(image) = field(inline, "data").and_then(|data| crate::images::encoded(data, field(inline, "mimeType")?)) {
                    self.picture(at, format!("archive/image/{id}/{index}"), image, None)?;
                    if image_only {
                        *self.preview.count.get_or_insert(0) += 1;
                        image_only = false;
                    }
                } else {
                    self.warnings += 1;
                }
            }
        }
        if !user {
            self.qwen_tools(msg, at, false)?;
        }
        Ok(())
    }

    fn qwen_tools(&mut self, message: &Value, at: i64, result: bool) -> Result<(), Issue> {
        for part in message["parts"].as_array().into_iter().flatten().filter(|p| p.get("thought").is_none_or(|v| v == false)) {
            let item = &part[if result { "functionResponse" } else { "functionCall" }];
            let Some(id) = field(item, "id").filter(|id| id.len() <= 192 && !id.chars().any(char::is_control) && !crate::acp::credentials(id)) else { continue };
            if result && !self.seen.contains(&format!("false/archive/tool/{id}")) {
                continue;
            }
            let data = if result {
                let response = &item["response"];
                serde_json::json!({"id":id, "output":response["output"], "error":response["error"], "exit_code":response["exitCode"]})
            } else {
                let Some(name) = field(item, "name").filter(|s| !crate::acp::credentials(s)) else { continue };
                serde_json::json!({"id":id, "name":name, "input":item["args"]})
            };
            self.tool(at, &data, result, &Value::Null)?;
        }
        Ok(())
    }

    fn vibe(&mut self, v: &Value) -> Result<(), Issue> {
        if self.preview.source.session.as_str().is_empty() {
            let id = self.preview.file.path.rsplit('/').nth(1).ok_or(Issue::Invalid)?;
            let (date, at) = vibe_start(id).ok_or(Issue::Invalid)?;
            self.preview.source.session = id.into();
            self.preview.date = Some(date);
            self.preview.at_ms = at;
        }
        if v["injected"] == true || !v["context_boundary"].is_null() || !v["manual_shell"].is_null() {
            return Ok(());
        }
        let user = match field(v, "role") {
            Some("user") => true,
            Some("assistant") => false,
            _ => return Ok(()),
        };
        let text = if user { field(v, "input_text").or_else(|| field(v, "content")) } else { field(v, "content") };
        if let Some(text) = text {
            self.emit_text(user, text, self.preview.at_ms)?;
        }
        Ok(())
    }
}
