use crate::{claude::ClaudeAdapter, codex::CodexAdapter, Adapter};
use serde_json::Value;
use std::collections::HashSet;
use syntra_core::{
    command::Attachment,
    event::{AcpAgent, ImageSource, Operation, OperationKind, OperationResult, OperationStatus, ProviderKind},
    history::{Archive, Preview, Record},
    ids::NativeId,
    records::HistorySource,
    target::TargetPath,
};

mod agents;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capability {
    Local { format: Format, resume: Resume },
    Unsupported { reason: &'static str },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resume {
    NewThread,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Claude,
    Codex,
    Qwen,
    Kimi,
    Vibe,
}

pub fn capability(provider: ProviderKind) -> Capability {
    match provider {
        ProviderKind::Acp(AcpAgent::Qwen) => Capability::Local { format: Format::Qwen, resume: Resume::NewThread },
        ProviderKind::Acp(AcpAgent::Kimi) => Capability::Local { format: Format::Kimi, resume: Resume::NewThread },
        ProviderKind::Acp(AcpAgent::Vibe) => Capability::Local { format: Format::Vibe, resume: Resume::NewThread },
        ProviderKind::Acp(_) => crate::acp::AcpAdapter::history(),
        ProviderKind::Claude => ClaudeAdapter::history(),
        ProviderKind::Codex => CodexAdapter::history(),
    }
}

use syntra_core::history::PAGE;
pub const LINE_LIMIT: usize = 8 << 20;
const MAX_RECORDS: usize = 32768;
const MAX_CONTENT: usize = 16 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Issue {
    Limit,
    Invalid,
}

impl Format {
    pub fn location(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            Self::Claude => ("CLAUDE_CONFIG_DIR", ".claude", &["projects"]),
            Self::Codex => ("CODEX_HOME", ".codex", &["sessions", "archived_sessions"]),
            Self::Qwen => ("QWEN_HOME", ".qwen", &["projects"]),
            Self::Kimi => ("KIMI_CODE_HOME", ".kimi-code", &["sessions"]),
            Self::Vibe => ("VIBE_HOME", ".vibe", &["logs/session"]),
        }
    }

    pub fn discover(self, relative: &str, directory: bool) -> bool {
        if relative.contains(['\\', ':']) || relative.split('/').any(|p| p.is_empty() || matches!(p, "." | "..") || p.chars().any(char::is_control)) {
            return false;
        }
        let mut parts = relative.split('/');
        let root = parts.next();
        let mut rest: Vec<_> = parts.collect();
        let file = if directory {
            None
        } else {
            let Some(name) = rest.pop().and_then(|n| n.strip_suffix(".jsonl")) else { return false };
            Some(name)
        };
        match (self, root) {
            (Self::Claude, Some("projects")) => rest.len() == 1 && file.is_none_or(uuid),
            (Self::Qwen, Some("projects")) => agents::qwen_path(&rest, file),
            (Self::Kimi, Some("sessions")) => agents::kimi_path(&rest, file),
            (Self::Vibe, Some("logs")) => agents::vibe_path(&rest, file),
            (Self::Codex, Some("archived_sessions")) => rest.is_empty() && file.is_some_and(rollout),
            (Self::Codex, Some("sessions")) => rest.len() <= 3 && rest.iter().zip([4, 2, 2]).all(|(p, width)| p.len() == width && p.bytes().all(|n| n.is_ascii_digit())) && file.is_none_or(|name| rest.len() == 3 && rollout(name)),
            _ => false,
        }
    }

