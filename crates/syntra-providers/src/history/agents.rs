use super::*;

impl Format {
    pub fn suffix(self, session: &str) -> String {
        match self {
            Self::ZCode => format!("session/{session}"),
            Self::Antigravity => format!("antigravity/session/{session}"),
            Self::Kimi => format!("{session}/agents/main/wire.jsonl"),
            Self::Vibe => format!("{session}/messages.jsonl"),
            _ => format!("{session}.jsonl"),
        }
    }
}

fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.starts_with('.') && !s.ends_with(['.', ' ']) && !crate::acp::credentials(s)
}

pub(super) fn qwen_path(rest: &[&str], file: Option<&str>) -> bool {
    match rest {
        [project] => file.is_none() && safe_name(project),
        [project, "chats"] => safe_name(project) && file.is_none_or(uuid),
        _ => false,
    }
}

fn kimi_id(s: &str) -> bool {
    s.strip_prefix("session_").is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))) && safe_name(s)
}

pub(super) fn kimi_path(rest: &[&str], file: Option<&str>) -> bool {
    match rest {
        [project] => file.is_none() && safe_name(project),
        [project, id] | [project, id, "agents"] => file.is_none() && safe_name(project) && kimi_id(id),
        [project, id, "agents", "main"] => safe_name(project) && kimi_id(id) && matches!(file, None | Some("wire")),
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

fn parts(value: &Value, qwen: bool) -> String {
    let mut output = String::new();
    for part in value.as_array().into_iter().flatten() {
        if (qwen && part.get("thought").is_none_or(|v| v == false) || !qwen && part["type"] == "text") && part.get("functionCall").is_none() && part.get("functionResponse").is_none() {
            if let Some(text) = field(part, "text") {
                output.push_str(text);
            }
        }
    }
    output
}

#[derive(Default)]
pub(super) struct Wire {
    step: Option<Step>,
}

struct Step {
    id: String,
    text: String,
    at: i64,
    ended: bool,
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
        self.finish_step()?;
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
            parts(&msg["parts"], true)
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

    fn finish_step(&mut self) -> Result<(), Issue> {
        if let Some(step) = self.wire.step.take() {
            if step.ended {
                self.emit_text(false, &step.text, step.at)?;
            } else if !step.text.is_empty() {
                self.warnings += 1;
            }
        }
        Ok(())
    }

    fn kimi(&mut self, kind: &str, v: &Value) -> Result<(), Issue> {
        let millis = |key: &str| v[key].as_i64().filter(|n| (1..=253402300799999).contains(n));
        if self.preview.source.session.as_str().is_empty() {
            if kind != "metadata" || !matches!(field(v, "protocol_version"), Some("1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5")) {
                return Err(Issue::Invalid);
            }
            let id = self.preview.file.path.rsplit('/').nth(3).filter(|s| kimi_id(s)).ok_or(Issue::Invalid)?;
            self.preview.source.session = id.into();
            self.preview.at_ms = millis("created_at").ok_or(Issue::Invalid)?;
            self.preview.date = Some(date_utc(self.preview.at_ms));
            return Ok(());
        }
        let at = millis("time").unwrap_or(self.preview.at_ms);
        match kind {
            "metadata" | "agent.switched" | "context.clear" | "context.undo" | "context.undone" => return Err(Issue::Invalid),
            "config.update" if self.preview.source.directory.is_empty() => {
                if let Some(cwd) = field(v, "cwd").filter(|s| !crate::acp::credentials(s)) {
                    self.preview.source.directory = short(cwd, 1024);
                }
            }
            "context.append_message" | "agent.message.appended" | "human.agent.message.appended" => {
                let entry = &v["message"];
                let msg = if entry["role"].is_string() { entry } else { &entry["message"] };
                let user = match field(msg, "role") {
                    Some("user") => true,
                    Some("assistant") => false,
                    _ => return Ok(()),
                };
                if user {
                    self.finish_step()?;
                    if [entry, msg].into_iter().any(|e| field(&e["origin"], "kind").is_some_and(|s| s != "user")) {
                        return Ok(());
                    }
                } else {
                    self.wire.step = None;
                }
                self.emit_text(user, &parts(&msg["content"], false), at)?;
            }
            "context.append_loop_event" => {
                let e = &v["event"];
                match field(e, "type") {
                    Some("step.begin") => {
                        self.finish_step()?;
                        if let Some(id) = field(e, "uuid").filter(|s| s.len() <= 128) {
                            self.wire.step = Some(Step { id: id.into(), at, text: String::new(), ended: false });
                        }
                    }
                    Some("content.part") if e["part"]["type"] == "text" => {
                        if let Some(step) = self.wire.step.as_mut().filter(|s| !s.ended && e["stepUuid"] == s.id) {
                            let text = field(&e["part"], "text").unwrap_or_default();
                            if step.text.len() + text.len() > LINE_LIMIT {
                                return Err(Issue::Limit);
                            }
                            step.text.push_str(text);
                        }
                    }
                    Some("step.end") => {
                        if let Some(step) = self.wire.step.as_mut().filter(|s| e["uuid"] == s.id) {
                            step.ended = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }
}
