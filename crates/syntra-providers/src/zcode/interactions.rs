use super::*;
use super::shown::Shown;

const ELICITATION: &str = "McpElicitation";
const UNSHOWN: &str = phrase!("ZCode asked for approval in a form that Syntra cannot show. The request was declined.", "ZCode запросил разрешение в форме, которую Syntra не может показать. Запрос отклонён.");
const UNSEEN: &str = phrase!("A ZCode request contains hidden control characters, so Syntra cannot show it faithfully. The request was declined.", "Запрос ZCode содержит скрытые управляющие символы, поэтому Syntra не может показать его точно. Запрос отклонён.");
const KEY: &str = phrase!("A ZCode command contains a private key, so Syntra cannot show it in full. The request was declined.", "Команда ZCode содержит закрытый ключ, поэтому Syntra не может показать её полностью. Запрос отклонён.");
const UNASKED: &str = phrase!("ZCode asked a question in a form that Syntra cannot show. The question was cancelled.", "ZCode задал вопрос в форме, которую Syntra не может показать. Вопрос отменён.");
const OUTSIDE: &str = phrase!("ZCode asked for approval outside the current turn. The request was declined.", "ZCode запросил разрешение вне текущего хода. Запрос отклонён.");
const OUTSIDE_QUESTION: &str = phrase!("ZCode asked a question outside the current turn. The question was cancelled.", "ZCode задал вопрос вне текущего хода. Вопрос отменён.");

struct Pending {
    request: String,
    rpc: Value,
    fingerprint: u64,
    asked: Value,
    options: Vec<ApprovalOption>,
    agent: Option<NativeId>,
}

type Form = (ApprovalSubject, Vec<ApprovalOption>, Shown);

fn fingerprint(params: &Value) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    params.hash(&mut hash);
    hash.finish()
}

