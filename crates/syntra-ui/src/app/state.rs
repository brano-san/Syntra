use super::*;
impl App {
    fn apply_image(&mut self, key: u64, image: Result<DecodedImage, String>) {
        self.image_files.forget(key);
        self.images.retain(|(pending, _)| *pending != key);
        for stream in self.chats.values_mut().flat_map(|chat| chat.streams.values_mut()) {
            stream.view.image_changed(key);
        }
        self.image_info.retain(|i| i.key != key);
        if self.image_info.len() >= 1024 {
            let oldest_hidden = self.image_info.iter().position(|i| !self.image_files.visible(i.key)).unwrap_or(0);
            let expired = self.image_info.remove(oldest_hidden);
            self.image_files.forget(expired.key);
            self.released_textures.push(expired.key);
            self.thumbnails.retain(|_, key| *key != expired.key);
        }
        match image {
            Ok(im) => {
                self.released_textures.retain(|&retired| retired != key);
                self.image_info.push(doc::ImageInfo { key, width: im.original.0, height: im.original.1, error: None });
                self.images.push((key, im))
            }
            Err(reason) => {
                self.released_textures.push(key);
                self.image_info.push(doc::ImageInfo { key, width: 0, height: 0, error: Some(reason) });
            }
        }
    }
}
impl Chat {
    pub(super) fn stored(mut s: StoredSession) -> Self {
        let scope = s.view.stream.clone().map_or(Scope::Foreground, Scope::Worker);
        let outbox = queue::PanelState::restored(s.draft.queued_edit.take());
        let clear_failed = s.draft.requires_fresh_context && (s.blocks != 0 || s.meta.external_id.is_some() || s.meta.history.forked_from.is_some());
        s.draft.requires_fresh_context = clear_failed;
        let mut status = SessionStatus::default();
        if let Some(saved) = s.meta.history.context.as_ref().filter(|c| s.meta.history.issue.is_none() && s.meta.external_id.as_ref() == Some(&c.external) && (s.meta.settings.model == c.model || s.meta.settings.model.is_none() && s.meta.provider.uses_cli_policy())) {
            status.context = Some(saved.usage);
            status.applied = Some(ProviderSettings { model: saved.model.clone(), ..s.meta.settings.clone() });
            status.effective_model = saved.effective_model.clone();
            status.measured_model = saved.effective_model.clone();
        }
        Self {
            clearing: None,
            commands_closed: false,
            clear_failed,
            persisted: true,
            inherited_access: false,
            inherited_model: s.draft.automatic_model == Some(true),
            chosen_model: s.draft.automatic_model == Some(false),
            saving_settings: 0,
            save_failed: false,
            started: s.blocks > 0 || s.meta.external_id.is_some(),
            opened: false,
            history_failed: false,
            meta: s.meta,
            revision: s.revision,
            blocks: s.blocks,
            status,
            operation: None,
            provisional: false,
            title_excerpt: None,
            title_request: None,
            questions: questions::Panel::restore(s.view.questions.as_deref()),
            last_duration: s.view.work_duration,
            limit_phase: None,
            work_result: s.view.work_result,
            interrupted: s.view.interrupted,
            completed_turn: s.view.completed_turn.clone(),
            close_through: None,
            turn_git: None,
            notice: attention::Notice::restore(s.view.unread_result),
            alerts: Default::default(),
            command_result: None,
            remote_command: None,
            vim_normal: false,
            effort_before_persistent: None,
            commands: None,
            command_help: vec![],
            continued: None,
            command_revision: 0,
            workers: s.workers,
            editor: Editor::from_draft(s.draft),
            footer_mode: Default::default(),
            composer_expansion: Default::default(),
            wait_since: None,
            pending_workspace: None,
            prompt_suggestion: None,
            held_prompt: None,
            scope,
            next_child: None,
            streams: HashMap::new(),
            parent_view: s.view.parent.take().map(|view| *view).filter(|view| view.stream.is_none() && view.parent.is_none()),
            saved: s.view,
            waiting: VecDeque::new(),
            weight: 0,
            answered: HashSet::new(),
            interrupt: None,
            changing_mode: None,
            grant_after_ack: None,
            fork_revision: None,
            pending: None,
            pending_reply: None,
            outbox,
            limit_text: Default::default(),
            attaching: 0,
            strip: Default::default(),
            queued: None,
            sent_prompt: None,
        }
    }
    pub(super) fn show(&mut self, out: &mut Vec<Effect>) {
        let id = self.meta.id;
        if self.streams.contains_key(&self.scope) {
            return;
        }
        if self.history_failed {
            out.push(Effect::OpenSession { meta: self.meta.clone(), open: Open::New { wanted: native() } });
            return;
        }
        let load = self.scope != Scope::Foreground || self.blocks != 0;
        let saved = if self.scope == Scope::Foreground { self.parent_view.take().unwrap_or_else(|| self.saved.clone()) } else { self.saved.clone() };
        let stream = match &self.scope {
            Scope::Foreground => None,
            Scope::Worker(n) => Some(n.clone()),
        };
        let mut state = if saved.stream == stream { saved } else { ViewState { stream, ..ViewState::default() } };
        state.bookmarks = self.saved.bookmarks.clone();
        workers::trace(self, "subscribe", &self.scope, self.revision);
        self.streams.insert(self.scope.clone(), Stream::new(id, state, load));
        if load {
            out.push(Effect::LoadIndex { session: id, stream: self.scope.clone() })
        }
    }
    pub(super) fn hide(&mut self, out: &mut Vec<Effect>) {
        self.save_view(out);
        if self.scope != Scope::Foreground {
            if let Some(parent) = self.streams.get(&Scope::Foreground).filter(|s| !s.loading) {
                self.parent_view = Some(parent.view.state());
            }
        }
        for (_, mut s) in self.streams.drain() {
            s.document.shed(0, 0..0);
            s.view.release_layout()
        }
        self.flush_held();
    }
    pub(super) fn flush_held(&mut self) {
        self.held_prompt = None;
        while let Some(b) = self.waiting.pop_front() {
            self.publish(b, Notifications::default(), None);
        }
        self.weight = 0;
    }
    fn view_metadata_changed(&self) -> bool {
        self.questions.dirty
            || self.saved.completed_turn != self.completed_turn
            || self.saved.work_result != self.work_result
            || self.saved.work_duration != self.last_duration
            || self.saved.unread_result != self.notice.unread()
            || self.saved.interrupted != self.interrupted
    }
    pub(super) fn save_view(&mut self, out: &mut Vec<Effect>) {
        if self.clearing.is_some() {
            return;
        }
        let unread = self.notice.unread();
        let pending = self.questions.snapshot(&self.saved.questions);
        let Some(s) = self.current().filter(|s| !s.loading) else {
            if self.view_metadata_changed() {
                self.saved.questions = pending;
                self.questions.dirty = false;
                self.saved.work_result = self.work_result;
                self.saved.work_duration = self.last_duration;
                self.saved.unread_result = unread;
                self.saved.interrupted = self.interrupted;
                self.saved.completed_turn.clone_from(&self.completed_turn);
                if self.persisted {
                    out.push(Effect::SaveView { session: self.meta.id, at_revision: self.revision, view: self.saved.clone() });
                }
            }
            return;
        };
        let mut state = s.view.state();
        state.questions = pending;
        state.work_result = self.work_result;
        state.work_duration = self.last_duration;
        state.unread_result = unread;
        state.interrupted = self.interrupted;
        state.completed_turn.clone_from(&self.completed_turn);
        if self.scope == Scope::Foreground && s.view.following() {
            state.read_until = self.blocks.checked_sub(1).map(BlockId)
        } else if self.scope != Scope::Foreground {
            state.read_until = self.saved.read_until;
            state.parent = self.streams.get(&Scope::Foreground).filter(|s| !s.loading).map(|s| s.view.state()).or_else(|| self.parent_view.clone()).map(Box::new);
        }
        self.questions.dirty = false;
        if state != self.saved {
            self.saved = state;
            if self.persisted {
                out.push(Effect::SaveView { session: self.meta.id, at_revision: self.revision, view: self.saved.clone() })
            }
        }
    }
    fn publish(&mut self, b: Batch, prefs: Notifications, git: Option<&Arc<syntra_core::git::GitStats>>) -> bool {
        if b.through <= self.revision {
            return false;
        }
        let mut notify = false;
        let mut timed = None;
        let mut ended = None;
        for change in b.changes.iter() {
            match change {
                Change::Block { stream, patch } => {
                    if *stream == Scope::Foreground {
                        self.blocks = self.blocks.max(patch.block().0.saturating_add(1));
                        self.started = true;
                        if let Patch::FinishReply { duration, .. } = patch {
                            self.last_duration = Some(*duration);
                            timed = Some(patch.block().0);
                        }
                        if let Patch::Put { block, .. } = patch {
                            self.operation = crate::transcript::SidebarOperation::updated(self.operation.take(), block, &self.meta.root.path);
                            if let Body::Assistant { duration_ms: Some(ms), .. } = block.body {
                                self.last_duration = Some(ms);
                                timed = Some(block.id.0);
                            }
                            self.meta.active_ms = self.meta.active_ms.max(block.at_ms);
                            if let Body::User { key, delivery, text, attachments, steering, .. } = &block.body {
                                self.questions.delivery(key, *delivery);
                                if self.meta.provider == ProviderKind::Claude && !steering && *delivery == Delivery::Sent {
                                    self.sent_prompt = Some(key.clone());
                                } else if self.sent_prompt.as_ref() == Some(key) {
                                    self.sent_prompt = None;
                                }
                                if self.outbox.awaiting_slash && *delivery != Delivery::Queued && self.pending.as_ref().is_some_and(|p| p.message == *key) {
                                    self.outbox.awaiting_slash = false;
                                    let sent = matches!(delivery, Delivery::Sent | Delivery::Accepted);
                                    self.submission_result(key.clone(), sent);
                                    if sent {
                                        self.editor.changed();
                                        self.editor.due = Some(Instant::now());
                                    }
                                }
                                if matches!(delivery, Delivery::Rejected | Delivery::Unconfirmed) {
                                    self.work_result = Some(syntra_core::records::WorkResult::Failed);
                                    self.notice.fail();
                                    notify |= prefs.errors;
                                }
                                if self.queued.as_ref().is_some_and(|(k, _)| k == key) && !matches!(delivery, Delivery::Queued | Delivery::Sent) {
                                    let d = &mut self.editor.draft;
                                    let setup_failed =
                                        *delivery == Delivery::Unconfirmed && b.changes.iter().any(|change| matches!(change,Change::Status(status) if matches!(status.link,Link::Lost{reason:DisconnectReason::SignedOut | DisconnectReason::ExecutableMissing,..})));
                                    let unread = *steering && self.meta.provider == ProviderKind::Claude && *delivery == Delivery::Unconfirmed;
                                    if (*delivery == Delivery::Rejected || setup_failed || unread) && self.queued.as_ref().is_some_and(|(_, r)| *r != 0 && *r == d.revision) && d.text.is_empty() && d.attachments.is_empty() {
                                        d.text.push_str(text);
                                        d.cursor = d.text.len();
                                        d.attachments.clone_from(attachments);
                                        self.editor = Editor::from_draft(std::mem::take(d));
                                        self.editor.expanded = self.outbox.restore_expanded;
                                        self.editor.changed();
                                        self.editor.due = Some(Instant::now());
                                    }
                                    self.queued = None;
                                }
                            }
                        }
                    }
                    workers::trace(self, if self.streams.contains_key(stream) { "invalidate" } else { "background" }, stream, b.through);
                    if let Some(s) = self.streams.get_mut(stream).filter(|s| s.through < b.through) {
                        s.draw.clear();
                        let applied = s.document.apply(patch.clone());
                        s.view.sync(applied, &s.document);
                    }
                }
                Change::Question(event) => self.questions.receive(event),
                Change::TurnUsage { .. } => {}
                Change::Turn(turn) => ended = Some(turn.first..turn.end),
                Change::Workers(w) => {
                    notify |= self.status.failure.is_none() && attention::worker_completed(&self.workers, w, prefs);
                    self.workers.clone_from(w);
                }
                Change::Status(st) => {
                    use syntra_core::records::WorkResult;
                    if st.async_questions != self.status.async_questions || st.approvals != self.status.approvals {
                        if let Some(stream) = self.streams.get_mut(&Scope::Foreground) {
                            stream.draw.clear();
                        }
                    }
                    let replay = st.finished_turns > self.status.finished_turns && self.replays_completion(st);
                    let finished = st.finished_turns > self.status.finished_turns && !replay;
                    if st.turn.is_some() {
                        self.completed_turn = None;
                        self.work_result = None;
                        self.interrupted = false;
                    } else if finished || self.status.turn.is_some() {
                        self.completed_turn = st.last_finished_turn.clone().map(|turn| (turn, self.blocks));
                        self.work_result = Some(match st.last_outcome {
                            Some(TurnOutcome::Completed) if st.failure.is_none() => WorkResult::Done,
                            Some(TurnOutcome::Interrupted) if st.failure.is_none() => WorkResult::Stopped,
                            _ => WorkResult::Failed,
                        });
                    } else if !replay && st.failure.is_some() && self.status.failure != st.failure || replay && attention::connection_lost(&self.status, st) {
                        self.work_result = Some(WorkResult::Failed);
                    }
                    if st.turn.is_none() {
                        self.operation = None;
                    } else if self.status.turn.as_ref().map(|t| &t.id) != st.turn.as_ref().map(|t| &t.id) {
                        self.last_duration = None;
                    }
                    let turns = st.finished_turns.saturating_sub(self.status.finished_turns);
                    let untimed = match timed {
                        Some(block) => turns > 0 && (st.last_outcome != Some(TurnOutcome::Completed) || ended.as_ref().is_some_and(|turn| !turn.contains(&block))),
                        None => turns > u32::from(self.status.turn.is_some()),
                    };
                    if untimed {
                        self.last_duration = None;
                    }
                    notify |= self.notice.session(&self.status, st, &self.workers, prefs, replay);
                    if self.status.connection != st.connection || self.status.last_finished_turn != st.last_finished_turn || st.activity() != Activity::Quiet || st.failure.is_some() || st.link != Link::Ready {
                        self.prompt_suggestion = None;
                    }
                    if st.turn_files.is_none() {
                        self.turn_git = None;
                    } else if self.status.turn_files.is_none() || self.status.connection != st.connection || self.status.turn_id() != st.turn_id() {
                        self.turn_git = git.map(Arc::downgrade);
                    }
                    if self.meta.provider == ProviderKind::Qwen && st.approvals != self.status.approvals {
                        self.questions.retire_qwen_forms(&self.status, st);
                    }
                    self.questions.connection(st);
                    let interrupt_rejected = self.status.interrupt_rejections != st.interrupt_rejections;
                    self.status.clone_from(st);
                    if st.connection.is_none() {
                        self.sent_prompt = None;
                    }
                    if self.changing_mode.is_some_and(|(connection, _, _)| Some(connection) != st.connection || st.link != Link::Ready) {
                        self.changing_mode = None;
                        self.grant_after_ack = None;
                    }
                    self.opened |= self.status.connection.is_some();
                    self.answered.clear();
                    if st.stop_unconfirmed || self.interrupt != self.live() || interrupt_rejected {
                        self.interrupt = None
                    }
                    if self.status.turn.is_some() {
                        self.started = true
                    }
                }
            }
        }
        notify |= self.notice.agents_updated(&self.workers, prefs);
        self.revision = b.through;
        if self.close_through.is_some_and(|through| through <= b.through) {
            if self.close_through == Some(b.through) {
                self.dismiss_work(true);
            }
            self.close_through = None;
        }
        notify
    }
}
impl App {
    fn chat_for_update(&mut self, id: SessionId) -> Option<&mut Chat> {
        self.chats.get_mut(&id).or_else(|| self.deleting.get_mut(&id).map(|d| &mut d.chat))
    }
    pub fn update(&mut self, u: Update) {
        match u {
            Update::ShutdownComplete { left_running } => {
                self.done = true;
                if let Some(n) = left_running.filter(|n| *n > 0) {
                    self.error(format!("{} · {n}", self.lang().t(L::Running)))
                }
            }
            Update::Copied { request, text } => {
                if self.copy == Some(request) {
                    self.copy = None;
                    self.clipboard = Some(match self.lang().pick(&text) {
                        std::borrow::Cow::Borrowed(_) => text,
                        std::borrow::Cow::Owned(value) => value.into(),
                    })
                }
            }
            u => {
                let bytes = weight(&u);
                while self.queue.len() >= 4096 || (!self.queue.is_empty() && self.queued_bytes + bytes > 32 << 20) {
                    self.apply_next()
                }
                self.queued_bytes += bytes;
                self.queue.push_back(u)
            }
        }
    }
    pub fn accepts_updates(&self) -> bool {
        self.queue.len() < 4096 && self.queued_bytes < 32 << 20
    }
    fn apply_next(&mut self) {
        if let Some(u) = self.queue.pop_front() {
            self.queued_bytes = self.queued_bytes.saturating_sub(weight(&u));
            self.apply(u)
        }
    }
    pub(super) fn drain(&mut self) {
        let start = Instant::now();
        while !self.queue.is_empty() && start.elapsed() < Duration::from_millis(2) {
            self.apply_next()
        }
    }
    fn apply(&mut self, u: Update) {
        self.refresh_docs |= !matches!(
            &u,
            Update::Git { .. }
                | Update::GitData { .. }
                | Update::Quota(_)
                | Update::QuotaPolling { .. }
                | Update::QuotaCooldown { .. }
                | Update::QuotaChecked { .. }
                | Update::Maintenance { .. }
                | Update::CodexDeprecation { .. }
                | Update::Setup { .. }
                | Update::Host { .. }
                | Update::SessionHits { .. }
                | Update::HistoryHits { .. }
                | Update::PromptSuggestion { .. }
        );
        match u {
            Update::Inventory { request, inventory } => self.maintenance.inventory(request, inventory),
            Update::Installing { request, event } => self.maintenance.progress(request, event),
            Update::Maintenance { request, result } => self.finish_maintenance(request, result),
            Update::NpmDownloaded { request, prefix } => self.npm_downloaded(request, prefix),
            Update::Phone(state) => self.phone = state,
            Update::Exported { request, result } => self.finish_export(request, result),
            Update::Git { root, stats } => {
                if stats.is_some() {
                    self.check_diff_quotes(&root);
                }
                self.navigation.update(root, stats);
            }
            Update::GitData { request, data } => {
                let Some(data) = self.review_targets(request, data).and_then(|data| self.peer_review_base(request, data)) else { return };
                let (data, reason) = match data {
                    Ok(data) => (Some(data), None),
                    Err(message) => (None, Some(message)),
                };
                if self.diff_quote_result(request, data.as_ref()) {
                    return;
                }
                if matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::Diff(_))) {
                    self.diff_result(request, data, reason);
                } else if !self.copy_source(request, data.as_ref(), reason.as_deref()) {
                    self.worktree_result(request, data, reason);
                }
            }
            Update::SignInCode { request, url, code } => self.sign_in.code(request, url, code),
            Update::ProviderAccess { provider, target, access } => self.sign_in.provider_access(provider, target, access),
            Update::LocalModels { request, result } => self.local_result(request, result),
            Update::OpenCodeControl { request, result } => self.server_result(request, result),
            Update::Utility { request, result, .. } => {
                if !self.signed_out(request, &result) {
                    self.utility_result(request, result);
                }
            }
            Update::Fonts { request, families } => self.receive_fonts(request, families),
            Update::FileSuggestions { request, paths, truncated } => self.file_results(request, paths, truncated),
            Update::ChatRoot { session, workspace, root } => {
                if let Some(chat) = self.chats.get_mut(&session).filter(|c| c.pending_workspace == Some(workspace)) {
                    chat.pending_workspace = None;
                    if let Some(root) = root {
                        self.choose(session, Choice::Isolated(workspace, root));
                    } else {
                        self.error(self.lang().t(L::ChatFolderFailed));
                    }
                }
            }
            Update::SuggestedTitle { session, connection, title } => self.apply_title(session, connection, &title),
            Update::PromptSuggestion { session, connection, turn, text } => self.receive_prompt_suggestion(session, connection, turn, text),
            Update::SideReply { session, request, text, done, failed } => {
                if !self.title_reply(session, request, &text, done, failed) {
                    self.side_reply(session, request, text, done, failed)
                }
            }
            Update::RestartChecked(_) => {}
            Update::Loaded(s) => {
                self.settings = s.settings;
                self.settings.sidebar_width = if self.settings.sidebar_width.is_finite() { self.settings.sidebar_width.clamp(220., 420.) } else { Settings::default().sidebar_width };
                self.settings.reading_width = self.settings.reading_width.clamp(680, 1100);
                self.settings.text_scale = if self.settings.text_scale.is_finite() { self.settings.text_scale.clamp(0.8, 1.5) } else { 1. };
                let restore = std::mem::take(&mut self.restore_after_update);
                self.layout = s.layout.unwrap_or_default();
                if !restore && !self.settings.restore_workspace {
                    self.layout = std::mem::take(&mut self.layout).drafts_only();
                }
                self.fresh.clear();
                self.deleting.clear();
                self.placement = sidebar::Placement::loaded(&s.sessions);
                self.chats = s.sessions.into_iter().map(|s| (s.meta.id, Chat::stored(s))).collect();
                for (id, failure) in s.failures {
                    if let Some(chat) = self.chats.get_mut(&id) {
                        chat.status.failure = Some(failure);
                    }
                }
                self.sync_limits(&s.quota, false);
                self.quota = s.quota;
                self.limits_bar = None;
                self.projects = s.projects;
                self.restore_sidebar();
                self.set_targets(s.targets);
                for saved in self.layout.take_drafts() {
                    let id = self.blank(saved.tab, None);
                    if let Some(c) = self.chats.get_mut(&id) {
                        c.meta.project = ProjectId(0);
                        c.meta.workspace = WorkspaceId(0);
                        c.meta.root = TargetPath { target: saved.target, path: "".into() };
                        c.meta.provider = saved.provider;
                        Arc::make_mut(&mut c.meta.history).login = saved.login;
                        c.meta.settings = saved.settings;
                        c.inherited_access = saved.inherited_access;
                        c.inherited_model = saved.inherited_model;
                        c.chosen_model = !saved.inherited_model;
                        c.editor = Editor::from_draft(saved.draft);
                    }
                }
                self.ensure_tabs();
                self.prepare_composer = true;
                self.sidebar_dirty = true;
            }
            Update::Forked { parent, revision, created, background, prompt } => self.forked(parent, revision, created, background, prompt),
            Update::ClearResult { session, revision, released } => self.finish_clear(session, revision, released),
            Update::DeleteResult { session, deleted } => self.deletion_result(session, deleted),
            Update::QueueEditStarted { session, item } => {
                if let Some(c) = self.chat_for_update(session) {
                    let generation = c.outbox.start(&item);
                    if self.current() == Some(session) && self.popup.is_none() {
                        self.focus_field(Field::Queue(session, generation));
                    }
                }
            }
            Update::QueueEditFinished { session, message, success } => {
                let idle = self.focus == Region::Composer && self.focused.is_none() && self.current() == Some(session);
                let mut resumed = None;
                if let Some(c) = self.chat_for_update(session) {
                    resumed = c.edit_to_resume(&message).filter(|_| !success && idle);
                    if c.outbox.finish(&message, success) && matches!(self.focused, Some(Action::Field(Field::Queue(id,_)) | Action::QueueFinish(id,..)) if id == session) {
                        self.focused = None;
                    }
                }
                if let Some(generation) = resumed {
                    self.focused = Some(Action::Field(Field::Queue(session, generation)));
                }
            }
            Update::QueueRemoved { session, item, index, origin } => {
                if let Some(c) = self.chat_for_update(session) {
                    c.left_queue(&item.message);
                    c.outbox.removed(item, index, origin);
                }
            }
            Update::Queue { session, state } => {
                if let Some(c) = self.chat_for_update(session) {
                    c.started |= !state.items.is_empty();
                    if !state.items.is_empty() || state.busy {
                        c.prompt_suggestion = None;
                    }
                    if let Some(stream) = c.streams.get_mut(&Scope::Foreground) {
                        stream.view.flights.retain(|f| !f.queued || state.items.iter().any(|next| next.message == f.message));
                    }
                    c.outbox.update(state);
                }
            }
            Update::ImportListing { request, listing } => self.import_listing(request, listing),
            Update::DiscoveredHistory { request, groups, cut } => self.discovered_history(request, groups, cut),
            Update::DraftSkills { session, found } => self.skills.found(session, found),
            Update::ProjectSkills(found) => {
                self.settings.remember_skills(found);
                self.save_settings();
            }
            Update::Compared { request, result } => self.compared(request, result),
            Update::TurnDetails { request, preview } => self.turn_details(request, preview),
            Update::Statistics { request, report } => self.receive_stats(request, report),
            Update::TurnUsage { request, usage } => self.turn_usage(request, usage),
            Update::TurnGit { request, git } => self.turn_git_result(request, git),
            Update::ImportFailed { request, message } => self.import_failed(request, message),
            Update::Imported { request, session, warnings } => {
                let added = session.as_ref().map(|s| s.meta.id);
                if let Some(session) = session {
                    self.discovered.remove(&session.meta);
                    self.chats.insert(session.meta.id, Chat::stored(*session));
                    self.sidebar_dirty = true;
                }
                self.imported(request, added, warnings);
            }
            Update::ApprovalNotSent { session, id } => {
                if let Some(c) = self.chat_for_update(session) {
                    c.questions.not_sent(id);
                    c.streams.values_mut().for_each(|s| s.view.approval_not_sent(id));
                    if c.status.connection == Some(id.connection) {
                        c.answered.remove(&id);
                        if let Some(p) = c.status.approvals.iter_mut().find(|p| p.request.id == id) {
                            p.answered = false;
                        }
                        self.sidebar_dirty = true;
                    }
                }
            }
            Update::SubmissionResult { session, message, stored } => {
                let hidden = self.deleting.contains_key(&session);
                if let Some(c) = self.chat_for_update(session) {
                    c.submission_result(message.clone(), stored);
                    if !stored && !hidden {
                        c.work_result = Some(syntra_core::records::WorkResult::Failed);
                        c.notice.fail();
                        self.delivery_failure(session, message);
                        self.sidebar_dirty = true;
                        if self.settings.notifications.errors {
                            self.attention.notify();
                        }
                    }
                }
            }
            Update::Taken { session, draft } => {
                if let Some(c) = self.chat_for_update(session) {
                    c.take_draft(draft);
                }
            }
            Update::Session(b) => {
                if self.stats.open && b.changes.iter().any(|change| matches!(change, Change::Turn(_) | Change::TurnUsage { .. })) {
                    self.stats.refresh = Some(Instant::now() + Duration::from_secs(1));
                }
                let id = b.session;
                if let Some(previous) = self.chats.get_mut(&id).and_then(|c| c.clearing.as_mut()) {
                    previous.publish(b, Notifications::default(), None);
                    return;
                }
                if let Some(pending) = self.deleting.get_mut(&id) {
                    pending.chat.publish(b, self.settings.notifications, self.navigation.stats.get(&pending.chat.meta.root));
                    return;
                }
                if self.chats.get(&id).is_some_and(|c| b.through <= c.waiting.back().map_or(c.revision, |last| last.through)) {
                    return;
                }
                self.opencode_metrics(&b);
                self.desktop_events(&b);
                if let Some(p) = self.popup.as_mut().filter(|p| matches!(p.kind,Panel::Workers(s,_) if id==s) || matches!(p.kind, Panel::AllWorkers { .. })) {
                    for change in b.changes.iter() {
                        p.workers_changed |= match change {
                            Change::Workers(_) => true,
                            Change::Status(next) => {
                                matches!(p.kind, Panel::AllWorkers { .. })
                                    || self.chats.get(&id).is_some_and(|c| {
                                        let old = &c.status;
                                        old.connection != next.connection || old.approvals != next.approvals || old.ready.as_ref().map(|r| r.capabilities.stop_worker) != next.ready.as_ref().map(|r| r.capabilities.stop_worker)
                                    })
                            }
                            Change::Block { stream, patch: Patch::Put { block, .. } } => p.worker_list.invalidate(stream, block),
                            _ => false,
                        };
                    }
                }
                if let Some(c) = self.chats.get_mut(&id) {
                    let before = c.notice;
                    let finished = c.status.finished_turns;
                    let activity = c.work_activity();
                    let group = c.work_group();
                    let notify = if c.streams.values().any(|s| s.loading) {
                        c.weight += b.weight();
                        c.waiting.push_back(b);
                        if c.weight > 16 << 20 || c.waiting.len() > 2048 {
                            c.hide(&mut self.effects);
                            c.show(&mut self.effects)
                        }
                        before != c.notice
                            && match c.notice.mark() {
                                Some(attention::Mark::Answer) => self.settings.notifications.approvals,
                                Some(attention::Mark::Failed) => self.settings.notifications.errors,
                                Some(attention::Mark::Finished) => self.settings.notifications.replies,
                                None => false,
                            }
                    } else {
                        c.publish(b, self.settings.notifications, self.navigation.stats.get(&c.meta.root))
                    };
                    self.sidebar_dirty |= finished != c.status.finished_turns || before.mark() != c.notice.mark() || activity != c.work_activity() || group != c.work_group();
                    if c.status.finished_turns > finished && !self.request_title(id) {
                        self.prepare_prompt_suggestion(id);
                    }
                    if notify {
                        self.attention.notify();
                    }
                }
                self.advance_claude_queue(id);
            }
            Update::ReviewCreated { parent, connection, request, meta } => self.review_created(parent, connection, request, *meta),
            Update::CommandResult { session, connection, request, rows } => {
                if let Some(chat) = self.chats.get_mut(&session).filter(|c| c.changing_mode.is_some_and(|(conn, token, _)| conn == connection && token == request)) {
                    if let Some((_, _, mode)) = chat.changing_mode.take() {
                        let grant = chat.grant_after_ack.take();
                        if chat.status.connection != Some(connection) || rows.is_none() {
                            self.error(if self.lang().0 {
                                "Claude Code не подтвердил смену режима. Проверьте ограничения и текущий режим."
                            } else {
                                "Claude Code did not confirm the permission change. Check restrictions and the current mode."
                            });
                        } else {
                            chat.inherited_access = false;
                            let mut settings = chat.meta.settings.clone();
                            settings.permissions = mode;
                            let answer = grant.and_then(|(id, turn)| chat.grant_option(id, &turn).map(|option| (id, option)));
                            self.edit_meta(session, SessionEdit::Settings(settings));
                            if let Some((id, option)) = answer {
                                self.route(Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ResolveApproval { id, option, answers: Answers::default(), note: None } }));
                            }
                        }
                    }
                    return;
                }
                if self.chats.get(&session).is_some_and(|c| c.meta.provider == ProviderKind::Claude) {
                    self.remote_result(session, connection, request, rows.is_some());
                } else {
                    self.codex_result(session, connection, request, rows);
                }
            }
            Update::ProviderCommands { session, connection, revision, names, help } => {
                if let Some(chat) = self.chats.get_mut(&session).filter(|chat| chat.commands.as_ref().is_none_or(|(active, _)| (connection, revision) >= (*active, chat.command_revision))) {
                    chat.command_revision = revision;
                    chat.commands = Some((connection, names));
                    chat.command_help = help;
                }
            }
            Update::TuningRejected { session, connection, requested, accepted } => {
                let Some(chat) = self.chats.get(&session).filter(|c| c.status.connection == Some(connection)) else { return };
                let current = chat.next_settings(models::chat_catalogue(&self.setup, chat));
                if current.permissions == requested.permissions && requested.permissions != accepted.permissions {
                    let mut restore = chat.meta.settings.clone();
                    restore.permissions = accepted.permissions;
                    self.edit_meta(session, SessionEdit::Settings(restore));
                    self.error(if self.lang().0 { "Провайдер отклонил разрешения. Восстановлен предыдущий режим." } else { "The provider rejected the permission change. The previous mode was restored." });
                    return;
                }
                if current.model == requested.model && current.effort == requested.effort && current.fast == requested.fast && accepted.model == requested.model {
                    let mut restore = chat.meta.settings.clone();
                    restore.effort = accepted.effort;
                    restore.fast = accepted.fast;
                    if restore != chat.meta.settings {
                        self.edit_meta(session, SessionEdit::Settings(restore));
                        self.error(if self.lang().0 { "Провайдер отклонил настройки. Восстановлены прежние усилие и Fast." } else { "Provider rejected settings. Previous effort and Fast restored." });
                    }
                }
            }
            Update::SettingsSaved { session, settled, success } => {
                if let Some(chat) = self.chat_for_update(session) {
                    chat.saving_settings = chat.saving_settings.saturating_sub(1);
                    if let Some(settings) = settled.filter(|_| chat.saving_settings == 0) {
                        chat.save_failed = !success;
                        if let Some((revision, window)) = chat.outbox.saving_window.take() {
                            if success && window == settings.resume_window && revision == chat.editor.draft.revision {
                                chat.editor.select_all();
                                chat.editor.insert("", false);
                            }
                        }
                        if !success {
                            chat.meta.settings = settings;
                        }
                    }
                }
            }
            Update::HistoryFailed(id) => {
                if let Some(c) = self.chat_for_update(id) {
                    c.opened = false;
                    c.history_failed = true;
                }
                self.previous = None;
            }
            Update::HistoryReloaded { stored, failure, .. } => {
                let id = stored.meta.id;
                let visible = self.visible_session_ids().any(|s| s == id);
                if let Some(c) = self.chats.get_mut(&id) {
                    let mut reset = Chat::stored(*stored);
                    reset.status.failure = failure;
                    reset.opened = true;
                    std::mem::swap(&mut reset.editor, &mut c.editor);
                    reset.attaching = c.attaching;
                    if reset.meta.settings == c.meta.settings {
                        reset.inherited_model = c.inherited_model;
                        reset.chosen_model = c.chosen_model;
                    }
                    *c = reset;
                    if visible {
                        c.show(&mut self.effects);
                    }
                    self.sidebar_dirty = true;
                    self.refresh_docs = true;
                    self.previous = None;
                }
            }
            Update::SessionMeta(meta) => {
                if let Some(c) = self.chat_for_update(meta.id) {
                    let c = match c.clearing {
                        Some(ref mut old) => old.as_mut(),
                        None => c,
                    };
                    if c.started && (c.meta.root != meta.root || c.meta.provider != meta.provider || c.meta.workspace != meta.workspace || c.meta.project != meta.project) {
                        self.error(self.lang().t(L::Locked));
                        return;
                    }
                    c.started |= meta.external_id.is_some();
                    if meta.external_id.is_some() {
                        c.meta.history = meta.history;
                        c.meta.external_id = meta.external_id;
                        c.meta.facts = meta.facts;
                    }
                    c.persisted = true;
                }
                self.sidebar_dirty = true
            }
            Update::Index { session, stream, through, metas } => {
                if let Some(c) = self.chats.get_mut(&session) {
                    workers::trace(c, "index", &stream, through);
                    if let Some(s) = c.streams.get_mut(&stream).filter(|s| s.loading) {
                        if through < c.revision {
                            self.effects.push(Effect::LoadIndex { session, stream });
                            return;
                        }
                        s.loading = false;
                        s.through = through;
                        if stream == Scope::Foreground {
                            c.blocks = metas.len() as u32;
                            c.started |= c.blocks != 0;
                        }
                        s.document = Document::new(metas);
                        if let Some((_, connection, turn, text)) = c.held_prompt.take().filter(|(rev, ..)| c.editor.draft.revision == *rev) {
                            let update = Update::PromptSuggestion { session, connection, turn, text };
                            self.queued_bytes += weight(&update);
                            self.queue.push_front(update);
                        }
                        let held = std::mem::take(&mut c.waiting);
                        c.weight = 0;
                        for b in held.into_iter().rev() {
                            let update = Update::Session(b);
                            self.queued_bytes += weight(&update);
                            self.queue.push_front(update)
                        }
                    }
                }
            }
            Update::BlocksFailed { session, stream, requested } => {
                if let Some(s) = self.chats.get_mut(&session).and_then(|c| c.streams.get_mut(&stream)) {
                    s.view.blocks_failed(requested);
                }
            }
            Update::LeafFailed { session, stream, block, leaf, from } => {
                if let Some(s) = self.chats.get_mut(&session).and_then(|c| c.streams.get_mut(&stream)) {
                    s.view.leaf_failed(block, leaf, from);
                }
                if let Some(viewer) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
                    viewer.range_failed(session, &stream, block, leaf, from);
                }
            }
            Update::Blocks { session, stream, requested, blocks } => {
                if let Some(s) = self.chats.get_mut(&session).and_then(|c| c.streams.get_mut(&stream)).filter(|s| !s.loading) {
                    s.view.loaded(requested.clone());
                    let ids: Vec<_> = blocks.iter().map(|b| b.id).collect();
                    if let Some(p) = self.popup.as_mut().filter(|p| matches!(p.kind, Panel::Workers(owner,_) if owner==session)) {
                        for block in blocks.iter() {
                            p.workers_changed |= p.worker_list.invalidate(&stream, block);
                        }
                    }
                    let current = s.document.supply(blocks);
                    for id in ids {
                        s.view.sync(Applied::Changed(id), &s.document)
                    }
                    if stream == Scope::Foreground {
                        if current {
                            self.loaded_prompt(session, &requested);
                        } else if self.resend.awaits(session, &requested) {
                            if let Some(blocks) = s.document.missing(requested) {
                                self.effects.push(Effect::LoadBlocks { session, stream, blocks });
                            }
                        }
                    }
                }
            }
            Update::SessionHits { session, query, blocks, .. } => {
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Find(session) && p.editor.draft.text == query) {
                    self.found.clear();
                    self.found.extend(blocks.into_iter().take(500))
                }
            }
            Update::HistoryHits { query, hits, .. } => {
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Palette && p.editor.draft.text == query) {
                    self.history.extend(hits.into_iter().take(200usize.saturating_sub(self.history.len())))
                }
            }
            Update::PlacementFailed(project) => self.end_placement(project),
            Update::ChatPlaced(placement) => self.chat_placed(placement),
            Update::ProjectOrderSaved { order, success } => self.projects_saved(order, success),
            Update::ProjectDeleted(project) => {
                self.projects.retain(|p| p.id != project);
                self.prune_discovered();
                let before = self.settings.project_models.len();
                self.settings.project_models.retain(|rule| rule.project != project);
                if self.settings.project_models.len() != before {
                    self.save_settings();
                }
                self.clear_icon(project);
                self.icon_info.remove(&project);
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::ProjectIcons(project)) {
                    self.popup = None;
                }
                self.sidebar_dirty = true;
            }
            Update::HistoryBackups(copies) => self.history_backups = copies,
            Update::IconSaved { project, revision, has_icon } => {
                if let Some(known) = self.projects.iter_mut().find(|p| p.id == project && p.icon_revision <= revision) {
                    known.icon_revision = revision;
                    known.has_icon = has_icon;
                    self.sidebar_dirty = true;
                }
            }
            Update::Project(project) => {
                self.projects.retain(|p| p.id != project.id);
                self.projects.push(project);
                self.prune_discovered();
                self.sidebar_dirty = true;
            }
            Update::WorkspaceAdded { project, workspace } => {
                let root = self.projects.iter().find(|p| p.id == project).and_then(|p| p.workspaces.iter().find(|w| w.id == workspace)).map(|w| &w.root);
                let pending = self.folders.iter().position(|f| f.project.is_none_or(|p| p == project) && root == Some(&f.root));
                if let Some(PendingFolder { project: parent, session, .. }) = pending.and_then(|i| self.folders.remove(i)) {
                    if let Some(id) = session.filter(|id| self.chats.get(id).is_some_and(|c| !c.started || c.detached_copy())) {
                        let tab = self.layout.session_tab(id);
                        self.choose(id, Choice::Workspace(project, workspace));
                        if let Some(moved) = tab.and_then(|tab| self.session(tab)).filter(|moved| *moved != id) {
                            self.copy_moved(id, moved);
                        }
                    } else if parent.is_none() && session.is_none() {
                        self.new_in(project, workspace);
                    }
                }
            }
            Update::RestoredIcons(icons) => {
                for (id, key, icon) in icons {
                    if self.icons.get(&id).map(|icon| icon.key) != Some(key) {
                        continue;
                    }
                    self.install_icon(id, icon);
                }
            }
            Update::ProjectIcon { project, icon } => self.install_icon(project, icon),
            Update::IconChoices { project, choices } => self.icon_choices(project, choices),
            Update::IconSource { project, info } => {
                if let Some(info) = info {
                    self.icon_info.insert(project, info);
                } else {
                    self.icon_info.remove(&project);
                }
            }
            Update::Host { target, status } => {
                if !matches!(status, HostStatus::Ready(_)) {
                    self.maintenance.invalidate_target(&target, &mut self.effects);
                    self.sign_in.invalidate_opencode(&target);
                }
                self.schedule_provider_checks();
                if !target.is_local() && matches!(status, HostStatus::Ready(_)) && self.current().and_then(|id| self.chats.get(&id)).is_some_and(|c| c.meta.root.target == target) {
                    self.prepare_composer = true;
                }
                if matches!(status, HostStatus::Lost { .. }) {
                    self.installation.retain(|(_, t), _| t != &target);
                }
                self.availability.host_changed(&target, &status, &self.settings.logins);
                self.hosts.insert(target, status);
                self.prune_discovered();
            }
            Update::Targets(t) => {
                self.set_targets(t);
                self.schedule_provider_checks();
                self.prune_discovered();
                self.finish_discovery();
            }
            Update::Authentication { request, result } => self.sign_in.finish(request, result),
            Update::AccountRequired { scope, required } => self.sign_in.requirement(scope, required),
            Update::CodexDeprecation { scope, summary, detail } => self.maintenance.deprecation(scope, summary, detail),
            Update::AntigravityHealth { scope, health } => self.sign_in.antigravity(scope, health),
            Update::OpenCodeAgents { scope, agents } => {
                if scope.provider.is_opencode() && self.settings.enabled(scope.provider) {
                    self.sign_in.opencode_agents(scope, agents);
                }
            }
            Update::QwenInventory { scope, inventory } => {
                if scope.provider == ProviderKind::Qwen && self.settings.enabled(scope.provider) && self.targets.contains(&scope.target) {
                    self.sign_in.qwen_inventory(scope, inventory);
                }
            }
            Update::OpenCodeInventory { scope, tools, skills, mcp } => {
                if scope.provider.is_opencode() && self.settings.enabled(scope.provider) && self.targets.contains(&scope.target) {
                    self.sign_in.opencode_inventory(scope, tools, skills, mcp);
                }
            }
            Update::AuthMethods { scope, executable, methods } => self.sign_in.methods(scope, executable, methods),
            Update::Setup { provider, .. } if !self.settings.enabled(provider) => {}
            Update::Setup { login, provider, target, setup } => {
                self.sign_in.observe(&QuotaScope { provider, target: target.clone(), login }, &setup);
                if login.is_none() && !matches!(setup, ProviderSetup::Checking) {
                    self.maintenance.observed(provider, &target, &setup);
                    self.schedule_provider_checks();
                    self.installation.remove(&(provider, target.clone()));
                }
                let online = !matches!(self.hosts.get(&target), Some(HostStatus::Lost { .. } | HostStatus::Idle));
                if online && matches!(setup, ProviderSetup::Ready { .. } | ProviderSetup::SignedOut { .. }) {
                    self.clear_repair(provider, &target);
                }
                if online {
                    self.availability.setup_changed(&target, provider, login);
                }
                if let ProviderSetup::Ready { models, .. } = &setup {
                    for chat in self.chats.values_mut().filter(|c| c.meta.provider == provider && c.meta.root.target == target && c.meta.history.login == login) {
                        if !online && !chat.started {
                            continue;
                        }
                        let settings = &mut chat.meta.settings;
                        let changed = if settings.awaiting_catalog {
                            !chat.started && settings.resolve_model(provider, models)
                        } else if !chat.started && chat.inherited_model && settings.pin_opencode_default(provider, models) {
                            true
                        } else if let Some(resolved) = settings.model.as_deref().filter(|id| *id != "default").and_then(|id| models::selection(models, Some(id))).filter(|m| Some(&m.id) != settings.model.as_ref()) {
                            settings.model = Some(resolved.id.clone());
                            true
                        } else {
                            false
                        };
                        if changed && chat.persisted {
                            chat.saving_settings += 1;
                            self.effects.push(Effect::EditSession { session: chat.meta.id, edit: SessionEdit::Settings(chat.meta.settings.clone()) });
                        }
                    }
                }
                if self.popup.as_ref().is_some_and(|p| matches!(p.kind,Panel::Select(id,Selector::Effort) if self.chats.get(&id).is_some_and(|c|c.meta.provider==provider && c.meta.root.target==target)))
                    && self.setup.get(&(provider, target.clone(), login)) != Some(&setup)
                {
                    self.effort_motion.cancel();
                }
                self.setup.insert((provider, target, login), setup);
                self.prune_reminders();
                self.reload_provider_choices(provider);
            }
            Update::Quota(q) => {
                self.availability.accounts_changed(&self.quota, &q);
                self.sync_limits(&q, true);
                self.replace_quota(q);
            }
            Update::QuotaCooldown { scope, until } => {
                if self.settings.enabled(scope.provider) && matches!(self.checks.get(&scope), Some(quota::Check::Failed)) {
                    self.checks.insert(scope, quota::Check::Cooldown(until));
                }
            }
            Update::QuotaPolling { scope, request } => {
                if self.settings.enabled(scope.provider) && !matches!(self.checks.get(&scope), Some(quota::Check::Pending(..))) {
                    self.checks.insert(scope, quota::Check::Pending(request, Instant::now()));
                }
            }
            Update::AttachmentsChecked { request, available } => self.checked_prompt(request, available),
            Update::QuotaChecked { request, success } => self.usage_checked(request, success),
            Update::GalleryIndex { request, entries } => self.gallery.index(request, entries, &mut self.effects),
            Update::GalleryPage { request, pictures } => self.gallery.page(request, pictures, &mut self.effects),
            Update::ImageStored { session, key, error } => {
                let texture = crate::transcript::pictures::stored_key(session, &key);
                if let Some(chat) = self.chats.get_mut(&session) {
                    for stream in chat.streams.values_mut() {
                        stream.view.image_changed(texture);
                    }
                }
                if let Some(reason) = error {
                    if let Some(info) = self.image_info.iter_mut().find(|i| i.key == texture && i.error.is_some()) {
                        info.error = Some(reason);
                    }
                } else {
                    self.image_info.retain(|i| i.key != texture || i.error.is_none());
                    self.gallery.stored(session, &key, &mut self.effects);
                }
            }
            Update::Image { key, image } if self.gallery.owns(key) => self.gallery.receive(key, image),
            Update::FileImage { key, file, image } => {
                if file.path == file.base && file.max_side == 480 {
                    self.attachment_preview.record(key, file.bytes as usize);
                }
                self.apply_image(key, Ok(image));
                self.image_files.insert(key, file);
            }
            Update::AttachmentPreview { key, bytes, image } => {
                self.attachment_preview.record(key, bytes);
                self.apply_image(key, image);
            }
            Update::Image { key, image } => self.apply_image(key, image),
            Update::Link { request, link } => self.resolved_link(request, link),
            Update::Preview { key, preview } => {
                if let Some(viewer) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
                    viewer.loaded(key, preview);
                }
            }
            Update::Attached { session, attachments } => {
                for file in attachments.iter().filter(|file| file.image) {
                    self.thumbnails.remove(&file.source);
                }
                if let Some(c) = self.chat_for_update(session) {
                    c.attaching = c.attaching.saturating_sub(1);
                    if attachments.is_empty() {
                        return;
                    }
                    if attachments.iter().any(|a| a.source.target != c.meta.root.target) {
                        self.error(self.lang().t(L::WrongTarget));
                        return;
                    }
                    if c.editor.draft.attachments.len() + attachments.len() > 64 {
                        self.error(self.lang().t(L::TooMany));
                        return;
                    }
                    c.editor.draft.attachments.extend(attachments);
                    c.editor.changed()
                }
            }
            Update::Failure { session, message } => {
                syntra_gfx::diagnostics::warn(if session.is_some() { "session_failure" } else { "workspace_failure" });
                if let Some(c) = session.and_then(|id| self.chats.get_mut(&id)) {
                    c.interrupt = None;
                    if c.streams.values().any(|s| s.loading) {
                        c.hide(&mut self.effects)
                    }
                } else if session.is_none() {
                    self.installer_site_failed();
                }
                self.session_error(session, message)
            }
            Update::Leaf { session, stream, block, leaf, revision, from, text, total } => {
                let page = doc::LeafPage { block, leaf, revision, from, text, total };
                if let Some(viewer) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
                    viewer.receive_range(session, &stream, &page);
                }
                if let Some(s) = self.chats.get_mut(&session).and_then(|c| c.streams.get_mut(&stream)) {
                    s.leaves.push(page);
                    while s.leaves.len() > 64 || s.leaves.iter().map(|p| p.text.len()).sum::<usize>() > 4 << 20 {
                        s.leaves.remove(0);
                    }
                }
            }
            Update::Copied { .. } | Update::ShutdownComplete { .. } => {}
        }
    }
    fn set_targets(&mut self, mut t: Vec<Target>) {
        if !t.contains(&Target::Local) {
            t.insert(0, Target::Local)
        }
        self.availability.targets_changed(&t);
        for removed in self.targets.iter().filter(|target| !t.contains(target)) {
            self.maintenance.invalidate_target(removed, &mut self.effects);
            self.sign_in.invalidate_opencode(removed);
        }
        self.targets = t
    }
    pub(super) fn ensure_tabs(&mut self) {
        self.previous = None;
        self.switch_tabs(None)
    }
    pub(super) fn switch_tabs(&mut self, previous: Option<SessionId>) {
        self.zoomed = self.zoomed.filter(|&id| self.layout.focused() == id && self.layout.focus_history().len() > 1);
        if self.active().is_none() {
            let _ = self.layout.open_tab(self.layout.focused(), 0);
        }
        let mut visible = HashSet::new();
        for id in self.layout.focus_history().to_vec() {
            if let Some(tab) = self.layout.pane(id).ok().and_then(|p| p.active) {
                if self.session(tab).is_some_and(|s| !self.chats.contains_key(&s)) {
                    let _ = self.layout.set_session(tab, None);
                }
                let session = self.session(tab).unwrap_or_else(|| self.blank(tab, previous));
                visible.insert(session);
            }
        }
        self.fresh.retain(|tab, _| self.layout.tab(*tab).is_ok() || self.layout.closed().iter().any(|e| e.tab.id == *tab));
        if let Some((id, revision, document)) = self.previous.take() {
            if let Some(c) = self.chats.get_mut(&id).filter(|c| visible.contains(&id) && c.scope == Scope::Foreground && c.revision == revision && c.streams.is_empty()) {
                let mut stream = Stream::new(id, c.saved.clone(), false);
                stream.through = revision;
                stream.document = document;
                c.streams.insert(Scope::Foreground, stream);
            }
        }
        let mut completed = Vec::new();
        self.chats.retain(|id, c| {
            if visible.contains(id) {
                c.show(&mut self.effects)
            } else if !c.streams.is_empty() {
                if previous == Some(*id) && !c.history_failed && c.clearing.is_none() && c.scope == Scope::Foreground && c.waiting.is_empty() && c.persisted {
                    if let Some(s) = c.streams.get_mut(&Scope::Foreground).filter(|s| !s.loading && s.document.len() <= 32768 && s.document.loaded_bytes() <= 2 << 20) {
                        self.previous = Some((*id, c.revision, std::mem::take(&mut s.document)));
                    }
                }
                self.sidebar_dirty |= !c.waiting.is_empty();
                let finished = c.status.finished_turns;
                c.hide(&mut self.effects);
                if c.status.finished_turns > finished {
                    completed.push(*id);
                }
            }
            c.persisted || self.fresh.values().any(|v| v == id)
        });
        for id in completed {
            self.request_title(id);
        }
        self.waiting_attachments.retain(|(id, _)| self.chats.contains_key(id));
        self.rails.retain(|p, _| self.layout.pane(*p).is_ok())
    }
    pub(super) fn blank(&mut self, tab: TabId, previous: Option<SessionId>) -> SessionId {
        let id = SessionId::fresh();
        let current = previous
            .and_then(|id| self.chats.get(&id))
            .and_then(|chat| {
                let p = self.projects.iter().find(|p| p.id == chat.meta.project && !p.archived)?;
                let w = p.workspaces.iter().find(|w| w.id == chat.meta.workspace)?;
                Some((p, w))
            })
            .or_else(|| {
                if previous.and_then(|id| self.chats.get(&id)).is_some_and(|c| c.meta.projectless() || c.persisted) {
                    return None;
                }
                self.projects.iter().filter(|p| !p.archived).find_map(|p| p.workspaces.first().map(|w| (p, w)))
            });
        let provider = self.settings.preferred_provider().unwrap_or(self.settings.preferred);
        let mut meta = SessionMeta {
            history: Default::default(),
            id,
            project: current.map_or(ProjectId(0), |v| v.0.id),
            workspace: current.map_or(WorkspaceId(0), |v| v.1.id),
            root: current.map_or_else(|| TargetPath { target: Target::Local, path: "".into() }, |v| v.1.root.clone()),
            provider,
            settings: ProviderSettings::default(),
            external_id: None,
            facts: None,
            title: String::new(),
            titled_by_user: false,
            pinned: false,
            archived: false,
            created_ms: now_ms(),
            active_ms: now_ms(),
        };
        Arc::make_mut(&mut meta.history).login = self.settings.default_login(provider, &meta.root.target);
        meta.settings = self.settings.for_project(&meta, models::catalogue(&self.setup, &meta));
        let mut c = Chat::stored(StoredSession { meta, revision: 0, blocks: 0, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() });
        c.persisted = false;
        c.inherited_access = true;
        c.inherited_model = true;
        self.chats.insert(id, c);
        self.fresh.insert(tab, id);
        id
    }
    pub(super) fn persist(&mut self, id: SessionId) -> bool {
        let Some(c) = self.chats.get_mut(&id) else { return false };
        if c.meta.root.path.is_empty() {
            self.error(self.lang().t(L::Choose));
            return false;
        }
        if c.persisted {
            return true;
        }
        let Some(tab) = self.fresh.iter().find_map(|(tab, s)| (*s == id).then_some(*tab)) else { return false };
        if self.layout.set_session(tab, Some(id)).is_err() {
            return false;
        }
        self.fresh.remove(&tab);
        c.persisted = true;
        c.opened = true;
        self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::New { wanted: native() } });
        if !c.editor.draft.text.is_empty() || !c.editor.draft.attachments.is_empty() {
            self.effects.push(c.save_draft());
            c.editor.due = None;
        }
        self.sidebar_dirty = true;
        if self.current() == Some(id) {
            self.remember_opened();
        }
        self.save_layout();
        true
    }
    pub(super) fn save_layout(&mut self) {
        self.effects.retain(|e| !matches!(e, Effect::SaveLayout(_)));
        let mut layout = self.layout.clone();
        let mut drafts: Vec<_> = self
            .fresh
            .iter()
            .filter_map(|(&tab, id)| {
                let c = self.chats.get(id)?;
                let draft = &c.editor.draft;
                if c.persisted || !c.meta.root.path.is_empty() || (draft.text.is_empty() && draft.attachments.is_empty()) {
                    return None;
                }
                Some(syntra_core::layout::TabDraft {
                    login: c.meta.history.login,
                    tab,
                    provider: c.meta.provider,
                    target: c.meta.root.target.clone(),
                    settings: c.meta.settings.clone(),
                    inherited_access: c.inherited_access,
                    inherited_model: c.inherited_model,
                    draft: draft.clone(),
                })
            })
            .collect();
        drafts.sort_unstable_by_key(|d| d.tab.0);
        layout.set_drafts(drafts);
        self.effects.push(Effect::SaveLayout(layout))
    }
    pub(super) fn save_due(&mut self, now: Instant, force: bool) -> Option<Duration> {
        let mut next = None;
        if let Some(Popup { kind: Panel::Find(session), editor, .. }) = &mut self.popup {
            if let Some(at) = editor.due {
                if now >= at {
                    editor.due = None;
                    self.effects.push(Effect::FindInSession { session: *session, query: editor.draft.text.clone() });
                } else {
                    next = Some(at - now);
                }
            }
        }
        let mut due = vec![];
        for (&id, c) in &mut self.chats {
            if let Some(delay) = c.outbox.save_due(id, &c.meta.settings, now, force, &mut self.effects) {
                next = Some(next.map_or(delay, |n: Duration| n.min(delay)));
            }
            if let Some(t) = c.editor.due {
                if force || t <= now {
                    due.push(id);
                    c.editor.due = None
                } else {
                    let d = t - now;
                    next = Some(next.map_or(d, |n: Duration| n.min(d)))
                }
            }
            if !c.streams.is_empty() || c.view_metadata_changed() {
                c.save_view(&mut self.effects)
            }
        }
        let mut changed = false;
        for id in due {
            if self.chats[&id].meta.root.path.is_empty() && !self.chats[&id].persisted {
                changed = true;
            } else if self.chats[&id].persisted {
                self.effects.push(self.chats[&id].save_draft())
            } else {
                self.persist(id);
            }
        }
        if changed {
            self.save_layout();
        }
        next
    }
    pub(super) fn budget(&mut self) {
        let mut total = self.chats.values().flat_map(|c| c.clearing.iter().flat_map(|old| old.streams.values()).chain(c.streams.values())).map(|s| s.document.loaded_bytes()).sum::<usize>();
        if self.previous.as_ref().is_some_and(|(_, _, doc)| total + doc.loaded_bytes() > BODY_LIMIT) {
            self.previous = None;
        }
        for s in self.chats.values_mut().flat_map(|c| c.clearing.iter_mut().flat_map(|old| old.streams.values_mut()).chain(c.streams.values_mut())) {
            if total <= BODY_LIMIT {
                break;
            }
            let before = s.document.loaded_bytes();
            s.document.shed(before.saturating_sub(total - BODY_LIMIT), s.visible.clone());
            total -= before - s.document.loaded_bytes()
        }
    }
}

