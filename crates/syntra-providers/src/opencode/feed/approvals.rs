use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT_APPROVAL: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, PartialEq, Eq)]
struct Request {
    scope: Scope,
    remote: String,
    question: bool,
}

struct Pending {
    owner: String,
    request: Request,
    operation: Option<NativeId>,
    questions: Vec<Question>,
    grant: bool,
    sent: Option<ApprovalResolution>,
    answers: Option<Value>,
}

#[derive(Default)]
pub(super) struct Approvals {
    pending: HashMap<ApprovalId, Pending>,
    closed: VecDeque<Request>,
    denied: HashSet<NativeId>,
    waiting: Vec<(Request, Value)>,
}

fn question(v: &Value, i: usize) -> Option<Question> {
    let text = v["question"].as_str()?.trim();
    let header = v["header"].as_str()?.trim();
    let options = v["options"].as_array()?;
    let free_text = v["custom"].as_bool().unwrap_or(true);
    if text.is_empty() || options.len() > 64 || (options.is_empty() && !free_text) {
        return None;
    }
    let mut labels = HashSet::new();
    let mut choices = Vec::new();
    for item in options {
        let label = item["label"].as_str()?;
        if label.trim().is_empty() || !labels.insert(label) {
            return None;
        }
        choices.push(QuestionChoice { label: label.into(), description: field(item, "description").into() });
    }
    Some(Question { id: i.to_string(), header: header.into(), text: text.into(), choices, multiple: v["multiple"].as_bool().unwrap_or(false), free_text, secret: false, optional: false })
}

pub(super) fn subject(v: &Value, form: bool, input: Option<&str>) -> Option<(ApprovalSubject, Option<String>)> {
    let raw = v.to_string();
    if raw.len() > 65536 || !safe(&raw) || crate::hidden_text(v) {
        return None;
    }
    if form {
        let data = v["questions"].as_array()?;
        if data.is_empty() || data.len() > 16 {
            return None;
        }
        let lower = raw.to_lowercase();
        if ["password", "access token", "api key", "api_key", "private key", "passphrase", "secret", "пароль", "токен", "ключ api"].iter().any(|s| lower.contains(s)) {
            return None;
        }
        let questions = data.iter().enumerate().map(|(i, v)| question(v, i)).collect::<Option<Vec<_>>>()?;
        return Some((ApprovalSubject::Questions(questions), None));
    }
    let name = v["permission"].as_str()?;
    let patterns = v["patterns"].as_array()?;
    if name.trim().is_empty() || patterns.is_empty() || !patterns.iter().all(|p| p.as_str().is_some_and(|s| !s.trim().is_empty())) {
        return None;
    }
    let metadata = &v["metadata"];
    let reason = format!("{name} · {}", v["patterns"]);
    let mut details = metadata.to_string();
    if let Some(input) = input {
        details.push('\n');
        details.push_str(input);
    }
    if name == "edit" {
        let changes = tools::changes(metadata);
        if !changes.is_empty() && changes.len() >= items(&metadata["files"]).len() && changes.iter().all(|c| c.diff.is_some()) {
            return Some((ApprovalSubject::Edit { changes }, Some(reason)));
        }
        return None;
    }
    if matches!(name, "bash" | "shell" | "powershell") {
        let args: Value = input.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let command = args["command"].as_str().or_else(|| metadata["command"].as_str());
        if let Some(command) = command.filter(|s| !s.trim().is_empty()) {
            let cwd = args["workdir"].as_str().or_else(|| args["cwd"].as_str()).or_else(|| metadata["cwd"].as_str()).map(String::from);
            return Some((ApprovalSubject::Command { command: command.into(), cwd, kind: CommandRequest::Run, extra: vec![details] }, Some(reason)));
        }
        return None;
    }
    Some((ApprovalSubject::Tool { name: name.into(), input: details }, Some(reason)))
}

fn ordered(questions: &[Question], answers: &Answers) -> Option<Value> {
    if questions.len() != answers.0.len() || questions.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for q in questions {
        let values = answers.0.get(&q.id)?;
        if values.is_empty() || (!q.multiple && values.len() != 1) || values.len() > q.choices.len() + 1 {
            return None;
        }
        let mut custom = q.free_text;
        let mut seen = HashSet::new();
        for answer in values {
            if answer.trim().is_empty() || answer.len() > 16384 || !safe(answer) || !seen.insert(answer) {
                return None;
            }
            if !q.choices.iter().any(|c| c.label == *answer) {
                if !custom {
                    return None;
                }
                custom = false;
            }
        }
        rows.push(values);
    }
    Some(json!({"answers":rows}))
}

