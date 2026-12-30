use super::*;
use syntra_core::history::{Listing, PAGE};
use crate::effect::CliHistory;

#[derive(Default)]
pub(super) struct Discovered {
    request: Option<u64>,
    groups: Vec<CliHistory>,
}

impl Discovered {
    pub(super) fn remove(&mut self, meta: &SessionMeta) {
        let Some(source) = &meta.history.source else { return };
        for group in &mut self.groups {
            if group.provider == meta.provider && group.workspace.root.target == meta.root.target {
                group.listing.rows.retain(|row| row.source.session != source.session || !row.profiles().any(|id| id == source.profile));
            }
        }
        self.groups.retain(|group| !group.listing.rows.is_empty());
    }
}

#[derive(Default)]
pub(super) struct State {
    discovered: bool,
    source: Option<Target>,
    destinations: bool,
    projectless: bool,
    results: HashMap<usize, (Option<SessionId>, u32)>,
    request: Option<u64>,
    destination: Option<(ProjectId, WorkspaceId)>,
    provider: Option<ProviderKind>,
    listing: Listing,
    selected: HashSet<usize>,
    recovery: HashSet<usize>,
    existing: HashMap<usize, bool>,
    matches: Vec<usize>,
    remaining: VecDeque<usize>,
    current: Option<usize>,
    cancelled_item: Option<(u64, usize)>,
    errors: Vec<(String, String)>,
    added: usize,
    skipped: usize,
    warnings: u32,
    total: usize,
    cancelled: bool,
    page: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    Discovered(usize),
    Source(Target),
    Destinations,
    Projectless,
    Add,
    Destination(ProjectId, WorkspaceId),
    Provider(ProviderKind),
    Select(usize),
    Recover(usize),
    SelectAll,
    Clear,
    Page(usize),
    Import,
    Cancel,
}

impl State {
    fn cancel_batch(&mut self) {
        self.cancelled = true;
        self.cancelled_item = self.request.take().zip(self.current);
        self.selected.extend(self.current.take());
        self.selected.extend(self.remaining.drain(..));
    }

    fn target(&self) -> &Target {
        self.source.as_ref().unwrap_or(&Target::Local)
    }

    pub(super) fn blocks_restart(&self) -> bool {
        self.request.is_some() || self.current.is_some()
    }

    pub(super) fn filter(&mut self, popup: &Popup) {
        self.page = 0;
        let q = popup.editor.draft.text.trim().to_lowercase();
        self.matches = self
            .listing
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (q.is_empty()
                    || e.title.to_lowercase().contains(&q)
                    || e.source.directory.to_lowercase().contains(&q)
                    || e.date.as_ref().is_some_and(|s| s.contains(&q))
                    || e.source.session.as_str().contains(&q)
                    || e.lineage.agents.iter().any(|a| a.source.agent.as_ref().is_some_and(|s| s.to_lowercase().contains(&q))))
                .then_some(i)
            })
            .collect();
    }
}

impl App {
    pub(super) fn discover_history(&mut self) {
        if self.closing || !self.settings.discover_cli_history || self.popup.as_ref().is_some_and(|p| p.kind == Panel::Import) || self.importing.blocks_restart() {
            return;
        }
        let workspaces: Vec<_> = self.projects.iter().filter(|p| !p.archived).flat_map(|p| &p.workspaces).filter(|w| w.root.target.is_local() || matches!(self.hosts.get(&w.root.target), Some(HostStatus::Ready(_)))).cloned().collect();
        if workspaces.is_empty() {
            self.discovered = Default::default();
            return;
        }
        let request = self.discovered.request.unwrap_or_else(token);
        self.discovered.request = Some(request);
        self.effects.retain(|e| !matches!(e, Effect::DiscoverHistory { .. }));
        self.effects.push(Effect::DiscoverHistory { request, workspaces });
    }