    pub fn preview(self, file: TargetPath, profile: u64, size: u64) -> Parser {
        let provider = match self {
            Self::Claude => ProviderKind::Claude,
            Self::Codex => ProviderKind::Codex,
            Self::Qwen => ProviderKind::Acp(AcpAgent::Qwen),
            Self::Kimi => ProviderKind::Acp(AcpAgent::Kimi),
            Self::Vibe => ProviderKind::Acp(AcpAgent::Vibe),
        };
        Parser {
            format: self,
            preview: Preview { provider, file, title: String::new(), date: None, at_ms: 0, count: Some(0), model: None, size, damaged: false, source: HistorySource { session: "".into(), directory: String::new(), profile, agent: None } },
            records: Vec::new(),
            seen: HashSet::new(),
            lines: 0,
            pending: None,
            warnings: 0,
            bytes: 0,
            mixed: false,
            wire: Default::default(),
        }
    }

    pub fn page(self, offset: usize) -> std::ops::Range<usize> {
        offset..offset.saturating_add(PAGE)
    }
}

fn rollout(s: &str) -> bool {
    s.starts_with("rollout-") && s.get(s.len().saturating_sub(36)..).is_some_and(uuid)
}

fn uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() })
}

fn timestamp(s: &str) -> Option<i64> {
    let n = |start, end| s.get(start..end)?.parse::<i64>().ok();
    let (year, month, day, h, m, sec) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !s.is_ascii() || !matches!(s.as_bytes().get(10), Some(b'T')) || !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=days[month as usize - 1]).contains(&day) || !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return None;
    }
    let leap_days = |y: i64| y / 4 - y / 100 + y / 400;
    let d = (year - 1970) * 365 + leap_days(year - 1) - leap_days(1969) + days[..month as usize - 1].iter().sum::<i64>() + day - 1;
    let suffix = s.get(19..)?;
    let (fraction, offset) = if let Some(f) = suffix.strip_suffix('Z') {
        (f, 0)
    } else {
        let pos = s.len().checked_sub(6)?;
        let sign = match s.as_bytes()[pos] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let (oh, om) = (n(pos + 1, pos + 3)?, n(pos + 4, pos + 6)?);
        if oh >= 24 || om >= 60 || s.as_bytes()[pos + 3] != b':' {
            return None;
        }
        (s.get(19..pos)?, sign * (oh * 60 + om))
    };
    let ms = if fraction.is_empty() {
        0
    } else {
        let digits = fraction.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.bytes().take(3).zip([100, 10, 1]).map(|(b, k)| (b - b'0') as i64 * k).sum()
    };
    Some((((d * 24 + h) * 60 + m - offset) * 60 + sec) * 1000 + ms)
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v[k].as_str().filter(|s| !s.is_empty())
}

fn short(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

fn visible(s: &str) -> String {
    if crate::credential(s) {
        syntra_core::phrase!("[Sensitive field omitted]", "[Конфиденциальное поле скрыто]").into()
    } else {
        s.replace(['\u{1e}', '\u{1f}'], "")
    }
}

fn same_prompt(text: &str, expected: &str) -> bool {
    let placeholder = syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]");
    text.trim_start_matches(placeholder).trim_end_matches(placeholder).trim() == expected.trim()
}

fn append_refs(attachments: &mut Vec<Attachment>, refs: Vec<Attachment>) -> Result<(), Issue> {
    for file in refs {
        if !attachments.iter().any(|a| a.source == file.source) {
            if attachments.len() >= 64 {
                return Err(Issue::Limit);
            }
            attachments.push(file);
        }
    }
    Ok(())
}

pub struct Parser {
    wire: agents::Wire,
    format: Format,
    preview: Preview,
    records: Vec<(i64, Record)>,
    seen: HashSet<String>,
    lines: u64,
    pending: Option<(String, Vec<Attachment>)>,
    warnings: u32,
    bytes: usize,
    mixed: bool,
}

