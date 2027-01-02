use super::*;
mod async_forms;
pub(super) use async_forms::async_questions;
pub(crate) use async_forms::{parse_async_reply, START as ASYNC_REPLY_START};

const VOTE: &str = phrase!("Qwen Code could not confirm this decision. Check the session before responding again.", "Qwen Code не подтвердил решение. Проверьте сессию перед повторным ответом.");
const INVALID: &str = phrase!("Qwen Code requested an unsupported or sensitive action. Stop the turn to decline.", "Qwen Code запросил неподдерживаемое действие или конфиденциальные данные. Остановите ход, чтобы отклонить запрос.");

#[derive(Default)]
pub(super) struct Decisions {
    pub pending: HashMap<String, Pending>,
    serial: u32,
    done: Recent,
}
pub(super) struct Pending {
    pub id: ApprovalId,
    pub attempt: ApprovalId,
    pub scope: Scope,
    request: ApprovalRequest,
    pub vote: Option<(String, ApprovalResolution)>,
    awaiting_snapshot: bool,
    unconfirmed: bool,
    pub discarded: bool,
}

fn question(i: usize, v: &Value) -> Option<Question> {
    let id = i.to_string();
    if v.get("answerKey").is_some_and(|k| k != &id) || v["secret"] == true || v["isSecret"] == true || v["type"] == "password" {
        return None;
    }
    let text = field(v, "question");
    let header = field(v, "header");
    if text.trim().is_empty() || text.len() > 4096 || header.len() > 256 || header.contains(char::is_control) {
        return None;
    }
    let choices = list(&v["options"]);
    if choices.len() > 64 {
        return None;
    }
    let mut labels = HashSet::new();
    let choices = choices
        .iter()
        .map(|o| {
            let label = field(o, "label");
            let desc = field(o, "description");
            if !safe(label) || !labels.insert(label) || desc.len() > 2048 {
                return None;
            }
            Some(QuestionChoice { label: label.into(), description: desc.into() })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Question { id, header: header.into(), text: text.into(), choices, multiple: v["multiSelect"] == true, free_text: true, secret: false, optional: false })
}

fn subject(tool: &Value, cwd: &str) -> Option<ApprovalSubject> {
    let meta = &tool["_meta"];
    let raw = &tool["rawInput"];
    if meta["qwenInteractionKind"] == "user_question" || meta["toolName"] == "ask_user_question" && meta["provenance"] != "mcp" {
        let q = list(meta.get("qwenQuestions").unwrap_or(&raw["questions"]));
        if q.is_empty() || q.len() > 16 {
            return None;
        }
        return Some(ApprovalSubject::Questions(q.iter().enumerate().map(|(i, v)| question(i, v)).collect::<Option<_>>()?));
    }
    let op = crate::acp::operation(ProviderKind::Qwen, tool, cwd, None);
    if op.kind == OperationKind::Command {
        let command = raw["command"].as_str().or_else(|| raw.as_str())?;
        if command.trim().is_empty() || command.len() > 16384 || op.cwd.is_none() || op.input.is_none() {
            return None;
        }
        let extra = raw.as_object().into_iter().flatten().filter(|(k, _)| !matches!(k.as_str(), "command" | "cwd" | "directory" | "workdir")).map(|(k, v)| format!("{k} = {v}")).collect();
        return Some(ApprovalSubject::Command { command: command.into(), cwd: op.cwd, kind: CommandRequest::Run, extra });
    }
    if matches!(op.kind, OperationKind::Edit | OperationKind::Create | OperationKind::Delete) {
        let changes = crate::acp::changes(tool, op.kind);
        if !changes.is_empty() && changes.len() == list(&tool["content"]).iter().filter(|c| c["type"] == "diff").count() {
            return Some(ApprovalSubject::Edit { changes });
        }
    }
    let name = if op.title == "ACP" { field(meta, "toolName").to_owned() } else { op.title };
    if !safe(&name) {
        return None;
    }
    Some(ApprovalSubject::Tool { name, input: op.input?.to_string() })
}

fn options(v: &Value, form: bool) -> Option<Vec<ApprovalOption>> {
    let mut seen = HashSet::new();
    let mut options = vec![];
    for option in list(v) {
        let wire = field(option, "optionId");
        if !safe(wire) || !seen.insert(wire) || seen.len() > 32 {
            return None;
        }
        let (id, kind) = match (wire, field(option, "kind")) {
            ("proceed_once", "allow_once") if form => ("accept", ApprovalChoice::Answer),
            ("proceed_once", "allow_once") => (wire, ApprovalChoice::AllowOnce),
            ("cancel", "reject_once") => (wire, ApprovalChoice::Deny),
            _ => continue,
        };
        let label = field(option, "name");
        options.push(ApprovalOption { id: id.into(), kind, detail: safe(label).then(|| label.into()) });
    }
    (options.iter().any(|o| o.kind == ApprovalChoice::Deny) && (!form || options.iter().any(|o| o.kind == ApprovalChoice::Answer))).then_some(options)
}

fn answer(q: &[Question], answers: &Answers) -> Option<Value> {
    if q.len() != answers.0.len() {
        return None;
    }
    let mut record = json!({});
    for item in q {
        let selected = answers.0.get(&item.id)?;
        if selected.is_empty() || !item.multiple && selected.len() != 1 || selected.len() > 65 {
            return None;
        }
        let text = selected.join(", ");
        if text.len() > 16384 || selected.iter().any(|s| s.trim().is_empty() || s.contains(['\0', '\u{1e}', '\u{1f}']) || credential_marker(s)) {
            return None;
        }
        record[&item.id] = json!(text);
    }
    Some(record)
}

impl QwenAdapter {
    pub(super) fn permission(&mut self, v: &Value, out: &mut Outbox) {
        let key = field(v, "requestId");
        if !route_id(key) || self.decisions.done.set.contains(key) || self.turn.as_ref().is_none_or(|t| t.cancelling) {
            return;
        }
        let tool = &v["toolCall"];
        let raw = field(tool, "toolCallId");
        let Some(scope) = self.scope(tool) else {
            self.warn(out, INVALID);
            return;
        };
        let operation = self.turn.as_ref().and_then(|t| t.tools.get(raw)).map(|t| t.key.clone());
        let serialized = v.to_string();
        let valid = serialized.len() <= 256 << 10 && !crate::hidden_text(v) && !credential_marker(&serialized);
        let subject = if valid { subject(tool, &self.spec.cwd.path) } else { None };
        let form = matches!(subject, Some(ApprovalSubject::Questions(_)));
        let Some(mut options) = options(&v["options"], form) else {
            self.warn(out, INVALID);
            return;
        };
        let subject = subject.unwrap_or_else(|| {
            options.retain(|o| o.kind == ApprovalChoice::Deny);
            ApprovalSubject::Tool { name: "Qwen Code".into(), input: INVALID.into() }
        });
        self.offer(key, scope, operation, subject, options, out);
    }

    fn offer(&mut self, key: &str, scope: Scope, operation: Option<NativeId>, subject: ApprovalSubject, options: Vec<ApprovalOption>, out: &mut Outbox) {
        if let Some(old) = self.decisions.pending.get(key) {
            if old.request.subject != subject || old.scope != scope || old.request.options != options {
                self.withdraw(key, ApprovalResolution::Withdrawn, out);
                self.warn(out, INVALID)
            }
            return;
        }
        if self.decisions.pending.len() >= 32 || self.decisions.serial == u32::MAX {
            self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
            return;
        }
        self.decisions.serial += 1;
        let id = ApprovalId { connection: self.connection, serial: self.decisions.serial };
        let request = ApprovalRequest { id, operation, blocking: !key.starts_with("async:"), subject, reason: Some(format!("Qwen Code · {}", self.spec.cwd.path)), options };
        self.decisions.pending.insert(key.into(), Pending { id, attempt: id, scope: scope.clone(), request: request.clone(), vote: None, awaiting_snapshot: false, unconfirmed: false, discarded: false });
        out.emit(self.session, scope, AgentEvent::ApprovalRequested(request))
    }

    pub(super) fn resolve(&mut self, id: ApprovalId, option: &str, answers: Answers, out: &mut Outbox) {
        if self.turn.as_ref().is_none_or(|t| t.cancelling) {
            self.reject(out, None, RejectReason::StaleApproval, None);
            self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: false });
            return;
        }
        let Some((key, p)) = self.decisions.pending.iter_mut().find(|(_, p)| p.id == id && p.vote.is_none()) else {
            self.reject(out, None, RejectReason::StaleApproval, None);
            return;
        };
        let Some(choice) = p.request.options.iter().find(|o| o.id == option) else {
            self.reject(out, None, RejectReason::Unsupported, None);
            self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
            return;
        };
        let (wire, resolution) = match choice.kind {
            ApprovalChoice::Answer => ("proceed_once", ApprovalResolution::Answered),
            ApprovalChoice::AllowOnce => (option, ApprovalResolution::Allowed),
            ApprovalChoice::Deny => (option, ApprovalResolution::Denied),
            _ => return,
        };
        let mut body = json!({"outcome":{"outcome":"selected","optionId":wire}});
        if resolution == ApprovalResolution::Answered {
            let ApprovalSubject::Questions(items) = &p.request.subject else { return };
            let Some(values) = answer(items, &answers) else {
                self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
                self.warn(out, phrase!("Check all answers and omit secrets.", "Проверьте все ответы и исключите конфиденциальные данные."));
                return;
            };
            if let Some(tool_id) = key.strip_prefix("async:") {
                let Some(message) = async_forms::reply(tool_id, items, values) else {
                    self.emit(out, AgentEvent::ApprovalReplyFailed { id, retryable: true });
                    self.warn(out, phrase!("Shorten the answers to fit the Qwen Code message limit.", "Сократите ответы до допустимого размера сообщения Qwen Code."));
                    return;
                };
                let message_id = NativeId::unique();
                p.vote = Some((message_id.as_str().into(), resolution));
                let key = key.clone();
                self.request(Request::Vote(key), "/mid-turn-message", json!({"messageId":message_id,"message":message}), out);
                return;
            }
            body["answers"] = values;
        }
        p.vote = Some((wire.to_owned(), resolution));
        let key = key.clone();
        let path = format!("/permission/{key}");
        self.request(Request::Vote(key), &path, body, out)
    }

    pub(super) fn withdraw(&mut self, key: &str, resolution: ApprovalResolution, out: &mut Outbox) {
        if !route_id(key) && !key.strip_prefix("async:").is_some_and(safe) {
            return;
        }
        self.decisions.done.insert(key);
        if let Some(p) = self.decisions.pending.remove(key) {
            if let Some(op) = p.request.operation.as_ref() {
                if let Some(tool) = self.turn.as_mut().and_then(|t| t.tools.values_mut().find(|tool| tool.key == *op)) {
                    tool.decision = Some(resolution);
                }
            }
            if p.vote.is_some() {
                out.withdrawn.push(ReplyKey::Qwen(key.to_owned()));
            }
            if resolution == ApprovalResolution::Answered {
                out.confirmed_input.push((self.session, p.id));
            }
            out.emit(self.session, p.scope, AgentEvent::ApprovalResolved { id: p.id, resolution })
        }
    }

    pub(super) fn resolved(&mut self, v: &Value, first: bool, out: &mut Outbox) {
        let key = field(v, "requestId");
        if !route_id(key) {
            return;
        }
        let selected = field(&v["outcome"], "optionId");
        let voter = v["voterClientId"].as_str();
        let external = voter.is_some_and(|voter| self.client.as_deref() != Some(voter));
        let mut resolution = ApprovalResolution::Withdrawn;
        if let Some(p) = self.decisions.pending.get(key).filter(|_| !external) {
            if let Some((_, decision)) = p.vote.as_ref().filter(|(option, _)| option == selected) {
                if !p.unconfirmed {
                    return;
                }
                if *decision != ApprovalResolution::Answered || first && voter.is_some() {
                    resolution = *decision;
                }
            }
        }
        self.withdraw(key, resolution, out);
    }

    pub(super) fn vote_result(&mut self, key: String, status: u16, body: &Value, out: &mut Outbox) {
        let Some((wire, resolution)) = self.decisions.pending.get(&key).and_then(|p| p.vote.as_ref()) else {
            return;
        };
        if status == 200 && (!key.starts_with("async:") || body["accepted"] == true && body["messageId"] == wire.as_str()) {
            let resolution = *resolution;
            if key.starts_with("async:") {
                self.remember_mid_turn(wire.as_str().into(), true);
            }
            self.withdraw(&key, resolution, out)
        } else {
            if status != 404 {
                self.warn(out, VOTE)
            }
            let verify = status != 404 && !key.starts_with("async:") && self.turn.as_ref().is_some_and(|t| t.accepts_decisions());
            if !verify {
                self.withdraw(&key, ApprovalResolution::Withdrawn, out);
            } else if let Some(p) = self.decisions.pending.get_mut(&key) {
                p.unconfirmed = true;
            }
            if let Some(t) = self.turn.as_ref().filter(|_| self.has("session_status")) {
                self.request(Request::Status(t.id.clone(), verify.then_some(key)), "/status", Value::Null, out);
            } else if verify {
                self.check_snapshot(&key, out);
            }
        }
    }

    fn check_snapshot(&mut self, key: &str, out: &mut Outbox) {
        if let Some(p) = self.decisions.pending.get_mut(key) {
            p.awaiting_snapshot = true;
            self.sync(out);
        }
    }

    pub(super) fn vote_status(&mut self, key: &str, ok: bool, body: &Value, out: &mut Outbox) {
        if self.decisions.pending.get(key).is_none_or(|p| p.vote.is_none()) {
            return;
        }
        let items = &body["pendingInteractions"];
        if !ok || !items.is_array() || !body["hasActivePrompt"].is_boolean() {
            self.check_snapshot(key, out);
            return;
        }
        let active = body["hasActivePrompt"] == true && body.get("activePromptId").is_none_or(|id| self.turn.as_ref().is_some_and(|t| id == t.id.as_str()));
        self.checked_vote(key, active, items, out);
    }

    pub(super) fn recheck_votes(&mut self, active: bool, items: &Value, out: &mut Outbox) {
        let keys = self.decisions.pending.iter().filter(|(_, p)| p.awaiting_snapshot).map(|(key, _)| key.clone()).collect::<Vec<_>>();
        if keys.is_empty() {
            return;
        }
        for key in keys {
            self.checked_vote(&key, active, items, out);
        }
        self.finish_after_vote(out);
    }

    fn checked_vote(&mut self, key: &str, active: bool, items: &Value, out: &mut Outbox) {
        if !active || !self.turn.as_ref().is_some_and(|t| t.accepts_decisions()) || !list(items).iter().any(|row| row["requestId"] == key) {
            self.withdraw(key, ApprovalResolution::Withdrawn, out);
            return;
        }
        self.reopen(key, out);
    }

    pub(super) fn reopen_votes(&mut self, out: &mut Outbox) {
        let keys = self.decisions.pending.iter().filter(|(_, p)| p.discarded).map(|(key, _)| key.clone()).collect::<Vec<_>>();
        for key in keys {
            if self.turn.as_ref().is_some_and(|t| t.accepts_decisions()) {
                self.reopen(&key, out);
            } else {
                self.withdraw(&key, ApprovalResolution::Withdrawn, out);
            }
        }
        self.finish_after_vote(out);
    }

    fn reopen(&mut self, key: &str, out: &mut Outbox) {
        if let Some(p) = self.decisions.pending.get_mut(key) {
            let Some(serial) = self.decisions.serial.checked_add(1) else {
                self.disconnect(DisconnectReason::ProtocolError, LIMIT, out);
                return;
            };
            self.decisions.serial = serial;
            p.attempt = ApprovalId { connection: self.connection, serial };
            p.awaiting_snapshot = false;
            p.unconfirmed = false;
            p.discarded = false;
            p.vote = None;
            out.emit(self.session, p.scope.clone(), AgentEvent::ApprovalReplyFailed { id: p.id, retryable: true });
        }
    }

    pub(super) fn withdraw_stale(&mut self, items: &Value, out: &mut Outbox) {
        let Some(rows) = items.as_array() else { return };
        let stale = self.decisions.pending.iter().filter(|(id, p)| p.request.blocking && p.vote.is_none() && !rows.iter().any(|r| r["requestId"] == id.as_str())).map(|(id, _)| id.clone()).collect::<Vec<_>>();
        for id in stale {
            self.withdraw(&id, ApprovalResolution::Withdrawn, out);
        }
    }

    pub(super) fn pending_snapshot(&mut self, items: &Value, out: &mut Outbox) {
        self.withdraw_stale(items, out);
        let Some(rows) = items.as_array() else { return };
        for row in rows.iter().take(32) {
            if self.decisions.pending.contains_key(field(row, "requestId")) {
                continue;
            }
            let action = &row["action"];
            let tool = if row["kind"] == "user_question" {
                json!({"_meta":{"qwenInteractionKind":"user_question","qwenQuestions":row["questions"]}})
            } else {
                json!({"title":action["title"],"kind":action["type"],"content":action["content"],"locations":action["locations"],"rawInput":action["input"]})
            };
            self.permission(&json!({"requestId":row["requestId"],"toolCall":tool,"options":row["options"]}), out)
        }
    }
}
