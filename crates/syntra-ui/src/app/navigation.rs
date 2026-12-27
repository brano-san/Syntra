use super::*;
use syntra_core::git::GitStats;
use syntra_gfx::render::kind;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum WorkGroup {
    Answer,
    Failed,
    Finished,
    Running,
}

impl WorkGroup {
    const ALL: [Self; 4] = [Self::Answer, Self::Failed, Self::Finished, Self::Running];

    pub(super) fn label(self, lang: Lang, count: usize) -> String {
        let title = match (self, lang.0) {
            (Self::Answer, _) => lang.t(L::NeedsReply),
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

pub(super) enum WorkRow {
    Heading(WorkGroup, usize),
    Chat(SessionId),
}

impl WorkRow {
    const HEADING: f32 = 24.;
    const CHAT: f32 = 46.;

    pub(super) fn height(&self) -> f32 {
        match self {
            Self::Heading(..) => Self::HEADING,
            Self::Chat(_) => Self::CHAT,
        }
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    pub hidden: bool,
    pub working: Vec<SessionId>,
    work_counts: [usize; WorkGroup::ALL.len()],
    folded: [bool; WorkGroup::ALL.len()],
    pub stats: HashMap<TargetPath, Arc<GitStats>>,
    pub counts: HashMap<ProjectId, usize>,
    pub waves: HashMap<SessionId, Instant>,
    pub clock: Option<Instant>,
    watched: Vec<TargetPath>,
    untracked: bool,
}

impl Chat {
    pub(super) fn work_activity(&self) -> Activity {
        match self.status.activity() {
            Activity::Quiet if self.workers.all().iter().any(|w| w.status == WorkerStatus::Running) => Activity::Running,
            state => state,
        }
    }

    fn work_group(&self) -> WorkGroup {
        match self.mark() {
            Some(attention::Mark::Answer) => WorkGroup::Answer,
            Some(attention::Mark::Failed) => WorkGroup::Failed,
            Some(attention::Mark::Finished) => WorkGroup::Finished,
            None => WorkGroup::Running,
        }
    }

    pub(super) fn work_start(&self) -> Option<i64> {
        self.status.turn.as_ref().map(|turn| turn.started_ms).or_else(|| self.workers.all().iter().filter(|w| w.status == WorkerStatus::Running).filter_map(|w| w.started_ms).min())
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
        self.working.clear();
        self.counts.clear();
        self.work_counts.fill(0);
        for c in chats.values().filter(|c| c.persisted) {
            if c.work_activity() != Activity::Quiet {
                *self.counts.entry(c.meta.project).or_default() += 1;
            } else if c.notice.mark().is_none() {
                continue;
            }
            self.working.push(c.meta.id);
            self.work_counts[c.work_group() as usize] += 1;
        }
        self.working.sort_unstable_by_key(|s| {
            let c = &chats[s];
            (c.work_group(), c.work_start(), *s)
        });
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

    pub(super) fn work_preview(&self, height: f32) -> smallvec::SmallVec<[WorkRow; 8]> {
        let groups = self.work_groups().count();
        let grouped = self.work_counts[WorkGroup::Running as usize] != self.working.len() && height >= groups as f32 * (WorkRow::HEADING + WorkRow::CHAT);
        let capacity = ((height / 130.).ceil() as usize).clamp(1, 3);
        if !grouped {
            return self.working.iter().take(capacity).copied().map(WorkRow::Chat).collect();
        }
        let mut rows = smallvec::SmallVec::new();
        let mut extra = capacity.max(groups) - self.work_groups().filter(|(group, _)| !self.folded(*group)).count();
        for (group, ids) in self.work_groups() {
            rows.push(WorkRow::Heading(group, ids.len()));
            if !self.folded(group) {
                let visible = ids.len().min(1 + extra);
                rows.extend(ids[..visible].iter().copied().map(WorkRow::Chat));
                extra -= visible - 1;
            }
        }
        rows
    }

    pub(super) fn folded(&self, group: WorkGroup) -> bool {
        self.folded[group as usize]
    }

    pub(super) fn toggle_group(&mut self, group: WorkGroup) {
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
        let roots = || self.sidebar_rows[range.clone()].iter().filter(|(_, s)| s.is_none()).filter_map(|(id, _)| self.projects.iter().find(|p| p.id == *id)).filter_map(|p| self.project_root(p)).take(64);
        if (self.navigation.watched.is_empty() || self.navigation.untracked == self.settings.git_untracked) && self.navigation.watched.iter().eq(roots()) {
            return;
        }
        let current = roots().cloned().collect::<Vec<_>>();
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
            rows.push(Item::new(name, action).value(label).help(format!("{} · {path}", chat.title(l))));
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
        for (i, line) in stats_detail(stats, lang.0).lines().enumerate() {
            let style = if i == 0 { Decor::Heading } else { Decor::Footnote };
            rows.push(Item::new(line, Action::Disabled).help(line).decor(style));
        }
        rows.push(Item::new(if lang.0 { "Открыть папку" } else { "Open folder" }, Action::ProjectFolder(root.clone())).value(&lang.target(&root.target)).help(root.path.as_ref()));
        for file in &stats.files {
            let path = std::path::Path::new(&file.path);
            let safe = path.components().all(|c| matches!(c, std::path::Component::Normal(_))) && !file.path.contains(['\n', '\r', '\0']) && !file.path.is_empty();
            let action = if safe && !file.status.contains('D') { Action::InspectChange(root.clone(), file.path.clone()) } else { Action::Disabled };
            let count = if file.binary {
                if lang.0 {
                    "Двоичный".into()
                } else {
                    "Binary".into()
                }
            } else {
                format!("+{}   −{}", file.additions, file.deletions)
            };
            rows.push(Item::new(&file.path, action).help(format!("{}  {}", file.status, file.path)).value(&count));
        }
        if stats.files.len() < stats.changed as usize {
            rows.push(Item::new(if lang.0 { "Показана часть файлов" } else { "File list truncated" }, Action::Disabled));
        }
        rows
    }

    pub(super) fn has_working_workers(&self) -> bool {
        self.navigation.working.iter().any(|id| self.chats.get(id).is_some_and(|chat| !chat.workers.all().is_empty()))
    }

    pub(super) fn working_items(&self) -> Vec<Item> {
        let mut rows = Vec::new();
        if self.has_working_workers() {
            rows.push(Item::new(self.lang().t(L::AllWorkers), Action::Open(Panel::AllWorkers { finished: false, page: 0 })).value("›"));
        }
        let now = now_ms();
        let mut remaining = 128;
        for (group, ids) in self.navigation.work_groups() {
            if remaining == 0 {
                break;
            }
            rows.push(Item::new(group.label(self.lang(), ids.len()), Action::Disabled).decor(Decor::Heading));
            for id in ids.iter().take(remaining) {
                let Some(chat) = self.chats.get(id) else { continue };
                let detail = self.working_detail(chat, &self.working_location(chat), now);
                rows.push(Item::new(chat.title(self.lang()), Action::Working(*id)).help(detail));
                remaining -= 1;
            }
        }
        rows
    }
    pub(super) fn working_location(&self, chat: &Chat) -> String {
        let project = self.projects.iter().find(|p| p.id == chat.meta.project).map(|p| p.name.as_str());
        let root = &chat.meta.root;
        let name = project.unwrap_or_else(|| root.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default());
        let target = self.lang().target(&root.target);
        if name.is_empty() {
            target
        } else {
            format!("{name} · {target}")
        }
    }

    pub(super) fn working_detail(&self, c: &Chat, location: &str, now: i64) -> String {
        let (display, _) = models::names(self.lang(), models::catalogue(&self.setup, &c.meta), c.applied());
        let model = if display == self.lang().t(L::DefaultModel) { c.meta.provider.label() } else { &display };
        let state = if let Some(label) = c.pending_label().or_else(|| c.notice.mark().map(attention::Mark::label)) {
            self.lang().t(label).into()
        } else {
            let seconds = c.work_start().map_or(0, |started| now.saturating_sub(started).max(0) / 1000);
            if seconds < 60 {
                if self.lang().0 {
                    "< 1 мин".into()
                } else {
                    "< 1m".into()
                }
            } else {
                format!("{}{}", seconds / 60, if self.lang().0 { " мин" } else { "m" })
            }
        };
        format!("{location} · {state} · {model}")
    }
}

pub(super) fn stats_detail(stats: &GitStats, ru: bool) -> String {
    let base = stats.baseline.as_deref().map(|base| base.get(..10).unwrap_or(base)).unwrap_or(if ru { "без коммитов" } else { "no commits" });
    let branch = if stats.branch.is_empty() { "HEAD" } else { &stats.branch };
    let (a, d, f, s, u, n) = (stats.additions, stats.deletions, stats.changed, stats.staged, stats.unstaged, stats.untracked);
    let partial = if !stats.partial {
        ""
    } else if ru {
        " · неполные данные"
    } else {
        " · partial"
    };
    if ru {
        format!("Папка · Изменено файлов — {f}    +{a}  −{d}{partial}\n{branch} · {base} → рабочая папка\nВ индексе {s} · вне индекса {u} · новые {n}\n{}", stats.worktree)
    } else {
        let files = if f == 1 { "file" } else { "files" };
        format!("Folder · {f} {files}    +{a}  −{d}{partial}\n{branch} · {base} → working tree\nStaged {s} · unstaged {u} · untracked {n}\n{}", stats.worktree)
    }
}

fn mix(from: Color, to: Color, factor: f32) -> Color {
    let part = |shift: u32| {
        let a = ((from.0 >> shift) & 255) as f32;
        let b = ((to.0 >> shift) & 255) as f32;
        ((a + (b - a) * factor).round() as u32) << shift
    };
    Color(part(0) | part(8) | part(16) | 0xff00_0000)
}

pub(super) fn title<B: TextBackend>(nav: &mut Navigation, ui: &mut Ui<'_, B>, c: &Chat, r: Rect, text: &str, enabled: bool) {
    let p = ui.palette;
    let active = c.work_activity() == Activity::Running;
    if !enabled || !ui.animate || nav.hidden || c.work_activity() == Activity::NeedsAnswer {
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
    let elapsed = ui.now.saturating_duration_since(epoch).as_secs_f64();
    let t = ((elapsed + (id.0.wrapping_mul(47) % 127) as f64 / 99.) % 2.1) as f32;
    let base = mix(p.text, p.neutral, fade);
    let first = ui.gfx.dl.instances.len();
    let width = ui.label(r, text, Style::Control, base).min(r.w);
    if t < 1.65 && width > 0. {
        let pos = r.x + width * (t / 1.65 * 1.48 - 0.24);
        let half = (width * 0.23).max(12. * ui.scale);
        for glyph in &mut ui.gfx.dl.instances[first..] {
            if matches!(glyph.kind, kind::GLYPH | kind::LCD_GLYPH) {
                let x = glyph.rect[0] + glyph.rect[2] * 0.5;
                let v = (1. - (x - pos).abs() / half).clamp(0., 1.);
                glyph.color = mix(base, p.glow, v * v * (3. - 2. * v) * fade).0;
            }
        }
        ui.animate();
    } else if active {
        ui.wake_in(Duration::from_secs_f32((2.1 - t).max(0.01)));
    } else {
        ui.animate();
    }
}
