use super::*;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::LazyLock;

const SNAPSHOT_LIMIT: usize = 256 << 10;
const PATH_PREVIEW: usize = 32;
pub(super) const HIDDEN_TEXT: &str = phrase!("Tool description hidden because it may contain credentials.", "Описание инструмента скрыто, так как может содержать данные входа.");
pub(super) const LARGE_TEXT: &str = phrase!("Tool description hidden because it is too large.", "Описание инструмента скрыто из-за большого размера.");
const TRUNCATED: &str = phrase!("Tool output truncated.", "Вывод инструмента сокращён.");

pub(super) fn digest(value: impl Hash) -> u64 {
    static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    HASHER.hash_one(value)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ToolDigest {
    title: Option<u64>,
    kind: Option<u64>,
    input: Option<u64>,
    locations: Option<u64>,
    content: Option<u64>,
    resolved: u64,
}

impl ToolDigest {
    pub fn raw(v: &Value) -> Self {
        let part = |name: &str| v.get(name).filter(|value| !value.is_null()).map(digest);
        Self { title: part("title"), kind: part("kind"), input: part("rawInput"), locations: part("locations"), content: part("content"), resolved: 0 }
    }

    fn merge(self, patch: Self, op: &Operation) -> Self {
        let array = |next: Option<u64>, old| next.or(old).filter(|&hash| hash != digest(Value::Array(Vec::new())));
        Self { title: patch.title.or(self.title), kind: patch.kind.or(self.kind), input: patch.input.or(self.input), locations: array(patch.locations, self.locations), content: array(patch.content, self.content), resolved: digest((op.kind, &op.cwd)) }
    }
}

pub(super) enum Source {
    Update,
    Redacted { original: ToolDigest, redacted_input: bool },
    Permission,
}

pub(super) struct Tool {
    pub key: NativeId,
    pub scope: Scope,
    pub operation: Operation,
    pub denied: bool,
    pub invalid_diff: bool,
    pub incomplete_input: bool,
    pub last_arguments: Option<Arc<str>>,
    pub hidden_paths: usize,
    pub additional_paths: Vec<String>,
    pub source_title: Option<String>,
    pub hidden_title: bool,
    pub description: Option<String>,
    pub partial_content: bool,
    digest: ToolDigest,
    preview: Option<Vec<FileChange>>,
    snapshot: Option<Arc<str>>,
    output_reset: bool,
    warned_diff: bool,
    changes: Vec<FileChange>,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    streams: Option<CommandStreams>,
    hidden: bool,
}

pub(super) fn credentials(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let prefixed = ["bearer ", "bearer\t", "sk-", "ghp_", "github_pat_", "-----begin private key", "-----begin rsa private key", "-----begin openssh private key"];
    let starts_word = |before: &str| !before.ends_with(|c: char| c.is_ascii_alphanumeric()) || ["\\n", "\\r", "\\t"].iter().any(|escape| before.ends_with(escape));
    if prefixed.iter().any(|&prefix| text.match_indices(prefix).any(|(i, _)| starts_word(&text[..i]))) {
        return true;
    }
    let fields = ["authorization", "cookie", "password", "access_token", "refresh_token", "client_secret", "api_key", "api-key", "apikey", "accesstoken", "refreshtoken", "clientsecret", "token"];
    fields.iter().any(|&field| {
        text.match_indices(field).any(|(at, name)| {
            let rest = &text[at + name.len()..];
            if field == "token" {
                let before = &text[..at];
                if let Some(prefix) = before.strip_suffix("--") {
                    if !prefix.is_empty() && !prefix.ends_with([' ', '\t', '\n', '"', '\'']) && !prefix.ends_with("\\n") && !prefix.ends_with("\\t") {
                        return false;
                    }
                    let argument = rest.strip_prefix("\",\"").filter(|_| prefix.ends_with("[\"") || prefix.ends_with(",\""));
                    let value = rest.strip_prefix('=').or_else(|| rest.strip_prefix(char::is_whitespace)).or_else(|| rest.strip_prefix("\\t")).or(argument);
                    let value = value.map(|v| v.trim_matches([' ', '\t', '\\', '"', '\'', '}', ']', ','])).unwrap_or_default();
                    return !value.is_empty() && !value.starts_with(['$', '<', '-']);
                }
                if before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-')) && !before.ends_with("\\n") && !before.ends_with("\\t") {
                    return false;
                }
                let Some(value) = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']).strip_prefix([':', '=']) else { return false };
                let literal = value.trim_start().trim_start_matches('\\');
                let Some(quote @ ('"' | '\'')) = literal.chars().next() else { return false };
                let Some((key, _)) = literal[1..].split_once(quote) else { return false };
                let key = key.trim_end_matches('\\');
                return key.len() >= 16 && !key.contains(char::is_whitespace) && key.bytes().any(|b| b.is_ascii_alphabetic()) && key.bytes().any(|b| b.is_ascii_digit());
            }
            let rest = rest.strip_prefix('s').unwrap_or(rest);
            let tail = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']);
            tail.starts_with([':', '=', '>'])
                || text[..at].ends_with('-') && (rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(['"', '\'']) || tail.starts_with(','))
                || text[..at].ends_with('"') && rest.starts_with('"')
                || rest.starts_with(" is ")
        })
    })
}