fn attachments_weight(files: &[Attachment]) -> usize {
    files.iter().map(|f| size_of::<Attachment>() + f.source.path.len() + f.media_type.capacity()).sum()
}

fn draft_weight(draft: &Draft) -> usize {
    draft.text.capacity() + attachments_weight(&draft.attachments) + draft.queued_edit.as_ref().map_or(0, |e| e.text.len()) + draft.queued.iter().map(|item| draft_weight(&item.draft)).sum::<usize>()
}

fn settings_weight(settings: &ProviderSettings) -> usize {
    settings.model.as_ref().map_or(0, String::capacity) + settings.effort.as_ref().map_or(0, String::capacity)
}

fn source_weight(source: &HistorySource) -> usize {
    source.session.as_str().len() + source.directory.capacity() + source.agent.as_ref().map_or(0, String::capacity)
}

fn meta_weight(meta: &SessionMeta) -> usize {
    meta.title.capacity() + meta.root.path.len() + settings_weight(&meta.settings) + meta.external_id.as_ref().map_or(0, |id| id.as_str().len()) + meta.history.source.as_ref().map_or(0, source_weight)
}

fn questions_weight(stack: &QuestionStack) -> usize {
    let texts = |q: &Question| q.id.capacity() + q.header.capacity() + q.text.capacity() + q.choices.iter().map(|c| c.label.capacity() + c.description.capacity() + 48).sum::<usize>();
    let groups = stack.groups.iter().map(|g| size_of::<QuestionGroup>() + g.items.iter().map(|q| size_of::<Question>() + texts(q)).sum::<usize>() + g.replies.iter().map(|r| size_of::<QuestionInput>() + r.text.capacity()).sum::<usize>());
    size_of::<QuestionStack>() + groups.sum::<usize>() + (stack.dismissed.len() + stack.closed.len()) * 32
}

