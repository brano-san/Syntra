use super::*;
use syntra_core::git::{GitData, GitQuery, Worktree};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Browse(ProjectId, TargetPath),
    Pick(usize),
    Connect,
    Remove,
    Delete,
}

pub(super) struct Removal {
    pub(super) request: u64,
    project: ProjectId,
    source: TargetPath,
    tree: Worktree,
}

fn holds(tree: &TargetPath, path: &TargetPath) -> bool {
    let plain = |root: &TargetPath| {
        let text = root.path.trim_end_matches(['/', '\\']);
        if cfg!(windows) && root.target.is_local() {
            text.replace('\\', "/").to_lowercase()
        } else {
            text.to_owned()
        }
    };
    tree.target == path.target && plain(path).strip_prefix(&plain(tree)).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Reading(u64, Option<Worktree>),
    Listed(Vec<Worktree>),
    Confirm(Worktree),
    Saving(Worktree),
    Remove(Worktree),
    Removing(u64, Worktree),
    Failed(L),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Browser {
    project: ProjectId,
    source: TargetPath,
    stage: Stage,
}

impl Browser {
    fn owner<'a>(&self, app: &'a App) -> Option<&'a Project> {
        if app.closing || !app.targets.contains(&self.source.target) {
            return None;
        }
        app.projects.iter().find(|p| p.id == self.project && !p.archived && p.workspaces.iter().any(|w| w.root == self.source))
    }

    fn copy(&self, tree: &Worktree) -> TargetPath {
        TargetPath { target: self.source.target.clone(), path: tree.path.as_str().into() }
    }

    fn removable(&self, app: &App, tree: &Worktree) -> bool {
        !tree.main && self.destination(app, tree).is_some_and(|copy| !holds(&copy, &self.source))
    }

    fn removal_rows(&self, app: &App, tree: &Worktree, action: impl Fn(Step) -> Action, rows: &mut Vec<Item>) {
        let l = app.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let copy = self.copy(tree);
        let chats = app.chats.values().filter(|c| holds(&copy, &c.meta.root)).collect::<Vec<_>>();
        if let Some(user) = chats.iter().find(|c| c.status.connection.is_some() || c.pending.is_some() || c.using_resources()) {
            rows.push(Item::new(say("A chat is connected to this folder. Close it first.", "К этой папке подключён чат. Сначала закройте его."), Action::Disabled));
            rows.push(Item::new(user.title(l), Action::Disabled));
            return;
        }
        utility::lines(
            rows,
            if tree.incomplete {
                say(
                    "Only files written by Git will be deleted. Syntra refuses if anything was changed or added. If Git is still creating this copy elsewhere, wait for it. A branch stays in the repository.",
                    "Будут удалены только файлы, записанные Git. Если что-то изменено или добавлено, Syntra откажется. Если Git ещё создаёт эту копию в другом окне, дождитесь его. Ветка останется в репозитории.",
                )
            } else {
                say(
                    "Syntra refuses if there are uncommitted or new files, or commits found nowhere else. Files ignored by Git, such as build output and .env, will be deleted. The branch stays in the repository.",
                    "Syntra откажется, если есть незакоммиченные или новые файлы либо коммиты, которых больше нигде нет. Файлы, которые Git игнорирует, например сборка и .env, будут удалены. Ветка останется в репозитории.",
                )
            },
        );
        if !chats.is_empty() {
            rows.push(Item::new(say("Chats that will lose this folder", "Чаты, которые потеряют эту папку"), Action::Disabled).value(&chats.len().to_string()));
        }
        rows.push(Item::new(say("Delete this folder", "Удалить эту папку"), action(Step::Delete)));
    }

    fn destination(&self, app: &App, tree: &Worktree) -> Option<TargetPath> {
        let path = &tree.path;
        if path.is_empty() || path.len() > 8192 || path.chars().any(char::is_control) || path.replace('\\', "/").starts_with("//") {
            return None;
        }
        if self.source.target.is_local() && !std::path::Path::new(path).is_absolute() {
            return None;
        }
        let root = picked_path(&app.targets, self.source.target.clone(), path).ok()?;
        (root.target == self.source.target && root.path.as_ref() == path).then_some(root)
    }

    pub(super) fn rows(&self, app: &App, field: u64) -> Vec<Item> {
        let l = app.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let Some(project) = self.owner(app) else { return vec![Item::new(l.t(L::TreeSource), Action::Dismiss)] };
        let mut rows = vec![Item::new(format!("{} · {}", project.name, l.target(&self.source.target)), Action::Disabled).decor(Decor::Heading), Item::new(self.source.path.as_ref(), Action::Disabled).help(self.source.path.as_ref()).decor(Decor::Footnote)];
        let linked = |tree: &Worktree| project.workspaces.iter().any(|w| w.root.target == self.source.target && w.root.path.as_ref() == tree.path);
        let reference = |tree: &Worktree| {
            let hash = tree.head.get(..10).unwrap_or(&tree.head);
            format!("{} · {hash}", tree.branch.as_deref().unwrap_or("HEAD"))
        };
        let action = |step| Action::Worktree(field, step);
        let connected = say("Connected", "Подключена");
        match &self.stage {
            Stage::Reading(..) => rows.push(Item::new(l.t(L::Checking), Action::Disabled)),
            Stage::Failed(reason) => rows.push(Item::new(l.t(*reason), Action::Disabled).help(l.t(*reason))),
            Stage::Listed(trees) => {
                if trees.is_empty() {
                    rows.push(Item::new(say("No working copies found", "Рабочие копии не найдены"), Action::Disabled));
                }
                for (i, tree) in trees.iter().enumerate() {
                    let info = reference(tree);
                    let known = linked(tree);
                    if tree.incomplete {
                        let running = app.creating_copy();
                        let choose = if running || !self.removable(app, tree) { Action::Disabled } else { action(Step::Pick(i)) };
                        rows.push(Item::new(tree.path.as_str(), choose).value(say("Incomplete", "Не завершена")).help(format!("{}\n{info}", tree.path)));
                        continue;
                    }
                    if !known && self.destination(app, tree).is_none() {
                        rows.push(Item::new(tree.path.as_str(), Action::Disabled).value(say("Unsupported path", "Неверный путь")).tip(l.t(L::TreePath)));
                        continue;
                    }
                    let choose = if known && !self.removable(app, tree) { Action::Disabled } else { action(Step::Pick(i)) };
                    let label = if known { connected } else { &info };
                    rows.push(Item::new(tree.path.as_str(), choose).value(label).help(format!("{}\n{info}", tree.path)));
                }
            }
            Stage::Confirm(tree) | Stage::Saving(tree) => {
                rows.push(Item::new(reference(tree), Action::Disabled).decor(Decor::Heading));
                rows.push(Item::new(tree.path.as_str(), Action::Disabled).help(&tree.path));
                if tree.incomplete {
                    utility::lines(
                        &mut rows,
                        say("Git has not finished this copy, so files are missing. It cannot be connected: an agent would treat them as deleted.", "Git не закончил эту копию, часть файлов отсутствует. Подключить её нельзя: агент примет эти файлы за удалённые."),
                    );
                } else if linked(tree) {
                    rows.push(Item::new(connected, Action::Disabled));
                } else if matches!(self.stage, Stage::Saving(_)) && app.folders.iter().any(|f| f.project == Some(self.project) && f.root.target == self.source.target && f.root.path.as_ref() == tree.path) {
                    rows.push(Item::new(say("Waiting for registration", "Ожидание регистрации"), Action::Disabled));
                } else {
                    rows.push(Item::new(say("Files and the current chat will stay unchanged.", "Файлы и текущий чат останутся без изменений."), Action::Disabled).decor(Decor::Footnote));
                    rows.push(Item::new(l.t(L::ExistingTree), action(Step::Connect)));
                }
                if matches!(self.stage, Stage::Confirm(_)) && self.removable(app, tree) {
                    rows.push(Item::new(say("Remove from disk…", "Удалить с диска…"), action(Step::Remove)));
                }
            }
            Stage::Remove(tree) => {
                rows.push(Item::new(tree.path.as_str(), Action::Disabled).value(&reference(tree)).help(&tree.path));
                self.removal_rows(app, tree, action, &mut rows);
            }
            Stage::Removing(_, tree) => {
                rows.push(Item::new(tree.path.as_str(), Action::Disabled).help(&tree.path));
                rows.push(Item::new(say("Removing…", "Удаляю…"), Action::Disabled));
            }
        }
        if !matches!(self.stage, Stage::Reading(..) | Stage::Removing(..)) {
            rows.push(Item::new(l.t(L::Refresh), action(Step::Browse(self.project, self.source.clone()))));
        }
        rows.push(Item::new(l.t(L::Close), Action::Dismiss));
        rows
    }
}