impl Feed {
    pub(super) fn ask(&mut self, v: &Value, question: bool, out: &mut Outbox) {
        let (Some(sid), Some(remote)) = (key(&v["sessionID"]), key(&v["id"])) else { return };
        let Some(scope) = self.scope(sid) else { return };
        if scope == Scope::Foreground && self.turn.as_ref().is_none_or(|t| t.stopped) {
            return;
        }
        let request = Request { scope: scope.clone(), remote: remote.into(), question };
        if self.approvals.closed.contains(&request) || self.approvals.pending.values().any(|p| p.request == request) {
            return;
        }
        if self.approvals.pending.len() >= 64 {
            self.limit(out);
            return;
        }
        let mut operation = None;
        let mut input = None;
        if let Some(tool) = v.get("tool") {
            let Some(message) = key(&tool["messageID"]) else { return };
            let Some(call) = tool["callID"].as_str().filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)) else { return };
            if !self.messages.contains_key(&(scope.clone(), message.into())) {
                if !self.approvals.waiting.iter().any(|(r, _)| r == &request) && self.approvals.waiting.len() < 64 && v.to_string().len() <= 65536 {
                    self.approvals.waiting.push((request, v.clone()));
                }
                return;
            }
            let id = operation_key(sid, message, call);
            if let Some(Part::Tool { done, input: args }) = self.parts.get(&(scope.clone(), id.clone())) {
                if *done {
                    return;
                }
                input = args.as_deref();
            }
            operation = Some(id);
        }
        let Some(serial) = NEXT_APPROVAL.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)).ok() else {
            self.limit(out);
            return;
        };
        let id = ApprovalId { connection: self.connection, serial };
        let mut options = Vec::new();
        let valid = subject(v, question, input);
        let grant = valid.is_some();
        let (subject, reason) = if let Some(action) = valid {
            let (id, kind) = if question { ("accept", ApprovalChoice::Answer) } else { ("once", ApprovalChoice::AllowOnce) };
            options.push(ApprovalOption { id: id.into(), kind, detail: None });
            action
        } else {
            (
                ApprovalSubject::Tool {
                    name: "OpenCode".into(), input: phrase!("This request cannot be shown safely. Only rejection is available.", "Запрос нельзя безопасно показать. Его можно только отклонить.").into()
                },
                None,
            )
        };
        options.push(ApprovalOption { id: "reject".into(), kind: ApprovalChoice::Deny, detail: None });
        let questions = if let ApprovalSubject::Questions(q) = &subject { q.clone() } else { Vec::new() };
        self.approvals.pending.insert(id, Pending { owner: sid.to_owned(), request, operation: operation.clone(), questions, grant, answers: None, sent: None });
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(ApprovalRequest { id, operation, blocking: true, subject, reason, options }));
    }

    pub(super) fn retry_waiting(&mut self, out: &mut Outbox) {
        for (request, v) in std::mem::take(&mut self.approvals.waiting) {
            self.ask(&v, request.question, out)
        }
    }

    pub(in crate::opencode) fn reply(&mut self, id: ApprovalId, option: &str, answers: &Answers) -> Option<(String, Value, Scope)> {
        let pending = self.approvals.pending.get_mut(&id)?;
        if pending.sent.is_some() || !pending.grant && option != "reject" {
            return None;
        }
        let remote = &pending.request.remote;
        let (path, body, resolution) = match (pending.request.question, option) {
            (true, "accept") => (format!("/question/{remote}/reply"), ordered(&pending.questions, answers)?, ApprovalResolution::Answered),
            (true, "reject") => (format!("/question/{remote}/reject"), Value::Null, ApprovalResolution::Denied),
            (false, "once" | "reject") => (format!("/permission/{remote}/reply"), json!({"reply":option}), if option == "once" { ApprovalResolution::Allowed } else { ApprovalResolution::Denied }),
            _ => return None,
        };
        let mut body = if body.is_null() { json!({}) } else { body };
        body["sessionID"] = json!(pending.owner);
        pending.sent = Some(resolution);
        pending.answers = body.get("answers").cloned();
        Some((path, body, pending.request.scope.clone()))
    }

    pub(in crate::opencode) fn replied(&mut self, id: ApprovalId, success: bool, out: &mut Outbox) {
        let Some(sent) = self.approvals.pending.get(&id).and_then(|p| p.sent) else { return };
        if success {
            self.finish(id, sent, out)
        } else {
            out.opencode_receipts.push((self.session, id, false));
            self.approvals.pending.remove(&id);
            out.withdrawn.push(ReplyKey::OpenCode(json!(id)));
            out.emit(
                self.session,
                Scope::Foreground,
                AgentEvent::Notice {
                    severity: Severity::Warning,
                    text: phrase!("OpenCode did not confirm the response. Check the pending requests before continuing.", "OpenCode не подтвердил ответ. Перед продолжением проверьте ожидающие запросы.").into(),
                    detail: None,
                },
            );
        }
    }

    pub(super) fn resolve(&mut self, p: &Value, name: &str, out: &mut Outbox) {
        let (Some(sid), Some(remote)) = (key(&p["sessionID"]), key(&p["requestID"])) else { return };
        let Some(scope) = self.scope(sid) else { return };
        let request = Request { scope, remote: remote.into(), question: name.starts_with("question.") };
        let resolution = match name {
            "question.rejected" => ApprovalResolution::Denied,
            "question.replied" => ApprovalResolution::Answered,
            _ if p["reply"] == "reject" => ApprovalResolution::Denied,
            _ if p["reply"] == "once" || p["reply"] == "always" => ApprovalResolution::Allowed,
            _ => ApprovalResolution::Withdrawn,
        };
        self.approvals.waiting.retain(|(r, _)| r != &request);
        if let Some(id) = self.approvals.pending.iter().find_map(|(&id, p)| (p.request == request).then_some(id)) {
            if name == "question.replied" && p["answer"].is_object() && self.approvals.pending.get(&id).is_some_and(|item| item.sent == Some(ApprovalResolution::Answered)) {
                return;
            }
            let same = resolution != ApprovalResolution::Answered || self.approvals.pending.get(&id).and_then(|item| item.answers.as_ref()).is_none_or(|a| a == &p["answers"]);
            self.finish(id, if same { resolution } else { ApprovalResolution::Withdrawn }, out);
        } else {
            self.remember(request)
        }
    }

    fn remember(&mut self, request: Request) {
        if self.approvals.closed.len() >= 512 {
            self.approvals.closed.pop_front();
        }
        self.approvals.closed.push_back(request);
    }

    fn finish(&mut self, id: ApprovalId, resolution: ApprovalResolution, out: &mut Outbox) {
        let Some(p) = self.approvals.pending.remove(&id) else { return };
        if resolution == ApprovalResolution::Denied && p.request.scope == Scope::Foreground {
            if let Some(turn) = &mut self.turn {
                turn.denied = true
            }
        }
        if resolution == ApprovalResolution::Denied && self.approvals.denied.len() < MAX_PARTS {
            if let Some(key) = p.operation {
                self.approvals.denied.insert(key);
            }
        }
        if p.sent.is_some() {
            out.opencode_receipts.push((self.session, id, p.sent == Some(resolution)));
            out.withdrawn.push(ReplyKey::OpenCode(json!(id)));
            if p.sent == Some(resolution) && resolution == ApprovalResolution::Answered {
                out.confirmed_input.push((self.session, id));
            }
        } else {
            out.emit(self.session, p.request.scope.clone(), AgentEvent::ApprovalResolved { id, resolution });
        }
        self.remember(p.request);
    }

    fn withdraw(&mut self, test: impl Fn(&Pending) -> bool, out: &mut Outbox) {
        let ids = self.approvals.pending.iter().filter_map(|(&id, p)| test(p).then_some(id)).collect::<Vec<_>>();
        for id in ids {
            self.finish(id, ApprovalResolution::Withdrawn, out);
        }
    }

    pub(super) fn withdraw_scope(&mut self, scope: &Scope, out: &mut Outbox) {
        self.approvals.waiting.retain(|(request, _)| &request.scope != scope);
        self.withdraw(|p| &p.request.scope == scope, out)
    }

    pub(super) fn closed_tool(&mut self, id: &NativeId, out: &mut Outbox) -> bool {
        self.withdraw(|p| p.operation.as_ref() == Some(id), out);
        self.approvals.denied.remove(id)
    }

    pub(super) fn requests(&mut self, rows: &[Value], question: bool, out: &mut Outbox) {
        let active = rows.iter().filter_map(|row| Some((key(&row["sessionID"])?, key(&row["id"])?))).collect::<HashSet<_>>();
        let external = self.external.clone();
        let absent = |r: &Request| {
            let sid = match &r.scope {
                Scope::Foreground => external.as_str(),
                Scope::Worker(id) => id.as_str(),
            };
            r.question == question && !active.contains(&(sid, r.remote.as_str()))
        };
        self.approvals.waiting.retain(|(r, _)| !absent(r));
        self.withdraw(|p| absent(&p.request), out);
        for row in rows {
            self.ask(row, question, out)
        }
    }
}
