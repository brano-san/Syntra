use super::*;

const SNAPSHOT_LIMIT: usize = 256 << 10;
const TRUNCATED: &str = phrase!("Tool output truncated.", "Вывод инструмента сокращён.");

#[derive(PartialEq)]
pub(super) enum Source {
    Update,
    Redacted,
    Permission,
}

pub(super) struct Tool {
    pub key: NativeId,
    pub scope: Scope,
    pub operation: Operation,
    pub denied: bool,
    pub invalid_diff: bool,
    pub incomplete_input: bool,
    requested_diff: Vec<Value>,
    snapshot: Option<Arc<str>>,
    output_reset: bool,
    changes: Vec<FileChange>,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    streams: Option<CommandStreams>,
    hidden: bool,
}

pub(super) fn credentials(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let prefixed = ["bearer ", "bearer\t", "sk-", "ghp_", "github_pat_", "-----begin private key", "-----begin rsa private key", "-----begin openssh private key"];
    if prefixed.iter().any(|&prefix| text.match_indices(prefix).any(|(i, _)| i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric())) {
        return true;
    }
    let fields = ["authorization", "cookie", "password", "access_token", "refresh_token", "client_secret", "api_key", "api-key", "apikey"];
    fields.iter().any(|&field| text.match_indices(field).any(|(at, name)| text[at + name.len()..].trim_start_matches(['"', '\'', ' ', '\t']).starts_with([':', '='])))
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

fn directory(raw: &Value, root: &str, old: Option<&Operation>) -> Option<String> {
    let mut paths = DIRECTORIES.iter().filter_map(|&key| raw.get(key)).filter(|v| !v.is_null());
    let Some(value) = paths.next() else {
        return old.map_or_else(|| Some(root.into()), |op| op.cwd.clone());
    };
    let path = value.as_str()?;
    if paths.any(|other| other != value) || path.trim().is_empty() || path.contains(char::is_control) || crate::credential(path) || credentials(path) {
        return None;
    }
    let path = if config::absolute(path) {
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
    (path.len() <= 8192).then_some(path)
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
        (s.len() <= 64 << 10 && !crate::credential(&s) && !credentials(&s)).then(|| s.into())
    };
    let paths = if v["locations"].is_array() { items(&v["locations"]).iter().filter_map(|l| identifier(field(l, "path")).map(str::to_string)).take(32).collect() } else { old.map(|op| op.paths.clone()).unwrap_or_default() };
    let cwd = directory(&v["rawInput"], cwd, old);
    let title = if crate::credential(title) || credentials(title) { phrase!("Hidden tool input", "Параметры инструмента скрыты") } else { title };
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
    let path = field(diff, "path");
    if path.is_empty() || path.len() > 8192 || path.contains(char::is_control) || credentials(path) {
        return None;
    }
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

pub(super) fn changes(v: &Value) -> Vec<FileChange> {
    items(&v["content"]).iter().filter(|part| part["type"] == "diff").filter_map(|part| change(part, v["kind"] == "delete")).take(128).collect()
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
    let mut parts = items(&v["content"]).iter().filter(|p| p["type"] == "content" && p["content"]["type"] == "text").filter_map(|p| p["content"]["text"].as_str());
    let mut out = parts.next()?.to_string();
    for part in parts {
        out.push('\n');
        out.push_str(part);
    }
    Some(out.into())
}

impl Tool {
    fn output_budget(&self) -> usize {
        let paths = self.changes.iter().map(|change| change.path.len()).sum::<usize>();
        SNAPSHOT_LIMIT.saturating_sub(paths).max(TRUNCATED.len() + 1)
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
        if omitted {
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
        let permission = source == Source::Permission;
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
                Tool { key, operation, scope: scope.clone(), snapshot: None, output_reset: false, changes: vec![], denied: false, invalid_diff: false, incomplete_input: false, requested_diff: vec![], exit_code: None, duration_ms: None, streams: None, hidden: false },
            );
        }
        let tool = turn.tools.get_mut(raw)?;
        if tool.scope != scope {
            return None;
        }
        let key = tool.key.clone();
        let op = operation(self.agent, v, &self.spec.cwd.path, Some(&tool.operation));
        tool.incomplete_input |= source == Source::Redacted || !v["locations"].is_null() && v["locations"].as_array().is_none_or(|locations| locations.len() != op.paths.len()) || !v["rawInput"].is_null() && op.input.is_none();
        let mut changed = op.input != tool.operation.input || op.cwd != tool.operation.cwd || op.kind != tool.operation.kind || op.paths != tool.operation.paths;
        if op != tool.operation {
            tool.operation = op.clone();
            emit(out, AgentEvent::OperationUpdated { key: key.clone(), operation: op });
        }
        if v["content"].is_array() {
            let parsed = changes(v);
            let diffs = items(&v["content"]).iter().filter(|item| item["type"] == "diff");
            tool.invalid_diff |= parsed.len() != diffs.clone().count();
            if !parsed.is_empty() || items(&v["content"]).is_empty() {
                changed |= if tool.requested_diff.is_empty() { tool.changes != parsed } else { tool.requested_diff.iter().ne(diffs.clone()) };
                if permission && !tool.invalid_diff {
                    tool.requested_diff = diffs.cloned().collect();
                } else if changed {
                    tool.requested_diff.clear();
                }
            }
            if !permission && (!parsed.is_empty() || items(&v["content"]).is_empty() || tool.invalid_diff) {
                tool.changes = parsed;
            }
        }
        let revoke = changed || tool.invalid_diff || tool.incomplete_input;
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
            } else if snapshot.len() > tool.output_budget() {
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
        tool.limit_changes(out, session);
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
