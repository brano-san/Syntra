use super::*;
use syntra_core::phrase;

struct Prompt {
    fingerprint: u64,
    exits_plan: bool,
    rpc: Value,
    scope: Scope,
    operation: Option<NativeId>,
    input: Value,
    choices: Vec<Choice>,
}

struct Choice {
    option: ApprovalOption,
    update: Option<Value>,
}

#[derive(Default)]
pub(super) struct Approvals {
    seen: HashSet<String>,
    active: HashMap<ApprovalId, Prompt>,
    serial: u32,
}

impl Approvals {
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
    pub fn finish(&mut self, scope: &Scope) {
        self.active.retain(|_, p| &p.scope != scope)
    }
}

fn questions(input: &Value) -> Vec<Question> {
    items(&input["questions"])
        .iter()
        .filter_map(|q| {
            let text = q["question"].as_str()?;
            let choices = items(&q["options"]).iter().map(|o| QuestionChoice { label: string(o, "label").into(), description: string(o, "description").into() }).collect();
            Some(Question { id: text.into(), header: string(q, "header").into(), text: text.into(), choices, multiple: q["multiSelect"] == true, free_text: q["allowFreeText"] != false, secret: q["secret"] == true || q["isSecret"] == true, optional: false })
        })
        .collect()
}

fn valid_questions(input: &Value) -> bool {
    let rows = items(&input["questions"]);
    let mut keys = HashSet::new();
    !rows.is_empty() && rows.iter().all(|row| row["question"].as_str().is_some_and(|key| !key.trim().is_empty() && keys.insert(key)))
}

fn extra(request: &Value, input: &Value) -> Vec<String> {
    let mut list = Vec::new();
    if input["dangerouslyDisableSandbox"] == true {
        list.push(phrase!("Run outside sandbox", "Запуск вне песочницы").into())
    }
    if let Some(path) = request["blocked_path"].as_str() {
        list.push(format!("{} {path}", phrase!("Access path", "Доступ к пути")))
    }
    for obj in [request, input] {
        for permissions in [&obj["additional_permissions"], &obj["additionalPermissions"], &obj["permissions"]] {
            if let Some(entries) = permissions.as_object() {
                for (key, value) in entries {
                    let label = match key.as_str() {
                        "network" => phrase!("Network access", "Доступ к сети"),
                        "fileSystem" | "file_system" => phrase!("File access", "Доступ к файлам"),
                        "read" => phrase!("Read", "Чтение"),
                        "write" => phrase!("Write", "Запись"),
                        _ => key,
                    };
                    list.push(format!("{label} {}", value));
                }
            } else {
                for value in items(permissions) {
                    list.push(value.to_string())
                }
            }
        }
    }
    list
}

fn subject(name: &str, input: &Value, request: &Value, cwd: &str) -> ApprovalSubject {
    let path = string(input, "file_path");
    match name {
        "Bash" | "PowerShell" | "Powershell" => {
            ApprovalSubject::Command { command: capped(string(input, "command"), FIELD_BYTES), cwd: Some(input["cwd"].as_str().or(request["cwd"].as_str()).unwrap_or(cwd).into()), kind: CommandRequest::Run, extra: extra(request, input) }
        }
        "Edit" => ApprovalSubject::Edit { changes: vec![tools::proposed(path, string(input, "old_string"), string(input, "new_string"), ChangeKind::Modify)] },
        "Write" => ApprovalSubject::Edit { changes: vec![tools::proposed(path, "", string(input, "content"), ChangeKind::Add)] },
        "AskUserQuestion" => ApprovalSubject::Questions(questions(input)),
        "ExitPlanMode" if input.as_object().is_some_and(|o| o.len() == 1 && input["plan"].is_string()) => ApprovalSubject::Tool { name: name.into(), input: string(input, "plan").into() },
        _ => ApprovalSubject::Tool { name: name.into(), input: tools::capped_input(input) },
    }
}

