use super::*;

pub(super) struct Replay {
    pub adapter: KimiAdapter,
    pub state: SessionState,
    pub log: Vec<String>,
    approvals: Vec<(Value, ApprovalRequest)>,
    asked: HashMap<String, u64>,
    clock: i64,
    checked: usize,
}

fn short(event: &impl std::fmt::Debug) -> String {
    let text = format!("{event:?}");
    let end = text.char_indices().nth(600).map_or(text.len(), |(i, _)| i);
    text[..end].to_owned()
}

impl Replay {
    pub fn new(open: Open) -> Self {
        let cwd = TargetPath { target: Target::Local, path: "C:\\work".into() };
        let mut adapter = KimiAdapter::new(LINK, Target::Local, false);
        let mut state = SessionState::new(CHAT, Resume::default());
        state.connecting(LINK);
        let mut out = Outbox::default();
        adapter.started(0, &mut out);
        adapter.attach(CHAT, SessionSpec { cwd, settings: ProviderSettings::default(), open }, &mut out);
        let mut replay = Self { adapter, state, log: vec![], approvals: vec![], asked: HashMap::new(), clock: 0, checked: 0 };
        replay.take(out);
        replay
    }

    pub fn take(&mut self, out: Outbox) -> Vec<Value> {
        self.clock += 1;
        for event in out.account {
            self.log.push(format!("account {}", short(&event)));
        }
        for routed in out.events {
            self.log.push(format!("{:?} {}", routed.scope, short(&routed.event)));
            self.state.apply(SessionEvent { session: routed.session, connection: LINK, at_ms: self.clock, scope: routed.scope, event: routed.event });
        }
        let mut frames = vec![];
        for line in out.lines {
            let frame: Value = serde_json::from_slice(&line.bytes).unwrap();
            self.log.push(format!("> {}", short(&frame.to_string())));
            if let Some(message) = &line.message {
                let mut sent = Outbox::default();
                self.adapter.written(message, &mut sent);
                frames.extend(self.take(sent));
            }
            if let Some(id) = frame["id"].as_u64().filter(|_| frame["method"].is_string()) {
                self.asked.insert(field(&frame, "method").to_owned(), id);
            }
            frames.push(frame);
        }
        frames
    }

    pub fn feed(&mut self, frame: &Value) -> Vec<Value> {
        let mut frame = frame.clone();
        frame["jsonrpc"] = json!("2.0");
        let mut out = Outbox::default();
        self.adapter.line(0, &encode(frame.clone()), &mut out);
        for routed in &out.events {
            if let AgentEvent::ApprovalRequested(request) = &routed.event {
                self.approvals.push((frame["id"].clone(), request.clone()));
            }
        }
        self.take(out)
    }

    pub fn command(&mut self, command: AgentCommand) -> Vec<Value> {
        let mut out = Outbox::default();
        self.adapter.command(0, CHAT, command, &mut out);
        self.take(out)
    }

    pub fn settings(&self) -> ProviderSettings {
        self.adapter.chats[&CHAT].config.settings.clone()
    }

    fn answer(&mut self, frame: &Value) {
        let Some(at) = self.approvals.iter().position(|(rpc, _)| *rpc == frame["id"]) else { return };
        let (_, request) = self.approvals.remove(at);
        let result = &frame["result"];
        let option = result["outcome"]["optionId"].as_str().or(match field(result, "action") {
            "accept" => Some("accept"),
            _ => request.options.iter().find(|option| option.kind == ApprovalChoice::Deny).map(|option| option.id.as_str()),
        });
        let Some(option) = request.options.iter().find(|choice| Some(choice.id.as_str()) == option) else { return };
        let mut answers = Answers::default();
        if let (ApprovalSubject::Questions(questions), Some(content)) = (&request.subject, result["content"].as_object()) {
            for question in questions {
                let values = [question.id.clone(), format!("{}_other", question.id)].iter().filter_map(|key| content.get(key)).flat_map(|v| v.as_array().cloned().unwrap_or_else(|| vec![v.clone()])).filter_map(|v| v.as_str().map(str::to_owned)).collect::<Vec<_>>();
                if !values.is_empty() {
                    answers.0.insert(question.id.clone(), values);
                }
            }
        }
        let sent = self.command(AgentCommand::ResolveApproval { id: request.id, option: option.id.clone(), answers, note: None });
        if result["outcome"]["outcome"] == "selected" || result["action"] == "accept" {
            self.checked += 1;
            if !sent.iter().any(|sent| sent["result"] == *result) {
                self.log.push(format!("DIFFERENT {sent:?} != {result}"));
            }
        }
    }

    pub fn run(&mut self, capture: &str) {
        let frames = capture.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).collect::<Vec<_>>();
        let mut methods: HashMap<u64, String> = HashMap::new();
        let mut main = String::new();
        for (n, frame) in frames.iter().enumerate() {
            let sent = &frame["out"];
            if sent.is_object() {
                let method = field(sent, "method");
                if let Some(id) = sent["id"].as_u64().filter(|_| !method.is_empty()) {
                    methods.insert(id, method.to_owned());
                }
                if !main.is_empty() && sent["params"]["sessionId"].as_str().is_some_and(|id| id != main) {
                    continue;
                }
                match method {
                    "session/prompt" => {
                        let text = field(&sent["params"]["prompt"][0], "text").to_owned();
                        let settings = self.settings();
                        self.state.queue_message(0, format!("m{n}").as_str().into(), text.as_str().into(), vec![], false);
                        let message = NativeId::from(format!("m{n}").as_str());
                        let slash = claude_slash_name(&text).is_some_and(|name| self.adapter.session_supports_slash(CHAT, name));
                        self.command(if slash { AgentCommand::ConfirmedSlash { connection: LINK, message, text: text.into(), settings } } else { AgentCommand::Send { message, text: text.into(), settings, attachments: vec![] } });
                    }
                    "_session/steering" => {
                        if let Some(turn) = self.adapter.chats[&CHAT].turn.as_ref().map(|turn| turn.id.clone()) {
                            self.command(AgentCommand::Steer { turn, message: format!("m{n}").as_str().into(), text: "clarify".into(), attachments: vec![] });
                        }
                    }
                    "session/cancel" => {
                        if let Some(turn) = self.adapter.chats[&CHAT].turn.as_ref().map(|turn| turn.id.clone()) {
                            self.command(AgentCommand::Interrupt { turn });
                        }
                    }
                    "" => self.answer(sent),
                    _ => {}
                }
                continue;
            }
            let mut received = frame["in"].clone();
            if received["method"].is_string() {
                self.feed(&received);
                continue;
            }
            let Some(method) = received["id"].as_u64().and_then(|id| methods.get(&id)) else { continue };
            if method == "session/new" && main.is_empty() {
                field(&received["result"], "sessionId").clone_into(&mut main);
            } else if method == "session/new" {
                continue;
            }
            if let Some(id) = self.asked.remove(method.as_str()) {
                received["id"] = json!(id);
                self.feed(&received);
            }
        }
    }
}
