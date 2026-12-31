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
    pub(super) fn finish_discovery(&mut self) {
        self.discovery = None;
        if self.toast.as_ref().is_some_and(|(m, _)| m == self.lang().t(L::Discover)) {
            self.toast = None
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
                    self.error(self.lang().t(L::Discover));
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
        if m.provider.supports_file_references() && (!image || !m.provider.is_acp() || matches!(self.setup.get(&(m.provider,m.root.target.clone(),None)),Some(ProviderSetup::Ready{capabilities,..}) if capabilities.images)) {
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
            self.error(self.lang().t(status));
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
            self.error(self.lang().t(L::AttachAfterProject));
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
            if dropped.iter().any(|(_, held)| held.is_some()) && self.toast.as_ref().is_none_or(|(text, _)| text == l.t(L::AttachAfterProject)) {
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
            self.error(self.lang().t(status));
            return;
        }
        if let Some(chat) = self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground) {
            if chat.attaching >= 64 {
                self.error(if self.lang().0 { "Уже обрабатываются 64 вложения. Дождитесь окончания подготовки." } else { "Already processing 64 attachments. Wait for them to finish loading." });
                return;
            }
            chat.attaching += 1;
            chat.prompt_suggestion = None;
            self.effects.push(effect);
        }
    }
    fn primary_selection(&mut self, target: PrimaryTarget, cx: &mut dyn WindowCx) -> bool {
        let request = token();
        if !cx.paste_primary(request) {
            return false;
        }
        self.primary_paste = Some((request, target));
        true
    }

    fn clipboard(&mut self, token: u64, c: ClipboardContent, cx: &mut dyn WindowCx) {
        if self.primary_paste.as_ref().is_some_and(|(request, _)| *request == token) {
            let (Some((_, target)), Some(text)) = (self.primary_paste.take(), c.text) else { return };
            match target {
                PrimaryTarget::Editor(f) if self.field() == Some(f) => self.insert(f, &text, false),
                PrimaryTarget::Question(id, scope, node)
                    if self.current() == Some(id) && self.popup.is_none() && self.focus == Region::Document && self.chats.get(&id).is_some_and(|chat| chat.scope == scope && chat.current().is_some_and(|s| s.view.editing_node(node))) =>
                {
                    self.doc_event(id, &Event::Text(text), cx);
                }
                _ => {}
            }
            return;
        }
        let Some(Request::Clipboard(f)) = self.requests.remove(&token) else { return };
        if let Field::Composer(id) = f {
            if let Some(png) = c.png {
                self.attach_content(id, Effect::StorePastedImage { session: id, png });
                return;
            }
            if !c.files.is_empty() {
                self.attach_content(id, Effect::AttachFiles { session: id, paths: c.files });
                return;
            }
        }
        if let Some(text) = c.text {
            self.insert(f, &text, false)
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
            if let Some(Action::Field(f @ Field::Queue(id, generation))) = self.focused {
                return (self.current() == Some(id) && self.chats[&id].outbox.active(generation)).then_some(f);
            }
            if let Some(Action::Field(Field::Side(id))) = self.focused {
                if self.current() == Some(id) && self.sides.get(&id).is_some_and(|s| s.visible) {
                    return Some(Field::Side(id));
                }
            }
            return self.current().filter(|id| self.chats[id].scope == Scope::Foreground).map(Field::Composer);
        }
        None
    }
    fn editor(&mut self, f: Field) -> Option<&mut Editor> {
        match f {
            Field::Question(id, block, i) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).and_then(|c| c.questions.editor(block, i)),
            Field::Queue(id, generation) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).and_then(|c| c.outbox.editor(generation)),
            Field::Side(id) => self.sides.get_mut(&id).filter(|s| s.visible).map(|s| &mut s.editor),
            Field::Composer(id) => self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground).map(|c| &mut c.editor),
            Field::Dialog(id) if self.import_active() && self.importing.owns(id) => Some(self.importing.editor(id)),
            Field::Dialog(id) => self.popup.as_mut().filter(|p| p.field == id).map(|p| &mut p.editor),
        }
    }
    pub(super) fn focus_field(&mut self, f: Field) {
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
        if let Field::Side(id) | Field::Queue(id, _) | Field::Question(id, ..) = f {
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
        let summary = matches!(f,Field::Dialog(token) if self.popup.as_ref().is_some_and(|p| matches!(p.kind,Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_)) && p.field==token));
        if let Some(e) = self.editor(f) {
            if summary {
                let limit = recovery::CONTEXT_LIMIT.saturating_sub(e.draft.text.len() - e.selection().len());
                if text.len() <= limit {
                    e.insert(text, typing);
                } else {
                    self.error(self.lang().t(L::ContextLimit));
                    return;
                }
            } else if matches!(f, Field::Dialog(_)) {
                let limit = 4096usize.saturating_sub(e.draft.text.len() - e.selection().len());
                e.insert(&text[..text.floor_char_boundary(limit.min(text.len()))].replace(['\n', '\r'], " "), typing)
            } else if matches!(f, Field::Question(..)) && e.draft.text.len() - e.selection().len() + text.len() > 16384 {
                self.error(if self.lang().0 { "Сократите ответ до 16 КиБ." } else { "Shorten your answer to 16 KiB." });
                return;
            } else if matches!(f, Field::Queue(..)) && e.draft.text.len() - e.selection().len() + text.len() > syntra_core::records::MAX_QUEUE_TEXT {
                self.error(if self.lang().0 { "Максимальный размер сообщения в очереди — 1 МиБ." } else { "A queued message can contain up to 1 MiB of text." });
                return;
            } else {
                e.insert(text, typing)
            }
            self.edited(f, text.len())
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
            if self.import_active() && self.importing.owns(id) {
                self.import_edited(id);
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
                p.scroll = 0.;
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
    pub(super) fn edit_key(&mut self, f: Field, k: Key, m: Mods, cx: &mut dyn WindowCx) {
        if m.ctrl && k == Key::Char('v') || m.shift && k == Key::Insert {
            if let Some(t) = self.request(Request::Clipboard(f)) {
                if let Field::Composer(id) = f {
                    self.prepare_codex(id);
                }
                cx.request_clipboard(t)
            }
            return;
        }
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
        if self.popup.is_none() && self.focus == Region::Document {
            if let Some((id, scope, node)) = self.current().and_then(|id| {
                let c = self.chats.get(&id)?;
                Some((id, c.scope.clone(), c.current()?.view.question_editor()?.0))
            }) {
                if m.ctrl && k == Char('v') || m.shift && k == Insert {
                    let request = token();
                    self.primary_paste = Some((request, PrimaryTarget::Question(id, scope, node)));
                    cx.request_clipboard(request);
                    return;
                }
                if matches!(k, Tab | Up | Down | Left | Right | Home | End | Backspace | Delete | Escape | Enter | Space) || m.ctrl && matches!(k, Char('a' | 'z' | 'y')) {
                    self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
                    return;
                }
            }
        }
        if self.worker_key(k, m, repeat, cx) {
            return;
        }
        if self.popup.is_none() && self.queue_key(k, m, repeat, cx) {
            return;
        }
        if self.popup.is_none() && self.capture.is_none() {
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
            if let Some(field) = self.field().filter(|f| !matches!(f, Field::Side(_))) {
                let workspace_move = m == Mods::CTRL_SHIFT && matches!(k, Up | Down | Left | Right | PageUp | PageDown) && matches!(field, Field::Composer(id) if self.chats[&id].editor.draft.text.is_empty() && self.chats[&id].editor.preedit.text.is_empty());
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
                if m.ctrl && k == Char('c') && self.sides[&id].editor.selection().is_empty() {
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
                p.editor.scroll(match k {
                    Home => -f32::MAX,
                    End => f32::MAX,
                    Up | PageUp => -step,
                    _ => step,
                });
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
                    let choice = if k == Left { self.settings.enabled_providers().next() } else { self.settings.enabled_providers().last() };
                    if let Some(provider) = choice {
                        self.switch_provider(id, provider);
                    }
                    return;
                }
            }
            if p.confirmation() {
                let step = (self.size.h * 0.25).min(76. * self.scale);
                match k {
                    Tab if m.alt || m.ctrl => return,
                    Home => p.scroll = 0.,
                    End => p.scroll = f32::MAX,
                    PageUp => p.scroll = (p.scroll - step).max(0.),
                    PageDown => p.scroll += step,
                    _ => {}
                }
                if matches!(k, Home | End | PageUp | PageDown) {
                    return;
                }
            }
            if (p.confirmation() || matches!(p.kind, Panel::Workers(..) | Panel::Select(_, Selector::Effort))) && matches!(k, Left | Right | Tab | Up | Down | PageUp | PageDown) {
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
                return;
            }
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
            if k == Enter || k == Space && !p.editable() {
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
                if self.chats.get(&id).and_then(Chat::current).is_some_and(|s| s.view.prompt_button(node) || s.view.preview_button(node)) {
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
        } else if matches!(k, Space | Enter) && self.focused.is_some() && !matches!(self.focused, Some(Action::Doc(_))) && !repeat {
            if let Some(a) = self.focused.clone() {
                self.run(a, Rect::default(), cx)
            }
        } else if self.focus == Region::Document {
            if let Some(id) = self.current() {
                self.doc_event(id, &Event::Key { key: k, mods: m, pressed: true, repeat }, cx);
            }
        }
    }
    fn context(&mut self, a: &Action, r: Rect) {
        let p = match a {
            Action::Tab(t) => self.session(*t).filter(|id| self.chats[id].persisted).map(Panel::Chat),
            Action::Reveal(id, _) | Action::Working(id) | Action::Shortcut(_, id) => Some(Panel::Chat(*id)),
            Action::Expand(p) => Some(Panel::Project(*p)),
            Action::Field(f) => Some(Panel::Edit(*f)),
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
        if let Some(Capture::Doc(id)) = self.capture.take() {
            self.doc_event(id, &Event::CaptureLost, cx);
        }
        self.drop = None;
        cx.capture_pointer(false)
    }
    pub(super) fn doc_event(&mut self, id: SessionId, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let Some(c) = self.chats.get_mut(&id) else { return false };
        let Some(s) = c.streams.get_mut(&c.scope) else { return false };
        let mut effects = vec![];
        let context = doc::DocContext { root: &c.meta.root, status: &c.status, find: "", budget: &self.layout_budget, leaves: &s.leaves, images: &self.image_info };
        let local = motion::document_event(e, s.shift);
        let hit = s.view.invocation(local.as_ref().unwrap_or(e)).map(|(key, mut rect)| {
            rect.x += s.shift;
            (key, rect)
        });
        let mut response = s.view.event(local.as_ref().unwrap_or(e), s.bounds, &mut s.document, &context, &mut effects);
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
            let submission = Submission { answers, session: id, message, draft_revision: 0, text: text.into(), attachments: vec![], settings: c.next_settings(models::catalogue(&self.setup, &c.meta)), steer: c.live() };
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
        self.copied = None;
        let owner = self.popup.as_ref().map(|p| p.field);
        if button == MouseButton::Left && self.grab_choice_scrollbar(x, y) {
            cx.capture_pointer(true);
            return;
        }
        if let Some(ratio) = self.surface.feedback.grab(x, y, owner).filter(|_| button == MouseButton::Left) {
            let offset = self.popup.as_ref().map_or(self.side_scroll, |p| p.viewer.as_ref().map_or(p.scroll, |v| v.source_offset()));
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
        let Some((a, r, _)) = self.surface.at(x, y) else {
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
                Action::Field(f) if self.primary_selection(PrimaryTarget::Editor(f), cx) => {
                    self.focus_field(f);
                    if let Some(editor) = self.editor(f) {
                        editor.pointer(x, y, false, 1);
                    }
                }
                Action::Doc(id) if self.popup.is_none() && self.capture.is_none() => {
                    if let Some(node) = self.chats.get(&id).and_then(Chat::current).and_then(|s| s.view.edit_at(x - s.shift, y)) {
                        if self.primary_selection(PrimaryTarget::Question(id, self.chats[&id].scope.clone(), node), cx) {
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
                    if let Some(target) = self.layout.solve(self.space, min, self.scale).dividers.get(i) {
                        let delta = if d.axis == Axis::Horizontal { d.area.x - target.area.x } else { d.area.y - target.area.y };
                        if delta != 0. {
                            let _ = self.layout.resize_divider(&d.path, d.index, delta, self.space, min, self.scale);
                        }
                    }
                    self.splits.manual = true;
                    self.capture = Some(Capture::Divider(d));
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
            Action::Queue(_, _, QueueAction::Steer(..) | QueueAction::Edit | QueueAction::Remove) | Action::QueueUndo(..) => {
                if clicks == 1 {
                    self.capture = Some(Capture::QueueButton(Box::new(a)));
                }
            }
            Action::Delete(_) | Action::DeleteProject(_) | Action::Clear(..) if self.popup.as_ref().is_some_and(Popup::confirmation) => {
                if let Some(field) = owner.filter(|_| clicks == 1) {
                    self.capture = Some(Capture::Confirm(field, Box::new(a)));
                }
            }
            Action::StopGroup(..) if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Workers(..) | Panel::Confirm(..))) => {
                if let Some(field) = owner {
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
    fn moved(&mut self, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let Event::MouseMove { x, y, .. } = *e else { return false };
        let (ox, oy) = self.pointer.replace((x, y)).unwrap_or((x, y));
        let p = Point { x, y };
        match &mut self.capture {
            Some(Capture::WorkerStop(..) | Capture::Confirm(..) | Capture::QueueButton(..)) => {}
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
                            p.scroll = value;
                        }
                        p.reveal = false;
                        p.follow_check = false;
                    }
                } else {
                    self.side_scroll = value.min(self.side_max)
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
            Some(Capture::Divider(d)) => {
                self.splits.manual = true;
                let delta = if d.axis == Axis::Horizontal { x - ox } else { y - oy };
                let _ = self.layout.resize_divider(&d.path, d.index, delta, self.space, MinSize { w: MIN.w * self.scale, h: MIN.h * self.scale }, self.scale);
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
            Some(Capture::QueueButton(action)) => {
                if self.popup.is_none() {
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
                self.finish_drag(d, x, y, cx);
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
        if matches!(e, Event::Focus(false) | Event::Visible(false) | Event::CloseRequested | Event::SessionEnding) {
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
        self.attention.event(&e);
        self.process_tip_event(&e);
        self.flush_window(cx);
        if self.closing {
            return;
        }
        if matches!(e, Event::MouseDown { .. } | Event::Focus(false) | Event::Visible(false) | Event::Key { pressed: true, .. } | Event::Text(_)) {
            self.primary_paste = None;
        }
        match &e {
            Event::Key { key: Key::Escape, pressed: true, .. } if matches!(self.capture, Some(Capture::Drag(_))) => {
                self.cancel(cx);
                cx.request_frame();
                return;
            }
            Event::Key { key: Key::Escape, pressed: true, repeat: true, .. } => return,
            Event::Key { key: Key::Space, pressed: true, repeat: false, .. } => {
                self.menu_space = self.popup.as_ref().is_some_and(|p| !p.editable()) || self.ignore_settings_text();
            }
            Event::Text(text) if self.menu_space && text == " " => return,
            Event::Key { key: Key::Space, pressed: true, repeat: true, .. } if self.menu_space => return,
            Event::Key { .. } | Event::MouseDown { .. } | Event::Focus(false) | Event::Text(_) => self.menu_space = false,
            _ => {}
        }
        if self.autoscroll_event(&e, cx) {
            return;
        }
        if self.gallery.visible() && self.gallery_event(&e, cx) {
            cx.request_frame();
            return;
        }
        if let Event::MouseDown { x, y, .. } | Event::Wheel { x, y, .. } = e {
            if self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..)) && !self.surface.tree.nodes.iter().any(|n| n.id == p.field && n.bounds.contains(x, y))) {
                let from_viewer = self.popup.as_ref().is_some_and(|p| p.link_parent.is_some());
                self.close_link();
                if from_viewer {
                    self.viewer_event(&e, cx);
                    cx.request_frame();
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
        self.refresh_docs |= !matches!(&e, Event::Wake | Event::Timer | Event::MouseMove { .. } | Event::MouseLeave);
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
            Event::Wheel { x, y, dx, dy, precise, .. } => {
                self.hover_since = Instant::now();
                self.copied = None;
                if let Some(Capture::Doc(id)) = self.capture {
                    self.doc_event(id, &e, cx);
                    cx.request_frame();
                    return;
                }
                let by = -(if dy != 0. { dy } else { dx }) * if precise { 1. } else { 34. * self.scale };
                if let Some((Action::Side(id, side::Op::Body), ..)) = self.surface.at(x, y) {
                    self.side_event(id, &e, cx);
                } else if self.import_wheel(by) || self.settings_wheel(by) || self.suggestion_wheel(x, y, by) {
                    cx.request_frame();
                } else if let Some(p) = &mut self.popup {
                    if p.worker_list.menu.is_some() {
                        p.worker_list.menu_scroll = (p.worker_list.menu_scroll + by).max(0.);
                        p.worker_list.menu_reveal = false;
                        cx.request_frame();
                        return;
                    }
                    if matches!(p.kind, Panel::Workers(..)) {
                        self.hover = None;
                        self.hover_id = None;
                        self.tabbed = false;
                        p.worker_wheel(by, !precise && self.motion && !self.settings.reduce_motion);
                        cx.request_frame();
                        return;
                    }
                    if p.follow_check {
                        p.follow_check = false;
                        p.reveal = false;
                    }
                    if matches!(p.kind, Panel::Compare(..)) || matches!(p.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_)) && matches!(self.surface.at(x, y), Some((Action::Field(Field::Dialog(token)), ..)) if token == p.field) {
                        p.editor.scroll(by)
                    } else {
                        p.scroll = (p.scroll + by).max(0.)
                    }
                } else if self.on_side(x, y) {
                    self.side_scroll = (self.side_scroll + by).clamp(0., self.side_max)
                } else if let Some(p) = self.pane_at(x, y) {
                    if self.rails.get(&p).is_some_and(|r| r.strip.contains(Point { x, y })) {
                        if !precise && dy != 0. && self.layout.pane(p).is_ok_and(|pane| pane.tabs.len() > 1) {
                            let old = self.active();
                            if self.layout.focus(p).is_ok() && self.layout.cycle_tabs(if dy > 0. { -1 } else { 1 }).is_ok() {
                                self.changed_layout(old)
                            }
                        } else {
                            self.scroll_tabs(p, by)
                        }
                    } else if let Some(id) = self.layout.pane(p).ok().and_then(|p| p.active).and_then(|t| self.session(t)) {
                        if self.chats.get_mut(&id).is_some_and(|c| c.scope == Scope::Foreground && c.questions.wheel(x, y, by)) {
                            cx.request_frame();
                        } else if let Some((Action::Field(f @ Field::Queue(..)), ..)) = self.surface.at(x, y) {
                            if let Some(editor) = self.editor(f) {
                                editor.scroll(by);
                            }
                        } else if self.chats.get_mut(&id).is_some_and(|c| c.outbox.scroll_preview(x, y, by > 0.) || c.limit_text.scroll(x, y, by > 0.)) {
                            cx.request_frame();
                        } else if let Some(c) = self.chats.get_mut(&id).filter(|c| c.outbox.contains(x, y)) {
                            c.outbox.scroll(by > 0.);
                        } else if matches!(self.surface.at(x, y), Some((Action::Field(_), ..))) {
                            if let Some(c) = self.chats.get_mut(&id) {
                                c.editor.scroll(by)
                            }
                        } else {
                            self.doc_event(id, &e, cx);
                        }
                    }
                }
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
            Event::Text(ref s) if s == " " && self.current().and_then(|id| self.chats.get(&id)).and_then(Chat::current).is_some_and(|s| s.view.keyboard_preview()) => {}
            Event::Text(_) if self.ignore_settings_text() => {}
            Event::Text(ref s) if !self.stats.open && self.vim_text(s) => {}
            Event::Text(s) => {
                if let Some(f) = self.field() {
                    if !s.chars().all(char::is_control) {
                        self.insert(f, &s, true)
                    }
                } else if !self.stats.open && self.popup.is_none() && self.focus == Region::Document {
                    if let Some(id) = self.current() {
                        let answering = self.chats.get_mut(&id).and_then(Chat::current_mut).is_some_and(|stream| stream.view.takes_text());
                        if answering {
                            self.doc_event(id, &Event::Text(s), cx);
                        } else if !s.chars().all(|c| c.is_control() || c.is_whitespace()) {
                            let field = Field::Composer(id);
                            self.focus_field(field);
                            self.insert(field, &s, true)
                        }
                    }
                }
            }
            Event::Preedit(p) => {
                if self.popup.is_none() && self.focus == Region::Document {
                    if let Some(id) = self.current() {
                        self.doc_event(id, &Event::Preedit(p), cx);
                    }
                } else if let Some(f) = self.field() {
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
            Event::Clipboard { token, content } => self.clipboard(token, content, cx),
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
            Event::A11yFocus(id) | Event::A11yInvoke(id) | Event::A11yReveal(id) | Event::A11ySetValue { id, .. } => {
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
                        Event::A11ySetValue { value, .. } => {
                            if let Action::Field(f) = a {
                                if let Some(ed) = self.editor(f) {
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
                            if let Some(pop) = self.popup.as_mut().filter(|p| matches!(p.kind, Panel::Select(_, Selector::Model | Selector::Effort) | Panel::Workers(..) | Panel::AllWorkers { .. } | Panel::WorkLimit | Panel::WorkOptions | Panel::Working(_))) {
                                if let Some(index) = pop.entries.iter().position(|i| i.action == a && a != Action::Disabled) {
                                    pop.selected = index;
                                    pop.reveal = true;
                                    cx.request_frame();
                                    return;
                                }
                            }
                            if let Action::Complete(id, row) = a {
                                self.select_suggestion(id, row);
                                cx.request_frame();
                                return;
                            }
                            self.focus = r;
                            self.focused = Some(a.clone());
                            if let Action::Field(f) = a {
                                self.focus_field(f)
                            }
                        }
                    }
                } else if let Some(session) = self.doc_nodes.get(&id).copied().filter(|_| self.popup.is_none()) {
                    self.focus_session(session);
                    self.focus = Region::Document;
                    self.focused = None;
                    self.doc_event(session, &e, cx);
                }
            }
            Event::CloseRequested => self.shutdown(),
            Event::SessionEnding => self.finish_shutdown(),
            Event::ThemeChanged { dark } => self.dark = dark,
            Event::ReducedMotion(value) => self.motion = !value,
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
                redraw = settings || !self.queue.is_empty() || self.toast.is_some() || !self.failures.is_empty()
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
