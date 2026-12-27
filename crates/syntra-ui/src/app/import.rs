use super::*;
use syntra_core::history::{Listing, PAGE};

#[derive(Default)]
pub(super) struct State {
    request: Option<u64>,
    destination: Option<(ProjectId, WorkspaceId)>,
    provider: Option<ProviderKind>,
    listing: Listing,
    selected: HashSet<usize>,
    matches: Vec<usize>,
    remaining: VecDeque<usize>,
    current: Option<usize>,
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
    Destination(ProjectId, WorkspaceId),
    Provider(ProviderKind),
    Select(usize),
    SelectAll,
    Clear,
    Page(usize),
    Import,
    Cancel,
}

impl State {
    pub(super) fn blocks_restart(&self) -> bool {
        self.request.is_some() || self.current.is_some()
    }

    pub(super) fn filter(&mut self, popup: &Popup) {
        self.page = 0;
        let q = popup.editor.draft.text.trim().to_lowercase();
        self.matches = self.listing.rows.iter().enumerate().filter_map(|(i, e)| (q.is_empty() || e.title.to_lowercase().contains(&q) || e.source.directory.to_lowercase().contains(&q) || e.date.as_ref().is_some_and(|s| s.contains(&q))).then_some(i)).collect();
    }
}

impl App {
    pub(super) fn open_import(&mut self, project: Option<ProjectId>) {
        self.close_import();
        let wanted = project.or_else(|| self.current().and_then(|id| self.chats.get(&id).map(|c| c.meta.project)));
        let destination = self.projects.iter().filter(|p| !p.archived).flat_map(|p| p.workspaces.iter().map(move |w| (p.id, w.id))).max_by_key(|(id, _)| Some(*id) == wanted);
        self.importing = State { destination, ..Default::default() };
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
        Some((project, p.workspaces.iter().find(|w| w.id == workspace)?.clone()))
    }