fn operation_kind(kind: &str) -> OperationKind {
    match kind {
        "read" => OperationKind::Read,
        "edit" | "move" => OperationKind::Edit,
        "delete" => OperationKind::Delete,
        "search" => OperationKind::Search,
        "execute" => OperationKind::Command,
        "fetch" => OperationKind::WebFetch,
        _ => OperationKind::Tool,
    }
}

pub(super) const DIRECTORIES: [&str; 3] = ["cwd", "directory", "workdir"];

fn location(path: &str) -> Option<&str> {
    (!path.is_empty() && path.len() <= 8192 && !path.contains(char::is_control) && !credentials(path)).then_some(path)
}

fn locations(v: &Value) -> impl Iterator<Item = &str> {
    items(&v["locations"]).iter().filter_map(|l| location(field(l, "path")))
}

fn command_text(raw: &Value) -> Option<&str> {
    raw["command"].as_str().or_else(|| raw.as_str()).filter(|s| !s.trim().is_empty())
}

fn directory(raw: &Value, root: &str, old: Option<&Operation>) -> Option<String> {
    if raw.is_null() {
        return old.map_or_else(|| Some(root.into()), |op| op.cwd.clone());
    }
    let mut directory = None;
    for value in DIRECTORIES.iter().filter_map(|&key| raw.get(key)).filter(|v| !v.is_null() && *v != "") {
        let path = location(value.as_str()?)?;
        if path.trim().is_empty() {
            return None;
        }
        let path = if config::absolute(path) || path.starts_with(['~', '$', '%']) {
            path.to_owned()
        } else {
            if path.starts_with('\\') || path.as_bytes().get(1) == Some(&b':') {
                return None;
            }
            let separator = if root.ends_with(['/', '\\']) {
                ""
            } else if root.contains('\\') {
                "\\"
            } else {
                "/"
            };
            format!("{root}{separator}{path}")
        };
        if path.len() > 8192 || directory.as_deref().is_some_and(|previous: &str| previous.trim_end_matches(['/', '\\']) != path.trim_end_matches(['/', '\\'])) {
            return None;
        }
        directory.get_or_insert(path);
    }
    if directory.is_some() {
        return directory;
    }
    if let (Some(command), Some(previous)) = (command_text(raw), old) {
        if previous.input.as_deref().is_some_and(|s| serde_json::from_str::<Value>(s).is_ok_and(|value| command_text(&value) == Some(command))) {
            return previous.cwd.clone();
        }
    }
    Some(root.to_owned())
}