fn readable(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 32 << 10 && !text.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

#[derive(Default)]
pub(super) struct Approvals {
    serial: u32,
    active: HashMap<ApprovalId, Pending>,
    closed: HashSet<String>,
    declined: HashSet<String>,
    queued: HashMap<String, (Value, Option<NativeId>)>,
}

fn elicitation(params: &Value) -> bool {
    params["toolName"] == ELICITATION && params["schema"]["interaction"] == "mcp_elicitation"
}

fn question_form(params: &Value) -> Option<Form> {
    let mcp = elicitation(params);
    if !mcp && params["toolName"] != "AskUserQuestion" {
        return None;
    }
    let server = params["schema"]["serverName"].as_str().filter(|name| mcp && valid(name));
    let mut shown = Shown::default();
    let questions = params["questions"].as_array()?;
    if !(1..=16).contains(&questions.len()) {
        return None;
    }
    let mut keys = HashSet::new();
    let questions = questions
        .iter()
        .enumerate()
        .map(|(index, q)| {
            let text = q["question"].as_str()?;
            let header = q["header"].as_str()?;
            let choices = q["options"].as_array()?;
            if !readable(text) || !header.is_empty() && !readable(header) || !keys.insert(text) || !(1..=64).contains(&choices.len()) {
                return None;
            }
            let mut labels = HashSet::new();
            let choices = choices
                .iter()
                .filter(|option| !mcp || option["value"] != "__zcode_free_text__")
                .map(|option| {
                    let label = shown.prose(option["label"].as_str().filter(|s| readable(s))?);
                    option["value"].as_str().filter(|s| readable(s))?;
                    if !labels.insert(label.clone()) {
                        return None;
                    }
                    Some(QuestionChoice { label, description: shown.prose(field(option, "description")) })
                })
                .collect::<Option<_>>()?;
            let header = shown.prose(header);
            let header = server.map_or_else(|| header.clone(), |server| format!("{server} · {header}"));
            Some(Question { id: index.to_string(), header, text: shown.prose(text), choices, multiple: q["multiSelect"] == true, free_text: true, secret: false, optional: false })
        })
        .collect::<Option<_>>()?;
    let options = vec![ApprovalOption { id: "zcode-input".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "cancel".into(), kind: ApprovalChoice::Deny, detail: None }];
    Some((ApprovalSubject::Questions(questions), options, shown))
}

fn plan_form(params: &Value) -> Option<Form> {
    let approval = params["schema"]["interaction"] == "plan_approval" && params["schema"]["toolName"] == "ExitPlanMode" && params["questions"][0]["options"][0]["value"] == "approve";
    let plan = params["input"]["plan"].as_str().filter(|plan| approval && !plan.trim().is_empty())?;
    let mut shown = Shown::default();
    let mut input = shown.content(plan);
    let rest: serde_json::Map<_, _> = params["input"].as_object()?.iter().filter(|(key, _)| *key != "plan").map(|(key, value)| (key.clone(), value.clone())).collect();
    if !rest.is_empty() {
        input.push_str("\n\n");
        input.push_str(&shown.json(&Value::Object(rest)));
    }
    let name = phrase!("Exit plan mode and implement this plan?", "Выйти из режима планирования и приступить к выполнению плана?");
    let options = vec![ApprovalOption { id: "approve-plan".into(), kind: ApprovalChoice::AllowOnce, detail: None }, ApprovalOption { id: "cancel".into(), kind: ApprovalChoice::Deny, detail: None }];
    Some((ApprovalSubject::Tool { name: name.into(), input }, options, shown))
}

fn question_response(params: &Value, answers: Answers) -> Option<Value> {
    let mut content = json!({"answers":{}});
    let questions = items(&params["questions"]);
    if answers.0.len() != questions.len() {
        return None;
    }
    for (index, q) in questions.iter().enumerate() {
        let values = answers.0.get(&index.to_string())?;
        if values.is_empty() || values.len() > 64 || values.len() > 1 && q["multiSelect"] != true {
            return None;
        }
        let mut resolved = vec![];
        for value in values {
            if let Some(option) = items(&q["options"]).iter().find(|option| Shown::default().prose(field(option, "label")) == *value) {
                resolved.push(field(option, "value"));
                continue;
            }
            if value.trim().is_empty() || value.len() > 8192 || credential_marker(value) || value.contains(['\0', '\u{1e}', '\u{1f}']) {
                return None;
            }
            resolved.push(value.as_str());
        }
        let answer = if resolved.len() == 1 { json!(resolved[0]) } else { json!(resolved) };
        content["answers"][field(q, "question")] = answer.clone();
        content[format!("answer_{index}")] = answer.clone();
        if questions.len() == 1 {
            content["answer"] = answer;
        }
    }
    Some(json!({"action":"accept","content":content}))
}

fn project_rule(tool: &str, response: &Value) -> Option<String> {
    let [update] = items(&response["permissionUpdates"]) else { return None };
    if update["type"] != "addRules" || update["behavior"] != "allow" {
        return None;
    }
    let [rule] = items(&update["rules"]) else { return None };
    let text = rule["ruleContent"].as_str()?;
    if rule["toolName"] != tool || !valid(text) {
        return None;
    }
    Some(format!("{}({})", field(rule, "toolName"), text))
}

fn permission(params: &Value, cwd: &str) -> Result<Form, &'static str> {
    let tool = params["toolName"].as_str().filter(|tool| valid(tool)).ok_or(UNSHOWN)?;
    let input = params["input"].as_object().ok_or(UNSHOWN)?;
    if !matches!(field(params, "riskLevel"), "low" | "medium" | "high" | "critical") {
        return Err(UNSHOWN);
    }
    let mut shown = Shown::default();
    let subject = if matches!(tool, "Bash" | "PowerShell") {
        let command = params["input"]["command"].as_str().map(str::trim).filter(|command| !command.is_empty()).ok_or(UNSHOWN)?;
        let command = shown.command(command, tool == "PowerShell").ok_or(KEY)?;
        let cwd = params["input"]["cwd"].as_str().unwrap_or(cwd);
        let extra = input.iter().filter(|(name, _)| *name != "command").map(|(name, value)| shown.field(name, value)).collect();
        ApprovalSubject::Command { command, cwd: Some(shown.content(cwd)), kind: CommandRequest::Run, extra }
    } else if let Some(change) = shown.edit(tool, &params["input"]) {
        ApprovalSubject::Edit { changes: vec![change] }
    } else {
        ApprovalSubject::Tool { name: tool.to_owned(), input: format!("{cwd}\n{}", shown.json(&params["input"])) }
    };
    let options = permission_options(tool, &params["options"]).ok_or(UNSHOWN)?;
    Ok((subject, options, shown))
}

