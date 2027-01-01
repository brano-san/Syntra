use super::*;

pub(crate) const START: &str = "<ask_user_reply>";
const END: &str = "</ask_user_reply>";
const MAX_MESSAGE: usize = 16 * 1024;

pub(in crate::qwen) fn async_questions(v: &Value) -> Option<Vec<Question>> {
    let meta = &v["_meta"];
    if meta["toolName"] != "ask_user_question_async" || meta["provenance"] == "mcp" || meta["agent"]["kind"] == "subagent" || meta["subagentProgress"] == true || !meta["parentToolCallId"].is_null() || !meta["backgroundTurn"].is_null() || !v["backgroundTurn"].is_null() {
        return None;
    }
    let raw = &v["rawInput"];
    let rows = raw["questions"].as_array()?;
    if !(1..=16).contains(&rows.len()) || crate::hidden_text(raw) {
        return None;
    }
    let body = raw.to_string();
    if body.len() > 256 << 10 || credential_marker(&body) {
        return None;
    }
    rows.iter().enumerate().map(|(i, v)| question(i, v)).collect()
}

pub(super) fn reply(tool_id: &str, questions: &[Question], values: Value) -> Option<String> {
    let answers = questions.iter().enumerate().map(|(i, q)| json!({"questionIndex":i,"answer":values[&q.id]})).collect::<Vec<_>>();
    let data = json!({"toolUseId":tool_id,"answers":answers}).to_string().replace('<', "\\u003c");
    let message = format!("{START}{data}{END}");
    (message.encode_utf16().count() <= MAX_MESSAGE).then_some(message)
}

pub(crate) fn parse_async_reply(text: &str) -> Option<(String, String)> {
    let body = text.strip_prefix(START)?.strip_suffix(END)?;
    if body.len() > MAX_MESSAGE * 4 {
        return None;
    }
    let data = serde_json::from_str::<Value>(body).ok()?;
    let id = field(&data, "toolUseId");
    let answers = list(&data["answers"]);
    if !safe(id) || !(1..=16).contains(&answers.len()) || crate::hidden_text(&data) {
        return None;
    }
    let mut parts = Vec::with_capacity(answers.len());
    for (i, answer) in answers.iter().enumerate() {
        if answer["questionIndex"] != i {
            return None;
        }
        parts.push(answer["answer"].as_str()?);
    }
    Some((id.into(), parts.join("\n")))
}

impl QwenAdapter {
    pub(in crate::qwen) fn offer_questions(&mut self, raw: &str, operation: Option<NativeId>, questions: Vec<Question>, out: &mut Outbox) {
        let key = format!("async:{raw}");
        if !self.has("session_async_user_questions") || !safe(raw) || self.decisions.done.set.contains(&key) || self.turn.as_ref().is_none_or(|t| t.cancelling || t.compact) {
            return;
        }
        self.begin(out);
        let options = vec![ApprovalOption { id: "accept".into(), kind: ApprovalChoice::Answer, detail: None }];
        self.offer(&key, Scope::Foreground, operation, ApprovalSubject::Questions(questions), options, out);
    }

    pub(in crate::qwen) fn observe_reply(&mut self, text: &str, message_id: &str, out: &mut Outbox) {
        let Some((id, _)) = parse_async_reply(text) else { return };
        let key = format!("async:{id}");
        let ours = self.decisions.pending.get(&key).and_then(|p| p.vote.as_ref()).is_some_and(|(m, _)| m == message_id);
        let resolution = if ours { ApprovalResolution::Answered } else { ApprovalResolution::Withdrawn };
        self.withdraw(&key, resolution, out);
    }

    pub(in crate::qwen) fn reconcile_questions(&mut self, transcript: &Value, queue: &Value, out: &mut Outbox) {
        let Some(turn) = self.turn.as_ref().map(|t| t.id.clone()).filter(|_| self.has("session_async_user_questions")) else { return };
        let mut forms = HashMap::new();
        let mut completed = HashSet::new();
        let mut current = false;
        for row in list(&queue["midTurn"]["messages"]).iter().chain(list(&queue["pendingPrompts"])) {
            self.observe_reply(field(row, "text"), row["messageId"].as_str().unwrap_or_else(|| field(row, "promptId")), out);
        }
        for event in list(&transcript["events"]) {
            let v = &event["data"];
            let meta = &v["_meta"];
            if event["type"] != "session_update" || !self.same(v) || crate::hidden_text(v) || !meta["parentToolCallId"].is_null() || !meta["backgroundTurn"].is_null() {
                continue;
            }
            current = belongs_to_prompt(v, turn.as_str(), current);
            if v["sessionUpdate"] == "user_message_chunk" {
                if current {
                    self.observe_reply(field(&v["content"], "text"), field(meta, "messageId"), out);
                }
                continue;
            }
            let raw = field(v, "toolCallId");
            if !current || !safe(raw) || !matches!(field(v, "sessionUpdate"), "tool_call" | "tool_call_update") {
                continue;
            }
            if forms.len() < 32 {
                if let Some(items) = async_questions(v) {
                    forms.insert(raw, items);
                }
            }
            if forms.contains_key(raw) {
                match field(v, "status") {
                    "completed" => {
                        completed.insert(raw);
                    }
                    "failed" | "cancelled" => {
                        completed.remove(raw);
                        forms.remove(raw);
                    }
                    _ => {}
                }
            }
        }
        for (raw, items) in forms {
            if completed.contains(raw) {
                let operation = self.turn.as_ref().and_then(|t| t.tools.get(raw)).map(|op| op.key.clone());
                self.offer_questions(raw, operation, items, out);
            }
        }
    }
}