fn stored_weight(session: &StoredSession) -> usize {
    let workers = session.workers.all().iter().map(|w| size_of::<Worker>() + w.title.capacity() + [&w.role, &w.summary, &w.output_path].into_iter().flatten().map(String::capacity).sum::<usize>());
    size_of::<StoredSession>()
        + meta_weight(&session.meta)
        + draft_weight(&session.draft)
        + workers.sum::<usize>()
        + session.view.expanded.capacity() * size_of::<Expanded>()
        + session.view.bookmarks.len() * size_of::<(Option<NativeId>, BlockId)>()
        + session.view.questions.as_deref().map_or(0, questions_weight)
}

fn project_weight(project: &Project) -> usize {
    size_of::<Project>() + project.name.capacity() + project.workspaces.iter().map(|w| size_of::<Workspace>() + w.root.path.len()).sum::<usize>()
}

fn preview_weight(row: &syntra_core::history::Preview) -> usize {
    size_of_val(row)
        + row.file.path.len()
        + row.title.capacity()
        + source_weight(&row.source)
        + row.model.as_ref().map_or(0, String::capacity)
        + row.date.as_ref().map_or(0, String::capacity)
        + row.lineage.segments.iter().map(|(path, _)| path.path.len() + size_of::<(TargetPath, u64)>()).sum::<usize>()
        + row.lineage.agents.iter().map(preview_weight).sum::<usize>()
}