fn operation(agent: AcpAgent, v: &Value, cwd: &str, old: Option<&Operation>) -> Operation {
    let meta = &v["_meta"];
    let named = match agent {
        AcpAgent::Qwen if meta["provenance"] != "mcp" => field(meta, "toolName"),
        AcpAgent::Vibe => field(meta, "effect_kind"),
        _ => "",
    };
    let kind = match (agent, named) {
        _ if v["kind"] == "execute" => OperationKind::Command,
        (AcpAgent::Qwen, "agent" | "Agent") | (AcpAgent::Vibe, "subagent") => OperationKind::SpawnAgent,
        (AcpAgent::Qwen | AcpAgent::Vibe, "web_search" | "WebSearch") => OperationKind::WebSearch,
        (AcpAgent::Qwen, "list_directory") => OperationKind::List,
        _ => v["kind"].as_str().map(operation_kind).or_else(|| old.map(|op| op.kind)).unwrap_or(OperationKind::Tool),
    };
    let title = v["title"].as_str().filter(|s| !s.is_empty()).or_else(|| old.map(|op| op.title.as_str())).unwrap_or("ACP");
    let input = if v["rawInput"].is_null() {
        old.and_then(|op| op.input.clone())
    } else {
        let s = v["rawInput"].to_string();
        (s.len() <= 64 << 10 && !credentials(&s)).then(|| s.into())
    };
    let paths = if v["locations"].is_array() { locations(v).take(PATH_PREVIEW).map(str::to_owned).collect() } else { old.map(|op| op.paths.clone()).unwrap_or_default() };
    let cwd = directory(&v["rawInput"], cwd, old);
    let title = if credentials(title) { phrase!("Hidden tool input", "Параметры инструмента скрыты") } else { title };
    let title = if agent == AcpAgent::Vibe && named == "skill" {
        identifier(field(meta, "skill_name")).map(|skill| format!("{} · {skill}", phrase!("Skill", "Навык")))
    } else if agent == AcpAgent::Qwen && meta["provenance"] == "mcp" {
        identifier(field(meta, "serverId")).filter(|_| v["title"].is_string()).map(|server| format!("MCP · {server} · {title}"))
    } else {
        None
    }
    .unwrap_or_else(|| title[..title.floor_char_boundary(2048)].into());
    Operation { kind, invocation: (kind == OperationKind::Command).then_some(Invocation::CommandLine), title, input, cwd, paths, background: false }
}

fn change(diff: &Value, deleted: bool) -> Option<FileChange> {
    let path = location(field(diff, "path"))?;
    let old = &diff["oldText"];
    if !old.is_null() && !old.is_string() {
        return None;
    }
    let new = diff["newText"].as_str()?;
    let kind = if deleted {
        ChangeKind::Delete
    } else if old.is_null() {
        ChangeKind::Add
    } else {
        ChangeKind::Modify
    };
    let old = old.as_str().unwrap_or_default();
    if credentials(old) || credentials(new) {
        return None;
    }
    let mut before = old.split_inclusive('\n');
    let mut after = new.split_inclusive('\n');
    let prefix = before.clone().zip(after.clone()).take_while(|(a, b)| a == b).count();
    for _ in 0..prefix {
        before.next();
        after.next();
    }
    let suffix = before.clone().rev().zip(after.clone().rev()).take_while(|(a, b)| a == b).count();
    let removed = before.clone().count() - suffix;
    let added = after.clone().count() - suffix;
    let start = prefix + 1;
    let mut patch = format!("@@ -{},{} +{},{} @@\n", if removed == 0 { prefix } else { start }, removed, if added == 0 { prefix } else { start }, added);
    for (sign, lines, count) in [('-', before, removed), ('+', after, added)] {
        for line in lines.take(count) {
            patch.push(sign);
            patch.push_str(line);
            if !line.ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n")
            }
        }
    }
    Some(FileChange { path: path.into(), kind, moved_to: None, added: added as u32, removed: removed as u32, diff: Some(patch.into()) })
}

