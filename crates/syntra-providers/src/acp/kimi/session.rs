use super::*;

const SILENT: &str = phrase!("A background task ended, but Kimi did not continue the conversation. Send a message to continue.", "Фоновая задача завершена, но Kimi не продолжила разговор. Чтобы продолжить, отправьте сообщение.");
const STOP: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct State {
    pub(super) calls: HashMap<String, tools::Call>,
    pub(super) finished: VecDeque<(String, NativeId)>,
    pub(super) steering: HashMap<u64, NativeId>,
    requested: Option<PermissionMode>,
    current: Option<u64>,
    ended: Option<u64>,
    autonomous: bool,
    spoken: Option<(String, NativeId)>,
    settling: bool,
    pub(super) woken: Option<NativeId>,
}

impl State {
    pub(crate) fn is_idle(&self) -> bool {
        self.calls.is_empty() && self.steering.is_empty()
    }

    pub(crate) fn stop_deadline(&self) -> Option<Instant> {
        self.autonomous.then(|| Instant::now() + STOP)
    }

    pub(crate) fn prompted(&mut self, permissions: PermissionMode) {
        self.requested = Some(permissions);
        self.autonomous = false;
        self.current = None;
        self.spoken = None;
        self.woken = None;
    }

    pub(crate) fn denied(&mut self, key: &NativeId) {
        if let Some(call) = self.calls.values_mut().find(|call| call.key == *key) {
            call.denied = true;
        }
    }
}

fn turn_number(message: &str) -> Option<u64> {
    message.strip_prefix("msg_").or_else(|| message.strip_prefix("thought_"))?.split('_').next()?.parse().ok()
}

fn retried(previous: &str, next: &str) -> bool {
    let step = |id: &str| id.strip_prefix("msg_").map(|rest| rest.splitn(3, '_').take(2).map(str::to_owned).collect::<Vec<_>>());
    step(next).is_some_and(|parts| parts.len() == 2 && step(previous).as_ref() == Some(&parts))
}

impl AcpAdapter {
    pub(in crate::acp) fn wanted(&self, settings: &ProviderSettings) -> ProviderSettings {
        let mut wanted = settings.clone();
        let Some(kimi) = &self.kimi else { return wanted };
        let active = self.config.settings.permissions;
        if kimi.requested == Some(settings.permissions) && (active == PermissionMode::Plan || settings.permissions == PermissionMode::Plan && active == PermissionMode::Ask) {
            wanted.permissions = active;
        }
        if wanted.model.is_none() || wanted.model == self.config.settings.model {
            let offered = |effort: &String| self.config.models.iter().any(|m| m.is_default && m.efforts.contains(effort));
            wanted.effort = wanted.effort.filter(offered);
        }
        wanted
    }

    pub(super) fn kimi_turn(&mut self, number: Option<u64>, out: &mut Outbox) -> bool {
        let Some(kimi) = self.kimi.as_mut() else { return false };
        if self.turn.is_none() {
            if !number.is_some_and(|n| kimi.ended.is_none_or(|ended| n > ended || n == ended && kimi.autonomous)) {
                return false;
            }
            kimi.autonomous = true;
            kimi.current = None;
            kimi.spoken = None;
            let origin = kimi.woken.take().map_or(TurnOrigin::Unknown, |id| TurnOrigin::Worker { id });
            let mut turn = stream::Turn::new(NativeId::unique(), self.config.settings.permissions);
            turn.started = true;
            let id = turn.id.clone();
            self.turn = Some(turn);
            self.emit(out, AgentEvent::TurnStarted { turn: id, origin });
            if let Some(model) = &self.config.settings.model {
                self.emit(out, AgentEvent::EffectiveModel(model.clone()));
            }
        } else {
            self.begin(out);
        }
        if let Some(kimi) = self.kimi.as_mut() {
            kimi.current = kimi.current.max(number);
        }
        true
    }

    pub(in crate::acp) fn kimi_update(&mut self, v: &Value, out: &mut Outbox) -> bool {
        match field(v, "sessionUpdate") {
            "usage_update" => self.kimi_usage(v, out),
            "agent_message_chunk" | "agent_thought_chunk" => self.kimi_chunk(v, out),
            "tool_call" | "tool_call_update" => {
                self.kimi_tool(v, out);
                true
            }
            "plan" => items(&v["entries"]).is_empty(),
            "user_message_chunk" => true,
            _ => false,
        }
    }

