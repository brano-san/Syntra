use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

struct Pending {
    rpc: Value,
    scope: Scope,
    digest: u64,
    params: Value,
    operation: Option<NativeId>,
    form: bool,
    options: Vec<ApprovalOption>,
    turn: Option<NativeId>,
    detached: bool,
}

pub(super) struct Offer {
    pub scope: Scope,
    pub subject: ApprovalSubject,
    pub options: Vec<ApprovalOption>,
    pub operation: Option<NativeId>,
    pub shown: bool,
    pub reason: Option<String>,
    pub turn: Option<NativeId>,
    pub detached: bool,
}

#[derive(Default)]
pub(super) struct Approvals {
    seen: Recent<Value>,
    pub(super) serial: Arc<AtomicU32>,
    active: HashMap<ApprovalId, Pending>,
    queued: HashMap<Value, (Option<NativeId>, bool)>,
}

impl Approvals {
    pub(super) fn waiting(&self) -> bool {
        !self.active.is_empty()
    }
}

pub(super) fn invalid(id: &Value, code: i64) -> Vec<u8> {
    let message = match code {
        -32601 => "Method not found",
        -32800 => "Request cancelled",
        _ => "Invalid params",
    };
    encode(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
}

pub(super) fn cancelled(rpc: &Value, form: bool) -> Vec<u8> {
    let result = if form { json!({"action":"cancel"}) } else { json!({"outcome":{"outcome":"cancelled"}}) };
    encode(json!({"jsonrpc":"2.0","id":rpc,"result":result}))
}

fn options(params: &Value) -> Option<Vec<ApprovalOption>> {
    let mut ids = HashSet::new();
    let mut choices = vec![];
    for option in params["options"].as_array()? {
        let id = identifier(field(option, "optionId"))?;
        if !ids.insert(id) {
            return None;
        }
        let kind = match field(option, "kind") {
            "allow_once" => ApprovalChoice::AllowOnce,
            "reject_once" => ApprovalChoice::Deny,
            "reject_always" => ApprovalChoice::DenyAlways,
            _ => continue,
        };
        let repeats = |name: &str| {
            let words = name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
            match kind {
                ApprovalChoice::AllowOnce => matches!(words.as_str(), "allow" | "allow once" | "once" | "yes" | "approve" | "approve once"),
                ApprovalChoice::Deny => matches!(words.as_str(), "deny" | "deny once" | "reject" | "reject once" | "no" | "decline"),
                _ => matches!(words.as_str(), "always deny" | "deny always" | "always reject" | "reject always"),
            }
        };
        let Some(name) = identifier(field(option, "name")) else {
            if kind == ApprovalChoice::DenyAlways {
                continue;
            }
            return None;
        };
        let detail = (!repeats(name)).then(|| name.to_owned());
        choices.push(ApprovalOption { id: id.into(), kind, detail });
    }
    (choices.len() <= 8 && choices.iter().any(|o| matches!(o.kind, ApprovalChoice::Deny | ApprovalChoice::DenyAlways))).then_some(choices)
}

pub(super) fn declined(rpc: &Value, params: &Value, form: bool) -> Vec<u8> {
    if !form {
        let options = items(&params["options"]);
        if let Some(id) = options.iter().find(|o| o["kind"] == "reject_once").and_then(|o| identifier(field(o, "optionId"))).filter(|id| options.iter().filter(|o| field(o, "optionId") == *id).count() == 1) {
            return encode(json!({"jsonrpc":"2.0","id":rpc,"result":{"outcome":{"outcome":"selected","optionId":id}}}));
        }
    }
    cancelled(rpc, form)
}

fn approval_paths(current: &tools::Tool) -> impl Iterator<Item = String> + '_ {
    let warning = (current.hidden_paths > 0).then(|| format!("{} {}", phrase!("Tool paths hidden:", "Скрыто путей инструмента:"), current.hidden_paths));
    current.operation.paths.iter().chain(&current.additional_paths).cloned().chain(warning)
}