fn changes(v: &Value, kind: OperationKind) -> Vec<FileChange> {
    items(&v["content"]).iter().filter(|part| part["type"] == "diff").filter_map(|part| change(part, kind == OperationKind::Delete)).take(128).collect()
}

fn text_part(part: &Value) -> Option<&str> {
    if part["type"] == "content" && part["content"]["type"] == "text" {
        part["content"]["text"].as_str()
    } else {
        None
    }
}

fn content_text(v: &Value) -> impl Iterator<Item = &str> {
    items(&v["content"]).iter().filter_map(text_part)
}

fn description(v: &Value) -> Option<String> {
    let mut text = String::new();
    for part in content_text(v) {
        if text.len() + part.len() + 1 > SNAPSHOT_LIMIT {
            return Some(LARGE_TEXT.into());
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(part);
    }
    if credentials(&text) {
        return Some(HIDDEN_TEXT.into());
    }
    (!text.trim().is_empty()).then_some(text)
}

fn output(v: &Value) -> Option<Arc<str>> {
    let raw = &v["rawOutput"];
    if let Some(text) = raw.as_str() {
        return Some(text.into());
    }
    let (stdout, stderr) = (raw["stdout"].as_str(), raw["stderr"].as_str());
    if stdout.is_some() || stderr.is_some() {
        return Some(format!("{}{}", stdout.unwrap_or_default(), stderr.unwrap_or_default()).into());
    }
    let mut parts = content_text(v);
    let mut out = parts.next()?.to_string();
    for part in parts {
        out.push('\n');
        out.push_str(part);
    }
    Some(out.into())
}

impl Tool {
    pub fn approval_changes(&self) -> &[FileChange] {
        self.preview.as_deref().unwrap_or(&self.changes)
    }

    fn update_content(&mut self, v: &Value, permission: bool) {
        let parts = items(&v["content"]);
        self.description = description(v);
        self.partial_content = !v["content"].is_array() || parts.iter().any(|part| part["type"] != "diff" && text_part(part).is_none());
        let parsed = changes(v, self.operation.kind);
        let diff_count = parts.iter().filter(|part| part["type"] == "diff").count();
        self.invalid_diff = parsed.len() != diff_count;
        if permission || !parts.is_empty() && diff_count == 0 {
            self.preview = Some(parsed);
        } else {
            self.preview = None;
            self.changes = parsed;
        }
    }

    fn output_budget(&self) -> usize {
        let paths = self.changes.iter().map(|change| change.path.len()).sum::<usize>();
        let diffs = self.changes.iter().filter_map(|change| change.diff.as_deref()).map(str::len).sum::<usize>();
        SNAPSHOT_LIMIT.saturating_sub(paths + diffs.min(SNAPSHOT_LIMIT / 2)).max(TRUNCATED.len() + 1)
    }

    fn limit_changes(&mut self, out: &mut Outbox, session: SessionId) {
        let mut available = SNAPSHOT_LIMIT - self.snapshot.as_ref().map_or(0, |s| s.len());
        let mut omitted = false;
        self.changes.retain(|change| {
            if change.path.len() > available {
                omitted = true;
                return false;
            }
            available -= change.path.len();
            true
        });
        for change in &mut self.changes {
            let size = change.diff.as_ref().map_or(0, |s| s.len());
            if size > available {
                change.diff = None;
                omitted = true;
            } else {
                available -= size;
            }
        }
        if omitted && self.preview.is_none() {
            self.invalid_diff = true;
        }
        if omitted && !self.warned_diff {
            self.warned_diff = true;
            out.emit(
                session,
                self.scope.clone(),
                AgentEvent::Notice {
                    severity: Severity::Warning, text: phrase!("Some file changes are too large to display in full.", "Некоторые изменения файлов слишком велики для полного показа.").into(), detail: None
                },
            );
        }
    }

    pub fn finish(self, status: OperationStatus) -> AgentEvent {
        let status = if self.denied && status != OperationStatus::Succeeded { OperationStatus::Denied } else { status };
        let changes = if status == OperationStatus::Succeeded { self.changes } else { vec![] };
        AgentEvent::OperationFinished { key: self.key, result: OperationResult { status, exit_code: self.exit_code, output: self.snapshot, changes, streams: self.streams, duration_ms: self.duration_ms, error: None } }
    }
}

impl AcpAdapter {
    pub(super) fn tool(&mut self, scope: Scope, v: &Value, source: Source, out: &mut Outbox) -> Option<NativeId> {
        let permission = matches!(source, Source::Permission);
        let raw = tool_id(field(v, "toolCallId"))?;
        if self.completed_tools.keys.contains(raw) {
            return None;
        }
        let turn = self.turn.as_mut()?;
        let session = self.session;
        let emit = |out: &mut Outbox, event| out.emit(session, scope.clone(), event);
        if !turn.tools.contains_key(raw) {
            if v["sessionUpdate"] == "tool_call_update" && !v["title"].is_string() {
                return None;
            }
            if turn.tools.len() >= 32 {
                self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
                return None;
            }
            let key = NativeId::unique();
            let operation = operation(self.agent, v, &self.spec.cwd.path, None);
            emit(out, AgentEvent::OperationStarted { key: key.clone(), operation: operation.clone() });
            turn.tools.insert(
                raw.into(),
                Tool {
                    key,
                    operation,
                    scope: scope.clone(),
                    snapshot: None,
                    output_reset: false,
                    warned_diff: false,
                    changes: vec![],
                    denied: false,
                    invalid_diff: false,
                    incomplete_input: false,
                    last_arguments: None,
                    hidden_paths: 0,
                    additional_paths: vec![],
                    source_title: None,
                    hidden_title: false,
                    description: None,
                    partial_content: false,
                    digest: ToolDigest::default(),
                    preview: None,
                    exit_code: None,
                    duration_ms: None,
                    streams: None,
                    hidden: false,
                },
            );
        }
        let tool = turn.tools.get_mut(raw)?;
        if tool.scope != scope {
            return None;
        }
        let key = tool.key.clone();
        let op = operation(self.agent, v, &self.spec.cwd.path, Some(&tool.operation));
        let patch = match source {
            Source::Redacted { original, .. } => original,
            _ => ToolDigest::raw(v),
        };
        let mut before = tool.digest;
        tool.digest = before.merge(patch, &op);
        if !v["rawInput"].is_null() && op.input.as_deref() != Some("{}") {
            tool.incomplete_input = op.input.is_none() || matches!(source, Source::Redacted { redacted_input: true, .. });
            tool.last_arguments.clone_from(&op.input);
        }
        if !v["locations"].is_null() {
            let mut size = 0;
            let extra: Vec<_> = locations(v)
                .skip(PATH_PREVIEW)
                .take_while(|path| {
                    size += path.len() + std::mem::size_of::<String>();
                    size <= SNAPSHOT_LIMIT
                })
                .map(str::to_owned)
                .collect();
            let hidden = v["locations"].as_array().map_or(1, |paths| paths.len() - op.paths.len() - extra.len());
            tool.additional_paths = extra;
            tool.hidden_paths = hidden;
        }
        let was_hidden = tool.hidden_title;
        if !v["title"].is_null() {
            let title = field(v, "title");
            let readable = !title.trim().is_empty() && title.len() <= SNAPSHOT_LIMIT && !title.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
            tool.source_title = (readable && !credentials(title)).then(|| title.to_owned());
            tool.hidden_title = tool.source_title.is_none() && v["title"] != "";
        }
        let progress = before.title != tool.digest.title
            && matches!(source, Source::Update)
            && v["sessionUpdate"] == "tool_call_update"
            && v["status"] == "in_progress"
            && op.kind == OperationKind::Command
            && !was_hidden
            && !tool.hidden_title
            && tool.source_title.is_some()
            && op.input.as_deref().is_some_and(|s| serde_json::from_str::<Value>(s).is_ok_and(|raw| command_text(&raw).is_some()));
        if progress {
            before.title = tool.digest.title;
        }
        let revoke = before != tool.digest || !progress && tool.operation.title != op.title;
        if op != tool.operation {
            tool.operation = op.clone();
            emit(out, AgentEvent::OperationUpdated { key: key.clone(), operation: op });
        }
        if !v["content"].is_null() {
            tool.update_content(v, permission);
        }
        if permission {
            let valid = !tool.invalid_diff && !tool.incomplete_input;
            if revoke {
                self.tool_closed(&key, out);
            }
            return valid.then_some(key);
        }
        if self.agent == AcpAgent::Qwen {
            tool.duration_ms = v["_meta"]["durationMs"].as_u64().or(tool.duration_ms);
        }
        let status = match field(v, "status") {
            "failed" if self.agent == AcpAgent::Qwen && v["_meta"]["wasCancelled"] == true => Some(OperationStatus::Cancelled),
            "completed" => Some(OperationStatus::Succeeded),
            "failed" => Some(OperationStatus::Failed),
            "cancelled" => Some(OperationStatus::Cancelled),
            _ => None,
        };
        let raw_output = &v["rawOutput"];
        if let Some(code) = raw_output["exitCode"].as_i64().or_else(|| raw_output["exit_code"].as_i64()).and_then(|code| i32::try_from(code).ok()) {
            tool.exit_code = Some(code);
        }
        if let Some(mut snapshot) = output(v).or_else(|| v["content"].is_array().then(|| Arc::from(""))) {
            let delta = self.agent == AcpAgent::Vibe && v["_meta"]["effect_kind"] == "shell" && v["sessionUpdate"] == "tool_call_update" && raw_output.is_null();
            if delta {
                if let Some(previous) = &tool.snapshot {
                    snapshot = format!("{previous}{snapshot}").into();
                }
            }
            tool.hidden = delta && tool.hidden || credentials(&snapshot);
            tool.streams = None;
            if tool.hidden {
                snapshot = phrase!("Tool output hidden because it may contain credentials.", "Вывод инструмента скрыт, так как может содержать данные входа.").into();
            } else if status.is_none() && snapshot.len() > tool.output_budget() {
                let end = snapshot.floor_char_boundary(tool.output_budget() - TRUNCATED.len() - 1);
                snapshot = format!("{}\n{TRUNCATED}", &snapshot[..end]).into();
            } else if let (Some(stdout), Some(_)) = (raw_output["stdout"].as_str(), raw_output["stderr"].as_str()) {
                tool.streams = Some(CommandStreams { stdout_end: stdout.len() as u64, stderr_start: stdout.len() as u64 });
            }
            if status.is_none() && !tool.output_reset {
                if let Some(chunk) = snapshot.strip_prefix(tool.snapshot.as_deref().unwrap_or_default()) {
                    if !chunk.is_empty() {
                        emit(out, AgentEvent::OperationOutput { key: key.clone(), chunk: chunk.into() });
                    }
                } else {
                    tool.output_reset = true
                }
            }
            tool.snapshot = Some(snapshot);
        }
        if status.is_none() {
            tool.limit_changes(out, session);
        }
        self.delegated_tool(v, out);
        let turn = self.turn.as_mut()?;
        if let Some(status) = status {
            let tool = turn.tools.remove(raw)?;
            self.completed_tools.insert(raw.into());
            self.end_delegation(&key, status, v, out);
            self.tool_closed(&key, out);
            emit(out, tool.finish(status));
            if status == OperationStatus::Succeeded {
                for image in items(&v["content"]).iter().filter_map(|p| crate::images::part(&p["content"])).take(16) {
                    emit(out, AgentEvent::ImageViewed { key: NativeId::unique(), operation: Some(key.clone()), image, alt: String::new() });
                }
            }
        } else if revoke {
            self.tool_closed(&key, out)
        }
        Some(key)
    }
}