fn statistics_weight(report: &syntra_core::statistics::Report) -> usize {
    use syntra_core::statistics::{Bucket, Entry, Group, Totals};
    let groups = [&report.distribution, &report.providers, &report.models, &report.projects].into_iter().flatten().map(|(k, g)| size_of::<(String, Group)>() + k.capacity() + g.label.capacity() + g.provider.capacity() + g.dominant.capacity());
    let series = |k: &String| size_of::<(String, Totals)>() + k.capacity();
    let chart = report.chart.iter().map(|b| size_of::<Bucket>() + b.label.capacity() + b.series.keys().map(series).sum::<usize>());
    let choices = report.choices.values().flatten().map(|key| size_of::<String>() + key.capacity());
    let history = report.history.iter().map(|e| size_of::<Entry>() + e.environment.capacity() + e.status.capacity() + e.date.capacity() + e.summary.weight() - size_of_val(&e.summary));
    size_of_val(report) + report.zone.capacity() + report.first.capacity() + report.from.capacity() + report.to.capacity() + groups.chain(chart).chain(choices).chain(history).chain(report.days.keys().map(series)).sum::<usize>()
}

fn target_weight(target: &Target) -> usize {
    match target {
        Target::Local => 0,
        Target::Wsl(wsl) => wsl.registration.len() + wsl.user.len() + wsl.distro.len(),
    }
}

