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
mod chain;
mod redaction;
use redaction::visible;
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
            preview: Preview {
                lineage: Default::default(),
                provider,
                file,
                title: String::new(),
                date: None,
                at_ms: 0,
                last_activity_ms: 0,
                count: Some(0),
                model: None,
                size,
                damaged: false,
                source: HistorySource { session: "".into(), directory: String::new(), profile, agent: None },
            },
            records: Vec::new(),
            seen: HashSet::new(),
            lines: 0,
            mirror: None,
            warnings: 0,
            bytes: 0,
            mixed: false,
            metadata_seen: false,
            explicit_title: false,
            chain: Default::default(),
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

fn rollout_session(path: &str) -> Option<&str> {
    let name = path.strip_suffix(".jsonl")?.rsplit(['/', '\\']).next().filter(|s| rollout(s))?;
    Some(&name[name.len() - 36..])
}

fn uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() })
}

pub(crate) fn timestamp(s: &str) -> Option<i64> {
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

fn injected_context(mut text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    while !text.is_empty() {
        let tag = if text.starts_with("# AGENTS.md instructions for ") {
            let Some((_, rest)) = text.split_once("<INSTRUCTIONS>") else { return false };
            text = rest;
            "INSTRUCTIONS"
        } else {
            let Some((tag, rest)) = text.strip_prefix('<').and_then(|s| s.split_once('>')) else { return false };
            if !matches!(tag, "environment_context" | "permissions instructions" | "skills_instructions" | "turn_aborted" | "collaboration_mode" | "subagent_notification") {
                return false;
            }
            text = rest;
            tag
        };
        let Some((_, rest)) = text.split_once(&format!("</{tag}>")) else { return false };
        text = rest.trim_start();
    }
    true
}

fn exit_code(v: &Value) -> Option<i32> {
    let number = |x: &Value| i32::try_from(x.as_i64()?).ok();
    if let Some(code) = number(&v["exit_code"]).or_else(|| number(&v["output"]["metadata"]["exit_code"])) {
        return Some(code);
    }
    let output = field(v, "output")?;
    if output.starts_with('{') {
        if let Ok(data) = serde_json::from_str::<Value>(output) {
            return number(&data["metadata"]["exit_code"]).or_else(|| number(&data["exit_code"]));
        }
    }
    output.lines().take(6).take_while(|line| !line.starts_with("Output:")).find_map(|line| line.strip_prefix("Process exited with code ").or_else(|| line.strip_prefix("Exit code: "))?.trim().parse().ok())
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    Prompt,
    Answer,
    Service,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub at_ms: Option<i64>,
    pub kind: EntryKind,
}

impl Format {
    pub fn entry(self, line: &[u8]) -> Result<Entry, Issue> {
        let raw: Value = serde_json::from_slice(line).map_err(|_| Issue::Invalid)?;
        let record = field(&raw, "type").ok_or(Issue::Invalid)?;
        let kind = match self {
            Self::Claude => {
                let message = &raw["message"];
                let answers = message["content"].as_array().is_some_and(|parts| !parts.is_empty() && parts.iter().all(|part| part["type"] == "tool_result"));
                if (record == "user" || message["role"] == "user") && raw["isMeta"] != true && !answers {
                    EntryKind::Prompt
                } else if record == "assistant" && message["role"] == "assistant" {
                    EntryKind::Answer
                } else {
                    EntryKind::Other
                }
            }
            Self::Codex => {
                let payload = &raw["payload"];
                let item = field(payload, "type").unwrap_or_default();
                let injected = || payload["content"].as_array().is_some_and(|parts| !parts.is_empty() && parts.iter().all(|part| field(part, "text").is_some_and(|text| injected_context(text.trim()))));
                match (record, item) {
                    ("event_msg", "user_message" | "task_started" | "turn_started") => EntryKind::Prompt,
                    ("event_msg", "agent_message" | "task_complete" | "turn_complete") => EntryKind::Answer,
                    ("event_msg", "token_count") => EntryKind::Service,
                    ("response_item", _) if payload["role"] == "user" && !injected() => EntryKind::Prompt,
                    ("response_item", "message") if payload["role"] == "assistant" => EntryKind::Answer,
                    _ => EntryKind::Other,
                }
            }
            _ => return Err(Issue::Invalid),
        };
        let at_ms = field(&raw, "timestamp").or_else(|| field(&raw["payload"], "timestamp")).and_then(timestamp);
        Ok(Entry { at_ms, kind })
    }
}

pub struct Parser {
    wire: agents::Wire,
    format: Format,
    preview: Preview,
    records: Vec<(i64, Record)>,
    seen: HashSet<String>,
    lines: u64,
    mirror: Option<(usize, bool)>,
    warnings: u32,
    bytes: usize,
    mixed: bool,
    metadata_seen: bool,
    explicit_title: bool,
    chain: chain::Chain,
}

impl Parser {
    fn activity(&mut self, raw: &Value) -> i64 {
        let at = match self.format {
            Format::Kimi => raw["time"].as_i64().filter(|n| (1..=253402300799999).contains(n)),
            Format::Codex => field(raw, "timestamp").or_else(|| field(&raw["payload"], "timestamp")).and_then(timestamp),
            _ => field(raw, "timestamp").and_then(timestamp),
        }
        .unwrap_or_default();
        self.preview.last_activity_ms = self.preview.last_activity_ms.max(at);
        at
    }

    pub fn observe_tail(&mut self, line: &[u8]) -> bool {
        if line.len() > LINE_LIMIT {
            return false;
        }
        serde_json::from_slice::<Value>(line).is_ok_and(|raw| self.activity(&raw) > 0)
    }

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
        let at = self.activity(&raw);
        let kind = field(&raw, "type").unwrap_or_default();
        if self.preview.provider.is_acp() {
            return self.agent_line(kind, &raw);
        }
        let codex = self.format == Format::Codex;
        let v = if codex { &raw["payload"] } else { &raw };
        if !codex {
            if v["isSidechain"] == true || field(v, "teamName").is_some() {
                return Ok(());
            }
            self.chain.track(v, kind, self.records.len(), self.preview.count.unwrap_or_default(), &mut self.warnings)?;
        }
        if !codex || kind == "session_meta" {
            let source = &mut self.preview.source;
            if codex {
                if self.metadata_seen {
                    return Ok(());
                }
                self.metadata_seen = true;
                let spawn = &v["source"]["subagent"]["thread_spawn"];
                let lineage = &mut self.preview.lineage;
                let parent = field(spawn, "parent_thread_id").or_else(|| field(&v["source"]["subagent"], "parent_thread_id")).filter(|id| uuid(id));
                if let Some(id) = parent {
                    lineage.parent = Some(id.into());
                }
                if let Some(id) = field(v, "forked_from_id").or_else(|| field(v, "forked_from")).filter(|id| uuid(id)) {
                    lineage.forked_from = Some(id.into());
                }
            }
            let id = field(v, if codex { "id" } else { "sessionId" });
            if codex && id.is_none_or(|id| !uuid(id)) {
                self.mixed = true;
            }
            if let Some(id) = id.filter(|s| uuid(s)) {
                if source.session.as_str().is_empty() {
                    source.session = id.into();
                } else if source.session.as_str() != id {
                    self.mixed = true;
                }
            }
            if source.directory.is_empty() {
                if let Some(path) = field(v, "cwd").filter(|p| visible(p, &mut self.warnings) == *p) {
                    source.directory = short(path, 1024);
                }
            }
            if source.agent.is_none() {
                source.agent = field(v, "agent_name")
                    .or_else(|| field(v, "agentName"))
                    .or_else(|| field(&v["source"]["subagent"]["thread_spawn"], "agent_nickname"))
                    .or_else(|| field(v, "agent_role"))
                    .or_else(|| field(v, "agentId"))
                    .and_then(|s| redaction::title(&visible(s, &mut self.warnings)));
            }
        }
        if self.preview.at_ms == 0 && at != 0 {
            self.preview.at_ms = at;
            self.preview.date = field(&raw, "timestamp").or_else(|| field(v, "timestamp")).and_then(|date| date.get(..10)).map(str::to_owned);
        }
        if let Some(title) =
            field(v, "customTitle").or_else(|| field(v, "thread_name")).or_else(|| (!codex && v["isCompactSummary"] != true && v["subtype"] != "compact_boundary").then(|| field(v, "summary")).flatten()).and_then(|s| redaction::title(&visible(s, &mut self.warnings)))
        {
            self.preview.title = title;
            self.explicit_title = true;
        }
        let msg = if codex { v } else { &v["message"] };
        if let Some(model) = field(msg, "model").filter(|s| !s.starts_with('<') && s.len() < 128 && !crate::credential(s)) {
            self.preview.model = Some(short(model, 128));
        }
        let event = codex && kind == "event_msg";
        let event_role = if event {
            use syntra_core::event::WorkerStatus;
            match field(v, "type") {
                Some("user_message") => Some("user"),
                Some("agent_message") => Some("assistant"),
                other => {
                    match other {
                        Some("task_complete" | "turn_complete") => self.preview.lineage.outcome = Some(WorkerStatus::Completed),
                        Some("turn_aborted") => self.preview.lineage.outcome = Some(WorkerStatus::Stopped),
                        Some("task_started" | "turn_started") => self.preview.lineage.outcome = None,
                        Some("error") => self.preview.lineage.outcome = Some(WorkerStatus::Failed),
                        _ => {}
                    }
                    return Ok(());
                }
            }
        } else {
            None
        };
        if codex && kind != "response_item" && !event || !codex && !matches!(kind, "user" | "assistant") {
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
        let role = event_role.or_else(|| field(msg, "role")).unwrap_or(kind);
        if !matches!(role, "user" | "assistant") || v["isMeta"] == true {
            return Ok(());
        }
        let native = if codex { field(v, "id") } else { field(v, "uuid") };
        let ident = native.map(|s| short(s, 256)).unwrap_or_else(|| format!("line-{}", self.lines));
        let key = format!("archive/{role}/{ident}");
        if !self.seen.insert(key.clone()) {
            return Ok(());
        }
        let mut text = if event { field(msg, "message") } else { msg["content"].as_str() }.unwrap_or_default().to_owned();
        let mut has_image = false;
        let mut attachments = if event && role == "user" { self.references(v)? } else { Vec::new() };
        let mut missing = false;
        if let Some(parts) = msg["content"].as_array() {
            for (index, part) in parts.iter().enumerate() {
                match field(part, "type").unwrap_or_default() {
                    "text" | "input_text" | "output_text" => {
                        if let Some(s) = field(part, "text") {
                            text.push_str(s);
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
                            missing = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        if codex && !event && role == "user" && injected_context(text.trim()) && !has_image && attachments.is_empty() {
            return Ok(());
        }
        let mut text = visible(&text, &mut self.warnings);
        if event && role == "user" && !self.explicit_title {
            if let Some(title) = redaction::title(&text) {
                self.preview.title = title;
                self.explicit_title = true;
            }
        }
        if missing {
            text.push_str(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"));
        }
        if codex {
            if let Some((index, _)) = self.mirror.take().filter(|(_, prior)| *prior != event) {
                if let Some((when, record)) = self.records.get_mut(index) {
                    match record {
                        Record::User { text: prior, attachments: files, .. } if role == "user" && (same_prompt(&text, prior) || same_prompt(prior, &text)) => {
                            append_refs(files, attachments)?;
                            if *when == 0 {
                                *when = at;
                            }
                            return Ok(());
                        }
                        Record::Assistant { text: prior, .. } if role == "assistant" && *prior == text => {
                            if *when == 0 {
                                *when = at;
                            }
                            return Ok(());
                        }
                        _ => {}
                    }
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
            self.preview.title = redaction::title(&text).unwrap_or_default();
        }
        self.bytes += text.len() + attachments.len() * 128;
        *self.preview.count.get_or_insert(0) += 1;
        let record = if role == "user" { Record::User { key: key.into(), text: text.into(), attachments } } else { Record::Assistant { key: key.into(), text } };
        if codex {
            self.mirror = Some((self.records.len(), event));
        }
        self.push(at, record)
    }

    fn references(&mut self, event: &Value) -> Result<Vec<Attachment>, Issue> {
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
        Ok(refs)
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
            let output = field(v, "output").or_else(|| field(v, "content")).map(|s| visible(s, &mut self.warnings));
            self.bytes += output.as_ref().map_or(0, String::len);
            let exit_code = exit_code(v);
            let failed = exit_code.is_some_and(|code| code != 0) || v["is_error"] == true || v["success"] == false || !v["error"].is_null() || data["interrupted"] == true;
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
            } else if self.format == Format::Claude || images != 0 || exit_code == Some(0) || v["success"] == true || v["status"] == "completed" {
                OperationStatus::Succeeded
            } else {
                OperationStatus::Unknown
            };
            Record::Result { key, result: OperationResult { streams: None, output: output.map(Into::into), status, exit_code, duration_ms: None, changes: vec![], error: None } }
        } else {
            let mut title = short(field(v, "name").unwrap_or("Tool"), 128);
            if self.format == Format::Codex {
                if let Some(namespace) = field(v, "namespace").and_then(|s| s.strip_prefix("mcp__")).filter(|s| !s.is_empty()) {
                    title = format!("{}/{title}", short(namespace, 96));
                }
            }
            let kind = match title.as_str() {
                "Bash" | "exec_command" | "shell" | "shell_command" | "write_stdin" => OperationKind::Command,
                "Read" | "read_file" | "view_image" => OperationKind::Read,
                "list_dir" => OperationKind::List,
                "grep_files" => OperationKind::Search,
                "send_input" | "send_message" => OperationKind::AgentMessage,
                "wait" | "wait_agent" | "close_agent" => OperationKind::TaskControl,
                "Edit" | "apply_patch" => OperationKind::Edit,
                "Agent" | "Task" | "spawn_agent" => OperationKind::SpawnAgent,
                _ => OperationKind::Tool,
            };
            let input = field(v, "arguments").map(|s| redaction::arguments(s, &mut self.warnings)).or_else(|| v.get("input").map(|obj| redaction::input(obj.clone(), &mut self.warnings)));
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
        let session = self.preview.source.session.as_str();
        let matching = session == source.session.as_str() || session.is_empty() && self.format == Format::Codex && rollout_session(&self.preview.file.path) == Some(source.session.as_str());
        !self.mixed && matching && self.preview.source.directory == source.directory && self.preview.source.profile == source.profile
    }

    pub fn has_title(&self) -> bool {
        !self.preview.title.is_empty()
    }

    pub fn preview_directory(&self) -> Option<&str> {
        let directory = &self.preview.source.directory;
        (!directory.is_empty() && (!self.preview.provider.is_acp() || self.preview.count != Some(0))).then_some(directory)
    }

    pub fn content_bytes(&self) -> usize {
        self.bytes
    }

    pub fn segment(mut self) -> Result<Archive, Issue> {
        self.validate()?;
        Ok(Archive { preview: self.preview, records: self.records, warnings: self.warnings, agents: Vec::new() })
    }

    pub fn finish_preview(mut self, complete: bool) -> Result<Preview, Issue> {
        if !complete && self.format == Format::Claude && self.preview.source.session.as_str().is_empty() {
            let file = self.preview.file.path.rsplit(['/', '\\']).next().and_then(|s| s.strip_suffix(".jsonl")).filter(|id| uuid(id)).ok_or(Issue::Invalid)?;
            self.preview.source.session = file.into();
        }
        self.validate()?;
        if !complete {
            self.preview.count = None;
        }
        Ok(self.preview)
    }

    fn validate(&mut self) -> Result<(), Issue> {
        if self.format == Format::Codex && self.preview.source.session.as_str().is_empty() {
            self.preview.source.session = rollout_session(&self.preview.file.path).ok_or(Issue::Invalid)?.into();
            self.warnings += 1;
        }
        let key = self.preview.source.session.as_str();
        if self.mixed || key.is_empty() || !self.preview.file.path.ends_with(&self.format.suffix(key)) {
            return Err(Issue::Invalid);
        }
        if self.preview.provider.is_acp() {
            self.finish_agent()?;
        }
        if self.format == Format::Claude {
            self.select_chain();
        }
        self.preview.damaged = self.warnings > 0;
        self.preview.last_activity_ms = self.preview.last_activity_ms.max(self.preview.at_ms);
        Ok(())
    }

    pub fn import(self) -> Result<Archive, Issue> {
        let archive = self.segment()?;
        if archive.preview.count == Some(0) {
            return Err(Issue::Invalid);
        }
        Ok(archive)
    }
}