fn description(current: &tools::Tool) -> impl Iterator<Item = String> + '_ {
    let warning = current.partial_content.then(|| phrase!("Some content is not shown.", "Часть содержимого не показана.").to_owned());
    current.description.iter().cloned().chain(warning)
}

fn names_target(raw: &Value, kind: OperationKind) -> bool {
    let named = |value: &Value| value.as_str().is_some_and(|s| !s.trim().is_empty());
    if named(raw) {
        return matches!(kind, OperationKind::Command | OperationKind::Read | OperationKind::Edit | OperationKind::Delete | OperationKind::WebFetch);
    }
    let targets = ["command", "cmd", "path", "paths", "file", "files", "filePath", "file_path", "url", "uri"];
    targets.iter().any(|key| {
        let value = &raw[*key];
        named(value) || value.as_array().is_some_and(|values| !values.is_empty() && values.iter().all(named))
    })
}

const NO_PARAMETERS: &str = phrase!("The agent sent no parameters.", "Агент не передал параметры.");

fn approval_input(current: &tools::Tool) -> Option<String> {
    let input = current.operation.input.as_deref()?;
    if input != "{}" {
        return Some(input.to_owned());
    }
    Some(match &current.last_arguments {
        Some(previous) => format!("{}\n{previous}", phrase!("The agent sent no parameters in this request. Earlier arguments for this call are shown below.", "Агент не передал параметры в этом запросе. Ниже приведены прежние аргументы этого вызова.")),
        None => NO_PARAMETERS.to_owned(),
    })
}

fn subject(current: &tools::Tool) -> Option<ApprovalSubject> {
    if current.invalid_diff || current.incomplete_input {
        return None;
    }
    let op = &current.operation;
    let changes = current.approval_changes();
    let input = op.input.as_deref().unwrap_or_default();
    let raw: Value = serde_json::from_str(input).unwrap_or_default();
    if !changes.is_empty() {
        if op.kind == OperationKind::Command || !raw["command"].is_null() {
            return None;
        }
        return Some(ApprovalSubject::Edit { changes: changes.to_vec() });
    }
    let hidden_text = matches!(current.description.as_deref(), Some(tools::HIDDEN_TEXT | tools::LARGE_TEXT));
    let only_flags = raw.as_object().is_some_and(|fields| !fields.is_empty() && fields.values().all(|value| value.is_boolean() || value.is_null()));
    let needs_target = op.paths.is_empty() && (only_flags || current.partial_content) && matches!(op.kind, OperationKind::Read | OperationKind::Edit | OperationKind::Delete | OperationKind::Command | OperationKind::WebFetch);
    if (current.hidden_paths != 0 || current.hidden_title || hidden_text || needs_target) && !names_target(&raw, op.kind) {
        return None;
    }
    if input.is_empty() && !current.additional_paths.is_empty() {
        return None;
    }
    let mut extra: Vec<_> = approval_paths(current).chain(description(current)).collect();
    if op.kind == OperationKind::Command && input != "{}" {
        let command = raw["command"].as_str().or_else(|| raw.as_str()).unwrap_or(input);
        if !command.trim().is_empty() {
            if raw["command"].is_string() {
                for (key, value) in raw.as_object()? {
                    if key != "command" && !tools::DIRECTORIES.contains(&key.as_str()) && !value.is_null() {
                        extra.push(format!("{}: {value}", identifier(key)?));
                    }
                }
            }
            return Some(ApprovalSubject::Command { command: command.into(), cwd: Some(op.cwd.clone()?), kind: CommandRequest::Run, extra });
        }
    }
    if let Some(input) = approval_input(current) {
        extra.insert(0, input);
    }
    if extra.is_empty() {
        extra.push(current.source_title.clone().unwrap_or_else(|| NO_PARAMETERS.to_owned()));
    }
    Some(ApprovalSubject::Tool { name: op.title.clone(), input: extra.join("\n") })
}

