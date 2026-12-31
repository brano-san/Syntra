use super::{field, injected_context, timestamp, Format, Issue};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    Prompt,
    Command,
    Started,
    Answer,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Turn {
    Closed,
    Unclear,
    Open,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub at_ms: Option<i64>,
    pub kind: EntryKind,
    pub turn: Option<Turn>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Activity {
    pub prompts: u32,
    pub steps: u32,
    pub turn: Option<Turn>,
    command: bool,
}

impl Activity {
    pub fn observe(&mut self, entry: Entry) {
        match entry.kind {
            EntryKind::Prompt => {
                self.prompts += 1;
                self.command = false;
            }
            EntryKind::Command => self.command = true,
            EntryKind::Started => {}
            EntryKind::Answer | EntryKind::Other if self.steps == 0 => return,
            EntryKind::Answer if self.command => {
                self.prompts += 1;
                self.command = false;
            }
            EntryKind::Answer | EntryKind::Other => {}
        }
        if entry.kind != EntryKind::Other || entry.turn.is_some() {
            self.steps += 1;
        }
        self.turn = entry.turn.or(self.turn);
    }
}

fn claude(raw: &Value, record: &str) -> (EntryKind, Option<Turn>) {
    use EntryKind::*;
    if raw["isSidechain"] == true || field(raw, "teamName").is_some() {
        return (Other, None);
    }
    let message = &raw["message"];
    let content = &message["content"];
    let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
    if record == "user" || message["role"] == "user" {
        if !parts.is_empty() && parts.iter().all(|part| part["type"] == "tool_result") {
            return (Other, Some(Turn::Open));
        }
        if raw["isMeta"] == true || raw["isCompactSummary"] == true {
            return (Other, None);
        }
        let text = content.as_str().or_else(|| parts.iter().find_map(|part| field(part, "text"))).unwrap_or_default().trim_start();
        let starts = |tags: &[&str]| tags.iter().any(|tag| text.starts_with(tag));
        if starts(&["[Request interrupted by user", "<local-command-stdout>", "<local-command-stderr>", "<bash-stdout>", "<bash-stderr>"]) {
            return (Other, Some(Turn::Closed));
        }
        if starts(&["<local-command-caveat>"]) {
            return (Other, None);
        }
        if starts(&["<command-name>", "<command-message>", "<bash-input>", "<task-notification>"]) {
            return (Command, Some(Turn::Unclear));
        }
        return (Prompt, Some(Turn::Open));
    }
    if record == "assistant" && message["role"] == "assistant" {
        if message["model"] == "<synthetic>" {
            return (Other, Some(Turn::Closed));
        }
        let turn = match message["stop_reason"].as_str() {
            Some("tool_use" | "pause_turn") => Turn::Open,
            Some(_) => Turn::Closed,
            None if parts.iter().any(|part| part["type"] == "tool_use") => Turn::Open,
            None => Turn::Unclear,
        };
        return (Answer, Some(turn));
    }
    (Other, (record == "system" && raw["subtype"] == "turn_duration").then_some(Turn::Closed))
}

fn codex(raw: &Value, record: &str) -> (EntryKind, Option<Turn>) {
    use EntryKind::*;
    let payload = &raw["payload"];
    let injected = || payload["content"].as_array().is_some_and(|parts| !parts.is_empty() && parts.iter().all(|part| field(part, "text").is_some_and(|text| injected_context(text.trim()))));
    match (record, field(payload, "type").unwrap_or_default()) {
        ("event_msg", "user_message") => (Prompt, Some(Turn::Open)),
        ("event_msg", "task_started" | "turn_started") => (Started, Some(Turn::Open)),
        ("event_msg", "agent_message") => (Answer, None),
        ("event_msg", "task_complete" | "turn_complete" | "turn_aborted") => (Other, Some(Turn::Closed)),
        ("response_item", _) if payload["role"] == "user" && !injected() => (Prompt, Some(Turn::Open)),
        ("response_item", "message") if payload["role"] == "assistant" => (Answer, None),
        _ => (Other, None),
    }
}

impl Format {
    pub fn entry(self, line: &[u8]) -> Result<Entry, Issue> {
        let raw: Value = serde_json::from_slice(line).map_err(|_| Issue::Invalid)?;
        let record = field(&raw, "type").ok_or(Issue::Invalid)?;
        let (kind, turn) = match self {
            Self::Claude => claude(&raw, record),
            Self::Codex => codex(&raw, record),
            _ => return Err(Issue::Invalid),
        };
        let at_ms = field(&raw, "timestamp").or_else(|| field(&raw["payload"], "timestamp")).and_then(timestamp);
        Ok(Entry { at_ms, kind, turn })
    }
}