    fn discovery_project(&self, group: &CliHistory) -> Option<ProjectId> {
        let target = &group.workspace.root.target;
        if !self.settings.discover_cli_history || !self.settings.enabled(group.provider) || !self.targets.contains(target) || !target.is_local() && !matches!(self.hosts.get(target), Some(HostStatus::Ready(_))) {
            return None;
        }
        self.projects.iter().find(|p| !p.archived && p.workspaces.contains(&group.workspace)).map(|p| p.id)
    }

    pub(super) fn discovered_history(&mut self, request: u64, mut groups: Vec<CliHistory>) {
        if self.discovered.request != Some(request) {
            return;
        }
        groups.retain(|g| !g.listing.rows.is_empty() && self.discovery_project(g).is_some());
        self.discovered = Discovered { request: None, groups };
    }

    pub(super) fn prune_discovered(&mut self) {
        let mut groups = std::mem::take(&mut self.discovered.groups);
        groups.retain(|group| self.discovery_project(group).is_some());
        self.discovered.groups = groups;
    }

    pub(super) fn discovery_label(&self) -> Option<String> {
        let n: usize = self.discovered.groups.iter().map(|g| g.listing.rows.len()).sum();
        if n == 0 || !self.settings.discover_cli_history {
            return None;
        }
        let l = self.lang();
        let forms: &[&str] = if l.0 { &["новый чат в CLI", "новых чата в CLI", "новых чатов в CLI"] } else { &["new CLI chat", "new CLI chats"] };
        Some(format!("{n} {}", forms[l.plural(n)]))
    }

    pub(super) fn open_discovered(&mut self, index: usize) {
        if self.importing.blocks_restart() {
            return;
        }
        let Some(group) = self.discovered.groups.get(index) else { return };
        let Some(project) = self.discovery_project(group) else { return };
        self.discovered.request = None;
        let request = token();
        self.importing = State { source: Some(group.workspace.root.target.clone()), destination: Some((project, group.workspace.id)), provider: Some(group.provider), request: Some(request), discovered: true, ..Default::default() };
        let listing = group.listing.clone();
        self.show(Panel::Import, Rect::default());
        self.import_listing(request, listing);
        self.refresh_choices();
    }

    pub(super) fn open_import(&mut self, project: Option<ProjectId>) {
        self.close_import();
        let wanted = project.or_else(|| self.current().and_then(|id| self.chats.get(&id).map(|c| c.meta.project)));
        let mut target = self.current().and_then(|id| self.chats.get(&id)).map(|c| c.meta.root.target.clone()).filter(|t| self.targets.contains(t)).unwrap_or(Target::Local);
        let destination = self.projects.iter().find(|p| !p.archived && Some(p.id) == wanted).and_then(|p| {
            let workspace = p.workspaces.iter().find(|w| w.root.target == target).or_else(|| project.and_then(|_| p.workspaces.first()))?;
            target = workspace.root.target.clone();
            Some((p.id, workspace.id))
        });
        self.importing = State { projectless: destination.is_none() && target.is_local(), source: Some(target), destination, ..Default::default() };
        self.show(Panel::Import, Rect::default());
    }

    pub(super) fn close_import(&mut self) {
        if let Some(request) = self.importing.request.take() {
            self.effects.push(Effect::CancelImport { request });
        }
        self.importing = State::default();
    }

    fn import_destination(&self) -> Option<(ProjectId, Workspace)> {
        let (project, workspace) = self.importing.destination?;
        let p = self.projects.iter().find(|p| p.id == project && !p.archived)?;
        Some((project, p.workspaces.iter().find(|w| w.id == workspace && &w.root.target == self.importing.target())?.clone()))
    }

    pub(super) fn import_folder_added(&mut self, project: ProjectId, workspace: WorkspaceId) {
        if self.importing.request.is_none() && self.projects.iter().any(|p| p.id == project && !p.archived && p.workspaces.iter().any(|w| w.id == workspace && &w.root.target == self.importing.target())) {
            self.importing.destination = Some((project, workspace));
            self.importing.projectless = false;
            self.importing.destinations = false;
        }
        self.refresh_choices();
    }