fn suggestion(v: &Value, name: &str) -> Option<(ApprovalChoice, String)> {
    let destination = v["destination"].as_str()?;
    if !matches!(destination, "session" | "userSettings" | "projectSettings" | "localSettings") {
        return None;
    }
    let fields = match string(v, "type") {
        "setMode" => &["type", "destination", "mode"][..],
        "addRules" => &["type", "destination", "behavior", "rules"],
        "addDirectories" => &["type", "destination", "directories"],
        _ => return None,
    };
    if v.as_object()?.keys().any(|k| !fields.contains(&k.as_str())) {
        return None;
    }
    match string(v, "type") {
        "setMode" => {
            let mode = v["mode"].as_str()?;
            if permission(mode)? == PermissionMode::Full {
                return None;
            }
            Some((ApprovalChoice::AllowMode { mode: mode.into(), destination: destination.into() }, format!("{mode} ({destination})")))
        }
        "addRules" if v["behavior"] == "allow" => {
            let rules = items(&v["rules"]);
            if rules.is_empty() {
                return None;
            }
            let labels = rules
                .iter()
                .map(|rule| {
                    if rule.as_object()?.keys().any(|k| !matches!(k.as_str(), "ruleContent" | "toolName")) || !(rule["ruleContent"].is_null() || rule["ruleContent"].is_string()) {
                        return None;
                    }
                    let tool = rule["toolName"].as_str()?.trim();
                    if tool.is_empty() || tool != rule["toolName"] {
                        return None;
                    }
                    Some(match rule["ruleContent"].as_str() {
                        Some(content) => format!("{tool}({content})"),
                        None => tool.into(),
                    })
                })
                .collect::<Option<Vec<String>>>()?;
            let rule = labels.join(", ");
            let choice = if destination == "session" && rules.len() == 1 && rules[0]["toolName"] == name && rules[0]["ruleContent"].is_null() { ApprovalChoice::AllowSession } else { ApprovalChoice::AllowRule { rule: rule.clone() } };
            Some((choice, format!("{rule} ({destination})")))
        }
        "addDirectories" if !items(&v["directories"]).is_empty() => {
            let dirs = items(&v["directories"]).iter().map(Value::as_str).collect::<Option<Vec<_>>>()?.join(", ");
            let rule = format!("{} {dirs}", phrase!("Directories", "Каталоги"));
            Some((ApprovalChoice::AllowRule { rule: rule.clone() }, format!("{rule} ({destination})")))
        }
        _ => None,
    }
}

fn options(request: &Value, name: &str, serial: u32) -> Vec<Choice> {
    let mut offered = Vec::new();
    let mut add = |kind, detail, update| {
        let option = ApprovalOption { id: format!("o{serial}-{}", offered.len()), kind, detail };
        offered.push(Choice { option, update })
    };
    if name == "AskUserQuestion" {
        add(ApprovalChoice::Answer, None, None)
    } else {
        add(ApprovalChoice::AllowOnce, None, None);
        for v in items(&request["permission_suggestions"]) {
            if let Some((kind, detail)) = suggestion(v, name) {
                add(kind, Some(detail), Some(v.clone()))
            }
        }
    }
    add(ApprovalChoice::Deny, None, None);
    add(ApprovalChoice::DenyAndStop, None, None);
    offered
}

impl ClaudeAdapter {
    fn request_error(&self, rpc: Value, out: &mut Outbox) {
        out.write_urgent(
            self.session,
            None,
            encode(json!({"type":"control_response","response":{"request_id":rpc,"subtype":"error","error":"Syntra cannot show this request in full (invalid, unsupported or too large), so it was not approved. Split large writes into smaller edits."}})),
        );
    }

