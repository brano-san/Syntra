use super::*;
use syntra_core::git::GitStats;
use syntra_gfx::render::kind;
mod indicators;
const WORK_PAGE: usize = 128;
pub(super) use indicators::{Badge, Card};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum WorkGroup {
    Permission,
    Answer,
    Limit,
    Interrupted,
    Failed,
    Running,
    Finished,
}

impl WorkGroup {
    const ALL: [Self; 7] = [Self::Permission, Self::Answer, Self::Limit, Self::Interrupted, Self::Failed, Self::Running, Self::Finished];

    pub(super) fn label(self, lang: Lang, count: usize) -> String {
        let title = match (self, lang.0) {
            (Self::Permission, _) => lang.t(L::NeedsPermission),
            (Self::Answer, _) => lang.t(L::NeedsReply),
            (Self::Limit, true) => "Лимиты",
            (Self::Limit, false) => "Usage limits",
            (Self::Interrupted, true) => "Прерваны",
            (Self::Interrupted, false) => "Interrupted",
            (Self::Failed, true) => "Ошибки",
            (Self::Failed, false) => "Errors",
            (Self::Finished, true) => "Готово",
            (Self::Finished, false) => "Done",
            (Self::Running, true) => "Выполняются",
            (Self::Running, false) => "Running",
        };
        format!("{title} · {count}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum WorkRow {
    Heading(WorkGroup, usize),
    Chat(SessionId),
    More(usize),
}

pub(super) fn more_chats(lang: Lang, n: usize) -> String {
    if !lang.0 {
        return format!("{n} more {}", if n == 1 { "chat" } else { "chats" });
    }
    let noun = ["чат", "чата", "чатов"][lang.plural(n)];
    format!("Ещё {n} {noun}")
}

#[derive(Default)]
pub(super) struct Navigation {
    pub sidebar_view: (Rect, f32),
    pub work_area: Rect,
    pub work_rows: smallvec::SmallVec<[WorkRow; 8]>,
    pub work_lines: smallvec::SmallVec<[SessionId; 6]>,
    pub cards: HashMap<SessionId, Card>,
    pub badges: HashMap<TabId, Badge>,
    pub sections: [Option<Tween>; 3],
    pub unassigned: Option<Tween>,
    pub groups: [Option<Tween>; WorkGroup::ALL.len()],
    pub hidden: bool,
    pub working: Vec<SessionId>,
    order: Vec<SessionId>,
    retained: bool,
    work_counts: [usize; WorkGroup::ALL.len()],
    folded: [bool; WorkGroup::ALL.len()],
    pub stats: HashMap<TargetPath, Arc<GitStats>>,
    pub counts: HashMap<ProjectId, usize>,
    pub title_numbers: HashMap<SessionId, usize>,
    pub waves: HashMap<SessionId, Instant>,
    pub clock: Option<Instant>,
    watched: Vec<TargetPath>,
    untracked: bool,
}

impl Chat {
    pub(super) fn work_activity(&self) -> Activity {
        self.status.activity_with(&self.workers)
    }

    pub(super) fn using_resources(&self) -> bool {
        self.status.activity() != Activity::Quiet || self.workers.active().indicator().is_some()
    }

    pub(super) fn work_group(&self) -> WorkGroup {
        match self.mark() {
            Some(attention::Mark::Answer) if self.work_request().is_some_and(|(l, _)| l == L::NeedsPermission) => WorkGroup::Permission,
            Some(attention::Mark::Answer) => WorkGroup::Answer,
            _ if self.limit_phase.is_some() => WorkGroup::Limit,
            _ if self.interrupted && self.status.failure.is_none() && self.work_activity() == Activity::Quiet => WorkGroup::Interrupted,
            Some(attention::Mark::Failed) => WorkGroup::Failed,
            _ if self.work_activity() == Activity::Running => WorkGroup::Running,
            _ if self.work_result == Some(syntra_core::records::WorkResult::Failed) => WorkGroup::Failed,
            _ => WorkGroup::Finished,
        }
    }

    pub(super) fn work_start(&self) -> Option<i64> {
        if matches!(self.work_group(), WorkGroup::Failed | WorkGroup::Limit) {
            return None;
        }
        self.status.turn.as_ref().map(|turn| turn.started_ms).or_else(|| self.workers.running(WorkerKind::Agent).filter_map(|w| w.started_ms).min())
    }

    pub(super) fn work_request(&self) -> Option<(L, BlockId)> {
        self.status.approvals.iter().filter(|a| !a.answered).min_by_key(|a| matches!(a.request.subject, ApprovalSubject::Questions(_))).map(|a| {
            let label = if matches!(a.request.subject, ApprovalSubject::Questions(_)) { L::NeedsReply } else { L::NeedsPermission };
            (label, a.block)
        })
    }

    pub(super) fn work_state(&self) -> L {
        match self.work_group() {
            WorkGroup::Permission => L::NeedsPermission,
            WorkGroup::Answer => L::NeedsReply,
            WorkGroup::Limit => L::UsageStopped,
            WorkGroup::Interrupted => L::ChatInterrupted,
            WorkGroup::Failed => L::ChatFailed,
            WorkGroup::Running => L::Running,
            WorkGroup::Finished => L::ChatFinished,
        }
    }

    pub(super) fn work_duration(&self, now: i64) -> Option<u64> {
        if self.work_activity() == Activity::Quiet || self.work_group() == WorkGroup::Failed {
            self.last_duration
        } else {
            self.work_start().map(|start| now.saturating_sub(start).max(0) as u64)
        }
    }

    pub(super) fn work_operation(&self, l: Lang) -> Option<String> {
        if self.status.stop_unconfirmed {
            return Some(if l.0 { "Остановка не подтверждена" } else { "Stop unconfirmed" }.into());
        }
        if self.status.turn.as_ref().is_some_and(|t| t.interrupting) {
            return Some(if l.0 { "Останавливает работу" } else { "Stopping" }.into());
        }
        self.operation.as_ref().filter(|_| self.status.turn.is_some() && self.work_group() == WorkGroup::Running).map(|op| op.label(l.0))
    }
}
impl Navigation {
    pub fn update(&mut self, root: TargetPath, stats: Option<Arc<GitStats>>) {
        if let Some(stats) = stats.filter(|_| self.watched.contains(&root)) {
            self.stats.insert(root, stats);
        } else {
            self.stats.remove(&root);
        }
    }

    pub fn sleep(&mut self, effects: &mut Vec<Effect>) {
        self.waves.clear();
        self.work_lines.clear();
        self.work_rows.clear();
        self.cards.clear();
        if !self.watched.is_empty() {
            self.watched.clear();
            self.stats.clear();
            self.publish(effects);
        }
    }

    fn publish(&self, effects: &mut Vec<Effect>) {
        effects.retain(|e| !matches!(e, Effect::WatchGit { .. }));
        effects.push(Effect::WatchGit { roots: self.watched.clone(), include_untracked: self.untracked });
    }

    pub fn refresh(&mut self, chats: &HashMap<SessionId, Chat>) {
        let previous = self.working.len();
        let groups = self.work_counts;
        self.working.clear();
        self.counts.clear();
        self.work_counts.fill(0);
        self.retained = false;
        for c in chats.values().filter(|c| c.persisted) {
            if c.work_activity() != Activity::Quiet || c.limit_phase.is_some() && !c.meta.archived {
                *self.counts.entry(c.meta.project).or_default() += 1;
            } else if c.interrupted && !c.meta.archived {
                self.retained = true;
            } else if let Some(result) = c.work_result {
                if result == syntra_core::records::WorkResult::Dismissed {
                    continue;
                }
                self.retained = true;
            } else if c.notice.mark().is_none() && c.status.failure.is_none() {
                continue;
            }
            self.working.push(c.meta.id);
            self.work_counts[c.work_group() as usize] += 1;
        }
        if groups != self.work_counts && self.work_rows.iter().any(|r| matches!(r, WorkRow::Heading(..))) || previous != self.working.len() || !self.work_lines.iter().all(|id| self.working.contains(id)) {
            self.work_rows.clear();
        }
        self.working.sort_unstable_by_key(|s| (chats[s].work_group(), *s));
        let mut current: std::collections::HashSet<_> = self.working.iter().copied().collect();
        self.order.retain(|id| current.remove(id));
        self.order.extend(self.working.iter().copied().filter(|id| current.contains(id)));
    }

    pub(super) fn work_groups(&self) -> impl Iterator<Item = (WorkGroup, &[SessionId])> {
        let mut start = 0;
        WorkGroup::ALL.into_iter().filter_map(move |group| {
            let count = self.work_counts[group as usize];
            let ids = &self.working[start..start + count];
            start += count;
            (count > 0).then_some((group, ids))
        })
    }

    pub(super) fn work_preview(&self, height: f32, heading: f32, card: f32, maximum: Option<usize>) -> smallvec::SmallVec<[WorkRow; 8]> {
        let mut rows = smallvec::SmallVec::new();
        let total = self.working.len();
        if total == 0 || height < heading {
            return rows;
        }
        let groups = self.work_groups().count();
        let expanded = self.work_groups().filter(|(group, _)| !self.folded(*group)).count();
        let folded = groups - expanded;
        let limit = maximum.unwrap_or(total).min(total);
        let interrupted = self.work_counts[WorkGroup::Interrupted as usize] > 0;
        if self.retained && total > 1 && folded == 0 && !interrupted {
            let more = total > limit || total as f32 * card > height;
            let visible = limit.min(((height - if more { heading } else { 0. }) / card) as usize);
            rows.extend(self.order.iter().copied().take(visible).map(WorkRow::Chat));
            if total > visible {
                rows.push(WorkRow::More(total - visible))
            }
            return rows;
        }
        let show_groups = folded > 0 || interrupted || (total > 4 || total == 1) && self.work_counts[WorkGroup::Running as usize] != total;
        let representatives = expanded.min(limit);
        let includes_finished = self.work_counts[WorkGroup::Finished as usize] > 0 && representatives == expanded;
        let headings = (folded + representatives - usize::from(includes_finished)) as f32 * heading;
        let grouped_min = headings + representatives as f32 * card + if representatives < total { heading } else { 0. };
        let grouped = show_groups && height >= grouped_min;
        let room = height - if grouped { headings } else { 0. };
        let overflow = folded > 0 || limit < total || total as f32 * card > room;
        let space = if overflow { room - heading } else { room };
        let mut remaining = limit.min((space / card) as usize);
        let mut reserved = if grouped { representatives } else { 0 };
        let mut hidden = total;
        for (group, ids) in self.work_groups() {
            if grouped && group != WorkGroup::Finished && (remaining > 0 || self.folded(group)) {
                rows.push(WorkRow::Heading(group, ids.len()));
            }
            if !self.folded(group) {
                reserved = reserved.saturating_sub(1);
                let visible = ids.len().min(remaining - reserved);
                rows.extend(ids[..visible].iter().copied().map(WorkRow::Chat));
                remaining -= visible;
                hidden -= visible;
            }
        }
        if hidden > 0 {
            rows.push(WorkRow::More(hidden));
        }
        rows
    }

    pub(super) fn folded(&self, group: WorkGroup) -> bool {
        self.folded[group as usize]
    }

    pub(super) fn toggle_group(&mut self, group: WorkGroup) {
        if group == WorkGroup::Finished {
            return;
        }
        self.work_rows.clear();
        self.folded[group as usize] ^= true;
    }
}

impl App {
    pub(super) fn project_root<'a>(&self, project: &'a Project) -> Option<&'a TargetPath> {
        let focused = self.current().and_then(|id| self.chats.get(&id)).filter(|c| c.meta.project == project.id);
        focused.and_then(|c| project.workspaces.iter().find(|w| w.id == c.meta.workspace)).or_else(|| project.workspaces.first()).map(|w| &w.root)
    }

