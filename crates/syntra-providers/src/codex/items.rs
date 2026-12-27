use super::*;
use syntra_core::phrase;
use base64::{engine::general_purpose::STANDARD, Engine};

const CODEX_OUTPUT_CAP: usize = 1 << 20;
pub(super) const TRUNCATED: &str = phrase!("\n[… truncated …]", "\n[… обрезано …]");

pub(super) fn capped(s: &str, limit: usize) -> String {
    if s.len() <= limit {
        return s.to_owned();
    }
    let end = s.floor_char_boundary(limit - TRUNCATED.len());
    format!("{}{TRUNCATED}", &s[..end])
}

#[derive(Default)]
pub(super) struct Items {
    namespace: String,
    turns: HashMap<Arc<str>, HashMap<String, Item>>,
    latest: HashMap<String, NativeId>,
    count: usize,
    finished: VecDeque<(String, NativeId)>,
}

pub(super) struct Item {
    pub key: NativeId,
    pub command: Option<Operation>,
    pub process: Option<NativeId>,
    pub changes: Vec<FileChange>,
    pub incomplete_changes: bool,
    started: bool,
    finished: bool,
    retired: bool,
    output_len: usize,
    summary: String,
}

impl Item {
    fn update_changes(&mut self, value: &Value) {
        self.incomplete_changes = !complete_changes(value);
        self.changes = changes(value);
    }
}

impl Items {
    pub fn new(connection: ConnectionId, thread: &str) -> Self {
        Self { namespace: format!("x{}/{}:{thread}", connection.0, thread.len()), ..Default::default() }
    }
    pub fn key(&self, turn: &str, id: Option<&str>) -> NativeId {
        let prefix = &self.namespace;
        match id {
            Some(id) => format!("{prefix}/{}:{turn}/{id}", turn.len()).into(),
            None => format!("{prefix}/{}:{turn}:plan", turn.len()).into(),
        }
    }
    pub fn get(&self, id: &str) -> Option<&Item> {
        self.lookup(self.latest.get(id)?.as_str(), id)
    }
    pub fn lookup(&self, turn: &str, id: &str) -> Option<&Item> {
        self.turns.get(turn)?.get(id)
    }
    pub fn observed(&self, turn: &str) -> bool {
        self.turns.contains_key(turn)
    }
    pub fn running<'a>(&'a mut self, turn: &'a NativeId) -> impl Iterator<Item = &'a mut Item> {
        self.turns.get_mut(&turn.0).into_iter().flat_map(|m| m.values_mut()).filter(|v| v.command.is_some() && !v.finished)
    }
    fn entry(&mut self, turn: &str, id: &str) -> Option<&mut Item> {
        if self.lookup(turn, id).is_none() {
            if self.count >= 2048 {
                return None;
            }
            self.count += 1;
            let key = self.key(turn, Some(id));
            let turn = NativeId::from(turn);
            self.latest.insert(id.into(), turn.clone());
            self.turns.entry(turn.0.clone()).or_default().insert(id.into(), Item { key, started: false, finished: false, retired: false, command: None, process: None, changes: Vec::new(), incomplete_changes: false, output_len: 0, summary: String::new() });
        }
        self.turns.get_mut(turn)?.get_mut(id)
    }
    pub(super) fn retire_turn(&mut self, turn: &NativeId) {
        let Some(items) = self.turns.get(&turn.0) else { return };
        let ids: Vec<_> = items.iter().filter(|(_, item)| !item.retired && !item.command.as_ref().is_some_and(|op| op.background)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            self.finish(&id, turn.as_str());
        }
    }
    fn finish(&mut self, id: &str, turn: &str) {
        let Some(item) = self.turns.get_mut(turn).and_then(|items| items.get_mut(id)) else { return };
        if item.retired {
            return;
        }
        item.retired = true;
        self.finished.push_back((id.into(), turn.into()));
        if self.finished.len() > 1024 {
            if let Some((old, turn)) = self.finished.pop_front() {
                if self.latest.get(&old) == Some(&turn) {
                    self.latest.remove(&old);
                }
                if let Some(items) = self.turns.get_mut(&turn.0) {
                    items.remove(&old);
                    self.count -= 1;
                    if items.is_empty() {
                        self.turns.remove(&turn.0);
                    }
                }
            }
        }
    }
}