    pub(super) fn choose_import(&mut self, choice: Choice) {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Import && p.entries.iter().any(|e| e.action == Action::Import(choice.clone()))) {
            return;
        }
        if self.importing.request.is_some() && choice != Choice::Cancel {
            return;
        }
        match choice {
            Choice::Discovered(i) => return self.open_discovered(i),
            Choice::Source(target) => {
                if self.targets.contains(&target) && self.importing.target() != &target {
                    self.importing = State { projectless: target.is_local(), source: Some(target), ..Default::default() };
                }
            }
            Choice::Destinations => self.importing.destinations = !self.importing.destinations,
            Choice::Projectless if self.importing.target().is_local() => {
                self.importing.projectless = true;
                self.importing.destination = None;
                self.importing.destinations = false;
            }
            Choice::Projectless | Choice::Add => return,
            Choice::Destination(id, work) => {
                self.import_folder_added(id, work);
                return;
            }
            Choice::Provider(provider) => {
                let target = self.importing.target().clone();
                if !provider.has_local_history() || !self.settings.enabled(provider) || !self.targets.contains(&target) {
                    return;
                }
                let request = token();
                self.importing = State { source: Some(target.clone()), projectless: self.importing.projectless, destination: self.importing.destination, provider: Some(provider), request: Some(request), ..Default::default() };
                self.effects.push(Effect::BrowseImport { request, provider, target });
            }
            Choice::Select(i) => {
                if !self.importing.selected.remove(&i) {
                    self.importing.selected.insert(i);
                } else {
                    self.importing.recovery.remove(&i);
                }
            }
            Choice::Recover(i) => {
                if !self.importing.recovery.remove(&i) {
                    self.importing.recovery.insert(i);
                    self.importing.selected.insert(i);
                }
            }
            Choice::SelectAll => {
                self.importing.selected.extend(&self.importing.matches);
            }
            Choice::Clear => {
                self.importing.selected.clear();
                self.importing.recovery.clear();
            }
            Choice::Page(n) => self.importing.page = n,
            Choice::Import => {
                if !self.importing.projectless && self.import_destination().is_none() {
                    return;
                }
                let s = &mut self.importing;
                s.remaining = s.selected.drain().collect();
                s.remaining.make_contiguous().sort_unstable();
                s.total = s.remaining.len();
                s.cancelled = false;
                s.added = 0;
                s.skipped = 0;
                s.errors.clear();
                s.warnings = 0;
                self.next_import();
            }
            Choice::Cancel => {
                let s = &mut self.importing;
                if let Some(request) = s.request {
                    self.effects.push(Effect::CancelImport { request });
                }
                s.cancel_batch();
            }
        }
        self.refresh_choices();
    }

    fn next_import(&mut self) {
        self.importing.current = None;
        self.importing.request = None;
        if self.importing.remaining.is_empty() {
            return;
        }
        let destination = if self.importing.projectless && self.importing.target().is_local() {
            let id = WorkspaceId::fresh();
            Some((ProjectId(id.0), Workspace { id, root: TargetPath { target: Target::Local, path: "".into() } }))
        } else {
            self.import_destination()
        };
        let Some((project, workspace)) = destination else {
            self.importing.cancel_batch();
            return;
        };
        let s = &mut self.importing;
        if let Some(index) = s.remaining.pop_front() {
            s.current = Some(index);
            let Some(mut entry) = s.listing.rows.get(index).filter(|e| self.settings.enabled(e.provider) && Some(e.provider) == s.provider && &e.file.target == s.target()).cloned() else {
                s.cancel_batch();
                return;
            };
            if s.recovery.contains(&index) {
                Arc::make_mut(&mut entry).lineage.recovered = true;
            }
            let request = token();
            s.request = Some(request);
            self.effects.push(Effect::ImportOne { request, entry, project, workspace });
        }
    }

    pub(super) fn import_listing(&mut self, request: u64, mut listing: Listing) {
        let l = self.lang();
        let s = &mut self.importing;
        if s.request == Some(request) {
            listing.rows.retain(|row| Some(row.provider) == s.provider && &row.file.target == s.target());
            let mut known = HashMap::new();
            for meta in self.chats.values().map(|c| &c.meta).filter(|m| Some(m.provider) == s.provider && &m.root.target == s.target()) {
                if let Some(source) = &meta.history.source {
                    let recovered = meta.history.import_stamp.as_ref().is_some_and(|stamp| stamp.recovered);
                    *known.entry((source.profile, &source.session)).or_insert(false) |= recovered;
                }
            }
            for (index, row) in listing.rows.iter_mut().enumerate() {
                if let Some(recovered) = row.profiles().filter_map(|id| known.get(&(id, &row.source.session))).copied().max() {
                    s.existing.insert(index, recovered);
                }
                if row.at_ms != 0 {
                    let local = row.at_ms.saturating_add(self.utc_offset_ms);
                    let mut date = String::new();
                    l.date(local, true, &mut date);
                    date.push(' ');
                    date.push_str(&l.clock(local, local));
                    Arc::make_mut(row).date = Some(date);
                }
            }
            s.listing = listing;
            if let Some(popup) = &self.popup {
                s.filter(popup);
            }
            s.request = None;
        }
    }

    pub(super) fn imported(&mut self, request: u64, id: Option<SessionId>, warnings: u32) {
        let s = &mut self.importing;
        if let Some((_, index)) = s.cancelled_item.filter(|(cancelled, _)| *cancelled == request && id.is_some()) {
            s.cancelled_item = None;
            s.results.insert(index, (id, warnings));
            s.recovery.remove(&index);
            if s.cancelled {
                s.selected.remove(&index);
                s.added += 1;
                s.warnings += warnings;
            }
            return;
        }
        if s.request == Some(request) {
            s.added += usize::from(id.is_some());
            s.skipped += usize::from(id.is_none());
            if let Some(i) = s.current {
                if s.recovery.remove(&i) && id.is_some() {
                    s.existing.insert(i, true);
                }
                if id.is_some() || !s.results.contains_key(&i) {
                    s.results.insert(i, (id, warnings));
                }
            }
            s.warnings += warnings;
            self.next_import();
        }
    }

    pub(super) fn import_failed(&mut self, request: u64, message: String) {
        let s = &mut self.importing;
        if s.request == Some(request) {
            let title = s.current.and_then(|i| s.listing.rows.get(i)).map_or_else(String::new, |row| row.title.clone());
            if let Some(i) = s.current {
                s.selected.insert(i);
            }
            s.errors.push((title, message));
            self.next_import();
        }
    }

    pub(super) fn import_rows(&self) -> Vec<Item> {
        let s = &self.importing;
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let row = |name, choice| Item::new(name, Action::Import(choice));
        let target = s.target();
        let mut rows = vec![Item::new(say("1   Source · Environment and CLI history", "1   Источник · Среда и история CLI"), Action::Disabled).decor(Decor::Heading)];
        if s.request.is_some() {
            rows.push(Item::new(l.target(target), Action::Disabled).value(s.provider.map_or("", |p| p.label())));
            let label = if let Some(i) = s.current {
                let title = &s.listing.rows[i].title;
                format!("{} / {}   ·   {title}", s.total - s.remaining.len(), s.total)
            } else if matches!(self.hosts.get(target), Some(HostStatus::Connecting)) {
                say("Connecting to the environment…", "Подключение к среде…").to_owned()
            } else {
                say("Reading conversation previews…", "Чтение списка чатов…").to_owned()
            };
            rows.push(Item::new(label, Action::Disabled));
            rows.push(row(l.t(L::Cancel), Choice::Cancel));
            return rows;
        }
        if s.discovered && self.discovered.groups.len() > 1 {
            if let Some(label) = self.discovery_label() {
                rows.push(Item::new(label, Action::Disabled).decor(Decor::Heading));
            }
            for (index, group) in self.discovered.groups.iter().enumerate() {
                let Some(project) = self.discovery_project(group) else { continue };
                let mut item = Item::new(group.workspace.root.path.as_ref(), Action::Import(Choice::Discovered(index))).value(&format!("{} · {}", group.provider.label(), group.listing.rows.len())).tip(group.workspace.root.path.as_ref());
                item.checked = Some(s.destination == Some((project, group.workspace.id)) && s.provider == Some(group.provider));
                rows.push(item);
            }
        }
        for t in self.targets.iter().chain(std::iter::once(target).filter(|t| !self.targets.contains(t))) {
            let mut item = Item::new(l.target(t), Action::Import(Choice::Source(t.clone())));
            item.checked = Some(target == t);
            if !t.is_local() {
                item = item.value(match self.hosts.get(t) {
                    Some(HostStatus::Ready(_)) => say("Connected", "Подключено"),
                    Some(HostStatus::Connecting) => say("Connecting…", "Подключение…"),
                    _ => say("Not connected", "Нет подключения"),
                });
            }
            rows.push(item);
        }
        let offline = !target.is_local() && !matches!(self.hosts.get(target), Some(HostStatus::Ready(_)));
        if offline {
            rows.push(
                Item::new(say("Connect to WSL", "Подключиться к WSL"), if self.targets.contains(target) && !matches!(self.hosts.get(target), Some(HostStatus::Connecting)) { Action::Connect(target.clone()) } else { Action::Disabled }).value(l.target(target).as_str()),
            );
        }
        for provider in self.settings.enabled_providers().filter(|p| p.has_local_history()) {
            let selected = s.provider == Some(provider);
            let label = if offline {
                say("Connect and browse", "Подключиться и открыть")
            } else if selected && (!s.errors.is_empty() || s.cancelled) {
                say("Retry scan", "Повторить поиск")
            } else if selected {
                l.t(L::Refresh)
            } else if provider.is_acp() {
                say("Browse local messages", "Открыть текст сообщений")
            } else {
                say("Browse CLI history", "Открыть историю CLI")
            };
            let mut item = Item::new(provider.label(), if self.targets.contains(target) { Action::Import(Choice::Provider(provider)) } else { Action::Disabled }).value(label);
            item.checked = Some(selected);
            rows.push(item);
        }
        if s.provider.is_some_and(ProviderKind::is_acp) {
            rows.push(Item::new(say("Only saved user and assistant text. Tools and attachments are omitted.", "Только сохранённый текст диалога. Без инструментов и вложений."), Action::Disabled).decor(Decor::Footnote));
        } else if s.provider.is_none() {
            rows.push(Item::new(say("Cloud chats without local CLI files are unavailable.", "Без файлов истории CLI чаты из облака недоступны."), Action::Disabled).decor(Decor::Footnote));
        }
        if s.cancelled || s.total > 0 {
            let state = if s.cancelled { say("Cancelled", "Отменено") } else { say("Complete", "Готово") };
            rows.push(
                Item::new(
                    format!("{state}  ·  {} {}  ·  {} {}  ·  {} {}  ·  {} {}", s.added, say("imported", "добавлено"), s.skipped, say("duplicates", "дублей"), s.errors.len(), say("failed", "ошибок"), s.warnings, say("warnings", "предупреждений")),
                    Action::Disabled,
                )
                .decor(Decor::Heading),
            );
        }
        for (title, error) in s.errors.iter().take(32) {
            rows.push(Item::new(l.pick(error).as_ref(), Action::Disabled).value(title));
        }
        let destination = self.import_destination();
        let standalone = s.projectless && target.is_local();
        if s.provider.is_some_and(|p| self.settings.enabled(p)) && (!s.cancelled || !s.listing.rows.is_empty()) {
            if s.listing.unreadable > 0 || s.listing.truncated {
                rows.push(Item::new(format!("{} {} · {}", say("Unreadable", "Не прочитано"), s.listing.unreadable, if s.listing.truncated { say("Listing limit reached", "Достигнут лимит списка") } else { "" }), Action::Disabled));
            }
            let filtered = &s.matches;
            let page = s.page.min(filtered.len().saturating_sub(1) / PAGE);
            rows.push(Item::new(format!("2   {} · {} / {}   ·   {} {}", say("Conversations", "Чаты"), filtered.len(), s.listing.rows.len(), say("Selected", "Выбрано"), s.selected.len()), Action::Disabled).decor(Decor::Heading));
            if filtered.is_empty() {
                if s.errors.is_empty() {
                    rows.push(Item::new(if s.listing.rows.is_empty() { say("No local CLI history in this environment", "В этой среде нет локальной истории CLI") } else { say("No matching conversations", "Подходящих чатов нет") }, Action::Disabled));
                }
            } else {
                rows.push(row(say("Select filtered", "Выбрать найденные"), Choice::SelectAll).value(&format!("{} · {}", say("All pages", "Все страницы"), filtered.len())));
                for &i in filtered.iter().skip(page * PAGE).take(PAGE) {
                    let e = &s.listing.rows[i];
                    let count = if !e.lineage.segments.is_empty() {
                        format!("{} {}", e.lineage.segments.len() + 1, say("files", "файл."))
                    } else if let Some(n) = e.count {
                        format!("{n} {}", if n == 1 { say("message", "сообщ.") } else { say("messages", "сообщ.") })
                    } else {
                        format!("{} {}", e.size.div_ceil(1024), say("KiB", "КиБ"))
                    };
                    let mut label = format!("{}  ·  {count}{}", e.date.as_deref().unwrap_or("—"), if e.damaged { "  ⚠" } else { "" });
                    if let Some((id, warnings)) = s.results.get(&i) {
                        label.push_str(if id.is_some() { say(" · Imported", " · Добавлено") } else { say(" · Duplicate", " · Дубль") });
                        if *warnings > 0 {
                            label.push_str(&format!(" ⚠ {warnings}"));
                        }
                    } else if s.existing.contains_key(&i) {
                        label.push_str(say(" · Imported", " · Добавлено"));
                    }
                    let mut item = Item::new(l.pick(&e.title).as_ref(), Action::Import(Choice::Select(i))).value(&label).tip(e.file.path.as_ref());
                    item.checked = Some(s.selected.contains(&i));
                    rows.push(item);
                    let key = e.source.session.as_str();
                    let id = &key[key.ceil_char_boundary(key.len().saturating_sub(8))..];
                    let mut source = format!("#{id}");
                    if let Some(parent) = &e.lineage.forked_from {
                        let parent = parent.as_str();
                        source.push_str(&format!("  ·  {} #{}", say("Fork of", "Ветка от"), &parent[parent.ceil_char_boundary(parent.len().saturating_sub(8))..]));
                    }
                    if !e.lineage.agents.is_empty() {
                        source.push_str(&format!("  ·  {} {}", say("Agents", "Агенты"), e.lineage.agents.len()));
                    } else if let Some(parent) = &e.lineage.parent {
                        source.push_str(&format!("  ·  {} {}", say("Agent of", "Агент чата"), parent.as_str()));
                    }
                    if !e.source.directory.is_empty() {
                        source.push_str(&format!("  ·  {}", e.source.directory));
                    }
                    if let Some((Some(id), _)) = s.results.get(&i).filter(|(id, _)| id.is_some_and(|id| self.chats.contains_key(&id))) {
                        rows.push(Item::new(say("Open imported chat", "Открыть импортированный чат"), Action::Reveal(*id, None)).value(&source));
                    } else {
                        rows.push(Item::new(source, Action::Disabled).decor(Decor::Footnote));
                    }
                    if s.existing.get(&i) == Some(&false) && (s.selected.contains(&i) || s.results.get(&i).is_some_and(|(id, _)| id.is_none())) {
                        let mut recover = row(say("Recover a separate copy", "Восстановить отдельную копию"), Choice::Recover(i));
                        recover.checked = Some(s.recovery.contains(&i));
                        rows.push(recover);
                        rows.push(Item::new(say("Keeps local edits. Only content still in the CLI files can be recovered.", "Правки сохранятся. Восстановить можно только то, что осталось в файлах CLI."), Action::Disabled).decor(Decor::Footnote));
                    }
                }
                if page > 0 {
                    rows.push(row(say("Previous page", "Предыдущая страница"), Choice::Page(page - 1)).value(&format!("{} / {}", page + 1, filtered.len().div_ceil(PAGE))));
                }
                if filtered.len() > (page + 1) * PAGE {
                    rows.push(row(say("Next page", "Следующая страница"), Choice::Page(page + 1)).value(&format!("{} / {}", page + 1, filtered.len().div_ceil(PAGE))));
                }
            }
            if !s.selected.is_empty() {
                rows.push(row(say("Clear selection", "Снять выделение"), Choice::Clear).value(&format!("{} · {}", say("All pages", "Все страницы"), s.selected.len())));
            }
        }
        let name = if standalone {
            l.t(L::Projectless).to_string()
        } else if let Some((id, _)) = &destination {
            self.projects.iter().find(|p| p.id == *id).map_or_else(String::new, |p| self.project_label(p))
        } else {
            say("Choose a folder in this environment", "Выберите папку в этой среде").into()
        };
        if s.provider.is_some() {
            rows.push(Item::new(say("3   Save local copies", "3   Сохранить локальные копии"), Action::Disabled).decor(Decor::Heading));
        }
        let mut dest = row(say("Destination", "Куда импортировать"), Choice::Destinations).value(&name);
        if let Some((_, w)) = &destination {
            dest = dest.help(w.root.path.as_ref());
        }
        rows.push(dest);
        if s.destinations || (!standalone && destination.is_none()) || self.projects.is_empty() {
            if target.is_local() {
                let mut item = row(l.t(L::Projectless), Choice::Projectless);
                item.checked = Some(standalone);
                rows.push(item);
            } else {
                rows.push(Item::new(say("WSL imports require a project folder for the same Linux user.", "Для импорта из WSL нужна папка проекта того же пользователя Linux."), Action::Disabled).decor(Decor::Footnote));
            }
            rows.push(row(say("Add project folder", "Добавить папку проекта"), Choice::Add));
            for p in self.projects.iter().filter(|p| !p.archived) {
                for w in p.workspaces.iter().filter(|w| &w.root.target == target) {
                    let mut item = Item::new(self.project_label(p), Action::Import(Choice::Destination(p.id, w.id))).value(w.root.path.as_ref()).help(w.root.path.as_ref());
                    item.checked = Some(s.destination == Some((p.id, w.id)));
                    rows.push(item);
                }
            }
        }
        if s.provider.is_some_and(|p| self.settings.enabled(p)) && !s.listing.rows.is_empty() {
            let blocked = s.selected.is_empty() || (!standalone && destination.is_none()) || !self.targets.contains(target);
            rows.push(Item::new(say("Read-only copies. Use Local copy to add context before starting a new thread.", "Копии для чтения. В «Локальной копии» можно выбрать контекст для новой беседы."), Action::Disabled).decor(Decor::Footnote));
            rows.push(Item::new(say("Import selected", "Импортировать выбранные"), if blocked { Action::Disabled } else { Action::Import(Choice::Import) }).value(&s.selected.len().to_string()));
        }
        rows.push(Item::new(l.t(L::Close), Action::Dismiss));
        rows
    }
}
