use super::*;
use melro_core::phrase;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use rpc::{encode, rpc_error};

#[derive(Default)]
pub(super) struct Approvals {
    serial: u32,
    open: HashMap<ApprovalId, Request>,
    closed: HashSet<RpcId>,
}

#[derive(PartialEq)]
struct Identity {
    fingerprint: u64,
    thread: String,
    turn: Option<NativeId>,
    item: Option<String>,
    approval: Option<String>,
}

struct Request {
    rpc: RpcId,
    route: Route,
    identity: Identity,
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
        let decisions = v["availableDecisions"].as_array().map_or(base.as_slice(), Vec::as_slice);
        for decision in decisions {
            let (name, kind, resolution) = match decision.as_str() {
                Some("accept") => ("accept", ApprovalChoice::AllowOnce, ApprovalResolution::Allowed),
                Some("acceptForSession") if !human => ("acceptForSession", ApprovalChoice::AllowSession, ApprovalResolution::Allowed),
                Some("decline") => ("decline", ApprovalChoice::Deny, ApprovalResolution::Denied),
                Some("cancel") => ("cancel", ApprovalChoice::DenyAndStop, ApprovalResolution::Denied),
                None if command && !human => {
                    let rule = &decision["acceptWithExecpolicyAmendment"]["execpolicy_amendment"];
                    let network = &decision["applyNetworkPolicyAmendment"]["network_policy_amendment"];
                    if let Some(args) = rule.as_array() {
                        let rule = args.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
                        ("rule", ApprovalChoice::AllowRule { rule }, ApprovalResolution::Allowed)
                    } else if let (Some(mode), Some(destination)) = (field(network, "action"), field(network, "host")) {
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

    fn subject(&mut self, stream: &Stream, method: &str, v: &Value) -> Option<ApprovalSubject> {
        Some(match method {
            "item/commandExecution/requestApproval" => {
                let kind = match string(v, "kind") {
                    Some("writeStdin") => CommandRequest::WriteStdin,
                    Some("humanCommand") => CommandRequest::HumanOnly,
                    Some("command") | None => CommandRequest::Run,
                    _ => return None,
                };
                self.decisions(v, kind == CommandRequest::HumanOnly, true);
                let mut extra = permissions(&v["additionalPermissions"]);
                let network = &v["networkApprovalContext"];
                if let Some(host) = string(network, "host") {
                    extra.push(format!("{} {} {host}", phrase!("Network", "Сеть:"), string(network, "protocol").unwrap_or_default()));
                }
                let command = field(v, "command").or_else(|| stream.items.lookup(string(v, "turnId")?, string(v, "itemId")?)?.command.as_ref()?.input.as_deref().map(str::to_owned)).unwrap_or_default();
                if command.len() > MAX_INPUT {
                    return None;
                }
                ApprovalSubject::Command { command, cwd: field(v, "cwd"), kind, extra }
            }
            "item/fileChange/requestApproval" => {
                self.decisions(v, false, false);
                let changes = if v["changes"].is_array() { items::changes(v) } else { stream.items.lookup(string(v, "turnId")?, string(v, "itemId")?).map(|i| i.changes.clone()).unwrap_or_default() };
                ApprovalSubject::Edit { changes }
            }
            "item/permissions/requestApproval" => {
                let mut profile = v["permissions"].as_object()?.clone();
                profile.retain(|_, v| !v.is_null());
                let access = permissions(&v["permissions"]).join("\n");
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
                    let choices = array(q, "options").iter().filter_map(|o| Some(QuestionChoice { label: field(o, "label")?, description: field(o, "description").unwrap_or_default() })).collect::<Vec<_>>();
                    questions.push(Question { id: field(q, "id")?, header: field(q, "header").unwrap_or_default(), text: field(q, "question")?, free_text: choices.is_empty() || q["isOther"] == true, choices, multiple: false, secret: q["isSecret"] == true });
                }
                if questions.is_empty() {
                    return None;
                }
                self.add("answer", ApprovalChoice::Answer, Reply::Questions(questions.clone()));
                self.add("decline", ApprovalChoice::Deny, Reply::Static(json!({"answers":{}}), ApprovalResolution::Denied));
                ApprovalSubject::Questions(questions)
            }
            "mcpServer/elicitation/request" => {
                let subject = match string(v, "mode")? {
                    "url" => {
                        self.add("accept", ApprovalChoice::AllowOnce, elicitation("accept", ApprovalResolution::Allowed));
                        ApprovalSubject::Tool { name: field(v, "serverName")?, input: format!("{}\n{}", string(v, "message")?, string(v, "url")?) }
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
                subject
            }
            _ => return None,
        })
    }
}

fn permissions(v: &Value) -> Vec<String> {
    let mut extra = Vec::new();
    if v["network"]["enabled"] == true {
        extra.push(phrase!("Network access", "Доступ к сети").into());
    }
    let fs = &v["fileSystem"];
    for (field, label) in [("read", phrase!("Read", "Чтение")), ("write", phrase!("Write", "Запись"))] {
        for path in array(fs, field).iter().filter_map(Value::as_str) {
            extra.push(format!("{label}: {path}"));
        }
    }
    for entry in array(fs, "entries") {
        let path = &entry["path"];
        let name = field(path, "path").or_else(|| field(path, "pattern")).unwrap_or_else(|| path["value"].to_string());
        extra.push(format!("{}: {name}", string(entry, "access").unwrap_or_default()));
    }
    extra
}

fn elicitation(action: &str, resolution: ApprovalResolution) -> Reply {
    Reply::Static(json!({"action":action,"content":null,"_meta":null}), resolution)
}

fn form_questions(schema: &Value) -> Option<Vec<Question>> {
    let mut questions = Vec::new();
    for (id, spec) in schema["properties"].as_object()? {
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
        });
    }
    Some(questions)
}

fn form_content(schema: &Value, answers: Answers) -> Option<Value> {
    let mut content = json!({});
    if array(schema, "required").iter().any(|k| !answers.0.contains_key(k.as_str().unwrap_or_default())) {
        return None;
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
                    if values.len() != 1 || (!q.free_text && !q.choices.iter().any(|choice| choice.label == values[0])) {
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
    pub(super) fn request(&mut self, rpc: RpcId, method: &str, v: Value, size: usize, out: &mut Outbox) {
        let thread = string(&v, "threadId").unwrap_or_default();
        let owner = self.streams.get(thread).map(|s| s.route.session);
        if !matches!(method, "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" | "item/permissions/requestApproval" | "item/tool/requestUserInput" | "mcpServer/elicitation/request") {
            self.diagnostics.unknown += 1;
            rpc_error(out, owner, rpc, -32601);
            return;
        }
        let table = &mut self.approvals;
        if table.closed.contains(&rpc) {
            return;
        }
        let mut hash = DefaultHasher::new();
        (method, &v).hash(&mut hash);
        let identity = Identity { fingerprint: hash.finish(), thread: thread.into(), turn: string(&v, "turnId").map(NativeId::from), item: field(&v, "itemId"), approval: field(&v, "approvalId") };
        if let Some(prev) = table.open.values().find(|r| r.rpc == rpc) {
            if prev.identity != identity {
                self.diagnostics.malformed += 1;
                table.withdraw(|req| req.rpc == rpc, true, out);
            }
            return;
        }
        let Some(stream) = self.streams.get(thread) else {
            if thread.is_empty() || self.sessions.is_empty() {
                rpc_error(out, None, rpc, -32602);
            } else {
                self.defer(threads::Deferred { thread: thread.into(), rpc: Some(rpc), method: method.into(), params: v, now: 0, size }, out);
            }
            return;
        };
        if matches!(&rpc,RpcId::Str(id) if id.len()>256)
            || size > MAX_BUFFER
            || table.open.len() >= 256
            || table.closed.len() + table.open.len() >= 65536
            || identity.turn.as_ref().is_some_and(|id| stream.closed.contains(id) || stream.active.as_ref().is_some_and(|turn| turn != id))
        {
            rpc_error(out, owner, rpc, -32000);
            return;
        }
        let mut options = Options::default();
        let Some(subject) = options.subject(stream, method, &v).filter(|_| !options.options.is_empty()) else {
            rpc_error(out, owner, rpc, -32602);
            return;
        };
        table.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: table.serial };
        let operation = identity.turn.as_ref().zip(identity.item.as_ref()).map(|(turn, item)| NativeId::from(format!("{}/{item}", turn.as_str())));
        let mut reason = field(&v, "reason").or_else(|| field(&v, "message"));
        if let Some(root) = string(&v, "grantRoot") {
            reason = Some(format!("{}\n{}: {root}", reason.unwrap_or_default(), phrase!("Grant root", "Доступ к каталогу")));
        }
        table.open.insert(id, Request { rpc, route: stream.route.clone(), identity, choices: options.replies });
        stream.route.emit(out, AgentEvent::ApprovalRequested(ApprovalRequest { id, operation, blocking: v["isBlocking"] != false, subject, reason, options: options.options }));
    }
}

impl Approvals {
    pub(super) fn answer(&mut self, session: SessionId, id: ApprovalId, option: &str, answers: Answers, out: &mut Outbox) {
        let Some(req) = self.open.get(&id).filter(|r| r.route.session == session) else {
            reject(out, session, None, RejectReason::StaleApproval, None);
            return;
        };
        let Some((result, resolution)) = req.choices.get(option).and_then(|r| r.build(answers)) else {
            req.route.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
            return;
        };
        let mut reply = json!({"id":req.rpc});
        reply["result"] = result;
        let bytes = encode(&reply);
        out.write_urgent(session, req.identity.turn.clone(), bytes);
        req.route.emit(out, AgentEvent::ApprovalResolved { id, resolution });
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
            self.withdraw(|r| r.identity.thread == thread && r.rpc == rpc, false, out);
            if !matches!(&rpc,RpcId::Str(id) if id.len()>256) && self.closed.len() + self.open.len() < 65536 && !self.open.values().any(|r| r.rpc == rpc) {
                self.closed.insert(rpc);
            }
        }
    }

    pub(super) fn end(&mut self, thread: &str, turn: &NativeId, out: &mut Outbox) {
        self.withdraw(|r| r.identity.thread == thread && r.identity.turn.as_ref() == Some(turn), false, out);
    }

    pub(super) fn detach(&mut self, session: SessionId, out: &mut Outbox) {
        self.withdraw(|r| r.route.session == session, true, out);
    }
}