impl Stream {
    pub(super) fn delta(&mut self, method: &str, turn: &str, id: &str, delta: &str, out: &mut Outbox) {
        if delta.is_empty() || id.is_empty() || turn.is_empty() {
            return;
        }
        if self.active.as_ref().is_none_or(|t| t.as_str() != turn) && self.closed.iter().any(|old| old.as_str() == turn) {
            let background = self.items.lookup(turn, id).and_then(|item| item.command.as_ref()).is_some_and(|op| op.background);
            if method != "item/commandExecution/outputDelta" || !background {
                return;
            }
        }
        let Some(item) = self.items.entry(turn, id) else { return };
        if item.finished {
            return;
        }
        let key = item.key.clone();
        let event = match method {
            "item/agentMessage/delta" => AgentEvent::TextDelta { key, text: delta.into() },
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                if !item.started {
                    item.started = true;
                    let command = method == "item/commandExecution/outputDelta";
                    let operation = Operation {
                        kind: if command { OperationKind::Command } else { OperationKind::Edit },
                        title: if command { phrase!("Command", "Команда") } else { phrase!("File change", "Изменение файла") }.into(),
                        input: None,
                        cwd: None,
                        paths: Vec::new(),
                        background: false,
                    };
                    if command {
                        item.command = Some(operation.clone());
                    }
                    self.route.emit(out, AgentEvent::OperationStarted { key: key.clone(), operation });
                }
                item.output_len = item.output_len.saturating_add(delta.len());
                AgentEvent::OperationOutput { key, chunk: delta.into() }
            }
            "item/reasoning/summaryTextDelta" => {
                if item.summary.len() < MAX_INPUT {
                    item.summary.push_str(&delta[..delta.floor_char_boundary((MAX_INPUT - item.summary.len()).min(delta.len()))]);
                }
                return;
            }
            _ => return,
        };
        self.route.emit(out, event);
    }
    pub(super) fn patch(&mut self, turn: &str, params: &Value) {
        if let Some(item) = string(params, "itemId").and_then(|id| self.items.entry(turn, id)).filter(|item| !item.finished) {
            item.update_changes(params);
        }
    }
}