    pub(super) fn choose_import(&mut self, choice: Choice) {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Import && p.entries.iter().any(|e| e.action == Action::Import(choice.clone()))) {
            return;
        }
        if self.importing.request.is_some() && choice != Choice::Cancel {
            return;
        }
        match choice {
            Choice::Destination(id, work) => {
                self.importing = State { destination: Some((id, work)), ..Default::default() };
            }
            Choice::Provider(provider) => {
                let Some((_, w)) = self.import_destination() else { return };
                if !self.settings.enabled(provider) {
                    return;
                }
                let request = token();
                self.importing = State { destination: self.importing.destination, provider: Some(provider), request: Some(request), ..Default::default() };
                self.effects.push(Effect::BrowseImport { request, provider, target: w.root.target });
            }
            Choice::Select(i) => {
                if !self.importing.selected.remove(&i) {
                    self.importing.selected.insert(i);
                }
            }
            Choice::SelectAll => {
                self.importing.selected.extend(&self.importing.matches);
            }
            Choice::Clear => self.importing.selected.clear(),
            Choice::Page(n) => self.importing.page = n,
            Choice::Import => {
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
                if let Some(request) = s.request.take() {
                    self.effects.push(Effect::CancelImport { request });
                }
                s.cancelled = true;
                s.current = None;
                s.remaining.clear();
            }
        }
        self.refresh_choices();
    }

    fn next_import(&mut self) {
        self.importing.current = None;
        self.importing.request = None;
        let Some((project, workspace)) = self.import_destination() else { return };
        let s = &mut self.importing;
        if let Some(index) = s.remaining.pop_front() {
            let Some(entry) = s.listing.rows.get(index).filter(|e| self.settings.enabled(e.provider)).cloned() else { return };
            let request = token();
            s.request = Some(request);
            s.current = Some(index);
            self.effects.push(Effect::ImportOne { request, entry, project, workspace });
        }
    }

    pub(super) fn import_listing(&mut self, request: u64, listing: Listing) {
        let s = &mut self.importing;
        if s.request == Some(request) {
            s.listing = listing;
            if let Some(popup) = &self.popup {
                s.filter(popup);
            }
            s.request = None;
        }
    }

    pub(super) fn imported(&mut self, request: u64, added: bool, warnings: u32) {
        let s = &mut self.importing;
        if s.request == Some(request) {
            s.added += usize::from(added);
            s.skipped += usize::from(!added);
            s.warnings += warnings;
            self.next_import();
        }
    }

    pub(super) fn import_failed(&mut self, request: u64, message: String) {
        let s = &mut self.importing;
        if s.request == Some(request) {
            let title = s.current.and_then(|i| s.listing.rows.get(i)).map_or_else(String::new, |row| row.title.clone());
            s.errors.push((title, message));
            self.next_import();
        }
    }

    pub(super) fn import_rows(&self) -> Vec<Item> {
        let s = &self.importing;
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let row = |name, choice| Item::new(name, Action::Import(choice));
        let mut rows = vec![Item::new(say("Local CLI history only · Cloud-only chats are unavailable", "Только локальная история CLI · Облачные чаты недоступны"), Action::Disabled).decor(Decor::Heading)];
        if s.request.is_some() {
            let label = if let Some(i) = s.current {
                let title = &s.listing.rows[i].title;
                format!("{} / {}   ·   {title}", s.total - s.remaining.len(), s.total)
            } else {
                say("Reading conversation previews…", "Чтение списка чатов…").to_owned()
            };
            rows.push(Item::new(label, Action::Disabled));
            rows.push(row(l.t(L::Cancel), Choice::Cancel));
            return rows;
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
            rows.push(Item::new(error, Action::Disabled).value(title));
        }
        rows.push(Item::new(say("Destination project and target", "Проект и среда назначения"), Action::Disabled).decor(Decor::Heading));
        for p in self.projects.iter().filter(|p| !p.archived) {
            for w in &p.workspaces {
                let tail = w.root.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
                let mut item = Item::new(format!("{}  ·  {}", p.name, l.target(&w.root.target)), Action::Import(Choice::Destination(p.id, w.id))).value(tail).help(w.root.path.as_ref());
                item.checked = Some(s.destination == Some((p.id, w.id)));
                rows.push(item);
            }
        }
        if self.import_destination().is_none() {
            rows.push(Item::new(say("Add a project first", "Сначала добавьте проект"), Action::Disabled));
        } else {
            for provider in self.settings.enabled_providers() {
                let mut item = Item::new(provider.label(), Action::Import(Choice::Provider(provider))).value(say("Browse local profile", "Открыть локальный профиль"));
                item.checked = Some(s.provider == Some(provider));
                rows.push(item);
            }
        }
        if s.provider.is_some_and(|p| self.settings.enabled(p)) && !s.cancelled {
            if s.listing.unreadable > 0 || s.listing.truncated {
                rows.push(Item::new(format!("{} {} · {}", say("Unreadable", "Не прочитано"), s.listing.unreadable, if s.listing.truncated { say("Listing limit reached", "Достигнут лимит списка") } else { "" }), Action::Disabled));
            }
            let filtered = &s.matches;
            let page = s.page.min(filtered.len().saturating_sub(1) / PAGE);
            if filtered.is_empty() {
                rows.push(Item::new(say("No matching conversations", "Подходящих чатов нет"), Action::Disabled));
            } else {
                rows.push(row(say("Select filtered", "Выбрать найденные"), Choice::SelectAll).value(&filtered.len().to_string()));
                rows.push(row(say("Clear selection", "Снять выделение"), Choice::Clear));
                rows.push(Item::new(say("Import selected", "Импортировать выбранные"), if s.selected.is_empty() { Action::Disabled } else { Action::Import(Choice::Import) }).value(&s.selected.len().to_string()));
                rows.push(Item::new(say("Local copies · Choose messages before starting a new thread", "Локальные копии · Перед началом новой ветки можно выбрать реплики"), Action::Disabled).decor(Decor::Footnote));
                for &i in filtered.iter().skip(page * PAGE).take(PAGE) {
                    let e = &s.listing.rows[i];
                    let count = e.count.map_or_else(|| "…".into(), |n| n.to_string());
                    let label = format!("{}  ·  {count} {}{}", e.date.as_deref().unwrap_or("—"), say("messages", "сообщ."), if e.damaged { "  ⚠" } else { "" });
                    let mut item = Item::new(&e.title, Action::Import(Choice::Select(i))).value(&label).help(&e.source.directory);
                    item.checked = Some(s.selected.contains(&i));
                    rows.push(item);
                    rows.push(Item::new(format!("№{}  ·  {}  ·  {}  ·  {}", i + 1, e.provider.label(), l.target(&e.file.target), e.source.directory), Action::Disabled).decor(Decor::Footnote));
                }
                if page > 0 {
                    rows.push(row(say("Previous page", "Предыдущая страница"), Choice::Page(page - 1)));
                }
                if filtered.len() > (page + 1) * PAGE {
                    rows.push(row(say("Next page", "Следующая страница"), Choice::Page(page + 1)));
                }
            }
        }
        rows.push(Item::new(l.t(L::Close), Action::Dismiss));
        rows
    }
}
