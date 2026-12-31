use super::*;
use syntra_core::git::{copy_folder, leaves_folder, leaves_unfinished, GitData, GitQuery, COPY_BRANCH_ONLY};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Source {
    request: u64,
    found: Option<Result<String, String>>,
}

fn powershell(value: &str) -> Option<String> {
    let safe = !value.is_empty() && !value.starts_with('-') && !value.chars().any(|c| c.is_control() || matches!(c, '"' | '\u{2018}'..='\u{201b}'));
    safe.then(|| format!("'{}'", value.replace('\'', "''")))
}

fn posix(value: &str) -> Option<String> {
    let safe = !value.is_empty() && !value.starts_with('-') && !value.chars().any(char::is_control);
    safe.then(|| format!("'{}'", value.replace('\'', r"'\''")))
}

impl App {
    pub(in crate::app) fn can_copy(&self, c: &Chat) -> bool {
        !c.started && c.scope == Scope::Foreground && c.clearing.is_none() && !c.meta.root.path.is_empty() && self.settings.enabled(c.meta.provider) && registered_workspace(self, c)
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
        let mut dialog = Dialog {
            title: L::CopyBranch,
            id,
            project: c.meta.project,
            root: c.meta.root.clone(),
            profile: profile(self, c),
            provider: c.meta.provider,
            operation: Utility::WorktreeBranch(String::new()),
            input: true,
            revision: c.editor.draft.revision,
            args: String::new(),
            output: None,
            running: None,
            source: Source::default(),
            left: None,
        };
        self.find_source(&mut dialog);
        self.show(Panel::Utility(Arc::new(dialog)), Rect::default());
    }

    pub(super) fn find_source(&mut self, d: &mut Dialog) {
        d.source = Source { request: token(), found: None };
        self.effects.push(Effect::ReadGit { request: d.source.request, root: d.root.clone(), query: GitQuery::Copies });
    }

