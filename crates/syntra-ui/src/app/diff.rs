use super::*;
use syntra_core::git::{DiffLine, DiffNotice, DiffSnapshot, GitCoverage, GitData, GitFileKind, GitQuery, GitStats, TurnGit};

mod edits;

const MAX_RANGE: u32 = 32;
const MAX_QUOTE: usize = 32 << 10;
const MAX_ANCHORS: usize = 8;

pub(super) struct Anchor {
    session: SessionId,
    root: TargetPath,
    quote: String,
    worktree: String,
    path: String,
    previous_path: Option<String>,
    head: String,
    stamp: Option<u64>,
    untracked: bool,
    checking: Option<u64>,
    again: bool,
}

impl Anchor {
    fn present(&self, chats: &HashMap<SessionId, Chat>) -> bool {
        chats.get(&self.session).is_some_and(|chat| chat.meta.root == self.root && chat.editor.draft.text.contains(&self.quote))
    }

    fn matches(&self, diff: &DiffSnapshot) -> bool {
        self.worktree == diff.worktree && self.path == diff.path && self.previous_path == diff.previous_path && self.head == diff.head && self.stamp == diff.stamp
    }

    fn check(&self, effects: &mut Vec<Effect>) -> u64 {
        let request = token();
        let query = patch_query(&self.worktree, &self.path, self.untracked);
        effects.push(Effect::ReadGit { request, root: self.root.clone(), query });
        request
    }
}

