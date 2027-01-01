use super::*;

struct Pending {
    request: String,
    rpc: Value,
    params: Value,
    options: Vec<ApprovalOption>,
    agent: Option<NativeId>,
}

#[derive(Default)]
pub(super) struct Approvals {
    serial: u32,
    active: HashMap<ApprovalId, Pending>,
    closed: HashSet<String>,
    queued: HashMap<String, (Value, Option<NativeId>)>,
}

fn question_form(params: &Value) -> Option<Vec<Question>> {
    if params["toolName"] != "AskUserQuestion" {
        return None;
    }
    let questions = params["questions"].as_array()?;
    if !(1..=16).contains(&questions.len()) {
        return None;
    }
    let mut keys = HashSet::new();
    questions
        .iter()
        .enumerate()
        .map(|(index, q)| {
            let text = q["question"].as_str()?;
            let header = q["header"].as_str()?;
            let choices = q["options"].as_array()?;
            if !valid(text) || !valid(header) || !keys.insert(text) || !(1..=64).contains(&choices.len()) {
                return None;
            }
            let mut labels = HashSet::new();
            let choices = choices
                .iter()
                .map(|option| {
                    let label = option["label"].as_str()?;
                    let value = option["value"].as_str()?;
                    if !valid(label) || !valid(value) || !labels.insert(label) {
                        return None;
                    }
                    Some(QuestionChoice { label: label.to_owned(), description: field(option, "description").to_owned() })
                })
                .collect::<Option<_>>()?;
            Some(Question { id: index.to_string(), header: header.into(), text: text.into(), choices, multiple: q["multiSelect"] == true, free_text: true, secret: false, optional: false })
        })
        .collect()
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
            if value.trim().is_empty() || value.len() > 8192 || credential_marker(value) || value.contains(['\0', '\u{1e}', '\u{1f}']) {
                return None;
            }
            let answer = items(&q["options"]).iter().find(|o| o["label"] == *value).map_or(value.as_str(), |o| field(o, "value"));
            resolved.push(answer);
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

fn project_rule(params: &Value, response: &Value) -> Option<String> {
    let [update] = items(&response["permissionUpdates"]) else { return None };
    if update["type"] != "addRules" || update["behavior"] != "allow" {
        return None;
    }
    let [rule] = items(&update["rules"]) else { return None };
    let text = rule["ruleContent"].as_str()?;
    if rule["toolName"] != params["toolName"] || !valid(text) {
        return None;
    }
    Some(format!("{}({})", field(rule, "toolName"), text))
}

fn permission(params: &Value, cwd: &str) -> Option<(ApprovalSubject, Vec<ApprovalOption>)> {
    let tool = params["toolName"].as_str()?;
    let input = params.get("input")?;
    if !valid(tool) || !input.is_object() || !matches!(field(params, "riskLevel"), "low" | "medium" | "high" | "critical") {
        return None;
    }
    let subject = if matches!(tool, "Bash" | "PowerShell") {
        let command = input["command"].as_str()?.trim();
        if command.is_empty() {
            return None;
        }
        let extra = input.as_object()?.iter().filter(|(k, _)| k.as_str() != "command").map(|(k, v)| format!("{k} = {v}")).collect();
        ApprovalSubject::Command { command: command.into(), cwd: Some(input["cwd"].as_str().unwrap_or(cwd).to_owned()), kind: CommandRequest::Run, extra }
    } else {
        ApprovalSubject::Tool { name: tool.to_owned(), input: format!("{cwd}\n{input}") }
    };
    let mut options = vec![];
    let mut keys = HashSet::new();
    for opt in params["options"].as_array()? {
        let id = opt["optionId"].as_str()?;
        let response = &opt["response"];
        if !keys.insert(id) || !response["modifiedInput"].is_null() {
            return None;
        }
        let kind = match (id, field(opt, "kind"), field(response, "decision")) {
            ("allow_once", "allow_once", "allow") if response.get("permissionUpdates").is_none() => ApprovalChoice::AllowOnce,
            ("deny", "deny", "deny") => ApprovalChoice::Deny,
            ("allow_project", "allow_always", "allow") => {
                let Some(rule) = project_rule(params, response) else { continue };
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
    Some((subject, options))
}

impl ZCode {
    fn host_reply(&self, id: Value, result: Option<Value>, out: &mut Outbox) {
        let response = match result {
            Some(result) => json!({"id":id,"result":result}),
            None => json!({"id":id,"error":{"code":-32601,"message":"Unsupported host request"}}),
        };
        out.write((!self.probe).then_some(self.session), encode(response));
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
                    None => params["turnId"] == t.id.as_str(),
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
            return self.host_reply(rpc, Some(deny), out);
        }
        if let Some(pending) = self.approvals.active.values_mut().find(|p| p.request == request || p.rpc == rpc) {
            if *params != pending.params {
                return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
            }
            pending.rpc = rpc;
            return;
        }
        if self.approvals.active.len() >= 16 || self.approvals.closed.len() >= 4096 {
            return self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
        }
        let raw = params.to_string();
        if raw.len() > 128 << 10 || credential_marker(&raw) || crate::hidden_text(params) {
            return self.host_reply(rpc, Some(deny), out);
        }
        let fields = if question
            && params["toolName"] == "ExitPlanMode"
            && params["schema"]["interaction"] == "plan_approval"
            && params["schema"]["toolName"] == "ExitPlanMode"
            && params["questions"][0]["options"][0]["value"] == "approve"
            && params["input"]["plan"].as_str().is_some_and(|s| !s.trim().is_empty())
        {
            let name = phrase!("Exit plan mode and implement this plan?", "Выйти из режима планирования и приступить к выполнению плана?");
            Some((
                ApprovalSubject::Tool { name: name.into(), input: params["input"].to_string() },
                vec![ApprovalOption { id: "approve-plan".into(), kind: ApprovalChoice::AllowOnce, detail: None }, ApprovalOption { id: "cancel".into(), kind: ApprovalChoice::Deny, detail: None }],
            ))
        } else if question {
            question_form(params).map(|questions| (ApprovalSubject::Questions(questions), vec![ApprovalOption { id: "zcode-input".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "cancel".into(), kind: ApprovalChoice::Deny, detail: None }]))
        } else {
            permission(params, &self.spec.cwd.path)
        };
        let Some((subject, mut options)) = fields else { return self.host_reply(rpc, Some(deny), out) };
        if agent.is_some() {
            options.retain(|option| option.kind != ApprovalChoice::DenyAndStop);
        }
        self.approvals.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: self.approvals.serial };
        self.approvals.active.insert(id, Pending { request: request.into(), rpc, params: params.clone(), options: options.clone(), agent: agent.clone() });
        let reason = params["reason"].as_str().filter(|s| valid(s)).map(str::to_owned);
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
                let Some(result) = question_response(&pending.params, answers) else {
                    self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
                    return self.reject(None, RejectReason::Refused, Some(phrase!("Review the answers and remove any secrets.", "Проверьте ответы и удалите секретные данные.")), out);
                };
                (ApprovalResolution::Answered, result)
            }
            ApprovalChoice::AllowOnce if option == "approve-plan" => (ApprovalResolution::Allowed, json!({"action":"accept","content":{"answer":"approve"}})),
            ApprovalChoice::AllowOnce => (ApprovalResolution::Allowed, json!({"decision":"allow"})),
            ApprovalChoice::AllowRule { .. } => {
                let Some(opt) = items(&pending.params["options"]).iter().find(|o| o["optionId"] == option) else { return self.reject(None, RejectReason::Unsupported, None, out) };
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
