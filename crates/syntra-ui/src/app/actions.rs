use super::*;
impl App {
    pub(super) fn changed_layout(&mut self, old: Option<TabId>) {
        self.suggestions = None;
        if let Some(stream) = old.and_then(|tab| self.session(tab)).and_then(|id| self.chats.get_mut(&id)).and_then(Chat::current_mut) {
            stream.view.leave_prompts();
        }
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..))) {
            self.popup = None;
        }
        self.switch_tabs(old.and_then(|tab| self.session(tab)));
        self.prepare_composer |= self.active() != old;
        self.past.retain(|t| self.layout.tab(*t).is_ok());
        self.future.retain(|t| self.layout.tab(*t).is_ok());
        let active = self.active();
        if let Some(t) = old.filter(|t| Some(*t) != active && self.layout.tab(*t).is_ok()) {
            if let Some(chat) = self.session(t).and_then(|id| self.chats.get_mut(&id)) {
                chat.next_child = None;
            }
            self.past.push_back(t);
            if self.past.len() > 64 {
                self.past.pop_front();
            }
            self.future.clear()
        }
        if let Some(active) = active {
            while self.past.back() == Some(&active) {
                self.past.pop_back();
            }
            while self.future.last() == Some(&active) {
                self.future.pop();
            }
        }
        self.focus = Region::Composer;
        self.focused = None;
        self.remember_opened();
        self.save_layout()
    }
    pub(super) fn new_in(&mut self, project: ProjectId, workspace: WorkspaceId) {
        let pane = self.layout.focused();
        let old = self.active();
        let index = self.layout.pane(pane).map_or(0, |p| p.tabs.len());
        if self.layout.open_tab(pane, index).is_ok() {
            self.changed_layout(old);
            if let Some(id) = self.current() {
                self.choose(id, Choice::Workspace(project, workspace))
            }
        }
    }
    fn history_move(&mut self, back: bool) {
        if let Some(stream) = self.current().and_then(|id| self.chats.get_mut(&id)).and_then(Chat::current_mut) {
            if stream.view.navigate_history(back) {
                stream.draw.clear();
                self.refresh_docs = true;
                return;
            }
        }
        if let Some(id) = self.current() {
            if let Some(chat) = self.chats.get(&id) {
                match &chat.scope {
                    Scope::Worker(_) if back => return self.stream(id, None),
                    Scope::Foreground if !back => {
                        if let Some(child) = chat.next_child.as_ref().filter(|w| chat.workers.get(w).is_some()) {
                            return self.stream(id, Some(child.clone()));
                        }
                    }
                    _ => {}
                }
            }
        }
        let old = self.active();
        while let Some(t) = if back { self.past.pop_back() } else { self.future.pop() } {
            if Some(t) != old && self.layout.activate(t).is_ok() {
                if let Some(active) = old {
                    if back {
                        self.future.push(active)
                    } else {
                        self.past.push_back(active)
                    }
                }
                self.changed_layout(None);
                return;
            }
        }
    }
    pub(super) fn edit_meta(&mut self, id: SessionId, edit: SessionEdit) {
        let Some(c) = self.chats.get_mut(&id) else { return };
        if c.clearing.is_some() {
            self.error(self.lang().t(L::ClearWaiting));
            return;
        }
        match &edit {
            SessionEdit::Queue(_) => return,
            SessionEdit::Title(s) => {
                c.meta.title.clone_from(s);
                c.provisional = false;
                c.meta.titled_by_user = true
            }
            SessionEdit::SuggestedTitle(s) if !c.meta.titled_by_user => c.meta.title.clone_from(s),
            SessionEdit::SuggestedTitle(_) => return,
            SessionEdit::Archived(v) => c.meta.archived = *v,
            SessionEdit::Pinned(v) => {
                c.meta.pinned = *v;
                self.settings.sidebar.pins.retain(|&s| s != id);
                if *v {
                    self.settings.sidebar.pins.push(id);
                    self.settings.sidebar.pinned_open = true;
                }
                self.save_settings();
                if let Some(tab) = self.layout.session_tab(id) {
                    let _ = self.layout.pin(tab, *v);
                    self.save_layout()
                }
            }
            SessionEdit::Settings(s) => {
                c.meta.settings.clone_from(s);
                c.save_failed = false;
                if c.persisted {
                    c.saving_settings += 1;
                }
            }
        }
        self.sidebar_dirty = true;
        if self.chats[&id].persisted {
            self.effects.push(Effect::EditSession { session: id, edit })
        }
    }
    pub(super) fn choose(&mut self, id: SessionId, choice: Choice) {
        let selected = self.current() == Some(id);
        let Some(c) = self.chats.get_mut(&id) else { return };
        if c.clearing.is_some() {
            self.error(self.lang().t(L::ClearWaiting));
            return;
        }
        let mut settings = c.meta.settings.clone();
        let mut binding = c.meta.clone();
        let models = models::catalogue(&self.setup, &binding);
        let mut inherited_model = c.inherited_model;
        let model_choice = matches!(choice, Choice::Model(..) | Choice::Effort(_));
        let mut inherited_access = c.inherited_access;
        match choice {
            Choice::Projectless => {
                if (!c.started && !binding.projectless() || c.detached_copy() && binding.root.target.is_local()) && c.pending_workspace.is_none() {
                    let workspace = WorkspaceId::fresh();
                    c.pending_workspace = Some(workspace);
                    self.effects.push(Effect::PrepareChat { session: id, workspace });
                }
                return;
            }
            Choice::Isolated(workspace, root) => {
                binding.project = ProjectId(0);
                binding.workspace = workspace;
                binding.root = root;
                if !binding.isolated_root() {
                    return;
                }
                if binding.root.target != c.meta.root.target {
                    Arc::make_mut(&mut binding.history).login = self.settings.default_login(binding.provider, &binding.root.target);
                }
                settings = self.settings.for_project(&binding, models::catalogue(&self.setup, &binding));
                settings.permissions = PermissionMode::Ask;
                inherited_access = false;
                inherited_model = true;
            }
            Choice::Workspace(p, w) => {
                c.pending_workspace = None;
                let Some(ws) = self.projects.iter().find(|it| it.id == p).and_then(|it| it.workspaces.iter().find(|it| it.id == w)) else { return };
                if binding.root != ws.root && settings.permissions == PermissionMode::Full && (!inherited_access || self.settings.default_access != DefaultAccess::Full) {
                    settings.permissions = PermissionMode::Ask;
                }
                binding.project = p;
                binding.workspace = w;
                binding.root = ws.root.clone();
                if binding.root.target != c.meta.root.target {
                    Arc::make_mut(&mut binding.history).login = self.settings.default_login(binding.provider, &binding.root.target);
                }
                let available = models::catalogue(&self.setup, &binding);
                if (binding.project != c.meta.project || binding.root.target != c.meta.root.target) && inherited_model {
                    let defaults = self.settings.for_project(&binding, available);
                    settings.model = defaults.model;
                    settings.effort = defaults.effort;
                    settings.awaiting_catalog = defaults.awaiting_catalog;
                    settings.fast &= models::supports_fast(available, &settings);
                } else {
                    settings.resolve_model(binding.provider, available);
                }
            }
            Choice::Model(provider, model) => {
                if !self.settings.enabled(provider) {
                    return;
                }
                let switching = provider != binding.provider;
                binding.provider = provider;
                if switching {
                    Arc::make_mut(&mut binding.history).login = self.settings.default_login(provider, &binding.root.target);
                }
                let available = models::catalogue(&self.setup, &binding);
                if switching {
                    let access = settings.permissions;
                    settings = self.settings.for_project(&binding, available);
                    settings.permissions = provider.switched_access(access, inherited_access && self.settings.default_access == DefaultAccess::Full);
                    inherited_model = true;
                }
                if !switching || model.is_some() {
                    let model = if provider.pin_default() { model.or_else(|| models::default_model(available)) } else { model };
                    if settings.model != model || settings.awaiting_catalog || !available.is_empty() && !settings.available(available) {
                        settings.model = model;
                        settings.awaiting_catalog = false;
                        settings.effort = None;
                        settings.fast &= models::supports_fast(available, &settings);
                    }
                    inherited_model = false;
                }
            }
            Choice::Login(login) => {
                if c.started || c.meta.history.login == login || !self.settings.accepts_login(&QuotaScope { provider: binding.provider, target: binding.root.target.clone(), login }) {
                    return;
                }
                Arc::make_mut(&mut binding.history).login = login;
                let available = models::catalogue(&self.setup, &binding);
                if inherited_model {
                    let access = settings.permissions;
                    settings = self.settings.for_project(&binding, available);
                    settings.permissions = access;
                }
            }
            Choice::ResetModel => {
                let access = settings.permissions;
                let agent = settings.opencode_agent.take();
                settings = self.settings.for_project(&binding, models);
                settings.opencode_agent = agent;
                if binding.provider.pin_default() && settings.model.is_none() && !settings.awaiting_catalog {
                    settings.model = models::default_model(models);
                }
                settings.permissions = access;
                inherited_model = true;
            }
            Choice::Effort(v) => {
                if binding.provider.pin_default() && settings.model.is_none() && !settings.awaiting_catalog {
                    settings.model = c.next_settings(models).model;
                }
                settings.effort = v;
                inherited_model = false;
            }
            Choice::Fast(enabled) => {
                let next = c.next_settings(models);
                if enabled && (settings.awaiting_catalog || !models::supports_fast(models, &next)) {
                    return;
                }
                if enabled && binding.provider.pin_default() {
                    settings.model = next.model.or_else(|| models::default_model(models));
                }
                settings.fast = enabled;
            }
            Choice::OpenCodeAgent(connection, agent) => {
                let agents = self.sign_in.chat_agents(c);
                if !binding.provider.is_opencode() || !self.settings.enabled(binding.provider) || c.status.connection != connection || c.scope != Scope::Foreground || agents.is_empty() || agent.as_ref().is_some_and(|name| !agents.contains(name)) {
                    return;
                }
                settings.opencode_agent = agent;
            }
            Choice::Permission(v) => {
                if !binding.provider.supports_permission(v) {
                    return;
                }
                settings.permissions = v;
                inherited_access = false;
            }
        }
        let chosen_model = !inherited_model && (c.chosen_model || model_choice);
        if binding != c.meta {
            if c.attaching > 0 {
                self.error(self.lang().t(L::WaitAttachments));
                return;
            }
            if c.detached_copy() && binding.root.target == c.meta.root.target && binding.provider == c.meta.provider && !binding.root.path.is_empty() {
                binding.clear_context();
                settings.permissions = PermissionMode::Ask;
                inherited_access = false;
            } else if c.started {
                self.error(self.lang().t(L::ChatLocked));
                return;
            }
            if c.editor.draft.attachments.iter().any(|a| a.source.target != binding.root.target) {
                self.error(self.lang().t(L::WrongTarget));
                return;
            }
            self.prepare_composer |= selected;
            binding.settings = settings;
            binding.facts = None;
            if c.persisted {
                let bound = binding.isolated_root() && binding.projectless() || self.projects.iter().any(|p| p.id == binding.project && p.workspaces.iter().any(|w| w.id == binding.workspace && w.root == binding.root));
                if !bound {
                    self.error(if self.lang().0 {
                        "Рабочая папка осталась в исходной группе. Чтобы сменить провайдера или аккаунт, верните чат в неё или выберите рабочую папку."
                    } else {
                        "The working folder still belongs to the original group. Move the chat back or choose a working folder before changing provider or account."
                    });
                    return;
                }
                let Some(tab) = self.layout.session_tab(id) else { return };
                let new = SessionId::fresh();
                binding.id = new;
                binding.created_ms = now_ms();
                binding.active_ms = binding.created_ms;
                let mut editor = std::mem::take(&mut c.editor);
                editor.changed();
                c.editor = Editor::from_draft(Draft { revision: editor.draft.revision, ..Draft::default() });
                self.effects.push(Effect::SaveDraft { session: id, draft: c.stored_draft() });
                let mut next = Chat::stored(StoredSession { meta: binding, revision: 0, blocks: 0, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() });
                next.persisted = false;
                next.inherited_access = inherited_access;
                next.inherited_model = inherited_model;
                next.chosen_model = chosen_model;
                next.editor = editor;
                next.editor.due = Some(Instant::now());
                self.chats.insert(new, next);
                self.follow_composer(id, new);
                let _ = self.layout.set_session(tab, None);
                self.fresh.insert(tab, new);
                self.ensure_tabs();
            } else {
                c.meta = binding;
                c.inherited_access = inherited_access;
                c.inherited_model = inherited_model;
                c.chosen_model = chosen_model;
                if !c.editor.draft.text.is_empty() || !c.editor.draft.attachments.is_empty() {
                    c.editor.due = Some(Instant::now())
                }
            }
        } else {
            c.inherited_access = inherited_access;
            let origin = c.model_origin();
            c.inherited_model = inherited_model;
            c.chosen_model = chosen_model;
            if c.persisted && !c.started && c.model_origin() != origin {
                c.editor.changed();
            }
            if c.meta.settings != settings {
                self.edit_meta(id, SessionEdit::Settings(settings))
            }
        }
        self.attach_waiting(id);
    }
    fn submit(&mut self, id: SessionId, steer: Option<(ConnectionId, NativeId)>, cx: &mut dyn WindowCx) {
        if !self.typed_stop(id) && self.refuse_paste_commit(PasteTarget::Chat(id)) {
            return;
        }
        if self.chats.get(&id).is_some_and(|c| c.clear_failed) {
            self.show(Panel::Clear(id), Rect::default());
            return;
        }
        if self.dispatch_slash(id, cx) || self.refuse_paste_commit(PasteTarget::Chat(id)) {
            return;
        }
        let Some(c) = self.chats.get(&id).filter(|c| c.scope == Scope::Foreground) else { return };
        if !self.settings.enabled(c.meta.provider) {
            self.manage_providers();
            return;
        }
        if c.meta.history.issue.is_some() {
            self.show(Panel::Recover(id), Rect::default());
            return;
        }
        if c.attaching > 0 {
            self.error(self.lang().t(L::WaitAttachments));
            return;
        }
        if self.requests.values().any(|r| matches!(r, Request::Files(s) if *s == id)) {
            self.error(self.lang().t(L::PastePending));
            return;
        }
        if let Some(status) = self.folder_status(id) {
            self.error(self.lang().t(status));
            return;
        }
        if steer.is_some() && (!c.can_steer() || steer != c.live()) {
            return;
        }
        if c.meta.root.path.is_empty() {
            self.focus_field(Field::Composer(id));
            self.show(Panel::Select(id, Selector::Project), Rect::default());
            return;
        }
        if c.editor.draft.text.trim().is_empty() && c.editor.draft.attachments.is_empty() {
            return;
        }
        let setup = self.setup.get(&(c.meta.provider, c.meta.root.target.clone(), c.meta.history.login));
        if c.live().is_none()
            && (matches!(setup, Some(ProviderSetup::SignedOut { .. })) || !matches!(c.status.link, Link::Ready) && matches!(setup, Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. })))
        {
            self.show(Panel::Setup(id), Rect::default());
            return;
        }
        if !self.model_available(id) {
            return;
        }
        let Some(c) = self.chats.get(&id) else { return };
        if c.pending.is_some() || c.outbox.adding.is_some() || c.outbox.taking.is_some() || !self.persist(id) {
            return;
        }
        let Some(c) = self.chats.get_mut(&id) else { return };
        if !c.opened && c.clearing.is_none() {
            let open = c.meta.external_id.clone().map_or_else(|| Open::New { wanted: native() }, Open::Resume);
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open });
            c.opened = true;
        }
        c.follow_on_submit();
        if steer.is_none() && c.must_queue() {
            let item = Arc::new(QueueItem { answers: None, message: NativeId::unique(), draft: c.editor.draft.clone() });
            c.outbox.adding = Some(item.clone());
            self.effects.push(Effect::Enqueue { session: id, item, during: c.live(), settings: c.meta.settings.clone() });
            return;
        }
        if (!c.started || !matches!(c.status.link, Link::Ready)) && c.editor.due.is_some() {
            self.effects.push(Effect::SaveDraft { session: id, draft: c.stored_draft() });
        }
        let d = &c.editor.draft;
        let p = Submission { answers: None, session: id, message: NativeId::unique(), draft_revision: d.revision, text: d.text.as_str().into(), attachments: d.attachments.clone(), settings: c.next_settings(models::chat_catalogue(&self.setup, c)), steer };
        if c.clearing.is_some() {
            c.pending = Some(p);
            return;
        }
        let title = titles::initial(c, &p.text, self.settings.claude_model_titles);
        c.started = true;
        c.clear_failed = false;
        c.pending = Some(p.clone());
        self.effects.push(Effect::Submit(p));
        if let Some(title) = title {
            self.edit_meta(id, SessionEdit::SuggestedTitle(title))
        }
    }
    pub(super) fn route(&mut self, effect: Effect) {
        match effect {
            Effect::Agent(CommandEnvelope { session, connection, command }) => {
                let Some(c) = self.chats.get_mut(&session).filter(|c| c.status.connection == Some(connection)) else { return };
                if !self.settings.allows_command(c.meta.provider, &command) {
                    return;
                }
                match &command {
                    AgentCommand::ResolveApproval { id, option, .. } => {
                        if id.connection != connection || !c.status.approvals.iter().any(|p| p.request.id == *id && !p.answered && p.request.options.iter().any(|o| o.id == *option)) || !c.answered.insert(*id) {
                            return;
                        }
                        if let Some(q) = c.status.approvals.iter_mut().find(|q| q.request.id == *id) {
                            q.answered = true;
                            c.notice.status(&c.status, &c.status, self.settings.notifications);
                            self.sidebar_dirty = true;
                        }
                    }
                    AgentCommand::Interrupt { turn } => {
                        if c.scope != Scope::Foreground || !c.status.turn.as_ref().is_some_and(|t| t.id == *turn && (!t.interrupting || c.status.stop_unconfirmed)) || c.interrupt.is_some() || !c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) {
                            return;
                        }
                        c.interrupt = Some((connection, turn.clone()))
                    }
                    AgentCommand::StopWorkers { kind, confirmed } => {
                        if confirmed.is_empty() {
                            self.error(if self.lang().0 { "Выберите запущенные задачи для остановки." } else { "Select running tasks to stop." });
                            return;
                        }
                        if !c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker) {
                            self.error(if self.lang().0 {
                                "В текущем подключении остановка задач недоступна. Проверьте подключение к провайдеру."
                            } else {
                                "Stopping tasks is unavailable on this connection. Check the provider connection."
                            });
                            return;
                        }
                        if !confirmed.iter().all(|w| c.workers.is_running(w) && c.workers.get(&w.id).is_some_and(|r| r.kind == *kind && r.can_stop)) {
                            self.error(if self.lang().0 {
                                "Список доступных для остановки задач изменился. Выберите задачи заново."
                            } else {
                                "The list of tasks you can stop changed. Select the tasks again."
                            });
                            return;
                        }
                    }
                    AgentCommand::Send { .. } | AgentCommand::Steer { .. } | AgentCommand::ConfirmedSlash { .. } => return,
                    _ => {}
                }
                self.effects.push(Effect::Agent(CommandEnvelope { session, connection, command }))
            }
            Effect::CopyRange { request, .. } => {
                self.copy = Some(request);
                self.clipboard = None;
                self.effects.push(effect)
            }
            Effect::ResolveLink { request, target, base, link } => {
                self.begin_link(request, target, base, link, None);
            }
            Effect::Submit(mut p) => {
                if !self.chats.get(&p.session).is_some_and(|c| c.scope == Scope::Foreground) || !self.model_available(p.session) {
                    return;
                }
                if let Some(c) = self.chats.get_mut(&p.session).filter(|c| c.clearing.is_none() && !c.clear_failed && c.pending.is_none() && c.status.turn.is_none() && self.settings.enabled(c.meta.provider)) {
                    if !c.opened {
                        let open = c.meta.external_id.clone().map_or_else(|| Open::New { wanted: native() }, Open::Resume);
                        self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open });
                        c.opened = true;
                    }
                    if p.draft_revision != c.editor.draft.revision {
                        p.draft_revision = 0;
                    }
                    p.message = native();
                    p.settings = c.next_settings(models::chat_catalogue(&self.setup, c));
                    p.steer = None;
                    c.follow_on_submit();
                    c.pending = Some(p.clone());
                    self.effects.push(Effect::Submit(p))
                }
            }
            _ => self.effects.push(effect),
        }
    }
    fn stream(&mut self, id: SessionId, worker: Option<NativeId>) {
        if let Some(c) = self.chats.get_mut(&id) {
            let scope = worker.map_or(Scope::Foreground, Scope::Worker);
            if c.scope != scope {
                if let Scope::Worker(worker) = &scope {
                    if c.workers.get(worker).is_none() {
                        return;
                    }
                }
                let bookmarks = c.current().map(|s| s.view.state().bookmarks);
                c.streams.retain(|key, _| *key == Scope::Foreground);
                let finished = c.status.finished_turns;
                if !c.streams.values().any(|s| s.loading) {
                    c.flush_held();
                }
                c.next_child = match &c.scope {
                    Scope::Worker(child) if scope == Scope::Foreground => Some(child.clone()),
                    _ => None,
                };
                c.scope = scope;
                c.show(&mut self.effects);
                if let (Some(bookmarks), Some(stream)) = (bookmarks, c.current_mut()) {
                    stream.view.set_bookmarks(bookmarks);
                }
                self.suggestions = None;
                self.focused = None;
                self.focus = if c.scope == Scope::Foreground { Region::Composer } else { Region::Document };
                self.refresh_docs = true;
                if c.status.finished_turns > finished {
                    self.request_title(id);
                }
            }
        }
    }
    pub(super) fn reveal_attention(&mut self, id: SessionId, block: Option<BlockId>) {
        self.reveal(id, block);
        if block.is_none() {
            self.stream(id, None);
            if let Some(s) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                s.view.jump_to_latest();
            }
        }
    }
    pub(super) fn reveal(&mut self, id: SessionId, block: Option<BlockId>) {
        if !self.chats.contains_key(&id) {
            return;
        }
        if self.layout.reveal(id).is_err() {
            let p = self.layout.focused();
            let index = self.layout.pane(p).map_or(0, |p| p.tabs.len());
            if let Ok(tab) = self.layout.open_tab(p, index) {
                let _ = self.layout.set_session(tab, Some(id));
                let _ = self.layout.pin(tab, self.chats[&id].meta.pinned);
            }
        }
        self.ensure_tabs();
        if let Some(b) = block {
            self.stream(id, None);
            if let Some(s) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                s.view.reveal(b)
            }
        }
        self.drawer = false;
    }
    pub(super) fn deletion_result(&mut self, id: SessionId, deleted: bool) {
        let Some(PendingDeletion { mut chat, restore_if_active }) = self.deleting.remove(&id) else { return };
        if deleted {
            self.forget_chat(id);
            if self.stats.open {
                self.stats_request(syntra_core::statistics::Task::Load);
            }
            return;
        }
        chat.opened = false;
        self.chats.insert(id, chat);
        self.sidebar_dirty = true;
        let old = self.active();
        if let Some(tab) = restore_if_active.filter(|tab| Some(*tab) == old) {
            if self.session(tab).and_then(|current| self.chats.get(&current)).is_some_and(|c| c.attaching > 0 || !c.editor.draft.text.is_empty() || !c.editor.draft.attachments.is_empty()) {
                return;
            }
            if self.fresh.contains_key(&tab) && self.layout.set_session(tab, Some(id)).is_ok() {
                self.fresh.remove(&tab);
                let _ = self.layout.pin(tab, self.chats[&id].meta.pinned);
            }
            self.reveal(id, None);
            self.changed_layout(old);
        }
    }
    pub(super) fn save_settings(&mut self) {
        self.effects.retain(|e| !matches!(e, Effect::SaveSettings(_)));
        self.effects.push(Effect::SaveSettings(Box::new(self.settings.clone())))
    }
    pub(super) fn remember_window(&mut self, cx: &dyn WindowCx) {
        if self.closing || self.held.is_some() {
            return;
        }
        if let Some(w) = cx.placement().filter(|w| w.valid()) {
            let next = syntra_core::records::WindowState { x: w.x, y: w.y, width: w.width, height: w.height, maximized: w.maximized, monitor: w.monitor, dpi: w.dpi };
            if self.settings.window != Some(next) {
                self.settings.window = Some(next);
                self.save_settings();
            }
        }
    }

    pub(super) fn confirm_quit_all(&mut self) {
        self.show(Panel::QuitAll, Rect::default());
    }

    pub fn tray_unavailable(&mut self) {
        self.error(if self.lang().0 {
            "Не удалось создать значок в области уведомлений. Окно останется открытым. Повторите попытку или выйдите через настройки."
        } else {
            "Could not create the tray icon. The window will stay open. Try again or quit from Settings."
        });
    }

    pub fn background_unavailable(&mut self) {
        self.confirm_quit_all();
        self.error(if self.lang().0 {
            "Фоновый режим недоступен. Не удалось открыть защищённый канал возврата. Оставьте окно открытым или остановите все сеансы."
        } else {
            "Background work is unavailable because the private activation channel could not be opened. Keep this window open or stop all sessions."
        });
    }

    pub fn background_enabled(&self) -> bool {
        self.settings.continue_in_background && !self.closing && !self.maintenance.installing()
    }

    pub fn confirm_close(&mut self) {
        self.confirm_quit_all();
    }

    pub fn keep_window(&mut self) {
        let (title, body) = if self.lang().0 {
            ("Syntra продолжает работать", "Чаты ещё работают, поэтому окно не закрыто. Завершить все сеансы можно в Настройки → Общие.")
        } else {
            ("Syntra is still running", "Chats are still running, so the window stays open. To stop all sessions, go to Settings → General.")
        };
        let notify = self.settings.notifications.desktop && self.attention.background() && self.desktop.can_deliver(self.settings.notifications.quiet);
        if !notify {
            self.warn(body);
        }
        self.leave_window(title, body, notify);
    }

    pub fn detach_window(&mut self, cx: &dyn WindowCx) {
        self.pause_update_timer();
        self.remember_window(cx);
        let (title, body) = if self.lang().0 {
            ("Syntra работает в фоне", "Откройте Syntra, чтобы вернуться к чатам. Завершить все сеансы можно в Настройки → Общие.")
        } else {
            ("Syntra is running in the background", "Open Syntra to return to your chats. To stop all sessions, go to Settings → General.")
        };
        let notify = self.settings.notifications.desktop && !self.settings.background_notice_shown;
        if notify {
            self.settings.background_notice_shown = true;
            self.save_settings();
        }
        self.leave_window(title, body, notify);
    }

    fn leave_window(&mut self, title: &str, body: &str, notify: bool) {
        self.save_due(Instant::now(), true);
        self.save_layout();
        if notify {
            let mut card = notification::Card::message(notification::Source::Syntra, notification::Level::Info, title.into(), Instant::now());
            card.body = Some(body.into());
            self.desktop.push(card.desktop(None, false, self.settings.notifications.quiet));
        }
    }

    pub(super) fn shutdown(&mut self) {
        if self.maintenance.installing() {
            self.warn(if self.lang().0 { "Обновление провайдера ещё идёт. Дождитесь завершения перед выходом." } else { "A provider update is in progress. Wait for it to finish before closing Syntra." });
            return;
        }
        self.finish_shutdown();
    }
    pub(super) fn finish_shutdown(&mut self) {
        if !self.closing {
            self.closing = true;
            self.save_due(Instant::now(), true);
            self.save_layout();
            self.effects.push(Effect::Shutdown)
        }
    }
    pub(super) fn run(&mut self, a: Action, r: Rect, cx: &mut dyn WindowCx) {
        use Action as A;
        let commit = match &a {
            A::RunCodex(id, _) | A::RunSeparateReview(id, _) | A::CodexExtra(id, ..) | A::Resend(id, ..) => Some(PasteTarget::Chat(*id)),
            A::SendShared(review) => Some(PasteTarget::Chat(review.session)),
            A::Save | A::AddContext(..) | A::CreateBranch(..) | A::Recover(_, true) | A::RunUtility(_) | A::RunRemote(_) | A::RunSlash(_) => self.popup.as_ref().map(|p| PasteTarget::Dialog(p.field)),
            A::Stats(op) if !matches!(op, statistics::Op::Menu(_)) => self.popup.as_ref().filter(|p| matches!(&p.kind, Panel::Stats(menu) if menu.editable())).map(|p| PasteTarget::Dialog(p.field)),
            _ => None,
        };
        if commit.is_some_and(|target| self.refuse_paste_commit(target)) {
            return;
        }
        let a = match self.typed_statistics(&a) {
            Some(A::Disabled) => {
                self.refresh_choices();
                return;
            }
            Some(current) => current,
            None => a,
        };
        if self.stats.open && matches!(a, A::New(_) | A::NewIn(..) | A::Reveal(..) | A::Shortcut(..) | A::Archive | A::NextAttention | A::Back(_) | A::Reopen | A::Split(_) | A::Tab(_) | A::Working(_) | A::InspectWorker(..) | A::OpenBeside(..) | A::Close(_)) {
            self.close_stats();
        }
        if self.trend_action(&a, cx) || self.worker_action(&a, r, cx) {
            return;
        }
        if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::TableCopy(_))) && matches!(a, A::Viewer(..) | A::Dismiss) {
            self.close_link();
            if a == A::Dismiss {
                return;
            }
        }
        if let A::Viewer(key, step) = a {
            if step == viewer::Step::More && self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Expanded(_))) {
                let parent = self.popup.take();
                self.show(Panel::TableCopy(key), r);
                if let Some(p) = &mut self.popup {
                    p.link_parent = parent.map(Box::new);
                }
                return;
            }
            self.viewer_step(key, step, cx);
            return;
        }
        if let A::Diff(field, step) = a {
            self.diff_action(field, step);
            return;
        }
        if let A::Worktree(field, step) = a {
            self.worktree_action(field, step);
            return;
        }
        if let A::SelectPrompt(key, ref name) = a {
            self.select_prompt(key, name);
            return;
        }
        if let A::SendShared(review) = &a {
            if self.current() != Some(review.session) || self.popup.as_ref().is_some_and(|p| !matches!(&p.kind, Panel::SharedFolder(open) if open == review)) || self.chats.get(&review.session).and_then(|c| self.shared_folder(c)).as_ref() != Some(review) {
                return;
            }
        }
        if let A::Diagnose(review, step) = a {
            self.diagnose(review, step);
            return;
        }
        if let A::RunUtility(token) = a {
            self.run_utility(token);
            return;
        }
        if let A::RunRemote(token) = a {
            self.run_remote(token);
            return;
        }
        if let A::RunSlash(token) = a {
            self.execute_slash(token);
            return;
        }
        let old = self.active();
        let l = self.lang();
        if matches!(a, A::Transcript(_, _, TextCommand::Quote(_))) {
            if !self.popup.as_ref().is_some_and(|p| p.entries.iter().any(|i| i.action == a)) {
                return;
            }
        } else if matches!(a, A::ApplySandbox(..) | A::CopyCommand(_) | A::OpenCopy(_) | A::Transcript(..) | A::Resend(..) | A::CodexExtra(..)) && !self.popup.as_ref().is_some_and(|p| self.entries(p).iter().any(|i| i.action == a)) {
            return;
        }
        if matches!(a, A::New(_) | A::NewIn(..) | A::Split(_)) && self.settings.preferred_provider().is_none() {
            self.manage_providers();
            return;
        }
        if a == A::ConfirmDefaultAccess && !self.popup.as_ref().is_some_and(|p| p.kind == Panel::FullDefault && p.entries.iter().any(|i| i.action == a)) {
            return;
        }
        if let A::Pick(session, Choice::Permission(PermissionMode::Full)) = &a {
            if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::FullAccess(*session) && p.entries.iter().any(|i| i.action == a)) {
                return;
            }
        }
        if let A::LiveMode(session, _, _, mode) = &a {
            let panel = if *mode == PermissionMode::Full { Panel::FullAccess(*session) } else { Panel::Select(*session, Selector::Permission) };
            if !self.popup.as_ref().is_some_and(|p| p.kind == panel && p.entries.iter().any(|i| i.action == a)) {
                return;
            }
        }
        if matches!(a, A::Grant(..) | A::QuitAll | A::StopGroup(..) | A::EndUnconfirmed(..) | A::ContinueImport(_, true) | A::Clear(..) | A::Delete(_) | A::DeleteProject(_) | A::Resource(..) | A::CopyLocation | A::CopyLink | A::Visit)
            && !self.popup.as_ref().is_some_and(|p| p.entries.iter().any(|i| i.action == a))
        {
            return;
        }
        if matches!(a, A::Resource(..) | A::Visit | A::CopyLocation | A::CopyLink) {
            self.resource_action(a, cx);
            return;
        }
        if let A::Recover(id, restart) = a {
            self.recover(id, restart);
            return;
        }
        if let A::Include(field, block, revision) = a {
            self.include_in_summary(field, block, revision);
            return;
        }
        if let A::CreateBranch(field, revision) = a {
            self.create_branch(field, revision);
            return;
        }
        if let A::AddContext(field, revision) = a {
            self.add_context(field, revision);
            return;
        }
        if self.settings_action(&a) || self.work_options_action(&a) || self.tuning_action(&a) {
            return;
        }
        let query = match (&a, self.popup.as_ref()) {
            (A::Reveal(id, Some(_)), Some(p)) if p.kind == Panel::Find(*id) || p.kind == Panel::Palette => Some(p.editor.draft.text.clone()),
            _ => None,
        };
        let anchor = match (&a, self.popup.as_ref()) {
            (A::Open(Panel::Workers(..) | Panel::Confirm(..)), Some(p)) if matches!(p.kind, Panel::Workers(..)) => p.anchor,
            _ => r,
        };
        if let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) {
            p.follow_check = matches!(a, A::Check(_) | A::Connect(_));
            if p.follow_check {
                if let Some(index) = p.entries.iter().position(|i| i.action == a) {
                    p.selected = index;
                    p.reveal = true;
                }
            }
        }
        if !matches!(
            a,
            A::Phone(_)
                | A::ProcessInfo
                | A::Filter(_)
                | A::RunCodex(..)
                | A::RunSeparateReview(..)
                | A::OpenImport(_)
                | A::Import(_)
                | A::CopyCommand(_)
                | A::OpenCopy(_)
                | A::Provider(..)
                | A::About(..)
                | A::ConfigureProvider(..)
                | A::UpdateNotice(..)
                | A::CloseNotification(_)
                | A::Setting(_)
                | A::Connect(_)
                | A::Check(_)
                | A::ProfileQuota(_)
                | A::PinQuota(_)
                | A::Authenticate(..)
                | A::CancelAuthentication(_)
                | A::AuthGuide(_)
                | A::OpenSignIn(_)
                | A::SignOut(..)
                | A::LoginRefresh(_)
                | A::RefreshContext(..)
                | A::Refresh(..)
                | A::RefreshGroup(_)
                | A::QuotaReminder(..)
                | A::Field(_)
                | A::Edit(Field::Dialog(_), _)
                | A::Save
                | A::Disabled
        ) {
            self.popup = None
        }
        match a {
            A::ApplySandbox(session, connection, enforce) => self.effects.push(Effect::SandboxClaude { session, connection, enforce }),
            A::RunCodex(id, key) => self.run_codex(id, key, false),
            A::RunSeparateReview(id, key) => self.run_codex(id, key, true),
            A::CodexExtra(id, name, args) => self.apply_codex_extra(id, name, &args, cx, false),
            A::Prefill(id, name) => {
                self.focus_field(Field::Composer(id));
                if let Some(c) = self.chats.get_mut(&id).filter(|c| c.editor.draft.text.is_empty() && c.scope == Scope::Foreground) {
                    c.editor.insert(&name, false);
                    self.suggest(id, name.len());
                }
            }
            A::Complete(id, row) => self.complete(id, row, cx),
            A::Stats(op) => self.stats_action(op, r, cx),
            A::Window(HitArea::Minimize) => cx.minimize(),
            A::Window(HitArea::Maximize) => cx.toggle_maximize(),
            A::Window(HitArea::Close) => {
                if !cx.request_close() {
                    self.remember_window(cx);
                    self.shutdown();
                }
            }
            A::Sidebar => {
                self.transitions.toggle_sidebar();
                if self.settings.sidebar_open && self.crowded {
                    self.drawer = !self.drawer
                } else {
                    self.settings.sidebar_open = !self.settings.sidebar_open;
                    self.drawer = self.settings.sidebar_open;
                    self.save_settings()
                }
            }
            A::Back(back) => self.history_move(back),
            A::New(p) => {
                if let Ok(pane) = self.layout.pane(p) {
                    let _ = self.layout.open_tab(p, pane.tabs.len());
                }
                self.changed_layout(old)
            }
            A::NewIn(project, workspace) => self.new_in(project, workspace),
            A::ZoomPane(id) => {
                if self.layout.focus_history().len() > 1 && self.layout.pane(id).is_ok() {
                    if self.layout.focused() != id && self.layout.focus(id).is_ok() {
                        self.changed_layout(old);
                    }
                    self.zoomed = (self.zoomed != Some(id)).then_some(id);
                }
            }
            A::Split(side) => {
                let pane = self.layout.focused();
                if self.allow_split(Source::New, pane, side) && self.layout.split_with_new(pane, side).is_ok() {
                    self.changed_layout(old)
                }
            }
            A::Reopen => {
                if self.layout.reopen_closed().is_ok() {
                    self.changed_layout(old)
                }
            }
            A::Mute(id, period) => self.mute(id, period),
            A::ExpandComposer(id) => {
                if let Some(chat) = self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground) {
                    chat.editor.toggle_expansion();
                    self.focus_field(Field::Composer(id));
                }
            }
            A::EqualiseAll => {
                if self.layout.focus_history().len() > 1 {
                    self.zoomed = None;
                    self.layout.equalise_all(self.space, self.scale);
                    self.save_layout();
                }
            }
            A::NextAttention => {
                if let Some((id, block)) = self.next_attention() {
                    self.reveal_attention(id, block);
                    self.changed_layout(old)
                }
            }
            A::Close(t) => {
                let completion = self.closing_completion(t);
                if let Some(id) = self.session(t) {
                    if self.chats.get(&id).is_some_and(|c| c.editor.due.is_some()) {
                        self.save_due(Instant::now(), true);
                    }
                }
                if self.layout.close_tab(t).is_ok() {
                    if let Some((id, through)) = completion {
                        self.acknowledge_close(id, through);
                    }
                    self.changed_layout(old);
                    if self.active() != old {
                        self.attention.inherited = self.inherited_completion();
                    }
                }
            }
            A::Tab(t) => {
                if self.layout.activate(t).is_ok() {
                    self.changed_layout(old)
                }
            }
            A::ScrollTabs(p, d) => self.scroll_tabs(p, d as f32 * 120. * self.scale),
            A::Focus(p) => {
                if self.layout.focus(p).is_ok() {
                    self.changed_layout(old)
                }
            }
            A::OpenCode(op) => self.control_action(&op),
            A::Open(p) => self.show(p, anchor),
            A::ApprovalMode(id) => self.show(Panel::Select(id, Selector::Permission), anchor),
            A::Grant(session, approval, turn) => {
                let Some(chat) = self.chats.get_mut(&session) else { return };
                if !self.settings.enabled(chat.meta.provider) || chat.grant_option(approval, &turn).is_none() {
                    self.error(if self.lang().0 { "Запрос больше не активен." } else { "This request is no longer active." });
                    return;
                }
                let mode = PermissionMode::Full;
                match chat.meta.provider {
                    ProviderKind::Claude => {
                        let request = token();
                        let connection = approval.connection;
                        chat.grant_after_ack = Some((approval, turn.clone()));
                        chat.changing_mode = Some((connection, request, mode));
                        self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ChangePermission { turn, mode, request } }));
                    }
                    ProviderKind::Codex | ProviderKind::ZCode => self.choose(session, Choice::Permission(mode)),
                    _ => {}
                }
            }
            A::LiveMode(session, connection, turn, mode) => {
                let Some(chat) = self.chats.get_mut(&session) else { return };
                if chat.meta.provider != ProviderKind::Claude || !self.settings.enabled(chat.meta.provider) || !chat.meta.provider.supports_permission(mode) || chat.live() != Some((connection, turn.clone())) || chat.changing_mode.is_some() || chat.interrupt.is_some() {
                    return;
                }
                let request = token();
                chat.changing_mode = Some((connection, request, mode));
                self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ChangePermission { turn, mode, request } }));
            }
            A::Archive => {
                self.archive = !self.archive;
                self.side_scroll = 0.;
                self.sidebar_dirty = true
            }
            A::MoveChat(session, project) => self.place_chat(session, project, None),
            A::Unassigned => {
                self.settings.sidebar.unassigned_open ^= true;
                self.sidebar_dirty = true;
                self.save_settings();
            }
            A::Expand(p) => self.project_edit(p, |p| p.collapsed = !p.collapsed),
            A::FoldSection(section) => self.fold_section(section),
            A::Reorder(entry, up) => self.shift_entry(entry, up),
            A::Shortcut(_, id) => {
                self.reveal(id, None);
                self.changed_layout(old)
            }
            A::ArchiveProject(p, v) => self.project_edit(p, |p| p.archived = v),
            A::Pin(id, v) => self.edit_meta(id, SessionEdit::Pinned(v)),
            A::ArchiveChat(id, v) => self.edit_meta(id, SessionEdit::Archived(v)),
            A::ClearFinished => {
                for chat in self.chats.values_mut().filter(|c| c.persisted && c.work_activity() == Activity::Quiet && (c.interrupted || c.work_result.is_some() || c.notice.mark().is_some() || c.status.failure.is_some())) {
                    chat.work_result = Some(syntra_core::records::WorkResult::Dismissed);
                    chat.interrupted = false;
                    chat.save_view(&mut self.effects);
                }
                self.sidebar_dirty = true;
                self.popup = None;
            }
            A::FoldWorking => {
                self.settings.working_open = !self.settings.working_open;
                self.save_settings();
            }
            A::OpenBeside(id, side) => {
                if let Some(pinned) = self.chats.get(&id).filter(|c| c.persisted).map(|c| c.meta.pinned) {
                    let pane = self.layout.focused();
                    let dest = Destination::Edge { pane, side };
                    let source = self.layout.session_tab(id).map_or(Source::New, Source::Existing);
                    if !self.allow_split(source, pane, side) || self.layout.place_session(id, pinned, dest).is_err() {
                        return;
                    }
                    self.drawer = false;
                    self.changed_layout(old)
                }
            }
            A::InspectChange(root, file) => self.inspect_change(root, file, false),
            A::InspectUntracked(root, file) => self.inspect_change(root, file, true),
            A::OpenChangedFile(root, file) => self.open_changed_file(root, file),
            A::Filter(choice) => self.palette_filter(choice),
            A::WorkerControl(_) => {}
            A::InspectWorker(id, run) => {
                if self.chats.get(&id).and_then(|chat| chat.workers.get(&run.id)).is_some_and(|worker| worker.run == run.run) {
                    self.reveal(id, None);
                    self.changed_layout(old);
                    if self.current() == Some(id) {
                        self.stream(id, Some(run.id));
                        self.focus = Region::Document;
                    }
                }
            }
            A::Working(id) => {
                let Some(chat) = self.chats.get(&id) else { return };
                if chat.mark().is_some() {
                    self.reveal_attention(id, chat.work_request().map(|(_, block)| block));
                } else {
                    self.reveal(id, None);
                    self.stream(id, None);
                }
                self.changed_layout(old)
            }
            A::PeerReview(id, provider) => self.start_peer_review(id, provider),
            A::ProjectFolder(root) => {
                if self.projects.iter().any(|p| p.workspaces.iter().any(|w| w.root == root)) {
                    self.effects.push(Effect::OpenResource { target: root.target, path: root.path.to_string(), line: None, action: OpenAction::Open })
                }
            }
            A::OpenCopy(folder) => self.effects.push(Effect::OpenResource { target: folder.target, path: folder.path.to_string(), line: None, action: OpenAction::Open }),
            A::Reveal(id, b) => {
                self.reveal(id, b);
                if let (Some(b), Some(query), Some(s)) = (b, query, self.chats.get_mut(&id).and_then(Chat::current_mut)) {
                    s.view.find_prompt(b, query);
                    self.refresh_docs = true;
                }
                self.changed_layout(old)
            }
            A::Add(p) => {
                if let Some(t) = self.request(Request::Folder(p, self.current().filter(|s| self.chats.get(s).is_some_and(|c| !c.started)))) {
                    cx.pick_files(t, l.t(L::AddFolder), true)
                }
            }
            A::Icon(project, false) => {
                if let Some(t) = self.request(Request::Icon(project)) {
                    cx.pick_file(t, l.t(L::ChangeIcon), resources::ICON_EXTENSIONS)
                }
            }
            A::Icon(project, true) => self.effects.push(Effect::SetProjectIcon { project, source: None }),
            A::RefreshIcon(project) => self.effects.push(Effect::RefreshIcon(project)),
            A::ChooseIcon(project, path) => self.effects.push(Effect::ChooseIcon { project, path }),
            A::KeepContext(session) => {
                if let Some(c) = self.chats.get_mut(&session).filter(|c| c.clear_failed) {
                    c.clear_failed = false;
                    c.editor.draft.requires_fresh_context = false;
                    c.editor.changed();
                    self.effects.push(c.save_draft());
                    self.focus_field(Field::Composer(session));
                }
            }
            A::Clear(session, revision, connection, turn) => self.begin_clear(session, revision, connection, turn),
            A::QuitAll => self.finish_shutdown(),
            A::Delete(session) => {
                if self.chats.get(&session).is_some_and(|c| c.clearing.is_some()) {
                    return;
                }
                let active = self.current() == Some(session);
                let Some(mut chat) = self.chats.remove(&session) else { return };
                chat.hide(&mut self.effects);
                if chat.editor.due.is_some() {
                    self.effects.push(chat.save_draft());
                }
                if let Some(tab) = self.layout.session_tab(session) {
                    let _ = self.layout.close_tab(tab);
                }
                let state = syntra_core::layout::LayoutState {
                    root: Some(self.layout.root().clone()),
                    focused: Some(self.layout.focused()),
                    history: self.layout.focus_history().to_vec(),
                    closed: self.layout.closed().iter().filter(|e| e.tab.session != Some(session)).copied().collect(),
                    ..Default::default()
                };
                if let Ok(layout) = Layout::try_from(state) {
                    self.layout = layout
                }
                self.effects.push(Effect::DeleteSession { session });
                self.sidebar_dirty = true;
                self.changed_layout(old);
                self.deleting.insert(session, PendingDeletion { chat, restore_if_active: self.active().filter(|_| active) });
            }
            A::DeleteProject(project) => {
                self.save_due(Instant::now(), true);
                for chat in self.chats.values_mut().filter(|c| !c.persisted && c.meta.project == project) {
                    chat.meta.project = ProjectId(0);
                    chat.meta.workspace = WorkspaceId(0);
                    chat.meta.root = TargetPath { target: Target::Local, path: "".into() };
                }
                if self.chats.values().any(|c| c.meta.project == project) {
                    self.project_edit(project, |p| p.archived = true);
                } else {
                    self.effects.push(Effect::DeleteProject { project });
                }
            }
            A::Save => {
                if let Some(p) = self.popup.take() {
                    let name = p.editor.draft.text.trim().to_owned();
                    if !name.is_empty() {
                        match p.kind {
                            Panel::Rename(id) => self.edit_meta(id, SessionEdit::Title(name)),
                            Panel::RenameLogin(scope) => self.rename_login(scope, &name),
                            Panel::WslProgram(provider, target) if self.resume_settings() => self.provider_path(provider, target, Some(std::path::Path::new(&name))),
                            Panel::RenameProject(id) => self.project_edit(id, |p| p.name = name),
                            _ => {}
                        }
                    }
                }
            }
            A::Pick(id, c) => {
                self.focus_field(Field::Composer(id));
                if matches!(c, Choice::Workspace(..) | Choice::Projectless) {
                    self.waiting_folders.retain(|(_, s, _)| *s != Some(id));
                    self.folders.retain(|f| f.session != Some(id));
                    self.requests.retain(|_, r| !matches!(r, Request::Folder(_, Some(s)) if *s == id));
                }
                self.choose(id, c);
            }
            A::ProjectModel(id, rule, save) => self.set_project_model(id, rule, save),
            A::Provider(id, provider) => self.switch_provider(id, provider),
            A::Phone(request) => self.phone_request(request),
            A::PickExport(id) => self.pick_export(id, cx),
            A::NewCopy(id) => self.new_copy(id),
            A::CancelCopy(request) => self.cancel_copy(request),
            A::CancelExport(key) => {
                if self.exporting.is_some_and(|(_, active, _)| active == key) {
                    self.effects.push(Effect::CancelExport(key));
                }
            }
            A::About(link, copy) => self.about_action(link, copy, cx),
            A::ConfigureProvider(provider, website) => self.provider_action(provider, website, cx),
            A::Setting(s) => self.setting(s),
            A::OpenSettings(page) => {
                self.category(page);
            }
            A::ManageProviders => self.manage_providers(),
            A::ConfirmDefaultAccess => {
                self.settings.default_access = DefaultAccess::Full;
                self.save_settings();
                if !self.resume_settings() {
                    self.show(Panel::Settings, Rect::default());
                    self.start_category(preferences::Page::Permissions);
                }
            }
            A::Connect(target) => self.effects.push(Effect::ConnectTarget { target }),
            A::CopyCommand(command) => {
                if cx.set_clipboard_text(&command) {
                    cx.announce(l.t(L::Copied), false)
                } else {
                    self.error(l.t(L::Clipboard))
                }
            }
            A::Check(target) => self.check_install(target),
            A::Account(edit) => self.edit_account(edit),
            A::Authenticate(scope, method) => self.authenticate(*scope, method),
            A::CancelAuthentication(request) => self.cancel_authentication(request),
            A::OpenSignIn(request) => self.open_sign_in(request),
            A::SignOut(scope, switch, confirmed) => self.sign_out(*scope, switch, confirmed),
            A::AuthGuide(url) => self.effects.push(Effect::OpenUrl { url: url.into() }),
            A::LoginRefresh(scope) => self.check_login(scope),
            A::ProfileQuota(scope) => self.request_scope(scope),
            A::PinQuota(pin) => self.toggle_quota_pin(pin),
            A::Refresh(provider, target) => self.request_usage(provider, target),
            A::RefreshGroup(provider) => self.refresh_group(provider),
            A::QuotaReminder(reset, enable) => self.set_reminder(reset, enable, now_ms()),
            A::LimitText(session) => {
                if let Some(c) = self.chats.get_mut(&session) {
                    c.limit_text.turn();
                }
            }
            A::LimitChoice(session, generation, choice) => self.effects.push(Effect::LimitChoice { session, generation, choice }),
            A::CheckReset(reset) => self.check_reset(reset),
            A::UpdateNotice(version, op) => self.notice_action(&version, op),
            A::CloseNotification(id) => self.close_notification(&id),
            A::Reload(id) => {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.show(&mut self.effects)
                }
            }
            A::Queue(id, message, action) => self.queue_action(id, message, action),
            A::QueueHandle(..) | A::QueueFiles(..) => {
                self.focus = Region::Composer;
                self.focused = Some(a);
                self.tabbed = true;
            }
            A::QueueFold(id) => {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.outbox.toggle();
                }
            }
            A::QueueUndo(id, message) => {
                if let Some((action, c)) = self.chats.get(&id).and_then(|c| Some((c.outbox.undo(&message)?, c))) {
                    self.effects.push(Effect::Queue { session: id, message, action, settings: c.meta.settings.clone() });
                }
            }
            A::Question(id, block, op) => self.question_action(id, block, op),
            A::QueueFinish(id, generation, save) => {
                if self.chats.get(&id).is_some_and(|c| c.outbox.active(generation)) {
                    self.finish_queue_edit(id, save)
                }
            }
            A::ScrollQueue(id, down) => {
                if let Some(c) = self.chats.get_mut(&id) {
                    c.outbox.scroll(down);
                }
            }
            A::CreateBranch(..) | A::Recover(..) | A::Include(..) | A::AddContext(..) | A::Diagnose(..) | A::SelectPrompt(..) | A::RunUtility(_) | A::RunSlash(_) | A::RunRemote(_) | A::Worktree(..) | A::Diff(..) => {}
            A::OpenImport(project) => self.open_import(project),
            A::OpenDiscovered => self.open_discovered(0),
            A::Import(choice) => self.choose_import(choice),
            A::Reconnect(session) => {
                if self.model_available(session) {
                    self.effects.push(Effect::Reconnect { session });
                }
            }
            A::Field(f) => self.focus_field(f),
            A::ClaudePanel(id, generation, op) => self.claude_action(id, generation, op, cx),
            A::Edit(f, k) => self.edit_key(f, k, Mods::CTRL, cx),
            A::Attach(id) => {
                if self.can_attach(id, false) {
                    if self.attachment_root(id) {
                        self.choosing_files = Some(id);
                    } else {
                        self.hold_attachment(id, None);
                    }
                }
            }
            A::Remove(id, i, revision) => {
                if let Some(c) = self.chats.get_mut(&id).filter(|c| c.editor.draft.revision == revision && i < c.editor.draft.attachments.len()) {
                    c.editor.draft.attachments.remove(i);
                    c.editor.changed();
                    self.focus_field(Field::Composer(id));
                }
            }
            A::Side(id, op) => self.side_action(id, op),
            A::Submit(id, steer) => self.submit(id, steer, cx),
            A::SendShared(review) => self.run(A::Submit(review.session, None), r, cx),
            A::CancelWakeupWait(session, connection, at_ms) => self.effects.push(Effect::CancelWakeupWait { session, connection, at_ms }),
            A::ContinueImport(session, original) => self.continue_import(session, original),
            A::EndUnconfirmed(session, connection, turn) => self.effects.push(Effect::EndUnconfirmed { session, connection, turn }),
            A::RefreshContext(session, Some(connection)) => self.effects.push(Effect::RefreshContext { session, connection }),
            A::RefreshContext(session, None) => {
                let Some(c) = self.chats.get_mut(&session).filter(|c| c.status.connection.is_none()) else { return };
                if let Some(external) = c.meta.external_id.clone().filter(|_| c.meta.provider == ProviderKind::Claude && c.meta.history.issue.is_none() && !c.meta.archived) {
                    if !c.opened {
                        self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(external) });
                        c.opened = true;
                    }
                    self.effects.push(Effect::Reconnect { session });
                } else {
                    self.error(if l.0 { "Обновление контекста доступно после подключения к чату." } else { "Connect to the chat before refreshing context." });
                }
            }
            A::Stop(session, connection, turn) => self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::Interrupt { turn } })),
            A::StopDeliveryWait(session, connection, message) => {
                if self.chats.get(&session).and_then(Chat::delivery_wait).is_some_and(|(conn, key)| conn == connection && key == message) {
                    self.effects.push(Effect::StopDeliveryWait { session, connection, message });
                }
            }
            A::StopGroup(session, connection, kind, confirmed) => self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::StopWorkers { kind, confirmed } })),
            A::Answer(session, id, option) => self.route(Effect::Agent(CommandEnvelope { session, connection: id.connection, command: AgentCommand::ResolveApproval { id, option, answers: Answers::default(), note: None } })),
            A::Stream(id, w) => self.stream(id, w),
            A::StopVisible(session, connection, kind, worker) => {
                if self.chats.get(&session).is_some_and(|c| c.scope == Scope::Worker(worker.id.clone())) {
                    self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::StopWorkers { kind, confirmed: vec![worker] } }));
                }
            }
            A::ReadVisible(session, connection, worker) => {
                if self.chats.get(&session).is_some_and(|c| c.scope == Scope::Worker(worker.id.clone()) && c.workers.get(&worker.id).is_some_and(|w| w.run == worker.run)) {
                    self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ReadWorker { worker } }));
                }
            }
            A::Latest(id) => {
                if let Some(s) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                    s.latest.pressed = Some(Instant::now());
                    s.view.jump_to_latest()
                }
            }
            A::Viewer(..) | A::Resource(_) | A::Visit | A::CopyLocation | A::CopyLink => {}
            A::Inspect(id, index, revision) => {
                if self.chats.get(&id).is_some_and(|c| c.editor.draft.revision == revision) {
                    self.inspect_attachment(id, index)
                }
            }
            A::Resend(id, block, queue) => self.repeat_prompt(id, block, Some(queue)),
            A::Transcript(id, scope, command) => self.transcript_command(id, scope, command, r),
            A::DocumentItem(id, node) => {
                self.focus_field(Field::Composer(id));
                self.focus = Region::Document;
                self.focused = Some(A::Doc(id));
                self.doc_event(id, &Event::A11yInvoke(node), cx);
            }
            A::Doc(id) => self.focus_feed(id),
            A::ProcessInfo => self.toggle_process_tip(),
            A::Dismiss | A::Disabled | A::Window(_) | A::Divider(..) | A::Resize => {}
        }
    }
    fn project_edit(&mut self, id: ProjectId, edit: impl FnOnce(&mut Project)) {
        if let Some(p) = self.projects.iter_mut().find(|p| p.id == id) {
            edit(p);
            self.effects.push(Effect::SaveProject(p.clone()));
            self.sidebar_dirty = true
        }
    }
    pub(super) fn scroll_tabs(&mut self, p: PaneId, d: f32) {
        if let Some(r) = self.rails.get_mut(&p) {
            r.offset = (r.offset + d).clamp(0., r.max)
        }
    }
}