fn interruption_weight(wait: &Interruption) -> usize {
    let limit = &wait.limit;
    let strings = [&limit.account, &wait.model, &wait.version, &wait.executable].into_iter().flatten().chain([&limit.limit_id]).chain(&limit.blocking_ids).chain(wait.mark.as_ref().map(|mark| &mark.relative));
    let facts =
        wait.facts.as_deref().map_or(0, |facts| size_of_val(facts) + facts.os.capacity() + facts.user.capacity() + facts.home.capacity() + facts.helper_version.capacity() + [&facts.registration, &facts.distro].into_iter().flatten().map(String::capacity).sum::<usize>());
    size_of::<Interruption>()
        + strings.map(String::capacity).sum::<usize>()
        + limit.windows.capacity() * size_of::<u32>()
        + limit.blocking_ids.capacity() * size_of::<String>()
        + [&limit.turn, &wait.generation, &wait.external].into_iter().map(|id| id.as_str().len()).sum::<usize>()
        + target_weight(&wait.scope.target)
        + target_weight(&wait.root.target)
        + wait.root.path.len()
        + settings_weight(&wait.settings)
        + settings_weight(&wait.applied)
        + facts
}

fn quota_weight(quota: &QuotaCache) -> usize {
    quota.continuations.iter().map(interruption_weight).sum::<usize>()
        + quota.entries().iter().map(|e| size_of::<QuotaEntry>() + e.buckets.capacity() * size_of::<Measured>() + e.account.as_ref().map_or(0, String::capacity) + e.plan.as_ref().map_or(0, String::capacity)).sum::<usize>()
}

