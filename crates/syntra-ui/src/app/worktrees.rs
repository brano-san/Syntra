use super::*;
use syntra_core::git::{GitData, GitQuery, WorkingCopy, Worktree};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Browse(ProjectId, TargetPath),
    Pick(usize),
    Connect,
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Reading(u64, Option<WorkingCopy>),
    Listed(Vec<WorkingCopy>),
    Confirm(WorkingCopy),
    Saving(WorkingCopy),
    Failed(L),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Browser {
    project: ProjectId,
    source: TargetPath,
    main: Option<String>,
    stage: Stage,
}

impl Browser {
    fn owner<'a>(&self, app: &'a App) -> Option<&'a Project> {
        if app.closing || !app.targets.contains(&self.source.target) {
            return None;
        }
        app.projects.iter().find(|p| p.id == self.project && !p.archived && p.workspaces.iter().any(|w| w.root == self.source))
    }

    fn with(&self, stage: Stage) -> Self {
        Self { stage, ..self.clone() }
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
                for (i, copy) in trees.iter().enumerate() {
                    let tree = &copy.tree;
                    let info = reference(tree);
                    let known = linked(tree);
                    if copy.incomplete {
                        let choose = if app.creating_copy() { Action::Disabled } else { action(Step::Pick(i)) };
                        rows.push(Item::new(tree.path.as_str(), choose).value(say("Incomplete", "Не завершена")).help(format!("{}\n{info}", tree.path)));
                        continue;
                    }
                    if !known && self.destination(app, tree).is_none() {
                        rows.push(Item::new(tree.path.as_str(), Action::Disabled).value(say("Unsupported path", "Неверный путь")).tip(l.t(L::TreePath)));
                        continue;
                    }
                    let choose = if known && copy.main { Action::Disabled } else { action(Step::Pick(i)) };
                    let label = if known { connected } else { &info };
                    rows.push(Item::new(tree.path.as_str(), choose).value(label).help(format!("{}\n{info}", tree.path)));
                }
            }
            Stage::Confirm(copy) | Stage::Saving(copy) => {
                let tree = &copy.tree;
                rows.push(Item::new(reference(tree), Action::Disabled).decor(Decor::Heading));
                rows.push(Item::new(tree.path.as_str(), Action::Disabled).help(&tree.path));
                if copy.incomplete {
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
                if !copy.main {
                    app.own_removal_rows(&self.source.target, self.main.as_deref().unwrap_or(&self.source.path), &tree.path, (copy.incomplete, copy.locked), &mut rows);
                }
            }
        }
        if !matches!(self.stage, Stage::Reading(..)) {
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
            Step::Browse(project, source) => (Browser { project, source, main: None, stage: Stage::Reading(request, None) }, GitQuery::Copies),
            Step::Pick(i) => {
                let Panel::Worktrees(browser) = &p.kind else { return };
                let Stage::Listed(trees) = &browser.stage else { return };
                let Some(tree) = trees.get(i) else { return };
                let view = browser.with(Stage::Confirm(tree.clone()));
                self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
                return;
            }
            Step::Connect => {
                let Panel::Worktrees(browser) = &p.kind else { return };
                let (Stage::Confirm(tree) | Stage::Saving(tree)) = &browser.stage else { return };
                let view = browser.with(Stage::Reading(request, Some(tree.clone())));
                (view, GitQuery::VerifyWorktree(tree.tree.clone()))
            }
        };
        if view.owner(self).is_none() {
            self.error(self.lang().t(L::TreeSource));
            return;
        }
        self.effects.push(Effect::ReadGit { request, root: view.source.clone(), query });
        self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
    }

    pub(super) fn worktree_result(&mut self, request: u64, data: Option<GitData>, reason: Option<String>) {
        let Some(Panel::Worktrees(browser)) = self.popup.as_ref().map(|p| &p.kind) else { return };
        let Stage::Reading(id, wanted) = &browser.stage else { return };
        if request != *id {
            return;
        }
        let Some(project) = browser.owner(self) else { return };
        let main = match &data {
            Some(GitData::Copies { copies, .. }) => copies.iter().find(|copy| copy.main).map(|copy| copy.tree.path.clone()),
            _ => browser.main.clone(),
        };
        let stage = match (wanted, data) {
            (None, Some(GitData::Copies { copies, .. })) if copies.len() <= 128 => Stage::Listed(copies),
            (Some(selected), Some(GitData::Verified(tree))) if selected.tree == tree && self.folders.len() < 64 => {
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
                Stage::Saving(selected.clone())
            }
            (None, Some(GitData::Copies { .. })) => Stage::Failed(L::TreeLimit),
            (None, _) => Stage::Failed(L::TreeList),
            (Some(selected), Some(GitData::Verified(tree))) if selected.tree != tree => Stage::Failed(L::TreeChanged),
            (Some(_), Some(GitData::Verified(_))) => Stage::Failed(L::FolderBusy),
            (Some(_), _) => Stage::Failed(L::TreeVerify),
        };
        let view = Browser { main, ..browser.with(stage) };
        self.show(Panel::Worktrees(Arc::new(view)), Rect::default());
        if let Some(message) = reason {
            self.error(message);
        }
    }
}
