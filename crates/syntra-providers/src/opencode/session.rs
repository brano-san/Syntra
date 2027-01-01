use super::*;

pub(super) fn valid(id: &str, prefix: &str) -> bool {
    id.starts_with(prefix) && id.len() > prefix.len() && id.len() <= 160 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn busy(body: &Value, id: &str) -> bool {
    !body.is_object() || body.get(id).is_some_and(|s| s["type"] != "idle")
}

impl Chat {
    pub(super) fn matches_dir(&self, dir: &str) -> bool {
        let cwd = &self.spec.cwd;
        match cwd.target.path_style() {
            PathStyle::Windows => cwd.path.replace('/', "\\").trim_end_matches('\\').eq_ignore_ascii_case(dir.replace('/', "\\").trim_end_matches('\\')),
            PathStyle::Posix => cwd.path.trim_end_matches('/') == dir.trim_end_matches('/'),
        }
    }

    pub(super) fn start(&mut self, w: &mut Channel<'_>) {
        w.get(Request::Providers, "/provider");
    }
    fn open(&mut self, w: &mut Channel<'_>) {
        match &self.spec.open {
            Open::New { .. } => w.post(Request::Open, "/session", json!({"permission":[{"permission":"*","pattern":"*","action":"ask"}]})),
            Open::Fork { source, .. } if valid(source.as_str(), "ses_") => w.get(Request::Fork(branch::Step::Source), &format!("/session/{}", source.as_str())),
            Open::Resume(id) if valid(id.as_str(), "ses_") => w.get(Request::Verify, &format!("/session/{}", id.as_str())),
            _ => w.fail(DisconnectReason::HistoryUnverified, HISTORY),
        }
    }
    pub(super) fn bind(&mut self, body: Value, verify: bool, w: &mut Channel<'_>) {
        if !body["parentID"].is_null() || !body["time"]["archived"].is_null() || !body["revert"].is_null() {
            return w.fail(DisconnectReason::HistoryUnverified, HISTORY);
        }
        if !body["workspaceID"].is_null() || body["permission"] != json!([{"permission":"*","pattern":"*","action":"ask"}]) {
            w.fail(
                DisconnectReason::HistoryUnverified,
                phrase!("OpenCode did not confirm the permission rules for this session. Keep its saved history and start a new chat.", "OpenCode не подтвердил правила разрешений для этой сессии. История сохранена, для продолжения создайте новый чат."),
            );
            return;
        }
        let Ok(session) = serde_json::from_value::<SessionInfo>(body) else {
            w.fail(DisconnectReason::HistoryUnverified, HISTORY);
            return;
        };
        if !valid(&session.id, "ses_") || !self.matches_dir(&session.directory) {
            w.fail(DisconnectReason::HistoryUnverified, HISTORY);
            return;
        }
        if verify {
            match &self.spec.open {
                Open::Resume(id) if id.as_str() == session.id => {}
                _ => {
                    w.fail(DisconnectReason::HistoryUnverified, HISTORY);
                    return;
                }
            }
        }
        self.external = session.id;
        let mut feed = feed::Feed::new(self.connection, self.id, self.external.clone().into());
        feed.set_models(&self.models);
        feed.worker_floor = self.worker_floor;
        self.feed = Some(feed);
        w.get(Request::CheckIdle, "/session/status");
    }

    fn restore(&mut self, rows: &Value, w: &mut Channel<'_>) {
        let Some(key) = self.recovery.take() else { return };
        let parent = format!("msg_syntra_{}", key.as_str());
        let Some(messages) = rows.as_array() else { return };
        let owned = messages.iter().any(|r| r["info"]["sessionID"] == self.external && r["info"]["role"] == "user" && r["info"]["id"] == parent);
        if !owned || !valid(&parent, "msg_") {
            w.emit(AgentEvent::Notice { severity: Severity::Warning, text: UNKNOWN.into(), detail: None });
            return;
        }
        let mut count = 0;
        for row in messages {
            let info = &row["info"];
            if info["sessionID"] != self.external || info["role"] != "assistant" || info["parentID"] != parent || info["summary"] == true || !info["time"]["completed"].is_number() {
                continue;
            }
            let Some(message) = info["id"].as_str().filter(|s| valid(s, "msg_")) else { continue };
            for part in row["parts"].as_array().into_iter().flatten() {
                if part["sessionID"] != self.external || part["messageID"] != message || part["type"] != "text" || part["synthetic"] == true || part["ignored"] == true {
                    continue;
                }
                let Some(id) = part["id"].as_str().filter(|s| valid(s, "prt_")) else { continue };
                let Some(text) = part["text"].as_str().filter(|s| !s.trim().is_empty()) else { continue };
                if count >= 64 {
                    return;
                }
                w.emit(AgentEvent::TextFinished { key: format!("oc:{}:{message}:{id}", self.external).into(), text: text.into() });
                count += 1;
            }
        }
        if count == 0 {
            w.emit(AgentEvent::Notice {
                severity: Severity::Warning,
                text: phrase!(
                    "OpenCode received the interrupted message. No completed reply could be restored. Check the original session before continuing.",
                    "OpenCode получил прерванное сообщение. Завершённый ответ не найден. Перед продолжением проверьте исходную сессию."
                )
                .into(),
                detail: None,
            });
        }
    }

    fn ready(&mut self, w: &mut Channel<'_>) {
        let capabilities = Capabilities { resume: true, interrupt: true, approvals: true, fork: true, fork_at_turn: true, images: self.models.iter().any(|m| m.images), ..Default::default() };
        w.emit(AgentEvent::Ready(SessionReady { external_id: self.external.clone().into(), settings: self.spec.settings.clone(), cwd: w.cwd.clone(), executable: None, provider_version: w.client.version.clone(), capabilities }));
        w.emit(AgentEvent::OpenCodeAgents(self.agents.clone()));
        w.emit(AgentEvent::CommandsListed { names: self.commands.clone() });
    }

    pub(super) fn response(&mut self, req: Request, status: u16, body: Value, w: &mut Channel<'_>) {
        match req {
            Request::Fork(step) => self.branch(step, status, body, w),
            Request::Send(parent) => {
                let Some(t) = self.turn.as_mut().filter(|t| t.parent == parent) else { return };
                if (400..500).contains(&status) && !t.started {
                    let key = t.key.clone();
                    self.turn = None;
                    self.deadline = None;
                    w.reject(Some(key), RejectReason::Refused, FAILED);
                } else if matches!(status, 200 | 204) {
                    if let Some(remote) = body["commandMessage"].as_str().filter(|s| valid(s, "msg_")) {
                        t.command_message = Some(remote.into())
                    }
                    self.accept(w);
                    if status == 200 {
                        self.recover(w)
                    }
                } else {
                    self.recover(w)
                }
            }
            Request::Abort(parent) => {
                if self.turn.as_ref().is_some_and(|t| t.parent == parent) {
                    if status != 200 || body != true {
                        w.emit(AgentEvent::Notice { severity: Severity::Warning, text: UNKNOWN.into(), detail: None })
                    }
                    self.recover(w)
                }
            }
            Request::Reply(id) => {
                if let Some(feed) = &mut self.feed {
                    feed.replied(id, status == 200 && body == true, w.out)
                }
                if status != 200 || body != true {
                    self.recover(w)
                }
            }
            Request::Compact => {
                self.compacting = false;
                w.emit(AgentEvent::Compacting(false));
                if status != 200 || body != true {
                    w.reject(None, RejectReason::Unconfirmed, FAILED)
                } else if let Some(feed) = &mut self.feed {
                    feed.manual_compaction(w.out)
                }
            }
            Request::Snapshot { generation, path } => {
                if generation != self.generation {
                    return;
                }
                if status == 404 && path.ends_with("/message?limit=50") {
                    if let (Some(feed), Some(id)) = (&mut self.feed, path.split('/').nth(2)) {
                        feed.child_status(id, WorkerStatus::Stopped, w.out)
                    }
                    self.next_child(w);
                    return;
                }
                if status != 200 {
                    self.syncing = false;
                    w.fail(DisconnectReason::ProtocolError, UNKNOWN);
                    return;
                }
                self.snapshot(path, &body, w)
            }
            Request::Verify if status != 200 => w.fail(DisconnectReason::HistoryUnverified, HISTORY),
            Request::Commands => {
                if status == 200 {
                    self.commands = catalog::names(&body, false)
                }
                self.commands.push("compact".into());
                self.open(w)
            }
            _ if status != 200 => w.fail(DisconnectReason::ProtocolError, PROTOCOL),
            Request::Providers => {
                let Some(models) = catalog::models(&body) else {
                    w.fail(DisconnectReason::ProtocolError, PROTOCOL);
                    return;
                };
                self.models = models;
                w.emit(AgentEvent::ModelsListed { models: self.models.iter().map(|m| m.info.clone()).collect() });
                w.get(Request::Agents, "/agent");
            }
            Request::Agents => {
                self.agents = catalog::names(&body, true);
                w.get(Request::Commands, "/command")
            }
            Request::Verify => self.bind(body, true, w),
            Request::Open => self.bind(body, false, w),
            Request::CheckIdle if busy(&body, &self.external) => {
                w.fail(DisconnectReason::HistoryUnverified, phrase!("This OpenCode session is still running. Wait for it to finish before reconnecting.", "Эта сессия OpenCode ещё работает. Дождитесь завершения перед переподключением."));
            }
            Request::CheckIdle if matches!(self.spec.open, Open::Resume(_)) => {
                self.restoring = true;
                self.recover(w);
            }
            Request::CheckIdle => self.ready(w),
            _ => {}
        }
    }

    fn accept(&mut self, w: &mut Channel<'_>) {
        if let Some(t) = self.turn.as_mut().filter(|t| !t.started) {
            t.started = true;
            w.emit(AgentEvent::SettingsApplied(self.spec.settings.clone()));
            w.emit(AgentEvent::MessageAccepted { key: t.key.clone() });
            w.emit(AgentEvent::TurnStarted { turn: t.parent.clone(), origin: TurnOrigin::User { message: t.key.clone() } });
            if let Some(feed) = &mut self.feed {
                feed.begin(t.parent.clone(), t.command_message.clone().unwrap_or_else(|| t.parent.clone()))
            }
        }
    }

    pub(super) fn command(&mut self, cmd: AgentCommand, w: &mut Channel<'_>) {
        let mut cmd = cmd;
        let files = match &mut cmd {
            AgentCommand::Send { attachments, .. } => std::mem::take(attachments),
            _ => vec![],
        };
        let slash = matches!(cmd, AgentCommand::ConfirmedSlash { .. });
        match cmd {
            AgentCommand::ConfirmedSlash { connection, message, .. } if connection != self.connection => w.reject(Some(message), RejectReason::StaleConnection, FAILED),
            AgentCommand::ConfirmedSlash { message, text, settings, .. } | AgentCommand::Send { message, text, settings, attachments: _ } => {
                let attachments = files.as_slice();
                if self.feed.is_none() || self.turn.is_some() || self.compacting {
                    w.reject(Some(message), RejectReason::Busy, FAILED);
                    return;
                }
                let parent: NativeId = format!("msg_syntra_{}", message.as_str()).into();
                let Some(body) = self.prompt(&parent, &text, attachments, &settings, slash).filter(|_| valid(parent.as_str(), "msg_")) else {
                    w.reject(Some(message), RejectReason::Refused, SETTINGS);
                    return;
                };
                self.spec.settings = settings;
                let endpoint = if slash { "command" } else { "prompt_async" };
                let data = w.encode(Request::Send(parent.clone()), &format!("/session/{}/{endpoint}", self.external), Some(body));
                self.turn = Some(Turn { command_message: None, key: message.clone(), parent, started: false, failed: false, stopping: false, outcome: None, attempts: 0 });
                self.deadline = Some(Instant::now() + Duration::from_secs(12));
                if slash {
                    w.out.write_slash(self.id, Some(message), text[1..].split_whitespace().next().unwrap_or_default(), data)
                } else {
                    w.out.write_message(self.id, message, None, data)
                }
            }
            AgentCommand::Interrupt { turn } => {
                let Some(t) = self.turn.as_mut().filter(|t| t.started && t.parent == turn && !t.stopping) else {
                    w.reject(None, RejectReason::StaleTurn, FAILED);
                    return;
                };
                t.stopping = true;
                if let Some(feed) = &mut self.feed {
                    feed.stop(w.out)
                }
                let bytes = w.encode(Request::Abort(turn.clone()), &format!("/session/{}/abort", self.external), Some(json!({})));
                w.out.write_urgent(self.id, Some(turn), bytes);
            }
            AgentCommand::ResolveApproval { id, option, answers, .. } => {
                let Some((path, body, scope)) = self.feed.as_mut().and_then(|f| f.reply(id, &option, &answers)) else {
                    w.emit(AgentEvent::ApprovalReplyFailed { id, retryable: true });
                    return;
                };
                let resolution = match option.as_str() {
                    "once" => ApprovalResolution::Allowed,
                    "accept" => ApprovalResolution::Answered,
                    _ => ApprovalResolution::Denied,
                };
                w.out.emit(self.id, scope.clone(), AgentEvent::ApprovalResolved { id, resolution });
                let during = if scope == Scope::Foreground { self.turn.as_ref().map(|t| t.parent.clone()) } else { None };
                let data = w.encode(Request::Reply(id), &path, Some(body));
                w.out.write_scoped(self.id, scope, during, Some((id, ReplyKey::OpenCode(json!(id)))), data);
            }
            AgentCommand::OpenCodeCompact { model } if self.turn.is_none() && !self.compacting && self.feed.is_some() => {
                let Some((backend, model)) = self.models.iter().find(|m| m.info.id == model).and_then(|m| m.info.id.split_once('/')) else {
                    w.reject(None, RejectReason::Refused, SETTINGS);
                    return;
                };
                let data = w.encode(Request::Compact, &format!("/session/{}/summarize", self.external), Some(json!({"providerID":backend,"modelID":model,"auto":false})));
                self.compacting = true;
                w.emit(AgentEvent::Compacting(true));
                w.out.write_slash(self.id, None, "compact", data);
            }
            AgentCommand::Steer { message, .. } => w.reject(Some(message), RejectReason::Unsupported, SETTINGS),
            _ => w.reject(None, RejectReason::Unsupported, SETTINGS),
        }
    }

    pub(super) fn event(&mut self, event: &Value, w: &mut Channel<'_>) {
        let Some(name) = event["type"].as_str() else { return };
        if matches!(name, "server.instance.disposed" | "global.disposed") {
            self.recover(w);
            return;
        }
        let p = &event["properties"];
        let info = &p["info"];
        let parent = p["sessionID"] == self.external || info["sessionID"] == self.external || p["part"]["sessionID"] == self.external;
        if parent {
            if let Some(t) = &self.turn {
                if name == "message.updated" && (info["id"] == t.parent.as_str() || info["parentID"] == t.parent.as_str()) {
                    self.accept(w)
                }
            }
            if name == "session.error" {
                if let Some(t) = &mut self.turn {
                    t.failed = true
                }
            }
        }
        let terminal = parent && (matches!(name, "session.idle" | "session.error") || name == "session.status" && p["status"]["type"] == "idle");
        if let Some(feed) = &mut self.feed {
            if self.syncing && name == "session.status" && !parent && feed.children().iter().any(|id| p["sessionID"] == id.as_str()) {
                self.dirty = true
            }
            if self.syncing && (name.starts_with("permission.") || name.starts_with("question.")) && (parent || feed.children().iter().any(|id| p["sessionID"] == id.as_str())) {
                self.dirty = true
            }
            if self.syncing && name == "message.part.delta" {
                if parent || feed.children().iter().any(|id| p["sessionID"] == id.as_str()) {
                    self.dirty = true
                }
                return;
            }
            feed.event(event, w.out);
        }
        if terminal && self.turn.is_some() {
            self.recover(w)
        }
    }

    fn read(&self, path: String, w: &mut Channel<'_>) {
        w.get(Request::Snapshot { generation: self.generation, path: path.clone() }, &path)
    }

    pub(super) fn recover(&mut self, w: &mut Channel<'_>) {
        if self.feed.is_none() {
            return;
        }
        if self.syncing {
            self.dirty = true;
            return;
        }
        self.syncing = true;
        self.dirty = false;
        self.generation += 1;
        self.deadline = None;
        self.read(format!("/session/{}/message?limit=100", self.external), w);
    }

    fn snapshot(&mut self, path: String, body: &Value, w: &mut Channel<'_>) {
        let root = format!("/session/{}", self.external);
        if path == format!("{root}/message?limit=100") {
            let Some(messages) = body.as_array() else {
                w.fail(DisconnectReason::ProtocolError, PROTOCOL);
                return;
            };
            if self.restoring {
                self.restore(body, w);
            }
            if let Some(t) = &self.turn {
                let ours = |m: &&Value| m["info"]["sessionID"] == self.external;
                let remote = t.command_message.as_ref().unwrap_or(&t.parent).as_str();
                let accepted = messages.iter().filter(ours).any(|m| m["info"]["id"] == remote && m["info"]["role"] == "user");
                let last = messages.iter().rev().filter(ours).map(|m| &m["info"]).find(|i| i["role"] == "assistant" && i["parentID"] == remote);
                if accepted || last.is_some() {
                    self.accept(w)
                }
                if let Some(t) = &mut self.turn {
                    t.outcome = last.and_then(|m| {
                        if m["error"]["name"] == "MessageAbortedError" {
                            Some(TurnOutcome::Interrupted)
                        } else if !m["error"].is_null() {
                            Some(TurnOutcome::Failed { message: FAILED.into() })
                        } else if m["time"]["completed"].is_number() && !matches!(m["finish"].as_str(), Some("tool-calls" | "unknown") | None) {
                            Some(TurnOutcome::Completed)
                        } else {
                            None
                        }
                    });
                }
            }
        }
        let Some(feed) = &mut self.feed else { return };
        if path != "/session/status" && !body.is_array() {
            return w.fail(DisconnectReason::ProtocolError, PROTOCOL);
        }
        let previous = match path.as_str() {
            "/session/status" => feed.active_children(),
            _ if path.ends_with("/children") => feed.children(),
            _ => vec![],
        };
        if self.restoring && path == format!("{root}/message?limit=100") {
            feed.cache_history_context(body.as_array().map(Vec::as_slice).unwrap_or_default());
        } else if !self.dirty || !matches!(path.as_str(), "/permission" | "/question" | "/session/status") {
            feed.snapshot(&path, body, w.out);
        }
        if path == format!("{root}/message?limit=100") {
            self.read(format!("{root}/children"), w);
        } else if path.ends_with("/children") {
            let mut children = feed.active_children();
            if !self.restoring {
                children.extend(feed.children().into_iter().filter(|id| !previous.contains(id)));
            }
            children.sort();
            children.dedup();
            self.child_queue = children;
            self.next_child(w);
        } else if path.contains("/message?") {
            self.next_child(w);
        } else if path == "/permission" {
            self.read("/question".into(), w);
        } else if path == "/question" {
            self.read("/session/status".into(), w);
        } else {
            self.syncing = false;
            if feed.active_children().iter().any(|id| !previous.contains(id)) {
                self.dirty = true;
            }
            if self.dirty {
                self.deadline = Some(Instant::now() + Duration::from_millis(300));
                return;
            }
            if !body.is_object() {
                w.fail(DisconnectReason::ProtocolError, PROTOCOL);
                return;
            }
            if self.restoring {
                self.restoring = false;
                if busy(body, &self.external) {
                    return w.fail(DisconnectReason::HistoryUnverified, HISTORY);
                }
                self.ready(w);
                if let Some(feed) = &self.feed {
                    feed.publish_history_context(w.out);
                }
            } else {
                self.settle(busy(body, &self.external), w);
            }
        }
    }

    fn next_child(&mut self, w: &mut Channel<'_>) {
        let path = self.child_queue.pop().map_or_else(|| "/permission".to_owned(), |id| format!("/session/{id}/message?limit=50"));
        self.read(path, w);
    }

    fn settle(&mut self, running: bool, w: &mut Channel<'_>) {
        let Some(t) = &mut self.turn else { return };
        if running && t.started {
            self.deadline = Some(Instant::now() + Duration::from_secs(30));
            return;
        }
        let outcome = if !running && self.feed.as_ref().is_some_and(feed::Feed::denied) && t.outcome.is_none() {
            Some(TurnOutcome::Interrupted)
        } else if t.failed && !t.stopping {
            Some(TurnOutcome::Failed { message: FAILED.into() })
        } else if t.stopping {
            Some(t.outcome.take().unwrap_or(TurnOutcome::Interrupted))
        } else {
            t.outcome.take()
        };
        if outcome.is_none() && t.attempts < 3 {
            t.attempts += 1;
            self.deadline = Some(Instant::now() + Duration::from_millis(250 << t.attempts));
            return;
        }
        let Some(t) = self.turn.take() else { return };
        self.deadline = None;
        if !t.started {
            w.emit(AgentEvent::MessageUnconfirmed { key: t.key });
            w.fail(DisconnectReason::ProtocolError, UNKNOWN);
            return;
        }
        if let Some(feed) = &mut self.feed {
            feed.end(w.out)
        }
        if outcome.is_none() {
            w.emit(AgentEvent::Notice { severity: Severity::Warning, text: UNKNOWN.into(), detail: None })
        }
        w.emit(AgentEvent::TurnEnded { turn: t.parent, outcome: outcome.unwrap_or(TurnOutcome::Unknown) });
    }
}
