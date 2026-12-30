use super::*;
use super::super::worktrees::Step;
use syntra_core::git::{GitData, GitQuery, Kept, WorkingCopy, Worktree};

fn click_tree(a: &mut App, step: Step) {
    let p = a.popup.as_ref().unwrap();
    let action = Action::Worktree(p.field, step);
    assert!(a.entries(p).iter().any(|i| i.action == action));
    a.run(action, Rect::default(), &mut Window::default());
}

fn copy(tree: &Worktree) -> WorkingCopy {
    WorkingCopy { tree: tree.clone(), incomplete: false, main: false, created: true }
}

fn load(a: &mut App, source: &TargetPath, project: ProjectId, selected: &Worktree) {
    click_tree(a, Step::Browse(project, source.clone()));
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root, query: GitQuery::Copies }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(root, source);
    let known = Worktree { path: root.path.to_string(), head: selected.head.clone(), branch: Some("main".into()) };
    a.update(Update::GitData { request: *request, data: Ok(GitData::Copies { root: root.path.to_string(), copies: vec![WorkingCopy { main: true, ..copy(&known) }, copy(selected)] }) });
    a.drain();
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(!rows.iter().any(|i| matches!(i.action, Action::Worktree(_, Step::Pick(0)))));
    assert!(rows.iter().any(|i| matches!(i.action, Action::Worktree(_, Step::Pick(1)))));
}

fn verify(a: &mut App, source: &TargetPath, selected: &Worktree) -> u64 {
    click_tree(a, Step::Pick(1));
    click_tree(a, Step::Connect);
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root, query: GitQuery::VerifyWorktree(tree) }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(root, source);
    assert_eq!(selected, tree);
    *request
}

#[test]
fn existing_worktree_requires_current_project_target_and_explicit_revalidation() {
    for cancel in [false, true] {
        let mut a = scene(2);
        let id = a.chats.values().find(|c| !c.meta.root.target.is_local() && a.layout.session_tab(c.meta.id).is_some()).unwrap().meta.id;
        a.layout.activate(a.layout.session_tab(id).unwrap()).unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        let project = c.meta.project;
        let source = c.meta.root.clone();
        assert!(!source.target.is_local());
        c.editor.insert("draft", false);
        a.take_effects();
        a.show(Panel::Project(project), Rect::default());
        let selected = Worktree { path: "/home/dev/Syntra review".into(), head: "a".repeat(40), branch: Some("review".into()) };
        load(&mut a, &source, project, &selected);
        let request = verify(&mut a, &source, &selected);
        if cancel {
            a.run(Action::Dismiss, Rect::default(), &mut Window::default());
        }
        let reply = || Update::GitData { request, data: Ok(GitData::Verified(selected.clone())) };
        a.update(reply());
        a.update(reply());
        a.drain();
        let effects = a.take_effects();
        if cancel {
            assert!(effects.is_empty());
        } else {
            assert!(matches!(effects.as_slice(), [Effect::AddWorkspace { project: Some(p), target, path }] if *p == project && target == &source.target && path == &selected.path));
            let mut pr = a.projects.iter().find(|p| p.id == project).unwrap().clone();
            let workspace = WorkspaceId::fresh();
            pr.workspaces.push(Workspace { id: workspace, root: TargetPath { target: source.target.clone(), path: selected.path.clone().into() } });
            a.update(Update::Project(pr));
            a.update(Update::WorkspaceAdded { project, workspace });
            a.drain();
            assert!(a.folders.is_empty());
            assert!(!a.entries(a.popup.as_ref().unwrap()).iter().any(|i| matches!(i.action, Action::Worktree(_, Step::Connect))));
        }
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
        assert_eq!(a.chats[&id].meta.root, source);
    }
}

fn browse(a: &mut App, source: &TargetPath, project: ProjectId, copies: Vec<WorkingCopy>) {
    if !matches!(a.popup.as_ref().map(|p| &p.kind), Some(Panel::Worktrees(_))) {
        a.show(Panel::Project(project), Rect::default());
        click_tree(a, Step::Browse(project, source.clone()));
    }
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::ReadGit { request, query: GitQuery::Copies, .. } = e { Some(request) } else { None }).unwrap();
    a.update(Update::GitData { request, data: Ok(GitData::Copies { root: source.path.to_string(), copies }) });
    a.drain();
}

fn steps(a: &App) -> Vec<Step> {
    a.popup.as_ref().unwrap().entries.iter().filter_map(|i| if let Action::Worktree(_, step) = &i.action { Some(step.clone()) } else { None }).collect()
}

