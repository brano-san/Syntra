use super::*;
use super::super::worktrees::Step;
use syntra_core::git::{GitData, GitQuery, WorkingCopy, Worktree, COPY_CONFLICT, COPY_FAILED, COPY_UNFINISHED};

fn click_tree(a: &mut App, step: Step) {
    let p = a.popup.as_ref().unwrap();
    let action = Action::Worktree(p.field, step);
    assert!(a.entries(p).iter().any(|i| i.action == action));
    a.run(action, Rect::default(), &mut Window::default());
}

fn copy(tree: &Worktree) -> WorkingCopy {
    WorkingCopy { tree: tree.clone(), incomplete: false, main: false, locked: false }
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
        apply_all(&mut a);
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
            apply_all(&mut a);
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

fn unstarted(a: &mut App) -> (SessionId, SessionId) {
    let owner = a.current().unwrap();
    key(a, &mut Window::default(), Key::Char('t'), Mods::CTRL);
    let id = a.current().unwrap();
    a.event(Event::Text("Первая задача".into()), &mut Window::default());
    a.take_effects();
    (id, owner)
}

fn find_root(a: &mut App, root: &str) {
    let effects = a.take_effects();
    let [Effect::ReadGit { request, query: GitQuery::Copies, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    a.update(Update::GitData { request: *request, data: Ok(GitData::Copies { root: root.into(), copies: vec![] }) });
    a.drain();
}

fn create(a: &mut App, id: SessionId, name: &str) -> u64 {
    a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
    find_root(a, if cfg!(windows) { "D:\\Projects\\Syntra" } else { "/Projects/Syntra" });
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
    assert_eq!(a.notification_host.toast.as_ref().unwrap().0, syntra_core::phrase::pick(syntra_core::git::COPY_CANCELLED, true));
    assert!(!a.creating_copy());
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
    find_root(&mut a, &source.path);
    a.run_utility(a.popup.as_ref().unwrap().field);
    let effects = a.take_effects();
    let [Effect::Utility { request, operation: Utility::Worktree(_), .. }] = effects.as_slice() else { panic!() };
    a.utility_result(*request, Err(String::new()));
    assert!(a.notification_host.toast.as_ref().unwrap().0.contains("Git"));
    dispatch(&mut a);
    a.take_effects();
    let path = if cfg!(windows) { "D:/Projects/Syntra-test" } else { "/Projects/Syntra-test" };
    let tree = Worktree { path: path.into(), branch: None, head: "a".repeat(40) };
    load(&mut a, &source, project, &tree);
    let request = verify(&mut a, &source, &tree);
    a.update(Update::GitData { request, data: Err("Git is missing".into()) });
    a.drain();
    assert_eq!(a.notification_host.toast.as_ref().unwrap().0, "Git is missing");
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

fn names(a: &App) -> Vec<String> {
    let popup = a.popup.as_ref().unwrap();
    a.entries(popup).iter().map(|i| i.name.to_string()).collect()
}

fn commands(a: &App) -> Vec<String> {
    let popup = a.popup.as_ref().unwrap();
    a.entries(popup).iter().filter_map(|i| if let Action::CopyCommand(command) = &i.action { Some(command.clone()) } else { None }).collect()
}

fn opened(a: &mut App, path: &str) {
    let popup = a.popup.as_ref().unwrap();
    let action = a.entries(popup).iter().find(|i| matches!(i.action, Action::OpenCopy(_))).unwrap().action.clone();
    a.run(action, Rect::default(), &mut Window::default());
    assert!(a.popup.is_some());
    let effects = a.take_effects();
    assert!(matches!(effects.as_slice(), [Effect::OpenResource { path: opened, action: OpenAction::Open, .. }] if opened == path), "{effects:?}");
}

#[test]
fn copies_offer_the_folder_and_the_users_own_git_command_but_never_removal() {
    let mut a = scene(1);
    assert!(!a.settings.chat_copies);
    let (_, project, source, tree) = local(&a);
    let main = WorkingCopy { main: true, ..copy(&Worktree { path: source.path.to_string(), ..tree.clone() }) };
    let quoted = |args: &str, path: &str| format!("git -C '{}' worktree {args} '{path}'", source.path);
    for (incomplete, locked) in [(false, false), (true, false), (true, true)] {
        browse(&mut a, &source, project, vec![main.clone(), WorkingCopy { incomplete, locked, ..copy(&tree) }]);
        assert_eq!(steps(&a).iter().filter(|s| matches!(s, Step::Pick(_))).collect::<Vec<_>>(), [&Step::Pick(1)]);
        if incomplete {
            assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == tree.path && i.value.as_deref() == Some("Не завершена")));
        }
        click_tree(&mut a, Step::Pick(1));
        assert_eq!(steps(&a).contains(&Step::Connect), !incomplete);
        let mut expected = vec![quoted("remove", &tree.path)];
        if locked {
            expected.insert(0, quoted("unlock", &tree.path));
        }
        if incomplete {
            expected.push(format!("git -C '{}' worktree prune", source.path));
        }
        assert_eq!(commands(&a), expected);
        assert!(!commands(&a).iter().any(|command| command.contains("force") || command.contains(" -f")));
        opened(&mut a, &tree.path);
        a.popup = None;
    }
}

#[test]
fn commands_for_wsl_and_unusual_paths_are_quoted_for_the_shell_that_runs_them() {
    let mut a = scene(2);
    let id = a.chats.values().find(|c| !c.meta.root.target.is_local() && a.layout.session_tab(c.meta.id).is_some()).unwrap().meta.id;
    a.layout.activate(a.layout.session_tab(id).unwrap()).unwrap();
    let (project, source) = (a.chats[&id].meta.project, a.chats[&id].meta.root.clone());
    let Target::Wsl(wsl) = source.target.clone() else { panic!() };
    let mut tree = Worktree { path: "/home/dev/it's $HOME; new".into(), head: "a".repeat(40), branch: None };
    browse(&mut a, &source, project, vec![copy(&tree)]);
    click_tree(&mut a, Step::Pick(0));
    let path = "'/home/dev/it''s $HOME; new'";
    assert_eq!(commands(&a), [format!("wsl.exe -d '{}' -u '{}' --exec git -C '{}' worktree remove {path}", wsl.distro, wsl.user, source.path)]);
    a.popup = None;
    tree.path = "/home/dev/a\"b".into();
    browse(&mut a, &source, project, vec![copy(&tree)]);
    click_tree(&mut a, Step::Pick(0));
    assert!(commands(&a).is_empty());
    assert!(names(&a).iter().any(|name| name == "git worktree remove"));
}

#[test]
fn a_new_copy_is_offered_in_the_project_menu_only_with_the_setting() {
    let mut a = scene(1);
    let (chat, _) = unstarted(&mut a);
    for enabled in [false, true] {
        a.settings.chat_copies = enabled;
        a.show(Panel::Select(chat, Selector::Project), Rect::default());
        assert_eq!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::NewCopy(chat)), enabled);
        a.popup = None;
    }
}