    pub(super) fn watch_projects(&mut self, range: Range<usize>) {
        if self.navigation.hidden || !self.settings.git_stats || self.archive {
            if self.navigation.hidden {
                self.navigation.sleep(&mut self.effects);
            } else if !self.navigation.watched.is_empty() {
                self.navigation.watched.clear();
                self.navigation.stats.clear();
                self.navigation.publish(&mut self.effects);
            }
            return;
        }
        let mut visible = smallvec::SmallVec::<[_; 32]>::new();
        for row in &self.sidebar_rows[range] {
            if let sidebar::Row::Project(id) = row {
                visible.push(*id);
            }
        }
        visible.sort_unstable();
        let roots = visible.into_iter().filter_map(|id| self.projects.iter().find(|p| p.id == id)).filter_map(|p| self.project_root(p)).take(64);
        if (self.navigation.watched.is_empty() || self.navigation.untracked == self.settings.git_untracked) && self.navigation.watched.iter().eq(roots.clone()) {
            return;
        }
        let current = roots.cloned().collect::<Vec<_>>();
        self.navigation.untracked = self.settings.git_untracked;
        self.navigation.stats.retain(|root, _| current.contains(root));
        self.navigation.watched = current;
        self.navigation.publish(&mut self.effects);
    }

    fn turn_change_items(&self, root: &TargetPath) -> Vec<Item> {
        let Some(chat) = self.current().and_then(|id| self.chats.get(&id)).filter(|c| &c.meta.root == root && c.scope == Scope::Foreground && c.status.turn_id().is_some()) else { return Vec::new() };
        let l = self.lang();
        let files = chat.status.turn_files.as_deref();
        let mut entries = std::collections::BTreeMap::new();
        for (path, block) in files.into_iter().flat_map(|f| &f.files) {
            let name = crate::transcript::relative(path, &root.path);
            let name = name.strip_prefix("./").unwrap_or(name);
            let entry = entries.entry(name).or_insert((path, *block));
            if entry.1 < *block {
                *entry = (path, *block);
            }
        }
        let n = entries.len();
        let title = match (l.0, chat.status.turn.is_some()) {
            (true, true) => "Этот ход",
            (true, false) => "Последний ход",
            (false, true) => "This turn",
            (false, false) => "Last turn",
        };
        let heading = if l.0 { format!("{title} · Подтверждено файлов — {n}") } else { format!("{title} · {n} confirmed {}", if n == 1 { "file" } else { "files" }) };
        let note = if l.0 { "Только правки основного чата, без команд и агентов" } else { "Main chat edits only, excluding commands and subagents" };
        let mut rows = vec![Item::new(heading, Action::Disabled).decor(Decor::Heading), Item::new(note, Action::Disabled).help(note).decor(Decor::Footnote)];
        let Some(files) = files else { return rows };
        if files.partial {
            rows.push(Item::new(if l.0 { "Показана часть правок" } else { "Some edits could not be listed" }, Action::Disabled).decor(Decor::Footnote));
        }
        if n > 0 {
            let changed = chat.turn_git.as_ref().zip(self.navigation.stats.get(root)).is_some_and(|(before, now)| before.as_ptr() != Arc::as_ptr(now));
            let age = match (l.0, changed) {
                (true, true) => "Сводка Git изменилась. Данные хода могут быть устаревшими.",
                (false, true) => "Git changes have updated. Turn details may be outdated.",
                (true, false) => "На момент операции. Текущее содержимое не проверялось.",
                (false, false) => "At the time of the edit. Current contents have not been checked.",
            };
            rows.push(Item::new(age, Action::Disabled).help(age).decor(Decor::Footnote));
        }
        for (name, (path, block)) in entries {
            let action = Action::Reveal(chat.meta.id, Some(block));
            let label = if l.0 { "К операции" } else { "Go to edit" };
            rows.push(Item::new(name, action).value(label).tip(format!("{} · {path}", chat.title(l))));
        }
        rows
    }