fn local(a: &App) -> (SessionId, ProjectId, TargetPath, Worktree) {
    let c = &a.chats[&a.current().unwrap()];
    let path = if cfg!(windows) { "D:\\Projects\\Syntra-topic" } else { "/Projects/Syntra-topic" };
    (c.meta.id, c.meta.project, c.meta.root.clone(), Worktree { path: path.into(), head: "a".repeat(40), branch: Some("topic".into()) })
}

#[test]
fn an_unfinished_copy_is_explained_and_can_only_be_removed() {
    let mut a = scene(1);
    a.settings.chat_copies = true;
    let (_, project, source, tree) = local(&a);
    let part = WorkingCopy { incomplete: true, ..copy(&tree) };
    browse(&mut a, &source, project, vec![part.clone()]);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == part.tree.path && i.value.as_deref() == Some("Не завершена")));
    click_tree(&mut a, Step::Pick(0));
    assert!(!steps(&a).contains(&Step::Connect));
    click_tree(&mut a, Step::Remove);
    assert!(a.take_effects().is_empty());
    click_tree(&mut a, Step::Delete);
    let effects = a.take_effects();
    let [Effect::Utility { request, root, operation: Utility::RemoveWorktree(removed), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((root, removed), (&source, &part.tree));
    a.utility_result(*request, Err(Kept::Files.phrase().into()));
    let shown = &a.toast.as_ref().unwrap().0;
    assert!(shown.starts_with("Папка сохранена: в ней есть изменённые") && shown.ends_with(&part.tree.path), "{shown}");
    browse(&mut a, &source, project, vec![part]);
    assert!(!a.copy_operation());
}

#[test]
fn removal_waits_for_connected_chats_and_forgets_only_an_unused_folder() {
    let mut a = scene(1);
    a.settings.chat_copies = true;
    let (id, project, source, tree) = local(&a);
    let workspace = WorkspaceId::fresh();
    let folder = TargetPath { target: Target::Local, path: tree.path.as_str().into() };
    a.projects.iter_mut().find(|p| p.id == project).unwrap().workspaces.push(Workspace { id: workspace, root: folder.clone() });
    let main = WorkingCopy { main: true, ..copy(&Worktree { path: source.path.to_string(), ..tree.clone() }) };
    let other = a.chats.values().find(|c| c.meta.id != id).unwrap().meta.id;
    let previous = a.chats[&other].meta.clone();
    let chat = a.chats.get_mut(&other).unwrap();
    chat.meta.root = TargetPath { path: format!("{}/crates", tree.path.replace('\\', "/")).into(), ..folder };
    chat.meta.workspace = workspace;
    chat.status.connection = Some(ConnectionId::fresh());
    browse(&mut a, &source, project, vec![main, copy(&tree)]);
    assert_eq!(steps(&a).iter().filter(|s| matches!(s, Step::Pick(_))).collect::<Vec<_>>(), [&Step::Pick(1)]);
    click_tree(&mut a, Step::Pick(1));
    assert!(!steps(&a).contains(&Step::Connect));
    click_tree(&mut a, Step::Remove);
    if cfg!(windows) {
        assert!(!steps(&a).contains(&Step::Delete));
    }
    let chat = a.chats.get_mut(&other).unwrap();
    chat.status.connection = None;
    chat.status.turn = None;
    chat.workers = Workers::default();
    a.refresh_choices();
    if cfg!(windows) {
        assert!(!steps(&a).contains(&Step::Delete));
    }
    a.chats.get_mut(&other).unwrap().meta = previous;
    a.refresh_choices();
    click_tree(&mut a, Step::Delete);
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::Utility { request, operation: Utility::RemoveWorktree(_), .. } = e { Some(request) } else { None }).unwrap();
    assert!(a.utilities.blocks_restart());
    a.utility_result(request, Ok("".into()));
    assert!(a.effects.iter().any(|e| matches!(e, Effect::RemoveWorkspace { workspace: w, .. } if *w == workspace)));
    assert!(!a.utilities.blocks_restart());
}

#[test]
fn removal_is_offered_only_with_the_setting_and_for_copies_syntra_created() {
    let mut a = scene(1);
    assert!(!a.settings.chat_copies);
    let (id, project, source, tree) = local(&a);
    let created = copy(&tree);
    for (enabled, copy, offered) in [(false, created.clone(), false), (true, WorkingCopy { created: false, ..created.clone() }, false), (true, created.clone(), true)] {
        a.settings.chat_copies = enabled;
        browse(&mut a, &source, project, vec![copy]);
        click_tree(&mut a, Step::Pick(0));
        assert_eq!(steps(&a).contains(&Step::Remove), offered);
        a.popup = None;
    }
    a.settings.chat_copies = false;
    let foreign = WorkingCopy { created: false, incomplete: true, ..created };
    browse(&mut a, &source, project, vec![foreign]);
    click_tree(&mut a, Step::Pick(0));
    assert!(!steps(&a).contains(&Step::Remove));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name.contains("git worktree remove")));
    a.popup = None;
    let (chat, _) = unstarted(&mut a);
    assert_ne!(chat, id);
    for enabled in [false, true] {
        a.settings.chat_copies = enabled;
        a.show(Panel::Select(chat, Selector::Project), Rect::default());
        assert_eq!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::NewCopy(chat)), enabled);
        a.popup = None;
    }
}