    pub(super) fn request(&mut self, scope: Scope, rpc: Value, mut request: Value, size: usize, out: &mut Outbox) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        (&scope, &request).hash(&mut hash);
        let fingerprint = hash.finish();
        if self.approvals.seen.contains(&rpc.to_string()) {
            if self.approvals.active.values().any(|p| p.rpc == rpc && p.fingerprint != fingerprint) {
                self.cancel(rpc.clone(), out);
                self.request_error(rpc, out);
            }
            return;
        }
        if !(rpc.is_string() || rpc.is_i64() || rpc.is_u64()) {
            self.request_error(rpc, out);
            return;
        }
        if self.approvals.seen.len() >= 65536 || self.approvals.active.len() >= 256 || rpc.as_str().is_some_and(|id| id.len() > 1024) {
            self.request_error(rpc, out);
            self.overflow(out);
            return;
        }
        self.approvals.seen.insert(rpc.to_string());
        if request["subtype"] != "can_use_tool" || !request["tool_name"].is_string() || !request["input"].is_object() {
            self.unknown += 1;
            out.write_urgent(self.session, None, encode(json!({"type":"control_response","response":{"request_id":rpc,"subtype":"error","error":"Unsupported control request"}})));
            return;
        }
        let input = &request["input"];
        let name = string(&request, "tool_name");
        if size > FIELD_BYTES
            || crate::hidden_text(&request)
            || matches!(name, "Bash" | "PowerShell" | "Powershell") && string(input, "command").trim().is_empty()
            || matches!(name, "Edit" | "Write") && (string(input, "file_path").is_empty() || size > FIELD_BYTES / 3)
            || name == "AskUserQuestion" && !valid_questions(input)
        {
            self.request_error(rpc, out);
            return;
        }
        let raw = request["tool_use_id"].as_str().filter(|id| !id.is_empty());
        let previous = raw.and_then(|id| self.workers.bound(id));
        let call = previous.and_then(|op| self.calls.get(op)).filter(|call| !call.ended);
        let scope = match call {
            Some(c) => c.scope.clone(),
            None if scope == Scope::Foreground => self.workers.scope(self.connection, request["parent_tool_use_id"].as_str(), request["agent_id"].as_str()),
            None => scope,
        };
        if previous.is_some() && self.turn(&scope).is_none() && !(scope == Scope::Foreground && self.sent.is_some()) {
            out.write_urgent(self.session, None, encode(json!({"type":"control_response","response":{"request_id":rpc,"subtype":"error","error":"Turn ended"}})));
            return;
        }
        self.begin(&scope, out);
        let operation = match raw {
            Some(id) => {
                let Some(key) = self.requested_tool(&scope, id, name) else {
                    self.request_error(rpc, out);
                    self.overflow(out);
                    return;
                };
                Some(key)
            }
            None => None,
        };
        self.approvals.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: self.approvals.serial };
        let input = request["input"].take();
        let name = string(&request, "tool_name");
        let mut choices = options(&request, name, id.serial);
        if name == "AskUserQuestion" && scope == Scope::Foreground && size <= 32768 && !crate::credential(&input.to_string()) {
            if let Some(choice) = choices.iter_mut().find(|c| c.option.kind == ApprovalChoice::Answer) {
                choice.option.id = "claude-input".into();
            }
        }
        let subject = subject(name, &input, &request, &self.spec.cwd.path);
        if name == "ExitPlanMode" {
            if let Some(text) = input["plan"].as_str() {
                let key = operation.clone().unwrap_or_else(|| format!("plan-{}-{}", self.connection.0, id.serial).into());
                out.emit(self.session, scope.clone(), AgentEvent::PlanProposed { key, text: capped(text, FIELD_BYTES).into() });
            }
        }
        let mut reason = request["decision_reason"].as_str().or(request["description"].as_str()).map(|s| capped(s, 4096));
        if !matches!(&subject, ApprovalSubject::Command { .. }) {
            let mut context = extra(&request, &input);
            if !context.is_empty() {
                context.extend(reason);
                reason = Some(context.join("\n"));
            }
        }
        if name == "Edit" && input["replace_all"] == true {
            reason = Some(format!("{}\n{}", phrase!("Replace all occurrences", "Заменить все вхождения"), reason.unwrap_or_default()));
        }
        let options = choices.iter().map(|c| c.option.clone()).collect();
        self.approvals.active.insert(id, Prompt { fingerprint, exits_plan: name == "ExitPlanMode", rpc, scope: scope.clone(), operation: operation.clone(), input, choices });
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(ApprovalRequest { id, operation, blocking: true, subject, reason, options }));
    }

    pub(super) fn cancel(&mut self, rpc: Value, out: &mut Outbox) {
        if rpc.is_i64() || rpc.is_u64() || rpc.as_str().is_some_and(|s| s.len() <= 1024) {
            out.withdrawn.push(crate::ReplyKey::Claude(rpc.clone()));
        }
        if self.approvals.seen.len() < 65536 && rpc.as_str().is_none_or(|s| s.len() <= 1024) {
            self.approvals.seen.insert(rpc.to_string());
        }
        if let Some(id) = self.approvals.active.iter().find(|(_, p)| p.rpc == rpc).map(|(id, _)| *id) {
            if let Some(prompt) = self.approvals.active.remove(&id) {
                out.emit(self.session, prompt.scope, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
            }
        }
    }

    pub(super) fn resolve(&mut self, id: ApprovalId, option: &str, answers: Answers, note: Option<String>, out: &mut Outbox) {
        let Some(mut p) = self.approvals.active.remove(&id) else {
            self.reject(out, None, RejectReason::StaleApproval, None);
            return;
        };
        let Some(index) = p.choices.iter().position(|c| c.option.id == option) else {
            out.emit(self.session, p.scope.clone(), AgentEvent::ApprovalReplyFailed { id, retryable: true });
            self.approvals.active.insert(id, p);
            self.reject(out, None, RejectReason::StaleApproval, None);
            return;
        };
        let choice = p.choices.swap_remove(index);
        let changes_mode = p.exits_plan || matches!(choice.option.kind, ApprovalChoice::AllowMode { .. });
        let (response, resolution) = match choice.option.kind {
            ApprovalChoice::Deny | ApprovalChoice::DenyAndStop => {
                if let Some(call) = p.operation.as_ref().and_then(|op| self.calls.get_mut(op)) {
                    call.denied = true
                }
                let mut deny = json!({"behavior":"deny","message":note.as_deref().unwrap_or("The user declined.")});
                if matches!(choice.option.kind, ApprovalChoice::DenyAndStop) {
                    deny["interrupt"] = true.into()
                }
                (deny, ApprovalResolution::Denied)
            }
            ApprovalChoice::Answer => {
                let mut mapped = serde_json::Map::new();
                for q in questions(&p.input) {
                    let Some(values) = answers.0.get(&q.id).filter(|v| !v.is_empty() && (q.multiple || v.len() == 1) && (q.free_text || v.iter().all(|s| q.choices.iter().any(|o| o.label == *s)))) else {
                        p.choices.push(choice);
                        out.emit(self.session, p.scope.clone(), AgentEvent::ApprovalReplyFailed { id, retryable: true });
                        self.approvals.active.insert(id, p);
                        return;
                    };
                    self.secret_sent |= q.secret;
                    mapped.insert(q.text, values.join(", ").into());
                }
                p.input["answers"] = Value::Object(mapped);
                let mut allow = json!({"behavior":"allow"});
                allow["updatedInput"] = p.input;
                (allow, ApprovalResolution::Answered)
            }
            _ => {
                let mut allow = json!({"behavior":"allow"});
                allow["updatedInput"] = p.input;
                if let Some(update) = choice.update {
                    allow["updatedPermissions"] = Value::Array(vec![update])
                }
                (allow, ApprovalResolution::Allowed)
            }
        };
        if changes_mode && resolution == ApprovalResolution::Allowed {
            self.mode_unconfirmed = true
        }
        let mut frame = json!({"type":"control_response","response":{"subtype":"success","request_id":p.rpc}});
        frame["response"]["response"] = response;
        let bytes = encode(frame);
        out.write_scoped(self.session, p.scope.clone(), self.turn(&p.scope).cloned(), Some((id, crate::ReplyKey::Claude(p.rpc))), bytes);
        out.emit(self.session, p.scope, AgentEvent::ApprovalResolved { id, resolution });
    }
}