    fn kimi_usage(&mut self, v: &Value, out: &mut Outbox) -> bool {
        let ends = self.kimi.as_mut().is_some_and(|kimi| !std::mem::take(&mut kimi.settling) && kimi.autonomous) && self.turn.is_some();
        if let Some(usage) = stream::context(v) {
            self.emit(out, AgentEvent::Context(usage));
        }
        if self.turn.is_none() && self.request.is_none() && self.kimi.as_mut().is_some_and(|kimi| kimi.woken.take().is_some()) {
            self.emit(out, AgentEvent::Notice { severity: Severity::Warning, text: SILENT.into(), detail: None });
        }
        if ends {
            let stopped = self.turn.as_ref().is_some_and(|turn| turn.cancelling);
            self.deadline = None;
            self.finish(if stopped { TurnOutcome::Interrupted } else { TurnOutcome::Completed }, out);
        }
        true
    }

    fn kimi_chunk(&mut self, v: &Value, out: &mut Outbox) -> bool {
        let id = field(v, "messageId");
        if id.starts_with("local_") {
            self.kimi_notice(field(&v["content"], "text"), out);
            return true;
        }
        if id.starts_with("replay_") || !self.kimi_turn(turn_number(id), out) {
            return true;
        }
        let (Some(kimi), Some(turn)) = (self.kimi.as_mut(), self.turn.as_mut()) else { return true };
        if v["sessionUpdate"] == "agent_message_chunk" && v["content"]["type"] == "text" && kimi.spoken.as_ref().is_none_or(|(spoken, _)| spoken != id) {
            let stream = turn.streams.entry(Scope::Foreground).or_default();
            stream.close(self.session, &Scope::Foreground, out);
            let key = NativeId::unique();
            stream.text = Some(key.clone());
            if let Some((previous, old)) = kimi.spoken.replace((id.to_owned(), key)) {
                if retried(&previous, id) {
                    out.emit(self.session, Scope::Foreground, AgentEvent::AssistantSuperseded { turn: turn.id.clone(), key: old });
                }
            }
        }
        false
    }