fn reason(current: &tools::Tool, subject: &ApprovalSubject) -> Option<String> {
    let title = if current.hidden_title { Some(phrase!("Tool title hidden.", "Заголовок инструмента скрыт.").to_owned()) } else { current.source_title.clone() };
    let ApprovalSubject::Edit { changes } = subject else { return title };
    let paths = approval_paths(current).filter(|path| !changes.iter().any(|change| change.path == *path));
    let raw = approval_input(current);
    let details = title.into_iter().chain(raw).chain(paths).chain(description(current)).collect::<Vec<_>>().join("\n");
    (!details.is_empty()).then_some(details)
}

fn sensitive(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    crate::credential(&lower) || ["api key", "api_key", "api-key", "access token", "private key", "passphrase", "secret", "пароль", "токен", "ключ api"].iter().any(|name| lower.contains(name))
}

fn open_field(property: &Value) -> bool {
    let value = if property["type"] == "array" { &property["items"] } else { property };
    value["type"] != "boolean" && !["enum", "oneOf", "anyOf"].iter().any(|key| value[*key].as_array().is_some_and(|choices| !choices.is_empty()))
}

fn asks_secret(message: &str, schema: &Value, extended: bool) -> bool {
    let secret = |text: &str| sensitive(text) || extended && antigravity::forms::sensitive(text);
    let mut open = schema["properties"].as_object().into_iter().flatten().filter(|(_, property)| open_field(property)).peekable();
    open.peek().is_some() && (secret(message) || secret(field(schema, "title")) || secret(field(schema, "description")) || open.any(|(name, property)| secret(name) || secret(&property.to_string())))
}

fn choices(schema: &Value) -> Option<Vec<(String, String)>> {
    let mut choices = vec![];
    let mut labels = HashSet::new();
    if let Some(values) = schema["enum"].as_array() {
        for value in values {
            let value = identifier(value.as_str()?)?;
            if !labels.insert(value) {
                return None;
            }
            choices.push((value.to_string(), value.to_string()));
        }
    } else if let Some(values) = schema["oneOf"].as_array().or_else(|| schema["anyOf"].as_array()) {
        for value in values {
            let value_id = identifier(field(value, "const"))?;
            let label = identifier(field(value, "title")).unwrap_or(value_id);
            if !labels.insert(label) {
                return None;
            }
            choices.push((label.to_string(), value_id.to_string()));
        }
    }
    (choices.len() <= 32).then_some(choices)
}

const OMIT_OPTIONAL: &str = phrase!("Continue without optional fields", "Продолжить без необязательных полей");

