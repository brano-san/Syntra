use super::*;

const QUIET: Duration = Duration::from_secs(10);
const SILENT_TOOL: Duration = Duration::from_secs(600);
const STOPPING: Duration = Duration::from_secs(2);
const DEFERRED_FRAMES: usize = 64;
const DEFERRED_BYTES: usize = 1 << 20;

#[derive(Default)]
pub(super) struct Deferred {
    frames: Vec<Value>,
    bytes: usize,
}

fn streamed(kind: &str) -> bool {
    matches!(kind, "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update" | "plan")
}

impl AcpAdapter {
    fn background_output(&self, v: &Value) -> bool {
        let known = match self.agent {
            ProviderKind::Qwen => stream::parent_update(v),
            ProviderKind::Acp(AcpAgent::OpenCode) => {
                let child = &v["_meta"]["opencode/child-session"];
                child.is_null() || identifier(field(child, "id")).is_some()
            }
            _ => true,
        };
        let content = &v["content"];
        let kind = field(v, "sessionUpdate");
        self.prompted
            && known
            && match kind {
                "agent_message_chunk" | "agent_thought_chunk" if content["type"] == "text" => !field(content, "text").trim().is_empty(),
                "agent_message_chunk" => crate::images::part(content).is_some(),
                "tool_call" | "tool_call_update" => (kind == "tool_call" || v["title"].is_string()) && tool_id(field(v, "toolCallId")).is_some_and(|id| !self.completed_tools.keys.contains(id)),
                _ => false,
            }
    }

    pub(super) fn wake(&mut self, v: &Value) -> bool {
        if self.turn.is_some() {
            return true;
        }
        let wakes = self.request.is_none() && self.background_output(v);
        if wakes {
            self.open_background();
        }
        wakes
    }

    pub(super) fn accepts_requests(&self) -> bool {
        self.turn.as_ref().map_or(self.prompted && self.request.is_none(), |turn| !turn.cancelling)
    }

    pub(super) fn open_background(&mut self) {
        if self.turn.is_none() {
            let mut turn = stream::Turn::new(NativeId::unique(), self.config.settings.permissions);
            turn.activity = Some(Instant::now());
            self.turn = Some(turn);
        }
    }

    pub(super) fn touch(&mut self) {
        if let Some(activity) = self.turn.as_mut().filter(|turn| !turn.cancelling).and_then(|turn| turn.activity.as_mut()) {
            *activity = Instant::now();
        }
    }

    pub(super) fn background_deadline(&self) -> Option<Instant> {
        let turn = self.turn.as_ref()?;
        let wait = if turn.cancelling {
            STOPPING
        } else if self.approvals.waiting() {
            return None;
        } else if turn.tools.values().any(|tool| !tool.denied) {
            SILENT_TOOL
        } else {
            QUIET
        };
        turn.activity.map(|last| last + wait)
    }

    pub(super) fn settle_background(&mut self, now: Instant, out: &mut Outbox) {
        if self.background_deadline().is_some_and(|end| now >= end) {
            let stopped = self.turn.as_ref().is_some_and(|turn| turn.cancelling);
            self.finish(if stopped { TurnOutcome::Interrupted } else { TurnOutcome::Completed }, out);
        }
    }

    fn configuring(&self) -> bool {
        matches!(self.request, Some(Request::Configure(..)))
    }

    fn defers(&self, v: &Value) -> bool {
        if !self.configuring() || self.turn.is_some() {
            return false;
        }
        let params = &v["params"];
        let started = !self.deferred.frames.is_empty();
        match field(v, "method") {
            "session/update" => self.same_session(params) && (self.background_output(&params["update"]) || started && streamed(field(&params["update"], "sessionUpdate"))),
            "session/request_permission" | "elicitation/create" => self.prompted && self.same_session(params),
            "$/cancel_request" => started,
            _ => false,
        }
    }

    pub(super) fn receive(&mut self, v: Value, out: &mut Outbox) {
        self.release(out);
        if self.defers(&v) {
            let size = v.to_string().len();
            if self.deferred.frames.len() < DEFERRED_FRAMES && self.deferred.bytes + size <= DEFERRED_BYTES {
                self.deferred.bytes += size;
                self.deferred.frames.push(v);
                return;
            }
        }
        self.handle(v, out);
        if self.turn.is_none() {
            self.release(out);
        }
    }

    pub(super) fn release(&mut self, out: &mut Outbox) {
        if self.deferred.frames.is_empty() || self.configuring() {
            return;
        }
        for frame in std::mem::take(&mut self.deferred).frames {
            if !self.closed {
                self.handle(frame, out);
            }
        }
    }
}