    pub(super) fn change_items(&self, root: &TargetPath) -> Vec<Item> {
        let lang = self.lang();
        let mut rows = self.turn_change_items(root);
        let Some(stats) = self.navigation.stats.get(root) else {
            rows.push(Item::new(if lang.0 { "Папка · Git" } else { "Folder · Git" }, Action::Disabled).decor(Decor::Heading));
            rows.push(Item::new(lang.t(L::NoData), Action::Disabled));
            return rows;
        };
        let (counts, range, status) = git_summary(stats, lang.0);
        let root_name = stats.worktree.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(&stats.worktree);
        rows.insert(0, Item::new(format!("{root_name} · {range}"), Action::Disabled).decor(Decor::Heading).help(&stats.worktree));
        rows.insert(1, Item::new(counts, Action::Disabled).decor(Decor::Metric).value(&status));
        rows.push(Item::new(if lang.0 { "Открыть папку" } else { "Open folder" }, Action::ProjectFolder(root.clone())).value(&lang.target(&root.target)).tip(root.path.as_ref()));
        let mut files: Vec<_> = stats.files.iter().collect();
        let group = |file: &syntra_core::git::GitFile| match file.status.as_bytes() {
            b"??" => 3,
            [b' ', _] => 2,
            [_, b' '] => 1,
            _ => 0,
        };
        files.sort_by_key(|file| group(file));
        let mut previous = None;
        for file in files {
            let path = std::path::Path::new(&file.path);
            let safe = path.components().all(|c| matches!(c, std::path::Component::Normal(_))) && !file.path.contains(['\n', '\r', '\0']) && !file.path.is_empty();
            use syntra_core::git::GitFileKind;
            let patch = file.kind.can_diff() && stats.baseline.is_some();
            let action = if !safe || !file.kind.can_diff() && file.kind != GitFileKind::Binary || !patch && file.status.contains('D') {
                Action::Disabled
            } else if stats.untracked_copy(file) {
                Action::InspectUntracked(root.clone(), file.path.clone())
            } else {
                Action::InspectChange(root.clone(), file.path.clone())
            };
            let scope = match (file.status.as_bytes(), lang.0) {
                (b"??", true) => "Новый файл",
                (b"??", false) => "Untracked",
                ([b' ', _], true) => "Вне индекса",
                ([b' ', _], false) => "Unstaged",
                ([_, b' '], true) => "В индексе",
                ([_, b' '], false) => "Staged",
                ([_, _], true) => "В индексе и вне индекса",
                ([_, _], false) => "Staged and unstaged",
                _ => "",
            };
            let count = file_count(file, lang.0);
            let count = if scope.is_empty() { count } else { format!("{scope} · {count}") };
            if previous != Some(group(file)) {
                previous = Some(group(file));
                rows.push(Item::new(scope, Action::Disabled).decor(Decor::Heading));
            }
            let mut item = Item::new(&file.path, action).help(format!("{}  {}\n{count}", file.status, file.path)).value(&count);
            if matches!(file.kind, GitFileKind::Text | GitFileKind::Binary) {
                item = item.decor(Decor::Change { additions: file.additions, deletions: file.deletions, binary: file.kind == GitFileKind::Binary, status: file.status.clone() });
            }
            rows.push(item);
        }
        if stats.files.len() < stats.changed as usize {
            rows.push(Item::new(if lang.0 { "Показана часть файлов" } else { "File list truncated" }, Action::Disabled));
        }
        rows
    }

