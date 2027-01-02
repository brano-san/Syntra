use super::*;
use Action as A;
mod work_options;

fn powershell_literal(value: &str) -> Option<String> {
    if value.is_empty() || value.starts_with('-') || value.trim() != value || !value.chars().all(|c| c.is_alphanumeric() || " ._+-@/()'".contains(c)) {
        return None;
    }
    Some(format!("'{}'", value.replace('\'', "''")))
}

impl App {
    fn wsl_login(&self, target: &Target, provider: ProviderKind, executable: &str) -> Option<String> {
        let Target::Wsl(wsl) = self.targets.iter().find(|t| *t == target)? else { return None };
        let HostStatus::Ready(facts) = self.hosts.get(target)? else { return None };
        target.accepts(None, facts).ok()?;
        if wsl.registration.is_empty() || facts.distro.as_deref() != Some(&wsl.distro) || !executable.starts_with('/') || executable.split('/').skip(1).any(|s| matches!(s, "" | "." | "..")) {
            return None;
        }
        let lower = executable.to_ascii_lowercase();
        if provider == ProviderKind::ZCode || [".exe", ".cmd", ".bat", ".ps1"].iter().any(|ext| lower.ends_with(ext)) {
            return None;
        }
        let distro = powershell_literal(&wsl.distro)?;
        let user = powershell_literal(&wsl.user)?;
        let path = powershell_literal(executable)?;
        let args = provider.login_args();
        Some(format!("wsl.exe -d {distro} -u {user} --exec {path} {args}"))
    }

    pub(super) fn login_item(&self, target: &Target, provider: ProviderKind, executable: &str, command: &str) -> Item {
        let l = self.lang();
        if provider == ProviderKind::ZCode {
            Item::new(self.model_provider_help(target), A::Disabled).decor(Decor::Footnote)
        } else if target.is_local() {
            Item::new(command, A::CopyCommand(command.into())).value(l.t(L::Copy)).decor(Decor::Command)
        } else if !provider.managed_cli() {
            Item::new(l.t(L::RunInWsl), A::Disabled).value(command).decor(Decor::Diagnostic)
        } else if let Some(full) = self.wsl_login(target, provider, executable) {
            Item::new(command, A::CopyCommand(full.clone())).value(l.t(L::CopyPowerShell)).tip(full).decor(Decor::Command)
        } else {
            Item::new(l.t(L::RunInWsl), A::Disabled).value(command).decor(Decor::Diagnostic)
        }
    }