#[test]
fn creation_waits_for_the_real_folder_and_shows_why_it_is_unknown() {
    for named in [true, false] {
        let mut a = scene(1);
        let id = if named { unstarted(&mut a).0 } else { a.current().unwrap() };
        let open = |a: &mut App| {
            if named {
                a.run(Action::NewCopy(id), Rect::default(), &mut Window::default());
                a.event(Event::Text("topic".into()), &mut Window::default());
                a.refresh_choices();
            } else {
                assert!(a.dispatch_slash(id, &mut Window::default()));
            }
            let effects = a.take_effects();
            let [Effect::ReadGit { request, query: GitQuery::Copies, .. }] = effects.as_slice() else { panic!("{effects:?}") };
            *request
        };
        let root = a.chats[&id].meta.root.clone();
        a.navigation.stats.insert(root, Arc::new(syntra_core::git::GitStats { worktree: "/stale/cache".into(), ..Default::default() }));
        if !named {
            let c = a.chats.get_mut(&id).unwrap();
            c.meta.provider = ProviderKind::Codex;
            c.editor.insert("/worktree topic", false);
            a.take_effects();
        }
        let blocked = |a: &mut App| {
            let popup = a.popup.as_ref().unwrap();
            let field = popup.field;
            assert!(!a.entries(popup).iter().any(|i| matches!(i.action, Action::RunUtility(_)) || i.name.contains("…-")), "{:?}", names(a));
            a.run_utility(field);
            assert!(a.take_effects().is_empty() && a.popup.is_some());
        };
        let request = open(&mut a);
        assert!(names(&a).contains(&a.lang().t(L::Checking).to_owned()));
        blocked(&mut a);
        a.update(Update::GitData { request, data: Err("Git is missing".into()) });
        a.drain();
        assert!(names(&a).contains(&"Git is missing".to_owned()));
        blocked(&mut a);
        a.popup = None;
        let request = open(&mut a);
        let (top, expected) = if cfg!(windows) { ("D:\\Work\\app", "D:\\Work\\app-topic") } else { ("/work/app", "/work/app-topic") };
        a.update(Update::GitData { request, data: Ok(GitData::Copies { root: top.into(), copies: vec![] }) });
        a.drain();
        assert!(names(&a).contains(&expected.to_owned()));
        a.run_utility(a.popup.as_ref().unwrap().field);
        assert!(matches!(a.take_effects().as_slice(), [Effect::Utility { .. }]));
    }
}

#[test]
fn a_stopped_creation_names_the_copy_that_stays_on_disk() {
    let expected = local(&scene(1)).3.path;
    for (detail, unfinished) in [(COPY_UNFINISHED, true), (COPY_CONFLICT, true), (COPY_FAILED, false)] {
        let mut a = scene(1);
        let (id, owner) = unstarted(&mut a);
        let request = create(&mut a, id, "topic");
        a.run(Action::CancelCopy(request), Rect::default(), &mut Window::default());
        assert!(names(&a).join(" ").contains("останутся на диске"));
        a.take_effects();
        a.utility_result(request, Err(detail.into()));
        let shown = names(&a).join(" ");
        for part in syntra_core::phrase::pick(detail, true).split_whitespace().chain([expected.as_str(), "topic"]) {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert_eq!(steps(&a).iter().any(|step| matches!(step, Step::Browse(..))), !unfinished);
        assert_eq!(commands(&a).len(), if unfinished { 3 } else { 2 });
        assert!(commands(&a).iter().any(|command| command.contains(" worktree remove ") && command.ends_with(&format!("'{expected}'"))));
        opened(&mut a, &expected);
        assert!(a.folders.is_empty() && !a.creating_copy());
        a.popup = None;
        let request = create(&mut a, id, "topic");
        a.reveal(owner, None);
        a.utility_result(request, Err(detail.into()));
        let toast = &a.notification_host.toast.as_ref().unwrap().0;
        assert!(toast.ends_with(&expected), "{toast}");
    }
}
