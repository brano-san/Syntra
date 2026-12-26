use super::*;
use syntra_core::git::GitStats;
use syntra_gfx::render::kind;

#[derive(Default)]
pub(super) struct Navigation {
    pub hidden: bool,
    pub working: Vec<SessionId>,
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
        for c in chats.values().filter(|c| c.persisted && c.work_activity() != Activity::Quiet) {
            self.working.push(c.meta.id);
            *self.counts.entry(c.meta.project).or_default() += 1;
        }
        self.working.sort_unstable_by_key(|s| {
            let c = &chats[s];
            (c.work_activity() != Activity::NeedsAnswer, c.work_start(), *s)
        });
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

    pub(super) fn change_items(&self, root: &TargetPath) -> Vec<Item> {
        let lang = self.lang();
        let Some(stats) = self.navigation.stats.get(root) else { return vec![Item::new(lang.t(L::NoData), Action::Disabled)] };
        let mut rows = Vec::new();
        for line in stats_detail(stats, lang.0).lines() {
            rows.push(Item::new(line, Action::Disabled).help(line).decor(Decor::Footnote));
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

    pub(super) fn working_items(&self) -> Vec<Item> {
        self.navigation
            .working
            .iter()
            .take(128)
            .filter_map(|id| {
                let chat = self.chats.get(id)?;
                let project = self.projects.iter().find(|p| p.id == chat.meta.project)?;
                Some(Item::new(chat.title(self.lang()), Action::Working(*id)).value(&project.name).help(self.working_detail(chat, project, now_ms())))
            })
            .collect()
    }
    pub(super) fn working_detail(&self, c: &Chat, project: &Project, now: i64) -> String {
        let waiting = c.work_activity() == Activity::NeedsAnswer;
        let (display, _) = models::names(self.lang(), models::catalogue(&self.setup, &c.meta), c.applied());
        let model = if display == self.lang().t(L::DefaultModel) { c.meta.provider.label() } else { &display };
        let state = if waiting {
            self.lang().t(L::Attention).into()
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
        format!("{} · {model} · {state}", project.name)
    }
}

pub(super) fn stats_detail(stats: &GitStats, ru: bool) -> String {
    let base = stats.baseline.as_deref().unwrap_or(if ru { "без коммитов" } else { "no commits" });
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
        format!("{branch} · {base} → рабочая папка\nФайлов {f}    +{a}  −{d}{partial}\nВ индексе {s} · вне индекса {u} · новые {n}\n{}", stats.worktree)
    } else {
        format!("{branch} · {base} → working tree\n{f} files    +{a}  −{d}{partial}\nStaged {s} · unstaged {u} · untracked {n}\n{}", stats.worktree)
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
        ui.wake_in(Duration::from_millis(25));
    } else if active {
        ui.wake_in(Duration::from_secs_f32((2.1 - t).max(0.01)));
    } else {
        ui.wake_in(Duration::from_millis(25));
    }
}