    pub(super) fn direct_model(&self, c: &Chat) -> bool {
        if matches!(c.meta.provider, ProviderKind::Claude | ProviderKind::Codex) {
            return false;
        }
        if c.meta.provider.requires_model() && c.meta.settings.model.is_none() {
            return true;
        }
        let catalogue = models::chat_catalogue(&self.setup, c);
        !models::selection(catalogue, c.next_settings(catalogue).model.as_deref()).is_some_and(|m| !m.efforts.is_empty())
    }
    pub(super) fn can_clear(&self, id: SessionId) -> bool {
        self.chats.get(&id).is_some_and(|c| {
            c.persisted
                && c.clearing.is_none()
                && c.scope == Scope::Foreground
                && (c.status.turn.is_none() || c.live().is_some())
                && c.workers.active() == Default::default()
                && c.status.approvals.is_empty()
                && c.pending.is_none()
                && c.outbox.state.items.is_empty()
                && !c.outbox.state.busy
                && c.outbox.adding.is_none()
                && c.outbox.taking.is_none()
                && c.saving_settings == 0
                && c.attaching == 0
                && c.current().is_some_and(|s| !s.loading)
        }) && !self.sides.get(&id).is_some_and(side::Thread::blocks_restart)
    }
    pub(super) fn show(&mut self, kind: Panel, anchor: Rect) {
        if self.sidebar_dirty && matches!(kind, Panel::Palette | Panel::Delete(_)) {
            self.rebuild_sidebar();
        }
        let kind = match kind {
            Panel::Clear(id) if self.chats.get(&id).is_some_and(|c| !c.persisted) => {
                self.error(self.lang().t(L::ClearEmpty));
                return;
            }
            Panel::Clear(id) if !self.can_clear(id) => {
                self.error(self.lang().t(L::ClearBusy));
                return;
            }
            Panel::Select(id, Selector::Effort) if self.chats.get(&id).is_some_and(|c| self.direct_model(c)) => Panel::Select(id, Selector::Model),
            other => other,
        };
        self.hover = None;
        self.hover_id = None;
        let link_session = self.link_source.as_ref().map(|(id, ..)| *id);
        self.link_source = None;
        self.link_heading = None;
        if kind == Panel::FullDefault && self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            self.preferences.suspended = self.popup.take().map(Box::new);
        }
        if kind == Panel::Settings {
            self.preferences = preferences::State::default();
        }
        let origin = match kind {
            Panel::Select(id, Selector::Model) => Panel::Select(id, Selector::Effort),
            _ => kind.clone(),
        };
        let anchor = if anchor == Rect::default() { self.surface.hits.iter().find(|h| matches!(&self.surface.actions[h.action].1, A::Open(panel) if *panel == origin)).map_or(anchor, |h| h.area) } else { anchor };
        if let Panel::OpenCode(page) = &kind {
            self.open_controls(page)
        }
        let text = match kind {
            Panel::OpenCode(ref page) => self.control_text(page),
            Panel::Stats(ref m) => self.stats_initial(m),
            Panel::Transfer(id, ref scope) => self.selected_transfer(id, scope),
            Panel::Rename(s) => self.chats.get(&s).map(|c| self.lang().pick(&c.meta.title).into_owned()),
            Panel::RenameLogin(ref scope) => Some(self.login_name(scope)),
            Panel::WslProgram(provider, ref target) => self.settings.provider_path(provider, target).map(str::to_owned),
            Panel::RenameProject(id) => self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()),
            _ => None,
        }
        .unwrap_or_default();
        let mut editor = Editor::from_draft(Draft { text, ..Draft::default() });
        if matches!(kind, Panel::Transfer(..)) {
            editor.select(editor.draft.text.len(), false);
        } else {
            editor.select_all();
        }
        self.history.clear();
        self.found.clear();
        let context = self.context_review(&kind);
        let viewer = match &kind {
            Panel::Preview(key, source, line) => {
                let root = link_session.or_else(|| self.current()).and_then(|id| self.chats.get(&id)).map(|c| &c.meta.root);
                Some(Box::new(viewer::Viewer::new(*key, source.clone(), *line, root)))
            }
            _ => None,
        };
        let mut popup = Popup {
            provider_text: Default::default(),
            process_info: Default::default(),
            link_parent: None,
            preview_image: false,
            link_text: None,
            viewer,
            kind,
            anchor,
            field: token(),
            context,
            icon_choices: None,
            readable: false,
            arrowed: None,
            filters: Default::default(),
            editor,
            entries: vec![],
            selected: 0,
            scroll: Scroller::default(),
            reveal: true,
            shown: None,
            drawn: 0..usize::MAX,
            fixed_rows: 0,
            follow_check: false,
            workers_changed: false,
            worker_list: Default::default(),
            provider_scroll: HashMap::new(),
        };
        if let Panel::ProjectIcons(project) = popup.kind {
            self.effects.push(Effect::DiscoverIcons { project });
        }
        if let Panel::TurnUsage(session, block, turn_usage::Report::Loading) = popup.kind {
            self.effects.push(Effect::LoadTurnUsage { session, block, request: popup.field });
        }
        if let Panel::Turn(review) = &popup.kind {
            self.effects.push(Effect::InspectTurn { session: review.id, block: review.block, request: popup.field, native: review.native, russian: self.lang().0, rewind: review.rewind, latest: review.latest });
        }
        if matches!(popup.kind, Panel::Compare(..)) {
            self.begin_comparison(&mut popup);
        }
        self.expand_finished(&mut popup, None);
        if matches!(popup.kind, Panel::Workers(..)) {
            self.index_workers(&mut popup);
        }
        popup.entries = self.entries(&popup);
        popup.selected =
            popup.entries.iter().position(|v| matches!(v.action, A::Stream(..) | A::InspectWorker(..) | A::Working(_)) || v.checked == Some(true) && v.action != A::Disabled).or_else(|| popup.entries.iter().position(|v| v.action != A::Disabled)).unwrap_or_default();
        if matches!(popup.kind, Panel::Select(_, Selector::Effort)) && !popup.entries.iter().any(|i| i.checked == Some(true)) {
            popup.selected = popup.entries.iter().position(|i| matches!(i.action, A::Open(Panel::Select(_, Selector::Model)))).unwrap_or_default();
        }
        if popup.confirmation() || matches!(popup.kind, Panel::SharedFolder(_)) {
            popup.selected = popup.entries.iter().position(|i| i.action == A::Dismiss).unwrap_or_default();
        }
        if matches!(popup.kind, Panel::Shortcuts | Panel::Stats(statistics::Menu::Trends)) {
            popup.selected = 0;
        }
        if matches!(popup.kind, Panel::TurnUsage(_, _, turn_usage::Report::Detailed(..))) {
            popup.reveal = false;
        }
        if let Panel::Commands(id, suggestions::Listing::Native(suggestions::Report::Context)) = popup.kind {
            self.focus = Region::Composer;
            self.focused = Some(suggestions::Report::Context.open(id));
        }
        self.popup = Some(popup);
    }
    pub(super) fn refresh_choices(&mut self) {
        if let Some(mut p) = self.popup.take() {
            if matches!(p.kind, Panel::Workers(..)) {
                self.popup = Some(p);
                return;
            }
            let next = self.entries(&p);
            if matches!(p.kind, Panel::Grant(..)) && next.is_empty() {
                return;
            }
            p.retain_confirmation(&next);
            p.entries = next;
            if p.entries.get(p.selected).is_none_or(|item| item.action == A::Disabled) {
                p.selected = p.entries.iter().position(|v| v.action != A::Disabled).unwrap_or_default();
            }
            self.popup = Some(p)
        }
    }
    pub(super) fn entries(&self, p: &Popup) -> Vec<Item> {
        let l = self.lang();
        let mut items = self.build_entries(p);
        for i in &mut items {
            if let Decor::Header(title) = &mut i.decor {
                if let std::borrow::Cow::Owned(chosen) = l.pick(title) {
                    *title = chosen
                }
            }
            for s in [&mut i.name, &mut i.detail].into_iter().chain(i.value.iter_mut()) {
                if let std::borrow::Cow::Owned(chosen) = l.pick(s) {
                    *s = chosen;
                }
            }
        }
        items
    }
    pub(super) fn project_label(&self, project: &Project) -> String {
        let Some(w) = project.workspaces.first() else { return project.name.clone() };
        let mut same = self.projects.iter().filter(|p| p.id != project.id && p.name == project.name).peekable();
        if same.peek().is_none() {
            return project.name.clone();
        }
        let mut suffix = self.lang().target(&w.root.target);
        if same.any(|p| p.workspaces.first().is_some_and(|other| other.root.target == w.root.target)) {
            let parent = w.root.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).nth(1).unwrap_or_default();
            suffix = format!("{suffix} · {parent} #{}", project.order);
        }
        format!("{} · {suffix}", project.name)
    }
    fn build_entries(&self, p: &Popup) -> Vec<Item> {
        let l = self.lang();
        let t = |k| l.t(k);
        let row = |k, a| Item::new(t(k), a);
        let mut rows = vec![];
        match p.kind.clone() {
            Panel::TableCopy(key) => {
                use viewer::content::Command;
                for (command, en, ru) in [(Command::CopyPlain, "Copy as plain text", "Копировать как текст"), (Command::CopyTsv, "Copy for spreadsheets", "Копировать для таблиц")] {
                    rows.push(Item::new(if l.0 { ru } else { en }, A::Viewer(key, viewer::Step::Content(command))));
                }
            }
            Panel::Stats(m) => return self.stats_entries(m, &p.editor.draft.text),
            Panel::OpenCode(page) => return self.control_rows(&page, &p.editor.draft.text),
            Panel::Utility(d) => return self.utility_rows(&d, p),
            Panel::Turn(r) => return self.turn_rows(&r, p),
            Panel::TurnUsage(id, block, report) => return self.turn_usage_rows(id, block, report),
            Panel::ConfirmedSlash(review) => return review.rows(l, p.field),
            Panel::ClaudeExtra(id, view) => return self.claude_entries(id, view, p.field),
            Panel::CodexExtra(id, kind) => return self.codex_extra_items(id, kind),
            Panel::Commands(id, kind) => return self.command_entries(id, kind),
            Panel::Resend(id, block, queue) => {
                let hint = if queue {
                    if l.0 {
                        "Чат занят. Добавить запрос в очередь?"
                    } else {
                        "Chat is busy. Add this prompt to the queue?"
                    }
                } else if l.0 {
                    "Доставка не подтверждена. Возможен повтор."
                } else {
                    "Delivery uncertain. This may send a duplicate."
                };
                let label = if queue {
                    if l.0 {
                        "Добавить в очередь"
                    } else {
                        "Add to queue"
                    }
                } else if l.0 {
                    "Отправить снова"
                } else {
                    "Send again"
                };
                rows.push(Item::new(hint, A::Disabled));
                rows.push(row(L::Cancel, A::Dismiss));
                rows.push(Item::new(label, A::Resend(id, block, queue)));
            }
            Panel::Recover(id) | Panel::Context(id) | Panel::Transfer(id, _) => return self.recovery_entries(id, p),
            Panel::Export(id) => return self.export_choices(id),
            Panel::Compare(..) => return vec![row(L::Close, A::Dismiss)],
            Panel::Shortcuts => {
                rows.extend(self.shortcut_help());
                for (name, keys) in [
                    (L::Context, "Shift+F10"),
                    (L::Regions, "F6 / Shift+F6"),
                    (L::Controls, "Tab / Shift+Tab"),
                    (L::ResizeKeys, "← ↑ → ↓"),
                    (L::Send, if self.settings.enter_sends { "Enter" } else { "Shift+Enter" }),
                    (L::NewLine, if self.settings.enter_sends { "Shift+Enter" } else { "Enter" }),
                    (L::Steer, "Ctrl+Enter"),
                    (L::Stop, "Esc"),
                    (L::Undo, "Ctrl+Z"),
                    (L::Redo, "Ctrl+Y / Ctrl+Shift+Z"),
                    (L::Copy, "Ctrl+C"),
                    (L::Cut, "Ctrl+X"),
                    (L::Paste, "Ctrl+V"),
                    (L::All, "Ctrl+A"),
                ] {
                    rows.push(row(name, A::Disabled).value(keys))
                }
                rows.push(row(L::Close, A::Dismiss));
            }
            Panel::Setup(id) => return self.chats.get(&id).map_or_else(Vec::new, |chat| self.setup_items(chat)),
            Panel::ProviderList(session) => {
                let query = p.editor.draft.text.trim().to_lowercase();
                let accepts = |kind: ProviderKind| kind.display_name().to_lowercase().contains(&query);
                if let Some(c) = session.and_then(|id| self.chats.get(&id)) {
                    for kind in self.settings.enabled_providers().filter(|kind| accepts(*kind)) {
                        let mut item = Item::new(kind.display_name(), if kind == c.meta.provider || c.started { A::Disabled } else { A::Provider(c.meta.id, kind) });
                        item.checked = Some(kind == c.meta.provider);
                        rows.push(item);
                    }
                }
                if rows.is_empty() {
                    rows.push(row(L::NoData, A::Disabled));
                }
            }
            Panel::Palette => {
                if let Some(options) = p.filters.options(self) {
                    return options;
                }
                let query = p.editor.draft.text.trim().to_lowercase();
                if !p.filters.active() {
                    let command = |label, action| {
                        let mut item = row(label, action);
                        item.value = self.pane_hint(label);
                        item
                    };
                    rows.extend(
                        [
                            if self.settings.preferred_provider().is_some() { command(L::New, A::New(self.layout.focused())) } else { row(L::EnableProvider, A::ManageProviders) },
                            row(L::Statistics, A::Stats(statistics::Op::Toggle)),
                            row(L::Settings, A::Open(Panel::Settings)),
                            row(L::Shortcuts, A::Open(Panel::Shortcuts)).value("F1"),
                            row(L::Add, A::Add(None)),
                            command(L::Sidebar, A::Sidebar),
                            command(L::SplitRight, A::Split(Side::Right)),
                            command(L::SplitDown, A::Split(Side::Bottom)),
                            command(L::Reopen, A::Reopen),
                            command(L::NextAttention, if self.next_attention().is_some() { A::NextAttention } else { A::Disabled }),
                            row(L::AllWorkers, A::Open(Panel::AllWorkers { finished: false, page: 0 })),
                        ]
                        .into_iter()
                        .filter(|v| !matches!(v.action, A::Split(_)) || self.settings.preferred_provider().is_some())
                        .filter(|v| (v.action != A::Reopen || !self.layout.closed().is_empty()) && v.name.to_lowercase().contains(&query)),
                    );
                    if let Some(id) = self.current() {
                        let label = if l.0 { "Параметры чата" } else { "Chat settings" };
                        if label.to_lowercase().contains(&query) {
                            rows.push(Item::new(label, A::Open(Panel::Select(id, Selector::Composer))));
                        }
                        if !self.chats[&id].started && !self.settings.footer.project && t(L::Choose).to_lowercase().contains(&query) {
                            rows.push(row(L::Choose, A::Open(Panel::Select(id, Selector::Project))));
                        }
                    }
                    for project in self.projects.iter().filter(|p| !p.archived && self.settings.preferred_provider().is_some() && !query.is_empty() && p.name.to_lowercase().contains(&query)).take(40) {
                        for w in project.workspaces.iter().take(8) {
                            rows.push(Item::new(format!("{} · {}", t(L::New), project.name), A::NewIn(project.id, w.id)).value(&l.target(&w.root.target)).help(w.root.path.as_ref()))
                        }
                    }
                }
                let mut recent = std::collections::BinaryHeap::new();
                for c in self.chats.values().filter(|c| p.filters.matches(c) && (query.is_empty() || c.title(l).to_lowercase().contains(&query))) {
                    recent.push((c.meta.archived, !c.meta.pinned, std::cmp::Reverse(c.meta.active_ms), c.meta.id));
                    if recent.len() > 100 {
                        recent.pop();
                    }
                }
                for (_, _, _, id) in recent.into_sorted_vec() {
                    let c = &self.chats[&id];
                    rows.push(Item::new(self.navigation_title(c), A::Reveal(c.meta.id, None)).value(&self.working_location(c)).tip(if c.meta.isolated_root() { l.t(L::Projectless) } else { c.meta.root.path.as_ref() }))
                }
                for hit in &self.history {
                    if hit.excerpt.contains('\u{1e}') && !l.pick(&hit.excerpt).to_lowercase().contains(&query) {
                        continue;
                    }
                    if let Some(c) = self.chats.get(&hit.session).filter(|c| p.filters.matches(c)) {
                        rows.push(Item::new(format!("{} · {}", self.navigation_title(c), hit.excerpt), A::Reveal(hit.session, hit.block)).value(&self.working_location(c)).help(&hit.excerpt))
                    }
                }
            }
            Panel::Find(id) => {
                for b in &self.found {
                    rows.push(Item::new(format!("#{}   {}", b.0 + 1, p.editor.draft.text), A::Reveal(id, Some(*b))))
                }
            }
            Panel::WslProgram(_, ref target) => {
                rows.push(Item::new(l.target(target), A::Disabled).decor(Decor::Heading));
                rows.push(row(L::Save, if p.editor.draft.text.trim().is_empty() { A::Disabled } else { A::Save }));
            }
            Panel::Rename(_) | Panel::RenameProject(_) | Panel::RenameLogin(_) => rows.push(row(L::Save, if p.editor.draft.text.trim().is_empty() { A::Disabled } else { A::Save })),
            Panel::FullDefault => {
                rows.push(Item::new(if l.0 { "Все новые чаты · локально и в WSL" } else { "All new chats · Local and WSL" }, A::Disabled).decor(Decor::Heading));
                rows.push(row(L::FullWarning, A::Disabled));
                rows.push(row(L::FullScope, A::Disabled));
                rows.push(row(L::Cancel, A::Dismiss));
                rows.push(Item::new(if l.0 { "Включить для новых чатов" } else { "Enable for new chats" }, A::ConfirmDefaultAccess));
            }
            Panel::Grant(id, approval, ref turn) => {
                if let Some(chat) = self.chats.get(&id).filter(|c| c.grant_option(approval, turn).is_some()) {
                    rows.push(Item::new(format!("{} · {}", chat.meta.provider.label(), chat.title(l)), A::Disabled).decor(Decor::Heading));
                    rows.push(row(L::FullWarning, A::Disabled));
                    rows.push(row(L::FullScope, A::Disabled));
                    let live = chat.meta.provider == ProviderKind::Claude;
                    let description = match (live, l.0) {
                        (true, true) => "Только этот чат, до смены режима. После подтверждения Claude Code текущий запрос будет разрешён один раз.",
                        (true, false) => "Only this chat, until you change the mode. After Claude Code confirms the change, this request will be allowed once.",
                        (false, true) => "Только этот чат, со следующего хода до смены режима. Для текущей команды отдельно выберите «Разрешить один раз» или «Отклонить».",
                        (false, false) => "Only this chat, from the next turn until you change the mode. Choose Allow once or Deny separately for this command.",
                    };
                    rows.push(Item::new(description, A::Disabled));
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(Item::new(
                        match (live, l.0) {
                            (true, true) => "Включить и разрешить команду",
                            (true, false) => "Enable and allow command",
                            (false, true) => "Включить со следующего хода",
                            (false, false) => "Enable from next turn",
                        },
                        A::Grant(id, approval, turn.clone()),
                    ));
                }
            }
            Panel::FullAccess(id) => {
                if let Some(chat) = self.chats.get(&id) {
                    rows.push(Item::new(format!("{} · {}", chat.meta.provider.label(), l.target(&chat.meta.root.target)), A::Disabled).decor(Decor::Heading));
                    rows.push(row(L::FullWarning, A::Disabled));
                    rows.push(row(L::FullScope, A::Disabled));
                    if chat.meta.provider == ProviderKind::Kimi {
                        rows.push(Item::new(l.provider_permission_help(chat.meta.provider, PermissionMode::Full), A::Disabled));
                    }
                    let live = chat.live().filter(|_| chat.meta.provider == ProviderKind::Claude);
                    let deferred = chat.status.turn.is_some() && live.is_none();
                    rows.push(Item::new(
                        match (deferred, l.0) {
                            (true, true) => "Только этот чат, со следующего хода до смены режима.",
                            (true, false) => "Only this chat, from the next turn until you change the mode.",
                            (false, true) => "Только этот чат, до смены режима.",
                            (false, false) => "Only this chat, until you change the mode.",
                        },
                        A::Disabled,
                    ));
                    if !chat.status.approvals.is_empty() {
                        rows.push(Item::new(if l.0 { "Текущий запрос требует отдельного ответа." } else { "Answer the pending request separately." }, A::Disabled));
                    }
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(row(L::EnableFull, live.map_or(A::Pick(id, Choice::Permission(PermissionMode::Full)), |(conn, turn)| A::LiveMode(id, conn, turn, PermissionMode::Full))));
                }
            }
            Panel::ContinueOriginal(id) => rows.extend(self.continue_original_rows(id)),
            Panel::EndUnconfirmed(id, connection, ref turn) => {
                if let Some(chat) = self.chats.get(&id).filter(|c| c.status.stop_unconfirmed && c.live().is_some_and(|(conn, current)| conn == connection && current == *turn)) {
                    rows.push(Item::new(format!("{} · {}", chat.meta.provider.label(), chat.title(l)), A::Disabled).decor(Decor::Heading));
                    let scope = match (chat.meta.provider == ProviderKind::Codex, l.0) {
                        (true, true) => "Отсоединится только этот чат. Общий процесс останется запущенным. Старая работа может продолжиться. Для продолжения потребуется новая ветка.",
                        (true, false) => "Only this chat will disconnect. The shared process will stay open. Old work may still run. Continue in a new thread.",
                        (false, true) => "Syntra завершит выделенный процесс этого чата и его задачи. Остальные чаты продолжат работу.",
                        (false, false) => "Syntra will terminate this chat’s dedicated process and its tasks. Other chats will keep running.",
                    };
                    rows.push(Item::new(scope, A::Disabled));
                    rows.push(Item::new(if l.0 { "История и черновик сохранятся. Очередь останется на паузе." } else { "History and drafts will be preserved. The queue will stay paused." }, A::Disabled));
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(Item::new(if l.0 { "Остановить сеанс" } else { "Stop session" }, A::EndUnconfirmed(id, connection, turn.clone())));
                }
            }
            Panel::QuitAll => {
                rows.push(Item::new(if l.0 { "Все активные чаты Syntra" } else { "All active Syntra chats" }, A::Disabled).decor(Decor::Heading));
                rows.push(Item::new(
                    if l.0 {
                        "Syntra остановит свои сеансы и команды во всех проектах. История сохранится. Незавершённые действия не будут отправлены повторно."
                    } else {
                        "Syntra will stop its sessions and commands across all projects. History will be saved. Unfinished actions won’t be sent again."
                    },
                    A::Disabled,
                ));
                if self.maintenance.installing() {
                    rows.push(Item::new(
                        if l.0 {
                            "Syntra отменит установку провайдера. Внешний установщик может продолжить работу. При следующем запуске проверьте состояние CLI."
                        } else {
                            "Syntra will cancel the provider installation. An external installer may keep running. Check the CLI on the next launch."
                        },
                        A::Disabled,
                    ));
                }
                rows.push(row(L::Cancel, A::Dismiss));
                rows.push(Item::new(if l.0 { "Остановить всё и выйти" } else { "Stop all and quit" }, A::QuitAll));
            }
            Panel::Clear(id) => {
                if let Some(c) = self.chats.get(&id) {
                    rows.push(Item::new(c.title(l).into_owned(), A::Disabled).decor(Decor::Heading));
                    if c.status.turn.is_some() {
                        rows.push(row(L::ClearRunning, A::Disabled));
                    }
                    rows.push(row(L::ClearWarning, A::Disabled));
                    rows.push(row(L::ClearExplanation, A::Disabled));
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(row(L::ClearChat, A::Clear(id, c.revision, c.status.connection, c.status.turn.as_ref().map(|t| t.id.clone()))));
                }
            }
            Panel::Delete(id) => {
                if let Some(c) = self.chats.get(&id) {
                    let title = self.navigation_title(c);
                    rows.push(Item::new(title, A::Disabled).decor(Decor::Heading));
                    rows.push(Item::new(format!("{} · {}", self.working_location(c), c.meta.provider.label()), A::Disabled));
                    rows.push(row(L::DeleteChatWarning, A::Disabled));
                    rows.push(row(L::DeleteChatCleanup, A::Disabled));
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(Item::new(if l.0 { "Удалить чат" } else { "Delete chat" }, A::Delete(id)));
                }
            }
            Panel::DeleteProject(id) => {
                if let Some(pr) = self.projects.iter().find(|p| p.id == id) {
                    rows.push(Item::new(self.project_label(pr), A::Disabled).decor(Decor::Heading));
                    rows.push(row(L::RemoveWarning, A::Disabled));
                    rows.push(row(L::KeepHistory, A::Disabled));
                    rows.push(row(L::KeepFiles, A::Disabled));
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(row(L::ConfirmDelete, A::DeleteProject(id)));
                }
            }
            Panel::PaneTools(id) => {
                if self.layout.focused() == id {
                    for (label, action) in self.pane_commands() {
                        let mut item = row(label, action);
                        if let Some(hint) = self.pane_hint(if label == L::RestorePanes { L::ZoomPane } else { label }) {
                            item = item.value(&hint)
                        }
                        rows.push(item);
                    }
                    if let Some(session) = self.current() {
                        rows.push(Item::new(if l.0 { "Параметры чата" } else { "Chat settings" }, A::Open(Panel::Select(session, Selector::Composer))));
                    }
                }
            }
            Panel::Mute(target) => return self.mute_entries(target),
            Panel::MoveChat(id) => {
                if let Some(c) = self.chats.get(&id) {
                    rows.push(row(L::KeepDirectory, A::Disabled).decor(Decor::Diagnostic));
                    let mut add = |project, name| {
                        let mut item = Item::new(name, A::MoveChat(id, project));
                        item.checked = Some(if c.meta.projectless() { project.0 == 0 } else { project == c.meta.project });
                        rows.push(item);
                    };
                    add(ProjectId(0), t(L::NoProject).to_owned());
                    for p in self.projects.iter().filter(|p| !p.archived) {
                        add(p.id, self.project_label(p));
                    }
                }
            }
            Panel::Chat(id) => {
                if let Some(c) = self.chats.get(&id) {
                    let open = self.layout.session_tab(id);
                    if let Some(tab) = open {
                        let mut close = row(L::CloseTab, A::Close(tab));
                        if self.current() == Some(id) {
                            close = close.value(&self.close_hint())
                        }
                        rows.push(close);
                    } else {
                        rows.push(Item::new(if l.0 { "Открыть в новой вкладке" } else { "Open in new tab" }, A::Reveal(id, None)));
                    }
                    let here = self.layout.focused();
                    if self.layout.pane(here).is_ok_and(|pane| pane.tabs.len() > 1 || pane.active != open) {
                        rows.extend([Item::new(if l.0 { "Открыть справа" } else { "Open to the right" }, A::OpenBeside(id, Side::Right)), Item::new(if l.0 { "Открыть снизу" } else { "Open below" }, A::OpenBeside(id, Side::Bottom))]);
                    }
                    if c.persisted && !c.meta.archived {
                        rows.push(row(L::MoveChat, A::Open(Panel::MoveChat(id))));
                    }
                    if !c.meta.projectless() && !c.meta.isolated_root() {
                        rows.push(Item::new(if l.0 { "Открыть рабочую папку" } else { "Open working folder" }, A::ProjectFolder(c.meta.root.clone())).tip(c.meta.root.path.as_ref()));
                    }
                    if let Some((owner, _, _)) = self.exporting {
                        rows.push(row(L::Exporting, A::Open(Panel::Export(owner))));
                    } else if c.persisted && c.blocks > 0 {
                        rows.push(row(L::SaveChat, A::Open(Panel::Export(id))));
                    }
                    rows.extend(self.transfer_items(id));
                    rows.extend(self.peer_review_items(id));
                    if let Some(point) = c.meta.history.branch.as_ref() {
                        if let Some(parent) = self.chats.get(&point.parent).filter(|p| p.meta.root == c.meta.root && p.meta.provider == c.meta.provider && p.blocks >= point.through) {
                            rows.push(Item::new(if l.0 { "К месту ветвления" } else { "Show fork point" }, A::Reveal(point.parent, point.through.checked_sub(1).map(BlockId))).value(&parent.title(l)));
                        }
                    }
                    rows.extend(self.review_links(c));
                    rows.extend(self.comparison_item(id));
                    if c.meta.pinned && !c.meta.archived {
                        self.reorder_items(&mut rows, sidebar::Entry::Pin(id));
                    }
                    rows.extend([
                        row(L::Rename, A::Open(Panel::Rename(id))),
                        row(if c.meta.pinned { L::Unpin } else { L::Pin }, A::Pin(id, !c.meta.pinned)),
                        self.mute_item(notifications::ScopeId::Chat(id)),
                        row(if c.meta.archived { L::Unarchive } else { L::ToArchive }, A::ArchiveChat(id, !c.meta.archived)),
                        row(L::Delete, A::Open(Panel::Delete(id))),
                    ])
                }
            }
            Panel::ProjectIcons(id) => return self.icon_entries(p, id),
            Panel::Project(id) => {
                if self.settings.enabled_providers().next().is_some() {
                    rows.push(row(L::Import, A::OpenImport(Some(id))));
                }
                if let Some(pr) = self.projects.iter().find(|pr| pr.id == id) {
                    if !pr.archived {
                        if let Some(last) = self.chats.values().filter(|c| c.meta.project == id && c.persisted && !c.meta.archived).max_by_key(|c| (c.meta.active_ms, c.meta.id)) {
                            rows.push(Item::new(if l.0 { "Последний чат" } else { "Last chat" }, A::Reveal(last.meta.id, None)).value(&last.title(l)));
                        }
                        if self.settings.preferred_provider().is_some() {
                            for w in &pr.workspaces {
                                let mut label = t(L::New).to_owned();
                                if pr.workspaces.iter().any(|other| other.id != w.id && other.root.target == w.root.target) {
                                    label.push_str(&format!(" · {}", resources::filename(&w.root.path)));
                                }
                                rows.push(Item::new(label, A::NewIn(id, w.id)).value(&l.target(&w.root.target)).help(w.root.path.as_ref()))
                            }
                        } else {
                            rows.push(row(L::EnableProvider, A::ManageProviders));
                        }
                    }
                    if let Some(root) = self.project_root(pr) {
                        rows.push(Item::new(if l.0 { "Открыть папку" } else { "Open folder" }, A::ProjectFolder(root.clone())));
                        rows.push(row(L::CopyPath, A::CopyCommand(root.path.to_string())));
                        if !pr.archived {
                            rows.push(row(L::GitWorktrees, A::Worktree(p.field, worktrees::Step::Browse(id, root.clone()))).value(&l.target(&root.target)).tip(root.path.as_ref()));
                        }
                        if self.navigation.stats.contains_key(root) {
                            rows.push(Item::new(if l.0 { "Изменения Git" } else { "Git changes" }, A::Open(Panel::Changes(root.clone()))));
                        }
                    }
                    rows.extend([
                        row(L::Rename, A::Open(Panel::RenameProject(id))),
                        row(L::AddFolder, A::Add(Some(id))),
                        row(L::ProjectIcon, A::Open(Panel::ProjectIcons(id))).value(self.icon_mode(id)).tip(if l.0 {
                            "Предпросмотр, обновление и автоматический поиск значков"
                        } else {
                            "Preview, refresh and discover project icons"
                        }),
                        row(L::ChangeIcon, A::Icon(id, false)),
                        self.mute_item(notifications::ScopeId::Project(id)),
                        row(if pr.archived { L::Unarchive } else { L::ArchiveProject }, A::ArchiveProject(id, !pr.archived)),
                    ]);
                    if !pr.archived {
                        self.reorder_items(&mut rows, sidebar::Entry::Project(id));
                        rows.push(row(L::Delete, A::Open(Panel::DeleteProject(id))))
                    }
                }
            }
            Panel::Transcript(id, scope, block, quote) => {
                if let Some(s) = self.chats.get(&id).filter(|c| c.scope == scope).and_then(Chat::current) {
                    let command = |cmd| A::Transcript(id, scope.clone(), cmd);
                    rows.push(row(L::Copy, if s.view.selection().is_some() { command(TextCommand::Copy) } else { A::Disabled }).value("Ctrl+C"));
                    if scope == Scope::Foreground {
                        rows.push(row(L::Quote, quote.map_or(A::Disabled, |q| command(TextCommand::Quote(q)))));
                    }
                    if let Some(block) = block {
                        rows.push(Item::new(if l.0 { "Копировать сообщение" } else { "Copy message" }, command(TextCommand::CopyMessage(block))));
                    }
                    if scope == Scope::Foreground {
                        if let Some(block) = block {
                            rows.push(row(L::TurnUsage, A::Open(Panel::TurnUsage(id, block, turn_usage::Report::Loading))));
                            if self.settings.git_turns {
                                rows.push(Item::new(if l.0 { "Изменения с начала хода" } else { "Changes since turn start" }, A::Diff(p.field, diff::Step::SinceTurn(id, block))));
                            }
                        }
                        if let Some(review) = block.and_then(|b| self.review_turn(id, b)) {
                            if self.can_rewind(&review) {
                                rows.push(row(L::RewindAt, A::Open(Panel::Turn(Arc::new(review.clone().before())))));
                            }
                            rows.push(row(L::ForkAt, A::Open(Panel::Turn(Arc::new(review)))));
                        }
                        rows.extend(self.transfer_items(id));
                        rows.extend(self.comparison_item(id));
                    }
                    rows.push(row(L::All, command(TextCommand::SelectAll)).value("Ctrl+A"));
                }
            }
            Panel::Edit(f) => {
                rows.extend(self.edit_items(f));
                if let Field::Composer(id) = f {
                    rows.push(Item::new(if l.0 { "Параметры чата" } else { "Chat settings" }, A::Open(Panel::Select(id, Selector::Composer))));
                }
            }
            Panel::Changes(root) => {
                if let Some(id) = self.diff_chat(&root) {
                    rows.push(row(L::DiscussLine, A::Diff(p.field, diff::Step::Browse(id))).value(&l.target(&root.target)));
                    if let Some(action) = self.edit_review_item(id, p.field) {
                        rows.push(action);
                    }
                }
                let mut summary = self.change_items(&root);
                let at = summary.len().min(2);
                summary.splice(at..at, rows);
                rows = summary;
            }
            Panel::Diff(view) => return view.rows(self, p.field),
            Panel::Worktrees(view) => return view.rows(self, p.field),
            Panel::Working(page) => return self.working_items(page),
            Panel::WorkOptions => return self.work_options(),
            Panel::WorkLimit => return self.work_limits(),
            Panel::AllWorkers { finished, page } => return self.all_workers(finished, page),
            Panel::SharedFolder(review) => return self.shared_folder_items(review),
            Panel::Settings => return self.settings_entries(p),
            Panel::Phone => return self.phone_items(),
            Panel::Accounts(id) => return self.account_rows(id),
            Panel::Login(scope) => return self.login_rows(&scope),
            Panel::Quota => return std::iter::once(self.usage_header()).chain(self.quotas()).collect(),
            Panel::ProcessUsage => return self.process_rows(),
            Panel::Workers(id, _) => return p.worker_list.rows(id, l),
            Panel::Confirm(id, conn, kind, runs) => {
                if let Some(c) = self.chats.get(&id) {
                    rows.push(row(L::Cancel, A::Dismiss));
                    rows.push(Item::new(format!("{} · {}", t(L::ConfirmStop), l.count(kind, runs.len())), A::StopGroup(id, conn, kind, runs.clone())));
                    for run in runs {
                        if let Some(w) = c.workers.get(&run.id).filter(|w| w.run == run.run) {
                            rows.push(Item::new(&w.title, A::Disabled))
                        }
                    }
                }
            }
            Panel::Link(target, link) => {
                let mut entries = self.resource_entries(&target, &link, p.link_text.as_deref());
                if p.link_text.is_some() {
                    entries.insert(1, Item::new(l.t(L::CopyUrl), Action::CopyLink));
                }
                return entries;
            }
            Panel::Preview(..) | Panel::Expanded(_) => rows.push(row(L::Close, A::Dismiss)),
            Panel::Attachments(id) => {
                if let Some(chat) = self.chats.get(&id) {
                    for (i, a) in chat.editor.draft.attachments.iter().enumerate() {
                        let name = resources::filename(&a.source.path);
                        rows.push(Item::new(name, A::Inspect(id, i, chat.editor.draft.revision)).tip(a.source.path.as_ref()));
                        rows.push(Item::new(format!("{} · {name}", t(L::Remove)), A::Remove(id, i, chat.editor.draft.revision)));
                    }
                }
            }
            Panel::Select(id, selector) => {
                if let Some(c) = self.chats.get(&id) {
                    let m = &c.meta;
                    let pick = |name: String, v| Item::new(name, A::Pick(id, v));
                    match selector {
                        Selector::Composer => return self.composer_options(c),
                        Selector::Project | Selector::Target => {
                            if selector == Selector::Project && m.root.path.is_empty() {
                                rows.push(row(L::Choose, A::Disabled));
                            }
                            for project in self.projects.iter().filter(|pr| !pr.archived && (selector == Selector::Project || pr.id == m.project)) {
                                for w in project.workspaces.iter().filter(|w| !c.detached_copy() || w.root.target == m.root.target) {
                                    let mut title = format!("{} · {}", project.name, l.target(&w.root.target));
                                    if self.projects.iter().filter(|pr| pr.name == project.name).flat_map(|pr| &pr.workspaces).filter(|other| other.root.target == w.root.target).nth(1).is_some() {
                                        title.push_str(&format!(" · #{} · {}", project.order, w.root.path));
                                    }
                                    let mut item = pick(title, Choice::Workspace(project.id, w.id)).help(w.root.path.as_ref());
                                    item.checked = Some(m.workspace == w.id && m.project == project.id);
                                    rows.push(item);
                                }
                            }
                            if selector == Selector::Project && (!c.detached_copy() || m.root.target.is_local()) {
                                let mut item =
                                    row(L::Projectless, A::Pick(id, Choice::Projectless)).tip(if l.0 { "Отдельная локальная папка. Разрешения будут сброшены." } else { "Separate local folder. Permissions will be reset." });
                                item.checked = Some(m.projectless() && !c.detached_copy());
                                rows.push(item);
                            }
                            if selector == Selector::Project && self.settings.chat_copies && self.can_copy(c) {
                                rows.push(row(L::NewCopy, A::NewCopy(id)).help(m.root.path.as_ref()));
                            }
                            rows.push(row(L::AddFolder, A::Add((selector == Selector::Target && m.project.0 != 0 && !m.projectless()).then_some(m.project))))
                        }
                        Selector::Model | Selector::Effort => return self.model_choices(c, selector),
                        Selector::Permission if m.provider.is_opencode() => {
                            let say = |en, ru| if l.0 { ru } else { en };
                            let policy = say("OpenCode enforces tool permissions. Switching agents leaves the session rules unchanged.", "Разрешения на инструменты проверяет OpenCode. Смена агента сохраняет правила сессии.");
                            rows.push(Item::new(policy, A::Disabled).decor(Decor::Footnote));
                            let default = say("OpenCode default", "По умолчанию в OpenCode");
                            if c.status.turn.is_some() {
                                let active = c.applied().opencode_agent.as_deref().unwrap_or(default);
                                rows.push(Item::new(format!("{} · {active}", t(L::Applied)), A::Disabled).decor(Decor::Diagnostic));
                            }
                            let agents = self.sign_in.chat_agents(c);
                            if !agents.is_empty() {
                                rows.push(Item::new(say("Agent for the next turn", "Агент для следующего хода"), A::Disabled).decor(Decor::Heading));
                                for agent in std::iter::once(None).chain(agents.iter().map(Some)) {
                                    let mut item = pick(agent.map_or(default, String::as_str).to_owned(), Choice::OpenCodeAgent(c.status.connection, agent.cloned()));
                                    item.checked = Some(m.settings.opencode_agent.as_ref() == agent);
                                    rows.push(item);
                                }
                            } else {
                                rows.push(Item::new(say("Agents appear after connecting to this workspace.", "Список агентов появится после подключения к рабочей папке."), A::Disabled).decor(Decor::Diagnostic));
                            }
                        }
                        Selector::Permission => {
                            let applied = c.applied().permissions;
                            let live = c.live().filter(|_| m.provider == ProviderKind::Claude);
                            if c.status.turn.is_some() || m.provider.uses_cli_policy() {
                                let scope = match m.provider {
                                    ProviderKind::Claude if l.0 => "Только этот чат · с текущего хода",
                                    ProviderKind::Claude => "This chat only · starting now",
                                    ProviderKind::Codex if l.0 => "Codex · со следующего хода этого чата",
                                    ProviderKind::Codex => "Codex · next turn in this chat",
                                    ProviderKind::ZCode if l.0 => "ZCode · со следующего хода этого чата",
                                    ProviderKind::ZCode => "ZCode · next turn in this chat",
                                    ProviderKind::Antigravity | ProviderKind::Qwen if l.0 => "Со следующего хода · действуют ограничения CLI",
                                    ProviderKind::Antigravity | ProviderKind::Qwen => "Next turn · CLI restrictions apply",
                                    ProviderKind::Kimi if l.0 => "Kimi Code · со следующего хода этого чата",
                                    ProviderKind::Kimi => "Kimi Code · next turn in this chat",
                                    ProviderKind::Acp(_) if l.0 => "CLI может действовать без запроса",
                                    ProviderKind::Acp(_) => "The CLI may act without asking",
                                };
                                rows.push(Item::new(scope, A::Disabled).decor(Decor::Diagnostic));
                                if let Some(mode) = c.status.acp_mode.as_deref().filter(|mode| m.provider.uses_acp() && (m.provider != ProviderKind::Antigravity || *mode != "default")) {
                                    let label = if l.0 { "Режим агента" } else { "Agent mode" };
                                    rows.push(Item::new(format!("{label} · {mode}"), A::Disabled).decor(Decor::Diagnostic));
                                }
                                if !c.status.approvals.is_empty() {
                                    rows.push(Item::new(if l.0 { "Текущий запрос требует отдельного ответа" } else { "Answer the pending request separately" }, A::Disabled).decor(Decor::Diagnostic));
                                }
                            }
                            let effective = if c.status.turn.is_some() || !c.status.approvals.is_empty() { applied } else { m.settings.permissions };
                            if let Some((_, _, requested)) = c.changing_mode {
                                rows.push(Item::new(format!("{} · {}", if l.0 { "Ожидает подтверждения" } else { "Awaiting confirmation" }, l.provider_permission(m.provider, requested)), A::Disabled).decor(Decor::Diagnostic));
                            } else if effective != m.settings.permissions {
                                rows.push(Item::new(format!("{} · {}", if l.0 { "Следующий ход" } else { "Next turn" }, l.provider_permission(m.provider, m.settings.permissions)), A::Disabled).decor(Decor::Diagnostic));
                            }
                            if applied != m.settings.permissions || c.changing_mode.is_some() {
                                rows.push(Item::new(format!("{} · {}", t(L::Applied), l.provider_permission(m.provider, applied)), A::Disabled).decor(Decor::Diagnostic));
                            }
                            if m.provider == ProviderKind::Antigravity && c.status.acp_modes.is_empty() {
                                let hint = if l.0 { "Остальные режимы — после подключения." } else { "More modes after connecting." };
                                rows.push(Item::new(hint, A::Disabled).decor(Decor::Footnote));
                            }
                            for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Auto, PermissionMode::Plan, PermissionMode::ReadOnly, PermissionMode::Full] {
                                let unlisted = match m.provider {
                                    ProviderKind::Antigravity => mode != PermissionMode::Ask && mode != m.settings.permissions,
                                    ProviderKind::Qwen => mode == PermissionMode::Plan,
                                    _ => false,
                                };
                                if !m.provider.supports_permission(mode) || unlisted && !c.status.acp_modes.contains(&mode) {
                                    continue;
                                }
                                let active = mode == effective;
                                let action = match mode {
                                    _ if c.changing_mode.is_some() => A::Disabled,
                                    PermissionMode::Full if !active || m.settings.permissions != mode => A::Open(Panel::FullAccess(id)),
                                    PermissionMode::Full => A::Dismiss,
                                    _ => live.clone().map_or(A::Pick(id, Choice::Permission(mode)), |(conn, turn)| A::LiveMode(id, conn, turn, mode)),
                                };
                                let tip = if m.provider == ProviderKind::Antigravity && mode == PermissionMode::Ask {
                                    if l.0 {
                                        "Действуют правила и ограничения Antigravity CLI."
                                    } else {
                                        "Antigravity CLI policy and sandbox restrictions apply."
                                    }
                                } else {
                                    l.provider_permission_help(m.provider, mode)
                                };
                                let mut item = Item::new(l.provider_permission(m.provider, mode), action).tip(tip);
                                item.checked = Some(active);
                                rows.push(item);
                            }
                        }
                    }
                }
            }
            Panel::Approval(id, approval) => {
                if let Some(a) = self.chats.get(&id).and_then(|c| c.status.approvals.iter().find(|a| a.request.id == approval && !a.answered && !c.answered.contains(&approval))) {
                    let provider = self.chats.get(&id).map(|chat| chat.meta.provider);
                    let acp = provider.is_some_and(ProviderKind::uses_cli_policy);
                    rows.extend(self.approval_lines(&a.request, acp).0.into_iter().map(|line| Item::new(line, A::Reveal(id, Some(a.block)))));
                    if !matches!(a.request.subject, ApprovalSubject::Questions(_)) {
                        if let Some(chat) = self.chats.get(&id) {
                            rows.push(Item::new(t(L::Permissions), A::ApprovalMode(id)).value(l.provider_permission(chat.meta.provider, chat.applied().permissions)));
                        }
                    }
                    if let Some(reason) = &a.request.reason {
                        rows.push(Item::new(crate::transcript::visible_controls(l.pick(reason).into_owned()), A::Disabled))
                    }
                    let decidable = !matches!(a.request.subject, ApprovalSubject::Questions(_) | ApprovalSubject::Edit { .. });
                    if decidable && !p.readable {
                        rows.push(Item::new(if l.0 { "Открыть запрос полностью" } else { "Open the full request" }, A::Reveal(id, Some(a.block))));
                    } else if decidable {
                        for kind in [ApprovalChoice::AllowOnce, ApprovalChoice::Deny, ApprovalChoice::DenyAndStop] {
                            for option in a.request.options.iter().filter(|o| o.kind == kind && quick_option(provider, o)) {
                                rows.push(Item::new(l.offer_button(provider, &a.request, option), A::Answer(id, approval, option.id.clone())));
                                if option.kind == ApprovalChoice::AllowOnce {
                                    if let Some(turn) = self.chats.get(&id).and_then(|chat| {
                                        let turn = &chat.status.turn.as_ref()?.id;
                                        (chat.applied().permissions != PermissionMode::Full && chat.grant_option(approval, turn).is_some()).then_some(turn)
                                    }) {
                                        rows.push(Item::new(if l.0 { "Предоставить полный доступ" } else { "Grant full access" }, A::Open(Panel::Grant(id, approval, turn.clone()))));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if rows.is_empty() {
            rows.push(row(L::Empty, A::Disabled))
        }
        rows
    }
    fn approval_lines(&self, request: &ApprovalRequest, acp: bool) -> (Vec<String>, bool) {
        let l = self.lang();
        let mut complete = true;
        let lines = match &request.subject {
            ApprovalSubject::Command { command, cwd, extra, .. } => std::iter::once(command.clone()).chain(cwd.iter().chain(extra).map(|line| l.pick(line).into_owned())).collect(),
            ApprovalSubject::Edit { changes } => vec![changes.iter().map(|v| v.path.as_str()).collect::<Vec<_>>().join(", ")],
            subject if acp && crate::strings::plan(subject).is_some() => {
                complete = false;
                vec![if l.0 { "Одобрить этот план?" } else { "Approve this plan?" }.into()]
            }
            ApprovalSubject::Tool { name, input } if acp => {
                let input = l.pick(input);
                let mut rest = input.lines();
                let shown = std::iter::once(l.pick(name).into_owned()).chain(rest.by_ref().take(32).map(str::to_owned)).collect();
                complete = rest.next().is_none();
                shown
            }
            ApprovalSubject::Tool { name, input } => vec![format!("{} · {}", l.pick(name), l.pick(input))],
            ApprovalSubject::Questions(_) => vec![l.t(L::Review).into()],
        };
        (lines.into_iter().map(crate::transcript::visible_controls).collect(), complete)
    }
    fn approval_readable<B: TextBackend>(&self, ui: &mut Ui<'_, B>, id: SessionId, approval: ApprovalId) -> bool {
        let Some(chat) = self.chats.get(&id) else { return false };
        let Some(pending) = chat.status.approvals.iter().find(|a| a.request.id == approval) else { return false };
        let request = &pending.request;
        let l = self.lang();
        let width = (480. * ui.scale).min((self.size.w - 16. * ui.scale).max(1.)) - 32. * ui.scale;
        let (lines, complete) = self.approval_lines(request, chat.meta.provider.uses_cli_policy());
        let reason = request.reason.as_ref().map(|reason| crate::transcript::visible_controls(l.pick(reason).into_owned()));
        let mut texts = lines.into_iter().chain(reason).chain(request.options.iter().filter(|option| quick_option(Some(chat.meta.provider), option)).map(|option| l.offer_button(Some(chat.meta.provider), request, option)));
        complete && texts.all(|text| !text.contains(char::is_control) && ui.measure(&text, Style::Control) <= width)
    }
    pub(super) fn draw_popup<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, ime: &mut Option<Rect>) {
        let Some(mut pop) = self.popup.take() else { return };
        if self.sidebar_dirty && matches!(pop.kind, Panel::Palette | Panel::Delete(_)) {
            self.rebuild_sidebar();
        }
        let l = self.lang();
        self.preferences.transparent = ui.gfx.supports_transparency;
        self.preferences.contrast_mode = ui.gfx.contrast_mode;
        self.preferences.system_effects_disabled = ui.gfx.system_effects_disabled;
        self.preferences.renderer = ui.gfx.renderer;
        self.preferences.blur = ui.gfx.supports_blur && ui.gfx.supports_transparency;
        self.preferences.regional_blur = ui.gfx.supports_regional_blur && ui.gfx.supports_transparency;
        if matches!(pop.kind, Panel::Settings | Panel::Setup(_)) {
            if self.maintenance.installing() {
                ui.wake_in(Duration::from_secs(1));
            }
            self.installation.retain(|(p, t), deadline| {
                if let Some(at) = *deadline {
                    if at <= ui.now {
                        *deadline = None;
                    } else {
                        ui.wake_in(at - ui.now);
                    }
                }
                self.settings.enabled(*p) && self.targets.contains(t)
            });
        }
        let p = ui.palette;
        let k = ui.scale;
        if let Panel::Rename(session) = pop.kind {
            if let Some(tab) = self.layout.session_tab(session) {
                let bounds = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == A::Tab(tab)).map(|hit| hit.area);
                if let Some(bounds) = bounds {
                    let field = bounds.inset(2. * k, 2. * k);
                    let sf = &mut self.surface;
                    sf.hits.set_layer(3);
                    sf.group(Role::Dialog, l.t(L::Rename), field, Region::Menu, pop.field);
                    sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
                    ui.gfx.dl.round_rect(field, p.input, 6. * k);
                    ui.gfx.dl.outline(field, p.focus, 6. * k, k);
                    *ime = pop.editor.draw(ui, field.inset(7. * k, 3. * k), true, l.t(L::Rename));
                    if let Some(n) = sf.put(field, A::Field(Field::Dialog(pop.field)), Role::Edit, l.t(L::Rename)) {
                        pop.editor.describe(n, usize::MAX);
                    }
                    self.popup = Some(pop);
                    return;
                }
            }
        }
        if matches!(pop.kind, Panel::Compare(..)) {
            self.draw_comparison(ui, &mut pop);
            self.popup = Some(pop);
            return;
        }
        if let Some(parent) = pop.link_parent.as_mut() {
            if !matches!(pop.kind, Panel::TableCopy(_)) {
                self.draw_preview(ui, parent, ime);
            }
            if let Panel::TableCopy(key) = pop.kind {
                if let Some(h) = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == A::Viewer(key, viewer::Step::More)) {
                    pop.anchor = h.area;
                }
            }
        }
        if pop.viewer.is_some() {
            let first = ui.gfx.dl.instances.len();
            self.draw_preview(ui, &mut pop, ime);
            self.popup = pop.viewer.as_mut().and_then(|v| v.finish_content(ui, first)).unwrap_or(Some(pop));
            return;
        }
        let refreshing = matches!(pop.kind, Panel::Select(id, Selector::Effort) if pop.entries.len()>3 && self.chats.get(&id).is_some_and(|c|self.settings.enabled(c.meta.provider)&&matches!(self.setup.get(&(c.meta.provider,c.meta.root.target.clone(), c.meta.history.login)),Some(ProviderSetup::Checking))));
        if matches!(pop.kind, Panel::Workers(..)) && pop.workers_changed {
            self.update_workers(&mut pop, false);
        } else if pop.workers_changed {
            let previous = pop.entries.get(pop.selected).map(|i| i.action.clone());
            self.expand_finished(&mut pop, previous.as_ref());
            let previous = previous.as_ref();
            let next = self.entries(&pop);
            pop.selected = next
                .iter()
                .position(|i| Some(&i.action) == previous)
                .or_else(|| {
                    let A::StopGroup(owner, _, _, runs) = previous? else { return None };
                    next.iter().position(|i| match &i.action {
                        A::Stream(session, Some(worker)) => owner == session && runs.first().is_some_and(|run| run.id == *worker),
                        A::InspectWorker(session, run) => owner == session && runs.first() == Some(run),
                        _ => false,
                    })
                })
                .or_else(|| next.iter().position(|i| matches!(i.action, A::Stream(..) | A::InspectWorker(..))))
                .unwrap_or_default();
            pop.reveal |= pop.entries.get(pop.selected).is_none_or(|i| Some(&i.action) != previous);
            pop.entries = next;
            pop.workers_changed = false;
        } else if !refreshing && !matches!(pop.kind, Panel::Workers(..) | Panel::AllWorkers { .. }) && !matches!(&pop.kind, Panel::Diff(view) if view.valid(self)) {
            if let Panel::Working(page) = &mut pop.kind {
                if let Some(A::Working(id)) = pop.entries.get(pop.selected).map(|item| &item.action) {
                    *page = self.working_page(*id, *page);
                }
            }
            if let Panel::Approval(id, approval) = pop.kind {
                pop.readable = self.approval_readable(ui, id, approval);
            }
            let next = self.entries(&pop);
            pop.retain_confirmation(&next);
            if matches!(pop.kind, Panel::MoveChat(_) | Panel::Working(_) | Panel::ProviderList(_) | Panel::Palette | Panel::Accounts(_) | Panel::Login(_) | Panel::Quota | Panel::Settings | Panel::Setup(_) | Panel::Select(_, Selector::Model | Selector::Effort)) {
                if let Some(previous) = pop.entries.get(pop.selected).map(|i| &i.action).filter(|a| **a != A::Disabled) {
                    let position = next.iter().position(|i| i.action == *previous).or_else(|| {
                        let A::Connect(target) = previous else { return None };
                        next.iter().position(|i| matches!(&i.action, A::Check(t) if t == target))
                    });
                    if let Some(index) = position {
                        pop.reveal |= index != pop.selected && (matches!(pop.kind, Panel::Working(_) | Panel::Palette) || pop.follow_check && matches!(next[index].action, A::Check(_)));
                        pop.selected = index;
                    }
                }
            }
            if matches!(pop.kind, Panel::Working(_) | Panel::Select(_, Selector::Model | Selector::Effort)) && next.get(pop.selected).is_none_or(|i| i.action == A::Disabled) {
                pop.selected = next.iter().position(|v| v.checked == Some(true) && v.action != A::Disabled).or_else(|| next.iter().position(|v| v.action != A::Disabled)).unwrap_or_default();
            }
            let code = |rows: &[Item]| rows.iter().position(|row| matches!(row.decor, Decor::SignInCode));
            if let Some(shown) = code(&next).filter(|_| code(&pop.entries).is_none()) {
                pop.selected = shown;
                pop.reveal = true;
            }
            pop.entries = next;
            pop.selected = pop.selected.min(pop.entries.len().saturating_sub(1));
        }
        if matches!(pop.kind, Panel::Stats(statistics::Menu::Trends)) {
            self.draw_trend_menu(ui, &mut pop);
            self.popup = Some(pop);
            return;
        }
        if let Panel::Workers(id, _) | Panel::Confirm(id, ..) = pop.kind {
            if !self.surface.worker_space.contains_key(&id) {
                return;
            }
            self.draw_worker_overlay(ui, &mut pop, id, ime);
            self.popup = Some(pop);
            return;
        }
        if pop.confirmation() {
            if pop.entries.iter().all(|i| i.action == A::Disabled) {
                return;
            }
            self.draw_confirmation(ui, &mut pop);
            self.popup = Some(pop);
            return;
        }
        pop.provider_text.clear_bounds();
        if self.provider_dialog(ui, &mut pop) {
            self.popup = Some(pop);
            return;
        }
        if pop.kind == Panel::Settings {
            self.draw_settings(ui, &mut pop, ime);
            self.popup = Some(pop);
            return;
        }
        if let Panel::Select(id, Selector::Effort) = pop.kind {
            self.draw_tuning(ui, &mut pop, id);
            self.popup = Some(pop);
            return;
        }
        if matches!(pop.kind, Panel::WorkOptions | Panel::WorkLimit) {
            self.draw_work_options(ui, &mut pop);
            self.popup = Some(pop);
            return;
        }
        let context_pane = if let Panel::Commands(id, suggestions::Listing::Native(suggestions::Report::Context)) = pop.kind {
            let action = suggestions::Report::Context.open(id);
            let Some(hit) = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == action) else {
                self.focused = None;
                return;
            };
            pop.anchor = hit.area;
            let Some((_, area)) = self.solved.panes.iter().find(|(pane, area)| self.layout.pane(*pane).ok().and_then(|p| p.active).and_then(|t| self.session(t)) == Some(id) && rect(*area).contains(hit.area.x + hit.area.w * 0.5, hit.area.y + hit.area.h * 0.5)) else {
                return;
            };
            Some(rect(*area).inset(8. * k, 8. * k))
        } else {
            None
        };
        let editable = pop.editable();
        let (title, width, center) = match pop.kind {
            Panel::TableCopy(_) => (L::Copy, 258., false),
            Panel::Stats(_) => (L::Statistics, 278., false),
            Panel::CodexExtra(_, kind) => (kind, 540., true),
            Panel::Utility(ref d) => (d.title, 560., true),
            Panel::Recover(_) => (L::Recover, 560., true),
            Panel::Export(_) => (L::SaveChat, 520., true),
            Panel::Context(_) if pop.context.as_ref().is_some_and(recovery::Review::imported) => (L::ImportContext, 620., true),
            Panel::MoveChat(_) => (L::MoveChat, 520., true),
            Panel::Context(_) => (L::RecoverySummary, 620., true),
            Panel::Transfer(id, ref scope) if self.chats.get(&id).is_some_and(|c| c.meta.provider == scope.provider) => (L::TransferAccount, 620., true),
            Panel::Transfer(..) => (L::TransferContext, 620., true),
            Panel::Turn(ref review) => (if review.rewind { L::RewindAt } else { L::ForkAt }, 620., true),
            Panel::TurnUsage(_, _, turn_usage::Report::Detailed(..)) => (L::TurnMetrics, 428., false),
            Panel::TurnUsage(..) => (L::TurnUsage, 470., true),
            Panel::Compare(..) => (L::CompareHistory, 680., true),
            Panel::Setup(_) if pop.entries.iter().any(|item| matches!(item.action, A::Diagnose(_, availability::Step::Model))) => (L::Model, 540., true),
            Panel::Setup(_) => (L::Setup, 540., true),
            Panel::ClaudeExtra(_, view) => (view.label(), 560., true),
            Panel::Commands(..) if context_pane.is_some() => (L::ChatContext, 320., false),
            Panel::Commands(_, kind) => (
                match kind {
                    suggestions::Listing::Codex(_) => L::CodexCommand,
                    suggestions::Listing::Native(report) => report.label(),
                    suggestions::Listing::Path => L::SlashPath,
                    suggestions::Listing::Status => L::SessionInfo,
                    suggestions::Listing::Skills => L::AvailableSkills,
                    suggestions::Listing::Help => L::SlashCommands,
                },
                540.,
                true,
            ),
            Panel::Shortcuts => (L::Shortcuts, 620., true),
            Panel::ProviderList(_) => (L::Providers, 360., true),
            Panel::Palette => (L::Search, 580., true),
            Panel::PaneTools(_) => (L::ChatActions, 300., false),
            Panel::ProjectIcons(_) => (L::ProjectIcon, 508., true),
            Panel::Find(_) => (L::Find, 500., true),
            Panel::Phone => (L::Phone, 490., true),
            Panel::Login(_) | Panel::Accounts(_) => (L::Accounts, 520., true),
            Panel::Quota => (L::Quota, if self.size.w < 768. * k { 560. } else { 704. }, false),
            Panel::ProcessUsage => (L::ProcessUsage, 338., false),
            Panel::Transcript(..) => (L::Context, 240., false),
            Panel::Resend(..) => (L::Review, 460., true),
            Panel::Changes(_) => (L::GitChanges, 760., false),
            Panel::Worktrees(_) => (L::GitWorktrees, 620., true),
            Panel::Diff(ref view) => (view.title(), 760., true),
            Panel::Working(_) => (L::Running, 460., true),
            Panel::AllWorkers { .. } => (L::AllWorkers, 590., true),
            Panel::SharedFolder(_) => (L::Project, 460., false),
            Panel::Approval(..) => (L::Review, 480., false),
            Panel::OpenCode(ref page) => (page.title(), 540., true),
            Panel::Rename(_) | Panel::RenameProject(_) | Panel::RenameLogin(_) => (L::Rename, 440., true),
            Panel::WslProgram(..) => (L::WslProgram, 520., true),
            Panel::Link(..) => (L::Open, 296., false),
            Panel::Attachments(..) => (L::Attachments, 470., true),
            Panel::Select(_, Selector::Model) => (L::Model, 320., false),
            Panel::Select(..) => (L::Settings, 320., false),
            _ => (L::Settings, 240., false),
        };
        let width = (width * k).min(context_pane.map_or(self.size.w - 16. * k, |pane| pane.w).max(1.));
        if pop.reveal && matches!(&pop.kind, Panel::Diff(view) if view.wrap_rows()) {
            self.wrap_edit_rows(ui, &mut pop, width);
        }
        let providers = match pop.kind {
            Panel::Select(id, Selector::Model | Selector::Effort) => self.chats.get(&id),
            _ => None,
        };
        let history_field = editable && matches!(pop.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Turn(_));
        let filter_height = if pop.kind == Panel::Palette { 32. * k } else { 0. };
        let qr_size = if pop.kind == Panel::Phone && matches!(self.phone, PhoneStatus::Pairing { .. }) { (self.size.h - 178. * k).clamp(0., 320. * k).min((width - 28. * k).max(0.)) } else { 0. };
        let header = if history_field {
            (6. * ui.line_height(Style::Prose) + 70. * k).min((self.size.h - 300. * k).max(142. * k))
        } else if providers.is_some() {
            42. * k
        } else if editable {
            54. * k + filter_height
        } else if context_pane.is_some() || center || matches!(pop.kind, Panel::Quota | Panel::ProcessUsage | Panel::Approval(..) | Panel::TurnUsage(..)) {
            42. * k + qr_size
        } else {
            6. * k
        };
        let metrics = matches!(pop.kind, Panel::TurnUsage(_, _, turn_usage::Report::Detailed(..)));
        let stacked_context = context_pane.is_some()
            && pop.entries.iter().any(|item| {
                item.value.as_ref().is_some_and(|v| {
                    let value = ui.measure(v, Style::Control);
                    value > (width - 32. * k) * 0.48 || value + ui.measure(&item.name, Style::Control) + 52. * k > width
                })
            });
        let line = if stacked_context {
            48. * k * ui.text_scale.max(1.)
        } else if metrics {
            25. * k
        } else if pop.kind == Panel::Quota && self.size.h < 840. * k {
            30. * k * ui.text_scale.max(1.)
        } else if matches!(pop.kind, Panel::Quota | Panel::Changes(_)) {
            36. * k * ui.text_scale.max(1.)
        } else if matches!(pop.kind, Panel::Setup(_)) {
            44. * k
        } else if providers.is_some() || matches!(pop.kind, Panel::Working(_) | Panel::ProjectIcons(_)) {
            46. * k
        } else {
            30. * k
        };
        let pinned = if metrics { pop.entries.iter().take_while(|item| matches!(item.action, A::CopyCommand(_))).count() } else { usize::from(pop.kind == Panel::Quota) };
        let mut rows_h = pop.entries.iter().skip(pinned).filter(|i| !matches!(i.decor, Decor::Stop)).count() as f32 * line;
        if let Panel::Select(session, Selector::Model) = pop.kind {
            self.follow_tuning_anchor(&mut pop, session);
        }
        if let Panel::Select(id, Selector::Project) = pop.kind {
            let origin = |selector| self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == A::Open(Panel::Select(id, selector))).map(|hit| hit.area);
            if let Some(area) = origin(Selector::Project).or_else(|| origin(Selector::Composer)).or_else(|| self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == A::Field(Field::Composer(id))).map(|hit| hit.area)) {
                pop.anchor = area;
            }
        } else if (providers.is_none() && !matches!(pop.kind, Panel::Select(_, Selector::Permission)) || pop.anchor == Rect::default() || self.splits.moved) && matches!(pop.kind, Panel::Quota | Panel::ProcessUsage | Panel::Select(..)) {
            if let Some(hit) = self.surface.hits.iter().find(|h| matches!(&self.surface.actions[h.action].1, A::Open(panel) if *panel == pop.kind)) {
                pop.anchor = hit.area;
            }
        }
        let mut anchor = pop.anchor;
        if matches!(pop.kind, Panel::SharedFolder(_)) && anchor.y.max(self.size.h - anchor.bottom()) < rows_h + header + 16. * k {
            anchor = Rect::default();
        }
        let top = if matches!(pop.kind, Panel::Link(..)) { 6. } else { 36. } * k;
        let above = context_pane.map_or(anchor.y - top - 4. * k, |pane| anchor.y - 6. * k - pane.y);
        let below = context_pane.map_or(self.size.h - anchor.bottom() - 10. * k, |pane| pane.bottom() - anchor.bottom() - 6. * k);
        if context_pane.is_some() && above.max(below) < header + line + 6. * k {
            return;
        }
        let prefer_up = if providers.is_some() || matches!(pop.kind, Panel::Select(_, Selector::Permission)) { above >= below } else { matches!(pop.kind, Panel::Select(..)) && (above >= header + line + 6. * k || above >= below) };
        let max = if center || metrics || anchor == Rect::default() {
            self.size.h - top - 6. * k
        } else if prefer_up {
            above
        } else {
            above.max(below)
        };
        let available = ((max - header - 6. * k) / line).floor().max(1.) * line;
        if pop.readable && rows_h > available.min(360. * k) {
            pop.readable = false;
            pop.entries = self.entries(&pop);
            pop.selected = pop.selected.min(pop.entries.len().saturating_sub(1));
            rows_h = pop.entries.len() as f32 * line;
        }
        let body = if providers.is_some() { 360. * k } else { rows_h };
        let h = body.min(available).min(if center || metrics || pop.kind == Panel::Quota {
            rows_h
        } else if matches!(pop.kind, Panel::Chat(_)) {
            420. * k
        } else {
            360. * k
        }) + header
            + 6. * k;
        let (x, y) = if let Some(pane) = context_pane {
            let x = (anchor.right() - width).clamp(pane.x, (pane.right() - width).max(pane.x));
            (x, if above >= h { anchor.y - h - 6. * k } else { anchor.bottom() + 6. * k })
        } else if matches!(pop.kind, Panel::TableCopy(_)) {
            (anchor.right() - width, anchor.bottom() + 4. * k)
        } else if matches!(pop.kind, Panel::Link(..)) && (anchor != Rect::default() || pop.link_text.is_some()) {
            let gap = 8. * k;
            let x = if anchor == Rect::default() {
                (self.size.w - width) / 2.
            } else if anchor.right() + gap + width > self.size.w - 6. * k {
                anchor.x - width - gap
            } else {
                anchor.right() + gap
            };
            let reserve = if pop.link_text.is_none() { h } else { (9. * line).min(available).min(360. * k) + header + 6. * k };
            let y = if anchor == Rect::default() {
                (self.size.h - reserve) / 2.
            } else if anchor.bottom() + gap + reserve > self.size.h - 6. * k {
                anchor.y - reserve - gap
            } else {
                anchor.bottom() + gap
            };
            (x, y)
        } else if metrics && anchor != Rect::default() {
            let gap = 8. * k;
            let x = if anchor.right() + width + gap <= self.size.w - gap {
                anchor.right() + gap
            } else if anchor.x >= width + 2. * gap {
                anchor.x - width - gap
            } else {
                (self.size.w - width) / 2.
            };
            (x, anchor.y + (anchor.h - h) / 2.)
        } else if matches!(pop.kind, Panel::Select(_, Selector::Project)) && anchor != Rect::default() {
            (anchor.x, if prefer_up { anchor.y - h - 6. * k } else { anchor.bottom() + 6. * k })
        } else if center || anchor == Rect::default() {
            ((self.size.w - width) / 2., (88. * k).min((self.size.h - h) / 2.))
        } else {
            let x = if pop.kind == Panel::Quota { anchor.x + (anchor.w - width) / 2. } else { anchor.x };
            let y = if prefer_up || h > below && above > below { anchor.y - h - 4. * k } else { anchor.bottom() + 3. * k };
            (x, y)
        };
        let r = Rect::new(x.clamp(6. * k, (self.size.w - width - 6. * k).max(6. * k)), y.min(self.size.h - h - 6. * k).max(top), width, h);
        self.surface.disclosures.place(ui, r.y < pop.anchor.y);
        let direct_model = providers.is_some_and(|c| self.direct_model(c));
        let sign_in = if let Panel::Setup(id) = pop.kind { self.sign_in_title(id) } else { None };
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        let heading = sign_in.as_deref().unwrap_or_else(|| l.t(title));
        let name = if let Panel::Stats(menu) = &pop.kind { statistics::menu_title(menu, l.0) } else { heading };
        sf.group(if center { Role::Dialog } else { Role::Menu }, name, r, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        let first = ui.gfx.dl.instances.len();
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        if let Some(pane) = context_pane {
            ui.gfx.dl.confine(first, pane.inset(-8. * k, -8. * k));
        }
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        if matches!(pop.kind,Panel::ProjectIcons(id) if self.icon_drop == Some(id)) {
            ui.gfx.dl.outline(r, p.accent, 12. * k, 2. * k);
        }
        if let Some(c) = providers {
            sf.put(r, A::Disabled, Role::Pane, l.t(L::Model));
            let back = Rect::new(r.x + 6. * k, r.y + 6. * k, 30. * k, 30. * k);
            if ui.hovered(back) {
                ui.gfx.dl.round_rect(back, p.hover, 6. * k);
            }
            ui.gfx.dl.chevron((back.x + 15. * k, back.y + 15. * k), 9. * k, 180., 1.5 * k, p.text);
            sf.put(back, if direct_model { A::Dismiss } else { A::Open(Panel::Select(c.meta.id, Selector::Effort)) }, Role::Button, l.t(if direct_model { L::Close } else { L::Back }));
            let enabled = self.settings.enabled_providers();
            let count = enabled.clone().count().max(1) as f32;
            if count > 2. || !self.settings.acp.is_empty() {
                let b = Rect::new(r.x + 40. * k, r.y + 6. * k, r.w - 46. * k, 30. * k);
                let name = c.meta.provider.display_name();
                if !c.started && ui.hovered(b) {
                    ui.gfx.dl.round_rect(b, p.hover, 6. * k);
                }
                super::paint::center(ui, b, name, Style::Control, p.text);
                if !c.started {
                    ui.gfx.dl.chevron((b.right() - 14. * k, b.y + 15. * k), 9. * k, 0., 1.5 * k, p.secondary);
                }
                sf.put(b, if c.started { A::Disabled } else { A::Open(Panel::ProviderList(Some(c.meta.id))) }, Role::Button, &format!("{} · {name}", l.t(L::Providers)));
            } else {
                let width = (r.w - 46. * k) / count;
                for (i, provider) in enabled.enumerate() {
                    let current = provider == c.meta.provider;
                    let b = Rect::new(r.x + 40. * k + i as f32 * width, r.y + 6. * k, width, 30. * k);
                    if current || !c.started && ui.hovered(b) {
                        ui.gfx.dl.round_rect(b, if current { p.pressed } else { p.hover }, 6. * k);
                    }
                    super::paint::center(ui, b, provider.label(), Style::Control, if current { p.text } else { p.secondary });
                    let action = if c.started || current { A::Disabled } else { A::Provider(c.meta.id, provider) };
                    if let Some(n) = sf.put(b, action, Role::MenuItem, provider.label()) {
                        n.mark = Some(Mark::Choice(current));
                        if c.started {
                            n.show_help = true;
                            n.help = Some(l.t(L::Locked).into())
                        }
                    }
                }
            }
            ui.gfx.dl.rect(Rect::new(r.x + 10. * k, r.y + header - k, r.w - 20. * k, k), p.border);
        } else if editable {
            let offset = if history_field {
                ui.label(Rect::new(r.x + 16. * k, r.y, r.w - 52. * k, 42. * k), l.t(title), Style::Strong, p.text);
                sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), A::Dismiss, l.t(L::Close), "×");
                43. * k
            } else {
                9. * k
            };
            let field = Rect::new(r.x + 10. * k, r.y + offset, r.w - 20. * k, header - offset - 9. * k - filter_height);
            if filter_height > 0. {
                pop.filters.draw(ui, sf, &self.projects, Rect::new(field.x, field.bottom() + 4. * k, field.w, filter_height));
            }
            ui.gfx.dl.round_rect(field, p.background, 6. * k);
            ui.gfx.dl.outline(field, p.focus, 6. * k, k);
            let hint = match &pop.kind {
                Panel::Stats(m) => m.hint(ui.russian),
                _ => l.t(title),
            };
            *ime = pop.editor.draw(ui, field.inset(10. * k, 7. * k), true, hint);
            if let Some(n) = sf.put(field, A::Field(Field::Dialog(pop.field)), Role::Edit, name) {
                pop.editor.describe(n, usize::MAX);
            }
        } else if pop.kind == Panel::Quota {
            for check in self.checks.values() {
                if let quota::Check::Cooldown(until) = check {
                    ui.wake_in(until.saturating_duration_since(ui.now));
                }
            }
            if let Some(item) = pop.entries.first() {
                sf.row(ui, Rect::new(r.x + 6. * k, r.y + 6. * k, r.w - 46. * k, 30. * k), item, pop.selected == 0, None);
            }
            sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), A::Dismiss, l.t(L::Close), "×")
        } else if metrics {
            let available = (r.w - (54. + 32. * pinned as f32) * k).max(0.);
            ui.label(Rect::new(r.x + 16. * k, r.y, available, header), l.t(title), Style::Strong, p.text);
            for (i, item) in pop.entries.iter().take(pinned).enumerate() {
                let button = Rect::new(r.right() - (36. + (pinned - i) as f32 * 32.) * k, r.y + 6. * k, 30. * k, 30. * k);
                if ui.hovered(button) || i == pop.selected && self.tabbed {
                    ui.gfx.dl.round_rect(button, p.hover, 6. * k);
                }
                let color = if ui.hovered(button) { p.text } else { p.secondary };
                if i == 0 {
                    crate::transcript::icons::Glyph::Copy.draw(ui, button, color, false);
                } else {
                    paint::center(ui, button, "123", Style::Code, color);
                }
                if let Some(node) = sf.put(button, item.action.clone(), Role::MenuItem, &item.name) {
                    node.selected = Some(i == pop.selected);
                }
            }
            sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), A::Dismiss, l.t(L::Close), "×");
        } else if pop.kind == Panel::ProcessUsage {
            process_usage::header(ui, sf, Rect { h: header, ..r }, pop.process_info);
        } else if header > 10. * k {
            phone::draw(ui, &self.phone, Rect::new(r.x + (r.w - qr_size) * 0.5, r.y + 42. * k, qr_size, qr_size));
            ui.label(Rect::new(r.x + 16. * k, r.y, r.w - 52. * k, header - qr_size), heading, Style::Strong, p.text);
            sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), A::Dismiss, l.t(L::Close), "×")
        }
        let viewport = Rect::new(r.x + 6. * k, r.y + header, r.w - 12. * k, h - header - 6. * k);
        if let Some(chat) = providers {
            let p = chat.meta.provider;
            if models::chat_catalogue(&self.setup, chat).is_empty() {
                pop.provider_scroll.entry(p).or_insert(pop.scroll.offset());
            } else if let Some(saved) = pop.provider_scroll.remove(&p) {
                pop.scroll.jump(saved);
            }
        }
        pop.scroll.layout(rows_h, viewport.h);
        if let Some(row) = pop.row_to_show() {
            let at = pop.row_index(row).saturating_sub(pinned) as f32 * line;
            pop.scroll.reveal(at, at + line);
        }
        pop.scroll.advance(ui);
        let scrolled = pop.scroll.offset();
        sf.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        let mut y = viewport.y - scrolled;
        let mut drawn = 0..0;
        let secondary = |item: &Item| matches!(item.decor, Decor::Secondary) || matches!(item.action, A::Disabled | A::Open(Panel::Settings) | A::OpenSettings(_) | A::Dismiss | A::CopyCommand(_) | A::Diff(_, diff::Step::Continue));
        let main_button = if matches!(pop.kind, Panel::Setup(_)) { pop.entries.iter().position(|item| !secondary(item)) } else { None };
        for (i, item) in pop.entries.iter().enumerate().skip(pinned) {
            if matches!(item.decor, Decor::Stop) {
                y -= line
            }
            let rr = Rect::new(viewport.x, y, viewport.w, line);
            y += line;
            if rr.y >= viewport.bottom() {
                break;
            }
            if rr.bottom() > viewport.y {
                Popup::note_drawn(&mut drawn, i);
            }
            let check = match &item.action {
                A::ProfileQuota(scope) => self.checks.get(scope).copied(),
                A::Refresh(provider, target) => self.checks.get(&QuotaScope { login: None, provider: *provider, target: target.clone() }).copied(),
                _ => None,
            };
            if metrics && rr.bottom() > viewport.y && matches!(item.decor, Decor::Heading) {
                ui.gfx.dl.rect(Rect::new(rr.x + 10. * k, rr.y, rr.w - 20. * k, k), p.border);
            }
            if rr.bottom() <= viewport.y || sf.row(ui, rr, item, i == pop.selected, check) {
                continue;
            }
            if matches!(pop.kind, Panel::Chat(_)) && matches!(item.action, A::Open(Panel::Rename(_) | Panel::Delete(_))) {
                ui.gfx.dl.rect(Rect::new(rr.x + 10. * k, rr.y, rr.w - 20. * k, k), p.border);
            }
            let enabled = item.action != A::Disabled;
            if matches!(item.decor, Decor::SignInCode) {
                sign_in_code(ui, sf, rr, item, i == pop.selected && self.tabbed);
                continue;
            }
            let setup_button = matches!(pop.kind, Panel::Setup(_)) && (enabled || item.name == l.t(L::Checking));
            if setup_button || matches!(item.action, A::Recover(_, true) | A::AddContext(..) | A::CreateBranch(..) | A::Worktree(_, worktrees::Step::Connect) | A::Diff(_, diff::Step::Insert | diff::Step::Continue)) {
                let button = rr.inset(6. * k, if setup_button { 5. } else { 1. } * k);
                let label = if let Some(value) = &item.value { format!("{} · {value}", item.name) } else { item.name.clone() };
                let width = (ui.measure(&label, Style::Control) + 32. * k).min(button.w);
                let button = if setup_button { button.inset(10. * k, 0.) } else { Rect::new(button.x, button.y, width, button.h) };
                let tone = if !enabled {
                    paint::ButtonTone::Busy
                } else if secondary(item) || main_button.is_some_and(|first| first != i) {
                    paint::ButtonTone::Secondary
                } else {
                    paint::ButtonTone::Primary
                };
                paint::dialog_button(ui, button, &label, tone, i == pop.selected && self.tabbed);
                if let Some(n) = sf.put(button, item.action.clone(), Role::MenuItem, &item.name) {
                    n.value.clone_from(&item.value);
                    n.selected = Some(i == pop.selected);
                }
                continue;
            }
            if enabled && (i == pop.selected || ui.hovered(rr)) {
                ui.gfx.dl.round_rect(rr, if ui.hovered(rr) { p.pressed } else { p.hover }, 6. * k)
            }
            let mut indent = (12. + item.indent as f32 * 14.) * k;
            let project = match &item.action {
                A::MoveChat(_, project) | A::Pick(_, Choice::Workspace(project, _)) | A::NewIn(project, _) | A::Filter(palette::Choice::Project(Some(project))) | A::Open(Panel::ProjectIcons(project)) => Some(*project),
                A::Reveal(id, _) | A::Working(id) if matches!(pop.kind, Panel::Palette | Panel::Working(_)) => self.chats.get(id).map(|c| if c.meta.projectless() { ProjectId(0) } else { c.meta.project }),
                _ => None,
            };
            if self.settings.project_icons && project == Some(ProjectId(0)) {
                sidebar::chat_icon(ui, Rect::new(rr.x + indent, rr.y + rr.h / 2. - 8. * k, 16. * k, 16. * k));
                indent += 22. * k;
            } else if let Some(icon) = project.filter(|_| self.settings.project_icons).and_then(|id| self.icons.get(&id)) {
                if icon.draw(ui, Rect::new(rr.x + indent, rr.y + rr.h / 2. - 8. * k, 16. * k, 16. * k)) {
                    indent += 22. * k;
                }
            }
            if let Panel::ProjectIcons(id) = pop.kind {
                let icon = match &item.action {
                    A::ChooseIcon(_, path) => pop.icon_choices.as_ref().and_then(|icons| icons.iter().find(|(info, _)| &info.path == path)).map(|(_, icon)| icon),
                    _ if i == 0 => self.icons.get(&id),
                    _ => None,
                };
                if i == 0 || icon.is_some() {
                    if let Some(icon) = icon {
                        icon.draw(ui, Rect::new(rr.x + indent, rr.y + rr.h / 2. - 16. * k, 32. * k, 32. * k));
                    }
                    indent += 44. * k;
                }
                if i == 1 || i == 4 {
                    ui.gfx.dl.rect(Rect::new(rr.x + 10. * k, rr.y, rr.w - 20. * k, k), p.border);
                }
            }
            let color = if !enabled {
                p.secondary
            } else if matches!(item.action, A::Pick(_, Choice::Permission(PermissionMode::Full))) {
                p.amber
            } else if matches!(item.action, A::Open(Panel::Delete(_)) | A::Delete(_) | A::DeleteProject(_) | A::StopGroup(..) | A::Diff(_, diff::Step::ConfirmReject)) {
                p.red
            } else {
                p.text
            };
            let mut text = Rect::new(rr.x + indent, rr.y, rr.w - indent - 8. * k, rr.h);
            if let Some(checked) = item.checked {
                text.w -= 24. * k;
                if checked {
                    ui.gfx.dl.check(Rect::new(rr.right() - 25. * k, rr.y + rr.h / 2. - 7. * k, 14. * k, 14. * k), p.accent)
                }
            }
            if matches!(pop.kind, Panel::ProjectIcons(_)) && !item.detail.is_empty() {
                let top = Rect::new(text.x, text.y + 2. * k, text.w, text.h / 2.);
                let size = item.value.as_ref().map_or(0., |v| (ui.measure(v, Style::Caption) + 10. * k).min(text.w * 0.57));
                let title = rows::middle(ui, &item.name, top.w - size, Style::Control);
                ui.label(Rect::new(top.x, top.y, top.w - size, top.h), &title, Style::Control, p.text);
                if let Some(value) = &item.value {
                    ui.label(Rect::new(top.right() - size + 6. * k, top.y, size - 6. * k, top.h), value, Style::Caption, p.secondary);
                }
                let source = rows::middle(ui, &item.detail, text.w, Style::Caption);
                ui.label(Rect::new(text.x, text.y + text.h / 2., text.w, text.h / 2. - 2. * k), &source, Style::Caption, p.secondary);
            } else if matches!(item.action, A::Working(_) | A::Pick(_, Choice::Model(..)) | A::ProjectModel(..)) && !item.detail.is_empty() {
                ui.label(Rect::new(text.x, text.y + 2. * k, text.w, text.h / 2.), &item.name, Style::Control, color);
                ui.label(Rect::new(text.x, text.y + text.h / 2., text.w, text.h / 2. - 2. * k), item.detail.lines().next().unwrap_or_default(), Style::Caption, p.secondary);
            } else if matches!(pop.kind, Panel::Worktrees(_) | Panel::Diff(_)) {
                let width = item.value.as_ref().map_or(0., |v| (ui.measure(v, Style::Caption) + 10. * k).min(text.w * 0.4));
                let short = rows::middle(ui, &item.name, text.w - width, Style::Control);
                ui.label(Rect::new(text.x, text.y, text.w - width, text.h), &short, Style::Control, color);
                if let Some(value) = &item.value {
                    let short = rows::middle(ui, value, width - 8. * k, Style::Caption);
                    ui.label(Rect::new(text.right() - width + 8. * k, text.y, width - 8. * k, text.h), &short, Style::Caption, p.secondary);
                }
            } else if stacked_context && item.value.is_some() {
                ui.label(Rect { h: text.h * 0.5, ..text }, &item.name, Style::Caption, p.secondary);
                ui.label(Rect { y: text.y + text.h * 0.5, h: text.h * 0.5, ..text }, item.value.as_deref().unwrap_or_default(), Style::Control, p.text);
            } else if let Some(value) = &item.value {
                let vw = ui.measure(value, Style::Control).min(text.w * 0.48);
                ui.label(Rect::new(text.x, text.y, text.w - vw - 12. * k, text.h), &item.name, Style::Control, color);
                ui.label(Rect::new(text.right() - vw - 4. * k, text.y, vw, text.h), value, Style::Control, p.secondary);
            } else if matches!(pop.kind, Panel::Link(..)) && !enabled {
                let preview = rows::middle(ui, &item.name, text.w, Style::Caption);
                ui.label(text, &preview, Style::Caption, color);
            } else {
                ui.label(text, &item.name, Style::Control, color);
            }
            if let Some(n) = sf.put(rr, item.action.clone(), if enabled { Role::MenuItem } else { Role::Text }, &item.name) {
                n.selected = Some(i == pop.selected);
                n.mark = item.checked.map(if matches!(item.action, A::Import(import::Choice::Select(..) | import::Choice::Recover(..)) | A::Stats(statistics::Op::Filter(..) | statistics::Op::Column(_))) { Mark::Toggle } else { Mark::Choice });
                n.value.clone_from(&item.value);
                if !item.detail.is_empty() && item.detail != item.name {
                    n.help = Some(item.detail.clone());
                    n.show_help = item.tip;
                }
                if ui.hovered(rr) && !n.show_help {
                    let value_width = item.value.as_ref().map_or(0., |v| ui.measure(v, Style::Control));
                    let clipped_value = value_width > text.w * 0.48;
                    let clipped_name = ui.measure(&item.name, Style::Control) > text.w - value_width.min(text.w * 0.48) - if value_width > 0. { 12. * k } else { 0. };
                    let clipped_detail = !item.detail.is_empty() && matches!(item.action, A::Working(_) | A::Pick(_, Choice::Model(..)) | A::ProjectModel(..)) && (item.detail.contains('\n') || ui.measure(&item.detail, Style::Caption) > text.w);
                    if clipped_value || clipped_name || clipped_detail {
                        n.show_help = true;
                        n.help = Some([clipped_name.then_some(item.name.as_str()), item.value.as_deref().filter(|_| clipped_value), clipped_detail.then_some(item.detail.as_str())].into_iter().flatten().collect::<Vec<_>>().join("\n"));
                    }
                }
            }
        }
        pop.drawn = drawn;
        pop.fixed_rows = pinned;
        ui.gfx.dl.confine(first, viewport);
        sf.clip(None);
        if rows_h > viewport.h {
            let h = viewport.h * viewport.h / rows_h;
            let thumb_bounds = Rect::new(r.right() - 5. * k, viewport.y + scrolled * viewport.h / rows_h, 3. * k, h);
            ui.gfx.dl.round_rect(thumb_bounds, p.track, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb_bounds, viewport.h, rows_h - viewport.h, Some(pop.field));
        }
        self.popup = Some(pop)
    }
}

fn quick_option(provider: Option<ProviderKind>, option: &ApprovalOption) -> bool {
    matches!(option.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Deny | ApprovalChoice::DenyAndStop) && (option.detail.is_none() || provider == Some(ProviderKind::Kimi))
}

fn sign_in_code<B: TextBackend>(ui: &mut Ui<'_, B>, sf: &mut Surface, row: Rect, item: &Item, focused: bool) {
    let k = ui.scale;
    let label = item.value.as_deref().unwrap_or_default();
    let width = (ui.measure(label, Style::Control) + 32. * k).min(row.w * 0.5);
    let button = Rect::new(row.right() - width - 16. * k, row.y + 5. * k, width, row.h - 10. * k);
    ui.label(Rect::new(row.x + 16. * k, row.y, (button.x - row.x - 24. * k).max(k), row.h), &item.name, Style::Heading(1), ui.palette.text);
    paint::dialog_button(ui, button, label, paint::ButtonTone::Secondary, focused);
    if let Some(node) = sf.put(button, item.action.clone(), Role::MenuItem, &item.name) {
        node.value.clone_from(&item.value);
        node.help = Some(item.detail.clone());
    }
}