impl CodexAdapter {
    pub(super) fn item(&mut self, now: i64, thread: &str, turn: &str, v: &Value, done: bool, out: &mut Outbox) {
        let Some(stream) = self.streams.get_mut(thread) else { return };
        let (Some(id), Some(kind)) = (string(v, "id"), string(v, "type")) else { return };
        if kind == "fileChange" && stream.active.as_ref().is_some_and(|active| active.as_str() != turn) && stream.items.lookup(turn, id).is_none() {
            self.diagnostics.dropped += 1;
            return;
        }
        let Some(item) = stream.items.entry(turn, id) else {
            self.diagnostics.dropped += 1;
            return;
        };
        let early = item.started && item.output_len > 0 && item.command.as_ref().is_some_and(|op| op.input.is_none());
        if item.finished || (!done && item.started && !early) {
            return;
        }
        let operation_key = item.key.clone();
        let started = item.started;
        item.started = true;
        item.finished = done;
        let key = item.key.clone();
        let route = stream.route.clone();
        let mut list = false;
        let mut agents = false;
        match kind {
            "userMessage" if !started => {
                let client = string(v, "clientId").or_else(|| string(v, "clientUserMessageId"));
                if let Some(at) = stream.messages.iter().position(|m| Some(m.as_str()) == client) {
                    if let Some(key) = stream.messages.remove(at) {
                        route.emit(out, AgentEvent::MessageAccepted { key });
                    }
                } else {
                    let text = array(v, "content").iter().filter_map(|s| string(s, "text")).collect::<Vec<_>>().join("\n");
                    if !text.is_empty() && !stream.assignment.take().is_some_and(|prompt| prompt.as_ref() == text) {
                        route.emit(out, AgentEvent::UserMessage { key, text: text.into(), steering: false });
                    }
                }
            }
            "agentMessage" if done => {
                route.emit(
                    out,
                    match string(v, "text") {
                        Some(text) => AgentEvent::TextFinished { key, text: text.into() },
                        None => AgentEvent::TextClosed { key },
                    },
                );
            }
            "reasoning" if done => {
                let summary = array(v, "summary").iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
                let partial = std::mem::take(&mut item.summary);
                let text = if summary.is_empty() { partial } else { summary };
                if !text.is_empty() {
                    route.emit(out, AgentEvent::ReasoningSummary { key, text: text.into() });
                }
            }
            "plan" if done => route.emit(out, AgentEvent::PlanProposed { key, text: string(v, "text").unwrap_or_default().into() }),
            "imageView" | "imageGeneration" if done => {
                if let Some(image) = image(v) {
                    let alt = field(v, "revisedPrompt").or_else(|| field(v, "path")).unwrap_or_default();
                    route.emit(out, if kind == "imageView" { AgentEvent::ImageViewed { key, image, alt, operation: None } } else { AgentEvent::Image { key, image, alt } });
                } else {
                    route.emit(out, notice(Severity::Warning, phrase!("Image unavailable", "Изображение недоступно")));
                }
            }
            "contextCompaction" if done => stream.compacted(turn, out),
            "collabAgentToolCall" | "subAgentActivity" | "commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall" | "webSearch" => {
                agents = matches!(kind, "collabAgentToolCall" | "subAgentActivity");
                if kind == "fileChange" && !array(v, "changes").is_empty() {
                    item.update_changes(v);
                }
                let mut op = operation(kind, v, &item.changes);
                if kind == "commandExecution" {
                    op.background = item.command.as_ref().is_some_and(|op| op.background);
                    item.process = string(v, "processId").map(NativeId::from).or(item.process.take());
                    if !started || early {
                        item.command = Some(op.clone());
                    }
                }
                if !started {
                    route.emit(out, AgentEvent::OperationStarted { key: key.clone(), operation: op });
                } else if early || kind == "fileChange" || kind == "webSearch" {
                    route.emit(out, AgentEvent::OperationUpdated { key: key.clone(), operation: op });
                }
                if done {
                    let result = result(v, item, self.approvals.secret_sent);
                    if kind == "commandExecution" {
                        list = stream.terminals.command_done(id, item, &result, now, &route, out);
                        item.command = None;
                    }
                    route.emit(out, AgentEvent::OperationFinished { key: key.clone(), result });
                }
            }
            "agentMessage" | "reasoning" | "userMessage" | "plan" | "imageGeneration" | "imageView" | "contextCompaction" | "hookPrompt" | "functionCallOutput" => {}
            _ => self.diagnostics.unknown += 1,
        }
        if done {
            stream.items.finish(id, turn);
        }
        if agents {
            self.collaboration(now, thread, v, operation_key, out);
        }
        if list {
            self.list_terminals(thread, out);
        }
    }
}

fn image(v: &Value) -> Option<ImageSource> {
    if let Some(path) = string(v, "savedPath").or_else(|| string(v, "path")) {
        return Some(ImageSource::Path(path.into()));
    }
    let result = string(v, "result")?;
    if result.starts_with("https://") {
        return Some(ImageSource::Remote(result.into()));
    }
    let (media_type, data) = result.strip_prefix("data:").and_then(|s| s.split_once(";base64,")).unwrap_or(("image/png", result));
    let bytes = STANDARD.decode(data).ok()?;
    (!bytes.is_empty()).then(|| ImageSource::Encoded { media_type: media_type.into(), bytes: bytes.into() })
}

pub(super) fn clean(command: &str) -> String {
    if let Some(script) = shell::script(command) {
        return capped(script.text.trim(), 512);
    }
    let command = command.trim();
    let split = if let Some(rest) = command.strip_prefix('"') { rest.split_once('"') } else { command.split_once(char::is_whitespace) };
    if let Some((path, args)) = split {
        let shell = path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
        if matches!(shell.trim_end_matches(".exe"), "powershell" | "pwsh" | "cmd" | "sh" | "bash" | "zsh" | "fish" | "dash") {
            let mut args = args.trim_start();
            while let Some((flag, rest)) = args.split_once(char::is_whitespace) {
                if matches!(flag.to_ascii_lowercase().as_str(), "-command" | "-c" | "-lc" | "-cl" | "/c") {
                    let value = rest.trim();
                    let inner = ['\'', '"'].into_iter().find_map(|q| value.strip_prefix(q)?.strip_suffix(q)).unwrap_or(value);
                    return capped(inner, 512);
                }
                args = rest.trim_start();
            }
        }
    }
    capped(command, 512)
}

