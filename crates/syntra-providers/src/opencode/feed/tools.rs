use super::*;

fn kind(name: &str) -> OperationKind {
    match name {
        "bash" | "shell" | "powershell" => OperationKind::Command,
        "edit" | "apply_patch" | "multiedit" => OperationKind::Edit,
        "write" => OperationKind::Create,
        "read" => OperationKind::Read,
        "glob" | "grep" | "codesearch" => OperationKind::Search,
        "list" => OperationKind::List,
        "websearch" => OperationKind::WebSearch,
        "webfetch" => OperationKind::WebFetch,
        "task" => OperationKind::SpawnAgent,
        _ => OperationKind::Tool,
    }
}

pub(super) fn diff(entry: &Value) -> Option<FileChange> {
    let path = entry["file"].as_str().or_else(|| entry["filePath"].as_str()).or_else(|| entry["filepath"].as_str())?.trim();
    if path.is_empty() || path.len() > 4096 || !safe(path) {
        return None;
    }
    let patch = entry["patch"].as_str().or_else(|| entry["diff"].as_str());
    let kind = match entry["status"].as_str().or_else(|| entry["type"].as_str()) {
        Some("added" | "add") => ChangeKind::Add,
        Some("deleted" | "delete") => ChangeKind::Delete,
        _ => ChangeKind::Modify,
    };
    let count = |field: &str, sign: char| {
        entry[field].as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
            let lines = patch?.lines().skip_while(|line| !line.starts_with("@@ ")).filter(|line| line.starts_with(sign));
            u32::try_from(lines.count()).ok()
        })
    };
    Some(FileChange {
        path: path.into(),
        kind,
        moved_to: entry["movePath"].as_str().filter(|s| safe(s)).map(String::from),
        added: count("additions", '+')?,
        removed: count("deletions", '-')?,
        diff: patch.filter(|s| s.len() <= syntra_core::git::MAX_PATCH_BYTES && safe(s)).map(Into::into),
    })
}

pub(super) fn changes(metadata: &Value) -> Vec<FileChange> {
    let files = items(&metadata["files"]);
    if !files.is_empty() {
        return files.iter().take(256).filter_map(diff).collect();
    }
    diff(&metadata["filediff"]).or_else(|| diff(metadata)).into_iter().collect()
}

pub(in crate::opencode) fn operation(part: &Value, cwd: Option<String>) -> Operation {
    let name = field(part, "tool");
    let state = &part["state"];
    let input = &state["input"];
    let kind = kind(name);
    let command = if kind == OperationKind::Command { input["command"].as_str() } else { None };
    let mut paths = Vec::new();
    if let Some(path) = input["filePath"].as_str().or_else(|| input["path"].as_str()).filter(|s| s.len() <= 4096 && safe(s)) {
        paths.push(path.to_string());
    }
    let raw = input.to_string();
    let title = command.or_else(|| state["title"].as_str().filter(|s| !s.trim().is_empty())).unwrap_or(name);
    Operation {
        kind,
        invocation: match name {
            "bash" => Some(Invocation::Bash),
            "powershell" => Some(Invocation::PowerShell),
            "shell" => Some(Invocation::CommandLine),
            _ => None,
        },
        title: visible(title).chars().take(500).collect(),
        input: input.is_object().then(|| visible(&raw).into()),
        cwd: input["workdir"].as_str().or_else(|| input["cwd"].as_str()).filter(|s| safe(s)).map(String::from).or(cwd),
        paths,
        background: false,
    }
}

pub(in crate::opencode) fn result(state: &Value, denied: bool) -> OperationResult {
    let meta = &state["metadata"];
    let exit_code = meta["exit"].as_i64().or_else(|| meta["exitCode"].as_i64()).and_then(|n| i32::try_from(n).ok());
    let status = if denied {
        OperationStatus::Denied
    } else if state["status"] == "error" || exit_code.is_some_and(|code| code != 0) {
        OperationStatus::Failed
    } else {
        OperationStatus::Succeeded
    };
    let time = &state["time"];
    let duration_ms = time["start"].as_u64().zip(time["end"].as_u64()).and_then(|(start, end)| end.checked_sub(start));
    OperationResult {
        status,
        streams: None,
        exit_code,
        duration_ms,
        output: state["output"].as_str().or_else(|| meta["output"].as_str()).map(|s| visible(s).into()),
        changes: if status == OperationStatus::Succeeded { changes(meta) } else { Vec::new() },
        error: state["error"].as_str().map(|s| visible(s).to_string()),
    }
}

impl Feed {
    pub(super) fn tool(&mut self, part: &Value, scope: Scope, cwd: Option<String>, out: &mut Outbox) {
        let Some(call) = part["callID"].as_str().filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)) else { return };
        let id = operation_key(field(part, "sessionID"), field(part, "messageID"), call);
        let index = (scope.clone(), id.clone());
        let state = &part["state"];
        let done = match field(state, "status") {
            "running" => false,
            "completed" | "error" => true,
            _ => return,
        };
        let first = !self.parts.contains_key(&index);
        let Part::Tool { done: closed, input } = self.parts.entry(index).or_insert(Part::Tool { done: false, input: None }) else { return };
        if *closed {
            return;
        }
        *closed = done;
        let op = operation(part, cwd.clone());
        *input = if done { None } else { op.input.as_deref().filter(|s| s.len() <= 16384 && safe(s)).map(String::from) };
        if first {
            out.emit(self.session, scope.clone(), AgentEvent::OperationStarted { key: id.clone(), operation: op });
        } else {
            out.emit(self.session, scope.clone(), AgentEvent::OperationUpdated { key: id.clone(), operation: op });
        }
        if done {
            let denied = self.closed_tool(&id, out);
            let mut result = result(state, denied);
            if scope == Scope::Foreground && result.status == OperationStatus::Succeeded && result.changes.is_empty() && matches!(field(part, "tool"), "write" | "edit") {
                if let (Some(turn), Some(path)) = (self.turn.as_mut().filter(|t| t.writes.len() < 256), state["metadata"]["filepath"].as_str().or_else(|| state["input"]["filePath"].as_str()).filter(|s| s.len() <= 4096 && safe(s))) {
                    let mut file = path.replace('\\', "/");
                    if let Some(cwd) = cwd {
                        let prefix = format!("{}/", cwd.replace('\\', "/").trim_end_matches('/'));
                        if let Some(relative) = file.strip_prefix(&prefix) {
                            file = relative.to_string()
                        }
                    }
                    if let Some(chunk) = result.output.take() {
                        out.emit(self.session, scope, AgentEvent::OperationOutput { key: id.clone(), chunk });
                    }
                    turn.writes.push((id, file, result));
                    return;
                }
            }
            out.emit(self.session, scope, AgentEvent::OperationFinished { key: id, result });
        }
    }
}