fn weight(u: &Update) -> usize {
    let payload = match u {
        Update::HistoryBackups(copies) => copies.iter().map(|copy| size_of_val(copy) + copy.path.capacity()).sum(),
        Update::Inventory { inventory, .. } => inventory.locations.iter().map(|(path, _)| path.capacity() + 32).chain(inventory.commands.iter().map(|(_, line)| line.capacity() + 32)).sum(),
        Update::NpmDownloaded { prefix, .. } => prefix.capacity(),
        Update::CodexDeprecation { summary, detail, .. } => summary.capacity() + detail.as_ref().map_or(0, String::capacity),
        Update::AntigravityHealth { .. } => 0,
        Update::OpenCodeAgents { agents, .. } => agents.iter().map(|name| size_of::<String>() + name.capacity()).sum(),
        Update::QwenInventory { inventory, .. } => inventory.names().flatten().map(|name| size_of::<String>() + name.capacity()).sum(),
        Update::OpenCodeInventory { tools, skills, mcp, .. } => {
            tools.iter().chain(skills).flatten().map(|name| size_of::<String>() + name.capacity()).sum::<usize>() + mcp.iter().flatten().map(|(key, value)| size_of::<(String, String)>() + key.capacity() + value.capacity()).sum::<usize>()
        }
        Update::AuthMethods { executable, methods, .. } => executable.capacity() + methods.iter().map(|(id, name)| size_of::<(String, String)>() + id.capacity() + name.capacity()).sum::<usize>(),
        Update::HistoryReloaded { stored, streams, .. } => stored_weight(stored) + streams.iter().map(|(id, _)| id.as_str().len() + 32).sum::<usize>(),
        Update::Leaf { text, .. } | Update::Copied { text, .. } | Update::Utility { result: Ok(text), .. } => text.len(),
        Update::HistoryHits { query, hits, .. } => query.capacity() + hits.capacity() * size_of::<HistoryHit>() + hits.iter().map(|h| h.excerpt.capacity()).sum::<usize>(),
        Update::SessionHits { query, blocks, .. } => query.capacity() + blocks.capacity() * size_of::<BlockId>(),
        Update::Statistics { report, .. } => report.as_deref().map_or(0, statistics_weight),
        Update::ImportListing { listing, .. } => listing.rows.iter().map(|row| preview_weight(row)).sum(),
        Update::Imported { session, .. } => session.as_deref().map_or(0, stored_weight),
        Update::Loaded(snapshot) => {
            let drafts = snapshot.layout.iter().flat_map(Layout::drafts).map(|d| size_of_val(d) + draft_weight(&d.draft) + settings_weight(&d.settings));
            size_of::<Snapshot>() + snapshot.sessions.iter().map(stored_weight).sum::<usize>() + snapshot.projects.iter().map(project_weight).sum::<usize>() + drafts.sum::<usize>() + quota_weight(&snapshot.quota)
        }
        Update::Forked { created, prompt, .. } => created.as_deref().map_or(0, stored_weight) + prompt.as_ref().map_or(0, |s| s.text.len() + attachments_weight(&s.attachments)),
        Update::TurnDetails { preview: Some(p), .. } => p.context.capacity() + p.label.capacity(),
        Update::TurnGit { git: Some(git), .. } => git.worktree.capacity() + git.head.capacity(),
        Update::SideReply { text, .. } | Update::PromptSuggestion { text, .. } => text.capacity(),
        Update::Compared { result: Ok(report), .. } => report.messages.iter().map(|message| message.text.capacity() + 32).sum(),
        Update::ProjectSkills(found) | Update::DraftSkills { found, .. } => found.names.iter().map(|name| name.capacity() + 24).sum(),
        Update::DiscoveredHistory { groups, .. } => groups.iter().flat_map(|group| &group.listing.rows).map(|row| preview_weight(row)).sum(),
        Update::Git { stats: Some(stats), .. } => stats.files.iter().map(|file| file.path.capacity() + 96).sum::<usize>() + stats.worktree.capacity() + stats.branch.capacity() + 128,
        Update::GitData { data: Ok(data), .. } => data.weight(),
        Update::Fonts { families: paths, .. } | Update::FileSuggestions { paths: Some(paths), .. } => paths.iter().map(|p| p.capacity() + 24).sum(),
        Update::Queue { state, .. } => state.items.iter().map(|i| draft_weight(&i.draft)).sum(),
        Update::QueueRemoved { item, .. } | Update::QueueEditStarted { item, .. } => draft_weight(&item.draft),
        Update::Taken { draft, .. } => draft_weight(draft),
        Update::LocalModels { result, .. } => result.as_ref().map_or(0, |i| i.models.iter().map(|m| m.name.capacity() + m.digest.capacity() + 160).sum()),
        Update::OpenCodeControl { result, .. } => result.as_ref().map_or(0, |(_, s)| s.agents.iter().map(String::capacity).sum::<usize>() + s.mcp.iter().map(|(k, v)| k.capacity() + v.capacity() + 64).sum::<usize>() + 128),
        Update::Session(b) => b.weight(),
        Update::CommandResult { rows, .. } => rows.iter().flatten().map(|s| s.capacity() + 24).sum(),
        Update::ProviderCommands { names, help, .. } => names.iter().map(|name| name.capacity() + 24).sum::<usize>() + help.iter().map(|c| c.name.capacity() + c.description.capacity() + c.hint.capacity() + 72).sum::<usize>(),
        Update::SignInCode { url, code, .. } => url.capacity() + code.capacity(),
        Update::ProviderAccess { access, .. } => access.iter().flat_map(|a| a.others.iter().chain(&a.overrides)).map(|name| name.capacity() + 24).sum(),
        Update::Blocks { blocks, .. } => blocks.iter().map(|b| b.weight()).sum(),
        Update::GalleryIndex { entries: Some(entries), .. } => entries.capacity() * size_of::<ImageLocation>(),
        Update::GalleryPage { pictures, .. } => pictures.iter().map(GalleryImage::bytes).sum(),
        Update::Preview { preview: FilePreview::Text { text, .. }, .. } => text.len(),
        Update::RestoredIcons(icons) => icons.iter().map(|(_, _, icon)| icon_weight(icon)).sum(),
        Update::ProjectIcon { icon, .. } => icon_weight(icon),
        Update::IconChoices { choices, .. } => choices.iter().map(|choice| choice.preview.rgba.len() + choice.info.path.len() + choice.info.format.len()).sum(),
        Update::IconSource { info: Some(info), .. } => info.path.len() + info.format.len() + size_of::<IconInfo>(),
        Update::FileImage { image, file, .. } => image.rgba.len() + file.path.len() + file.base.len(),
        Update::AttachmentPreview { image: Ok(i), .. } | Update::Image { image: Ok(i), .. } => i.rgba.len(),
        Update::Index { metas, .. } => metas.capacity() * size_of::<syntra_core::document::BlockMeta>(),
        Update::Project(project) => project_weight(project),
        Update::ProjectOrderSaved { order, .. } => order.capacity() * size_of::<ProjectId>(),
        Update::SessionMeta(meta) => meta_weight(meta),
        Update::ReviewCreated { meta, .. } => size_of::<SessionMeta>() + meta_weight(meta),
        Update::Attached { attachments, .. } => attachments_weight(attachments),
        Update::TuningRejected { requested, accepted, .. } => settings_weight(requested) + settings_weight(accepted),
        Update::SettingsSaved { settled, .. } => settled.as_ref().map_or(0, settings_weight),
        Update::Quota(cache) => quota_weight(cache),
        Update::ChatRoot { root, .. } => root.as_ref().map_or(0, |root| root.path.len()),
        Update::Targets(targets) => targets.capacity() * size_of::<Target>(),
        Update::Phone(PhoneStatus::Pairing { modules, .. }) => modules.len(),
        Update::Setup { setup: ProviderSetup::Ready { models, .. }, .. } => models.iter().map(|m| size_of::<ModelInfo>() + m.id.capacity() + m.label.capacity() + m.description.capacity() + m.aliases.iter().chain(&m.efforts).map(String::capacity).sum::<usize>()).sum(),
        Update::Utility { result: Err(message), .. }
        | Update::ImportFailed { message, .. }
        | Update::Failure { message, .. }
        | Update::SuggestedTitle { title: message, .. }
        | Update::GitData { data: Err(message), .. }
        | Update::ImageStored { error: Some(message), .. }
        | Update::Image { image: Err(message), .. }
        | Update::AttachmentPreview { image: Err(message), .. }
        | Update::Preview { preview: FilePreview::Failed(message), .. }
        | Update::Host { status: HostStatus::Lost { reason: message }, .. } => message.capacity(),
        Update::Authentication { .. }
        | Update::AccountRequired { .. }
        | Update::Maintenance { .. }
        | Update::IconSaved { .. }
        | Update::Installing { .. }
        | Update::ApprovalNotSent { .. }
        | Update::HistoryFailed(_)
        | Update::BlocksFailed { .. }
        | Update::LeafFailed { .. }
        | Update::Exported { .. }
        | Update::Phone(_)
        | Update::RestartChecked(_)
        | Update::TurnUsage { .. }
        | Update::TurnDetails { preview: None, .. }
        | Update::TurnGit { git: None, .. }
        | Update::Compared { result: Err(_), .. }
        | Update::Git { stats: None, .. }
        | Update::QueueEditFinished { .. }
        | Update::SubmissionResult { .. }
        | Update::AttachmentsChecked { .. }
        | Update::ClearResult { .. }
        | Update::DeleteResult { .. }
        | Update::FileSuggestions { paths: None, .. }
        | Update::ProjectDeleted(_)
        | Update::PlacementFailed(_)
        | Update::ChatPlaced(_)
        | Update::WorkspaceAdded { .. }
        | Update::IconSource { info: None, .. }
        | Update::Host { .. }
        | Update::Setup { .. }
        | Update::QuotaPolling { .. }
        | Update::QuotaCooldown { .. }
        | Update::QuotaChecked { .. }
        | Update::GalleryIndex { entries: None, .. }
        | Update::ImageStored { error: None, .. }
        | Update::Link { .. }
        | Update::Preview { preview: FilePreview::Empty | FilePreview::Binary, .. }
        | Update::ShutdownComplete { .. } => 0,
    };
    size_of_val(u) + payload
}

fn icon_weight(icon: &IconState) -> usize {
    match icon {
        IconState::Ready(image) => image.rgba.len(),
        IconState::Scaled(variants) => variants.iter().map(|i| i.rgba.len()).sum(),
        IconState::Corrupt(message) => message.len(),
        _ => size_of::<IconState>(),
    }
}