fn operation(kind: &str, v: &Value, changes: &[FileChange]) -> Operation {
    let mut paths = Vec::new();
    let mut input = None;
    let (kind, title) = match kind {
        "commandExecution" => {
            let actions = array(v, "commandActions");
            paths.extend(actions.iter().filter_map(|a| field(a, "path")));
            let command = string(v, "command").unwrap_or_default();
            input = Some(capped(command, MAX_INPUT).into());
            let action = actions.first().filter(|a| actions.iter().all(|other| a["type"] == other["type"]));
            let kind = match action.and_then(|a| string(a, "type")) {
                Some("read") => OperationKind::Read,
                Some("search") => OperationKind::Search,
                Some("listFiles") => OperationKind::List,
                _ => OperationKind::Command,
            };
            let title = if actions.len() == 1 { string(&actions[0], "command").unwrap_or(command) } else { command };
            (kind, clean(title))
        }
        "fileChange" => {
            paths.extend(changes.iter().map(|c| c.path.clone()));
            let kind = match changes.first().filter(|c| changes.iter().all(|o| c.kind == o.kind)).map(|c| c.kind) {
                Some(ChangeKind::Add) => OperationKind::Create,
                Some(ChangeKind::Delete) => OperationKind::Delete,
                _ => OperationKind::Edit,
            };
            (kind, paths.first().cloned().unwrap_or_else(|| "apply_patch".into()))
        }
        "webSearch" => (OperationKind::WebSearch, field(v, "query").unwrap_or_default()),
        "collabAgentToolCall" | "subAgentActivity" => {
            let tool = string(v, "tool").or_else(|| string(v, "kind")).unwrap_or_default();
            let kind = match tool {
                "spawnAgent" | "started" => OperationKind::SpawnAgent,
                "sendInput" | "sendMessage" | "interacted" => OperationKind::AgentMessage,
                _ => OperationKind::TaskControl,
            };
            input = string(v, "prompt").map(|s| capped(s, MAX_INPUT).into());
            let title = match tool {
                "wait" | "waitAgent" | "wait_agent" => phrase!("waiting for agents", "ожидание агентов"),
                "spawnAgent" | "started" => phrase!("starting an agent", "запуск агента"),
                "completed" => phrase!("agent finished", "агент завершил работу"),
                "interrupted" => phrase!("agent stopped", "агент остановлен"),
                "sendInput" | "sendMessage" | "interacted" => phrase!("messaging an agent", "сообщение агенту"),
                _ => tool,
            };
            (kind, title.into())
        }
        _ => {
            if !v["arguments"].is_null() {
                input = Some(capped(&v["arguments"].to_string(), MAX_INPUT).into());
            }
            let tool = string(v, "tool").unwrap_or_default();
            (OperationKind::Tool, string(v, "server").map_or_else(|| tool.into(), |s| format!("{s}/{tool}")))
        }
    };
    Operation { kind, title: capped(&title, 512), input, cwd: field(v, "cwd"), paths, background: false }
}