fn patch_query(worktree: &str, path: &str, untracked: bool) -> GitQuery {
    if untracked {
        GitQuery::Untracked { worktree: worktree.into(), path: path.into() }
    } else {
        GitQuery::Diff { worktree: worktree.into(), path: path.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Browse(SessionId),
    SinceTurn(SessionId, BlockId),
    Edits(SessionId),
    Edit(usize),
    Accept,
    Reject,
    ConfirmReject,
    EditList,
    File(usize),
    Line(usize),
    Extend,
    Back,
    Insert,
    Continue,
    Refresh,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Selection {
    old: bool,
    first: u32,
    last: u32,
}

impl Selection {
    fn number(self, line: &DiffLine) -> Option<u32> {
        if self.old {
            line.before
        } else {
            line.after
        }
    }

    fn includes(self, line: &DiffLine) -> bool {
        self.number(line).is_some_and(|n| (self.first..=self.last).contains(&n))
    }

    fn extend(self, line: &DiffLine) -> Option<Self> {
        let n = self.number(line)?;
        (n > self.first && n - self.first < MAX_RANGE).then_some(Self { last: n, ..self })
    }

    fn label(self, l: Lang) -> String {
        let side = match (self.old, l.0) {
            (true, false) => "Before",
            (true, true) => "До",
            (false, false) => "After",
            (false, true) => "После",
        };
        let lines = if self.first == self.last { self.first.to_string() } else { format!("{}–{}", self.first, self.last) };
        format!("{side} · {lines}")
    }

    fn quote(self, snapshot: &DiffSnapshot, l: Lang, target: &Target) -> Option<String> {
        let mut text = format!("{} · {}\n{} · {}\nHEAD {}", l.target(target), snapshot.worktree, paths(snapshot), self.label(l), snapshot.head);
        let mut next = self.first;
        for line in snapshot.lines.iter().filter(|line| self.includes(line)) {
            if self.number(line) != Some(next) {
                return None;
            }
            text.push_str(&format!("\n{next}  {}", line.text));
            if text.len() > MAX_QUOTE {
                return None;
            }
            next = next.checked_add(1)?;
        }
        (next == self.last.checked_add(1)?).then_some(text)
    }
}

fn paths(snapshot: &DiffSnapshot) -> String {
    snapshot.previous_path.as_ref().map_or_else(|| snapshot.path.clone(), |old| format!("{old} → {}", snapshot.path))
}

fn code(line: &DiffLine, old: bool) -> String {
    let (mark, number) = match (line.before, line.after) {
        (Some(n), None) => ('-', n),
        (None, Some(n)) => ('+', n),
        (Some(a), Some(b)) => (' ', if old { a } else { b }),
        _ => return String::new(),
    };
    format!("{mark} {number:>4}  {}", line.text.replace('\t', "    "))
}

#[derive(Clone, Debug, PartialEq)]
enum Read {
    Files,
    Patch { worktree: String, path: String, base: String },
    Check(Arc<DiffSnapshot>, Selection, bool),
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Edits(edits::View),
    Lookup(u64),
    MissingBase,
    Notice(String, DiffNotice),
    Loading(u64, Read),
    Files(Arc<GitStats>),
    Lines(Arc<DiffSnapshot>, Option<Selection>),
    Confirm(Arc<DiffSnapshot>, Selection),
    Failed(L),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Review {
    composer: Option<(SessionId, u64)>,
    project: ProjectId,
    root: TargetPath,
    stage: Stage,
    history: Option<(SessionId, Option<TurnGit>)>,
    untracked: bool,
    position: Option<(usize, f32)>,
}

impl Review {
    pub(super) fn wrap_rows(&self) -> bool {
        self.history.is_some() || matches!(self.stage, Stage::Edits(_) | Stage::Notice(..))
    }

    pub(super) fn title(&self) -> L {
        if self.composer.is_none() {
            L::GitChanges
        } else if matches!(self.stage, Stage::Edits(_)) {
            L::ReviewEdits
        } else {
            L::DiscussLine
        }
    }

    pub(super) fn valid(&self, app: &App) -> bool {
        if let Some((id, _)) = self.history {
            return !app.closing && app.settings.git_turns && app.current() == Some(id) && app.chats.get(&id).is_some_and(|c| c.scope == Scope::Foreground && c.meta.root == self.root && c.meta.project == self.project);
        }
        let Some((id, draft)) = self.composer else {
            return !app.closing && app.projects.iter().any(|p| p.id == self.project && p.workspaces.iter().any(|w| w.root == self.root));
        };
        app.diff_chat(&self.root) == Some(id) && app.chats.get(&id).is_some_and(|c| c.meta.project == self.project && c.editor.draft.revision == draft && !matches!(&self.stage, Stage::Edits(view) if !view.valid(c)))
    }

    pub(super) fn rows(&self, app: &App, field: u64) -> Vec<Item> {
        let l = app.lang();
        if !self.valid(app) {
            if matches!(self.stage, Stage::Edits(_)) {
                return vec![Item::new(if l.0 { "Чат или ход изменился. Откройте /diff заново." } else { "Chat or turn changed. Reopen /diff." }, Action::Dismiss)];
            }
            return vec![Item::new(l.t(L::QuoteChanged), Action::Dismiss)];
        }
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let action = |step| Action::Diff(field, step);
        let note = |text| Item::new(text, Action::Disabled).decor(Decor::Footnote);
        let mut rows = vec![Item::new(format!("{} · {}", l.target(&self.root.target), self.root.path), Action::Disabled).help(self.root.path.as_ref())];
        let count = self.composer.map_or(0, |(id, _)| app.diff_quotes.iter().filter(|a| a.session == id && a.present(&app.chats)).count());
        if self.composer.is_some() && !matches!(self.stage, Stage::Edits(_)) {
            let label = say("Draft quotes", "Цитаты в черновике");
            rows.push(Item::new(format!("{label} · {count}/{MAX_ANCHORS}"), Action::Disabled).decor(Decor::Heading));
        }
        if let Some((_, Some(base))) = &self.history {
            rows.push(note(say("Read only · tracked files since the last HEAD seen at turn start", "Только чтение · отслеживаемые файлы от последнего HEAD к началу хода")));
            if base.dirty {
                rows.push(note(say("The worktree was dirty or the scan was incomplete.", "В начале были правки или сводка была неполной.")));
            }
            rows.push(note(say("May include earlier uncommitted changes and other chats’ edits.", "Возможны ранние правки без коммита и изменения из других чатов.")));
        }
        match &self.stage {
            Stage::Edits(view) => {
                if let Some((id, _)) = self.composer {
                    view.rows(app, id, field, &mut rows);
                }
                return rows;
            }
            Stage::Loading(..) | Stage::Lookup(_) => {
                rows.push(note(l.t(L::Checking)));
                rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
                return rows;
            }
            Stage::MissingBase => {
                rows.push(note(say("No Git snapshot at turn start. Enable project changes for future turns.", "Нет сводки Git к началу хода. Включите изменения проектов для новых ходов.")));
                rows.push(Item::new(l.t(L::Close), Action::Dismiss));
                return rows;
            }
            Stage::Notice(path, notice) => {
                rows.push(Item::new(path, Action::Disabled).help(path));
                let message = match notice {
                    DiffNotice::Renamed => say("File renamed without text changes.", "Файл переименован без изменения текста."),
                    DiffNotice::Permissions => say("File permissions changed.", "Изменились права доступа к файлу."),
                    DiffNotice::Empty => say("The file is empty.", "Файл пуст."),
                    DiffNotice::TypeChanged => say("File type changed.", "Изменился тип файла."),
                    DiffNotice::Encoding => say("This diff is not UTF-8.", "Кодировка изменений отличается от UTF-8."),
                    DiffNotice::Controls => say("Control characters prevent a safe preview.", "В тексте есть управляющие символы. Просмотр недоступен."),
                    DiffNotice::Filtered => say("Git filter not applied.", "Фильтр Git не применён."),
                    DiffNotice::NoText => say("No displayable text changes.", "Нет текстовых изменений для показа."),
                };
                rows.push(note(message).help(message));
            }
            Stage::Failed(reason) => {
                let message = l.t(*reason);
                rows.push(Item::new(message, Action::Disabled).help(message));
            }
            Stage::Files(stats) => {
                if let Some(base) = &stats.baseline {
                    let label = if self.history.is_some() { say("Turn start", "Начало хода") } else { &stats.branch };
                    rows.push(Item::new(format!("{label} · HEAD {}", base.get(..10).unwrap_or(base)), Action::Disabled).decor(Decor::Heading));
                    for (i, file) in stats.files.iter().enumerate() {
                        let count = navigation::file_count(file, l.0);
                        let select = if file.kind != GitFileKind::Text || file.path.chars().any(char::is_control) { Action::Disabled } else { action(Step::File(i)) };
                        let label = if file.status.is_empty() { file.path.clone() } else { format!("{}  {}", file.status, file.path) };
                        rows.push(Item::new(label, select).value(&count).help(&file.path));
                    }
                    if stats.files.is_empty() {
                        rows.push(note(say("No changes", "Изменений нет")));
                    }
                    if stats.coverage == GitCoverage::IncompleteList || stats.files.len() < stats.changed as usize {
                        rows.push(note(say("Some files are not listed", "Показана часть файлов")));
                    } else if stats.coverage == GitCoverage::IncompleteCounts {
                        rows.push(note(say("Line counts are incomplete", "Строки подсчитаны не полностью")));
                    }
                } else {
                    rows.push(note(say("A committed revision is required", "Нужен коммит для сравнения")));
                }
            }
            Stage::Lines(diff, start) => {
                let label = paths(diff);
                rows.push(Item::new(&label, Action::Disabled).value(&format!("HEAD {}", diff.head.get(..10).unwrap_or_default())).help(label));
                if self.history.is_some() {
                    rows.push(Item::new(l.t(L::Back), action(Step::Refresh)));
                } else if self.composer.is_none() {
                    rows.push(Item::new(l.t(L::Back), Action::Open(Panel::Changes(self.root.clone()))));
                } else if start.is_none() {
                    rows.push(Item::new(say("Back to files", "К списку файлов"), action(Step::Refresh)));
                }
                if self.history.is_none() && diff.stamp.is_some() && app.navigation.stats.get(&self.root).is_some_and(|stats| stats.worktree == diff.worktree && stats.files.iter().any(|file| file.path == diff.path)) {
                    rows.push(Item::new(say("Open file", "Открыть файл"), Action::OpenChangedFile(self.root.clone(), diff.path.clone())));
                }
                if let Some(start) = start {
                    rows.push(Item::new(say("Select the last line on the same side", "Выберите конец диапазона на той же стороне"), Action::Disabled).value(&start.label(l)));
                } else if self.composer.is_none() {
                    rows.push(note(say("Commit → working tree", "Коммит → рабочая папка")));
                } else {
                    rows.push(note(say("Select a line. You can extend the range next.", "Выберите строку. Затем можно расширить диапазон.")));
                }
                let mut last = start.map(|s| s.first);
                let mut previous = None;
                for (i, line) in diff.lines.iter().enumerate() {
                    let allowed = start.is_none_or(|s| {
                        if let Some(end) = s.extend(line).filter(|end| last == Some(end.last - 1)) {
                            last = Some(end.last);
                            true
                        } else {
                            false
                        }
                    });
                    if let Some(n) = line.after {
                        if previous.is_some_and(|prev: u32| prev.saturating_add(1) < n) {
                            rows.push(note("⋯"));
                        }
                        previous = Some(n);
                    }
                    let name = code(line, start.is_some_and(|s| s.old));
                    let row = if self.composer.is_none() { Item::new(&name, Action::Disabled) } else { Item::new(&name, if allowed { action(Step::Line(i)) } else { Action::Disabled }).help(name) };
                    let row = row.decor(Decor::DiffLine);
                    rows.push(row);
                }
                if diff.partial {
                    rows.push(note(say("Showing part of this diff", "Показана часть изменений")));
                }
                if start.is_some() {
                    rows.push(Item::new(l.t(L::Back), action(Step::Back)));
                }
            }
            Stage::Confirm(diff, selection) => {
                let label = paths(diff);
                rows.push(Item::new(&label, Action::Disabled).value(&selection.label(l)).help(label));
                rows.push(Item::new(format!("HEAD {}", diff.head), Action::Disabled).help(&diff.head));
                for line in diff.lines.iter().filter(|line| selection.includes(line)) {
                    rows.push(Item::new(code(line, selection.old), Action::Disabled).decor(Decor::DiffLine));
                }
                if count >= MAX_ANCHORS {
                    let limit = say("Limit of 8 quotes. Remove a quote from the draft to add another.", "Лимит — 8 цитат. Удалите цитату из черновика, чтобы добавить новую.");
                    rows.push(note(limit).help(limit));
                } else if selection.quote(diff, l, &self.root.target).is_some() {
                    rows.push(Item::new(l.t(L::DiffInsert), action(Step::Insert)));
                    rows.push(Item::new(say("Add and continue", "Добавить и продолжить"), action(Step::Continue)));
                } else {
                    rows.push(note(say("Select a shorter range", "Выберите диапазон поменьше")));
                }
                if selection.first == selection.last && selection.first.checked_add(1).is_some_and(|n| diff.lines.iter().any(|line| selection.number(line) == Some(n))) {
                    rows.push(Item::new(say("Extend range", "Расширить диапазон"), action(Step::Extend)));
                }
                rows.push(Item::new(l.t(L::Back), action(Step::Back)));
            }
        }
        rows.push(Item::new(l.t(L::ReadChanges), action(Step::Refresh)));
        rows.push(Item::new(l.t(L::Close), Action::Dismiss));
        rows
    }

    fn load(&mut self, app: &mut App, read: Read) {
        let query = match (&self.history, &read) {
            (Some((_, Some(base))), Read::Files | Read::Patch { .. }) => {
                let path = if let Read::Patch { path, .. } = &read { Some(path.clone()) } else { None };
                GitQuery::Since { worktree: base.worktree.clone(), head: base.head.clone(), path }
            }
            (Some(_), _) => return,
            (_, Read::Files) => GitQuery::Files { include_untracked: app.settings.git_untracked },
            (_, Read::Patch { worktree, path, .. }) => patch_query(worktree, path, self.untracked),
            (_, Read::Check(diff, ..)) => patch_query(&diff.worktree, &diff.path, self.untracked),
        };
        let request = token();
        app.effects.push(Effect::ReadGit { request, root: self.root.clone(), query });
        self.stage = Stage::Loading(request, read);
    }
}

impl App {
    pub(super) fn turn_git_result(&mut self, request: u64, git: Option<TurnGit>) {
        let Some(Panel::Diff(view)) = self.popup.as_ref().map(|p| &p.kind) else { return };
        let Some((id, None)) = view.history else { return };
        if view.stage != Stage::Lookup(request) || !view.valid(self) {
            return;
        }
        let mut next = (**view).clone();
        if let Some(base) = git {
            next.history = Some((id, Some(base)));
            next.load(self, Read::Files);
        } else {
            next.stage = Stage::MissingBase;
        }
        self.show(Panel::Diff(Arc::new(next)), Rect::default());
    }

    pub(super) fn inspect_change(&mut self, root: TargetPath, path: String, untracked: bool) {
        let Some(stats) = self.navigation.stats.get(&root) else { return };
        let Some(file) = stats.files.iter().find(|f| f.path == path && stats.untracked_copy(f) == untracked) else { return };
        if !matches!(file.kind, GitFileKind::Text | GitFileKind::Binary) {
            return;
        }
        let Some(base) = stats.baseline.as_ref().filter(|_| file.kind == GitFileKind::Text) else {
            self.open_changed_file(root, path);
            return;
        };
        let Some(project) = self.projects.iter().find(|p| p.workspaces.iter().any(|w| w.root == root)) else { return };
        let composer = self.diff_chat(&root).filter(|id| self.chats[id].meta.project == project.id).map(|id| (id, self.chats[&id].editor.draft.revision));
        let mut view = Review { composer, project: project.id, root, stage: Stage::Failed(L::GitPatchFailed), history: None, untracked, position: None };
        let read = Read::Patch { worktree: stats.worktree.clone(), path, base: base.clone() };
        view.load(self, read);
        self.show(Panel::Diff(Arc::new(view)), Rect::default());
    }

    pub(super) fn open_changed_file(&mut self, root: TargetPath, file: String) {
        if let Some(stats) = self.navigation.stats.get(&root).filter(|stats| stats.files.iter().any(|f| f.path == file && !f.status.contains('D'))) {
            self.route(Effect::ResolveLink { request: token(), target: root.target, base: stats.worktree.clone(), link: file });
        }
    }

    pub(super) fn check_diff_quotes(&mut self, root: &TargetPath) {
        if self.diff_quotes.is_empty() || self.closing {
            return;
        }
        let Some(id) = self.current() else { return };
        self.diff_quotes.retain(|anchor| anchor.present(&self.chats));
        let mut requests = HashMap::new();
        for anchor in self.diff_quotes.iter_mut().filter(|a| a.session == id && a.root == *root) {
            if anchor.checking.is_some() {
                anchor.again = true;
                continue;
            }
            let request = requests.entry((&anchor.worktree, &anchor.path, anchor.untracked)).or_insert_with(|| anchor.check(&mut self.effects));
            anchor.checking = Some(*request);
        }
    }

    pub(super) fn diff_quote_result(&mut self, request: u64, data: Option<&GitData>) -> bool {
        let mut handled = false;
        let mut changed = false;
        let mut next = None;
        let current = self.current();
        self.diff_quotes.retain_mut(|anchor| {
            if anchor.checking != Some(request) {
                return true;
            }
            handled = true;
            anchor.checking = None;
            let again = std::mem::take(&mut anchor.again);
            if !anchor.present(&self.chats) {
                return false;
            }
            if Some(anchor.session) != current || self.closing {
                return true;
            }
            if matches!(data, Some(GitData::Diff(diff)) if anchor.matches(diff)) {
                if again {
                    anchor.checking = Some(*next.get_or_insert_with(|| anchor.check(&mut self.effects)));
                }
                return true;
            }
            changed = true;
            false
        });
        if changed {
            self.error(if self.lang().0 { "Цитата может быть устаревшей. Проверьте строки через /diff." } else { "The quote may be out of date. Check the lines with /diff." });
        }
        handled
    }

    pub(super) fn diff_chat(&self, root: &TargetPath) -> Option<SessionId> {
        let id = self.current()?;
        let c = self.chats.get(&id)?;
        (!self.closing && self.targets.contains(&root.target) && !root.path.is_empty() && c.meta.root == *root && c.scope == Scope::Foreground && c.editor.preedit.text.is_empty() && c.pending.is_none() && c.outbox.adding.is_none() && c.outbox.taking.is_none())
            .then_some(id)
    }

    pub(super) fn diff_action(&mut self, field: u64, step: Step) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field && p.entries.iter().any(|i| i.action == Action::Diff(field, step))) else { return };
        let mut view = match (&p.kind, step) {
            (Panel::Transcript(id, Scope::Foreground, Some(block), _), Step::SinceTurn(session, selected)) if *id == session && *block == selected && self.settings.git_turns && self.current() == Some(session) => {
                let Some(chat) = self.chats.get(id).filter(|c| c.scope == Scope::Foreground && !self.closing) else { return };
                let request = token();
                let view = Review { composer: None, root: chat.meta.root.clone(), project: chat.meta.project, stage: Stage::Lookup(request), history: Some((session, None)), untracked: false, position: None };
                self.effects.push(Effect::LoadTurnGit { session, block: selected, request });
                self.show(Panel::Diff(Arc::new(view)), Rect::default());
                return;
            }
            (Panel::Changes(root), Step::Browse(id) | Step::Edits(id)) if self.diff_chat(root) == Some(id) => {
                let Some(c) = self.chats.get(&id) else { return };
                Review { composer: Some((id, c.editor.draft.revision)), root: root.clone(), project: c.meta.project, stage: Stage::Failed(L::GitFilesFailed), history: None, untracked: false, position: None }
            }
            (Panel::Diff(view), _) if view.valid(self) => (**view).clone(),
            _ => return,
        };
        match (&view.stage, step) {
            (_, Step::Edits(_)) => {
                let Some((id, _)) = view.composer else { return };
                let Some(edits) = self.chats.get(&id).and_then(edits::View::new) else { return };
                view.stage = Stage::Edits(edits);
            }
            (Stage::Edits(edits), _) => {
                let Some((id, _)) = view.composer else { return };
                let mut edits = edits.clone();
                if !edits.step(self, id, step) {
                    return;
                }
                view.stage = Stage::Edits(edits);
            }
            (_, Step::Browse(_) | Step::Refresh) => view.load(self, Read::Files),
            (Stage::Files(stats), Step::File(i)) => {
                let (Some(file), Some(base)) = (stats.files.get(i), &stats.baseline) else { return };
                view.untracked = stats.untracked_copy(file);
                view.position = None;
                view.load(self, Read::Patch { worktree: stats.worktree.clone(), path: file.path.clone(), base: base.clone() });
            }
            (Stage::Lines(diff, start), Step::Line(i)) => {
                let Some(line) = diff.lines.get(i) else { return };
                let Some(first) = line.after.or(line.before) else { return };
                let selection = if let Some(start) = start {
                    let Some(end) = start.extend(line) else { return };
                    end
                } else {
                    Selection { old: line.after.is_none(), first, last: first }
                };
                view.position = Some((i, p.scroll));
                view.stage = Stage::Confirm(diff.clone(), selection);
            }
            (Stage::Confirm(diff, selection), Step::Extend) => view.stage = Stage::Lines(diff.clone(), Some(*selection)),
            (Stage::Confirm(diff, _) | Stage::Lines(diff, _), Step::Back) => view.stage = Stage::Lines(diff.clone(), None),
            (Stage::Confirm(diff, selection), Step::Insert | Step::Continue) => view.load(self, Read::Check(diff.clone(), *selection, step == Step::Continue)),
            _ => return,
        }
        self.show(Panel::Diff(Arc::new(view)), Rect::default());
    }

    pub(super) fn diff_result(&mut self, request: u64, data: Option<GitData>, reason: Option<String>) {
        let Some(Panel::Diff(view)) = self.popup.as_ref().map(|p| &p.kind) else { return };
        if let Stage::Edits(edits) = &view.stage {
            if view.valid(self) {
                if let Some(result) = edits.result(request, data) {
                    let mut next = (**view).clone();
                    if let Some(message) = reason {
                        self.error(message);
                    }
                    next.stage = Stage::Edits(result);
                    self.show(Panel::Diff(Arc::new(next)), Rect::default());
                }
            }
            return;
        }
        let Stage::Loading(id, read) = &view.stage else { return };
        if *id != request || !view.valid(self) {
            return;
        }
        let stage = match (read, data) {
            (Read::Files, Some(GitData::Files(stats))) if view.history.as_ref().is_none_or(|(_, base)| base.as_ref().is_some_and(|b| b.worktree == stats.worktree && Some(&b.head) == stats.baseline.as_ref())) => Stage::Files(stats.into()),
            (Read::Patch { worktree, path, base }, Some(GitData::Diff(diff))) if diff.path == *path && diff.worktree == *worktree && !base.is_empty() && diff.head.starts_with(base) => Stage::Lines(diff.into(), None),
            (Read::Patch { path, .. }, Some(GitData::Notice(notice))) => Stage::Notice(path.clone(), notice),
            (Read::Check(expected, selection, keep_open), Some(GitData::Diff(diff))) if **expected == *diff => {
                let Some(text) = selection.quote(&diff, self.lang(), &view.root.target) else { return };
                let Some((id, _)) = view.composer else { return };
                self.diff_quotes.retain(|anchor| anchor.present(&self.chats));
                if self.diff_quotes.iter().filter(|anchor| anchor.session == id).count() >= MAX_ANCHORS {
                    self.refresh_choices();
                    return;
                }
                let Some(chat) = self.chats.get_mut(&id) else { return };
                let offset = chat.editor.draft.text.len();
                chat.editor.append_quote(&text);
                let quote = chat.editor.draft.text[offset..].trim_matches('\n').to_owned();
                if self.diff_quotes.len() == MAX_ANCHORS {
                    self.diff_quotes.pop_front();
                }
                self.diff_quotes.push_back(Anchor { session: id, root: view.root.clone(), quote, worktree: diff.worktree, path: diff.path, previous_path: diff.previous_path, head: diff.head, stamp: diff.stamp, untracked: view.untracked, checking: None, again: false });
                chat.prompt_suggestion = None;
                self.suggestions = None;
                if *keep_open {
                    let mut next = (**view).clone();
                    next.composer = Some((id, chat.editor.draft.revision));
                    next.stage = Stage::Lines(expected.clone(), None);
                    let position = next.position;
                    self.show(Panel::Diff(Arc::new(next)), Rect::default());
                    if let (Some(popup), Some((line, scroll))) = (&mut self.popup, position) {
                        popup.selected = popup.entries.iter().position(|row| row.action == Action::Diff(popup.field, Step::Line(line))).unwrap_or(popup.selected);
                        popup.scroll = scroll;
                        popup.reveal = false;
                    }
                    return;
                }
                self.popup = None;
                self.focus_field(Field::Composer(id));
                return;
            }
            (Read::Check(..) | Read::Patch { .. }, Some(GitData::Diff(_) | GitData::Notice(_))) => Stage::Failed(L::DiffStale),
            (Read::Check(..), _) => Stage::Failed(L::GitCheckFailed),
            (Read::Patch { .. }, _) => Stage::Failed(L::GitPatchFailed),
            (Read::Files, _) => Stage::Failed(L::GitFilesFailed),
        };
        let mut next = (**view).clone();
        next.stage = stage;
        self.show(Panel::Diff(Arc::new(next)), Rect::default());
        if let Some(message) = reason {
            self.error(message);
        }
    }
}
