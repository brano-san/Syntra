use super::*;
use syntra_core::git::{copy_folder, leaves_folder, GitData, GitQuery};

impl App {
    pub(in crate::app) fn can_copy(&self, c: &Chat) -> bool {
        !c.started && c.scope == Scope::Foreground && c.clearing.is_none() && !c.meta.root.path.is_empty() && self.settings.enabled(c.meta.provider) && registered_workspace(self, c)
    }

    pub(in crate::app) fn copy_operation(&self) -> bool {
        self.utilities.removal.is_some() || self.creating_copy()
    }

    pub(in crate::app) fn creating_copy(&self) -> bool {
        self.utilities.pending.values().any(|d| d.running.is_some())
    }

    pub(super) fn show_running_copy(&mut self) -> bool {
        let running = self.utilities.pending.values().find(|d| d.running.is_some()).cloned();
        if let Some(d) = running {
            self.show(Panel::Utility(d), Rect::default());
            return true;
        }
        false
    }

    pub(in crate::app) fn new_copy(&mut self, id: SessionId) {
        if self.show_running_copy() {
            return;
        }
        let Some(c) = self.chats.get(&id).filter(|c| self.current() == Some(id) && self.can_copy(c)) else {
            self.error(self.lang().t(L::SlashExpired));
            return;
        };
        let lookup = token();
        let root = c.meta.root.clone();
        let dialog = Dialog {
            title: L::CopyBranch,
            id,
            project: c.meta.project,
            root: root.clone(),
            profile: profile(self, c),
            provider: c.meta.provider,
            operation: Utility::WorktreeBranch(String::new()),
            input: true,
            revision: c.editor.draft.revision,
            args: String::new(),
            output: None,
            running: None,
            source: (lookup, None),
        };
        self.effects.push(Effect::ReadGit { request: lookup, root, query: GitQuery::Copies });
        self.show(Panel::Utility(Arc::new(dialog)), Rect::default());
    }

    pub(super) fn track_copy(&mut self, request: u64, mut d: Arc<Dialog>) {
        let edit = Arc::make_mut(&mut d);
        edit.running = Some((request, false));
        edit.input = false;
        self.utilities.pending.insert(request, d.clone());
        self.show(Panel::Utility(d), Rect::default());
    }

    pub(in crate::app) fn cancel_copy(&mut self, request: u64) {
        let Some(d) = self.utilities.pending.get_mut(&request) else { return };
        if d.running != Some((request, false)) {
            return;
        }
        Arc::make_mut(d).running = Some((request, true));
        let d = d.clone();
        self.effects.push(Effect::CancelUtility(request));
        self.show(Panel::Utility(d), Rect::default());
    }

    pub(in crate::app) fn copy_source(&mut self, request: u64, data: Option<&GitData>) -> bool {
        let open = self.popup.as_mut().and_then(|p| if let Panel::Utility(d) = &mut p.kind { Some(d) } else { None });
        let mut known = false;
        for d in self.utilities.pending.values_mut().chain(open).filter(|d| d.source.0 == request) {
            known = true;
            if let Some(GitData::Copies { root, .. }) = data {
                Arc::make_mut(d).source.1 = Some(root.clone());
            }
        }
        if known {
            self.refresh_choices();
        }
        known
    }

    pub(in crate::app) fn copy_moved(&mut self, id: SessionId, moved: SessionId) {
        let open = self.popup.as_mut().and_then(|p| if let Panel::Utility(d) = &mut p.kind { Some(d) } else { None });
        for d in self.utilities.results.iter_mut().chain(open).filter(|d| d.id == id && matches!(d.operation, Utility::WorktreeBranch(_)) && d.output.is_some()) {
            Arc::make_mut(d).id = moved;
        }
        self.refresh_choices();
    }

    pub(super) fn copy_refused(&mut self, d: &Dialog, detail: &str) {
        let l = self.lang();
        let reason = l.pick(detail);
        let (Utility::Worktree(name) | Utility::WorktreeBranch(name)) = &d.operation else { return self.error(reason) };
        if !leaves_folder(detail) {
            self.error(reason);
            return;
        }
        let stopped = if matches!(d.running, Some((_, true))) {
            if l.0 {
                "Создание остановлено. "
            } else {
                "Creation stopped. "
            }
        } else {
            ""
        };
        self.error(format!("{stopped}{reason} {}", self.new_copy_path(d, name)));
    }

