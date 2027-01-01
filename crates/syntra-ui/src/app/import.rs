use super::*;
use preferences::Page;
use syntra_core::history::{Listing, PAGE};
use crate::effect::CliHistory;
use Action as A;
mod draw;

#[derive(Default)]
pub(super) struct Discovered {
    request: Option<u64>,
    groups: Vec<CliHistory>,
    cut: Vec<(ProviderKind, Target)>,
    opened: HashSet<(ProviderKind, Target)>,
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

struct Input {
    id: u64,
    editor: Editor,
}
impl Default for Input {
    fn default() -> Self {
        Self { id: token(), editor: Editor::from_draft(Draft::default()) }
    }
}
impl Input {
    fn text(&self) -> &str {
        self.editor.draft.text.trim()
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Destination {
    #[default]
    Automatic,
    None,
    Folder(ProjectId, WorkspaceId),
    Ambiguous,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Menu {
    Source,
    Provider,
    Sort,
    Destination(Option<usize>),
    Breakdown,
    Results,
    Discovered,
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) enum Choice {
    Menu(Menu),
    Discovered(usize),
    Close,
    Source(Target),
    Provider(ProviderKind),
    Refresh,
    RetryListing,
    AdjacentPage(usize),
    Details,
    Sort(bool),
    Select(u64, usize),
    Expand(usize),
    Recover(u64, usize),
    SelectPage,
    SelectAll,
    Clear,
    ClearSearch,
    Page(usize),
    Set(Option<usize>, Destination),
    Import,
    Retry,
    Cancel,
    Open(SessionId),
}
#[derive(Default)]
pub(super) struct State {
    discovered: Option<(ProviderKind, WorkspaceId)>,
    source: Option<Target>,
    provider: Option<ProviderKind>,
    request: Option<u64>,
    since: Option<Instant>,
    anchor: Option<Rect>,
    listing: Listing,
    listed: u64,
    selected: HashSet<usize>,
    recovery: HashSet<usize>,
    existing: HashMap<usize, bool>,
    results: HashMap<usize, (Option<SessionId>, u32)>,
    matches: Vec<usize>,
    remaining: VecDeque<usize>,
    current: Option<usize>,
    cancelled_item: Option<(u64, usize)>,
    errors: HashMap<usize, String>,
    failed: Option<String>,
    added: Vec<SessionId>,
    skipped: usize,
    warnings: u32,
    total: usize,
    cancelled: bool,
    page: usize,
    scroll: f32,
    reveal: Option<usize>,
    expanded: Option<usize>,
    details: bool,
    oldest: bool,
    search: Input,
    jump: Input,
    filter: Input,
    focus: Option<Action>,
    pub(super) order: Vec<Action>,
    menu: Option<Menu>,
    cursor: usize,
    offset: usize,
    batch: Destination,
    manual: HashMap<usize, Destination>,
    frozen: HashMap<usize, Destination>,
    resolved: Vec<Destination>,
    duplicates: HashSet<usize>,
    hidden: usize,
}

fn normalized(target: &Target, path: &str) -> String {
    let win = cfg!(windows) && target.is_local();
    let mut value = if win { path.replace('\\', "/").to_lowercase() } else { path.to_owned() };
    let root = if win && value.as_bytes().get(1) == Some(&b':') { 3 } else { 1 };
    if win && value.len() <= 2 && value.ends_with(':') {
        return String::new();
    }
    while value.len() > root && value.ends_with('/') {
        value.pop();
    }
    value
}

impl State {
    fn target(&self) -> &Target {
        self.source.as_ref().unwrap_or(&Target::Local)
    }
    pub(super) fn blocks_restart(&self) -> bool {
        self.request.is_some()
    }
    pub(super) fn owns(&self, id: u64) -> bool {
        [self.search.id, self.jump.id, self.filter.id].contains(&id)
    }
    pub(super) fn field(&self) -> Option<Field> {
        if let Some(A::Field(f)) = self.focus {
            Some(f)
        } else {
            None
        }
    }
    pub(super) fn editor(&mut self, id: u64) -> &mut Editor {
        if self.jump.id == id {
            &mut self.jump.editor
        } else if self.filter.id == id {
            &mut self.filter.editor
        } else {
            &mut self.search.editor
        }
    }
    pub(super) fn input(&self, id: u64) -> &Editor {
        if self.jump.id == id {
            &self.jump.editor
        } else if self.filter.id == id {
            &self.filter.editor
        } else {
            &self.search.editor
        }
    }
    pub(super) fn focus_control(&mut self, action: Action) {
        self.focus = Some(action);
    }
    pub(super) fn focus_field(&mut self, id: u64) {
        if self.filter.id != id {
            self.menu = None;
        }
        self.focus = self.owns(id).then_some(A::Field(Field::Dialog(id)));
    }
    fn last(&self) -> usize {
        self.matches.len().saturating_sub(1) / PAGE
    }
    fn visible(&self) -> &[usize] {
        let at = (self.page.min(self.last()) * PAGE).min(self.matches.len());
        &self.matches[at..(at + PAGE).min(self.matches.len())]
    }
    fn position(&mut self, n: usize) {
        self.page = n.min(self.last());
        self.scroll = 0.;
        self.reveal = None;
        self.jump = Input::default();
    }
    fn hidden(&mut self) {
        self.frozen.retain(|i, _| self.selected.contains(i));
        for &i in &self.selected {
            if let Some(&d) = self.resolved.get(i).filter(|d| **d != Destination::Ambiguous) {
                self.frozen.entry(i).or_insert(d);
            }
        }
        self.hidden = self.selected.len().saturating_sub(self.matches.iter().filter(|i| self.selected.contains(i)).count());
    }
    fn resolve(&mut self, projects: &[Project]) {
        let mut by_path = HashMap::new();
        let target = self.target().clone();
        for p in projects.iter().filter(|p| !p.archived) {
            for w in p.workspaces.iter().filter(|w| w.root.target == target && !w.root.path.is_empty()) {
                let path = normalized(&target, &w.root.path);
                if path.is_empty() {
                    continue;
                }
                let value = by_path.entry(path).or_insert(Some((p.id, w.id)));
                if value.is_some_and(|(id, _)| id != p.id) {
                    *value = None;
                }
            }
        }
        let query = self.search.text().to_lowercase();
        let names = projects.iter().filter(|p| !p.archived && !query.is_empty() && p.name.to_lowercase().contains(&query)).map(|p| p.id).collect::<HashSet<_>>();
        self.matches.clear();
        self.resolved.clear();
        for (i, e) in self.listing.rows.iter().enumerate() {
            let dest = match by_path.get(&normalized(&target, &e.source.directory)) {
                Some(Some((p, w))) => Destination::Folder(*p, *w),
                Some(None) => Destination::Ambiguous,
                None => Destination::None,
            };
            self.resolved.push(dest);
            if query.is_empty()
                || e.title.to_lowercase().contains(&query)
                || e.source.directory.to_lowercase().contains(&query)
                || e.date.as_ref().is_some_and(|s| s.to_lowercase().contains(&query))
                || e.source.session.as_str().contains(&query)
                || e.lineage.agents.iter().any(|a| a.source.agent.as_ref().is_some_and(|s| s.to_lowercase().contains(&query)))
                || matches!(dest,Destination::Folder(id,_) if names.contains(&id))
            {
                self.matches.push(i);
            }
        }
        self.matches.sort_by_key(|i| {
            let at = self.listing.rows[*i].last_activity_ms;
            (at == 0, if self.oldest { at } else { at.saturating_neg() })
        });
        self.page = self.page.min(self.last());
        self.hidden();
    }
    fn destination(&self, i: usize) -> Destination {
        match self.manual.get(&i).copied().unwrap_or(self.batch) {
            Destination::Automatic => self.frozen.get(&i).or_else(|| self.resolved.get(i)).copied().unwrap_or(Destination::None),
            d => d,
        }
    }
    fn valid(&self, d: Destination, projects: &[Project]) -> bool {
        match d {
            Destination::Folder(id, w) => projects.iter().any(|p| p.id == id && !p.archived && p.workspaces.iter().any(|ws| ws.id == w && &ws.root.target == self.target() && !ws.root.path.is_empty())),
            Destination::Ambiguous => false,
            Destination::Automatic | Destination::None => true,
        }
    }
    fn reset_batch(&mut self) {
        self.frozen.clear();
        self.manual.clear();
        self.batch = Destination::Automatic;
    }
    fn clear_report(&mut self) {
        self.added.clear();
        self.skipped = 0;
        self.total = 0;
        self.warnings = 0;
        self.errors.clear();
        self.cancelled = false;
    }
}

impl App {
    pub(super) fn discover_history(&mut self) {
        if self.closing || !self.settings.discover_cli_history || self.import_active() || self.importing.blocks_restart() {
            return;
        }
        let workspaces: Vec<_> = self.projects.iter().filter(|p| !p.archived).flat_map(|p| &p.workspaces).filter(|w| w.root.target.is_local() || matches!(self.hosts.get(&w.root.target), Some(HostStatus::Ready(_)))).cloned().collect();
        if workspaces.is_empty() {
            self.discovered = Discovered { opened: std::mem::take(&mut self.discovered.opened), ..Default::default() };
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

    pub(super) fn discovered_history(&mut self, request: u64, mut groups: Vec<CliHistory>, mut cut: Vec<(ProviderKind, Target)>) {
        if self.discovered.request != Some(request) {
            return;
        }
        groups.retain(|g| !g.listing.rows.is_empty() && self.discovery_project(g).is_some());
        let opened = std::mem::take(&mut self.discovered.opened);
        cut.retain(|(provider, target)| self.settings.discover_cli_history && self.settings.enabled(*provider) && self.targets.contains(target) && !opened.contains(&(*provider, target.clone())));
        self.discovered = Discovered { request: None, groups, cut, opened };
    }

    pub(super) fn prune_discovered(&mut self) {
        let mut groups = std::mem::take(&mut self.discovered.groups);
        groups.retain(|group| self.discovery_project(group).is_some());
        self.discovered.groups = groups;
    }

    pub(super) fn discovery_label(&self) -> Option<String> {
        let n: usize = self.discovered.groups.iter().map(|g| g.listing.rows.len()).sum();
        let l = self.lang();
        let cut = !self.discovered.cut.is_empty();
        if !self.settings.discover_cli_history || n == 0 && !cut {
            return None;
        }
        if n == 0 {
            return Some(if l.0 { "История CLI проверена не полностью" } else { "CLI history only partly checked" }.to_owned());
        }
        let forms: &[&str] = if l.0 { &["новый чат в CLI", "новых чата в CLI", "новых чатов в CLI"] } else { &["new CLI chat", "new CLI chats"] };
        Some(format!("{n}{} {}", if cut { "+" } else { "" }, forms[l.plural(n)]))
    }

    fn other_discovered(&self) -> bool {
        self.importing.discovered.is_some_and(|opened| self.discovered.groups.iter().any(|g| (g.provider, g.workspace.id) != opened))
    }

    pub(super) fn open_discovered(&mut self, index: usize) {
        if self.importing.blocks_restart() {
            return;
        }
        if self.discovered.groups.is_empty() {
            let Some((provider, target)) = self.discovered.cut.pop() else { return };
            self.discovered.opened.insert((provider, target.clone()));
            self.open_import(None);
            self.load_source(target, Some(provider), false);
            return;
        }
        let Some(group) = self.discovered.groups.get(index) else { return };
        let Some(project) = self.discovery_project(group) else { return };
        self.discovered.request = None;
        let request = token();
        let root = &group.workspace.root;
        let path = normalized(&root.target, &root.path);
        let owners = self.projects.iter().filter(|p| !p.archived && p.workspaces.iter().any(|w| w.root.target == root.target && normalized(&root.target, &w.root.path) == path)).count();
        let batch = if owners == 1 { Destination::Folder(project, group.workspace.id) } else { Destination::Ambiguous };
        self.importing = State { source: Some(root.target.clone()), batch, provider: Some(group.provider), request: Some(request), discovered: Some((group.provider, group.workspace.id)), ..Default::default() };
        let listing = group.listing.clone();
        self.import_listing(request, listing);
        self.open_import(None);
    }

    pub(super) fn import_active(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings && p.editor.draft.text.trim().is_empty()) && self.preferences.page == Page::Import && self.preferences.menu.is_none()
    }
    pub(super) fn open_import(&mut self, _project: Option<ProjectId>) {
        if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            self.category(Page::Import);
        } else {
            self.start_category(Page::Import);
        }
    }
    pub(super) fn enter_import(&mut self) {
        self.importing.menu = None;
        if !self.import_active() || self.importing.current.is_some() {
            return;
        }
        if self.importing.source.is_none() || self.importing.provider.is_none_or(|p| !self.settings.enabled(p)) {
            let provider = self.settings.last_import_provider.filter(|p| self.settings.enabled(*p) && p.has_local_history()).or_else(|| self.settings.enabled_providers().find(|p| p.has_local_history()));
            self.load_source(Target::Local, provider, false);
        }
    }
    fn load_source(&mut self, target: Target, provider: Option<ProviderKind>, refresh: bool) {
        if let Some(request) = self.importing.request.take() {
            self.effects.push(Effect::CancelImport { request });
        }
        if !refresh || self.importing.discovered.is_some() {
            self.importing = State { source: Some(target.clone()), provider, ..Default::default() };
        }
        let s = &mut self.importing;
        s.focus_field(s.search.id);
        s.details = false;
        s.failed = None;
        s.cancelled_item = None;
        let Some(provider) = provider else { return };
        if !self.targets.contains(&target) || !self.settings.enabled(provider) || !provider.has_local_history() {
            return;
        }
        let request = token();
        s.since = Some(Instant::now());
        s.request = Some(request);
        self.effects.push(Effect::BrowseImport { request, provider, target });
        if self.settings.last_import_provider != Some(provider) {
            self.settings.last_import_provider = Some(provider);
            self.save_settings();
        }
    }
    pub(super) fn import_edited(&mut self, id: u64) {
        let s = &mut self.importing;
        if id == s.search.id {
            s.resolve(&self.projects);
            s.position(0);
        }
        if id == s.filter.id {
            s.cursor = 0;
            s.offset = 0;
        }
    }
    pub(super) fn import_wheel(&mut self, by: f32) -> bool {
        if !self.import_active() {
            return false;
        }
        let s = &mut self.importing;
        if s.menu.is_some() {
            s.cursor = s.cursor.saturating_add_signed(by.signum() as isize);
        } else {
            s.scroll = (s.scroll + by).max(0.);
            s.reveal = None;
        }
        true
    }
    pub(super) fn choose_import(&mut self, choice: Choice) {
        if !self.import_active() {
            return;
        }
        let s = &mut self.importing;
        let running = s.current.is_some();
        if running && !matches!(choice, Choice::Cancel | Choice::Expand(_) | Choice::Page(_) | Choice::AdjacentPage(_) | Choice::Close) {
            return;
        }
        let field = match choice {
            Choice::SelectAll | Choice::SelectPage => Some(s.search.id),
            Choice::Set(..) if s.menu.is_some() => Some(s.filter.id),
            _ => None,
        };
        if field.is_some_and(|id| self.refuse_paste_commit(PasteTarget::Dialog(id))) {
            return;
        }
        let s = &mut self.importing;
        self.preferences.query = false;
        let previous = s.menu.take();
        if !matches!(choice, Choice::Close) {
            s.focus = Some(A::Import(previous.map_or_else(|| choice.clone(), Choice::Menu)));
        }
        match choice {
            Choice::Discovered(i) => return self.open_discovered(i),
            Choice::Menu(menu) => {
                if previous != Some(menu) {
                    s.menu = Some(menu);
                    s.cursor = 0;
                    s.offset = 0;
                    if matches!(menu, Menu::Destination(_)) {
                        s.filter = Input::default();
                        s.focus_field(s.filter.id);
                    }
                }
            }
            Choice::Close => {
                s.focus = previous.map(|m| A::Import(Choice::Menu(m)));
            }
            Choice::Source(target) if self.targets.contains(&target) && s.target() != &target => {
                let p = s.provider;
                self.load_source(target, p, false);
                return;
            }
            Choice::Provider(p) if self.settings.enabled(p) && p.has_local_history() => {
                let target = s.target().clone();
                let refresh = Some(p) == s.provider;
                self.load_source(target, Some(p), refresh);
                return;
            }
            Choice::Source(_) | Choice::Provider(_) => return,
            Choice::Refresh | Choice::RetryListing => {
                let t = s.target().clone();
                let p = s.provider;
                self.load_source(t, p, true);
                return;
            }
            Choice::Details => s.details = !s.details,
            Choice::ClearSearch => {
                s.search = Input::default();
                s.focus_field(s.search.id);
                s.resolve(&self.projects);
                s.position(0);
            }
            Choice::Sort(old) => {
                s.oldest = old;
                s.resolve(&self.projects);
                s.position(0);
            }
            Choice::Page(n) | Choice::AdjacentPage(n) => s.position(n),
            Choice::Open(id) if s.added.contains(&id) || s.results.values().any(|(x, _)| *x == Some(id)) => {
                self.popup = None;
                self.reveal(id, None);
                return;
            }
            Choice::Open(_) => return,
            Choice::Expand(i) => {
                s.expanded = (s.expanded != Some(i)).then_some(i);
                s.reveal = Some(i);
            }
            Choice::Cancel => {
                if let Some(request) = s.request.take() {
                    self.effects.push(Effect::CancelImport { request });
                    s.cancelled_item = s.current.take().map(|i| (request, i));
                    s.remaining.clear();
                    s.cancelled = true;
                }
            }
            _ if s.request.is_some() || s.failed.is_some() => return,
            Choice::Set(row, d) => {
                if !s.valid(d, &self.projects) {
                    return;
                }
                if let Some(i) = row.filter(|&i| i < s.listing.rows.len()) {
                    s.manual.insert(i, d);
                    if d == Destination::Automatic {
                        s.frozen.remove(&i);
                        s.resolve(&self.projects);
                    }
                } else if row.is_none() {
                    s.reset_batch();
                    s.batch = d;
                    if d == Destination::Automatic {
                        s.resolve(&self.projects);
                    }
                }
            }
            Choice::Select(listed, i) => {
                if listed != s.listed || i >= s.listing.rows.len() {
                    return;
                }
                if !s.selected.remove(&i) {
                    s.selected.insert(i);
                } else {
                    s.recovery.remove(&i);
                }
            }
            Choice::Recover(listed, i) => {
                if listed != s.listed || s.existing.get(&i) != Some(&false) {
                    return;
                }
                if !s.recovery.remove(&i) {
                    s.recovery.insert(i);
                    s.selected.insert(i);
                }
            }
            Choice::SelectPage => {
                let page = s.visible().to_vec();
                if page.iter().all(|i| s.selected.contains(i)) {
                    for i in page {
                        s.selected.remove(&i);
                        s.recovery.remove(&i);
                    }
                } else {
                    s.selected.extend(page);
                }
            }
            Choice::SelectAll => s.selected.extend(&s.matches),
            Choice::Clear => {
                s.selected.clear();
                s.recovery.clear();
            }
            Choice::Import | Choice::Retry => {
                let retry = choice == Choice::Retry;
                if !self.targets.contains(s.target()) || !s.target().is_local() && !matches!(self.hosts.get(s.target()), Some(HostStatus::Ready(_))) || s.provider.is_none_or(|p| !self.settings.enabled(p)) {
                    return;
                }
                let mut ids: Vec<usize> = if retry { s.errors.keys().copied().collect() } else { s.selected.iter().copied().collect() };
                if ids.is_empty() {
                    return;
                }
                ids.sort_unstable();
                let unclear = ids.iter().filter(|&&i| s.destination(i) == Destination::Ambiguous).count();
                if unclear > 0 {
                    if let Some(at) = s.matches.iter().position(|&i| ids.contains(&i) && s.destination(i) == Destination::Ambiguous) {
                        s.position(at / PAGE);
                        s.reveal = s.matches.get(at).copied();
                        s.focus = s.reveal.map(|i| A::Import(Choice::Menu(Menu::Destination(Some(i)))));
                    }
                    let ru = self.lang().0;
                    self.error(if ru {
                        format!("Папка чата есть в нескольких проектах. Выберите проект или «Без проекта». Чатов без выбора: {unclear}.")
                    } else {
                        format!("The folder of a chat belongs to several projects. Choose a project or “No project”. Chats without a choice: {unclear}.")
                    });
                    return;
                }
                s.selected.extend(&ids);
                s.remaining = ids.into();
                s.clear_report();
                s.total = s.remaining.len();
                self.next_import();
                return;
            }
        }
        s.hidden();
    }
    fn next_import(&mut self) {
        let l = self.lang();
        let s = &mut self.importing;
        s.request = None;
        s.current = None;
        while let Some(i) = s.remaining.pop_front() {
            let d = s.destination(i);
            let pair = match d {
                Destination::Folder(p, w) => self.projects.iter().find(|it| it.id == p && !it.archived).and_then(|it| it.workspaces.iter().find(|ws| ws.id == w && &ws.root.target == s.target() && !ws.root.path.is_empty())).map(|ws| (p, ws.clone())),
                Destination::Ambiguous => None,
                _ => Some((ProjectId(0), Workspace { id: WorkspaceId::fresh(), root: TargetPath { target: s.target().clone(), path: "".into() } })),
            };
            let Some((project, workspace)) = pair else {
                s.errors.insert(i, if l.0 { "Проект недоступен. Выберите другое назначение." } else { "Project unavailable. Choose another destination." }.into());
                continue;
            };
            let Some(mut entry) = s.listing.rows.get(i).filter(|e| Some(e.provider) == s.provider && &e.file.target == s.target() && self.settings.enabled(e.provider) && self.targets.contains(s.target())).cloned() else {
                s.errors.insert(i, if l.0 { "Источник недоступен. Подключитесь и повторите." } else { "Source unavailable. Reconnect and retry." }.into());
                continue;
            };
            if s.recovery.contains(&i) {
                Arc::make_mut(&mut entry).lineage.recovered = true;
            }
            let request = token();
            s.current = Some(i);
            s.request = Some(request);
            self.effects.push(Effect::ImportOne { request, entry, project, workspace });
            return;
        }
        if s.errors.is_empty() {
            s.reset_batch();
        }
        s.hidden();
    }
    pub(super) fn import_listing(&mut self, request: u64, mut listing: Listing) {
        let l = self.lang();
        let s = &mut self.importing;
        if s.request != Some(request) || s.current.is_some() {
            return;
        }
        s.request = None;
        listing.rows.retain(|e| Some(e.provider) == s.provider && &e.file.target == s.target());
        let index: HashMap<_, _> = listing.rows.iter().enumerate().map(|(i, e)| ((e.source.profile, e.source.session.clone()), i)).collect();
        let old = &s.listing.rows;
        let remap = |i: usize| {
            let e = old.get(i)?;
            index.get(&(e.source.profile, e.source.session.clone())).copied()
        };
        s.selected = s.selected.drain().filter_map(remap).collect();
        s.recovery = s.recovery.drain().filter_map(remap).collect();
        s.expanded = s.expanded.and_then(remap);
        let choice = |choice: Choice| {
            Some(match choice {
                Choice::Select(_, i) => Choice::Select(request, remap(i)?),
                Choice::Recover(_, i) => Choice::Recover(request, remap(i)?),
                Choice::Expand(i) => Choice::Expand(remap(i)?),
                Choice::Menu(Menu::Destination(Some(i))) => Choice::Menu(Menu::Destination(Some(remap(i)?))),
                Choice::Set(Some(i), to) => Choice::Set(Some(remap(i)?), to),
                other => other,
            })
        };
        s.menu = s.menu.and_then(|menu| if let Choice::Menu(menu) = choice(Choice::Menu(menu))? { Some(menu) } else { None });
        s.focus = s.focus.take().and_then(|focus| if let A::Import(held) = focus { choice(held).map(A::Import) } else { Some(focus) });
        s.results = s.results.drain().filter_map(|(i, value)| Some((remap(i)?, value))).collect();
        s.errors = s.errors.drain().filter_map(|(i, value)| Some((remap(i)?, value))).collect();
        s.frozen = s.frozen.drain().filter_map(|(i, value)| Some((remap(i)?, value))).collect();
        s.manual = s.manual.drain().filter_map(|(i, value)| Some((remap(i)?, value))).collect();
        let mut known = HashMap::new();
        let mut native = HashSet::<&syntra_core::ids::NativeId>::new();
        for meta in self.chats.values().map(|c| &c.meta).filter(|m| Some(m.provider) == s.provider && &m.root.target == s.target()) {
            if matches!(meta.provider, ProviderKind::Qwen | ProviderKind::Kimi) {
                native.extend(meta.external_id.iter().chain(meta.history.previous.iter().map(|(id, _)| id)));
            }
            if let Some(source) = &meta.history.source {
                let recovered = meta.history.import_stamp.as_ref().is_some_and(|stamp| stamp.recovered);
                *known.entry((source.profile, &source.session)).or_insert(false) |= recovered;
            }
        }
        s.existing.clear();
        for (i, row) in listing.rows.iter_mut().enumerate() {
            if native.contains(&row.source.session) {
                s.existing.insert(i, true);
            } else if let Some(recovered) = row.profiles().filter_map(|id| known.get(&(id, &row.source.session))).copied().max() {
                s.existing.insert(i, recovered);
            }
            let item = Arc::make_mut(row);
            if item.last_activity_ms != 0 {
                let local = self.zone.local(item.last_activity_ms);
                let mut date = String::new();
                l.date(local, true, &mut date);
                date.push(' ');
                date.push_str(&l.clock(local, local));
                item.date = Some(date);
            }
            if item.title.trim().is_empty() || item.title.trim_start().starts_with('<') {
                item.title = format!("{} · {}", if l.0 { "Чат" } else { "Conversation" }, item.date.as_deref().unwrap_or(if l.0 { "без даты" } else { "undated" }));
            }
        }
        let mut titles = HashMap::new();
        s.duplicates.clear();
        for (i, row) in listing.rows.iter().enumerate() {
            if let Some(first) = titles.insert(row.title.trim(), i) {
                s.duplicates.extend([first, i]);
            }
        }
        s.listing = listing;
        s.listed = request;
        s.resolve(&self.projects);
    }
    pub(super) fn imported(&mut self, request: u64, id: Option<SessionId>, warnings: u32) {
        let s = &mut self.importing;
        let late = s.cancelled_item.filter(|(r, _)| *r == request && id.is_some());
        let Some(i) = s.current.filter(|_| s.request == Some(request)).or_else(|| late.map(|(_, i)| i)) else { return };
        let recovered = s.recovery.remove(&i);
        if id.is_some() {
            s.existing.insert(i, recovered);
        }
        if id.is_some() || !s.results.contains_key(&i) {
            s.results.insert(i, (id, warnings));
        }
        s.selected.remove(&i);
        if late.is_none() || s.cancelled {
            s.added.extend(id);
            s.skipped += usize::from(id.is_none());
            s.warnings = s.warnings.saturating_add(warnings);
        }
        if late.is_some() {
            s.cancelled_item = None;
            s.hidden();
            return;
        }
        self.next_import();
    }
    pub(super) fn import_failed(&mut self, request: u64, message: String) {
        let s = &mut self.importing;
        if s.request != Some(request) {
            return;
        }
        if let Some(i) = s.current {
            s.errors.insert(i, message);
            self.next_import();
        } else {
            s.failed = Some(message);
            s.request = None;
        }
    }
}