fn permission_options(tool: &str, offered: &Value) -> Option<Vec<ApprovalOption>> {
    let mut options = vec![];
    let mut keys = HashSet::new();
    for opt in offered.as_array()? {
        let id = opt["optionId"].as_str()?;
        let response = &opt["response"];
        if !keys.insert(id) || !response["modifiedInput"].is_null() {
            return None;
        }
        let kind = match (id, field(opt, "kind"), field(response, "decision")) {
            ("allow_once", "allow_once", "allow") if response.get("permissionUpdates").is_none() => ApprovalChoice::AllowOnce,
            ("deny", "deny", "deny") => ApprovalChoice::Deny,
            ("allow_project", "allow_always", "allow") => {
                let Some(rule) = project_rule(tool, response) else { continue };
                ApprovalChoice::AllowRule { rule }
            }
            _ => continue,
        };
        let detail = if let ApprovalChoice::AllowRule { rule } = &kind { Some(format!("{rule} (localSettings)")) } else { None };
        options.push(ApprovalOption { id: id.into(), kind, detail });
    }
    if !keys.contains("deny") || !options.iter().any(|o| o.kind == ApprovalChoice::Deny) {
        return None;
    }
    options.push(ApprovalOption { id: "deny-stop".into(), kind: ApprovalChoice::DenyAndStop, detail: None });
    Some(options)
}

impl ZCode {
    fn host_reply(&self, id: Value, result: Option<Value>, out: &mut Outbox) {
        let response = match result {
            Some(result) => json!({"id":id,"result":result}),
            None => json!({"id":id,"error":{"code":-32601,"message":"Unsupported host request"}}),
        };
        out.write((!self.probe).then_some(self.session), encode(response));
    }

    fn refuse(&self, rpc: Value, question: bool, tool: &str, text: &str, out: &mut Outbox) {
        const REASON: &str = "Syntra could not show this request to the user, so nobody reviewed it. It was not approved.";
        let reply = if question { json!({"action":"cancel","reason":REASON}) } else { json!({"decision":"deny","reason":REASON}) };
        self.host_reply(rpc, Some(reply), out);
        self.emit(out, AgentEvent::Notice { severity: Severity::Warning, text: text.into(), detail: valid(tool).then(|| tool.to_owned()) });
    }

