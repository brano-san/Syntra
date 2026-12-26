use super::*;
use Action as A;
impl App {
    pub(super) fn show(&mut self, kind: Panel, anchor: Rect) {
        let anchor = if anchor == Rect::default() { self.surface.hits.iter().find(|h| matches!(&self.surface.actions[h.action].1, A::Open(panel) if *panel == kind)).map_or(anchor, |h| h.area) } else { anchor };
        let text = match kind {
            Panel::Rename(s) => self.chats.get(&s).map(|c| self.lang().pick(&c.meta.title).into_owned()),
            Panel::RenameProject(id) => self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()),
            _ => None,
        }
        .unwrap_or_default();
        let mut editor = Editor::from_draft(Draft { text, ..Draft::default() });
        editor.select_all();
        self.history.clear();
        self.found.clear();
        let mut popup = Popup { kind, anchor, field: token(), editor, entries: vec![], selected: 0, scroll: 0., reveal: true, workers_changed: false };
        popup.entries = self.entries(&popup);
        popup.selected = popup.entries.iter().position(|v| matches!(v.action, A::Stream(..)) || v.checked == Some(true) && v.action != A::Disabled).or_else(|| popup.entries.iter().position(|v| v.action != A::Disabled)).unwrap_or_default();
        self.popup = Some(popup);
    }
    pub(super) fn refresh_choices(&mut self) {
        if let Some(mut p) = self.popup.take() {
            p.entries = self.entries(&p);
            if p.entries.get(p.selected).is_none_or(|item| item.action == A::Disabled) {
                p.selected = p.entries.iter().position(|v| v.action != A::Disabled).unwrap_or_default();
            }
            self.popup = Some(p)
        }
    }
    fn entries(&self, p: &Popup) -> Vec<Item> {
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
    fn build_entries(&self, p: &Popup) -> Vec<Item> {
        let l = self.lang();
        let t = |k| l.t(k);
        let row = |k, a| Item::new(t(k), a);
        let mut rows = vec![];
        match p.kind.clone() {
            Panel::Palette => {
                let query = p.editor.draft.text.trim().to_lowercase();
                rows.extend(
                    [
                        row(L::New, A::New(self.layout.focused())),
                        row(L::Settings, A::Open(Panel::Settings)),
                        row(L::Add, A::Add(None)),
                        row(L::Sidebar, A::Sidebar),
                        row(L::SplitRight, A::Split(Side::Right)),
                        row(L::SplitDown, A::Split(Side::Bottom)),
                        row(L::Reopen, A::Reopen),
                    ]
                    .into_iter()
                    .filter(|v| (v.action != A::Reopen || !self.layout.closed().is_empty()) && v.name.to_lowercase().contains(&query)),
                );
                let mut recent = std::collections::BinaryHeap::new();
                for c in self.chats.values().filter(|c| c.persisted && (query.is_empty() || c.title(l).to_lowercase().contains(&query))) {
                    recent.push((c.meta.archived, !c.meta.pinned, std::cmp::Reverse(c.meta.active_ms), c.meta.id));
                    if recent.len() > 100 {
                        recent.pop();
                    }
                }
                for (_, _, _, id) in recent.into_sorted_vec() {
                    let c = &self.chats[&id];
                    rows.push(Item::new(c.title(l), A::Reveal(c.meta.id, None)).help(l.target(&c.meta.root.target)))
                }
                for hit in &self.history {
                    if hit.excerpt.contains('\u{1e}') && !l.pick(&hit.excerpt).to_lowercase().contains(&query) {
                        continue;
                    }
                    if let Some(c) = self.chats.get(&hit.session) {
                        rows.push(Item::new(format!("{} · {}", c.title(l), hit.excerpt), A::Reveal(hit.session, hit.block)))
                    }
                }
            }
            Panel::Find(id) => {
                for b in &self.found {
                    rows.push(Item::new(format!("#{}   {}", b.0 + 1, p.editor.draft.text), A::Reveal(id, Some(*b))))
                }
            }
            Panel::Rename(_) | Panel::RenameProject(_) => rows.push(row(L::Save, A::Save)),
            Panel::Delete(id) => rows.push(row(L::ConfirmDelete, A::Delete(id))),
            Panel::DeleteProject(id) => rows.push(row(L::ConfirmDelete, A::DeleteProject(id))),
            Panel::Chat(id) => {
                if let Some(c) = self.chats.get(&id) {
                    rows.extend([
                        row(L::Rename, A::Open(Panel::Rename(id))),
                        row(if c.meta.pinned { L::Unpin } else { L::Pin }, A::Pin(id, !c.meta.pinned)),
                        row(if c.meta.archived { L::Unarchive } else { L::ToArchive }, A::ArchiveChat(id, !c.meta.archived)),
                        row(L::Delete, A::Open(Panel::Delete(id))),
                    ])
                }
            }
            Panel::Project(id) => {
                if let Some(pr) = self.projects.iter().find(|pr| pr.id == id) {
                    rows.extend([
                        row(L::Rename, A::Open(Panel::RenameProject(id))),
                        row(L::AddFolder, A::Add(Some(id))),
                        row(L::ChangeIcon, A::Icon(id, false)),
                        row(L::ResetIcon, A::Icon(id, true)),
                        row(if pr.archived { L::Unarchive } else { L::ToArchive }, A::ArchiveProject(id, !pr.archived)),
                        row(L::Delete, A::Open(Panel::DeleteProject(id))),
                    ])
                }
            }
            Panel::Edit(f) => {
                for (k, key) in [(L::Undo, 'z'), (L::Redo, 'y'), (L::Cut, 'x'), (L::Copy, 'c'), (L::Paste, 'v'), (L::All, 'a')] {
                    rows.push(row(k, A::Edit(f, Key::Char(key))))
                }
            }
            Panel::Settings => return self.preferences(),
            Panel::Quota => return self.quotas(),
            Panel::Workers(id, expanded) => return self.workers(id, expanded),
            Panel::Confirm(id, conn, kind, runs) => {
                if let Some(c) = self.chats.get(&id) {
                    rows.push(Item::new(format!("{} · {}", t(L::ConfirmStop), l.count(kind, runs.len())), A::StopGroup(id, conn, kind, runs.clone())));
                    for run in runs {
                        if let Some(w) = c.workers.get(&run.id).filter(|w| w.run == run.run) {
                            rows.push(Item::new(&w.title, A::Disabled))
                        }
                    }
                }
            }
            Panel::Link(target, path, line) => {
                rows.push(row(L::Outside, A::Disabled));
                rows.push(Item::new(format!("{} · {path}", t(L::Open)), A::Resource(target, path, line)))
            }
            Panel::Select(id, selector) => {
                if let Some(c) = self.chats.get(&id) {
                    let m = &c.meta;
                    let pick = |name: String, v| Item::new(name, A::Pick(id, v));
                    match selector {
                        Selector::Project | Selector::Target => {
                            if selector == Selector::Project && m.root.path.is_empty() {
                                rows.push(row(L::Choose, A::Disabled))
                            }
                            for project in self.projects.iter().filter(|pr| !pr.archived && (selector == Selector::Project || pr.id == m.project)) {
                                for w in &project.workspaces {
                                    let title = format!("{} · {}", project.name, l.target(&w.root.target));
                                    rows.push(pick(title, Choice::Workspace(project.id, w.id)).help(w.root.path.as_ref()))
                                }
                            }
                            rows.push(row(L::AddFolder, A::Add((selector == Selector::Target && m.project.0 != 0).then_some(m.project))))
                        }
                        Selector::Model | Selector::Effort => return self.model_choices(c, selector),
                        Selector::Permission => {
                            for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::ReadOnly] {
                                rows.push(pick(l.permission(mode).into(), Choice::Permission(mode)))
                            }
                        }
                    }
                }
            }
            Panel::Approval(id, approval) => {
                if let Some(a) = self.chats.get(&id).and_then(|c| c.status.approvals.iter().find(|a| a.request.id == approval && !a.answered && !c.answered.contains(&approval))) {
                    let desc = match &a.request.subject {
                        ApprovalSubject::Command { command, cwd, extra, .. } => format!("{} · {command} {}", cwd.as_deref().unwrap_or_default(), extra.join(" ")),
                        ApprovalSubject::Edit { changes } => changes.iter().map(|v| v.path.as_str()).collect::<Vec<_>>().join(", "),
                        ApprovalSubject::Tool { name, input } => format!("{name} · {input}"),
                        ApprovalSubject::Questions(_) => t(L::Review).into(),
                    };
                    rows.push(Item::new(desc, A::Reveal(id, Some(a.block))));
                    if let Some(reason) = &a.request.reason {
                        rows.push(Item::new(reason, A::Disabled))
                    }
                    if !matches!(a.request.subject, ApprovalSubject::Questions(_)) {
                        for option in &a.request.options {
                            if option.kind != ApprovalChoice::Answer {
                                let mut title = l.option(&option.kind);
                                if let Some(d) = &option.detail {
                                    title.push_str(" · ");
                                    title.push_str(d)
                                }
                                rows.push(Item::new(title, A::Answer(id, approval, option.id.clone())))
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
    fn preferences(&self) -> Vec<Item> {
        let l = self.lang();
        let t = |k| l.t(k);
        let v = &self.settings;
        let switch = |v| t(if v { L::On } else { L::Off });
        let setting = |k, value: &str, s| Item::new(t(k), A::Setting(s)).value(value);
        let heading = |key| Item::new(t(key), A::Disabled).decor(Decor::Heading);
        let mut rows = vec![
            heading(L::Appearance),
            setting(
                L::Theme,
                t(match v.theme {
                    ThemeChoice::System => L::System,
                    ThemeChoice::Dark => L::Dark,
                    ThemeChoice::Light => L::Light,
                }),
                Setting::Theme,
            ),
            setting(
                L::Language,
                match v.language {
                    Language::System => t(L::System),
                    Language::English => t(L::English),
                    Language::Russian => t(L::Russian),
                },
                Setting::Language,
            ),
            setting(L::Motion, switch(v.reduce_motion), Setting::Motion),
            setting(L::TextSize, &format!("{:.0}%", v.text_scale * 100.), Setting::Size(1)),
            heading(L::Messages),
            setting(L::Enter, if v.enter_sends { "Enter" } else { "Shift + Enter" }, Setting::Enter),
            heading(L::Providers),
        ];
        for provider in ProviderKind::ALL {
            rows.push(Item::new(provider.label(), A::Setting(Setting::Provider(provider))).value(switch(v.enabled(provider))))
        }
        rows.push(heading(L::Computers));
        let diagnostic = |name: String, value: String| Item::new(name, A::Disabled).value(&value).help(value).decor(Decor::Diagnostic);
        for target in &self.targets {
            let host = self.hosts.get(target);
            let status = match host {
                Some(HostStatus::Ready(f)) => format!("{} · {} · {} · {}", f.os, f.helper_version, f.user, f.home),
                Some(HostStatus::Lost { reason }) => reason.clone(),
                Some(HostStatus::Connecting) => t(L::Connecting).into(),
                _ => t(L::Idle).into(),
            };
            rows.push(diagnostic(l.target(target), status));
            for provider in ProviderKind::ALL {
                let install = match provider {
                    ProviderKind::Claude => "npm install -g @anthropic-ai/claude-code@latest",
                    ProviderKind::Codex => "npm install -g @openai/codex",
                };
                let (status, command) = match self.setup.get(&(provider, target.clone())) {
                    Some(ProviderSetup::Ready { executable, version, .. }) => (format!("{} · {executable}", version.as_deref().unwrap_or(t(L::Ready))), None),
                    Some(ProviderSetup::SignedOut { executable, command }) => (format!("{} · {executable}", t(L::SignedOut)), Some(command.as_str())),
                    Some(ProviderSetup::Missing { searched }) => (format!("{} · {searched}", t(L::Missing)), Some(install)),
                    Some(ProviderSetup::Foreign { found }) => (format!("{} · {found}", t(L::Foreign)), Some(install)),
                    Some(ProviderSetup::Failed { reason }) => (reason.clone(), None),
                    Some(ProviderSetup::Checking) => (t(L::Checking).into(), None),
                    _ => (t(L::NoData).into(), None),
                };
                rows.push(diagnostic(provider.label().into(), status));
                if let Some(cmd) = command.filter(|cmd| !cmd.is_empty()) {
                    let command = l.pick(cmd);
                    rows.push(Item::new(command.as_ref(), A::CopyCommand(command.to_string())).value(t(L::Copy)).decor(Decor::Command));
                }
            }
            if !matches!(host, Some(HostStatus::Ready(_) | HostStatus::Connecting)) {
                rows.push(Item::new(t(L::Connect), A::Connect(target.clone())).value(&l.target(target)))
            }
            rows.push(Item::new(t(L::Setup), A::Check(target.clone())).value(&l.target(target)));
        }
        rows
    }
    fn workers(&self, id: SessionId, expanded: Option<WorkerKind>) -> Vec<Item> {
        let mut rows = vec![];
        let Some(c) = self.chats.get(&id) else { return rows };
        let l = self.lang();
        for kind in [WorkerKind::Agent, WorkerKind::Task] {
            let agents = kind == WorkerKind::Agent;
            let mut active: Vec<_> = c.workers.running(kind).collect();
            let finished = c.workers.finished(kind).count();
            if active.is_empty() && finished == 0 {
                continue;
            }
            let header = format!("{} · {}", l.t(if agents { L::Agents } else { L::Background }), active.len());
            let can_stop = c.status.connection.filter(|_| c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker));
            let stop = can_stop.filter(|_| active.iter().all(|w| w.can_stop));
            let group = if active.is_empty() {
                Item::new("", A::Disabled)
            } else {
                let action = stop.map_or(A::Disabled, |conn| {
                    let runs = active.iter().map(|w| WorkerRun { id: w.id.clone(), run: w.run }).collect();
                    A::Open(Panel::Confirm(id, conn, kind, runs))
                });
                Item::new(l.t(if agents { L::StopAgents } else { L::StopTasks }), action).help(if stop.is_none() { l.t(L::Unsupported) } else { "" })
            };
            rows.push(group.decor(Decor::Header(header)));
            active.sort_by_cached_key(|w| {
                let mut path = vec![w.id.clone()];
                let mut node = *w;
                while let Some(parent) = node.parent.as_ref().and_then(|id| c.workers.get(id)) {
                    if path.len() >= 16 {
                        break;
                    }
                    path.push(parent.id.clone());
                    node = parent
                }
                path.reverse();
                path
            });
            let worker = |rows: &mut Vec<Item>, w: &Worker| {
                let title = l.pick(if w.title.is_empty() { w.id.as_str() } else { &w.title });
                let running = w.status == WorkerStatus::Running;
                let stop = can_stop.filter(|_| running && w.can_stop);
                let status = l.t(match w.status {
                    WorkerStatus::Running => L::Running,
                    WorkerStatus::Idle => L::WorkerIdle,
                    WorkerStatus::Failed => L::Failed,
                    WorkerStatus::Stopped => L::Stopped,
                    WorkerStatus::Lost => L::Lost,
                    WorkerStatus::Completed => L::Finished,
                });
                let mut help = format!("{title} · {status}");
                if let Some(summary) = &w.summary {
                    help.push('\n');
                    help.push_str(summary)
                }
                if running && stop.is_none() {
                    help.push('\n');
                    help.push_str(l.t(L::Unsupported))
                }
                let mut item = Item::new(title.as_ref(), A::Stream(id, Some(w.id.clone()))).help(help).decor(Decor::Worker { state: w.status, started: w.started_ms, ended: w.ended_ms, stop: stop.is_some() });
                item.indent = c.workers.depth(&w.id).min(8);
                rows.push(item);
                if let Some(conn) = stop {
                    rows.push(Item::new(format!("{} · {title}", l.t(L::Stop)), A::StopGroup(id, conn, kind, vec![WorkerRun { id: w.id.clone(), run: w.run }])).decor(Decor::Stop))
                }
            };
            for w in active {
                worker(&mut rows, w)
            }
            if finished > 0 {
                let open = expanded == Some(kind);
                rows.push(Item::new(format!("{} {} · {finished}", if open { "⌄" } else { "›" }, l.t(L::Finished)), A::Open(Panel::Workers(id, (!open).then_some(kind)))));
                if open {
                    for w in c.workers.finished(kind) {
                        worker(&mut rows, w)
                    }
                }
            }
        }
        rows
    }
    pub(super) fn draw_popup<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, ime: &mut Option<Rect>) {
        let Some(mut pop) = self.popup.take() else { return };
        let l = self.lang();
        let p = ui.palette;
        let k = ui.scale;
        if pop.workers_changed {
            let previous = pop.entries.get(pop.selected).map(|i| &i.action);
            let next = self.entries(&pop);
            pop.selected = next.iter().position(|i| Some(&i.action) == previous).or_else(|| next.iter().position(|i| matches!(i.action, A::Stream(..)))).unwrap_or_default();
            pop.entries = next;
            pop.workers_changed = false;
        } else if !matches!(pop.kind, Panel::Workers(..)) {
            pop.entries = self.entries(&pop);
            pop.selected = pop.selected.min(pop.entries.len().saturating_sub(1));
        }
        let editable = pop.editable();
        let (title, width, center) = match pop.kind {
            Panel::Palette => (L::Search, 580., true),
            Panel::Find(_) => (L::Find, 500., true),
            Panel::Settings => (L::Settings, 620., true),
            Panel::Quota => (L::Quota, 560., false),
            Panel::Workers(..) => (L::Workers, 340., false),
            Panel::Confirm(..) => (L::ConfirmStop, 340., false),
            Panel::Approval(..) => (L::Review, 480., false),
            Panel::Rename(_) | Panel::RenameProject(_) => (L::Rename, 440., true),
            Panel::Delete(_) | Panel::DeleteProject(_) => (L::Delete, 320., true),
            Panel::Link(..) => (L::Open, 470., true),
            Panel::Select(..) => (L::Settings, 320., false),
            _ => (L::Settings, 240., false),
        };
        let width = (width * k).min((self.size.w - 16. * k).max(1.));
        let providers = match pop.kind {
            Panel::Select(id, Selector::Model | Selector::Effort) => self.chats.get(&id),
            _ => None,
        };
        let header = if providers.is_some() {
            42. * k
        } else if editable {
            54. * k
        } else if center || matches!(pop.kind, Panel::Quota | Panel::Confirm(..) | Panel::Approval(..)) {
            42. * k
        } else {
            6. * k
        };
        let line = 30. * k;
        let rows_h = pop.entries.iter().filter(|i| !matches!(i.decor, Decor::Stop)).count() as f32 * line;
        let anchor = pop.anchor;
        let max = if center || anchor == Rect::default() { self.size.h - 24. * k } else { (anchor.y.max(self.size.h - anchor.bottom()) - 10. * k).max(header + line + 6. * k) };
        let available = ((max - header - 6. * k) / line).floor().max(1.) * line;
        let h = rows_h.min(available).min(if center { rows_h } else { 360. * k }) + header + 6. * k;
        let (x, y) = if center || anchor == Rect::default() {
            ((self.size.w - width) / 2., (88. * k).min((self.size.h - h) / 2.))
        } else {
            (anchor.x, (if !matches!(pop.kind, Panel::Workers(..) | Panel::Confirm(..) | Panel::Quota) && anchor.bottom() + h + 4. * k <= self.size.h { anchor.bottom() + 3. * k } else { anchor.y - h - 4. * k }))
        };
        let r = Rect::new(x.clamp(6. * k, (self.size.w - width - 6. * k).max(6. * k)), y.clamp(6. * k, (self.size.h - h - 6. * k).max(6. * k)), width, h);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(if center { Role::Dialog } else { Role::Menu }, l.t(title), r, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        if let Some(c) = providers {
            let enabled = ProviderKind::ALL.into_iter().filter(|p| self.settings.enabled(*p));
            let count = enabled.clone().count().max(1) as f32;
            let width = (r.w - 12. * k) / count;
            for (i, provider) in enabled.enumerate() {
                let current = provider == c.meta.provider;
                let b = Rect::new(r.x + 6. * k + i as f32 * width, r.y + 6. * k, width, 30. * k);
                if current || !c.started && ui.hovered(b) {
                    ui.gfx.dl.round_rect(b, if current { p.pressed } else { p.hover }, 6. * k);
                }
                super::paint::center(ui, b, provider.label(), Style::Control, if current { p.text } else { p.secondary });
                let action = if c.started || current { A::Disabled } else { A::Provider(c.meta.id, provider) };
                if let Some(n) = sf.put(b, action, Role::MenuItem, provider.label()) {
                    n.selected = Some(current);
                    if c.started {
                        n.help = Some(l.t(L::Locked).into())
                    }
                }
            }
            ui.gfx.dl.rect(Rect::new(r.x + 10. * k, r.y + header - k, r.w - 20. * k, k), p.border);
        } else if editable {
            let field = Rect::new(r.x + 10. * k, r.y + 9. * k, r.w - 20. * k, 36. * k);
            ui.gfx.dl.round_rect(field, p.background, 6. * k);
            ui.gfx.dl.outline(field, p.focus, 6. * k, k);
            *ime = pop.editor.draw(ui, field.inset(10. * k, 7. * k), true, l.t(title));
            if let Some(n) = sf.put(field, A::Field(Field::Dialog(pop.field)), Role::Edit, l.t(title)) {
                n.value = Some(pop.editor.draft.text.clone())
            }
        } else if header > 10. * k {
            ui.label(Rect::new(r.x + 16. * k, r.y, r.w - 52. * k, header), l.t(title), Style::Strong, p.text);
            sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), A::Dismiss, l.t(L::Close), "×")
        }
        let viewport = Rect::new(r.x + 6. * k, r.y + header, r.w - 12. * k, h - header - 6. * k);
        if pop.reveal {
            let at = pop.row_index(pop.selected) as f32 * line;
            pop.scroll = pop.scroll.min(at).max(at + line - viewport.h);
            pop.reveal = false
        }
        pop.scroll = pop.scroll.clamp(0., (rows_h - viewport.h).max(0.));
        sf.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        let mut y = viewport.y - pop.scroll;
        for (i, item) in pop.entries.iter().enumerate() {
            if matches!(item.decor, Decor::Stop) {
                y -= line
            }
            let rr = Rect::new(viewport.x, y, viewport.w, line);
            y += line;
            if rr.y >= viewport.bottom() {
                break;
            }
            if rr.bottom() <= viewport.y || sf.row(ui, rr, item, i == pop.selected) {
                continue;
            }
            let enabled = item.action != A::Disabled;
            if enabled && (i == pop.selected || ui.hovered(rr)) {
                ui.gfx.dl.round_rect(rr, if ui.hovered(rr) { p.pressed } else { p.hover }, 6. * k)
            }
            let indent = (12. + item.indent as f32 * 14.) * k;
            let color = if !enabled {
                p.secondary
            } else if matches!(item.action, A::Delete(_) | A::DeleteProject(_) | A::StopGroup(..)) {
                p.red
            } else {
                p.text
            };
            let mut text = Rect::new(rr.x + indent, rr.y, rr.w - indent - 8. * k, rr.h);
            if let Some(checked) = item.checked {
                text.w -= 24. * k;
                if checked {
                    ui.gfx.dl.check(Rect::new(rr.right() - 25. * k, rr.y + 8. * k, 14. * k, 14. * k), p.accent)
                }
            }
            if matches!(item.action, A::Setting(Setting::Size(_))) {
                let left = rr.right() - 114. * k;
                ui.label(Rect::new(text.x, text.y, left - text.x, text.h), &item.name, Style::Control, color);
                let minus = Rect::new(left, rr.y, 30. * k, line);
                let plus = Rect::new(rr.right() - 34. * k, rr.y, 30. * k, line);
                sf.button(ui, minus, A::Setting(Setting::Size(-1)), l.t(L::Decrease), "−");
                super::paint::center(ui, Rect::new(minus.right(), rr.y, plus.x - minus.right(), line), item.value.as_deref().unwrap_or_default(), Style::Control, p.text);
                sf.button(ui, plus, A::Setting(Setting::Size(1)), l.t(L::Increase), "＋");
                continue;
            }
            if let Some(value) = &item.value {
                let vw = ui.measure(value, Style::Control).min(text.w * 0.48);
                ui.label(Rect::new(text.x, text.y, text.w - vw - 12. * k, text.h), &item.name, Style::Control, color);
                ui.label(Rect::new(text.right() - vw - 4. * k, text.y, vw, text.h), value, Style::Control, p.secondary);
            } else {
                ui.label(text, &item.name, Style::Control, color);
            }
            if let Some(n) = sf.put(rr, item.action.clone(), if enabled { Role::MenuItem } else { Role::Text }, &item.name) {
                n.selected = item.checked.or(Some(i == pop.selected));
                n.value.clone_from(&item.value);
                if !item.detail.is_empty() {
                    n.help = Some(item.detail.clone())
                }
            }
        }
        ui.gfx.dl.confine(first, viewport);
        sf.clip(None);
        if rows_h > viewport.h {
            let h = viewport.h * viewport.h / rows_h;
            ui.gfx.dl.round_rect(Rect::new(r.right() - 5. * k, viewport.y + pop.scroll * viewport.h / rows_h, 3. * k, h), p.track, 2. * k)
        }
        self.popup = Some(pop)
    }
}