    fn new_copy_path(&self, d: &Dialog, name: &str) -> String {
        let known = self.navigation.stats.get(&d.root).map(|stats| stats.worktree.as_str()).or(d.source.1.as_deref());
        let top = known.map(|top| top.trim_end_matches(['/', '\\']));
        let Some((at, stem)) = top.and_then(|top| top.rfind(['/', '\\']).map(|at| (&top[..=at], &top[at + 1..]))) else { return copy_folder("…", name) };
        format!("{at}{}", copy_folder(stem, name))
    }

    pub(super) fn copy_rows(&self, d: &Dialog, p: &Popup, rows: &mut Vec<Item>) {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        if let Some(path) = &d.output {
            let moved = self.chats.get(&d.id).is_some_and(|c| c.meta.root.target == d.root.target && c.meta.root.path == *path);
            let waiting = self.folders.iter().any(|f| f.root.target == d.root.target && f.root.path == *path);
            let state = if moved {
                say("Done. This chat now works in the copy.", "Готово. Чат теперь работает в копии.")
            } else if waiting {
                say("Created. Waiting for registration", "Создана. Ожидание регистрации")
            } else {
                say("Created. The chat stays in the original folder.", "Копия создана. Чат остался в исходной папке.")
            };
            rows.push(Item::new(state, Action::Dismiss));
            rows.push(Item::new(l.t(L::CopyPath), Action::CopyCommand(path.to_string())));
            lines(rows, path);
            return;
        }
        let typed = p.editor.draft.text.trim();
        let name = match &d.operation {
            Utility::WorktreeBranch(name) if d.running.is_some() => name,
            Utility::Worktree(name) => name,
            _ if typed.is_empty() => say("branch", "ветка"),
            _ => typed,
        };
        let path = self.new_copy_path(d, name);
        rows.push(Item::new(d.root.path.as_ref(), Action::Disabled).help(d.root.path.as_ref()));
        rows.push(Item::new(path.as_str(), Action::Disabled).value(say("New folder", "Новая папка")).help(&path));
        match d.running {
            Some((_, true)) => {
                lines(rows, say("Stopping Git and removing the files it created. This can take several minutes.", "Останавливаю Git и убираю созданные им файлы. Это может занять несколько минут."));
                rows.push(Item::new(l.t(L::Close), Action::Dismiss));
            }
            Some((request, false)) => {
                lines(
                    rows,
                    say("Git is writing the files. A large repository can take several minutes, 30 at most. Quitting Syntra stops the creation.", "Git записывает файлы. Для большого репозитория нужно несколько минут, предел 30 минут. Выход из Syntra прервёт создание."),
                );
                rows.push(Item::new(say("Continue in background", "Продолжить в фоне"), Action::Dismiss));
                rows.push(Item::new(say("Cancel creation", "Отменить создание"), Action::CancelCopy(request)));
            }
            None => {
                lines(
                    rows,
                    say(
                        "Creates a folder with the committed files on a new branch. Uncommitted changes stay in the original folder. This chat moves to the copy, other chats do not change. Git hooks may run.",
                        "Будет создана папка с закоммиченными файлами на новой ветке. Незакоммиченные правки останутся в исходной папке. Этот чат перейдёт в копию, другие чаты не изменятся. Возможен запуск хуков Git.",
                    ),
                );
                rows.push(Item::new(say("Create and move this chat", "Создать и перевести чат"), Action::RunUtility(p.field)));
                rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
            }
        }
    }

    pub(super) fn copy_created(&mut self, mut d: Arc<Dialog>, path: Arc<str>) {
        let l = self.lang();
        let named = matches!(d.operation, Utility::WorktreeBranch(_));
        let unchanged = d.unchanged(self);
        if self.closing || path.is_empty() {
            return;
        }
        if !self.projects.iter().any(|p| p.id == d.project && !p.archived) {
            self.error(format!("{} {path}", if l.0 { "Копия создана, но проект больше недоступен:" } else { "The copy was created, but its project is no longer available:" }));
            return;
        }
        let root = TargetPath { target: d.root.target.clone(), path: path.clone() };
        self.effects.push(Effect::AddWorkspace { project: Some(d.project), target: root.target.clone(), path: path.to_string() });
        self.folders.push_back(PendingFolder { project: Some(d.project), session: (named && unchanged).then_some(d.id), root, deadline: Instant::now() + Duration::from_secs(30) });
        if !named && unchanged {
            self.set_utility_draft(d.id, "");
        }
        let visible = if named { self.current() == Some(d.id) && self.popup.is_none() } else { d.same_source(self) };
        let edit = Arc::make_mut(&mut d);
        edit.output = Some(path.clone());
        edit.running = None;
        self.toast = None;
        if !visible {
            self.error(format!("{} {path}", if l.0 { "Рабочая копия создана:" } else { "Working copy created:" }));
        } else {
            self.offer_result(d);
        }
    }
}
