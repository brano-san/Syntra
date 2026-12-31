use super::*;
use syntra_core::phrase;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use rpc::{encode, rpc_error};

const MAX_ARGUMENTS: usize = 32 << 10;
const HIDDEN: &str = "•••";

pub(super) fn supported(method: &str) -> bool {
    matches!(method, "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" | "item/permissions/requestApproval" | "item/tool/requestUserInput" | "mcpServer/elicitation/request")
}

fn incomplete(text: &str) -> bool {
    text.ends_with(items::TRUNCATED) || text.contains(['\u{1e}', '\u{1f}'])
}

fn fields(v: &Value, known: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.keys().all(|k| known.contains(&k.as_str())))
}

#[derive(Default)]
pub(super) struct Approvals {
    pub secret_sent: bool,
    serial: u32,
    open: HashMap<ApprovalId, Request>,
    closed: HashSet<RpcId>,
    awaiting: HashMap<RpcId, InputReceipt>,
}

#[derive(PartialEq)]
struct Identity {
    fingerprint: u64,
    thread: String,
    turn: Option<NativeId>,
    item: Option<String>,
}

struct InputReceipt {
    id: ApprovalId,
    session: SessionId,
    thread: String,
    turn: Option<NativeId>,
}

struct Request {
    rpc: RpcId,
    route: Route,
    identity: Identity,
    secrets: Vec<String>,
    choices: HashMap<String, Reply>,
}

enum Reply {
    Static(Value, ApprovalResolution),
    Questions(Vec<Question>),
    Form(Value),
}

#[derive(Default)]
struct Options {
    options: Vec<ApprovalOption>,
    replies: HashMap<String, Reply>,
}

impl Options {
    fn add(&mut self, name: &str, kind: ApprovalChoice, reply: Reply) {
        let id = if self.replies.contains_key(name) { format!("{name}-{}", self.options.len()) } else { name.to_owned() };
        self.replies.insert(id.clone(), reply);
        self.options.push(ApprovalOption { id, kind, detail: None });
    }