impl App {
    pub(super) fn worktree_action(&mut self, field: u64, step: Step) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field) else { return };
        let action = Action::Worktree(field, step.clone());
        if !self.entries(p).iter().any(|i| i.action == action) {
            return;
        }
        let request = token();
        let (view, query) = match step {
            Step::Browse(project, source) => (Browser { project, source, stage: Stage::Reading(request, None) }, GitQuery::Worktrees),
            Step::Pick(i) => {
                let Panel::Worktrees(browser) = &p.kind else { return };
                let Stage::Listed(trees) = &browser.stage else { return };
                let Some(tree) = trees.get(i) else { return };
                let view = Browser { project: browser.project, source: browser.source.clone(), stage: Stage::Confirm(tree.clone()) };
                self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
                return;
            }
            Step::Remove => {
                let Panel::Worktrees(browser) = &p.kind else { return };
                let Stage::Confirm(tree) = &browser.stage else { return };
                let view = Browser { project: browser.project, source: browser.source.clone(), stage: Stage::Remove(tree.clone()) };
                self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
                return;
            }
            Step::Delete => {
                self.delete_worktree(request);
                return;
            }
            Step::Connect => {
                let Panel::Worktrees(browser) = &p.kind else { return };
                let (Stage::Confirm(tree) | Stage::Saving(tree)) = &browser.stage else { return };
                let view = Browser { project: browser.project, source: browser.source.clone(), stage: Stage::Reading(request, Some(tree.clone())) };
                (view, GitQuery::VerifyWorktree(tree.clone()))
            }
        };
        if view.owner(self).is_none() {
            self.error(self.lang().t(L::TreeSource));
            return;
        }
        self.effects.push(Effect::ReadGit { request, root: view.source.clone(), query });
        self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
    }

    fn delete_worktree(&mut self, request: u64) {
        let Some(Panel::Worktrees(browser)) = self.popup.as_ref().map(|p| &p.kind) else { return };
        let Stage::Remove(tree) = &browser.stage else { return };
        if self.copy_operation() {
            self.error(self.lang().t(L::CopyBusy));
            return;
        }
        if browser.owner(self).is_none() || !browser.removable(self, tree) {
            self.error(self.lang().t(L::TreeSource));
            return;
        }
        let removal = Removal { request, project: browser.project, source: browser.source.clone(), tree: tree.clone() };
        let view = Browser { project: removal.project, source: removal.source.clone(), stage: Stage::Removing(request, tree.clone()) };
        let operation = syntra_core::command::Utility::RemoveWorktree(tree.clone());
        self.effects.push(Effect::Utility { request, root: removal.source.clone(), provider: self.settings.preferred, profile: Default::default(), operation });
        self.utilities.removal = Some(removal);
        self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
    }

    pub(super) fn worktree_removed(&mut self, result: Result<Arc<str>, String>) {
        let Some(removal) = self.utilities.removal.take() else { return };
        let l = self.lang();
        let shown = matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::Worktrees(view)) if matches!(view.stage, Stage::Removing(id, _) if id == removal.request));
        if result.is_ok() {
            let copy = TargetPath { target: removal.source.target.clone(), path: removal.tree.path.as_str().into() };
            let workspace = self.projects.iter().find(|p| p.id == removal.project).and_then(|p| p.workspaces.iter().find(|w| w.root == copy)).map(|w| w.id);
            if let Some(workspace) = workspace.filter(|id| !self.chats.values().any(|c| c.meta.workspace == *id)) {
                self.effects.push(Effect::RemoveWorkspace { project: removal.project, workspace });
            }
        }
        if shown {
            let request = token();
            let view = Browser { project: removal.project, source: removal.source.clone(), stage: Stage::Reading(request, None) };
            self.effects.push(Effect::ReadGit { request, root: removal.source, query: GitQuery::Worktrees });
            self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
        }
        match result {
            Ok(_) => self.error(if l.0 { "Рабочая копия удалена" } else { "Working copy removed" }),
            Err(detail) => self.error(l.pick(&detail)),
        }
    }

    pub(super) fn worktree_result(&mut self, request: u64, data: Option<GitData>, reason: Option<String>) {
        let Some(Panel::Worktrees(browser)) = self.popup.as_ref().map(|p| &p.kind) else { return };
        let Stage::Reading(id, wanted) = &browser.stage else { return };
        if request != *id {
            return;
        }
        let Some(project) = browser.owner(self) else { return };
        let stage = match (wanted, data) {
            (None, Some(GitData::Worktrees(trees))) if trees.len() <= 128 => Stage::Listed(trees),
            (Some(selected), Some(GitData::Verified(tree))) if selected == &tree && self.folders.len() < 64 => {
                let Some(root) = browser.destination(self, &tree) else {
                    self.popup = None;
                    self.error(self.lang().t(L::TreePath));
                    return;
                };
                let parent = Some(browser.project);
                if !project.workspaces.iter().any(|w| w.root == root) && !self.folders.iter().any(|f| f.project == parent && f.root == root) {
                    self.effects.push(Effect::AddWorkspace { project: parent, target: root.target.clone(), path: root.path.to_string() });
                    self.folders.push_back(PendingFolder { project: parent, session: None, root, deadline: Instant::now() + Duration::from_secs(30) });
                }
                Stage::Saving(tree)
            }
            (None, Some(GitData::Worktrees(_))) => Stage::Failed(L::TreeLimit),
            (None, _) => Stage::Failed(L::TreeList),
            (Some(selected), Some(GitData::Verified(tree))) if selected != &tree => Stage::Failed(L::TreeChanged),
            (Some(_), Some(GitData::Verified(_))) => Stage::Failed(L::FolderBusy),
            (Some(_), _) => Stage::Failed(L::TreeVerify),
        };
        let view = Browser { project: browser.project, source: browser.source.clone(), stage };
        self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
        if let Some(message) = reason {
            self.error(message);
        }
    }
}