fn unstarted(a: &mut App) -> (SessionId, SessionId) {
    let owner = a.current().unwrap();
    key(a, &mut Window::default(), Key::Char('t'), Mods::CTRL);
    let id = a.current().unwrap();
    a.event(Event::Text("Первая задача".into()), &mut Window::default());
    a.take_effects();
    (id, owner)
}

fn create(a: &mut App, id: SessionId, name: &str) -> u64 {
    a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
    a.take_effects();
    a.event(Event::Text(name.into()), &mut Window::default());
    a.refresh_choices();
    let popup = a.popup.as_ref().unwrap();
    assert!(popup.entries.iter().any(|i| i.name.ends_with(&format!("-{}", name.replace('/', "-")))));
    a.run_utility(popup.field);
    let effects = a.take_effects();
    let [Effect::Utility { request, operation: Utility::WorktreeBranch(branch), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(branch, name);
    *request
}

#[test]
fn a_named_copy_takes_only_the_unstarted_chat_and_keeps_its_draft() {
    for started in [false, true] {
        let mut a = scene(1);
        let (id, owner) = unstarted(&mut a);
        let source = a.chats[&id].meta.root.clone();
        let project = a.chats[&id].meta.project;
        let request = create(&mut a, id, "feature/login");
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::CancelCopy(request)));
        if started {
            a.chats.get_mut(&id).unwrap().started = true;
        }
        let path = local(&a).3.path;
        a.utility_result(request, Ok(path.as_str().into()));
        assert!(matches!(a.take_effects().as_slice(), [Effect::AddWorkspace { project: Some(p), path: added, .. }] if *p == project && *added == path));
        let workspace = WorkspaceId::fresh();
        let mut known = a.projects.iter().find(|p| p.id == project).unwrap().clone();
        known.workspaces.push(Workspace { id: workspace, root: TargetPath { target: Target::Local, path: path.as_str().into() } });
        a.update(Update::Project(known));
        a.update(Update::WorkspaceAdded { project, workspace });
        a.drain();
        assert_eq!(a.chats[&id].meta.root.path.as_ref(), if started { source.path.as_ref() } else { path.as_str() });
        assert_eq!(a.chats[&owner].meta.root, source);
        assert_eq!(a.chats[&id].editor.draft.text, "Первая задача");
        assert!(a.folders.is_empty());
    }
}

#[test]
fn a_running_copy_can_be_reopened_and_cancelled_once() {
    let mut a = scene(1);
    let (id, _) = unstarted(&mut a);
    a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
    a.take_effects();
    a.event(Event::Text("a..b".into()), &mut Window::default());
    a.run_utility(a.popup.as_ref().unwrap().field);
    assert!(a.take_effects().is_empty() && a.popup.is_some());
    a.run(Action::Dismiss, Rect::default(), &mut Window::default());
    let request = create(&mut a, id, "topic");
    a.run(Action::Dismiss, Rect::default(), &mut Window::default());
    a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
    for _ in 0..2 {
        a.run(Action::CancelCopy(request), Rect::default(), &mut Window::default());
    }
    assert_eq!(a.take_effects(), [Effect::CancelUtility(request)]);
    a.utility_result(request, Err(syntra_core::git::COPY_CANCELLED.into()));
    assert!(a.popup.is_none() && a.folders.is_empty());
    assert_eq!(a.toast.as_ref().unwrap().0, syntra_core::phrase::pick(syntra_core::git::COPY_CANCELLED, true));
    assert!(!a.copy_operation());
}

