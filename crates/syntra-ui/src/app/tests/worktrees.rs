use super::*;
use super::super::worktrees::Step;
use syntra_core::git::{GitData, GitQuery, Worktree};

fn click_tree(a: &mut App, step: Step) {
    let p = a.popup.as_ref().unwrap();
    let action = Action::Worktree(p.field, step);
    assert!(a.entries(p).iter().any(|i| i.action == action));
    a.run(action, Rect::default(), &mut Window::default());
}

fn load(a: &mut App, source: &TargetPath, project: ProjectId, selected: &Worktree) {
    click_tree(a, Step::Browse(project, source.clone()));
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root, query: GitQuery::Worktrees }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(root, source);
    let known = Worktree { path: root.path.to_string(), head: selected.head.clone(), branch: Some("main".into()) };
    a.update(Update::GitData { request: *request, data: Ok(GitData::Worktrees(vec![known, selected.clone()])) });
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