fn result(v: &Value, item: &mut Item, secret: bool) -> OperationResult {
    let exit_code = v["exitCode"].as_i64().and_then(|i| i.try_into().ok());
    let status = match string(v, "status") {
        Some("declined" | "denied") => OperationStatus::Denied,
        Some("cancelled" | "interrupted") => OperationStatus::Cancelled,
        Some("failed" | "errored") => OperationStatus::Failed,
        _ if exit_code.is_some_and(|i| i != 0) || v["success"] == false || !v["error"].is_null() => OperationStatus::Failed,
        _ if v["type"] == "fileChange" && !matches!(string(v, "status"), Some("completed" | "succeeded")) => OperationStatus::Unknown,
        _ => OperationStatus::Succeeded,
    };
    let output = string(v, "aggregatedOutput")
        .filter(|s| {
            s.len() < CODEX_OUTPUT_CAP
                && s.len() >= item.output_len
                && v["truncated"] != true
                && v["outputTruncated"] != true
                && v["aggregatedOutputTruncated"] != true
                && !s.contains("bytes truncated")
                && !s.contains("tokens truncated")
                && !s.contains("lines truncated")
                && !s.contains("[output truncated]")
                && !s.contains("… truncated")
        })
        .map(Arc::from)
        .or_else(|| {
            let texts = array(&v["result"], "content").iter().filter_map(|v| string(v, "text")).collect::<Vec<_>>();
            (!texts.is_empty()).then(|| texts.join("\n").into())
        });
    OperationResult {
        status,
        exit_code,
        duration_ms: v["durationMs"].as_u64(),
        output,
        changes: std::mem::take(&mut item.changes),
        error: string(&v["error"], "message").map(|_| {
            rpc::cause(&v["error"], secret).map(String::from).unwrap_or_else(|| {
                match string(v, "type") {
                    Some("fileChange") => phrase!("Codex could not change the file. Check its current contents and write permissions.", "Codex не смог изменить файл. Проверьте текущее содержимое и права на запись."),
                    Some("commandExecution") => phrase!("Codex could not run the command. Check the program and working folder.", "Codex не смог выполнить команду. Проверьте программу и рабочую папку."),
                    Some("mcpToolCall") => phrase!("The MCP tool call failed. Check the server connection and tool access.", "Не удалось вызвать инструмент MCP. Проверьте подключение к серверу и права доступа к инструменту."),
                    _ => phrase!("Codex could not complete this operation. Check the input and permissions.", "Codex не смог завершить операцию. Проверьте входные данные и разрешения."),
                }
                .into()
            })
        }),
    }
}

pub(super) fn complete_changes(value: &Value) -> bool {
    value["changes"].as_array().is_some_and(|entries| entries.iter().all(|v| string(v, "path").is_some_and(|path| !path.is_empty()) && matches!(string(&v["kind"], "type"), Some("add" | "delete" | "update")) && v["diff"].is_string()))
}

pub(super) fn changes(value: &Value) -> Vec<FileChange> {
    array(value, "changes")
        .iter()
        .filter_map(|v| {
            let path = field(v, "path")?;
            let moved_to = field(&v["kind"], "move_path").or_else(|| field(&v["kind"], "movePath"));
            let kind = match string(&v["kind"], "type") {
                Some("add") => ChangeKind::Add,
                Some("delete") => ChangeKind::Delete,
                _ => ChangeKind::Modify,
            };
            let raw = string(v, "diff").unwrap_or_default();
            let (mut added, mut removed) = (0, 0);
            let diff = if kind == ChangeKind::Modify {
                let mut hunk = false;
                for line in raw.lines() {
                    hunk |= line.starts_with("@@");
                    if line.starts_with('+') && (hunk || !line.starts_with("+++ ")) {
                        added += 1;
                    }
                    if line.starts_with('-') && (hunk || !line.starts_with("--- ")) {
                        removed += 1;
                    }
                }
                capped(raw, MAX_INPUT)
            } else {
                let count = raw.lines().count() as u32;
                let (mut diff, prefix) = if kind == ChangeKind::Add {
                    added = count;
                    (format!("--- /dev/null\n+++ {path}\n@@ -0,0 +1,{count} @@\n"), '+')
                } else {
                    removed = count;
                    (format!("--- {path}\n+++ /dev/null\n@@ -1,{count} +0,0 @@\n"), '-')
                };
                for line in raw.lines() {
                    if diff.len() > MAX_INPUT {
                        break;
                    }
                    diff.push(prefix);
                    diff.push_str(&line[..line.floor_char_boundary(line.len().min(MAX_INPUT))]);
                    diff.push('\n');
                }
                capped(&diff, MAX_INPUT)
            };
            Some(FileChange { path, moved_to, kind, added, removed, diff: Some(diff.into()) })
        })
        .collect()
}