    fn decisions(&mut self, v: &Value, human: bool, command: bool) {
        let base = ["accept", "acceptForSession", "decline", "cancel"].map(Value::from);
        if !v["availableDecisions"].is_null() && !v["availableDecisions"].is_array() {
            return;
        }
        let decisions = v["availableDecisions"].as_array().map_or(base.as_slice(), Vec::as_slice);
        for decision in decisions {
            let (name, kind, resolution) = match decision.as_str() {
                Some("accept") if !command && v["grantRoot"].is_string() => continue,
                Some("accept") => ("accept", ApprovalChoice::AllowOnce, ApprovalResolution::Allowed),
                Some("acceptForSession") if !human => ("acceptForSession", ApprovalChoice::AllowSession, ApprovalResolution::Allowed),
                Some("decline") => ("decline", ApprovalChoice::Deny, ApprovalResolution::Denied),
                Some("cancel") => ("cancel", ApprovalChoice::DenyAndStop, ApprovalResolution::Denied),
                None if command && !human => {
                    let rule = &decision["acceptWithExecpolicyAmendment"]["execpolicy_amendment"];
                    let network = &decision["applyNetworkPolicyAmendment"]["network_policy_amendment"];
                    if let Some(args) = rule.as_array() {
                        if args.is_empty() || args.iter().any(|a| !a.is_string()) || args[0] == "" || !fields(decision, &["acceptWithExecpolicyAmendment"]) || !fields(&decision["acceptWithExecpolicyAmendment"], &["execpolicy_amendment"]) {
                            continue;
                        }
                        let words: Vec<String> = args.iter().filter_map(Value::as_str).map(str::to_owned).collect();
                        let rule = shell::joined(&words);
                        ("rule", ApprovalChoice::AllowRule { rule }, ApprovalResolution::Allowed)
                    } else if let (Some(mode), Some(destination)) = (field(network, "action"), field(network, "host")) {
                        if !matches!(mode.as_str(), "allow" | "deny")
                            || destination.is_empty()
                            || !fields(network, &["host", "action"])
                            || !fields(decision, &["applyNetworkPolicyAmendment"])
                            || !fields(&decision["applyNetworkPolicyAmendment"], &["network_policy_amendment"])
                        {
                            continue;
                        }
                        let resolution = if mode == "deny" { ApprovalResolution::Denied } else { ApprovalResolution::Allowed };
                        ("network", ApprovalChoice::AllowMode { mode, destination }, resolution)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            self.add(name, kind, Reply::Static(json!({"decision":decision}), resolution));
        }
    }

    fn subject(&mut self, stream: &Stream, method: &str, v: &Value, redacted: bool) -> Option<ApprovalSubject> {
        Some(match method {
            "item/commandExecution/requestApproval" => {
                let kind = match string(v, "kind") {
                    Some("writeStdin") => CommandRequest::WriteStdin,
                    Some("humanCommand") => CommandRequest::HumanOnly,
                    Some("command") | None => CommandRequest::Run,
                    _ => return None,
                };
                self.decisions(v, kind == CommandRequest::HumanOnly, true);
                let mut extra = permissions(&v["additionalPermissions"])?;
                let network = &v["networkApprovalContext"];
                if let Some(host) = string(network, "host") {
                    extra.push(format!("{} {} {host}", phrase!("Network", "Сеть:"), string(network, "protocol").unwrap_or_default()));
                }
                let operation = stream.items.lookup(string(v, "turnId")?, string(v, "itemId")?).and_then(|i| i.command.as_ref());
                let command = field(v, "command").or_else(|| operation?.input.as_deref().map(str::to_owned)).unwrap_or_default();
                let cwd = field(v, "cwd").or_else(|| operation?.cwd.clone());
                if command.len() > MAX_INPUT || incomplete(&command) || cwd.as_deref().is_some_and(incomplete) || (command.trim().is_empty() && extra.is_empty()) {
                    return None;
                }
                if let Some(invocation) = shell::invocation(&command).filter(|_| !command.contains('\\')) {
                    extra.insert(0, format!("{} {invocation}", phrase!("Shell", "Оболочка")));
                }
                ApprovalSubject::Command { command, cwd, kind, extra }
            }
            "item/fileChange/requestApproval" => {
                self.decisions(v, false, false);
                let changes = if v["changes"].is_null() {
                    let item = stream.items.lookup(string(v, "turnId")?, string(v, "itemId")?);
                    if item.is_some_and(|i| i.incomplete_changes) {
                        return None;
                    }
                    item.map(|i| i.changes.clone()).unwrap_or_default()
                } else {
                    if !items::complete_changes(v) {
                        return None;
                    }
                    items::changes(v)
                };
                if (changes.is_empty() && !v["grantRoot"].is_string()) || changes.iter().any(|c| incomplete(&c.path) || c.moved_to.as_deref().is_some_and(incomplete) || c.diff.as_deref().is_some_and(incomplete)) {
                    return None;
                }
                ApprovalSubject::Edit { changes }
            }
            "item/permissions/requestApproval" => {
                let mut profile = v["permissions"].as_object()?.clone();
                profile.retain(|_, v| !v.is_null());
                let access = permissions(&v["permissions"])?.join("\n");
                if access.is_empty() || profile.keys().any(|k| k != "network" && k != "fileSystem") {
                    return None;
                }
                for scope in ["turn", "session"] {
                    let choice = ApprovalChoice::Grant { access: access.clone(), whole_session: scope == "session" };
                    self.add(scope, choice, Reply::Static(json!({"permissions":profile,"scope":scope}), ApprovalResolution::Allowed));
                }
                self.add("decline", ApprovalChoice::Deny, Reply::Static(json!({"permissions":{},"scope":"turn"}), ApprovalResolution::Denied));
                ApprovalSubject::Tool { name: phrase!("Permissions", "Разрешения").into(), input: access }
            }
            "item/tool/requestUserInput" => {
                let mut questions = Vec::new();
                for q in array(v, "questions") {
                    let id = field(q, "id").filter(|id| !id.trim().is_empty())?;
                    if questions.iter().any(|prev: &Question| prev.id == id) {
                        return None;
                    }
                    let mut choices = Vec::new();
                    if !q["options"].is_null() {
                        for option in q["options"].as_array()? {
                            let label = field(option, "label").filter(|label| !label.trim().is_empty())?;
                            choices.push(QuestionChoice { label, description: field(option, "description").unwrap_or_default() });
                        }
                    }
                    let text = field(q, "question").filter(|text| !text.trim().is_empty())?;
                    questions.push(Question { id, header: field(q, "header").unwrap_or_default(), text, free_text: choices.is_empty() || q["isOther"] == true, choices, multiple: false, secret: q["isSecret"] == true, optional: false });
                }
                if questions.is_empty() {
                    return None;
                }
                let source = v["questions"].to_string();
                let pin = stream.route.scope == Scope::Foreground && questions.len() <= 16 && questions.iter().all(|q| !q.secret && q.choices.len() <= 64) && source.len() <= 32768 && !crate::credential(&source);
                self.add(if pin { "codex-input" } else { "answer" }, ApprovalChoice::Answer, Reply::Questions(questions.clone()));
                self.add("decline", ApprovalChoice::Deny, Reply::Static(json!({"answers":{}}), ApprovalResolution::Denied));
                ApprovalSubject::Questions(questions)
            }
            "mcpServer/elicitation/request" => {
                let subject = match string(v, "mode")? {
                    "url" => {
                        self.add("accept", ApprovalChoice::AllowOnce, elicitation("accept", ApprovalResolution::Allowed));
                        ApprovalSubject::Tool { name: field(v, "serverName")?, input: format!("{}\n{}", string(v, "message")?, string(v, "url")?) }
                    }
                    "form" | "openai/form" | "openaiForm" if tool_call(v) => {
                        let accept = json!({"action":"accept","content":{},"_meta":null});
                        self.add("accept", ApprovalChoice::AllowOnce, Reply::Static(accept, ApprovalResolution::Allowed));
                        let server = field(v, "serverName").filter(|name| !name.is_empty())?;
                        let tool = ["tool_name", "tool_title"].into_iter().filter_map(|key| field(&v["_meta"], key)).find(|name| !name.trim().is_empty() && !credential_marker(name));
                        ApprovalSubject::Tool { name: tool.map_or_else(|| server.clone(), |tool| format!("{server}/{tool}")), input: arguments(&v["_meta"]["tool_params"], redacted) }
                    }
                    "form" | "openai/form" | "openaiForm" => {
                        let schema = &v["requestedSchema"];
                        let questions = form_questions(schema)?;
                        self.add("answer", ApprovalChoice::Answer, Reply::Form(schema.clone()));
                        ApprovalSubject::Questions(questions)
                    }
                    _ => return None,
                };
                self.add("decline", ApprovalChoice::Deny, elicitation("decline", ApprovalResolution::Denied));
                self.add("cancel", ApprovalChoice::Deny, elicitation("cancel", ApprovalResolution::Denied));
                if let Some(cancel) = self.options.last_mut() {
                    cancel.detail = Some(phrase!("cancel the request", "отменить запрос").into());
                }
                subject
            }
            _ => return None,
        })
    }
}

fn tool_call(v: &Value) -> bool {
    v["_meta"]["codex_approval_kind"] == "mcp_tool_call" && v["requestedSchema"]["properties"].as_object().is_none_or(serde_json::Map::is_empty)
}

fn sensitive(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    crate::credential(&key) || ["token", "secret", "api_key", "apikey", "api-key", "passwd"].iter().any(|word| key.ends_with(word))
}

fn names_secret(text: &str) -> bool {
    let name = text.split([':', '=']).next().unwrap_or_default().trim();
    credential_marker(text) || !name.contains(char::is_whitespace) && sensitive(name)
}

fn redact(value: &mut Value) -> bool {
    let secret = |value: &Value| value.as_str().is_some_and(names_secret);
    let whole = match &*value {
        Value::Array(values) => values.iter().any(secret),
        Value::Object(fields) => fields.values().any(secret) || fields.keys().any(|key| credential_marker(key)),
        value => secret(value),
    };
    if whole {
        *value = HIDDEN.into();
        return true;
    }
    match value {
        Value::Array(values) => values.iter_mut().fold(false, |hidden, value| redact(value) | hidden),
        Value::Object(fields) => fields.iter_mut().fold(false, |hidden, (key, value)| {
            if sensitive(key) && !value.is_null() {
                *value = HIDDEN.into();
                return true;
            }
            redact(value) | hidden
        }),
        _ => false,
    }
}

fn arguments(params: &Value, redacted: bool) -> String {
    if redacted && !params.is_null() {
        return phrase!("The arguments are hidden because this chat received confidential input.", "Аргументы скрыты: в этом чате вводились секретные данные.").into();
    }
    if params.is_null() {
        return phrase!("Codex did not send the arguments of this call.", "Codex не передал аргументы этого вызова.").into();
    }
    if crate::credential(&params.to_string()) {
        return phrase!("The arguments are hidden because they contain data that looks like credentials.", "Аргументы скрыты: в них есть данные, похожие на секретные.").into();
    }
    let mut shown = params.clone();
    let hidden = redact(&mut shown);
    let text = serde_json::to_string_pretty(&shown).unwrap_or_default();
    let mut input = text[..text.floor_char_boundary(MAX_ARGUMENTS.min(text.len()))].to_owned();
    if input.len() < text.len() {
        input.push('\n');
        input.push_str(phrase!("The arguments are too long and are shown only in part.", "Аргументы слишком длинные и показаны не полностью."));
    }
    if hidden {
        input.push('\n');
        input.push_str(phrase!("Values that look like credentials are hidden.", "Значения, похожие на секретные данные, скрыты."));
    }
    input
}

fn permissions(v: &Value) -> Option<Vec<String>> {
    let mut extra = Vec::new();
    if v.is_null() {
        return Some(extra);
    }
    let net = &v["network"];
    let fs = &v["fileSystem"];
    if !fields(v, &["network", "fileSystem"]) || (!net.is_null() && (!fields(net, &["enabled"]) || !(net["enabled"].is_boolean() || net["enabled"].is_null()))) {
        return None;
    }
    if net["enabled"] == true {
        extra.push(phrase!("Network access", "Доступ к сети").into());
    }
    if fs.is_null() {
        return Some(extra);
    }
    if !fields(fs, &["read", "write", "entries", "globScanMaxDepth"]) {
        return None;
    }
    for (field, label) in [("read", phrase!("Read", "Чтение")), ("write", phrase!("Write", "Запись"))] {
        if fs[field].is_null() {
            continue;
        }
        for path in fs[field].as_array()? {
            path.as_str()?;
            extra.push(format!("{label} {path}"));
        }
    }
    if !fs["entries"].is_null() {
        for entry in fs["entries"].as_array()? {
            let path = &entry["path"];
            if !fields(entry, &["access", "path"]) || !matches!(string(entry, "access")?, "read" | "write" | "deny") {
                return None;
            }
            match string(path, "type")? {
                "path" if fields(path, &["type", "path"]) && path["path"].is_string() => {}
                "glob_pattern" if fields(path, &["type", "pattern"]) && path["pattern"].is_string() => {}
                "special" if fields(path, &["type", "value"]) && path["value"]["kind"].is_string() => {}
                _ => return None,
            }
            extra.push(entry.to_string());
        }
    }
    if !fs["globScanMaxDepth"].is_null() {
        extra.push(format!("{} {}", phrase!("Glob scan depth", "Глубина поиска по шаблону"), fs["globScanMaxDepth"].as_u64()?));
    }
    Some(extra)
}

fn elicitation(action: &str, resolution: ApprovalResolution) -> Reply {
    Reply::Static(json!({"action":action,"content":null,"_meta":null}), resolution)
}

fn form_questions(schema: &Value) -> Option<Vec<Question>> {
    let mut questions = Vec::new();
    let required = array(schema, "required");
    for (id, spec) in schema["properties"].as_object()? {
        if !matches!(string(spec, "type")?, "array" | "integer" | "number" | "boolean" | "string") {
            return None;
        }
        let multiple = spec["type"] == "array";
        let options = if multiple { &spec["items"] } else { spec };
        let mut choices = Vec::new();
        for (i, key) in array(options, "enum").iter().enumerate() {
            choices.push(QuestionChoice { label: key.as_str()?.into(), description: options["enumNames"].get(i).and_then(Value::as_str).unwrap_or_default().into() });
        }
        for item in array(options, "oneOf").iter().chain(array(options, "anyOf")) {
            choices.push(QuestionChoice { label: field(item, "const")?, description: field(item, "title").unwrap_or_default() });
        }
        if spec["type"] == "boolean" {
            choices.extend(["true", "false"].map(|s| QuestionChoice { label: s.into(), description: String::new() }));
        }
        questions.push(Question {
            id: id.clone(),
            header: string(spec, "title").unwrap_or(id).to_owned(),
            text: string(spec, "description").unwrap_or(id).to_owned(),
            multiple,
            free_text: choices.is_empty(),
            choices,
            secret: spec["format"] == "password" || spec["writeOnly"] == true,
            optional: !required.iter().any(|key| key == id),
        });
    }
    Some(questions)
}

fn form_content(schema: &Value, answers: Answers) -> Option<Value> {
    let mut content = json!({});
    if array(schema, "required").iter().any(|k| !answers.0.contains_key(k.as_str().unwrap_or_default())) {
        return None;
    }
    for q in form_questions(schema)? {
        if let Some(values) = answers.0.get(&q.id) {
            if (!q.multiple && values.len() != 1) || (!q.free_text && values.iter().any(|v| !q.choices.iter().any(|c| c.label == *v))) {
                return None;
            }
        }
    }
    for (id, values) in answers.0 {
        let spec = &schema["properties"][&id];
        let first = values.first()?;
        content[&id] = match string(spec, "type")? {
            "integer" => json!(first.parse::<i64>().ok()?),
            "number" => Value::Number(serde_json::Number::from_f64(first.parse().ok()?)?),
            "boolean" => json!(first.parse::<bool>().ok()?),
            "array" => json!(values),
            "string" => json!(first),
            _ => return None,
        };
    }
    Some(json!({"action":"accept","content":content,"_meta":null}))
}

impl Reply {
    fn build(&self, answers: Answers) -> Option<(Value, ApprovalResolution)> {
        match self {
            Self::Static(value, resolution) => Some((value.clone(), *resolution)),
            Self::Questions(questions) => {
                let mut result = json!({"answers":{}});
                for q in questions {
                    let values = answers.0.get(&q.id)?;
                    if values.len() != 1 || values[0].trim().is_empty() || (!q.free_text && !q.choices.iter().any(|choice| choice.label == values[0])) {
                        return None;
                    }
                    result["answers"][&q.id] = json!({"answers":values});
                }
                Some((result, ApprovalResolution::Answered))
            }
            Self::Form(schema) => Some((form_content(schema, answers)?, ApprovalResolution::Answered)),
        }
    }
}

impl CodexAdapter {
    pub(super) fn request(&mut self, now: i64, rpc: RpcId, method: &str, v: Value, size: usize, out: &mut Outbox) {
        let thread = string(&v, "threadId").unwrap_or_default();
        let owner = self.streams.get(thread).map(|s| s.route.session);
        let table = &mut self.approvals;
        if table.closed.contains(&rpc) {
            return;
        }
        let mut hash = DefaultHasher::new();
        (method, &v).hash(&mut hash);
        let mut identity = Identity { fingerprint: hash.finish(), thread: thread.into(), turn: string(&v, "turnId").map(NativeId::from), item: field(&v, "itemId") };
        if let Some(prev) = table.open.values().find(|r| r.rpc == rpc) {
            if prev.identity.fingerprint != identity.fingerprint {
                self.diagnostics.malformed += 1;
                table.withdraw(|req| req.rpc == rpc, true, out);
            }
            return;
        }
        if method == "item/tool/requestUserInput" && table.open.values().any(|r| r.identity.thread == thread && r.identity.turn == identity.turn && r.identity.item == identity.item && r.choices.contains_key("codex-input")) {
            table.reject(out, owner, rpc, -32602);
            return;
        }
        if !supported(method) {
            self.diagnostics.unknown += 1;
            table.reject(out, owner, rpc, -32601);
            return;
        }
        let Some(stream) = self.streams.get(thread) else {
            if thread.is_empty() || self.sessions.is_empty() {
                table.reject(out, None, rpc, -32602);
            } else {
                self.defer(threads::Deferred { thread: thread.into(), rpc: Some(rpc), method: method.into(), params: v, now, size }, out);
            }
            return;
        };
        if method != "mcpServer/elicitation/request" && (identity.turn.as_ref().is_none_or(|t| t.as_str().is_empty()) || identity.item.as_deref().is_none_or(str::is_empty)) {
            table.reject(out, owner, rpc, -32602);
            return;
        }
        if matches!(&rpc,RpcId::Str(id) if id.len()>256)
            || size > MAX_BUFFER
            || crate::hidden_text(&v)
            || table.open.len() >= 256
            || table.closed.len() + table.open.len() >= 65536
            || identity.turn.as_ref().is_some_and(|id| stream.over(id.as_str()) || stream.active.as_ref().is_some_and(|turn| turn != id))
        {
            table.reject(out, owner, rpc, -32000);
            return;
        }
        let mut options = Options::default();
        let Some(subject) = options.subject(stream, method, &v, table.secret_sent).filter(|_| !options.options.is_empty()) else {
            table.reject(out, owner, rpc, -32602);
            return;
        };
        if let Some(turn) = &identity.turn {
            if stream.active.is_none() {
                self.begin(now, thread, turn.as_str(), TurnOrigin::Unknown, out);
            }
        } else {
            identity.turn = stream.active.clone();
        }
        let Some(stream) = self.streams.get(thread) else { return };
        let table = &mut self.approvals;
        table.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: table.serial };
        let operation = identity.turn.as_ref().zip(identity.item.as_ref()).map(|(turn, item)| stream.items.key(turn.as_str(), Some(item)));
        let mut reason = field(&v, "reason").or_else(|| field(&v, "message"));
        if let Some(root) = string(&v, "grantRoot") {
            reason = Some(format!("{}\n{}: {root}", reason.unwrap_or_default(), phrase!("Allow writes for this session", "Разрешить запись на время сеанса")));
        }
        let secrets = match &subject {
            ApprovalSubject::Questions(questions) => questions.iter().filter(|question| question.secret).map(|question| question.id.clone()).collect(),
            _ => Vec::new(),
        };
        table.open.insert(id, Request { secrets, rpc, route: stream.route.clone(), identity, choices: options.replies });
        stream.route.emit(out, AgentEvent::ApprovalRequested(ApprovalRequest { id, operation, blocking: v["isBlocking"] != false, subject, reason, options: options.options }));
    }
}

impl Approvals {
    pub(super) fn reject(&mut self, out: &mut Outbox, owner: Option<SessionId>, rpc: RpcId, code: i32) {
        if self.closed.contains(&rpc) {
            return;
        }
        self.withdraw(|r| r.rpc == rpc, false, out);
        if !matches!(&rpc,RpcId::Str(s) if s.len()>256) && self.open.len() + self.closed.len() < 65536 {
            self.closed.insert(rpc.clone());
        }
        rpc_error(out, owner, rpc, code);
    }
    pub(super) fn answer(&mut self, session: SessionId, id: ApprovalId, option: &str, answers: Answers, out: &mut Outbox) {
        let Some(req) = self.open.get(&id).filter(|r| r.route.session == session) else {
            reject(out, session, None, RejectReason::StaleApproval, None);
            return;
        };
        let choice = req.choices.get(option);
        let secret = req.secrets.iter().filter_map(|id| answers.0.get(id)).flatten().any(|value| !value.is_empty());
        let Some((result, resolution)) = choice.and_then(|r| r.build(answers)) else {
            if choice.is_some() {
                out.emit(session, Scope::Foreground, notice(Severity::Warning, phrase!("Check the answers. Fill in the required fields and use digits in number fields.", "Проверьте ответы. Заполните обязательные поля, а в числовых полях используйте цифры.")));
            }
            req.route.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
            return;
        };
        self.secret_sent |= secret && resolution == ApprovalResolution::Answered;
        let mut reply = json!({"id":req.rpc});
        reply["result"] = result;
        let bytes = encode(&reply);
        let key = crate::ReplyKey::Codex { thread: req.identity.thread.clone(), rpc: reply["id"].take() };
        out.write_scoped(session, req.route.scope.clone(), req.identity.turn.clone(), Some((id, key)), bytes);
        req.route.emit(out, AgentEvent::ApprovalResolved { id, resolution });
        if req.choices.contains_key("codex-input") && self.awaiting.len() < 256 {
            self.awaiting.insert(req.rpc.clone(), InputReceipt { id, session, thread: req.identity.thread.clone(), turn: req.identity.turn.clone() });
        }
        self.closed.insert(req.rpc.clone());
        self.open.remove(&id);
    }

    fn withdraw(&mut self, filter: impl Fn(&Request) -> bool, detaching: bool, out: &mut Outbox) {
        self.open.retain(|&id, req| {
            if !filter(req) {
                return true;
            }
            if detaching {
                rpc_error(out, Some(req.route.session), req.rpc.clone(), -32000);
            }
            req.route.emit(out, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
            self.closed.insert(req.rpc.clone());
            false
        });
    }

    pub(super) fn resolved(&mut self, thread: &str, v: &Value, out: &mut Outbox) {
        if let Ok(rpc) = serde_json::from_value::<RpcId>(v["requestId"].clone()) {
            if self.awaiting.get(&rpc).is_some_and(|r| r.thread == thread) {
                if let Some(r) = self.awaiting.remove(&rpc) {
                    out.confirmed_input.push((r.session, r.id));
                }
            }
            out.withdrawn.push(crate::ReplyKey::Codex { thread: thread.to_owned(), rpc: v["requestId"].clone() });
            self.withdraw(|r| r.identity.thread == thread && r.rpc == rpc, false, out);
            if !matches!(&rpc,RpcId::Str(id) if id.len()>256) && self.closed.len() + self.open.len() < 65536 && !self.open.values().any(|r| r.rpc == rpc) {
                self.closed.insert(rpc);
            }
        }
    }

    pub(super) fn pending_for(&self, thread: &str) -> bool {
        self.open.values().any(|request| request.identity.thread == thread)
    }

    pub(super) fn end(&mut self, thread: &str, turn: &NativeId, out: &mut Outbox) {
        self.awaiting.retain(|_, r| r.thread != thread || r.turn.as_ref().is_some_and(|t| t != turn));
        self.withdraw(|r| r.identity.thread == thread && r.identity.turn.as_ref().is_none_or(|t| t == turn), false, out);
    }

    pub(super) fn close_thread(&mut self, thread: &str, out: &mut Outbox) {
        self.awaiting.retain(|_, r| r.thread != thread);
        self.withdraw(|r| r.identity.thread == thread, false, out);
    }

    pub(super) fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        self.awaiting.retain(|_, r| r.session != session);
        self.withdraw(|r| r.route.session == session, true, out);
    }
}