    pub(super) fn has_working_workers(&self) -> bool {
        self.navigation.working.iter().any(|id| self.chats.get(id).is_some_and(|chat| !chat.workers.all().is_empty())) || self.chats.values().any(|chat| chat.persisted && chat.workers.running(WorkerKind::Task).next().is_some())
    }

    pub(super) fn working_page(&self, selected: SessionId, current: usize) -> usize {
        let chats = &self.navigation.working;
        if chats.len() <= WORK_PAGE {
            return 0;
        }
        if chats.chunks(WORK_PAGE).nth(current).is_some_and(|page| page.contains(&selected)) {
            return current;
        }
        chats.iter().position(|id| *id == selected).map_or(current, |i| i / WORK_PAGE)
    }

    pub(super) fn working_items(&self, page: usize) -> Vec<Item> {
        let mut rows = Vec::new();
        if self.has_working_workers() {
            rows.push(Item::new(self.lang().t(L::AllWorkers), Action::Open(Panel::AllWorkers { finished: false, page: 0 })).value("›"));
        }
        let now = now_ms();
        let total = self.navigation.working.len();
        let page = page.min(total.saturating_sub(1) / WORK_PAGE);
        if page > 0 {
            rows.push(Item::new(if self.lang().0 { "Предыдущая страница" } else { "Previous page" }, Action::Open(Panel::Working(page - 1))));
        }
        let mut skip = page * WORK_PAGE;
        let mut remaining = WORK_PAGE;
        for (group, ids) in self.navigation.work_groups() {
            if skip >= ids.len() {
                skip -= ids.len();
                continue;
            }
            if remaining == 0 {
                break;
            }
            rows.push(Item::new(group.label(self.lang(), ids.len()), Action::Disabled).decor(Decor::Heading));
            for id in ids[std::mem::take(&mut skip)..].iter().take(remaining) {
                let Some(chat) = self.chats.get(id) else { continue };
                let detail = self.working_detail(chat, &self.working_location(chat), now);
                rows.push(Item::new(self.navigation_title(chat), Action::Working(*id)).help(detail));
                remaining -= 1;
            }
        }
        if (page + 1) * WORK_PAGE < total {
            rows.push(Item::new(if self.lang().0 { "Следующая страница" } else { "Next page" }, Action::Open(Panel::Working(page + 1))));
        }
        rows
    }
    pub(super) fn work_project<'a>(&'a self, chat: &'a Chat) -> &'a str {
        if chat.meta.projectless() {
            return self.lang().t(L::NoProject);
        }
        let project = self.projects.iter().find(|p| p.id == chat.meta.project).map(|p| p.name.as_str());
        project.unwrap_or(self.lang().t(L::NoProject))
    }