impl Parser {
    pub fn line(&mut self, line: &[u8]) -> Result<(), Issue> {
        self.lines += 1;
        if line.len() > LINE_LIMIT || self.lines > 1_000_000 || self.seen.len() > MAX_RECORDS {
            return Err(Issue::Limit);
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let Ok(raw) = serde_json::from_slice::<Value>(line) else {
            self.warnings += 1;
            return Ok(());
        };
        let kind = field(&raw, "type").unwrap_or_default();
        if self.preview.provider.is_acp() {
            return self.agent_line(kind, &raw);
        }
        let codex = self.format == Format::Codex;
        let v = if codex { &raw["payload"] } else { &raw };
        if !codex || kind == "session_meta" {
            let source = &mut self.preview.source;
            if let Some(id) = field(v, if codex { "id" } else { "sessionId" }).filter(|s| uuid(s)) {
                if source.session.as_str().is_empty() {
                    source.session = id.into();
                } else if source.session.as_str() != id {
                    self.mixed = true;
                }
            }
            if source.directory.is_empty() {
                if let Some(path) = field(v, "cwd") {
                    source.directory = short(path, 1024);
                }
            }
            if source.agent.is_none() {
                source.agent = field(v, "agent_name").or_else(|| field(v, "agentName")).or_else(|| field(v, "agent_role")).or_else(|| field(v, "agentId")).or_else(|| field(&v["source"]["subagent"]["thread_spawn"], "agent_nickname")).map(|s| short(s, 128));
            }
        }
        if let Some(date) = field(&raw, "timestamp").or_else(|| field(v, "timestamp")) {
            if let Some(at) = timestamp(date) {
                if self.preview.at_ms == 0 {
                    self.preview.at_ms = at;
                    self.preview.date = date.get(..10).map(str::to_owned);
                }
            }
        }
        let at = field(&raw, "timestamp").and_then(timestamp).unwrap_or_default();
        if let Some(title) = field(v, "customTitle").or_else(|| field(v, "thread_name")).or_else(|| field(v, "summary")) {
            self.preview.title = short(&visible(title), 100);
        }
        let msg = if codex { v } else { &v["message"] };
        if let Some(model) = field(msg, "model").filter(|s| !s.starts_with('<') && s.len() < 128 && !crate::credential(s)) {
            self.preview.model = Some(short(model, 128));
        }
        if codex && kind == "event_msg" && field(v, "type") == Some("user_message") {
            return self.references(v);
        }
        if codex && kind != "response_item" || !codex && !matches!(kind, "user" | "assistant") {
            return Ok(());
        }
        let item = field(msg, "type").unwrap_or_default();
        if codex && matches!(item, "function_call" | "custom_tool_call" | "function_call_output" | "custom_tool_call_output") {
            return self.tool(at, msg, item.ends_with("_output"), &Value::Null);
        }
        if codex && item == "image_generation_call" && msg["status"] == "completed" {
            if let Some(image) = field(msg, "result").and_then(|s| crate::images::encoded(s, "image/png")) {
                self.picture(at, format!("archive/generated/{}", self.lines), image, None)?;
            }
            return Ok(());
        }
        let role = field(msg, "role").unwrap_or(kind);
        if !matches!(role, "user" | "assistant") || v["isMeta"] == true {
            return Ok(());
        }
        let native = if codex { field(v, "id") } else { field(v, "uuid") };
        let ident = native.map(|s| short(s, 256)).unwrap_or_else(|| format!("line-{}", self.lines));
        let key = format!("archive/{role}/{ident}");
        if !self.seen.insert(key.clone()) {
            return Ok(());
        }
        let mut text = msg["content"].as_str().map(visible).unwrap_or_default();
        let mut has_image = false;
        let mut attachments = Vec::new();
        if let Some(parts) = msg["content"].as_array() {
            for (index, part) in parts.iter().enumerate() {
                match field(part, "type").unwrap_or_default() {
                    "text" | "input_text" | "output_text" => {
                        if let Some(s) = field(part, "text") {
                            text.push_str(&visible(s));
                        }
                    }
                    "tool_use" => self.tool(at, part, false, &Value::Null)?,
                    "tool_result" => self.tool(at, part, true, &v["toolUseResult"])?,
                    "image" | "input_image" | "document" => {
                        if let Some(image) = crate::images::part(part) {
                            let before = self.records.len();
                            self.picture(at, format!("{key}/image/{index}"), image, None)?;
                            has_image |= self.records.len() != before;
                            continue;
                        }
                        let path = field(part, "path").or_else(|| field(&part["source"], "path"));
                        if let Some(path) = path.filter(|p| p.len() <= 4096 && !p.contains("://") && !p.chars().any(char::is_control)) {
                            let media_type = field(&part["source"], "media_type").unwrap_or("application/octet-stream");
                            if attachments.len() >= 64 {
                                return Err(Issue::Limit);
                            }
                            self.bytes += path.len();
                            attachments.push(Attachment { source: TargetPath { target: self.preview.file.target.clone(), path: path.into() }, media_type: short(media_type, 128), image: media_type.starts_with("image/") });
                        } else {
                            self.warnings += 1;
                            text.push_str(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"));
                        }
                    }
                    _ => {}
                }
            }
        }
        if codex && role == "user" {
            if let Some((expected, refs)) = self.pending.take() {
                if same_prompt(&text, &expected) {
                    append_refs(&mut attachments, refs)?;
                } else {
                    self.warnings += 1;
                }
            }
        }
        if text.is_empty() && attachments.is_empty() {
            if has_image {
                *self.preview.count.get_or_insert(0) += 1;
            }
            return Ok(());
        }
        if self.preview.title.is_empty() && role == "user" {
            self.preview.title = short(text.trim().lines().next().unwrap_or_default(), 100);
        }
        self.bytes += text.len() + attachments.len() * 128;
        *self.preview.count.get_or_insert(0) += 1;
        let record = if role == "user" { Record::User { key: key.into(), text: text.into(), attachments } } else { Record::Assistant { key: key.into(), text } };
        self.push(at, record)
    }

    fn references(&mut self, event: &Value) -> Result<(), Issue> {
        if self.pending.take().is_some() {
            self.warnings += 1;
        }
        let mut refs = vec![];
        for (field, image) in [("local_images", true), ("local_audio", false)] {
            for path in event[field].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if refs.len() == 64 {
                    return Err(Issue::Limit);
                }
                if path.len() > 4096 || path.is_empty() || path.contains("://") || path.chars().any(char::is_control) {
                    self.warnings += 1;
                    continue;
                }
                self.bytes += path.len() + 128;
                if self.bytes > MAX_CONTENT {
                    return Err(Issue::Limit);
                }
                refs.push(Attachment { source: TargetPath { target: self.preview.file.target.clone(), path: path.into() }, media_type: if image { "image/*" } else { "audio/*" }.into(), image });
            }
        }
        if refs.is_empty() {
            return Ok(());
        }
        let expected = visible(field(event, "message").unwrap_or_default());
        if let Some((_, Record::User { text, attachments, .. })) = self.records.last_mut() {
            if same_prompt(text, &expected) {
                return append_refs(attachments, refs);
            }
        }
        self.pending = Some((expected, refs));
        Ok(())
    }

    fn picture(&mut self, at: i64, key: String, image: ImageSource, operation: Option<NativeId>) -> Result<(), Issue> {
        let ImageSource::Encoded { bytes, .. } = &image else { return Ok(()) };
        let weight = bytes.len() + key.len() + 128;
        if self.bytes.saturating_add(weight) > MAX_CONTENT {
            self.warnings += 1;
            return Ok(());
        }
        self.bytes += weight;
        self.push(at, Record::Image { key: key.into(), image, alt: String::new(), operation })
    }

    fn tool(&mut self, at: i64, v: &Value, result: bool, data: &Value) -> Result<(), Issue> {
        let Some(id) = field(v, "call_id").or_else(|| field(v, "tool_use_id")).or_else(|| field(v, "id")) else {
            self.warnings += 1;
            return Ok(());
        };
        let key: NativeId = format!("archive/tool/{}", short(id, 256)).into();
        if !self.seen.insert(format!("{result}/{}", key.as_str())) {
            return Ok(());
        }
        let record = if result {
            let output = field(v, "output").or_else(|| field(v, "content")).map(visible);
            self.bytes += output.as_ref().map_or(0, String::len);
            let failed = v["is_error"] == true || v["success"] == false || !v["error"].is_null() || data["interrupted"] == true;
            let mut images = 0;
            if !failed {
                let parts = v["content"].as_array().or_else(|| v["output"].as_array());
                for image in parts.into_iter().flatten().filter_map(crate::images::part).take(32) {
                    self.picture(at, format!("{}/image/{images}", key.as_str()), image, Some(key.clone()))?;
                    images += 1;
                }
                if images == 0 {
                    if let Some(image) = crate::images::claude_result(data) {
                        self.picture(at, format!("{}/image/0", key.as_str()), image, Some(key.clone()))?;
                        images = 1;
                    }
                }
            }
            let status = if failed {
                OperationStatus::Failed
            } else if self.format == Format::Claude || images != 0 {
                OperationStatus::Succeeded
            } else {
                OperationStatus::Unknown
            };
            Record::Result { key, result: OperationResult { streams: None, output: output.map(Into::into), status, exit_code: None, duration_ms: None, changes: vec![], error: None } }
        } else {
            let mut title = short(field(v, "name").unwrap_or("Tool"), 128);
            if self.format == Format::Codex {
                if let Some(namespace) = field(v, "namespace").and_then(|s| s.strip_prefix("mcp__")).filter(|s| !s.is_empty()) {
                    title = format!("{}/{title}", short(namespace, 96));
                }
            }
            let kind = match title.as_str() {
                "Bash" | "exec_command" | "shell" => OperationKind::Command,
                "Read" => OperationKind::Read,
                "Edit" | "apply_patch" => OperationKind::Edit,
                "Agent" | "Task" | "spawn_agent" => OperationKind::SpawnAgent,
                _ => OperationKind::Tool,
            };
            let input = field(v, "arguments").map(visible).or_else(|| v.get("input").map(|obj| visible(&obj.to_string())));
            self.bytes += input.as_ref().map_or(0, String::len);
            Record::Tool { key, operation: Operation { invocation: None, kind, title, input: input.map(Into::into), cwd: None, paths: vec![], background: false } }
        };
        self.push(at, record)
    }

    fn push(&mut self, at: i64, record: Record) -> Result<(), Issue> {
        if self.records.len() >= MAX_RECORDS || self.bytes > MAX_CONTENT {
            return Err(Issue::Limit);
        }
        self.records.push((at, record));
        Ok(())
    }

    pub fn matches_source(&self, source: &HistorySource) -> bool {
        !self.mixed && self.preview.source.session == source.session && self.preview.source.directory == source.directory && self.preview.source.profile == source.profile
    }

    pub fn finish_preview(mut self, complete: bool) -> Result<Preview, Issue> {
        self.validate()?;
        if !complete {
            self.preview.count = None;
        }
        Ok(self.preview)
    }

    fn validate(&mut self) -> Result<(), Issue> {
        let key = self.preview.source.session.as_str();
        if key.is_empty() || !self.preview.file.path.ends_with(&self.format.suffix(key)) {
            return Err(Issue::Invalid);
        }
        if self.preview.provider.is_acp() {
            self.finish_agent()?;
        }
        if self.pending.take().is_some() {
            self.warnings += 1;
        }
        self.preview.damaged = self.warnings > 0;
        if self.preview.title.is_empty() {
            self.preview.title = syntra_core::phrase!("Untitled conversation", "Чат без названия").into();
        }
        Ok(())
    }

    pub fn import(mut self) -> Result<Archive, Issue> {
        self.validate()?;
        if self.preview.count == Some(0) {
            return Err(Issue::Invalid);
        }
        Ok(Archive { preview: self.preview, records: self.records, warnings: self.warnings })
    }
}