#[test]
fn lost_creation_reply_offers_manual_recovery_without_repeating_checkout() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    let source = c.meta.root.clone();
    let project = c.meta.project;
    c.meta.provider = ProviderKind::Codex;
    c.editor.insert("/worktree test", false);
    a.take_effects();
    let dispatch = |a: &mut App| assert!(a.dispatch_slash(id, &mut Window::default()));
    dispatch(&mut a);
    a.run_utility(a.popup.as_ref().unwrap().field);
    let effects = a.take_effects();
    let [Effect::Utility { request, operation: Utility::Worktree(_), .. }] = effects.as_slice() else { panic!() };
    a.utility_result(*request, Err(String::new()));
    assert!(a.toast.as_ref().unwrap().0.contains("Git"));
    dispatch(&mut a);
    let path = if cfg!(windows) { "D:/Projects/Syntra-test" } else { "/Projects/Syntra-test" };
    let tree = Worktree { path: path.into(), branch: None, head: "a".repeat(40) };
    load(&mut a, &source, project, &tree);
    let request = verify(&mut a, &source, &tree);
    a.update(Update::GitData { request, data: Err("Git is missing".into()) });
    a.drain();
    assert_eq!(a.toast.as_ref().unwrap().0, "Git is missing");
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.name == a.lang().t(L::TreeVerify)));
    assert!(a.take_effects().is_empty());
    load(&mut a, &source, project, &tree);
    let request = verify(&mut a, &source, &tree);
    a.update(Update::GitData { request, data: Ok(GitData::Verified(tree)) });
    a.drain();
    assert!(matches!(a.take_effects().as_slice(), [Effect::AddWorkspace { project: Some(p), target: Target::Local, path: added }] if *p == project && added == path));
    a.folders.front_mut().unwrap().deadline = Instant::now();
    frame(&mut a, 1280.);
    a.take_effects();
    click_tree(&mut a, Step::Connect);
    let effects = a.take_effects();
    let [Effect::ReadGit { query: GitQuery::VerifyWorktree(tree), request, .. }] = effects.as_slice() else { panic!() };
    a.update(Update::GitData { request: *request, data: Ok(GitData::Verified(tree.clone())) });
    a.drain();
    assert!(matches!(a.take_effects().as_slice(), [Effect::AddWorkspace { project: Some(p), target: Target::Local, path: added }] if *p == project && added == path));
}

#[test]
fn a_saved_draft_moves_with_the_chat_and_the_dialog_says_so() {
    let mut a = scene(1);
    let (id, _) = unstarted(&mut a);
    let project = a.chats[&id].meta.project;
    assert!(a.persist(id));
    a.take_effects();
    let request = create(&mut a, id, "topic");
    let path = local(&a).3.path;
    a.utility_result(request, Ok(path.as_str().into()));
    let workspace = WorkspaceId::fresh();
    let mut known = a.projects.iter().find(|p| p.id == project).unwrap().clone();
    known.workspaces.push(Workspace { id: workspace, root: TargetPath { target: Target::Local, path: path.as_str().into() } });
    a.update(Update::Project(known));
    a.update(Update::WorkspaceAdded { project, workspace });
    a.drain();
    let moved = a.current().unwrap();
    assert_ne!(moved, id);
    assert_eq!((a.chats[&moved].meta.root.path.as_ref(), a.chats[&moved].editor.draft.text.as_str()), (path.as_str(), "Первая задача"));
    let popup = a.popup.as_ref().unwrap();
    assert!(a.entries(popup).iter().any(|i| i.name == "Готово. Чат теперь работает в копии."), "{:?}", a.entries(popup).iter().map(|i| i.name.clone()).collect::<Vec<_>>());
}

#[test]
fn the_new_folder_is_known_without_git_statistics_and_named_when_it_is_kept() {
    let mut a = scene(1);
    a.settings.git_stats = false;
    a.navigation.stats.clear();
    let (id, _) = unstarted(&mut a);
    a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root, query: GitQuery::Copies }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(root, &a.chats[&id].meta.root);
    let (top, expected) = if cfg!(windows) { ("D:\\Work\\app", "D:\\Work\\app-topic") } else { ("/work/app", "/work/app-topic") };
    a.update(Update::GitData { request: *request, data: Ok(GitData::Copies { root: top.into(), copies: vec![] }) });
    a.drain();
    a.event(Event::Text("topic".into()), &mut Window::default());
    a.refresh_choices();
    let popup = a.popup.as_ref().unwrap();
    assert!(popup.entries.iter().any(|i| i.name == expected), "{:?}", popup.entries.iter().map(|i| i.name.clone()).collect::<Vec<_>>());
    a.run_utility(popup.field);
    let effects = a.take_effects();
    let [Effect::Utility { request, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    a.run(Action::CancelCopy(*request), Rect::default(), &mut Window::default());
    a.utility_result(*request, Err(Kept::Files.phrase().into()));
    let shown = &a.toast.as_ref().unwrap().0;
    assert!(shown.starts_with("Создание остановлено. Папка сохранена:") && shown.ends_with(expected), "{shown}");
}