    pub(super) fn navigation_title<'a>(&self, chat: &'a Chat) -> std::borrow::Cow<'a, str> {
        let title = chat.title(self.lang());
        if let Some(number) = self.navigation.title_numbers.get(&chat.meta.id) {
            format!("#{number} · {title}").into()
        } else {
            title
        }
    }

    pub(super) fn working_location(&self, chat: &Chat) -> String {
        let project = self.projects.iter().find(|p| p.id == chat.meta.project && !chat.meta.projectless());
        let name = project.map_or_else(|| self.lang().t(L::NoProject).to_owned(), |p| self.project_label(p));
        let target = self.lang().target(&chat.meta.root.target);
        if name.is_empty() {
            target
        } else if project.is_some_and(|p| p.name != name && p.workspaces.first().is_some_and(|w| w.root.target == chat.meta.root.target)) {
            name
        } else {
            format!("{name} · {target}")
        }
    }

    pub(super) fn working_detail(&self, c: &Chat, location: &str, now: i64) -> String {
        let l = self.lang();
        let (model, effort) = models::names(l, models::catalogue(&self.setup, &c.meta), c.applied());
        let model = c.status.effective_model.as_deref().filter(|s| !s.is_empty()).unwrap_or(&model);
        let provider = c.meta.provider.label();
        let state = self.limit_for(c.meta.id).map(|w| format!("{} · {}", continuation::stage(w.phase, l), self.reset_time(w, now))).unwrap_or_else(|| c.failure_label(l).filter(|_| c.work_state() == L::ChatFailed).unwrap_or_else(|| l.t(c.work_state()).to_owned()));
        let active = c.workers.active();
        let mut approvals = 0;
        let mut questions = 0;
        for a in c.status.approvals.iter().filter(|a| !a.answered) {
            if matches!(a.request.subject, ApprovalSubject::Questions(_)) {
                questions += 1;
            } else {
                approvals += 1;
            }
        }
        let mut detail = format!("{location} · {state}");
        if let Some(ms) = c.work_duration(now) {
            detail.push_str(&format!(" · {}", crate::duration::elapsed(ms, l.0)));
        }
        let level = if l.0 { "Усилие" } else { "Effort" };
        detail.push_str(&format!("\n{provider} · {model} · {level} {effort}"));
        if let Some(operation) = c.work_operation(l) {
            detail.push_str(&format!("\n{operation}"));
        }
        if l.0 {
            detail.push_str(&format!("\nПодагенты {} · Задачи {}\nРазрешения {approvals} · Вопросы {questions}", active.agents, active.tasks));
        } else {
            detail.push_str(&format!("\nSubagents {} · Tasks {}\nApprovals {approvals} · Questions {questions}", active.agents, active.tasks));
        }
        detail
    }
}