    pub(super) fn callback(&mut self, rpc: Value, method: &str, params: &Value, out: &mut Outbox) {
        if !(rpc.is_i64() || rpc.is_u64() || rpc.as_str().is_some_and(valid)) {
            return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        }
        let question = match method {
            "session/requestRuntimePreferences" => return self.host_reply(rpc, Some(json!({"nativeSearchEnhancementsEnabled":false,"askUserQuestionAutoResolutionEnabled":false,"agentAlwaysBackgroundEnabled":false})), out),
            "session/readReplyLanguage" => return self.host_reply(rpc, Some(json!({"language":null})), out),
            "interaction/requestPermission" => false,
            "interaction/requestUserInput" => true,
            _ => {
                self.unread.unknown = self.unread.unknown.saturating_add(1);
                return self.host_reply(rpc, None, out);
            }
        };
        let deny = if question { json!({"action":"cancel"}) } else { json!({"decision":"deny"}) };
        let request = field(params, "requestId");
        let operation = field(params, "toolCallId");
        let origin = params.get("origin");
        let agent = origin.filter(|child| child["kind"] == "subagent" && child["parentSessionId"] == params["sessionId"] && valid(field(child, "childTurnId")) && child["childTurnId"] == params["turnId"]).and_then(|child| {
            let (id, known) = self.agents.get_key_value(&NativeId::from(field(child, "agentId")))?;
            (child["parentTurnId"] == known.turn && child["childSessionId"] == known.child).then(|| id.clone())
        });
        let turn = self.turn.as_ref().is_some_and(|t| {
            t.terminal.is_none()
                && match origin {
                    None => params["turnId"] == t.id.as_str() || question && params["turnId"].is_null() && elicitation(params),
                    Some(child) => {
                        child["kind"] == "subagent"
                            && valid(field(child, "agentId"))
                            && valid(field(child, "childSessionId"))
                            && child["parentSessionId"] == params["sessionId"]
                            && child["parentTurnId"] == t.id.as_str()
                            && valid(field(child, "childTurnId"))
                            && child["childTurnId"] == params["turnId"]
                    }
                }
        });
        if self.approvals.closed.contains(request) {
            return;
        }
        if !turn && agent.is_none() || !self.same_session(params) || !valid(request) || !valid(operation) {
            let current = self.turn.as_ref().map(|t| t.id.as_str());
            let owner = origin.map_or(&params["turnId"], |child| &child["parentTurnId"]).as_str().or(current);
            let stopped = owner.is_some_and(|owner| self.stopped.iter().any(|turn| turn.as_str() == owner));
            if !self.same_session(params) || stopped || self.approvals.declined.contains(request) {
                return self.host_reply(rpc, Some(deny), out);
            }
            if self.approvals.declined.len() >= 256 {
                self.approvals.declined.clear();
            }
            if valid(request) {
                self.approvals.declined.insert(request.into());
            }
            let text = match (turn || agent.is_some(), question) {
                (false, false) => OUTSIDE,
                (false, true) => OUTSIDE_QUESTION,
                (true, false) => UNSHOWN,
                (true, true) => UNASKED,
            };
            return self.refuse(rpc, question, field(params, "toolName"), text, out);
        }
        if let Some(pending) = self.approvals.active.values_mut().find(|p| p.request == request || p.rpc == rpc) {
            if fingerprint(params) != pending.fingerprint {
                return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
            }
            pending.rpc = rpc;
            return;
        }
        if self.approvals.active.len() >= 16 || self.approvals.closed.len() >= 4096 {
            return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        }
        let tool = field(params, "toolName");
        let form = if crate::hidden_text(params) {
            Err(UNSEEN)
        } else if question && tool == "ExitPlanMode" {
            plan_form(params).ok_or(UNSHOWN)
        } else if question {
            question_form(params).ok_or(UNASKED)
        } else {
            permission(params, &self.spec.cwd.path)
        };
        let (subject, mut options, shown) = match form {
            Ok(form) => form,
            Err(text) => return self.refuse(rpc, question, tool, text, out),
        };
        if agent.is_some() {
            options.retain(|option| option.kind != ApprovalChoice::DenyAndStop);
        }
        self.approvals.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: self.approvals.serial };
        let asked = if question { json!({"questions":params["questions"]}) } else { json!({"options":params["options"]}) };
        self.approvals.active.insert(id, Pending { request: request.into(), rpc, fingerprint: fingerprint(params), asked, options: options.clone(), agent: agent.clone() });
        let replaces_all = matches!(subject, ApprovalSubject::Edit { .. }) && params["input"]["replace_all"] == true;
        let replaces_all = replaces_all.then_some(phrase!("Replace all occurrences", "Заменить все вхождения"));
        let mut reason: Vec<&str> = replaces_all.into_iter().chain(shown.notices()).collect();
        reason.extend(params["reason"].as_str().filter(|s| valid(s)));
        let reason = (!reason.is_empty()).then(|| reason.join("\n"));
        let operation = self.turn.as_ref().filter(|_| agent.is_none()).map(|turn| match origin {
            Some(child) => turn.tool_key(&format!("tool_subagent_{}_{operation}", field(child, "agentId"))),
            None => turn.tool_key(operation),
        });
        let scope = agent.map_or(Scope::Foreground, Scope::Worker);
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(ApprovalRequest { id, operation, subject, options, reason, blocking: true }));
    }

    pub(super) fn resolve(&mut self, now: i64, id: ApprovalId, option: &str, answers: Answers, out: &mut Outbox) {
        let Some(pending) = self.approvals.active.get(&id) else { return self.reject(None, RejectReason::StaleApproval, None, out) };
        let Some(choice) = pending.options.iter().find(|o| o.id == option) else { return self.reject(None, RejectReason::Unsupported, None, out) };
        let stop = choice.kind == ApprovalChoice::DenyAndStop;
        let (resolution, result) = match choice.kind {
            ApprovalChoice::Answer => {
                let Some(result) = question_response(&pending.asked, answers) else {
                    self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
                    return self.reject(None, RejectReason::Refused, Some(phrase!("Review the answers and remove any secrets.", "Проверьте ответы и удалите секретные данные.")), out);
                };
                (ApprovalResolution::Answered, result)
            }
            ApprovalChoice::AllowOnce if option == "approve-plan" => (ApprovalResolution::Allowed, json!({"action":"accept","content":{"answer":"approve"}})),
            ApprovalChoice::AllowOnce => (ApprovalResolution::Allowed, json!({"decision":"allow"})),
            ApprovalChoice::AllowRule { .. } => {
                let Some(opt) = items(&pending.asked["options"]).iter().find(|o| o["optionId"] == option) else { return self.reject(None, RejectReason::Unsupported, None, out) };
                (ApprovalResolution::Allowed, json!({"decision":"allow","permissionUpdates":opt["response"]["permissionUpdates"]}))
            }
            _ if option == "cancel" => (ApprovalResolution::Denied, json!({"action":"cancel"})),
            _ => (ApprovalResolution::Denied, json!({"decision":"deny"})),
        };
        let Some(pending) = self.approvals.active.remove(&id) else {
            return;
        };
        let turn = self.turn.as_ref().filter(|_| pending.agent.is_none()).map(|t| t.id.clone());
        if turn.is_none() && pending.agent.is_none() {
            return;
        }
        let scope = pending.agent.clone().map_or(Scope::Foreground, Scope::Worker);
        let bytes = encode(json!({"id":pending.rpc,"result":result}));
        self.approvals.closed.insert(pending.request.clone());
        self.approvals.queued.insert(pending.request, (pending.rpc.clone(), pending.agent));
        self.emit(out, AgentEvent::ApprovalResolved { id, resolution });
        out.write_scoped(self.session, scope, turn.clone(), Some((id, ReplyKey::ZCode(pending.rpc))), bytes);
        if let Some(turn) = turn.filter(|_| stop) {
            self.interrupt(now, turn, out);
        }
    }

    pub(super) fn withdraw(&mut self, request: &str, out: &mut Outbox) {
        if let Some((rpc, _)) = self.approvals.queued.remove(request) {
            out.withdrawn.push(ReplyKey::ZCode(rpc));
        }
        if let Some(id) = self.approvals.active.iter().find_map(|(&id, p)| (p.request == request).then_some(id)) {
            self.approvals.active.remove(&id);
            self.approvals.closed.insert(request.into());
            self.emit(out, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
        }
    }

    pub(super) fn clear_requests(&mut self, owned: impl Fn(Option<&NativeId>) -> bool, out: &mut Outbox) {
        for (id, pending) in self.approvals.active.extract_if(|_, pending| owned(pending.agent.as_ref())) {
            self.approvals.closed.insert(pending.request);
            out.emit(self.session, Scope::Foreground, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
        }
        out.withdrawn.extend(self.approvals.queued.extract_if(|_, (_, agent)| owned(agent.as_ref())).map(|(_, (rpc, _))| ReplyKey::ZCode(rpc)));
    }
}
