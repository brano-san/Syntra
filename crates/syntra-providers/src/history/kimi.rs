use super::*;
use crate::acp::kimi::tools;
use syntra_core::{
    command::Answers,
    event::{AgentEvent, ApprovalRequest, PlanStatus, PlanStep, TurnUsage, UsageSource, WorkerStatus},
    phrase,
};

mod message;
mod replay;
mod state;
pub mod usage;
#[cfg(test)]
mod tests;
use message::Message;
pub use state::State;

const VERSION: (u32, u32) = (1, 5);
const OUTPUT: usize = 256 << 10;
const PAYLOAD: usize = 8 << 20;
const IMAGES: usize = 16;
const QUESTIONS: usize = 16;

#[derive(Debug)]
pub enum Action {
    Event(AgentEvent),
    Question { request: ApprovalRequest, reply: Reply },
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Answered(Answers),
    Dismissed,
    Withdrawn,
}

#[derive(Debug)]
pub struct Mark {
    pub before: usize,
    pub at_ms: i64,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spawn {
    pub agent: String,
    pub parent: Option<String>,
    pub operation: Option<NativeId>,
    pub title: String,
    pub role: Option<String>,
    pub status: WorkerStatus,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub summary: Option<String>,
}

#[derive(Default)]
pub struct Extras {
    pub marks: Vec<Mark>,
    pub spawns: Vec<Spawn>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Media<'a> {
    Blob { media_type: &'a str, hash: &'a str },
    File(&'a str),
}

fn digest_name(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn media(url: &str) -> Option<Media<'_>> {
    if let Some(reference) = url.strip_prefix("blobref:") {
        let (media_type, hash) = reference.split_once(';')?;
        return (media_type.starts_with("image/") && media_type.len() <= 128 && digest_name(hash)).then_some(Media::Blob { media_type, hash });
    }
    let id = url.strip_prefix("kimi-file://")?.split('?').next()?;
    id.strip_prefix("f_").is_some_and(digest_name).then_some(Media::File(id))
}

pub fn media_file<'a>(id: &str, meta: &'a Value) -> Option<(&'a str, &'a str)> {
    let name = field(meta, "key")?;
    let extension = name.strip_prefix(id)?;
    let plain = extension.is_empty() || extension.strip_prefix('.').is_some_and(|ext| (1..=8).contains(&ext.len()) && ext.bytes().all(|c| c.is_ascii_alphanumeric()));
    Some((name, field(meta, "mediaType")?)).filter(|(_, media_type)| plain && media_type.starts_with("image/") && media_type.len() <= 128)
}

pub(super) fn session_id(s: &str) -> bool {
    let plain = |id: &str| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'));
    s.strip_prefix("session_").or_else(|| s.strip_prefix("ses_")).is_some_and(plain) && agents::safe_name(s)
}

pub fn agent_id(s: &str) -> bool {
    s.strip_prefix("agent-").is_some_and(|n| (1..=64).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
}

pub(super) fn path(rest: &[&str], file: Option<&str>) -> bool {
    match rest {
        [project] => file.is_none() && agents::safe_name(project),
        [project, id] | [project, id, "agents"] => file.is_none() && agents::safe_name(project) && session_id(id),
        [project, id, "agents", "main"] => agents::safe_name(project) && session_id(id) && matches!(file, None | Some("wire")),
        _ => false,
    }
}

pub(super) fn suffix(session: &str) -> String {
    let (id, agent) = session.split_once('/').unwrap_or((session, "main"));
    format!("{id}/agents/{agent}/wire.jsonl")
}

fn owner(file: &str) -> Option<String> {
    let mut parts = file.rsplit(['/', '\\']);
    let (agent, id) = (parts.nth(1)?, parts.nth(1)?);
    if !session_id(id) {
        return None;
    }
    match agent {
        "main" => Some(id.to_owned()),
        agent => agent_id(agent).then(|| format!("{id}/{agent}")),
    }
}

fn version(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

pub(super) fn millis(v: &Value, key: &str) -> Option<i64> {
    v[key].as_i64().filter(|n| (1..=253402300799999).contains(n))
}

fn owned(v: &Value, key: &str) -> Option<String> {
    field(v, key).map(|s| short(s, 256))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    input: u64,
    cached: Option<u64>,
    written: Option<u64>,
    output: u64,
    partial: bool,
}

impl Tokens {
    fn read(v: &Value) -> Option<Self> {
        if !v.is_object() {
            return None;
        }
        let count = |key: &str| v[key].as_u64();
        let (cached, written) = (count("inputCacheRead"), count("inputCacheCreation"));
        let (fresh, output) = (count("inputOther"), count("output"));
        let input = fresh.unwrap_or_default().saturating_add(cached.unwrap_or_default()).saturating_add(written.unwrap_or_default());
        let partial = matches!(field(v, "source"), Some("estimated" | "partial")) || fresh.is_none() || output.is_none();
        Some(Self { input, cached, written, output: output.unwrap_or_default(), partial })
    }

    fn add(self, next: Self) -> Self {
        let sum = |a: Option<u64>, b: Option<u64>| Some(a?.saturating_add(b?));
        Self { input: self.input.saturating_add(next.input), cached: sum(self.cached, next.cached), written: sum(self.written, next.written), output: self.output.saturating_add(next.output), partial: self.partial || next.partial }
    }

    fn total(self) -> u64 {
        self.input.saturating_add(self.output)
    }

    fn usage(self, source: UsageSource) -> TurnUsage {
        TurnUsage { input: Some(self.input), output: Some(self.output), cached_input: self.cached, cache_write: self.written, total: Some(self.total()), partial: self.partial, usage_source: Some(source), ..Default::default() }
    }
}

#[derive(Clone, Copy, Default)]
struct Spend {
    tokens: Option<Tokens>,
    missing: bool,
}

impl Spend {
    fn step(&mut self, usage: &Value) {
        match Tokens::read(usage) {
            Some(next) => self.add(next),
            None => self.missing = true,
        }
    }

    fn add(&mut self, next: Tokens) {
        self.tokens = Some(self.tokens.map_or(next, |sum| sum.add(next)));
    }

    fn sum(self) -> Option<Tokens> {
        self.tokens.map(|tokens| Tokens { partial: tokens.partial || self.missing, ..tokens })
    }
}

struct Entry {
    line: u64,
    at: i64,
    item: Item,
}

enum Item {
    Prompt { id: Option<String>, turn: Option<u64>, steer: bool, counts: bool },
    Injection(String),
    Hidden(String),
    Message(Message),
    Reply { id: Option<String>, text: String },
    Step { id: String, number: Option<u64> },
    Text { step: String, block: u64, text: String },
    StepEnd { id: String, reason: String, model: Option<String>, spend: Spend },
    Call(Box<Call>),
    Result(Box<Outcome>),
    Alias(String),
    Effort(String),
    TurnEnd { reason: String, message: String, code: String },
    Cancel,
    Denied(String),
    Background(String),
    Todo(Vec<PlanStep>),
    Compaction { automatic: bool },
    Clear,
    Undo(usize),
    Switch { branch: String, base: String, line: u64, paired: Option<u64> },
    Forked,
    Spawned { agent: String, parent: Option<String>, call: Option<String>, title: String, role: Option<String> },
    AgentEnd { agent: String, status: WorkerStatus, summary: Option<String> },
}

struct Call {
    key: String,
    id: Option<String>,
    name: String,
    kind: OperationKind,
    title: String,
    input: Option<String>,
    paths: Vec<String>,
    cwd: Option<String>,
    background: bool,
    changes: Vec<syntra_core::event::FileChange>,
    plan: Option<String>,
    questions: Vec<syntra_core::event::Question>,
}

struct Outcome {
    parent: Option<String>,
    id: Option<String>,
    output: String,
    failed: bool,
    duration_ms: Option<u64>,
    images: Vec<ImageSource>,
    answers: Option<Value>,
}

#[derive(Default)]
pub(super) struct Log {
    entries: Vec<Entry>,
    asked: bool,
    answered: bool,
    pub(super) newer: bool,
    automatic: bool,
    payload: usize,
    folder: String,
    described: bool,
    extras: Extras,
}

impl Parser {
    pub fn describe(&mut self, state: &State) {
        let (preview, log) = (&mut self.preview, &mut self.kimi);
        log.described = true;
        log.folder.clone_from(&state.folder);
        if !state.remote {
            preview.source.directory.clone_from(&state.folder);
        }
        if let Some(title) = &state.title {
            preview.title.clone_from(title);
            self.explicit_title = true;
        }
        if let Some(at) = state.created_ms {
            preview.at_ms = at;
            preview.date = Some(agents::date_utc(at));
        }
        preview.lineage.archived = state.archived;
        preview.lineage.client.clone_from(&state.client);
        preview.lineage.forked_from = state.forked_from.as_deref().map(Into::into);
        preview.lineage.parent = state.parent.as_deref().map(Into::into);
    }

    pub fn note_problem(&mut self) {
        self.warnings = self.warnings.saturating_add(1);
    }

    pub fn skip_line(&mut self) {
        self.lines += 1;
        self.note_problem();
    }

    pub(super) fn extras(&mut self) -> Extras {
        std::mem::take(&mut self.kimi.extras)
    }

    fn keep(&mut self, at: i64, weight: usize, item: Item) -> Result<(), Issue> {
        self.bytes += weight;
        if self.kimi.entries.len() >= MAX_RECORDS * 4 || self.bytes > MAX_CONTENT {
            return Err(Issue::Limit);
        }
        self.kimi.entries.push(Entry { line: self.lines, at, item });
        Ok(())
    }

    fn payload(&mut self, text: &str, limit: usize) -> String {
        let left = PAYLOAD.saturating_sub(self.kimi.payload).min(limit);
        if text.len() > left && left < limit {
            self.note_problem();
        }
        let text = tools::capped(text, left);
        self.kimi.payload += text.len();
        text
    }

    fn fitting(&mut self, images: &mut Vec<ImageSource>) {
        let before = images.len();
        images.retain(|image| {
            let weight = message::weight(image);
            let fits = self.kimi.payload + weight <= PAYLOAD;
            self.kimi.payload += if fits { weight } else { 0 };
            fits
        });
        self.warnings = self.warnings.saturating_add((before - images.len()) as u32);
    }

    fn identify(&mut self) -> Result<(), Issue> {
        if self.preview.source.session.as_str().is_empty() {
            self.preview.source.session = owner(&self.preview.file.path).ok_or(Issue::Invalid)?.into();
        }
        Ok(())
    }

    pub(super) fn kimi(&mut self, kind: &str, v: &Value) -> Result<(), Issue> {
        self.identify()?;
        let at = millis(v, "time").unwrap_or(self.preview.last_activity_ms.max(self.preview.at_ms));
        if kind == "metadata" {
            let needed = field(v, "min_protocol_version").or_else(|| field(v, "protocol_version")).and_then(version);
            if needed.is_some_and(|needed| needed > VERSION) {
                self.kimi.newer = true;
                return Err(Issue::Newer);
            }
            if let Some(created) = millis(v, "created_at").filter(|_| self.preview.at_ms == 0) {
                self.preview.at_ms = created;
                self.preview.date = Some(agents::date_utc(created));
            }
            return Ok(());
        }
        if matches!(kind, "agent.message.appended" | "human.agent.message.appended") {
            return self.mirrored(at, &v["message"]);
        }
        let user = kind == "context.append_message" && v["message"]["role"] == "user";
        if user && !self.kimi.asked {
            self.kimi.asked = true;
            self.kimi.entries.retain(|entry| !matches!(entry.item, Item::Message(_)));
        } else if !user && matches!(kind, "context.append_message" | "context.append_loop_event") && !self.kimi.answered {
            self.kimi.answered = true;
            self.kimi.entries.retain(|entry| !matches!(entry.item, Item::Reply { .. }));
        }
        match kind {
            "context.append_message" => self.message(at, &v["message"]),
            "context.append_loop_event" => self.loop_event(at, &v["event"]),
            "profile.bind" | "config.update" => self.configured(at, v),
            "turn.prompt" | "turn.steer" => {
                let origin = &v["origin"];
                let id = owned(v, "promptId").or_else(|| owned(v, "messageId")).or_else(|| v["promptIds"][0].as_str().map(|s| short(s, 256)));
                let empty = kind == "turn.prompt" && v["trigger"].is_null() && v["promptId"].is_null() && v["input"].as_array().is_none_or(Vec::is_empty);
                let counts = message::typed(origin) && v["trigger"] != "continue" && !empty;
                self.keep(at, 64, Item::Prompt { id, turn: v["turnId"].as_u64(), steer: kind == "turn.steer", counts })
            }
            "turn.ended" => {
                let error = &v["error"];
                let message = field(error, "message").map(|s| tools::capped(s, 4096)).unwrap_or_default();
                self.keep(at, 64, Item::TurnEnd { reason: owned(v, "reason").unwrap_or_default(), message, code: owned(error, "code").unwrap_or_default() })
            }
            "turn.cancel" => self.keep(at, 0, Item::Cancel),
            "usage.record" if v["usageScope"] == "turn" => match owned(v, "model") {
                Some(model) => self.keep(at, 32, Item::Alias(model)),
                None => Ok(()),
            },
            "permission.record_approval_result" if v["result"]["decision"] == "rejected" => match owned(v, "toolCallId") {
                Some(call) => self.keep(at, 64, Item::Denied(call)),
                None => Ok(()),
            },
            "tools.update_store" if v["key"] == "todo" => {
                let steps: Vec<_> = v["value"].as_array().into_iter().flatten().take(256).filter_map(step).collect();
                let weight = steps.iter().map(|step| step.text.len() + 32).sum();
                self.keep(at, weight, Item::Todo(steps))
            }
            "full_compaction.begin" => {
                self.kimi.automatic = v["source"] == "auto";
                Ok(())
            }
            "context.apply_compaction" => {
                let automatic = self.kimi.automatic;
                self.keep(at, 0, Item::Compaction { automatic })
            }
            "context.clear" => self.keep(at, 0, Item::Clear),
            "context.undo" => self.keep(at, 0, Item::Undo(v["count"].as_u64().and_then(|n| n.try_into().ok()).unwrap_or_default())),
            "agent.switched" => match (owned(v, "branch"), owned(&v["base"], "branch"), v["base"]["line"].as_u64()) {
                (Some(branch), Some(base), Some(line)) => self.keep(at, 64, Item::Switch { branch, base, line, paired: v["legacyUndoLine"].as_u64() }),
                _ => Ok(()),
            },
            "forked" => self.keep(at, 0, Item::Forked),
            "task.started" if v["info"]["detached"] == true => match owned(&v["info"], "parentToolCallId") {
                Some(call) => self.keep(at, 64, Item::Background(call)),
                None => Ok(()),
            },
            "subagent.spawned" => {
                let Some(agent) = owned(v, "subagentId").filter(|id| agent_id(id)) else { return Ok(()) };
                let title = visible(&tools::capped(field(v, "description").unwrap_or_default(), 2048), &mut self.warnings);
                self.keep(at, 256, Item::Spawned { agent, parent: owned(v, "parentAgentId").filter(|id| agent_id(id)), call: owned(v, "parentToolCallId"), title, role: owned(v, "subagentName") })
            }
            "subagent.completed" | "subagent.failed" | "subagent.cancelled" => {
                let Some(agent) = owned(v, "subagentId") else { return Ok(()) };
                let status = match kind {
                    "subagent.completed" => WorkerStatus::Completed,
                    "subagent.failed" => WorkerStatus::Failed,
                    _ => WorkerStatus::Stopped,
                };
                let summary = field(v, "resultSummary").or_else(|| field(v, "error")).map(|s| visible(&tools::capped(s, 8192), &mut self.warnings));
                self.keep(at, summary.as_ref().map_or(0, String::len), Item::AgentEnd { agent, status, summary })
            }
            _ => Ok(()),
        }
    }

    fn configured(&mut self, at: i64, v: &Value) -> Result<(), Issue> {
        if let Some(cwd) = field(v, "cwd").or_else(|| field(&v["environmentDisclosure"], "cwd")).filter(|s| !crate::acp::credentials(s)) {
            if self.kimi.folder.is_empty() {
                self.kimi.folder = short(cwd, 1024);
            }
            if !self.kimi.described && self.preview.source.directory.is_empty() {
                self.preview.source.directory = short(cwd, 1024);
            }
        }
        if let Some(model) = owned(v, "modelAlias") {
            self.keep(at, 32, Item::Alias(model))?;
        }
        if let Some(effort) = owned(v, "thinkingEffort") {
            self.keep(at, 32, Item::Effort(effort))?;
        }
        Ok(())
    }

    fn loop_event(&mut self, at: i64, e: &Value) -> Result<(), Issue> {
        match field(e, "type") {
            Some("step.begin") => match owned(e, "uuid") {
                Some(id) => self.keep(at, 64, Item::Step { id, number: e["step"].as_u64() }),
                None => Ok(()),
            },
            Some("content.part") if e["part"]["type"] == "text" => {
                let (Some(step), Some(text)) = (owned(e, "stepUuid"), field(&e["part"], "text")) else { return Ok(()) };
                self.keep(at, text.len() + 64, Item::Text { step, block: e["block"].as_u64().unwrap_or_default(), text: text.to_owned() })
            }
            Some("step.end") => match owned(e, "uuid") {
                Some(id) => {
                    let mut spend = Spend::default();
                    spend.step(&e["usage"]);
                    self.keep(at, 64, Item::StepEnd { id, reason: owned(e, "finishReason").unwrap_or_default(), model: owned(e, "model"), spend })
                }
                None => Ok(()),
            },
            Some("tool.call") => self.call(at, e),
            Some("tool.result") => self.outcome(at, owned(e, "parentUuid"), owned(e, "toolCallId"), &e["result"]),
            _ => Ok(()),
        }
    }

    fn call(&mut self, at: i64, e: &Value) -> Result<(), Issue> {
        let id = owned(e, "toolCallId").or_else(|| owned(e, "id"));
        let Some(key) = owned(e, "uuid").or_else(|| id.clone()) else {
            self.note_problem();
            return Ok(());
        };
        let function = &e["function"];
        let name = field(e, "name").or_else(|| field(function, "name")).map_or_else(|| "Tool".to_owned(), |name| short(name, 256));
        let args = [&e["args"], &e["arguments"], &function["arguments"]].into_iter().find(|v| !v.is_null()).unwrap_or(&Value::Null);
        let parsed = args.as_str().and_then(|text| serde_json::from_str::<Value>(text).ok());
        let raw = parsed.as_ref().unwrap_or(args);
        let display = &e["display"];
        let mut update = serde_json::json!({"rawInput": raw});
        let path = field(display, "path").or_else(|| field(raw, "path")).filter(|path| path.len() <= 8192 && !path.chars().any(char::is_control));
        if let Some(path) = path {
            update["locations"] = serde_json::json!([{"path": path}]);
            let (before, after) = match (&display["before"], &display["after"]) {
                (Value::String(before), Value::String(after)) => (Some(before), Some(after)),
                _ if name == "Edit" => match (&raw["old_string"], &raw["new_string"]) {
                    (Value::String(before), Value::String(after)) => (Some(before), Some(after)),
                    _ => (None, None),
                },
                _ => (None, None),
            };
            if let (Some(before), Some(after)) = (before, after) {
                update["content"] = serde_json::json!([{"type": "diff", "path": path, "oldText": before, "newText": after}]);
            }
        }
        let paths: Vec<String> = path.map(str::to_owned).into_iter().collect();
        let kind = tools::kind(&name, &update, None);
        let mut changes = tools::bounded(tools::changes(&name, &update));
        for change in &mut changes {
            let Some(diff) = &change.diff else { continue };
            if self.kimi.payload + diff.len() > PAYLOAD {
                change.diff = None;
                self.warnings = self.warnings.saturating_add(1);
            } else {
                self.kimi.payload += diff.len();
                change.diff = Some(visible(diff, &mut self.warnings).into());
            }
        }
        let title = visible(&tools::title(&name, raw, &paths), &mut self.warnings);
        let input = tools::input(kind, raw).map(|text| if kind == OperationKind::Command { visible(&text, &mut self.warnings) } else { redaction::input(raw.clone(), &mut self.warnings) });
        let input = input.map(|text| self.payload(&text, OUTPUT));
        let cwd = field(display, "cwd").or_else(|| field(raw, "cwd")).filter(|cwd| cwd.len() <= 8192 && !cwd.chars().any(char::is_control) && !crate::acp::credentials(cwd)).map(str::to_owned);
        let plan = (name == "ExitPlanMode").then(|| field(display, "plan").or_else(|| field(raw, "plan"))).flatten().filter(|plan| !plan.trim().is_empty());
        let plan = plan.map(|plan| visible(&tools::capped(plan.trim_end(), OUTPUT), &mut self.warnings));
        let questions = if name == "AskUserQuestion" { message::questions(&raw["questions"], &mut self.warnings) } else { Vec::new() };
        let weight = title.len() + input.as_ref().map_or(0, String::len) + changes.iter().filter_map(|c| c.diff.as_ref()).map(|diff| diff.len()).sum::<usize>() + plan.as_ref().map_or(0, String::len) + 256;
        let background = raw["run_in_background"] == true;
        self.keep(at, weight, Item::Call(Box::new(Call { key, id, name, kind, title, input, paths, cwd, background, changes, plan, questions })))
    }

    fn outcome(&mut self, at: i64, parent: Option<String>, id: Option<String>, result: &Value) -> Result<(), Issue> {
        let output = result.get("output").or_else(|| result.get("content")).unwrap_or(&Value::Null);
        let (text, mut images) = match output {
            Value::String(text) => (text.clone(), Vec::new()),
            _ => {
                let images = output.as_array().into_iter().flatten().filter_map(message::picture).take(IMAGES).collect();
                let wrapper = |text: &str| text.starts_with("<image path=") || text == "</image>";
                let parts: Vec<_> = output.as_array().into_iter().flatten().filter(|part| part["type"] == "text").filter_map(|part| field(part, "text")).filter(|text| !wrapper(text)).collect();
                (parts.join("\n"), images)
            }
        };
        self.fitting(&mut images);
        let answers = serde_json::from_str::<Value>(&text).ok().map(|mut v| v["answers"].take()).filter(Value::is_object);
        let text = visible(&text, &mut self.warnings);
        let output = self.payload(&text, OUTPUT);
        let duration_ms = result["durationMs"].as_f64().filter(|ms| (0. ..1e12).contains(ms)).map(|ms| ms.round() as u64);
        let weight = output.len() + images.iter().map(message::weight).sum::<usize>() + 128;
        self.keep(at, weight, Item::Result(Box::new(Outcome { parent, id, output, failed: result["isError"] == true, duration_ms, images, answers })))
    }

    fn message(&mut self, at: i64, m: &Value) -> Result<(), Issue> {
        let id = owned(m, "id");
        match field(m, "role") {
            Some("user") => {
                let briefing = self.preview.source.session.as_str().contains('/') && m["origin"]["kind"] == "system_trigger" && m["origin"]["name"] == "subagent";
                if let Some(mut message) = Message::read(m, id.clone(), briefing, &self.preview.file.target, &mut self.warnings) {
                    self.fitting(&mut message.images);
                    return self.keep(at, message.weight(), Item::Message(message));
                }
                let origin = &m["origin"];
                match (field(origin, "kind"), owned(origin, "ownerPromptId"), id) {
                    (Some("injection"), Some(owner), _) => self.keep(at, 64, Item::Injection(owner)),
                    (_, _, Some(id)) => self.keep(at, 64, Item::Hidden(id)),
                    _ => Ok(()),
                }
            }
            Some("assistant") => {
                let text = message::text(&m["content"]);
                if !text.trim().is_empty() {
                    self.keep(at, text.len() + 64, Item::Reply { id, text })?;
                }
                for call in m["toolCalls"].as_array().into_iter().flatten() {
                    self.call(at, call)?;
                }
                Ok(())
            }
            Some("tool") => self.outcome(at, None, owned(m, "toolCallId"), m),
            _ => Ok(()),
        }
    }

    fn mirrored(&mut self, at: i64, entry: &Value) -> Result<(), Issue> {
        let m = if entry["role"].is_string() { entry } else { &entry["message"] };
        if [entry, m].into_iter().any(|e| !message::typed(&e["origin"])) {
            return Ok(());
        }
        let text = message::text(&m["content"]);
        match field(m, "role") {
            Some("user") if !self.kimi.asked => match Message::read(m, None, false, &self.preview.file.target, &mut self.warnings) {
                Some(message) => self.keep(at, message.weight(), Item::Message(message)),
                None => Ok(()),
            },
            Some("assistant") if !self.kimi.answered && !text.trim().is_empty() => self.keep(at, text.len() + 64, Item::Reply { id: None, text }),
            _ => Ok(()),
        }
    }
}

fn step(item: &Value) -> Option<PlanStep> {
    let status = match field(item, "status") {
        Some("done" | "completed") => PlanStatus::Done,
        Some("in_progress") => PlanStatus::Active,
        _ => PlanStatus::Pending,
    };
    Some(PlanStep { text: tools::capped(field(item, "title").or_else(|| field(item, "content"))?, 4096), status })
}

pub fn newer() -> &'static str {
    phrase!("This conversation was saved by a newer Kimi Code version that Syntra cannot read yet. Update Syntra.", "Этот чат сохранён более новой версией Kimi Code, которую Syntra пока не читает. Обновите Syntra.")
}