pub(super) fn file_count(file: &syntra_core::git::GitFile, ru: bool) -> String {
    use syntra_core::git::GitFileKind::*;
    match (file.kind, ru) {
        (Text | Link, _) => format!("+{}   −{}", file.additions, file.deletions),
        (Binary, true) => "Двоичный".into(),
        (Binary, false) => "Binary".into(),
        (Filtered, true) => "Фильтр Git не применён".into(),
        (Filtered, false) => "Git filter not applied".into(),
        (Unreadable, true) => "Файл недоступен".into(),
        (Unreadable, false) => "File unavailable".into(),
        (Uncounted, true) => "Строки не подсчитаны".into(),
        (Uncounted, false) => "Lines not counted".into(),
    }
}

pub(super) fn stats_detail(stats: &GitStats, ru: bool) -> String {
    let (counts, range, status) = git_summary(stats, ru);
    let label = if ru { "Папка" } else { "Folder" };
    format!("{label} · {counts}\n{range}\n{status}\n{}", stats.worktree)
}

fn git_summary(stats: &GitStats, ru: bool) -> (String, String, String) {
    let base = stats.baseline.as_deref().map_or_else(|| if ru { "без коммитов".into() } else { "no commits".into() }, |base| format!("HEAD {}", base.get(..10).unwrap_or(base)));
    let branch = if stats.branch.is_empty() { "HEAD" } else { &stats.branch };
    let (a, d, f, s, u, n) = (stats.additions, stats.deletions, stats.changed, stats.staged, stats.unstaged, stats.untracked);
    let partial = if stats.coverage == syntra_core::git::GitCoverage::Complete {
        ""
    } else if ru {
        " · неполные данные"
    } else {
        " · partial"
    };
    if ru {
        (format!("Изменено файлов — {f}    +{a}  −{d}{partial}"), format!("{branch} · {base} → рабочая папка"), format!("В индексе {s} · вне индекса {u} · новые {n}"))
    } else {
        let files = if f == 1 { "file" } else { "files" };
        (format!("{f} {files}    +{a}  −{d}{partial}"), format!("{branch} · {base} → working tree"), format!("Staged {s} · unstaged {u} · untracked {n}"))
    }
}

