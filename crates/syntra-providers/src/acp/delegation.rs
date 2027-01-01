use super::*;

impl AcpAdapter {
    pub(super) fn qwen_scope(&mut self, v: &Value, out: &mut Outbox) -> Option<Scope> {
        let meta = &v["_meta"];
        let raw = field(v, "toolCallId");
        if !meta["parentToolCallId"].is_null() {
            let parent = tool_id(field(meta, "parentToolCallId"))?;
            if parent == raw {
                return None;
            }
            return self.delegate(parent, identifier(field(meta, "subagentType")), out);
        }
        let existing = self.turn.as_ref()?.tools.get(raw).map(|t| t.scope.clone());
        if meta["subagentProgress"] == true {
            self.delegate(raw, identifier(field(meta, "subagentType")), out)?;
            return existing;
        }
        if let Some(Scope::Worker(id)) = &existing {
            if self.turn.as_ref()?.children.get(id)?.status != WorkerStatus::Running {
                return None;
            }
        } else if meta["agent"]["kind"] == "subagent" {
            return None;
        }
        Some(existing.unwrap_or(Scope::Foreground))
    }

    fn delegate(&mut self, raw: &str, role: Option<&str>, out: &mut Outbox) -> Option<Scope> {
        let turn = self.turn.as_mut()?;
        let source = turn.tools.get(raw)?;
        if let Some(child) = turn.children.values().find(|child| child.operation.as_ref() == Some(&source.key)) {
            return (child.status == WorkerStatus::Running).then(|| Scope::Worker(child.id.clone()));
        }
        if turn.children.len() >= 32 || source.operation.kind != OperationKind::SpawnAgent {
            return None;
        }
        let parent = match &source.scope {
            Scope::Foreground => None,
            Scope::Worker(id) if turn.children.get(id)?.status == WorkerStatus::Running => Some(id.clone()),
            Scope::Worker(_) => return None,
        };
        let id = NativeId::unique();
        let worker = Worker {
            id: id.clone(),
            run: 1,
            kind: WorkerKind::Agent,
            parent,
            operation: Some(source.key.clone()),
            title: source.operation.title.clone(),
            role: role.map(str::to_owned),
            status: WorkerStatus::Running,
            started_ms: None,
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: false,
            can_message: false,
        };
        turn.children.insert(id.clone(), worker.clone());
        out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker));
        out.emit(self.session, Scope::Worker(id.clone()), AgentEvent::TurnStarted { turn: turn.id.clone(), origin: TurnOrigin::Worker { id: id.clone() } });
        Some(Scope::Worker(id))
    }

    pub(super) fn delegated_tool(&mut self, v: &Value, out: &mut Outbox) {
        let meta = &v["_meta"];
        if self.agent == ProviderKind::Acp(AcpAgent::Vibe) && meta["effect_kind"] == "subagent" && identifier(field(meta, "child_session_id")).is_some() {
            self.delegate(field(v, "toolCallId"), identifier(field(meta, "agent")), out);
        }
    }

    pub(super) fn end_delegation(&mut self, operation: &NativeId, status: OperationStatus, v: &Value, out: &mut Outbox) {
        let Some(turn) = self.turn.as_mut() else { return };
        let Some(worker) = turn.children.values_mut().find(|w| w.operation.as_ref() == Some(operation) && w.status == WorkerStatus::Running) else { return };
        let scope = Scope::Worker(worker.id.clone());
        if let Some(mut stream) = turn.streams.remove(&scope) {
            stream.close(self.session, &scope, out);
        }
        let (state, outcome) = match status {
            OperationStatus::Succeeded => (WorkerStatus::Completed, TurnOutcome::Completed),
            OperationStatus::Cancelled => (WorkerStatus::Stopped, TurnOutcome::Interrupted),
            OperationStatus::Failed | OperationStatus::Denied => (WorkerStatus::Failed, TurnOutcome::Failed { message: phrase!("The delegated operation failed.", "Поручение агента завершилось ошибкой.").into() }),
            _ => (WorkerStatus::Lost, TurnOutcome::Unknown),
        };
        if self.agent == ProviderKind::Acp(AcpAgent::Vibe) {
            if let Some(response) = v["_meta"]["response"].as_str().filter(|s| !s.is_empty() && s.len() <= 64 << 10 && !tools::credentials(s)) {
                out.emit(self.session, scope.clone(), AgentEvent::TextFinished { key: NativeId::unique(), text: response.into() });
            }
        }
        let ids = turn.tools.iter().filter(|(_, tool)| tool.scope == scope).map(|(raw, _)| raw.clone()).collect::<Vec<_>>();
        let mut retired = Vec::new();
        for id in ids {
            if let Some(tool) = turn.tools.remove(&id) {
                self.completed_tools.insert(id);
                retired.push(tool.key.clone());
                out.emit(self.session, scope.clone(), tool.finish(OperationStatus::Unknown));
            }
        }
        worker.status = state;
        out.emit(self.session, scope, AgentEvent::TurnEnded { turn: turn.id.clone(), outcome });
        out.emit(self.session, Scope::Foreground, AgentEvent::WorkerUpserted(worker.clone()));
        for key in retired {
            self.tool_closed(&key, out);
        }
    }
}
