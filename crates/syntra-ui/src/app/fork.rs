use super::*;

impl App {
    pub(in crate::app) fn run_fork_command(&mut self, session: SessionId, name: &str, args: &str) {
        let l = self.lang();
        let args = args.trim();
        let Some(c) = self.chats.get(&session) else { return };
        let claude = c.meta.provider == ProviderKind::Claude;
        if self.closing
            || self.current() != Some(session)
            || c.scope != Scope::Foreground
            || !self.settings.enabled(c.meta.provider)
            || c.attaching > 0
            || !c.editor.draft.attachments.is_empty()
            || !c.editor.preedit.text.is_empty()
            || self.requests.values().any(|r| matches!(r, Request::Clipboard(Field::Composer(s)) | Request::Files(s) if *s == session))
            || c.fork_revision.is_some()
            || !claude && (name != "fork" || !args.is_empty())
            || args.contains(['\0', '\u{1e}', '\u{1f}'])
            || args.len() > syntra_core::records::MAX_QUEUE_TEXT
            || matches!(name, "stop" | "restart") && !args.is_empty()
            || name == "branch" && (args.chars().count() > 160 || args.contains(char::is_control))
            || name != "branch" && args.starts_with('/')
        {
            self.error(l.t(L::SlashDenied));
            return;
        }
        if name == "stop" {
            let Some((connection, turn)) = c.live().filter(|_| c.status.link == Link::Ready && c.interrupt.is_none() && c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) && c.status.turn.as_ref().is_some_and(|t| !t.interrupting)) else {
                self.error(l.t(L::SlashExpired));
                return;
            };
            self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::Interrupt { turn } }));
            self.clear_fork_command(session);
            return;
        }
        let Some(source) = c.meta.external_id.clone().filter(|_| c.persisted && c.started && c.meta.history.issue.is_none() && !c.meta.archived) else {
            self.error(if l.0 { "Сначала отправьте сообщение в доступном чате." } else { "Send a message in an available chat first." });
            return;
        };
        let connection = c.status.connection;
        if c.pending.is_some()
            || c.status.turn.is_some()
            || !c.status.approvals.is_empty()
            || c.outbox.state.busy
            || !c.outbox.state.items.is_empty()
            || c.outbox.adding.is_some()
            || c.outbox.taking.is_some()
            || c.saving_settings != 0
            || c.save_failed
            || connection.is_some() && (c.status.link != Link::Ready || !c.status.ready.as_ref().is_some_and(|r| r.external_id == source && (name == "restart" || r.capabilities.fork)))
            || name == "restart" && c.workers.active() != Default::default()
        {
            self.error(if l.0 { "Дождитесь завершения работы в исходном чате." } else { "Wait for the source chat to finish its work." });
            return;
        }
        if let Some(reason) = self.folder_status(session) {
            self.error(l.t(reason));
            return;
        }
        if !self.model_available(session) {
            return;
        }
        let Some(c) = self.chats.get_mut(&session) else { return };
        if name == "restart" {
            if let Some(connection) = connection {
                self.effects.push(Effect::RestartClaude { session, connection });
            } else {
                if !c.opened {
                    self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(source) });
                    c.opened = true;
                }
                self.effects.push(Effect::Reconnect { session });
            }
            self.clear_fork_command(session);
            return;
        }
        let revision = c.editor.draft.revision;
        c.fork_revision = Some(revision);
        self.suggestions = None;
        self.effects.push(Effect::ForkSession(Box::new(ForkRequest {
            parent: session,
            source,
            connection,
            revision,
            settings: c.meta.settings.clone(),
            name: if name == "branch" { args.into() } else { String::new() },
            prompt: if name == "branch" { String::new() } else { args.into() },
            background: matches!(name, "background" | "bg"),
        })));
    }

    fn clear_fork_command(&mut self, session: SessionId) {
        if let Some(c) = self.chats.get_mut(&session) {
            c.editor.select_all();
            c.editor.insert("", false);
            self.suggestions = None;
        }
    }

    pub(super) fn forked(&mut self, parent: SessionId, revision: u64, created: Option<Box<StoredSession>>, background: bool, prompt: Option<Box<Submission>>) {
        let mut unchanged = false;
        if let Some(c) = self.chats.get_mut(&parent).filter(|c| c.fork_revision == Some(revision)) {
            c.fork_revision = None;
            unchanged = c.editor.draft.revision == revision;
        }
        let Some(session) = created else { return };
        let id = session.meta.id;
        let mut chat = Chat::stored(*session);
        chat.opened = true;
        chat.started = true;
        chat.pending = prompt.map(|s| *s);
        self.chats.insert(id, chat);
        self.sidebar_dirty = true;
        if unchanged {
            self.clear_fork_command(parent);
        }
        if self.current() != Some(parent) || !unchanged {
            return;
        }
        let pane = self.layout.focused();
        let old = self.active();
        let index = self.layout.pane(pane).map_or(0, |p| p.tabs.len());
        if let Ok(tab) = self.layout.open_tab(pane, index) {
            let _ = self.layout.set_session(tab, Some(id));
            if background {
                let _ = self.layout.reveal(parent);
            }
            self.changed_layout(old);
        }
    }
}