pub(super) fn mix(from: Color, to: Color, factor: f32) -> Color {
    let part = |shift: u32| {
        let a = ((from.0 >> shift) & 255) as f32;
        let b = ((to.0 >> shift) & 255) as f32;
        ((a + (b - a) * factor).round() as u32) << shift
    };
    Color(part(0) | part(8) | part(16) | 0xff00_0000)
}

pub(super) fn title<B: TextBackend>(nav: &mut Navigation, ui: &mut Ui<'_, B>, c: &Chat, r: Rect, text: &str, enabled: bool) {
    let p = ui.palette;
    let active = c.work_activity() == Activity::Running && c.work_group() == WorkGroup::Running;
    if !enabled || !ui.animate || nav.hidden || c.work_activity() == Activity::NeedsAnswer || c.work_group() == WorkGroup::Failed || c.operation.as_ref().is_some_and(|op| op.waiting()) {
        nav.waves.remove(&c.meta.id);
        ui.label(r, text, Style::Control, p.text);
        return;
    }
    let id = c.meta.id;
    let fade = if active {
        nav.waves.insert(id, ui.now);
        1.
    } else {
        nav.waves.get(&id).map_or(0., |t| 1. - ui.now.saturating_duration_since(*t).as_secs_f32() / 0.16)
    };
    if fade <= 0. {
        nav.waves.remove(&id);
        ui.label(r, text, Style::Control, p.text);
        return;
    }
    let epoch = *nav.clock.get_or_insert(ui.now);
    let t = indicators::phase(epoch, ui.now, id);
    let base = mix(p.text, p.neutral, fade);
    let first = ui.gfx.dl.instances.len();
    let width = ui.label(r, text, Style::Control, base).min(r.w);
    if width > 0. {
        indicators::sweep(ui, first, r.x, width, t, base, fade);
    }
    if !active {
        ui.animate();
    }
}