    pub(super) fn track_copy(&mut self, request: u64, mut d: Arc<Dialog>) {
        let top = self.copy_top(&d).map(str::to_owned);
        let edit = Arc::make_mut(&mut d);
        edit.running = Some((request, false));
        edit.source.found = top.map(Ok);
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

    pub(in crate::app) fn copy_source(&mut self, request: u64, data: Option<&GitData>, reason: Option<&str>) -> bool {
        let open = self.popup.as_mut().and_then(|p| if let Panel::Utility(d) = &mut p.kind { Some(d) } else { None });
        let mut known = false;
        for d in self.utilities.pending.values_mut().chain(open).filter(|d| d.source.request == request) {
            known = true;
            if d.running.is_some() {
                continue;
            }
            Arc::make_mut(d).source.found = Some(match data {
                Some(GitData::Copies { root, .. }) => Ok(root.clone()),
                _ => Err(reason.unwrap_or_default().to_owned()),
            });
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

    pub(super) fn copy_refused(&mut self, mut d: Arc<Dialog>, detail: &str) {
        let reason = self.lang().pick(detail).into_owned();
        let (Utility::Worktree(name) | Utility::WorktreeBranch(name)) = &d.operation else { return self.error(reason) };
        if detail == COPY_BRANCH_ONLY {
            self.error(format!("{reason} {name}"));
            return;
        }
        let Some(path) = self.new_copy_path(&d, name).filter(|_| leaves_folder(detail)) else { return self.error(reason) };
        if self.closing || self.current() != Some(d.id) || self.popup.is_some() {
            self.error(format!("{reason} {path}"));
            return;
        }
        let edit = Arc::make_mut(&mut d);
        edit.output = Some(path.into());
        edit.running = None;
        edit.left = Some(detail.into());
        self.toast = None;
        self.show(Panel::Utility(d), Rect::default());
    }

    fn copy_top<'a>(&'a self, d: &'a Dialog) -> Option<&'a str> {
        d.source.found.as_ref().and_then(|found| found.as_deref().ok()).or_else(|| self.navigation.stats.get(&d.root).map(|stats| stats.worktree.as_str()))
    }

    pub(super) fn new_copy_path(&self, d: &Dialog, name: &str) -> Option<String> {
        let top = self.copy_top(d)?.trim_end_matches(['/', '\\']);
        let at = top.rfind(['/', '\\'])? + 1;
        Some(format!("{}{}", &top[..at], copy_folder(&top[at..], name)))
    }

    pub(super) fn copy_place(&self, d: &Dialog, name: &str, rows: &mut Vec<Item>) -> bool {
        let l = self.lang();
        if let Some(path) = self.new_copy_path(d, name) {
            rows.push(Item::new(path.as_str(), Action::Disabled).value(if l.0 { "Новая папка" } else { "New folder" }).help(&path));
            return true;
        }
        match &d.source.found {
            Some(Err(reason)) if !reason.is_empty() => lines(rows, &l.pick(reason)),
            Some(_) => lines(rows, l.t(L::TreeList)),
            None => rows.push(Item::new(l.t(L::Checking), Action::Disabled)),
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        false
    }

    fn git_command(&self, target: &Target, root: &str, args: &str, path: Option<&str>) -> Option<String> {
        let quote = if cfg!(windows) || !target.is_local() { powershell } else { posix };
        let path = path.map_or(Some(String::new()), |path| quote(path).map(|path| format!(" {path}")))?;
        let command = format!("git -C {} worktree {args}{path}", quote(root)?);
        let Target::Wsl(wsl) = target else { return Some(command) };
        if root.contains('\\') || path.contains('\\') {
            return None;
        }
        Some(format!("wsl.exe -d {} -u {} --exec {command}", powershell(&wsl.distro)?, powershell(&wsl.user)?))
    }

    pub(in crate::app) fn own_removal_rows(&self, target: &Target, root: &str, path: &str, unfinished: bool, rows: &mut Vec<Item>) {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        rows.push(Item::new(say("Open folder", "Открыть папку"), Action::OpenCopy(TargetPath { target: target.clone(), path: path.into() })));
        let mut command = |args: &'static str, path: Option<&str>| {
            let label = if cfg!(windows) { L::CopyPowerShell } else { L::Copy };
            let shown = format!("git worktree {args}");
            rows.push(match self.git_command(target, root, args, path) {
                Some(full) => Item::new(shown, Action::CopyCommand(full.clone())).value(l.t(label)).tip(full).decor(Decor::Command),
                None => Item::new(shown, Action::Disabled).decor(Decor::Diagnostic),
            });
        };
        if unfinished {
            command("unlock", Some(path));
        }
        command("remove", Some(path));
        if unfinished {
            command("prune", None);
        }
        lines(
            rows,
            if unfinished {
                say(
                    "Syntra does not delete working copies. First check the folder for files you need. Run unlock, then remove. Git refuses to remove a copy with missing files. In that case delete the folder yourself and run prune. The branch stays, commits outside any branch are lost.",
                    "Syntra не удаляет рабочие копии. Сначала проверьте, нет ли в папке нужных файлов. Выполните unlock, затем remove. Git откажет, если в копии не хватает файлов. Тогда удалите папку сами и выполните prune. Ветка останется, коммиты вне веток потеряются.",
                )
            } else {
                say(
                    "Syntra does not delete working copies. The remove command refuses if there are changed or new files, but deletes ignored files such as .env and build output without a warning. The branch stays, commits outside any branch are lost.",
                    "Syntra не удаляет рабочие копии. Команда remove откажет, если есть изменённые или новые файлы, но удалит без предупреждения игнорируемые, например .env и сборку. Ветка останется, коммиты вне веток потеряются.",
                )
            },
        );
    }

    pub(super) fn copy_rows(&self, d: &Dialog, p: &Popup, rows: &mut Vec<Item>) {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        if let (Some(path), Some(detail)) = (&d.output, &d.left) {
            let unfinished = leaves_unfinished(detail);
            lines(rows, &l.pick(detail));
            rows.push(Item::new(path.as_ref(), Action::CopyCommand(path.to_string())).value(l.t(L::CopyPath)).help(path.as_ref()));
            if let Utility::WorktreeBranch(name) = &d.operation {
                rows.push(Item::new(name.as_str(), Action::Disabled).value(say("Branch", "Ветка")));
            }
            if unfinished {
                lines(rows, say("Files are missing, so the copy cannot be connected.", "Часть файлов отсутствует, поэтому подключить копию нельзя."));
            } else {
                rows.push(Item::new(l.t(L::ExistingTree), Action::Worktree(p.field, worktrees::Step::Browse(d.project, d.root.clone()))));
            }
            self.own_removal_rows(&d.root.target, &d.root.path, path, unfinished, rows);
            rows.push(Item::new(l.t(L::Close), Action::Dismiss));
            return;
        }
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
        rows.push(Item::new(d.root.path.as_ref(), Action::Disabled).help(d.root.path.as_ref()));
        if !self.copy_place(d, name, rows) {
            return;
        }
        match d.running {
            Some((_, true)) => {
                lines(rows, say("Stopping Git. Files already written stay on disk.", "Останавливаю Git. Уже записанные файлы останутся на диске."));
                rows.push(Item::new(l.t(L::Close), Action::Dismiss));
            }
            Some((request, false)) => {
                lines(
                    rows,
                    say(
                        "Git is writing the files. A large repository can take several minutes, 30 at most. Cancelling or quitting Syntra stops Git and leaves an unfinished copy on disk.",
                        "Git записывает файлы. Для большого репозитория нужно несколько минут, предел 30 минут. Отмена или выход из Syntra остановит Git, на диске останется незавершённая копия.",
                    ),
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