fn form(params: &Value, extended: bool) -> Option<ApprovalSubject> {
    let message = params["message"].as_str()?;
    let schema = &params["requestedSchema"];
    if params["mode"] != "form" || schema["type"] != "object" || message.trim().is_empty() || tools::credentials(message) || asks_secret(message, schema, extended) {
        return None;
    }
    if extended && params.get("requestId").is_some() {
        return None;
    }
    let properties = schema["properties"].as_object()?;
    let required = items(&schema["required"]);
    if schema.get("required").is_some_and(|v| !v.is_array()) || required.len() > 12 || properties.is_empty() {
        return None;
    }
    let mut fields = HashSet::new();
    let mut questions = vec![];
    let names = required.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?;
    let extra = properties.keys().map(String::as_str).filter(|name| extended && !names.contains(name));
    for (i, name) in names.iter().copied().chain(extra).enumerate() {
        let name = identifier(name)?;
        if i >= 12 {
            return None;
        }
        if !fields.insert(name) {
            return None;
        }
        let property = properties.get(name)?;
        let multiple = property["type"] == "array";
        let value = if multiple { &property["items"] } else { property };
        let boolean = !multiple && value["type"] == "boolean";
        let constrained = ["format", "pattern", "const", "minLength", "maxLength"].iter().any(|k| value.get(k).is_some());
        let numeric = extended && !multiple && matches!(field(value, "type"), "integer" | "number");
        if !boolean && !numeric && value["type"] != "string" || (!extended || multiple) && constrained || !extended && (property.get("maxItems").is_some() || property.get("minItems").is_some()) {
            return None;
        }
        let choices = if boolean {
            if ["enum", "oneOf", "anyOf"].iter().any(|k| value.get(k).is_some()) {
                return None;
            }
            ["true", "false"].map(|label| QuestionChoice { label: label.into(), description: String::new() }).to_vec()
        } else {
            choices(value)?.into_iter().map(|(label, id)| QuestionChoice { description: if id == label { String::new() } else { id }, label }).collect::<Vec<_>>()
        };
        let free_text = choices.is_empty();
        if free_text && (multiple || ["enum", "oneOf", "anyOf"].iter().any(|k| value.get(k).is_some())) {
            return None;
        }
        let header = identifier(field(property, "title")).unwrap_or(name);
        let mut text = identifier(field(property, "description")).unwrap_or(message).to_owned();
        if extended {
            text.push_str(&antigravity::forms::hint(property)?);
        }
        questions.push(Question { id: name.into(), header: header.into(), text, choices, multiple, free_text, secret: false, optional: i >= required.len() });
    }
    let mut optional = vec![];
    for (name, property) in properties.iter().filter(|(name, _)| !fields.contains(name.as_str())) {
        let name = identifier(name)?;
        let label = match property.get("default") {
            Some(value) => format!("{name} = {value}"),
            None => name.to_owned(),
        };
        if optional.len() >= 32 || label.len() > 1024 || tools::credentials(&label) {
            return None;
        }
        optional.push(label);
    }
    if !optional.is_empty() {
        let note = format!("{} {}", phrase!("Optional fields not shown:", "Не показаны необязательные поля:"), optional.join(", "));
        if let Some(first) = questions.first_mut() {
            first.text.push('\n');
            first.text.push_str(&note);
        } else {
            questions.push(Question {
                id: "confirm".into(),
                header: String::new(),
                text: format!("{message}\n{note}"),
                choices: vec![QuestionChoice { label: OMIT_OPTIONAL.into(), description: String::new() }],
                multiple: false,
                free_text: false,
                secret: false,
                optional: false,
            });
        }
    }
    Some(ApprovalSubject::Questions(questions))
}

fn form_result(params: &Value, answers: Answers, extended: bool) -> Option<Value> {
    let schema = &params["requestedSchema"];
    if !extended && items(&schema["required"]).is_empty() {
        return (answers.0.len() == 1 && answers.0.get("confirm")?.as_slice() == [OMIT_OPTIONAL]).then(|| json!({"action":"accept","content":{}}));
    }
    if !extended && answers.0.len() != items(&schema["required"]).len() || items(&schema["required"]).iter().any(|field| !answers.0.contains_key(field.as_str().unwrap_or_default())) {
        return None;
    }
    let mut values = json!({});
    for (id, selected) in &answers.0 {
        let property = schema["properties"].get(id)?;
        let multiple = property["type"] == "array";
        let choices = choices(if multiple { &property["items"] } else { property })?;
        if selected.is_empty() || !multiple && selected.len() != 1 {
            return None;
        }
        if extended {
            if selected.iter().any(|text| open_field(property) && antigravity::forms::sensitive(text) || text.len() > 16 << 10) {
                return None;
            }
            if matches!(field(property, "type"), "number" | "integer") {
                values[id] = antigravity::forms::number(property, selected.first()?)?;
                continue;
            }
            if multiple {
                antigravity::forms::validate(property, selected.len())?;
            }
        }
        if property["type"] == "boolean" {
            values[id] = json!(selected.first()?.parse::<bool>().ok()?);
            continue;
        }
        let mut seen = HashSet::new();
        let mut result = vec![];
        for s in selected {
            if s.trim().is_empty() || s.len() > 16 << 10 || !seen.insert(s) || choices.is_empty() && sensitive(s) {
                return None;
            }
            if choices.is_empty() {
                result.push(s)
            } else {
                result.push(&choices.iter().find(|(label, _)| label == s)?.1)
            }
        }
        if extended && !multiple {
            antigravity::forms::validate(property, result.first()?.chars().count())?;
        }
        values[id] = if multiple { json!(result) } else { json!(result.first()?) };
    }
    Some(json!({"action":"accept","content":values}))
}