    fn kimi_notice(&mut self, text: &str, out: &mut Outbox) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if self.turn.is_some() {
            self.begin(out);
        }
        if text.starts_with("Compacting conversation context") {
            self.emit(out, AgentEvent::Compacting(true));
            return;
        }
        let compact = self.turn.as_ref().and_then(|turn| turn.slash.as_ref()).is_some_and(|(name, _)| name == "compact");
        if text.starts_with("Compaction completed.") {
            if let Some(kimi) = self.kimi.as_mut() {
                kimi.settling = true;
            }
            self.emit(out, AgentEvent::HistoryBoundary { compacted: true, automatic: !compact });
            return;
        }
        let stopped = text.starts_with("Compaction cancelled.");
        let failed = text.starts_with("Compaction failed");
        if stopped || failed {
            self.emit(out, AgentEvent::Compacting(false));
            let (severity, text) = if stopped {
                (Severity::Info, phrase!("Context compaction stopped.", "Сжатие контекста остановлено.").to_owned())
            } else {
                let cause = text.split_once(": ").map(|(_, cause)| cause).and_then(crate::diagnostic::warnings::safe_message);
                (Severity::Warning, [Some(phrase!("Context compaction failed.", "Не удалось сжать контекст.").to_owned()), cause].into_iter().flatten().collect::<Vec<_>>().join(" "))
            };
            self.emit(out, AgentEvent::Notice { severity, text, detail: None });
            return;
        }
        let Some(turn) = self.turn.as_mut() else {
            self.emit(out, AgentEvent::Notice { severity: Severity::Info, text: text.to_owned(), detail: None });
            return;
        };
        turn.streams.entry(Scope::Foreground).or_default().close(self.session, &Scope::Foreground, out);
        self.emit(out, AgentEvent::TextFinished { key: NativeId::unique(), text: text.replace('\n', "  \n").into() });
    }

    pub(in crate::acp) fn kimi_settle(&mut self, turn: &NativeId, outcome: &TurnOutcome, out: &mut Outbox) {
        let Some(kimi) = self.kimi.as_mut() else { return };
        let number = kimi.current.take();
        kimi.ended = kimi.ended.max(number);
        out.numbered_turns.extend(number.map(|number| (self.session, turn.clone(), number)));
        let owned = kimi.calls.iter().filter(|(_, call)| call.turn == *turn && !call.operation.background).map(|(raw, _)| raw.clone()).collect::<Vec<_>>();
        for raw in owned {
            if *outcome == TurnOutcome::Completed && self.kimi.as_mut().and_then(|kimi| kimi.calls.get_mut(&raw)).is_some_and(|call| call.started && !call.quiet) {
                self.kimi_background(&raw, out);
            } else {
                let status = if *outcome == TurnOutcome::Interrupted { OperationStatus::Cancelled } else { OperationStatus::Unknown };
                self.kimi_finish(&raw, status, &Value::Null, out);
            }
        }
    }

    pub(in crate::acp) fn kimi_stop_expired(&mut self, out: &mut Outbox) -> bool {
        let expired = self.kimi.as_ref().is_some_and(|kimi| kimi.autonomous) && self.request.is_none() && self.turn.as_ref().is_some_and(|turn| turn.cancelling);
        if expired {
            self.deadline = None;
            self.finish(TurnOutcome::Interrupted, out);
        }
        expired
    }

    pub(super) fn kimi_unsent(&mut self, line: &crate::Line) {
        let owner = self.turn.as_ref().is_some_and(|turn| turn.started && line.message.as_ref() == Some(&turn.message));
        if let Some(kimi) = self.kimi.as_mut() {
            kimi.steering.retain(|_, message| line.message.as_ref() != Some(message));
            if owner {
                kimi.autonomous = true;
                self.request = None;
                self.deadline = None;
            }
        }
    }

    pub(in crate::acp) fn kimi_steer(&mut self, turn: NativeId, message: NativeId, text: Arc<str>, attachments: &[Attachment], out: &mut Outbox) {
        let Some(active) = self.turn.as_ref().filter(|t| t.started && t.id == turn && !t.cancelling) else {
            self.reject(out, Some(message), RejectReason::StaleTurn, None);
            return;
        };
        let autonomous = self.kimi.as_ref().is_none_or(|kimi| kimi.autonomous);
        if !self.capabilities.steer || active.slash.is_some() || autonomous || claude_slash_name(text.trim_start()).is_some() {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(NO_STEER));
            return;
        }
        let waiting = self.kimi.as_ref().is_some_and(|kimi| kimi.steering.len() >= 16 || kimi.steering.values().any(|id| *id == message));
        if waiting || message == active.message || self.approvals.waiting() {
            self.reject(out, Some(message), RejectReason::Busy, None);
            return;
        }
        let Some(content) = self.content(&message, text, attachments) else {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(ATTACHMENT));
            return;
        };
        self.serial += 1;
        let id = self.serial;
        let mut request = json!({"jsonrpc":"2.0","id":id,"method":"_session/steering","params":{"sessionId":self.external}});
        request["params"]["prompt"] = Value::Array(content);
        let bytes = encode(request);
        if let Some(kimi) = self.kimi.as_mut() {
            kimi.steering.insert(id, message.clone());
        }
        out.write_message(self.session, message, Some(turn), bytes);
    }

    pub(super) fn kimi_response(&mut self, frame: Value, out: &mut Outbox) {
        let key = frame["id"].as_u64().and_then(|id| self.kimi.as_mut()?.steering.remove(&id));
        let Some(key) = key else {
            self.receive(frame, out);
            self.unconfirmed(out);
            return;
        };
        if frame["result"]["outcome"] == "injected" {
            self.emit(out, AgentEvent::MessageAccepted { key });
        } else if frame["result"]["outcome"] == "promptRequired" {
            self.reject(out, Some(key), RejectReason::StaleTurn, None);
        } else if frame["error"].is_object() {
            let cause = errors::explain(&frame["error"], self.kimi_account());
            self.reject(out, Some(key), RejectReason::Refused, Some(&cause.text));
        } else {
            self.emit(out, AgentEvent::MessageUnconfirmed { key });
        }
    }

    pub(super) fn unconfirmed(&mut self, out: &mut Outbox) {
        if self.turn.is_some() && !self.closed {
            return;
        }
        let waiting = self.kimi.as_mut().filter(|_| self.closed).map(|kimi| kimi.steering.drain().map(|(_, key)| key).collect::<Vec<_>>()).unwrap_or_default();
        for key in waiting {
            self.emit(out, AgentEvent::MessageUnconfirmed { key });
        }
    }

    fn kimi_account(&self) -> bool {
        self.config.settings.model.as_deref().is_none_or(|model| ProviderKind::Kimi.account_model(model))
    }

    pub(in crate::acp) fn kimi_failure(&mut self, request: Request, error: &Value, out: &mut Outbox) {
        let opening = !matches!(request, Request::Configure(..) | Request::Prompt);
        let cause = errors::explain(error, opening || self.kimi_account());
        match request {
            Request::Configure(_, prompt) => self.reject(out, Some(prompt.message), RejectReason::Refused, Some(&cause.text)),
            Request::Prompt => self.finish(TurnOutcome::Failed { message: cause.text.clone() }, out),
            _ => {
                let reason = match cause.reason {
                    Some(reason) => reason,
                    None if matches!(self.spec.open, Open::New { .. }) => DisconnectReason::ProtocolError,
                    None if error["code"] == -32602 => DisconnectReason::TargetMismatch,
                    None => DisconnectReason::ProtocolError,
                };
                self.disconnect(reason, &cause.text, out);
                return;
            }
        }
        if let Some(reason) = cause.reason {
            self.disconnect(reason, &cause.text, out);
        }
    }
}
