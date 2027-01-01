use super::*;

pub(super) enum PendingLink {
    Fragment(u64, String),
    Preview(u64, ResolvedLink),
}

impl App {
    pub(super) fn follow_link<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some((deadline, _)) = &self.pending_link else { return };
        if ui.now < *deadline {
            ui.wake_in(*deadline - ui.now);
            return;
        }
        let Some((_, link)) = self.pending_link.take() else { return };
        match link {
            PendingLink::Fragment(key, link) => self.follow_viewer_link(key, link, None),
            PendingLink::Preview(request, link) => {
                self.viewer_link(request, &link);
            }
        }
    }

    pub fn hit_area(&self, x: f32, y: f32) -> HitArea {
        if self.autoscroll.is_some() {
            return HitArea::Client;
        }
        match self.surface.at(x, y) {
            Some((Action::Window(h), ..)) => h,
            _ if self.gallery.visible() => HitArea::Client,
            None if y >= 0. && y < 36. * self.scale => HitArea::Caption,
            _ => HitArea::Client,
        }
    }
    pub(super) fn request(&mut self, req: Request) -> Option<u64> {
        if self.requests.len() >= 64 {
            self.error(if self.lang().0 {
                "Уже выполняются 64 системных запроса. Завершите выбор файлов или дождитесь ответа системы."
            } else {
                "64 system requests are pending. Finish selecting files or wait for the system to respond."
            });
            return None;
        }
        let t = token();
        self.requests.insert(t, req);
        Some(t)
    }
    pub fn dialog_unavailable(&mut self) {
        self.error(self.lang().t(L::NoSystemDialog));
    }
    pub(super) fn finish_discovery(&mut self) {
        self.discovery = None;
        if self.notification_host.label == Some(L::Discover) {
            self.notification_host.toast = None
        }
        for (project, session, path) in std::mem::take(&mut self.waiting_folders) {
            self.add_folder(project, session, path);
        }
    }
    fn add_folder(&mut self, project: Option<ProjectId>, session: Option<SessionId>, path: String) {
        if self.folders.len() + self.waiting_folders.len() >= 64 {
            self.error(self.lang().t(L::FolderBusy));
            return;
        }
        let root = match picked_path(&self.targets, Target::Local, &path) {
            Ok(root) => root,
            Err(PickError::UnknownDistro(name)) => {
                if self.discovery.is_some() {
                    self.waiting_folders.push((project, session, path));
                    self.hint(L::Discover);
                } else {
                    let name: String = name.chars().filter(|ch| !ch.is_control()).take(64).collect();
                    self.error(if self.lang().0 {
                        format!("Дистрибутив WSL «{name}» не найден. Проверьте его имя или выберите другую папку.")
                    } else {
                        format!("WSL distribution “{name}” not found. Check its name or select another folder.")
                    });
                }
                return;
            }
            Err(PickError::Invalid) => {
                self.error(if self.lang().0 {
                    "Путь к папке не поддерживается. Выберите локальную папку или папку в доступном дистрибутиве WSL."
                } else {
                    "Unsupported folder path. Choose a local folder or a folder in an available WSL distribution."
                });
                return;
            }
        };
        self.effects.push(Effect::AddWorkspace { project, target: root.target.clone(), path: root.path.to_string() });
        self.folders.push_back(PendingFolder { project, session, root, deadline: Instant::now() + Duration::from_secs(30) });
    }
    pub(super) fn folder_status(&self, id: SessionId) -> Option<L> {
        if self.waiting_folders.iter().any(|(_, s, _)| *s == Some(id)) {
            Some(L::Discover)
        } else if self.folders.iter().any(|f| f.session == Some(id)) || self.chats.get(&id).is_some_and(|c| c.pending_workspace.is_some()) {
            Some(L::OpeningFolder)
        } else {
            None
        }
    }
    pub(super) fn can_attach(&mut self, id: SessionId, image: bool) -> bool {
        let Some(c) = self.chats.get(&id) else {
            return false;
        };
        let m = &c.meta;
        if m.provider.supports_file_references()
            && (!image || matches!(m.provider, ProviderKind::Claude | ProviderKind::Codex) || matches!(self.setup.get(&(m.provider,m.root.target.clone(),m.history.login)),Some(ProviderSetup::Ready{capabilities,..}) if capabilities.images))
        {
            return true;
        }
        self.error(if self.lang().0 { "Поддержка этого вложения агентом не подтверждена." } else { "This agent has not confirmed support for this attachment." });
        false
    }
    pub(super) fn attachment_root(&mut self, id: SessionId) -> bool {
        if self.chats.get(&id).is_none_or(|c| !c.meta.root.path.is_empty()) {
            return self.persist(id);
        }
        if let Some(status) = self.folder_status(id) {
            self.hint(status);
        } else {
            self.focus_field(Field::Composer(id));
            self.show(Panel::Select(id, Selector::Project), Rect::default());
        }
        false
    }
    fn attach_content(&mut self, id: SessionId, effect: Effect) {
        if !self.can_attach(id, matches!(effect, Effect::StorePastedImage { .. })) {
            return;
        }
        if self.attachment_root(id) {
            self.attach(id, effect);
        } else if self.hold_attachment(id, Some(effect)) && self.folder_status(id).is_none() {
            self.hint(L::AttachAfterProject);
        }
    }
    pub(super) fn hold_attachment(&mut self, id: SessionId, effect: Option<Effect>) -> bool {
        if self.chats.get(&id).is_none_or(|c| !c.meta.root.path.is_empty()) {
            return false;
        }
        if effect.is_none() {
            self.waiting_attachments.retain(|(session, held)| *session != id || held.is_some());
        }
        if self.waiting_attachments.len() >= 8 {
            self.error(self.lang().t(L::TooMany));
            return false;
        }
        self.waiting_attachments.push((id, effect));
        true
    }
    fn choosing_project(&self, id: SessionId) -> bool {
        self.popup.as_ref().is_some_and(|p| p.kind == Panel::Select(id, Selector::Project)) || self.requests.values().any(|r| matches!(r, Request::Folder(_, Some(session)) if *session == id)) || self.folder_status(id).is_some()
    }
    pub(super) fn settle_attachments(&mut self, cx: &mut dyn WindowCx) {
        if !self.waiting_attachments.is_empty() {
            let (kept, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting_attachments).into_iter().partition(|(id, _)| self.choosing_project(*id));
            self.waiting_attachments = kept;
            let l = self.lang();
            if dropped.iter().any(|(_, held)| held.is_some()) && (self.notification_host.toast.is_none() || self.notification_host.label == Some(L::AttachAfterProject)) {
                self.error(l.t(L::AttachCancelled));
                cx.request_frame();
            }
        }
        let Some(id) = self.choosing_files.take().filter(|&id| !self.closing && self.visible_session_ids().any(|visible| visible == id)) else { return };
        if self.can_attach(id, false) {
            if let Some(token) = self.request(Request::Files(id)) {
                cx.pick_files(token, self.lang().t(L::Attach), false);
            }
        }
    }
    pub(super) fn attach_waiting(&mut self, id: SessionId) {
        if self.waiting_attachments.is_empty() || self.chats.get(&id).is_none_or(|c| c.meta.root.path.is_empty()) {
            return;
        }
        let (ready, rest) = std::mem::take(&mut self.waiting_attachments).into_iter().partition(|(session, _)| *session == id);
        self.waiting_attachments = rest;
        let ready: Vec<_> = ready;
        if ready.is_empty() || !self.persist(id) {
            return;
        }
        for (_, held) in ready {
            match held {
                Some(effect) => self.attach(id, effect),
                None => self.choosing_files = Some(id),
            }
        }
    }
    fn attach(&mut self, id: SessionId, effect: Effect) {
        if !self.can_attach(id, matches!(effect, Effect::StorePastedImage { .. })) {
            return;
        }
        if let Some(status) = self.folder_status(id) {
            self.hint(status);
            return;
        }
        if let Some(chat) = self.chats.get_mut(&id) {
            if chat.attaching >= 64 {
                self.error(if self.lang().0 { "Уже обрабатываются 64 вложения. Дождитесь окончания подготовки." } else { "Already processing 64 attachments. Wait for them to finish loading." });
                return;
            }
            chat.attaching += 1;
            chat.prompt_suggestion = None;
            self.effects.push(effect);
        }
    }
    fn primary_selection(&mut self, to: Recipient, cx: &mut dyn WindowCx) -> bool {
        let Some(request) = self.request(Request::Clipboard(to)) else { return false };
        let started = cx.paste_primary(request);
        if !started {
            self.requests.remove(&request);
        }
        started
    }

    fn held_recipients(&self) -> Vec<Recipient> {
        if !self.held_after_failed_paste {
            return Vec::new();
        }
        self.failed_pastes.iter().cloned().chain(self.typing_recipient()).collect()
    }

    fn unfinished(&mut self, concerns: impl Fn(&Recipient) -> bool) -> Option<L> {
        if self.held_recipients().iter().any(&concerns) {
            return Some(L::ClipboardRead);
        }
        let pasting: Vec<_> = self.requests.values().filter_map(|r| if let Request::Clipboard(to) = r { Some(to) } else { None }).filter(|to| concerns(to)).cloned().collect();
        if pasting.iter().any(|to| self.receives(to)) {
            return Some(L::PastePending);
        }
        self.composing.iter().flatten().any(concerns).then_some(L::Composing)
    }

    pub(super) fn paste_blocks_commit(&mut self, target: PasteTarget) -> Option<L> {
        self.unfinished(|to| to.paste_target() == Some(target))
    }

    pub(super) fn refuse_paste_commit(&mut self, target: PasteTarget) -> bool {
        let Some(reason) = self.paste_blocks_commit(target) else { return false };
        self.error(self.lang().t(reason));
        true
    }

    fn unfinished_answers(&self, id: SessionId) -> Vec<BlockId> {
        let Some(scope) = self.chats.get(&id).map(|c| &c.scope) else { return Vec::new() };
        let pasting = self.requests.values().filter_map(|r| if let Request::Clipboard(to) = r { Some(to) } else { None });
        let answer = |to: &Recipient| match to {
            Recipient::Answer(session, stream, (block, _)) if *session == id && stream == scope => Some(*block),
            _ => None,
        };
        let held = self.held_recipients();
        pasting.chain(self.composing.iter().flatten()).chain(&held).filter_map(answer).collect()
    }

    fn clipboard(&mut self, token: u64, c: ClipboardContent) {
        let Some(Request::Clipboard(to)) = self.requests.remove(&token) else { return };
        if c.failed {
            if !self.failed_pastes.contains(&to) {
                self.failed_pastes.push(to);
            }
            self.error(self.lang().t(L::ClipboardRead));
            return;
        }
        let text = c.text.filter(|text| !text.is_empty());
        if c.png.is_none() && c.files.is_empty() && text.is_none() {
            return;
        }
        if !self.receives(&to) {
            self.error(self.lang().t(L::PasteLost));
            return;
        }
        if let Recipient::Composer(id) = to {
            if let Some(png) = c.png {
                self.attach_content(id, Effect::StorePastedImage { session: id, png });
                return;
            }
            if !c.files.is_empty() {
                self.attach_content(id, Effect::AttachFiles { session: id, paths: c.files });
                return;
            }
        }
        if let Some(text) = text {
            self.deliver(&to, &text, false)
        }
    }
    pub(super) fn field(&self) -> Option<Field> {
        if let Some(p) = &self.popup {
            if self.import_active() && !self.preferences.query {
                return self.importing.field();
            }
            return p.editable().then_some(Field::Dialog(p.field));
        }
        if self.stats.open {
            return None;
        }
        if self.focus == Region::Composer && self.focused.as_ref().is_none_or(|a| matches!(a, Action::Field(_))) {
            if let Some(Action::Field(f @ Field::Question(id, block, i))) = self.focused {
                return (self.current() == Some(id) && self.chats[&id].scope == Scope::Foreground && self.chats[&id].questions.input(block, i).is_some()).then_some(f);
            }
            if let Some(Action::Field(f @ Field::AutoCompact(id, generation))) = self.focused {
                return (self.current() == Some(id) && self.chats[&id].claude_field(generation).is_some()).then_some(f);
            }
            if let Some(Action::Field(f @ Field::Queue(id, generation))) = self.focused {
                return (self.current() == Some(id) && self.chats.get(&id).is_some_and(|c| c.outbox.active(generation))).then_some(f);
            }
            if let Some(Action::Field(Field::Side(id))) = self.focused {
                if self.current() == Some(id) && self.sides.get(&id).is_some_and(|s| s.visible) {
                    return Some(Field::Side(id));
                }
            }
            return self.current().filter(|id| self.chats.get(id).is_some_and(|c| c.scope == Scope::Foreground)).map(Field::Composer);
        }
        None
    }
    pub(super) fn holder(&self) -> Option<Holder> {
        if let Some(action) = self.edit_menu_choice() {
            return (action != Action::Disabled).then_some(Holder::Control(action));
        }
        if let Some(pop) = &self.popup {
            let action = if pop.kind == Panel::ProcessUsage && pop.process_info.focused() {
                Some(Action::ProcessInfo)
            } else if let Some(action) = pop.worker_list.control(pop.field) {
                Some(action)
            } else if let Some(action) = self.settings_focus().filter(|_| pop.kind == Panel::Settings) {
                Some(action)
            } else if pop.editable() && (pop.kind != Panel::Settings || self.preferences.query) {
                Some(Action::Field(Field::Dialog(pop.field)))
            } else if let Some(viewer) = pop.viewer.as_ref().filter(|v| v.content_focus().is_some()) {
                viewer.content_focus()
            } else {
                pop.entries.get(pop.selected).map(|i| i.action.clone())
            };
            return action.map(|a| if let Action::Field(field) = a { Holder::Field(field) } else { Holder::Control(a) });
        }
        if self.stats.open {
            return self.focused.clone().map(Holder::Control);
        }
        let current = self.current();
        if let Some(id) = current.filter(|id| self.chats.get(id).and_then(Chat::current).is_some_and(|s| s.view.keyboard_preview())) {
            return Some(Holder::Feed(id));
        }
        if let Some(field) = self.field() {
            return Some(Holder::Field(field));
        }
        match &self.focused {
            None | Some(Action::Doc(_)) => current.filter(|_| self.focus == Region::Document).map(Holder::Feed),
            Some(Action::Field(_)) => None,
            Some(Action::DocumentItem(id, node)) if self.focus == Region::Document && current == Some(*id) && self.chats.get(id).and_then(Chat::current).is_some_and(|s| s.view.editing_node(*node)) => Some(Holder::Feed(*id)),
            Some(action) => Some(Holder::Control(action.clone())),
        }
    }
    fn typing(&self) -> Option<(Typing, bool)> {
        if self.gallery.visible() || self.ignore_settings_text() {
            return None;
        }
        let holder = self.holder();
        if self.stats.open && self.popup.is_none() {
            return None;
        }
        if let Some(field) = self.field() {
            return Some((Typing::Field(field), holder == Some(Holder::Field(field))));
        }
        if self.popup.is_some() || self.focus != Region::Document {
            return None;
        }
        let id = self.current()?;
        let chat = self.chats.get(&id)?;
        if matches!(holder, Some(Holder::Feed(_))) && chat.current().is_some_and(|s| s.view.takes_text()) {
            return Some((Typing::Answer(id), true));
        }
        (chat.scope == Scope::Foreground).then_some((Typing::Field(Field::Composer(id)), false))
    }
    fn typed(&mut self, text: &str, cx: &mut dyn WindowCx) {
        let Some((target, reported)) = self.typing() else { return };
        if !reported && text.chars().all(|c| c.is_control() || c.is_whitespace()) {
            return;
        }
        match target {
            Typing::Field(field) => {
                let elsewhere = self.field() != Some(field);
                if !reported {
                    self.focus_field(field);
                }
                if (elsewhere || !self.vim_text(text, cx)) && !text.chars().all(char::is_control) {
                    self.insert(field, text, true)
                }
            }
            Typing::Answer(id) => {
                self.doc_event(id, &Event::Text(text.into()), cx);
            }
        }
    }
    fn resume_answer(&mut self) {
        if self.popup.is_some() || self.stats.open || self.gallery.visible() || self.focus != Region::Document {
            return;
        }
        let Some(Holder::Control(Action::DocumentItem(id, node))) = self.holder() else { return };
        if self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.answer_node(node) && !s.view.editing_node(node)) {
            if let Some(stream) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                stream.view.resume_answer();
                self.refresh_docs = true;
            }
        }
    }
    fn reveal_node(&mut self, node: u64, cx: &mut dyn WindowCx) {
        let found = self.surface.actions.iter().find(|v| v.0 == node && !matches!(v.1, Action::DocumentItem(..))).map(|(_, a, r)| (a.clone(), *r));
        if let Some(pop) = &mut self.popup {
            if let Some((action, _)) = found.filter(|(a, r)| *r == Region::Menu && *a != Action::Disabled) {
                pop.shown = pop.entries.iter().position(|i| i.action == action);
            }
        } else if let Some((action, _)) = found {
            self.show_sidebar_row(&action)
        } else if let Some(session) = self.doc_nodes.get(&node).copied() {
            self.doc_event(session, &Event::A11yReveal(node), cx);
        }
    }
    fn on_screen(&self, action: &Action) -> bool {
        self.surface.actions.iter().any(|(_, shown, _)| shown == action) || self.sidebar_row_visible(action)
    }
    pub(super) fn focus_feed(&mut self, id: SessionId) {
        self.focus_session(id);
        self.focus = Region::Document;
        self.focused = Some(Action::Doc(id));
    }
    fn editor(&mut self, f: Field) -> Option<&mut Editor> {
        match f {
            Field::Question(id, block, i) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).and_then(|c| c.questions.editor(block, i)),
            Field::AutoCompact(id, generation) => self.chats.get_mut(&id)?.claude_field_mut(generation),
            Field::Queue(id, generation) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).and_then(|c| c.outbox.editor(generation)),
            Field::Side(id) => self.sides.get_mut(&id).filter(|s| s.visible).map(|s| &mut s.editor),
            Field::Composer(id) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).map(|c| &mut c.editor),
            Field::Dialog(id) if self.import_active() && self.importing.owns(id) => Some(self.importing.editor(id)),
            Field::Dialog(id) => self.popup.as_mut().filter(|p| p.field == id).map(|p| &mut p.editor),
        }
    }
    fn recipient(&self, f: Field) -> Option<Recipient> {
        match f {
            Field::Composer(id) => Some(Recipient::Composer(id)),
            Field::Question(id, block, i) => Some(Recipient::Question(id, block, i)),
            Field::Queue(id, generation) => Some(Recipient::Queue(id, generation)),
            Field::AutoCompact(id, generation) => Some(Recipient::AutoCompact(id, generation)),
            Field::Side(id) => self.sides.get(&id).map(|t| Recipient::Side(id, t.editor.id)),
            Field::Dialog(field) if self.importing.owns(field) => Some(Recipient::Dialog(field, self.importing.input(field).id)),
            Field::Dialog(field) => self.popup.as_ref().filter(|p| p.field == field).map(|p| Recipient::Dialog(field, p.editor.id)),
        }
    }
    fn typing_recipient(&self) -> Option<Recipient> {
        match self.typing()?.0 {
            Typing::Field(field) => self.recipient(field),
            Typing::Answer(id) => {
                let chat = self.chats.get(&id)?;
                let answer = chat.current()?.view.answering()?;
                Some(Recipient::Answer(id, chat.scope.clone(), answer))
            }
        }
    }
    fn dialog(&mut self, field: u64) -> Option<&mut Popup> {
        fn within(popup: &mut Popup, field: u64) -> Option<&mut Popup> {
            if popup.field == field {
                return Some(popup);
            }
            popup.worker_list.parent.iter_mut().chain(popup.link_parent.iter_mut()).find_map(|parent| within(parent, field))
        }
        self.popup.iter_mut().chain(self.preferences.suspended.as_deref_mut()).find_map(|popup| within(popup, field))
    }
    fn destination(&mut self, to: &Recipient) -> Option<&mut Editor> {
        match *to {
            Recipient::Composer(id) => self.chats.get_mut(&id).map(|c| &mut c.editor),
            Recipient::Question(id, block, i) => self.chats.get_mut(&id).and_then(|c| c.questions.recipient(block, i)),
            Recipient::Queue(id, generation) => self.chats.get_mut(&id).and_then(|c| c.outbox.editor(generation)),
            Recipient::AutoCompact(id, generation) => self.chats.get_mut(&id).and_then(|c| c.claude_field_mut(generation)),
            Recipient::Side(id, editor) => {
                let parked = self.parked.iter_mut().filter(|((session, _), _)| *session == id).map(|(_, t)| t);
                self.sides.get_mut(&id).into_iter().chain(parked).map(|t| &mut t.editor).find(|e| e.id == editor)
            }
            Recipient::Dialog(field, editor) if self.importing.owns(field) => Some(self.importing.editor(field)).filter(|e| e.id == editor),
            Recipient::Dialog(field, editor) => {
                if self.dialog(field)?.editor.id != editor {
                    return self.preferences.covered_editor(editor);
                }
                self.dialog(field).map(|p| &mut p.editor)
            }
            Recipient::Answer(id, ref scope, answer) => self.chats.get_mut(&id).and_then(|c| c.streams.get_mut(scope)).and_then(|s| s.view.answer_editor(answer)),
        }
    }
    pub(super) fn follow_composer(&mut self, from: SessionId, to: SessionId) {
        let pasting = self.requests.values_mut().filter_map(|r| if let Request::Clipboard(to) = r { Some(to) } else { None });
        for recipient in pasting.chain(self.composition_home.iter_mut().flatten()).filter(|r| **r == Recipient::Composer(from)) {
            *recipient = Recipient::Composer(to);
        }
    }
    fn receives(&mut self, to: &Recipient) -> bool {
        match to {
            Recipient::Answer(id, scope, answer) => self.chats.get(id).is_some_and(|c| c.streams.get(scope).is_some_and(|s| s.view.accepts_answer(*answer, &c.status))),
            _ => self.destination(to).is_some(),
        }
    }
    fn settle_composition(&mut self, cx: &mut dyn WindowCx) {
        if self.composing.is_none() && !self.composition_left && self.composition_home.as_ref().is_some_and(|home| *home != self.typing_recipient()) {
            self.composition_left = true;
            cx.cancel_composition();
            return;
        }
        if self.composing.as_ref().is_none_or(|to| *to == self.typing_recipient()) {
            return;
        }
        self.cancel_composition(cx);
    }
    fn cancel_composition(&mut self, cx: &mut dyn WindowCx) -> bool {
        let Some(origin) = self.composing.take() else { return false };
        self.composition_left = true;
        cx.cancel_composition();
        let preedit = origin.and_then(|to| self.destination(&to)).map(|editor| std::mem::take(&mut editor.preedit));
        preedit.is_some_and(|preedit| !preedit.text.is_empty())
    }
    fn composition_event(&mut self, e: Event) -> Option<Event> {
        let moved = matches!(e, Event::Preedit(_) | Event::Commit(_)) && self.composition_home.as_ref().is_some_and(|home| *home != self.typing_recipient());
        match e {
            Event::CompositionStart => {
                self.composing = Some(self.typing_recipient());
                self.composition_home.clone_from(&self.composing);
                self.composition_left = false;
                None
            }
            Event::Preedit(_) if moved => None,
            Event::Commit(text) if moved => {
                if let Some(to) = self.composition_home.clone().flatten().filter(|_| !text.chars().all(char::is_control)) {
                    self.deliver(&to, &text, true);
                }
                None
            }
            Event::Commit(text) => {
                self.composing = None;
                self.composition_home = None;
                Some(Event::Text(text))
            }
            e => Some(e),
        }
    }
    fn leave_prompts(&mut self) {
        if let Some(stream) = self.current().and_then(|id| self.chats.get_mut(&id)).and_then(Chat::current_mut) {
            stream.view.leave_prompts();
        }
    }
    pub(super) fn focus_field(&mut self, f: Field) {
        let f = match f {
            Field::Queue(id, generation) if self.chats.get(&id).is_some_and(|c| !c.outbox.active(generation)) => Field::Composer(id),
            f => f,
        };
        if !matches!(f, Field::Dialog(_)) {
            self.leave_prompts();
        }
        if let Field::Dialog(field) = f {
            if self.import_active() {
                self.preferences.query = !self.importing.owns(field);
                self.importing.focus_field(field);
            }
            if let Some(p) = self.popup.as_mut().filter(|p| p.field == field && matches!(p.kind, Panel::Workers(..))) {
                p.worker_list.focus_search();
            }
        }
        if let Field::Question(id, block, i) = f {
            if let Some(chat) = self.chats.get_mut(&id) {
                chat.questions.focus_editor(block, i);
            }
        }
        if let Field::Side(id) | Field::Queue(id, _) | Field::AutoCompact(id, _) | Field::Question(id, ..) = f {
            self.focus_session(id);
            self.focus = Region::Composer;
            self.focused = Some(Action::Field(f));
        }
        if let Field::Composer(id) = f {
            self.focus_session(id);
            self.focus = if self.chats.get(&id).is_some_and(|c| c.scope == Scope::Foreground) { Region::Composer } else { Region::Document };
            self.focused = None
        }
    }
    fn focus_session(&mut self, id: SessionId) {
        if self.current() == Some(id) {
            return;
        }
        let t = self.layout.session_tab(id).or_else(|| self.fresh.iter().find_map(|(&t, &s)| (s == id).then_some(t)));
        if let Some(t) = t {
            let old = self.active();
            if self.layout.activate(t).is_ok() {
                self.changed_layout(old)
            }
        }
    }
    pub(super) fn insert(&mut self, f: Field, text: &str, typing: bool) {
        if self.editor(f).is_none() {
            return;
        }
        if let Some(to) = self.recipient(f) {
            self.deliver(&to, text, typing);
        }
    }
    fn answer_too_long(&mut self) {
        self.error(if self.lang().0 { "Сократите ответ до 16 КиБ." } else { "Shorten your answer to 16 KiB." });
    }
    fn copy_answer(&mut self, id: SessionId, cut: bool, cx: &mut dyn WindowCx) -> bool {
        let Some(chat) = self.chats.get_mut(&id) else { return false };
        let Some(answer) = chat.current().and_then(|s| s.view.answering().filter(|answer| !s.view.answer_secret(*answer, &chat.status))) else { return false };
        let Some(stream) = chat.current_mut() else { return false };
        let Some(editor) = stream.view.answer_editor(answer) else { return false };
        let selected = editor.selection();
        if selected.is_empty() {
            return false;
        }
        if !cx.set_clipboard_text(&editor.draft.text[selected]) {
            self.error(self.lang().t(L::Clipboard));
            return true;
        }
        if cut {
            editor.insert("", false);
            stream.draw.clear();
        }
        self.copy = None;
        self.clipboard = None;
        true
    }
    fn deliver(&mut self, to: &Recipient, text: &str, typing: bool) {
        if let Recipient::Answer(id, scope, answer) = to {
            let Some(chat) = self.chats.get_mut(id) else { return };
            let Some(s) = chat.streams.get_mut(scope) else { return };
            if s.view.answer(*answer, text, &chat.status) == Some(false) {
                self.answer_too_long();
                return;
            }
            s.draw.clear();
            return;
        }
        let summary = matches!(*to, Recipient::Dialog(field, _) if self.dialog(field).is_some_and(|p| matches!(p.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_))));
        let Some(e) = self.destination(to) else { return };
        let kept = e.draft.text.len() - e.selection().len();
        match *to {
            Recipient::Dialog(..) if summary => {
                if text.len() > recovery::CONTEXT_LIMIT.saturating_sub(kept) {
                    self.error(self.lang().t(L::ContextLimit));
                    return;
                }
                e.insert(text, typing);
            }
            Recipient::AutoCompact(..) => {
                if kept + text.len() <= 32 && !text.contains(['\n', '\r']) {
                    e.insert(text, typing);
                }
            }
            Recipient::Dialog(..) => {
                let limit = 4096usize.saturating_sub(kept);
                e.insert(&text[..text.floor_char_boundary(limit.min(text.len()))].replace(['\n', '\r'], " "), typing)
            }
            Recipient::Question(..) if kept + text.len() > 16384 => {
                self.answer_too_long();
                return;
            }
            Recipient::Queue(..) if kept + text.len() > syntra_core::records::MAX_QUEUE_TEXT => {
                self.error(if self.lang().0 { "Максимальный размер сообщения в очереди — 1 МиБ." } else { "A queued message can contain up to 1 MiB of text." });
                return;
            }
            _ => e.insert(text, typing),
        }
        let covered = matches!(*to, Recipient::Dialog(_, editor) if self.preferences.search_covered(editor));
        match *to {
            Recipient::Composer(id) => self.edited(Field::Composer(id), text.len()),
            Recipient::Question(id, block, i) => self.edited(Field::Question(id, block, i), text.len()),
            Recipient::Dialog(field, _) if !covered => self.edited(Field::Dialog(field), text.len()),
            _ => {}
        }
    }
    pub(super) fn prepare_current_composer(&mut self) {
        let active = self.current().filter(|_| !self.navigation.hidden);
        if let Some((target, _)) = &self.prepared_codex {
            let same = active.and_then(|id| self.chats.get(&id)).is_some_and(|c| c.meta.history.login.is_none() && c.meta.provider == ProviderKind::Codex && c.meta.root.target == *target && !c.meta.root.path.is_empty() && self.settings.enabled(ProviderKind::Codex));
            if !same {
                self.effects.push(Effect::ReleasePreparedCodex { target: target.clone() });
                self.prepared_codex = None;
            }
        }
        if let Some(id) = active {
            self.prepare_codex(id);
        }
    }

    fn prepare_codex(&mut self, id: SessionId) {
        let Some(chat) = self.chats.get(&id) else { return };
        let target = &chat.meta.root.target;
        if self.navigation.hidden
            || chat.meta.history.login.is_some()
            || chat.meta.provider != ProviderKind::Codex
            || chat.status.connection.is_some()
            || !matches!(chat.status.link, Link::Idle)
            || chat.pending.is_some()
            || chat.meta.archived
            || chat.scope != Scope::Foreground
            || chat.meta.root.path.is_empty()
            || chat.meta.history.issue.is_some()
            || !self.settings.enabled(ProviderKind::Codex)
            || self.prepared_codex.as_ref().is_some_and(|(t, at)| t == target && at.elapsed() < Duration::from_secs(10))
            || !self.targets.contains(target)
            || self.availability.is_stale(target, ProviderKind::Codex)
            || self.current() != Some(id)
        {
            return;
        }
        if chat.editor.draft.text.trim_start().starts_with('/') {
            return;
        }
        match self.hosts.get(target) {
            Some(HostStatus::Ready(facts)) if target.accepts(chat.meta.facts.as_deref(), facts).is_ok() => {}
            None | Some(HostStatus::Connecting) if target.is_local() => {}
            _ => return,
        }
        if !matches!(self.setup.get(&(ProviderKind::Codex, target.clone(), None)), None | Some(ProviderSetup::Unknown | ProviderSetup::Checking | ProviderSetup::Ready { .. })) {
            return;
        }
        self.prepared_codex = Some((target.clone(), Instant::now()));
        self.effects.push(Effect::PrepareCodex { target: target.clone() });
    }

    fn edited(&mut self, f: Field, inserted: usize) {
        if let Field::Question(id, block, i) = f {
            if let Some(c) = self.chats.get_mut(&id) {
                c.questions.edited(block, i);
            }
        }
        if let Field::Composer(id) = f {
            if let Some(chat) = self.chats.get_mut(&id) {
                chat.invalidate_pending_suggestion();
            }
            if inserted != 0 {
                self.prepare_codex(id);
            }
            self.suggest(id, inserted);
        }
        if let Field::Dialog(id) = f {
            if self.importing.owns(id) {
                self.import_edited(id);
                return;
            }
            if self.preferences.suspended.as_ref().is_some_and(|p| p.field == id && p.kind == Panel::Settings) {
                self.settings_search();
                return;
            }
            if let Some(p) = self.popup.as_mut().filter(|p| p.field == id) {
                if p.viewer.is_some() {
                    return;
                }
                if matches!(p.kind, Panel::Workers(..)) {
                    self.refresh_worker_search();
                    return;
                }
                self.found.clear();
                self.history.clear();
                p.scroll.jump(0.);
                p.selected = 0;
                p.filters.open = None;
                if p.kind == Panel::Palette {
                    p.entries.clear();
                }
                if p.kind == Panel::Settings {
                    self.settings_search();
                    return;
                }
                if matches!(p.kind, Panel::Find(_)) {
                    p.editor.due = (!p.editor.draft.text.is_empty()).then(|| Instant::now() + Duration::from_millis(120));
                    return;
                }
                let query = p.editor.draft.text.clone();
                if query.is_empty() {
                    return;
                }
                if p.kind == Panel::Palette {
                    self.effects.push(Effect::SearchHistory { query });
                }
            }
        }
    }
    pub(super) fn arrange_editor(&mut self, f: Field, k: Key, m: Mods, cx: &mut dyn WindowCx) {
        let nearby = self.surface.composer_metrics.filter(|_| matches!(f, Field::Composer(_)));
        if let Some(e) = self.editor(f) {
            e.arrange(k, m, nearby, cx);
        }
    }
    pub(super) fn edit_key(&mut self, f: Field, k: Key, m: Mods, cx: &mut dyn WindowCx) {
        if m.ctrl && m.alt && matches!(k, Key::Char(_)) {
            return;
        }
        if m.ctrl && k == Key::Char('v') || m.shift && k == Key::Insert {
            let Some(to) = self.recipient(f) else { return };
            if let Some(t) = self.request(Request::Clipboard(to)) {
                if let Field::Composer(id) = f {
                    self.prepare_codex(id);
                }
                cx.request_clipboard(t)
            }
            return;
        }
        self.arrange_editor(f, k, m, cx);
        if let Some(e) = self.editor(f) {
            let before = e.draft.revision;
            if m.ctrl && matches!(k, Key::Char('c' | 'x') | Key::Insert) {
                let r = e.selection();
                if r.is_empty() {
                    if let Field::Composer(id) = f {
                        if k != Key::Char('x') {
                            self.doc_event(id, &Event::Key { key: Key::Char('c'), mods: Mods::CTRL, pressed: true, repeat: false }, cx);
                        }
                    }
                    return;
                }
                if !cx.set_clipboard_text(&e.draft.text[r]) {
                    self.error(self.lang().t(L::Clipboard));
                    return;
                }
                if k == Key::Char('x') {
                    e.insert("", false)
                }
                self.copy = None;
                self.clipboard = None;
            } else {
                e.key(k, m);
                if before == e.draft.revision {
                    if let Field::Composer(id) = f {
                        if matches!(k, Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down) {
                            self.suggest(id, 0);
                        }
                    }
                    return;
                }
            }
            self.edited(f, 0)
        }
    }
    fn bring_choice_back(&mut self) -> bool {
        let Some(Holder::Control(held)) = self.holder() else { return false };
        let Some(pop) = &mut self.popup else { return false };
        let Some(item) = pop.entries.get(pop.selected).filter(|i| i.action == held && !pop.reveal && pop.selected >= pop.fixed_rows) else { return false };
        let clipped = matches!(item.decor, Decor::Stop) && pop.drawn.end != usize::MAX && !self.surface.actions.iter().any(|(_, shown, _)| *shown == held);
        pop.reveal = clipped || !pop.drawn.contains(&pop.selected);
        pop.reveal
    }
    fn focus_dialog(&mut self, a: Action) {
        let Some(pop) = self.popup.as_mut() else { return };
        if let Action::Viewer(key, step) = a {
            if let Some(viewer) = pop.viewer.as_mut() {
                viewer.focus_step(key, step);
            }
        } else if let Action::Field(field) = a {
            if pop.kind == Panel::Settings && !matches!(field, Field::Dialog(id) if self.importing.owns(id)) {
                self.settings_search();
            }
            self.focus_field(field);
        } else if matches!(a, Action::Import(_)) {
            self.focus_import(a);
            self.preferences.query = false;
        } else if let Some(index) = pop.entries.iter().position(|i| i.action == a && a != Action::Disabled) {
            pop.selected = index;
            pop.reveal = true;
            pop.worker_list.focus_rows();
            if pop.kind == Panel::Settings {
                self.preferences.query = false;
            }
        }
    }
    fn cycle(&mut self, back: bool, regions: bool) {
        let choices: Vec<_> = self.surface.actions.iter().filter(|(_, a, _)| !matches!(a, Action::Disabled | Action::Focus(_) | Action::Dismiss)).collect();
        if choices.is_empty() {
            return;
        }
        let cur = choices
            .iter()
            .position(|(id, a, _)| Some(*id) == self.focus_node && Some(a) == self.focused.as_ref())
            .or_else(|| choices.iter().position(|(_, a, _)| Some(a) == self.focused.as_ref() || self.focused.is_none() && matches!(a,Action::Field(f) if Some(*f)==self.field())))
            .unwrap_or(0);
        let mut last = None;
        for step in 1..=choices.len() {
            let n = choices.len();
            let i = if back { (cur + n - step) % n } else { (cur + step) % n };
            let (id, a, r) = choices[i];
            if regions && *r == self.focus {
                continue;
            }
            if regions && back {
                if last.is_some_and(|(_, _, prev)| prev != *r) {
                    break;
                }
                last = Some((*id, a, *r))
            } else {
                last = Some((*id, a, *r));
                break;
            }
        }
        if let Some((id, a, r)) = last {
            self.focus_node = Some(id);
            let a = a.clone();
            if let Action::Doc(id) = a {
                self.focus_session(id);
            }
            self.focus = r;
            self.focused = Some(a.clone());
            if let Action::Field(f) = a {
                self.focus_field(f)
            }
        }
    }
    fn key(&mut self, k: Key, m: Mods, repeat: bool, cx: &mut dyn WindowCx) {
        use Key::*;
        if let Some(id) = self.return_composer.take().filter(|id| self.current() == Some(*id) && self.popup.is_none() && self.focus == Region::Document) {
            if k == Tab && m == Mods::NONE {
                self.focus_field(Field::Composer(id));
                return;
            }
        }
        if self.process_tip_key(k, repeat) {
            return;
        }
        if self.suggestion_key(k, m, repeat, cx) {
            return;
        }
        let k = match k {
            Char(c) => Char(c.to_ascii_lowercase()),
            _ => k,
        };
        if self.popup.is_none() {
            if let Some((Typing::Answer(id), _)) = self.typing() {
                if m.ctrl && !m.alt && matches!(k, Char('c' | 'x') | Insert) && self.copy_answer(id, k == Char('x'), cx) {
                    return;
                }
                let editing = !m.alt && matches!(k, Up | Down | Left | Right | Home | End | Backspace | Delete | Enter | Space) || m.ctrl && !m.alt && matches!(k, Char('a' | 'z' | 'y'));
                if editing && self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.question_editor().is_some()) {
                    self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
                    return;
                }
            }
        }
        if matches!(k, Enter | Space) && self.bring_choice_back() {
            return;
        }
        if self.worker_key(k, m, repeat, cx) {
            return;
        }
        if self.popup.is_none() && self.queue_key(k, m, repeat, cx) {
            return;
        }
        if self.popup.is_none() && self.capture.is_none() && !self.stats.open {
            if k == Escape {
                if let Some(Action::Doc(id)) = self.hover {
                    if self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.has_preview()) {
                        self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
                        return;
                    }
                }
            }
            if let Some(id) = self.current() {
                if let Some(stream) = self.chats.get(&id).and_then(Chat::current) {
                    let (key, mods) = self.shortcut_keys(k, m).unwrap_or((Other, Mods::NONE));
                    let enter = mods.alt && !mods.ctrl && !mods.shift && matches!(key, Up | Down) && stream.document.prompts().len() > 1;
                    let traverse = stream.view.keyboard_preview() && mods == Mods::NONE && matches!(key, Up | Down | PageUp | PageDown | Home | End | Enter | Space | Escape);
                    if enter || traverse {
                        if matches!(self.focused, Some(Action::DocumentItem(_, node)) if stream.view.answer_node(node)) {
                            self.focused = Some(Action::Doc(id));
                        }
                        self.doc_event(id, &Event::Key { key, mods, pressed: true, repeat }, cx);
                        return;
                    }
                    if stream.view.keyboard_preview() {
                        self.doc_event(id, &Event::Key { key: Escape, mods: Mods::NONE, pressed: true, repeat: false }, cx);
                    }
                }
            }
        }
        let editor_key = !m.alt
            && (matches!(k, Home | End | Left | Right | Backspace | Delete)
                || matches!(k, Up | Down | PageUp | PageDown) && (self.popup.is_none() || m.shift || m.ctrl || self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_))))
                || m.ctrl && matches!(k, Char('a' | 'c' | 'x' | 'v' | 'y' | 'z') | Insert)
                || m.shift && k == Insert);
        if editor_key && self.capture.is_none() {
            if let Some(field) = self.field().filter(|f| !matches!(f, Field::Side(_)) && !self.ignore_settings_text()) {
                let navigation = m == Mods::CTRL_SHIFT && matches!(k, Up | Down | Left | Right | PageUp | PageDown) || m == Mods::CTRL && k == End;
                let workspace_move = navigation && matches!(field, Field::Composer(id) if self.chats[&id].editor.draft.text.is_empty() && self.chats[&id].editor.preedit.text.is_empty());
                if !workspace_move {
                    self.edit_key(field, k, m, cx);
                    return;
                }
            }
        }
        if self.popup.is_none() && self.shortcut_keys(k, m) == Some((Char('m'), Mods::CTRL_SHIFT)) {
            if !repeat && self.capture.is_none() {
                self.run(Action::ZoomPane(self.layout.focused()), Rect::default(), cx);
            }
            return;
        }
        if self.popup.is_none() && self.shortcut_keys(k, m) == Some((Char('b'), Mods::CTRL_SHIFT)) {
            if let Some(id) = self.current().filter(|_| !repeat) {
                self.open_side(id, "");
            }
            return;
        }
        if let Some(Action::Question(id, block, questions::Op::Choose(i, j))) = self.focused {
            if self.popup.is_none() && self.current() == Some(id) && k == Enter && !m.alt {
                if !repeat {
                    self.activate_choice(id, block, i, j);
                }
                return;
            }
        }
        if let Some(f @ Field::Question(id, block, _)) = self.field() {
            if matches!(k, Escape | Enter) && !m.alt {
                if let Some(ed) = self.editor(f).filter(|ed| !ed.preedit.text.is_empty()) {
                    if k == Escape {
                        ed.preedit = Preedit::default();
                    }
                } else if k == Escape {
                    self.focus_field(Field::Composer(id));
                } else if m.shift {
                    self.insert(f, "\n", false);
                } else if !repeat {
                    self.submit_question(id, block);
                }
                return;
            }
        }
        if let Some(Field::Side(id)) = self.field() {
            if k == Escape {
                self.side_action(id, side::Op::Close);
                return;
            }
            if k == Enter {
                if m.shift {
                    self.insert(Field::Side(id), "\n", false)
                } else if !repeat {
                    self.side_action(id, side::Op::Send)
                }
                return;
            }
            if k != Tab {
                if m.ctrl && !m.alt && k == Char('c') && self.sides[&id].editor.selection().is_empty() {
                    self.side_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx)
                } else {
                    self.edit_key(Field::Side(id), k, m, cx)
                }
                return;
            }
        }
        if k == Escape && self.dictation.is_some() {
            self.cancel_dictation(cx);
            return;
        }
        if matches!(k, Tab | Escape) && m == Mods::NONE && self.prompt_suggestion_key(k, repeat) {
            return;
        }
        if k == Escape && self.vim_escape() {
            return;
        }
        if let Some(choice) = self.popup.as_ref().filter(|p| p.kind == Panel::Palette).and_then(|p| p.filters.shortcut(k, m)) {
            if !repeat {
                self.palette_filter(choice);
            }
            return;
        }
        if self.work_options_key(k, repeat, cx) || self.settings_key(k, m, repeat) {
            return;
        }
        if k == Escape {
            if self.close_link() {
                return;
            }
            if self.capture.is_some() {
                self.cancel(cx);
                return;
            }
            if self.resume_settings() || self.tuning_back() {
                return;
            }
            if self.popup.take().is_some() {
                return;
            }
            if self.focus == Region::Document {
                if let Some(id) = self.current() {
                    if self.holder() == Some(Holder::Feed(id)) && matches!(self.focused, Some(Action::DocumentItem(..))) {
                        self.focused = Some(Action::Doc(id));
                    }
                    self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
                }
                return;
            }
            if let Some(f) = self.field() {
                if let Some(e) = self.editor(f).filter(|e| !e.preedit.text.is_empty()) {
                    e.preedit = Preedit::default();
                    return;
                }
                if let Field::Composer(id) = f {
                    if self.chats[&id].editor.expanded {
                        self.run(Action::ExpandComposer(id), Rect::default(), cx);
                        return;
                    }
                    self.focus = Region::Document;
                    self.focused = Some(Action::Doc(id));
                    self.return_composer = Some(id);
                }
            }
            return;
        }
        if matches!(k, Enter | Up | Down | Tab | PageDown | PageUp) && self.popup.as_ref().is_some_and(Popup::editable) {
            self.refresh_choices()
        }
        if self.tuning_key(k) {
            return;
        }
        if let Some(p) = self.popup.as_mut() {
            if let Panel::Transcript(id, scope, ..) = &p.kind {
                if m.ctrl && !repeat {
                    let command = match k {
                        Char('c') | Insert => Some(TextCommand::Copy),
                        Char('a') => Some(TextCommand::SelectAll),
                        _ => None,
                    };
                    if let Some(command) = command {
                        let action = Action::Transcript(*id, scope.clone(), command);
                        self.run(action, Rect::default(), cx);
                        return;
                    }
                }
            }
            if matches!(p.kind, Panel::Compare(..)) && matches!(k, Up | Down | Home | End | PageUp | PageDown) {
                let step = if matches!(k, PageUp | PageDown) { self.size.h * 0.4 } else { 28. * self.scale };
                match k {
                    Home => p.editor.scroll_to(0, true),
                    End => p.editor.scroll_to(p.editor.draft.text.len(), false),
                    _ => {
                        p.editor.nudge(if matches!(k, Up | PageUp) { -step } else { step });
                    }
                }
                return;
            }
            if p.kind == Panel::Shortcuts && matches!(k, Up | Down | Home | End | PageUp | PageDown | Tab) {
                let step = if matches!(k, PageUp | PageDown) { 8 } else { 1 };
                let max = p.entries.len().saturating_sub(1);
                p.selected = match k {
                    Home => 0,
                    End => max,
                    Up | PageUp => p.selected.saturating_sub(step),
                    Tab if m.shift => p.selected.saturating_sub(1),
                    _ => (p.selected + step).min(max),
                };
                p.reveal = true;
                return;
            }
            if let Panel::Select(id, Selector::Model) = p.kind {
                if matches!(k, Left | Right) {
                    let providers = self.settings.enabled_providers().collect::<Vec<_>>();
                    let current = self.chats.get(&id).and_then(|c| providers.iter().position(|p| *p == c.meta.provider));
                    let next = match current {
                        Some(i) if k == Left => i.checked_sub(1),
                        Some(i) => Some(i + 1),
                        None if k == Left => Some(0),
                        None => providers.len().checked_sub(1),
                    };
                    if let Some(provider) = next.and_then(|i| providers.get(i).copied()) {
                        self.switch_provider(id, provider);
                    }
                    return;
                }
            }
            if p.confirmation() {
                let step = (self.size.h * 0.25).min(76. * self.scale);
                match k {
                    Tab if m.alt || m.ctrl => return,
                    Home => p.scroll.jump(0.),
                    End => p.scroll.jump_to_end(),
                    PageUp | PageDown => {
                        p.scroll.nudge(if k == PageUp { -step } else { step });
                    }
                    _ => {}
                }
                if matches!(k, Home | End | PageUp | PageDown) {
                    return;
                }
            }
            if (p.confirmation() || matches!(p.kind, Panel::Settings | Panel::Workers(..) | Panel::Select(_, Selector::Effort))) && matches!(k, Left | Right | Tab | Up | Down | PageUp | PageDown) {
                self.tabbed = true;
            }
            if (matches!(k, Up | Down | Tab | PageDown | PageUp) || p.confirmation() && matches!(k, Left | Right)) && !p.entries.is_empty() {
                let n = p.entries.len();
                let back = matches!(k, Up | Left | PageUp) || k == Tab && m.shift;
                let step = if matches!(k, PageUp | PageDown) { 8.min(n) } else { 1 };
                for j in 0..n {
                    let jump = if j == 0 { step } else { 1 };
                    p.selected = (p.selected + if back { n - jump } else { jump }) % n;
                    if p.entries[p.selected].action != Action::Disabled {
                        break;
                    }
                }
                p.reveal = true;
                p.arrowed = Some(p.editor.draft.revision);
                return;
            }
            let toggling = k == Space && m == Mods::NONE && matches!(p.kind, Panel::Stats(statistics::Menu::Values(_))) && p.arrowed == Some(p.editor.draft.revision);
            if k == Enter && matches!(p.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_)) {
                if !p.editor.preedit.text.is_empty() {
                    return;
                }
                if m.shift {
                    let field = Field::Dialog(p.field);
                    self.insert(field, "\n", false);
                    return;
                }
            }
            if toggling {
                let chosen = p.entries.get(p.selected).map(|i| i.action.clone()).filter(|_| !repeat);
                let field = p.field;
                self.spent_key = Some(Space);
                if self.refuse_paste_commit(PasteTarget::Dialog(field)) {
                    return;
                }
                if let Some(Action::Stats(op)) = chosen {
                    self.stats_action(op, Rect::default(), cx);
                }
                return;
            }
            if k == Enter || k == Space && (!p.editable() || p.kind == Panel::Settings && !self.preferences.query) {
                if !repeat {
                    if let Some(a) = p.entries.get(p.selected).map(|i| i.action.clone()) {
                        self.run(a, Rect::default(), cx)
                    }
                }
                return;
            }
            if let Some(f) = self.field() {
                self.edit_key(f, k, m, cx)
            }
            return;
        }
        if self.sidebar_key(k, m, repeat, cx) {
            return;
        }
        let Some((k, m)) = self.shortcut_keys(k, m) else { return };
        let old = self.active();
        let pane = self.layout.focused();
        let side = match k {
            Left => Some(Side::Left),
            Right => Some(Side::Right),
            Up => Some(Side::Top),
            Down => Some(Side::Bottom),
            _ => None,
        };
        self.tabbed |= matches!(k, Tab | F(6));
        if k == F(3) && !m.ctrl && !m.alt && !repeat && self.current().and_then(|id| self.chats.get_mut(&id)).and_then(Chat::current_mut).is_some_and(|s| s.view.next_prompt_match(m.shift)) {
            self.refresh_docs = true;
            return;
        }
        if k == F(8) && m == Mods::NONE {
            if !repeat {
                self.run(Action::NextAttention, Rect::default(), cx)
            }
            return;
        }
        if k == F(1) {
            self.show(Panel::Shortcuts, Rect::default());
            return;
        }
        if m.alt && !m.ctrl && matches!(k, Left | Right) {
            self.run(Action::Back(k == Left), Rect::default(), cx);
            return;
        }
        if !m.ctrl && side.is_some() {
            let delta = if matches!(k, Left | Up) { -16. } else { 16. };
            match self.focused {
                Some(Action::Resize) => {
                    self.settings.sidebar_width = (self.settings.sidebar_width + delta).clamp(220., 420.);
                    self.save_settings();
                    return;
                }
                Some(Action::Divider(i, _)) => {
                    if let Some(d) = self.solved.dividers.get(i) {
                        self.splits.manual = true;
                        let _ = self.layout.resize_divider(&d.path, d.index, delta * self.scale, self.space, MinSize { w: MIN.w * self.scale, h: MIN.h * self.scale }, self.scale);
                        self.save_layout()
                    }
                    return;
                }
                _ => {}
            }
        }
        if m.ctrl {
            if m.shift && matches!(k, PageUp | PageDown) {
                if let Some(tab) = old {
                    if let Ok(p) = self.layout.pane(pane) {
                        if let Some(i) = p.tabs.iter().position(|t| t.id == tab) {
                            let index = if k == PageUp { i.saturating_sub(1) } else { (i + 2).min(p.tabs.len()) };
                            if self.layout.move_tab(tab, Destination::Strip { pane, index }).is_ok() {
                                self.changed_layout(old)
                            }
                        }
                    }
                }
                return;
            }
            if let Some(side) = side.filter(|_| m.alt || m.shift) {
                let full = self.zoomed.map(|_| {
                    let k = self.scale;
                    self.layout.solve(self.space, MinSize { w: MIN.w * k, h: MIN.h * k }, k)
                });
                let solved = full.as_ref().unwrap_or(&self.solved);
                if m.alt {
                    if self.layout.move_focus(side, solved).is_ok() {
                        self.changed_layout(old)
                    }
                } else if let Some(t) = old {
                    if self.layout.move_focus(side, solved).is_ok() {
                        let dest = self.layout.focused();
                        let index = self.layout.pane(dest).map_or(0, |p| p.tabs.len());
                        let _ = self.layout.move_tab(t, Destination::Strip { pane: dest, index });
                    } else if !self.allow_split(Source::Existing(t), pane, side) || self.layout.move_tab(t, Destination::Edge { pane, side }).is_err() {
                        return;
                    }
                    self.changed_layout(old)
                }
                return;
            }
            let action = match k {
                Space if m == Mods::CTRL && self.field().is_none() => Some(Action::New(pane)),
                Char('t') => Some(if m.shift { Action::Reopen } else { Action::New(pane) }),
                Char('w') => old.map(Action::Close),
                Char('b') => Some(Action::Sidebar),
                Char('k') if m.shift => self.current().filter(|id| self.chats[id].persisted).map(|id| Action::Open(Panel::Chat(id))),
                Char('p') if m.shift => self.current().map(|id| self.chats[&id].meta.project).filter(|id| id.0 != 0).map(|id| Action::Open(Panel::Project(id))),
                Char('o') => self.current().map(Action::Attach),
                Char('k') => Some(Action::Open(Panel::Palette)),
                Char('f') => self.current().map(|s| Action::Open(Panel::Find(s))),
                Char('l') => self.current().map(|s| Action::Field(Field::Composer(s))),
                Char('\\') | Char('|') | Char('d') => Some(Action::Split(if m.shift { Side::Bottom } else { Side::Right })),
                Char(n @ '1'..='9') if m == Mods::CTRL => {
                    if repeat || self.capture.is_some() || self.field().and_then(|f| self.editor(f)).is_some_and(|e| !e.preedit.text.is_empty()) {
                        return;
                    }
                    if let Ok(tab) = self.layout.jump_to_tab(n as usize - '1' as usize) {
                        if let Some(rail) = self.rails.get_mut(&pane) {
                            rail.shown = None;
                        }
                        if old != Some(tab) {
                            self.changed_layout(old);
                        }
                        if let Some(id) = self.current() {
                            self.focus_field(Field::Composer(id));
                        }
                    }
                    return;
                }
                Tab => {
                    if self.layout.cycle_tabs(if m.shift { -1 } else { 1 }).is_ok() {
                        self.changed_layout(old)
                    }
                    return;
                }
                End if m == Mods::CTRL => self.current().map(Action::Latest),
                Enter => self.current().and_then(|id| self.chats[&id].live().map(|t| Action::Submit(id, Some(t)))),
                _ => None,
            };
            if let Some(a) = action {
                if !repeat {
                    self.run(a, Rect::default(), cx)
                }
                return;
            }
        }
        if k == F(6) || k == Tab {
            self.cycle(m.shift, k == F(6));
            if let Some(Action::DocumentItem(id, node)) = self.focused {
                if self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.prompt_button(node) || s.view.preview_button(node) || s.view.answer_node(node)) {
                    self.focus_session(id);
                    self.focus = Region::Document;
                    self.focused = Some(Action::DocumentItem(id, node));
                    self.doc_event(id, &Event::A11yFocus(node), cx);
                }
            }
            return;
        }
        if k == Apps || k == F(10) && m.shift {
            if let Some(a) = self.focused.clone().or_else(|| self.current().map(|id| Action::Field(Field::Composer(id)))) {
                self.context(&a, Rect::default())
            }
            return;
        }
        if let Some(f) = self.field() {
            if k == Enter {
                if let Field::Composer(id) = f {
                    if !self.chats[&id].editor.preedit.text.is_empty() {
                        return;
                    }
                    if self.settings.enter_sends != m.shift {
                        if !repeat {
                            self.run(Action::Submit(id, None), Rect::default(), cx)
                        }
                    } else {
                        self.insert(f, "\n", false)
                    }
                }
            } else {
                self.edit_key(f, k, m, cx)
            }
        } else if let Some(Holder::Control(a)) = self.holder().filter(|_| matches!(k, Space | Enter)) {
            if !repeat && self.on_screen(&a) {
                self.run(a, Rect::default(), cx)
            }
        } else if self.focus == Region::Document {
            if let Some(Action::DocumentItem(id, node)) = self.focused.clone().filter(|_| matches!(k, Up | Down | Left | Right)) {
                self.focus_feed(id);
                self.doc_event(id, &Event::A11yFocus(node), cx);
            }
            if let Some(id) = self.current() {
                let paste = m.ctrl && k == Char('v') || m.shift && k == Insert;
                let answering = matches!(self.typing(), Some((Typing::Answer(_), _)));
                if !answering && (paste || k == Backspace) {
                    return;
                }
                if let Some(to) = self.typing_recipient().filter(|_| paste) {
                    if let Some(stream) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                        stream.view.show_answer(stream.bounds);
                        stream.draw.clear();
                    }
                    if let Some(token) = self.request(Request::Clipboard(to)) {
                        cx.request_clipboard(token)
                    }
                    return;
                }
                self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
            }
        }
    }
    fn context(&mut self, a: &Action, r: Rect) {
        if let Action::Field(field @ Field::Dialog(_)) = a {
            self.open_edit_menu(*field, r);
            return;
        }
        let p = match a {
            Action::Tab(t) => self.session(*t).filter(|id| self.chats[id].persisted).map(Panel::Chat),
            Action::Reveal(id, _) | Action::Working(id) | Action::Shortcut(_, id) => Some(Panel::Chat(*id)),
            Action::Expand(p) => Some(Panel::Project(*p)),
            Action::Field(f) => {
                self.focus_field(*f);
                Some(Panel::Edit(*f))
            }
            Action::Doc(id) => {
                let Some(c) = self.chats.get(id) else { return };
                let Some(s) = c.current().filter(|s| s.view.allows_text_menu()) else { return };
                let block = if r == Rect::default() {
                    s.view.selection().map(|(_, b)| b.block).or_else(|| {
                        let end = s.visible.end.min(c.blocks);
                        (s.visible.start..end).rev().find_map(|n| s.document.block(BlockId(n)).filter(|b| matches!(b.body, Body::User { .. } | Body::Assistant { .. })).map(|b| b.id))
                    })
                } else {
                    s.view.message_at(r.x - s.shift, r.y, &s.document)
                };
                let quote = if c.scope == Scope::Foreground { s.view.quote_request(&s.document, c.editor.draft.revision) } else { None };
                let panel = Panel::Transcript(*id, c.scope.clone(), block, quote);
                self.focus_session(*id);
                self.focus = Region::Document;
                self.focused = Some(Action::Doc(*id));
                Some(panel)
            }
            _ => None,
        };
        if let Some(p) = p {
            let anchor = if matches!(p, Panel::Chat(_)) && r != Rect::default() { self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == *a && h.area.contains(r.x, r.y)).map_or(r, |h| Rect::new(r.x, h.area.y, 0., h.area.h)) } else { r };
            self.show(p, anchor)
        }
    }
    fn cancel(&mut self, cx: &mut dyn WindowCx) {
        if matches!(self.capture, Some(Capture::Drag(_))) {
            self.transitions.clear_preview();
            self.settle_sidebar();
        }
        if matches!(self.capture, Some(Capture::Effort(_))) {
            self.effort_motion.cancel();
        }
        if matches!(self.capture, Some(Capture::Slider(..))) {
            self.save_settings()
        }
        if let Some(Capture::SideDoc(id)) = self.capture {
            self.side_event(id, &Event::CaptureLost, cx);
        }
        match self.capture.take() {
            Some(Capture::Doc(id)) => {
                self.doc_event(id, &Event::CaptureLost, cx);
            }
            Some(Capture::Divider(drag)) if self.layout == drag.last => {
                self.layout = drag.initial;
                self.splits.manual = true;
                self.save_layout();
            }
            _ => {}
        }
        self.drop = None;
        cx.capture_pointer(false)
    }
    pub(super) fn doc_event(&mut self, id: SessionId, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let unfinished = self.unfinished_answers(id);
        let Some(c) = self.chats.get_mut(&id) else { return false };
        let Some(s) = c.streams.get_mut(&c.scope) else { return false };
        let mut effects = vec![];
        let context = doc::DocContext { root: &c.meta.root, status: &c.status, find: "", budget: &self.layout_budget, leaves: &s.leaves, images: &self.image_info, wheel: self.wheel_step };
        let local = motion::document_event(e, s.shift);
        let hit = s.view.invocation(local.as_ref().unwrap_or(e)).map(|(key, mut rect)| {
            rect.x += s.shift;
            (key, rect)
        });
        let mut response = s.view.event_with_paste(local.as_ref().unwrap_or(e), s.bounds, &mut s.document, &context, &mut effects, &unfinished);
        if let Some(block) = response.refused {
            let reason = self.unfinished(|to| matches!(to, Recipient::Answer(session, _, (card, _)) if *session == id && *card == block));
            self.error(self.lang().t(reason.unwrap_or(L::PastePending)));
            return true;
        }
        let link = effects.iter().find_map(|effect| {
            if let Effect::ResolveLink { .. } = effect {
                let anchor = match *e {
                    Event::MouseDown { x, y, .. } | Event::MouseUp { x, y, .. } => Rect::new(x, y, 1., 1.),
                    _ => hit.map_or(Rect::default(), |(_, rect)| rect),
                };
                Some((anchor, c.scope.clone()))
            } else {
                None
            }
        });
        if response.clipboard.is_some() || response.pending.is_some() {
            self.copy_source = hit.map(|(key, _)| (id, c.scope.clone(), key));
            self.copy_anchor = hit.map(|(_, rect)| rect);
        }
        if response.redraw {
            s.draw.clear()
        }
        let retry = response.retry;
        let edit_prompt = response.edit_prompt;
        let metrics = response.metrics.take().map(|(block, summary)| (block, summary, c.meta.provider, c.meta.root.target.clone()));
        if response.capture {
            self.capture = Some(Capture::Doc(id));
        }
        let content = response.content.take().map(|content| (content, c.meta.root.clone()));
        if let Some(picture) = response.gallery.take() {
            let from = gallery::Conversation { session: id, stream: c.scope.clone(), root: c.meta.root.clone(), blocks: s.document.len() as u32, codex: c.meta.provider == ProviderKind::Codex };
            self.open_gallery(picture, Some(from));
        }
        if let Some((content, root)) = content {
            self.open_content(content, root);
        }
        if let Some(key) = response.locate_image.take() {
            if let Some(token) = self.request(Request::LocateImage(id, key)) {
                let title = if self.lang().0 { "Выберите исходное изображение для сохранения в чате" } else { "Choose the original image to save in this chat" };
                cx.pick_files(token, title, false);
            }
        }
        if let Some(worker) = response.worker.take() {
            self.run(Action::Stream(id, Some(worker)), Rect::default(), cx);
        }
        if let Some(approval) = response.grant {
            if let Some(turn) = self.chats.get(&id).and_then(|c| {
                let turn = &c.status.turn.as_ref()?.id;
                c.grant_option(approval, turn).map(|_| turn.clone())
            }) {
                self.show(Panel::Grant(id, approval, turn), Rect::default());
            }
        }
        if response.approval_mode {
            self.run(Action::ApprovalMode(id), hit.map_or(Rect::default(), |(_, rect)| rect), cx);
        }
        if response.quota {
            self.run(Action::Open(Panel::Quota), Rect::default(), cx);
        }
        cx.set_cursor(response.cursor);
        let redraw = response.redraw;
        self.doc_result(response, effects);
        if let Some((block, summary, provider, target)) = metrics {
            self.show_turn_metrics(id, block, provider, &target, summary, hit.map_or(Rect::default(), |(_, rect)| rect));
        }
        if let Some(block) = edit_prompt {
            self.edit_blocked_prompt(id, block);
        }
        if let Some(block) = retry {
            self.repeat_prompt(id, block, None)
        }
        if let Some((anchor, scope)) = link {
            if let Some(popup) = self.popup.as_mut().filter(|p| matches!(p.kind, Panel::Link(..))) {
                popup.anchor = anchor;
                popup.preview_image = matches!(e, Event::MouseUp { button: MouseButton::Left, .. } | Event::Key { key: Key::Enter | Key::Space, .. } | Event::A11yInvoke(_));
                self.link_source = hit.map(|(key, _)| (id, scope, key));
            }
        }
        redraw
    }
    pub(super) fn send_answer(&mut self, id: SessionId, mode: crate::transcript::ReplyMode, text: String, answers: Option<Arc<QuestionReply>>) -> Result<(), String> {
        let Some(c) = self.chats.get_mut(&id) else { return Err(text) };
        let queue = mode == crate::transcript::ReplyMode::Queue;
        if c.scope != Scope::Foreground
            || !self.settings.enabled(c.meta.provider)
            || c.status.turn.is_some() && (c.status.link != Link::Ready || c.status.connection.is_none())
            || c.clear_failed
            || !c.persisted
            || c.meta.root.path.is_empty()
            || c.pending.is_some()
            || c.outbox.adding.is_some()
            || c.outbox.taking.is_some()
            || c.clearing.is_some()
            || c.meta.archived
            || c.meta.history.issue.is_some()
            || c.status.approvals.iter().any(|p| !queue || !p.request.pinned_question() || p.worker.is_some())
            || !queue && if c.live().is_some() { !c.can_steer() } else { !c.outbox.state.items.is_empty() }
        {
            self.error(if self.lang().0 { "Сейчас отправить нельзя. Ответ сохранён." } else { "Cannot send now. Your answer has been kept." });
            return Err(text);
        }
        if !c.opened {
            let Some(external) = c.meta.external_id.clone() else { return Err(text) };
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::Resume(external) });
            c.opened = true;
        }
        let message = NativeId::unique();
        c.pending_reply = Some(message.clone());
        if queue {
            let item = Arc::new(QueueItem { answers, message, draft: Draft { text, ..Default::default() } });
            c.outbox.adding = Some(item.clone());
            self.effects.push(Effect::Enqueue { session: id, item, during: c.live(), settings: c.meta.settings.clone() });
        } else {
            let submission = Submission { answers, session: id, message, draft_revision: 0, text: text.into(), attachments: vec![], settings: c.next_settings(models::chat_catalogue(&self.setup, c)), steer: c.live() };
            c.follow_on_submit();
            c.pending = Some(submission.clone());
            self.effects.push(Effect::Submit(submission));
        }
        Ok(())
    }

    pub(super) fn append_answer(&mut self, id: SessionId, mut text: String) {
        if let Some(chat) = self.chats.get_mut(&id).filter(|chat| chat.scope == Scope::Foreground) {
            let end = chat.editor.draft.text.len();
            if end > 0 && !chat.editor.draft.text.ends_with('\n') {
                text.insert(0, '\n');
            }
            chat.editor.select(end, false);
            chat.prompt_suggestion = None;
            chat.vim_normal = false;
            let field = Field::Composer(id);
            self.focus_field(field);
            self.insert(field, &text, false);
        }
    }
    pub(super) fn transcript_command(&mut self, id: SessionId, scope: Scope, command: TextCommand, anchor: Rect) {
        let active = self.current() == Some(id);
        let Some(chat) = self.chats.get_mut(&id).filter(|c| c.scope == scope && c.current().is_some()) else {
            if matches!(command, TextCommand::Quote(_)) {
                self.error(self.lang().t(L::QuoteChanged));
            }
            return;
        };
        if let TextCommand::Quote(quote) = &command {
            let error = if !active || scope != Scope::Foreground {
                Some(L::QuoteChanged)
            } else if !chat.editor.preedit.text.is_empty() {
                Some(L::QuoteIme)
            } else if quote.draft_revision() != chat.editor.draft.revision {
                Some(L::QuoteDraft)
            } else {
                None
            };
            if let Some(reason) = error {
                self.error(self.lang().t(reason));
                return;
            }
        } else {
            self.copy_source = None;
            self.copy_anchor = Some(anchor);
        }
        let Some(stream) = chat.current_mut() else { return };
        let mut effects = vec![];
        let result = stream.view.text_command(command, &mut stream.document, &mut effects);
        stream.draw.clear();
        match result.quote {
            Some(Ok(text)) => {
                chat.editor.append_quote(&text);
                let field = Field::Composer(id);
                self.focus_field(field);
                self.edited(field, 0);
            }
            Some(Err(reason)) => self.error(self.lang().t(reason)),
            None => self.doc_result(result, effects),
        }
    }

    pub(super) fn doc_result(&mut self, response: crate::transcript::Response, effects: Vec<Effect>) {
        for e in effects {
            self.route(e)
        }
        if let Some(t) = response.clipboard {
            self.copy = None;
            self.clipboard = Some(t.into())
        }
        if let Some(t) = response.pending {
            self.copy = Some(t)
        }
    }
    fn down(&mut self, e: &Event, cx: &mut dyn WindowCx) {
        let Event::MouseDown { x, y, button, clicks, mods } = *e else { return };
        if clicks > 1 && self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::FullAccess(_) | Panel::FullDefault | Panel::Grant(..) | Panel::QuitAll)) {
            return;
        }
        self.tabbed = false;
        self.pointer = Some((x, y));
        if let Some(stream) = self.current().and_then(|id| self.chats.get_mut(&id)).and_then(Chat::current_mut) {
            if !stream.bounds.contains(x, y) {
                stream.view.dismiss_navigation();
            }
        }
        let owner = self.popup.as_ref().map(|p| p.field);
        self.copied = None;
        if button == MouseButton::Left && self.grab_choice_scrollbar(x, y) {
            cx.capture_pointer(true);
            return;
        }
        if let Some(ratio) = self.surface.feedback.grab(x, y, owner).filter(|_| button == MouseButton::Left) {
            let offset = self.popup.as_ref().map_or(self.side_scroll, |p| p.viewer.as_ref().map_or(p.scroll, |v| v.source_scroll())).offset();
            self.capture = Some(Capture::Scroll { owner, start: y, offset, ratio });
            cx.capture_pointer(true);
            return;
        }
        if matches!(button, MouseButton::Back | MouseButton::Forward) {
            if self.popup.is_none() {
                self.run(Action::Back(button == MouseButton::Back), Rect::default(), cx);
            } else {
                self.settings_history(button == MouseButton::Back);
            }
            return;
        }
        if !matches!(self.surface.at(x, y), Some((Action::Complete(..), ..))) {
            self.suggestions = None;
        }
        if self.overlay && self.popup.is_none() && y >= 36. * self.scale && x > self.transitions.side_width() + 4. * self.scale {
            self.drawer = false;
            self.overlay = false;
            return;
        }
        let mut target = self.surface.at(x, y);
        if button == MouseButton::Right && matches!(target, Some((Action::Dismiss, ..))) && self.popup.as_ref().is_some_and(|p| !p.persistent()) {
            self.popup = None;
            target = self.surface.beneath_menu(x, y);
        }
        let Some((a, r, _)) = target else {
            self.popup = None;
            return;
        };
        if let Action::Doc(id) = a {
            if button == MouseButton::Left && self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.viewer_at(x - s.shift, y)) {
                self.doc_event(id, e, cx);
                if self.capture.is_some() {
                    cx.capture_pointer(true);
                }
                return;
            }
        }
        if clicks == 2 && button == MouseButton::Left && self.popup.is_none() {
            if matches!(a, Action::Question(..) | Action::Queue(..) | Action::QueueFinish(..) | Action::QueueUndo(..)) {
                return;
            }
            if let Action::Tab(tab) = a {
                if let Some(pane) = self.layout.home(tab).filter(|p| self.layout.focus_history().len() > 1 && self.layout.pane(*p).is_ok_and(|pane| pane.active == Some(tab))) {
                    self.run(Action::ZoomPane(pane), r, cx);
                    return;
                }
            }
            if let Action::Divider(i, _) = a {
                let k = self.scale;
                if self.solved.dividers.get(i).is_some_and(|d| self.layout.equalize(d, self.space, MinSize { w: MIN.w * k, h: MIN.h * k }, k).is_ok()) {
                    self.save_layout();
                }
                return;
            }
            if let Action::Focus(id) = a {
                if self.rails.get(&id).is_some_and(|rail| rect(rail.strip).contains(x, y)) {
                    self.run(Action::New(id), r, cx);
                    return;
                }
            }
        }
        if button == MouseButton::Right {
            if let Action::Doc(id) = a {
                if self.doc_event(id, e, cx) {
                    return;
                }
            }
            self.context(&a, Rect::new(x, y, 0., 0.));
            return;
        }
        if button == MouseButton::Middle {
            match a {
                Action::Tab(t) => self.run(Action::Close(t), r, cx),
                Action::Field(f) if self.recipient(f).is_some_and(|to| self.primary_selection(to, cx)) => {
                    self.focus_field(f);
                    if let Some(editor) = self.editor(f) {
                        editor.pointer(x, y, false, 1);
                    }
                }
                Action::Doc(id) if self.popup.is_none() && self.capture.is_none() => {
                    if let Some((node, answer)) = self.chats.get(&id).and_then(Chat::current).and_then(|s| s.view.edit_at(x - s.shift, y)) {
                        if self.primary_selection(Recipient::Answer(id, self.chats[&id].scope.clone(), answer), cx) {
                            self.focus_session(id);
                            self.focus = Region::Document;
                            self.focused = None;
                            self.doc_event(id, &Event::A11yInvoke(node), cx);
                        }
                    } else if let Some(pane) = self.pane_at(x, y) {
                        self.begin_autoscroll(pane, id, x, y, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        if !matches!(a, Action::Close(_)) {
            self.attention.inherited = None;
        }
        if !self.stats.open && self.popup.is_none() && !matches!(a, Action::Tab(_) | Action::Close(_) | Action::New(_) | Action::Divider(..) | Action::Resize) {
            if let Some(p) = self.pane_at(x, y).filter(|_| x >= self.space.x && !self.on_side(x, y)) {
                if p != self.layout.focused() {
                    let old = self.active();
                    let _ = self.layout.focus(p);
                    self.changed_layout(old)
                }
            }
        }
        if matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::Select(_, Selector::Effort))) {
            match &a {
                Action::Pick(_, Choice::Fast(_)) => self.effort_motion.press_button(0),
                Action::Pick(_, Choice::ResetModel) => self.effort_motion.press_button(1),
                _ => {}
            }
        }
        match a {
            Action::Expand(_) if self.popup.is_none() && !self.archive && x >= r.x + 38. * self.scale => self.begin_drag(a, x, y),
            Action::Tab(_) | Action::New(_) | Action::NewIn(..) if self.popup.is_none() => self.begin_drag(a, x, y),
            _ if self.popup.is_none() && self.on_side(x, y) && a.drag_session().is_some() => self.begin_drag(a, x, y),
            Action::Pick(id, Choice::Effort(_)) => {
                if self.effort_motion.press(x) {
                    self.capture = Some(Capture::Effort(id));
                }
            }
            Action::Setting(Setting::Slider(kind)) => {
                self.adjust_slider(kind, r, x);
                self.capture = Some(Capture::Slider(kind, r))
            }
            Action::Side(id, side::Op::Resize) => self.capture = Some(Capture::SideResize(id)),
            Action::Side(id, side::Op::Body) => {
                self.focus_field(Field::Side(id));
                self.side_event(id, e, cx);
            }
            Action::Resize => self.capture = Some(Capture::Resize { width: self.transitions.side_width() / self.scale, open: self.settings.sidebar_open }),
            Action::Divider(i, _) => {
                if let Some(d) = self.solved.dividers.get(i).cloned() {
                    let min = MinSize { w: MIN.w * self.scale, h: MIN.h * self.scale };
                    let initial = self.layout.clone();
                    let mut animation_frame = None;
                    if let Some(target) = self.layout.solve(self.space, min, self.scale).dividers.get(i) {
                        let delta = if d.axis == Axis::Horizontal { d.area.x - target.area.x } else { d.area.y - target.area.y };
                        if delta != 0. {
                            let _ = self.layout.resize_divider(&d.path, d.index, delta, self.space, min, self.scale);
                            animation_frame = Some(self.layout.clone());
                        }
                    }
                    self.splits.manual = true;
                    self.capture = Some(Capture::Divider(Box::new(DividerDrag { divider: d, start: Point { x, y }, initial, animation_frame, last: self.layout.clone() })));
                }
            }
            Action::QueueHandle(id, message) => {
                self.focus_session(id);
                self.capture = Some(Capture::Queue(id, message));
                cx.set_cursor(CursorIcon::Grabbing);
            }
            Action::Field(f) => {
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
                    self.settings_search()
                }
                self.focus_field(f);
                self.prepare_composer |= matches!(f, Field::Composer(_));
                if let Some(ed) = self.editor(f) {
                    ed.pointer(x, y, mods.shift, clicks);
                    self.capture = Some(Capture::Text(f))
                }
            }
            Action::Doc(id) => {
                self.focus = Region::Document;
                self.focused = Some(Action::Doc(id));
                self.doc_event(id, e, cx);
            }
            Action::Queue(_, _, QueueAction::Steer(..) | QueueAction::Now(..) | QueueAction::Edit | QueueAction::Remove) | Action::QueueUndo(..) => {
                if clicks == 1 {
                    self.capture = Some(Capture::OverlayButton(Box::new(a)));
                }
            }
            Action::Window(_) | Action::Dismiss | Action::Disabled => self.run(a, r, cx),
            _ if self.popup.as_ref().is_some_and(Popup::confirmation) => {
                if let Some(field) = owner.filter(|_| clicks == 1) {
                    self.capture = Some(Capture::Confirm(field, Box::new(a)));
                }
            }
            Action::StopGroup(..) if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Workers(..) | Panel::Confirm(..))) => {
                let confirming = self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Confirm(..)));
                if let Some(field) = owner.filter(|_| clicks == 1 || !confirming) {
                    self.capture = Some(Capture::WorkerStop(field, Box::new(a)));
                }
            }
            _ => self.run(a, r, cx),
        }
        if self.capture.is_some() {
            cx.capture_pointer(true)
        }
    }
    fn pane_at(&self, x: f32, y: f32) -> Option<PaneId> {
        self.solved.panes.iter().find(|(_, a)| a.contains(Point { x, y })).map(|v| v.0)
    }
    pub(super) fn on_side(&self, x: f32, y: f32) -> bool {
        y >= 36. * self.scale && x < self.transitions.side_width()
    }
    fn wheel(&mut self, e: &Event, at: (f32, f32), wheel: Wheel, cx: &mut dyn WindowCx) -> bool {
        let (hovered, copied) = (std::mem::replace(&mut self.hover_since, Instant::now()), self.copied.take());
        let moved = self.scroll_at(e, at, wheel, hovered, cx);
        if !moved {
            (self.hover_since, self.copied) = (hovered, copied);
        }
        moved
    }
    fn scroll_at(&mut self, e: &Event, (x, y): (f32, f32), wheel: Wheel, hovered: Instant, cx: &mut dyn WindowCx) -> bool {
        if let Some(Capture::Doc(id)) = self.capture {
            return self.doc_event(id, e, cx);
        }
        if let Some((Action::Side(id, side::Op::Body), ..)) = self.surface.at(x, y) {
            self.side_event(id, e, cx);
            return true;
        }
        if let Some(moved) = self.import_wheel(wheel).or_else(|| self.settings_wheel(x, y, wheel)).or_else(|| self.suggestion_wheel(x, y, wheel)) {
            return moved;
        }
        if let Some(p) = &mut self.popup {
            if p.worker_list.menu.is_some() {
                p.worker_list.menu_reveal = false;
                return p.worker_list.menu_scroll.wheel(wheel);
            }
            if matches!(p.kind, Panel::Workers(..)) {
                self.hover = None;
                self.hover_id = None;
                self.tabbed = false;
                p.worker_wheel(wheel);
                return true;
            }
            if p.follow_check {
                p.follow_check = false;
                p.reveal = false;
            }
            let over_field = matches!(self.surface.at(x, y), Some((Action::Field(Field::Dialog(token)), ..)) if token == p.field);
            let writing = matches!(p.kind, Panel::Compare(..)) || over_field && matches!(p.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_));
            return if writing { p.editor.wheel(wheel) } else { p.scroll.wheel(wheel) };
        }
        if self.on_side(x, y) {
            return self.side_scroll.wheel(wheel);
        }
        let Some(pane) = self.pane_at(x, y) else { return false };
        if self.rails.get(&pane).is_some_and(|r| r.strip.contains(Point { x, y })) {
            if wheel.feel == Feel::Notch && wheel.down() != 0. && self.layout.pane(pane).is_ok_and(|pane| pane.tabs.len() > 1) {
                let old = self.active();
                if self.layout.focus(pane).is_ok() && self.layout.cycle_tabs(if wheel.down() < 0. { -1 } else { 1 }).is_ok() {
                    self.changed_layout(old)
                }
                return true;
            }
            return self.rails.get_mut(&pane).is_some_and(|rail| rail.scroll.wheel_along(wheel));
        }
        let Some(id) = self.layout.pane(pane).ok().and_then(|p| p.active).and_then(|t| self.session(t)) else { return false };
        let target = self.surface.at(x, y).map(|(action, ..)| action);
        let Some(c) = self.chats.get_mut(&id) else { return false };
        let asked = if c.scope == Scope::Foreground { c.questions.wheel(x, y, wheel) } else { None };
        if let Some(moved) = asked {
            return moved;
        }
        if let Some(Action::Field(f @ (Field::Queue(..) | Field::AutoCompact(..)))) = target {
            return self.editor(f).is_some_and(|editor| editor.wheel(wheel));
        }
        if c.outbox.wheel_preview(x, y, wheel) {
            self.hover_since = hovered;
            return true;
        }
        if let Some(moved) = c.limit_text.wheel(x, y, wheel) {
            return moved;
        }
        if c.outbox.contains(x, y) {
            return c.outbox.scroll.wheel(wheel);
        }
        if matches!(target, Some(Action::Field(_))) {
            return c.editor.wheel(wheel);
        }
        self.doc_event(id, e, cx)
    }
    fn moved(&mut self, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let Event::MouseMove { x, y, .. } = *e else { return false };
        let (ox, oy) = self.pointer.replace((x, y)).unwrap_or((x, y));
        let p = Point { x, y };
        match &mut self.capture {
            Some(Capture::WorkerStop(..) | Capture::Confirm(..) | Capture::OverlayButton(..)) => {}
            Some(Capture::Queue(id, _)) => {
                let over = self.chats.get(id).is_some_and(|c| c.outbox.drop_index(x, y).is_some());
                cx.set_cursor(if over { CursorIcon::Grabbing } else { CursorIcon::NotAllowed });
            }
            Some(Capture::ChoiceScroll(grip)) => self.preferences.move_choice_scrollbar(y, *grip),
            Some(Capture::Scroll { owner, start, offset, ratio }) => {
                let value = (*offset + (y - *start) * *ratio).max(0.);
                if let Some(field) = owner {
                    if let Some(p) = self.popup.as_mut().filter(|p| p.field == *field) {
                        if let Some(viewer) = &mut p.viewer {
                            viewer.scroll_source(value);
                        } else {
                            p.scroll.jump(value);
                        }
                        p.reveal = false;
                        p.follow_check = false;
                    }
                } else {
                    self.side_scroll.jump(value.min(self.side_scroll.max()))
                }
            }
            Some(Capture::SideResize(id)) => {
                if let Some(t) = self.sides.get_mut(id) {
                    t.resize(x, y, self.scale)
                }
            }
            Some(Capture::SideDoc(id)) => {
                let id = *id;
                self.side_event(id, e, cx);
            }
            Some(Capture::Drag(d)) => {
                let started = !d.moving && d.origin.drag_session().is_some();
                d.moving = d.tab.moved(p, cx.drag_threshold().clamp(4. * self.scale, 6. * self.scale));
                if !d.moving {
                    return false;
                }
                if started {
                    self.start_sidebar();
                    self.sidebar_dirty = true;
                }
                self.drag_target(p);
                let accepted = matches!(&self.capture, Some(Capture::Drag(d)) if !d.unavailable && (d.pair.is_some() || d.dest.is_some() || d.entry().and_then(|entry| self.sidebar_target(entry, x, y)).is_some()));
                cx.set_cursor(if accepted { CursorIcon::Grabbing } else { CursorIcon::NotAllowed })
            }
            Some(Capture::Effort(id)) => {
                let id = *id;
                self.drag_effort(id, x);
            }
            Some(Capture::Slider(kind, r)) => {
                let (kind, r) = (*kind, *r);
                self.adjust_slider(kind, r, x)
            }
            Some(Capture::Resize { width, open }) => {
                *width = (x / self.scale).clamp(0., 420.);
                *open = *width >= if *open { 112. } else { 164. };
            }
            Some(Capture::Divider(drag)) => {
                if self.layout != drag.last {
                    self.cancel(cx);
                    return true;
                }
                let d = &drag.divider;
                self.splits.manual = true;
                let delta = if d.axis == Axis::Horizontal { x - drag.start.x } else { y - drag.start.y };
                self.layout.clone_from(drag.animation_frame.as_ref().unwrap_or(&drag.initial));
                let _ = self.layout.resize_divider(&d.path, d.index, delta, self.space, MinSize { w: MIN.w * self.scale, h: MIN.h * self.scale }, self.scale);
                drag.last.clone_from(&self.layout);
            }
            Some(Capture::Text(f)) => {
                let f = *f;
                if let Some(ed) = self.editor(f) {
                    ed.pointer(x, y, true, 1)
                }
            }
            Some(Capture::Doc(id)) => {
                let id = *id;
                return self.doc_event(id, e, cx);
            }
            None => {
                let hit = self.surface.at(x, y);
                cx.set_cursor(hit.as_ref().map_or(CursorIcon::Default, |h| h.2));
                let a = hit.map(|h| h.0);
                let mut focus_changed = false;
                if let Some(p) = self.popup.as_mut().filter(|p| !p.confirmation()) {
                    if matches!(p.kind, Panel::Select(_, Selector::Effort) | Panel::Workers(..)) && (x, y) != (ox, oy) {
                        focus_changed = std::mem::take(&mut self.tabbed);
                    }
                    if let Some(index) = p.entries.iter().position(|item| item.action != Action::Disabled && Some(&item.action) == a.as_ref()) {
                        if p.kind == Panel::Settings && p.selected != index {
                            focus_changed = std::mem::take(&mut self.tabbed);
                        }
                        p.selected = index
                    }
                }
                let doc_changed = if let Some(Action::Doc(id)) = a { self.doc_event(id, e, cx) } else { false };
                let hover_id = self.surface.hits.at(x, y).map(|h| self.surface.actions[h.action].0);
                if hover_id == self.hover_id && a == self.hover {
                    return focus_changed || doc_changed || self.stats.open && self.popup.is_none() && self.stats.area.contains(x, y) || self.surface.feedback.crossed((ox, oy), (x, y));
                }
                if let Some(Action::Doc(id)) = self.hover {
                    self.doc_event(id, &Event::MouseLeave, cx);
                }
                self.hover_id = hover_id;
                self.hover = a;
                self.hover_since = Instant::now();
            }
        }
        true
    }
    fn up(&mut self, e: &Event, cx: &mut dyn WindowCx) {
        let Event::MouseUp { x, y, button: MouseButton::Left, .. } = *e else { return };
        if let Some(Capture::Drag(d)) = &self.capture {
            if d.moving {
                let previous = d.pair;
                self.drag_target(Point { x, y });
                if let Some(Capture::Drag(d)) = &mut self.capture {
                    if previous.is_some() && d.pair != previous {
                        d.unavailable = true
                    }
                }
            }
        }
        self.pointer = self.size.contains(x, y).then_some((x, y));
        match self.capture.take() {
            Some(Capture::OverlayButton(action)) => {
                if self.popup.is_none() || self.notification_host.owns(&action) {
                    if let Some((hit, rect, _)) = self.surface.at(x, y).filter(|(hit, _, _)| hit == action.as_ref()) {
                        self.run(hit, rect, cx);
                    }
                }
            }
            Some(Capture::Confirm(field, action)) => {
                if let Some((hit, rect, _)) = self.surface.at(x, y).filter(|(hit, _, _)| hit.same_confirmation(&action) && self.popup.as_ref().is_some_and(|p| p.field == field && p.confirmation())) {
                    self.run(hit, rect, cx);
                }
            }
            Some(Capture::WorkerStop(field, action)) => {
                if self.popup.as_ref().is_some_and(|p| p.field == field && !p.workers_changed && p.worker_list.menu.is_none()) {
                    if let Some((hit, rect, _)) = self.surface.at(x, y).filter(|(hit, _, _)| hit == action.as_ref()) {
                        self.run(hit, rect, cx);
                    }
                }
            }
            Some(Capture::Queue(id, message)) => {
                if let Some(target) = self.chats.get(&id).and_then(|c| c.outbox.drop_index(x, y).and_then(|i| c.outbox.state.items.get(i))) {
                    if message != target.message {
                        self.queue_action(id, message, QueueAction::Reorder(target.message.clone()));
                    }
                }
            }
            Some(Capture::SideDoc(id)) => self.side_event(id, e, cx),
            Some(Capture::Drag(d)) => {
                self.transitions.clear_preview();
                if d.moving && d.entry().is_some() {
                    self.settle_sidebar();
                }
                self.finish_drag(*d, x, y, cx);
            }
            Some(Capture::Resize { width, open }) => {
                self.transitions.toggle_sidebar();
                if open && (width >= 220. || self.settings.sidebar_open) {
                    self.settings.sidebar_width = width.max(220.);
                }
                self.settings.sidebar_open = open;
                self.drawer = open;
                self.save_settings()
            }
            Some(Capture::Effort(id)) => self.release_effort(id, x),
            Some(Capture::Slider(..)) => self.save_settings(),
            Some(Capture::Divider(_)) => self.save_layout(),
            Some(Capture::Doc(id)) => {
                self.doc_event(id, e, cx);
            }
            _ => {}
        }
        cx.capture_pointer(false);
    }
    pub fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        self.held_after_failed_paste = cx.held_after_failed_paste();
        if !self.held_after_failed_paste && matches!(e, Event::Key { pressed: true, .. } | Event::MouseDown { .. } | Event::Text(_) | Event::Commit(_) | Event::A11yInvoke(_)) {
            self.failed_pastes.clear();
        }
        self.direct(e, cx);
        self.held_after_failed_paste = false;
    }

    fn direct(&mut self, e: Event, cx: &mut dyn WindowCx) {
        match &e {
            Event::Text(text) if self.spent_key.is_some_and(|key| key != Key::Space || text == " ") => return,
            Event::Key { key: Key::Space, pressed: true, repeat: true, .. } if self.spent_key == Some(Key::Space) => return,
            Event::Key { .. } | Event::MouseDown { .. } | Event::Focus(false) | Event::Text(_) => self.spent_key = None,
            _ => {}
        }
        if matches!(e, Event::Key { pressed: true, .. } | Event::Text(_) | Event::CompositionStart) {
            self.resume_answer();
        }
        let printing = match e {
            Event::Key { key: key @ (Key::Space | Key::Char(_)), mods, pressed: true, .. } if mods.ctrl == mods.alt => Some((key, self.typing())),
            _ => None,
        };
        self.dispatch(e, cx);
        if let Some((key, before)) = printing {
            let idle = key == Key::Space && !before.as_ref().is_some_and(|(_, reported)| *reported);
            if idle || before.map(|(target, _)| target) != self.typing().map(|(target, _)| target) {
                self.spent_key = Some(key);
            }
        }
    }
    fn notification_event(&mut self, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let held = matches!(&self.capture, Some(Capture::OverlayButton(a)) if self.notification_host.owns(a));
        match *e {
            Event::MouseDown { x, y, button, clicks, .. } if self.capture.is_none() && self.notice_contains(x, y) => {
                self.pointer = Some((x, y));
                if button == MouseButton::Left && clicks == 1 {
                    if let Some(action) = self.notice_hit(x, y) {
                        self.capture = Some(Capture::OverlayButton(Box::new(action)));
                        cx.capture_pointer(true);
                    }
                }
            }
            Event::MouseUp { button: MouseButton::Left, .. } if held => self.up(e, cx),
            Event::MouseMove { x, y, .. } if held || self.capture.is_none() && self.notice_contains(x, y) => {
                self.pointer = Some((x, y));
                self.hover = None;
                self.hover_id = None;
            }
            Event::Wheel { x, y, .. } | Event::MouseUp { x, y, .. } if self.capture.is_none() && self.notice_contains(x, y) => {}
            Event::A11yFocus(id) | Event::A11yInvoke(id) => {
                let Some((_, action, region)) = self.surface.actions.iter().find(|(node, a, _)| *node == id && self.notification_host.owns(a)).cloned() else { return false };
                if matches!(e, Event::A11yFocus(_)) {
                    self.focus = region;
                    self.focused = Some(action);
                    self.focus_node = Some(id);
                } else {
                    let anchor = self.surface.tree.nodes.iter().find(|n| n.id == id).map_or(Rect::default(), |n| n.bounds);
                    self.run(action, anchor, cx);
                }
            }
            Event::Key { key, mods, pressed: true, repeat, .. } => return self.notice_key(key, mods, repeat, cx),
            _ => return false,
        }
        true
    }

    fn dispatch(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if matches!(e, Event::Key { key: Key::Escape, pressed: true, .. }) && self.cancel_update_timer() {
            cx.request_frame();
            return;
        }
        if matches!(e, Event::Focus(false) | Event::Visible(false) | Event::CloseRequested | Event::SessionEnding) {
            self.pause_update_timer();
            self.remember_window(cx);
        }
        if matches!(e, Event::Focus(true)) {
            self.installer_return();
        }
        if matches!(e, Event::Focus(true) | Event::Visible(true)) {
            self.image_files.invalidate();
        }
        if matches!(e, Event::MouseDown { .. } | Event::Wheel { .. } | Event::Key { pressed: true, .. } | Event::Focus(false) | Event::Visible(false) | Event::A11yInvoke(_)) {
            if !matches!(e, Event::Key { .. }) {
                self.return_composer = None;
            }
            if let Some((_, PendingLink::Preview(request, _))) = self.pending_link.take() {
                if let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()).filter(|v| v.resolving == Some(request)) {
                    v.resolving = None;
                    cx.request_frame();
                }
            }
        }
        if let Event::Visible(visible) = &e {
            self.navigation.hidden = !visible;
            self.prepare_composer = true;
            if !visible {
                self.pointer = None;
                self.hover = None;
                self.hover_id = None;
                self.effort_motion = Default::default();
                self.navigation.sleep(&mut self.effects);
            }
        }
        if matches!(e, Event::Focus(true)) && self.attention.background() {
            self.discover_history();
        }
        self.settle_composition(cx);
        if matches!(e, Event::Text(_)) {
            self.cancel_composition(cx);
        }
        let Some(e) = self.composition_event(e) else {
            cx.request_frame();
            return;
        };
        self.attention.event(&e);
        self.process_tip_event(&e);
        self.flush_window(cx);
        if self.closing {
            return;
        }
        match &e {
            Event::Key { key: Key::Escape, pressed: true, .. } if matches!(self.capture, Some(Capture::Drag(_) | Capture::Divider(_))) => {
                self.cancel(cx);
                cx.request_frame();
                return;
            }
            Event::Key { key: Key::Escape, pressed: true, repeat: true, .. } => return,
            Event::Key { key: Key::Escape, pressed: true, .. } if self.cancel_composition(cx) => {
                cx.request_frame();
                return;
            }
            _ => {}
        }
        if self.notification_event(&e, cx) {
            cx.request_frame();
            return;
        }
        if self.autoscroll_event(&e, cx) {
            return;
        }
        if !matches!(e, Event::Clipboard { .. }) && self.gallery.visible() && self.gallery_event(&e, cx) {
            cx.request_frame();
            return;
        }
        if self.edit_menu_event(&e, cx) {
            cx.request_frame();
            return;
        }
        if let Event::MouseDown { x, y, .. } | Event::Wheel { x, y, .. } = e {
            if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..)) && !self.surface.tree.nodes.iter().any(|n| n.id == p.field && n.bounds.contains(x, y))) {
                let from_viewer = self.popup.as_ref().is_some_and(|p| p.link_parent.is_some());
                self.close_link();
                cx.request_frame();
                if from_viewer {
                    self.viewer_event(&e, cx);
                    return;
                }
                if matches!(e, Event::MouseDown { .. }) {
                    self.pointer = Some((x, y));
                    let session = self.visible_session_ids().find_map(|id| {
                        if self.sides.get(&id).is_some_and(|s| s.link_at(x, y)) {
                            Some((id, true))
                        } else {
                            self.chats.get(&id).and_then(Chat::current).filter(|s| s.bounds.contains(x - s.shift, y) && s.view.link_at(x - s.shift, y)).map(|_| (id, false))
                        }
                    });
                    if let Some((id, side)) = session {
                        self.focus_session(id);
                        if side {
                            self.focus_field(Field::Side(id));
                            self.side_event(id, &e, cx);
                        } else {
                            self.focus = Region::Document;
                            self.focused = Some(Action::Doc(id));
                            self.doc_event(id, &e, cx);
                        }
                        if self.capture.is_some() {
                            cx.capture_pointer(true);
                        }
                    }
                    cx.request_frame();
                    return;
                }
            }
        }
        if self.provider_selection(&e, cx) {
            cx.request_frame();
            return;
        }
        if self.popup.as_ref().is_some_and(|p| p.viewer.is_some()) && self.viewer_event(&e, cx) {
            cx.request_frame();
            return;
        }
        if self.stats.open && self.popup.is_none() && self.stats_event(&e, cx) {
            cx.request_frame();
            return;
        }
        self.refresh_docs |= !matches!(&e, Event::Wake | Event::Timer | Event::MouseMove { .. } | Event::MouseLeave | Event::Wheel { .. });
        let mut redraw = true;
        let checking = self.popup.as_ref().filter(|p| matches!(p.kind, Panel::Compare(..)) && p.editor.draft.text.is_empty()).map(|p| p.field);
        match e {
            Event::MouseMove { .. } => redraw = self.moved(&e, cx),
            Event::MouseDown { .. } => self.down(&e, cx),
            Event::MouseUp { .. } => self.up(&e, cx),
            Event::MouseLeave => {
                self.pointer = None;
                if let Some(Action::Doc(id)) = self.hover {
                    self.doc_event(id, &Event::MouseLeave, cx);
                }
                self.hover_id = None;
                self.hover = None;
            }
            Event::Wheel { x, y, dx, dy, precise, mods } => {
                let Some(wheel) = Wheel::new((dx, dy), precise, mods, self.wheel_step, self.scale) else { return };
                redraw = self.wheel(&e, (x, y), wheel, cx)
            }
            Event::Focus(true) => self.prepare_composer |= matches!(self.field(), Some(Field::Composer(_))),
            Event::CaptureLost | Event::Focus(false) | Event::Visible(false) => {
                self.pointer = None;
                self.hover = None;
                self.hover_id = None;
                self.cancel(cx);
                if matches!(e, Event::Focus(false) | Event::Visible(false)) {
                    self.cancel_dictation(cx);
                    self.suggestions = None;
                    self.close_link();
                    if !self.popup.as_ref().is_some_and(|p| self.preferences.suspended.is_some() || p.persistent()) {
                        self.popup = None;
                    }
                    self.save_due(Instant::now(), true);
                }
            }
            Event::Key { key, mods, pressed: true, repeat } => self.key(key, mods, repeat, cx),
            Event::Key { .. } => redraw = false,
            Event::Dictated { token, text } => self.dictated(token, text),
            Event::Text(s) => self.typed(&s, cx),
            Event::Preedit(p) => {
                self.composing = (!p.text.is_empty()).then(|| self.typing_recipient());
                if self.composing.is_some() {
                    self.composition_home.clone_from(&self.composing);
                    self.composition_left = false;
                }
                let typing = self.typing();
                if let Some((Typing::Answer(id), _)) = typing {
                    self.doc_event(id, &Event::Preedit(p), cx);
                } else if let Some(f) = self.field().filter(|_| p.text.is_empty() || typing.is_some()) {
                    if let Field::Composer(id) = f {
                        if let Some(chat) = self.chats.get_mut(&id).filter(|_| !p.text.is_empty()) {
                            chat.invalidate_pending_suggestion();
                        }
                    }
                    if let Some(ed) = self.editor(f) {
                        ed.preedit = p
                    }
                }
            }
            Event::Files { x, y, phase, paths } => {
                self.icon_drop = self.icon_drop_target(x, y).filter(|_| phase != DropPhase::Leave);
                self.drop = self
                    .pane_at(x, y)
                    .filter(|_| self.capture.is_none() && self.popup.is_none() && !self.on_side(x, y))
                    .and_then(|p| self.layout.pane(p).ok()?.active)
                    .and_then(|t| self.session(t))
                    .filter(|id| self.chats.get(id).is_some_and(|c| c.scope == Scope::Foreground) && !self.sides.get(id).is_some_and(|s| s.visible && s.bounds.contains(x, y)));
                if phase == DropPhase::Drop {
                    if let Some(id) = self.icon_drop.take() {
                        self.drop = None;
                        self.drop_icon(id, &paths);
                    } else if let Some(id) = self.drop.take() {
                        self.attach_content(id, Effect::AttachFiles { session: id, paths });
                    }
                }
                if phase == DropPhase::Leave {
                    self.drop = None
                }
            }
            Event::Clipboard { token, content } => self.clipboard(token, content),
            Event::Picked { token, paths } => {
                if let Some(path) = paths.first() {
                    match self.requests.remove(&token) {
                        Some(Request::Program(provider, target)) => self.provider_path(provider, target, Some(path)),
                        Some(Request::Folder(project, session)) => self.add_folder(project, session, path.to_string_lossy().into_owned()),
                        Some(Request::Stats(data)) => self.stats_request(syntra_core::statistics::Task::Export(path.clone(), data)),
                        Some(Request::Export(chat)) => self.start_export(token, chat, path.clone()),
                        Some(Request::Files(session)) => self.attach(session, Effect::AttachFiles { session, paths }),
                        Some(Request::LocateImage(session, key)) if self.chats.contains_key(&session) => self.effects.push(Effect::LocateImage { session, key, path: path.clone() }),
                        Some(Request::Icon(project)) => self.effects.push(Effect::SetProjectIcon { project, source: Some(path.clone()) }),
                        _ => {}
                    }
                } else {
                    self.requests.remove(&token);
                }
            }
            Event::PickFailed { token } => {
                if self.requests.remove(&token).is_some() {
                    self.dialog_unavailable();
                }
            }
            Event::A11yReveal(id) => self.reveal_node(id, cx),
            Event::A11yFocus(id) | Event::A11yInvoke(id) | Event::A11ySetValue { id, .. } | Event::A11ySelect { id, .. } | Event::A11yScrollText { id, .. } => {
                if let Some((_, a, r)) = self.surface.actions.iter().find(|v| v.0 == id && !matches!(v.1, Action::DocumentItem(..))).cloned() {
                    if self.popup.is_some() && r != Region::Menu && !matches!(a, Action::Window(_)) {
                        return;
                    }
                    match e {
                        Event::A11yInvoke(_) => {
                            let session = match &a {
                                Action::Diagnose(review, availability::Step::Inspect) => Some(review.id),
                                Action::SendShared(review) | Action::Open(Panel::SharedFolder(review)) => Some(review.session),
                                _ => None,
                            };
                            if let Some(session) = session.filter(|s| self.current() != Some(*s)) {
                                if !self.visible_session_ids().any(|id| id == session) {
                                    return;
                                }
                                self.focus_session(session);
                            }
                            let anchor = self.surface.tree.nodes.iter().find(|n| n.id == id).map_or(Rect::default(), |n| n.bounds);
                            self.run(a, anchor, cx)
                        }
                        Event::A11yScrollText { at, top, .. } => {
                            if let Action::Field(f) = a {
                                if let Some(ed) = self.editor(f) {
                                    ed.scroll_to(at, top);
                                    cx.request_frame();
                                }
                            }
                        }
                        Event::A11ySelect { start, end, .. } => {
                            if let Action::Field(f) = a {
                                if let Some(ed) = self.editor(f).filter(|e| start <= end && end <= e.draft.text.len()) {
                                    ed.select(start, false);
                                    ed.select(end, true);
                                    self.focus_field(f);
                                    cx.request_frame();
                                }
                            }
                        }
                        Event::A11ySetValue { value, .. } => {
                            if let Action::Field(f) = a {
                                if let Some(ed) = self.editor(f) {
                                    if matches!(f, Field::Composer(_)) && ed.draft.text.len() > composer::EXPOSED_DRAFT {
                                        self.error(self.lang().t(L::DraftTooLong));
                                        cx.request_frame();
                                        return;
                                    }
                                    ed.select_all()
                                }
                                self.insert(f, &value, false)
                            }
                        }
                        _ => {
                            if let Some(pop) = self.popup.as_mut().filter(|p| p.kind == Panel::ProcessUsage) {
                                pop.process_info = if a == Action::ProcessInfo { process_usage::Info::Focus } else { process_usage::Info::Dismissed };
                                cx.request_frame();
                                return;
                            }
                            if self.popup.is_some() {
                                self.focus_dialog(a);
                                cx.request_frame();
                                return;
                            }
                            if let Action::Complete(id, row) = a {
                                self.select_suggestion(id, row);
                                cx.request_frame();
                                return;
                            }
                            self.leave_prompts();
                            if let Action::Doc(id) = a {
                                self.focus_session(id);
                                if let Some(stream) = self.chats.get_mut(&id).and_then(Chat::current_mut) {
                                    stream.view.focus_feed();
                                }
                            }
                            self.focus = r;
                            self.focused = Some(a.clone());
                            if let Action::Field(f) = a {
                                self.focus_field(f)
                            }
                        }
                    }
                } else if let Some(session) = self.doc_nodes.get(&id).copied().filter(|_| self.popup.is_none()) {
                    let range = match e {
                        Event::A11ySelect { start, end, .. } => Some((start, end)),
                        Event::A11yScrollText { .. } => Some((0, 0)),
                        _ => None,
                    };
                    if range.is_some_and(|(start, end)| self.chats.get(&session).is_none_or(|chat| chat.current().is_none_or(|s| !s.view.selectable_answer(id, start, end, &chat.status)))) {
                        return;
                    }
                    if !matches!(e, Event::A11yScrollText { .. }) {
                        self.focus_session(session);
                        self.focus = Region::Document;
                        self.focused = None;
                    }
                    self.doc_event(session, &e, cx);
                }
            }
            Event::InputCaughtUp => self.follow_held_notification(cx),
            Event::CloseRequested => self.shutdown(),
            Event::SessionEnding => self.finish_shutdown(),
            Event::ThemeChanged { dark } => self.dark = dark,
            Event::ReducedMotion(value) => self.motion = !value,
            Event::WheelStep(step) => self.wheel_step = step,
            Event::DeviceLost => {
                if let Some(Popup { kind: Panel::ProjectIcons(project), icon_choices, .. }) = &mut self.popup {
                    *icon_choices = None;
                    self.effects.push(Effect::DiscoverIcons { project: *project });
                }
                self.icon_requests.clear();
                self.restore_missing_icons(&self.icons.values().map(|icon| icon.key).collect::<Vec<_>>());
                if let Some(Panel::Preview(key, source, _)) = self.popup.as_ref().map(|p| &p.kind) {
                    if self.image_info.iter().any(|i| i.key == *key && i.width > 0) {
                        self.effects.push(resources::decode(*key, source, 2048));
                    }
                }
                self.image_info.clear();
                self.image_files = Default::default();
                self.thumbnails.clear();
                for s in self.chats.values_mut().flat_map(|c| c.streams.values_mut()) {
                    s.view.release_layout()
                }
            }
            Event::Wake => {
                let settings = self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings);
                if settings {
                    self.refresh_choices()
                }
                redraw = settings || !self.queue.is_empty() || self.notification_host.toast.is_some() || !self.notification_host.failures.is_empty()
            }
            Event::Resized { .. } | Event::ScaleChanged(_) => {
                if let Some(Capture::Drag(d)) = &mut self.capture {
                    d.needs_frame = true;
                }
                if let Some(p) = self.popup.as_mut().filter(|p| p.persistent() || matches!(p.kind, Panel::Select(_, Selector::Model | Selector::Effort))) {
                    p.reveal = true;
                    if matches!(p.kind, Panel::Select(..)) {
                        p.anchor = Rect::default();
                    }
                } else {
                    self.popup = None
                }
            }
            _ => {}
        }
        if let Some(request) = checking.filter(|request| self.popup.as_ref().is_none_or(|p| p.field != *request)) {
            self.effects.push(Effect::CancelImport { request });
        }
        self.settle_composition(cx);
        self.validate_suggestions();
        if self.dictation.is_some_and(|(_, id, revision)| self.closing || self.field() != Some(Field::Composer(id)) || self.chats.get(&id).is_none_or(|c| c.editor.draft.revision != revision)) {
            self.cancel_dictation(cx);
        }
        if self.closing {
            cx.minimize()
        }
        self.flush_window(cx);
        if redraw {
            cx.request_frame()
        }
    }
}