impl AcpAdapter {
    pub(super) fn decline_request(&self, rpc: &Value, params: &Value, form: bool, out: &mut Outbox) {
        out.write_urgent(self.session, None, declined(rpc, params, form));
        self.emit(out, AgentEvent::Notice { severity: Severity::Warning, text: phrase!("Unsupported ACP request declined.", "Неподдерживаемый запрос ACP отклонён.").into(), detail: None });
    }

    fn remember_rpc(&mut self, rpc: &Value, out: &mut Outbox) {
        if let Some(oldest) = self.approvals.seen.insert(rpc.clone()) {
            if self.approvals.queued.remove(&oldest).is_some() {
                out.withdrawn.push(ReplyKey::Acp(oldest));
            }
        }
    }

    pub(super) fn incoming(&mut self, method: &str, rpc: &Value, params: &Value, out: &mut Outbox) {
        let is_form = method == "elicitation/create";
        let supported = is_form || method == "session/request_permission";
        let pending = self.approvals.active.values().find(|p| p.rpc == *rpc);
        if self.approvals.seen.keys.contains(rpc) || pending.is_some() {
            if self.approvals.queued.contains_key(rpc) || pending.is_some_and(|p| !supported || p.digest != tools::digest(params) || p.form != is_form) {
                self.withdraw(rpc, out);
            }
            return;
        }
        if !supported {
            out.write_urgent(self.session, None, invalid(rpc, -32601));
            return;
        }
        if self.approvals.active.len() >= 16 {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return;
        }
        self.remember_rpc(rpc, out);
        if self.kimi.is_some() {
            self.kimi_request(rpc, params, is_form, out);
            return;
        }
        if self.probe || !self.same_session(params) || !self.accepts_requests() {
            out.write_urgent(self.session, None, cancelled(rpc, is_form));
            return;
        }
        if crate::hidden_text(params) || params.to_string().len() > 256 << 10 {
            self.decline_request(rpc, params, is_form, out);
            return;
        }
        if is_form && params["mode"] != "form" {
            out.write_urgent(self.session, None, invalid(rpc, -32602));
            return;
        }
        self.open_background();
        self.touch();
        self.begin(out);
        let tool = &params["toolCall"];
        let Some(scope) = self.scope(if is_form { params } else { tool }, out) else {
            self.decline_request(rpc, params, is_form, out);
            return;
        };
        let Some((subject, options, operation)) = self.request_fields(params, &scope, is_form, out) else {
            out.write_urgent(self.session, None, declined(rpc, params, is_form));
            let reason = if is_form {
                phrase!(
                    "Syntra declined the form because it contains unsupported or sensitive fields. Ask the agent to use a simple form without secrets.",
                    "Syntra отклонила форму с неподдерживаемыми или конфиденциальными полями. Попросите агента задать простой вопрос без секретных данных."
                )
            } else if options(params).is_none() {
                phrase!(
                    "Syntra denied permission because the agent did not offer valid choices with a one-time refusal. Ask for a new permission request.",
                    "Syntra не выдала разрешение. Агент не предложил корректные варианты с разовым отказом. Попросите его запросить разрешение заново."
                )
            } else {
                phrase!(
                    "Syntra denied permission because it could not verify the tool inputs or changes. Ask the agent to show the full command or patch.",
                    "Syntra не выдала разрешение. Не удалось проверить параметры инструмента или изменения. Попросите агента показать полную команду или патч."
                )
            };
            let text = format!("{} · {reason}", self.agent.label());
            out.emit(self.session, scope, AgentEvent::Notice { severity: Severity::Warning, text, detail: None });
            return;
        };
        let Some(id) = self.next_approval(out) else { return };
        let reason = if is_form {
            params["message"].as_str().map(str::to_owned)
        } else {
            let raw = field(if tool.is_null() { params } else { tool }, "toolCallId");
            self.turn.as_ref().and_then(|turn| turn.tools.get(raw)).and_then(|current| reason(current, &subject))
        };
        let request = ApprovalRequest { id, subject, operation: operation.clone(), blocking: true, options: options.clone(), reason };
        self.approvals
            .active
            .insert(id, Pending { rpc: rpc.clone(), scope: scope.clone(), digest: tools::digest(params), params: if is_form { params.clone() } else { Value::Null }, operation, form: is_form, options, turn: self.turn.as_ref().map(|t| t.id.clone()), detached: false });
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(request))
    }

    fn next_approval(&mut self, out: &mut Outbox) -> Option<ApprovalId> {
        let Ok(last) = self.approvals.serial.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |serial| serial.checked_add(1)) else {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return None;
        };
        Some(ApprovalId { connection: self.connection, serial: last + 1 })
    }

    pub(super) fn offer(&mut self, rpc: &Value, params: &Value, form: bool, offer: Offer, out: &mut Outbox) {
        let Some(id) = self.next_approval(out) else { return };
        let Offer { scope, subject, options, operation, shown, reason, turn, detached } = offer;
        let request = ApprovalRequest { id, subject, operation: operation.clone().filter(|_| shown), blocking: true, options: options.clone(), reason };
        self.approvals.active.insert(id, Pending { rpc: rpc.clone(), scope: scope.clone(), digest: tools::digest(params), params: if form { params.clone() } else { Value::Null }, operation, form, options, turn, detached });
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(request))
    }

    fn request_fields(&mut self, params: &Value, scope: &Scope, is_form: bool, out: &mut Outbox) -> Option<(ApprovalSubject, Vec<ApprovalOption>, Option<NativeId>)> {
        if is_form {
            let operation = self.turn.as_ref()?.tools.get(field(params, "toolCallId")).map(|t| t.key.clone());
            let choices = vec![ApprovalOption { id: "accept".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "decline".into(), kind: ApprovalChoice::Deny, detail: None }];
            return Some((form(params, self.google.is_some())?, choices, operation));
        }
        let options = options(params)?;
        let tool = &params["toolCall"];
        let bare = params.get("toolCallId").is_some();
        if bare && (self.agent != ProviderKind::Acp(AcpAgent::DeepSeek) || params.get("toolCall").is_some() || ["rawInput", "kind", "locations", "content"].iter().any(|field| params.get(*field).is_some())) {
            return None;
        }
        let by_id = bare || tool.as_object().is_some_and(|obj| obj.len() == 1 && obj.contains_key("toolCallId"));
        let id = tool_id(field(if bare { params } else { tool }, "toolCallId"))?;
        if !by_id {
            self.tool(scope.clone(), tool, tools::Source::Permission, out)?;
        }
        let current = self.turn.as_ref()?.tools.get(id)?;
        if &current.scope != scope || by_id && (current.denied || current.operation.input.is_none() && current.approval_changes().is_empty()) {
            return None;
        }
        Some((subject(current)?, options, Some(current.key.clone())))
    }

    pub(super) fn resolve(&mut self, id: ApprovalId, option: &str, answers: Answers, out: &mut Outbox) {
        let Some(p) = self.approvals.active.get(&id) else {
            self.reject(out, None, RejectReason::StaleApproval, None);
            return;
        };
        let Some(choice) = p.options.iter().find(|o| o.id == option) else {
            self.reject(out, None, RejectReason::Unsupported, None);
            return;
        };
        let (resolution, result) = match &choice.kind {
            ApprovalChoice::Answer => {
                let content = if self.kimi.is_some() { kimi::forms::reply(&p.params, &answers) } else { form_result(&p.params, answers, self.google.is_some()) };
                let Some(content) = content else {
                    self.reject(out, None, RejectReason::Refused, Some(phrase!("Check the answers. Do not send secrets.", "Проверьте ответы. Не отправляйте секреты.")));
                    self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
                    return;
                };
                (ApprovalResolution::Answered, content)
            }
            ApprovalChoice::Deny if p.form => (ApprovalResolution::Denied, json!({"action":"decline"})),
            kind => {
                let resolution = if matches!(kind, ApprovalChoice::AllowOnce | ApprovalChoice::AllowSession) { ApprovalResolution::Allowed } else { ApprovalResolution::Denied };
                (resolution, json!({"outcome":{"outcome":"selected","optionId":option}}))
            }
        };
        let Some(p) = self.approvals.active.remove(&id) else { return };
        if !p.form && resolution == ApprovalResolution::Denied {
            if let Some(tool) = self.turn.as_mut().and_then(|turn| turn.tools.values_mut().find(|tool| Some(&tool.key) == p.operation.as_ref())) {
                tool.denied = true
            }
            if let (Some(kimi), Some(key)) = (self.kimi.as_mut(), &p.operation) {
                kimi.denied(key);
            }
        }
        self.touch();
        let bytes = encode(json!({"jsonrpc":"2.0","id":p.rpc,"result":result}));
        self.remember_rpc(&p.rpc, out);
        self.approvals.queued.insert(p.rpc.clone(), (p.operation, p.detached));
        out.emit(self.session, p.scope.clone(), AgentEvent::ApprovalResolved { id, resolution });
        out.write_scoped(self.session, p.scope, p.turn, Some((id, ReplyKey::Acp(p.rpc))), bytes)
    }

    pub(super) fn withdraw(&mut self, rpc: &Value, out: &mut Outbox) {
        if !valid_rpc(rpc) {
            return;
        }
        if self.approvals.queued.remove(rpc).is_some() {
            out.withdrawn.push(ReplyKey::Acp(rpc.clone()));
        }
        let Some(id) = self.approvals.active.iter().find_map(|(&id, p)| (p.rpc == *rpc).then_some(id)) else { return };
        if let Some(p) = self.approvals.active.remove(&id) {
            self.touch();
            out.emit(self.session, p.scope, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
            out.write_urgent(self.session, None, invalid(rpc, -32800));
        }
    }

    pub(super) fn tool_closed(&mut self, key: &NativeId, out: &mut Outbox) {
        let ids = self.approvals.active.values().filter(|p| p.operation.as_ref() == Some(key)).map(|p| &p.rpc).chain(self.approvals.queued.iter().filter_map(|(rpc, (op, _))| (op.as_ref() == Some(key)).then_some(rpc))).cloned().collect::<Vec<_>>();
        for id in ids {
            self.withdraw(&id, out)
        }
    }

    pub(super) fn cancel_requests(&mut self, notify: bool, out: &mut Outbox) {
        out.withdrawn.extend(self.approvals.queued.extract_if(|_, (_, detached)| self.closed || !*detached).map(|(rpc, _)| ReplyKey::Acp(rpc)));
        for (id, p) in self.approvals.active.extract_if(|_, p| self.closed || !p.detached) {
            out.emit(self.session, p.scope, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Withdrawn });
            if notify {
                out.write_urgent(self.session, None, cancelled(&p.rpc, p.form));
            }
        }
    }
}
