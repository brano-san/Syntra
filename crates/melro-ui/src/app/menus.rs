use super::*;
use Action as A;
impl App {
    pub(super) fn show(&mut self, kind: Panel, anchor: Rect) {
        let text = match kind {
            Panel::Rename(s) => self.chats.get(&s).map(|c| c.meta.title.clone()),
            Panel::RenameProject(id) => self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()),
            _ => None,
        }
        .unwrap_or_default();
        let mut editor = Editor::from_draft(Draft { text, ..Draft::default() });
        editor.select_all();
        self.history.clear();
        self.found.clear();
        let mut popup = Popup { kind, anchor, field: token(), editor, entries: vec![], selected: 0, scroll: 0. };
        popup.entries = self.entries(&popup);
        popup.selected = popup.entries.iter().position(|v| v.action != A::Disabled).unwrap_or_default();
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
                    if let Some(c) = self.chats.get(&hit.session) {
                        rows.push(Item::new(format!("{} · {}", c.title(l), hit.excerpt), A::Reveal(hit.session, Some(hit.block))))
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
                            for project in self.projects.iter().filter(|pr| !pr.archived && (selector == Selector::Project || pr.id == m.project)) {
                                for w in &project.workspaces {
                                    let title = format!("{} · {}", project.name, l.target(&w.root.target));
                                    rows.push(pick(title, Choice::Workspace(project.id, w.id)).help(w.root.path.as_ref()))
                                }
                            }
                            rows.push(row(L::AddFolder, A::Add((selector == Selector::Target && m.project.0 != 0).then_some(m.project))))
                        }
                        Selector::Model => {
                            for provider in ProviderKind::ALL.into_iter().filter(|v| self.settings.enabled(*v) && (!c.started || m.provider == *v)) {
                                rows.push(pick(format!("{} · {}", provider.label(), t(L::Default)), Choice::Model(provider, None)));
                                if let Some(ProviderSetup::Ready { models, .. }) = self.setup.get(&(provider, m.root.target.clone())) {
                                    for model in models {
                                        rows.push(pick(format!("{} · {}", provider.label(), model.label), Choice::Model(provider, Some(model.id.clone()))).help(&model.description))
                                    }
                                }
                            }
                            rows.push(row(L::Setup, A::Check(m.root.target.clone())))
                        }
                        Selector::Effort => {
                            rows.push(row(L::Default, A::Pick(id, Choice::Effort(None))));
                            if let Some(ProviderSetup::Ready { models, .. }) = self.setup.get(&(m.provider, m.root.target.clone())) {
                                if let Some(model) = models.iter().find(|v| m.settings.model.as_ref().map_or(v.is_default, |s| *s == v.id)) {
                                    for effort in &model.efforts {
                                        rows.push(pick(effort.clone(), Choice::Effort(Some(effort.clone()))))
                                    }
                                }
                            }
                            rows.push(row(L::Setup, A::Check(m.root.target.clone())))
                        }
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
        let mut rows = vec![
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
            setting(L::Enter, if v.enter_sends { "Enter" } else { "Shift + Enter" }, Setting::Enter),
            setting(L::Motion, switch(v.reduce_motion), Setting::Motion),
            setting(L::TextSize, &format!("{:.0}%", v.text_scale * 100.), Setting::Size(1)),
            Item::new(t(L::Providers), A::Disabled),
        ];
        for provider in ProviderKind::ALL {
            rows.push(Item::new(provider.label(), A::Setting(Setting::Provider(provider))).value(switch(v.enabled(provider))))
        }
        rows.push(Item::new(t(L::Diagnostics), A::Disabled));
        for target in &self.targets {
            let status = match self.hosts.get(target) {
                Some(HostStatus::Ready(f)) => format!("{} · {} · {}", f.os, f.user, f.home),
                Some(HostStatus::Lost { reason }) => reason.clone(),
                Some(HostStatus::Connecting) => t(L::Connecting).into(),
                _ => t(L::Idle).into(),
            };
            rows.push(Item::new(format!("{} · {status}", l.target(target)), A::Disabled));
            rows.push(Item::new(t(L::Connect), A::Connect(target.clone())));
            rows.push(Item::new(t(L::Setup), A::Check(target.clone())));
            for provider in ProviderKind::ALL {
                let diagnostic = match self.setup.get(&(provider, target.clone())) {
                    Some(ProviderSetup::Ready { executable, version, .. }) => format!("{executable} {}", version.as_deref().unwrap_or_default()),
                    Some(ProviderSetup::SignedOut { executable, command }) => format!("{} · {command} · {executable}", t(L::SignedOut)),
                    Some(ProviderSetup::Missing { searched }) => format!("{} · {searched}", t(L::Install)),
                    Some(ProviderSetup::Foreign { found }) => format!("{} · {found}", t(L::Foreign)),
                    Some(ProviderSetup::Failed { reason }) => reason.clone(),
                    Some(ProviderSetup::Checking) => t(L::Checking).into(),
                    _ => t(L::NoData).into(),
                };
                rows.push(Item::new(format!("{} · {diagnostic}", provider.label()), A::Disabled))
            }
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
            rows.push(Item::new(format!("{} · {}", l.t(if agents { L::Agents } else { L::Background }), active.len()), A::Disabled));
            if !active.is_empty() {
                let runs = active.iter().map(|w| WorkerRun { id: w.id.clone(), run: w.run }).collect();
                let stop = c.status.connection.filter(|_| c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker) && active.iter().all(|w| w.can_stop));
                let action = stop.map_or(A::Disabled, |conn| A::Open(Panel::Confirm(id, conn, kind, runs)));
                rows.push(Item::new(l.t(if agents { L::StopAgents } else { L::StopTasks }), action).help(if stop.is_none() { l.t(L::Unsupported) } else { "" }))
            }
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
            let worker = |w: &Worker| {
                let mut item = Item::new(if w.title.is_empty() { w.id.as_str() } else { &w.title }, A::Stream(id, Some(w.id.clone()))).help(w.summary.as_deref().unwrap_or_default());
                item.indent = c.workers.depth(&w.id).min(8);
                item
            };
            rows.extend(active.into_iter().map(worker));
            if finished > 0 {
                let open = expanded == Some(kind);
                rows.push(Item::new(format!("{} {} · {finished}", if open { "⌄" } else { "›" }, l.t(L::Finished)), A::Open(Panel::Workers(id, (!open).then_some(kind)))));
                if open {
                    rows.extend(c.workers.finished(kind).map(worker))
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
        pop.entries = self.entries(&pop);
        pop.selected = pop.selected.min(pop.entries.len().saturating_sub(1));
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
        let header = if editable {
            54. * k
        } else if center || matches!(pop.kind, Panel::Quota | Panel::Workers(..) | Panel::Confirm(..) | Panel::Approval(..)) {
            42. * k
        } else {
            6. * k
        };
        let line = 30. * k;
        let rows_h = pop.entries.len() as f32 * line;
        let max = if pop.kind == Panel::Settings { self.size.h - 70. * k } else { (self.size.h - 160. * k).min(360. * k) + header + 6. * k };
        let h = (rows_h + header + 6. * k).min(max.max(header + line));
        let anchor = pop.anchor;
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
        if editable {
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
        pop.scroll = pop.scroll.clamp(0., (rows_h - viewport.h).max(0.));
        sf.clip(Some(viewport));
        let first = ui.gfx.dl.instances.len();
        for (i, item) in pop.entries.iter().enumerate().skip((pop.scroll / line) as usize).take((viewport.h / line).ceil() as usize + 1) {
            let rr = Rect::new(viewport.x, viewport.y + i as f32 * line - pop.scroll, viewport.w, line);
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
            let text = Rect::new(rr.x + indent, rr.y, rr.w - indent - 8. * k, rr.h);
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
                let heading = pop.kind == Panel::Settings && (item.name == l.t(L::Providers) || item.name == l.t(L::Diagnostics));
                ui.label(text, &item.name, if heading { Style::Strong } else { Style::Control }, if heading { p.text } else { color });
            }
            if let Some(n) = sf.put(rr, item.action.clone(), if enabled { Role::MenuItem } else { Role::Text }, &item.name) {
                n.selected = Some(i == pop.selected);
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
