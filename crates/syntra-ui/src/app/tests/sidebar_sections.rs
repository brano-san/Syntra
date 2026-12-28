use super::*;
use super::super::diff::Step;
use sidebar::{Entry, Row, Section};
use syntra_core::git::{DiffLine, DiffSnapshot, GitData, GitFile, GitQuery, GitStats};
use syntra_core::session::PendingApproval;

fn focus(a: &mut App, cx: &mut Window, target: Action) {
    let node = a.surface.actions.iter().find(|(_, action, region)| action == &target && *region == Region::Sidebar).unwrap().0;
    a.event(Event::A11yFocus(node), cx);
}

#[test]
fn recent_shortcut_only_carries_selection_if_the_primary_row_is_hidden() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.chats.values().find(|c| c.persisted && !c.meta.pinned && c.meta.project == a.projects[0].id).unwrap().meta.id;
    a.run(Action::Reveal(id, None), Rect::default(), &mut cx);
    a.settings.sidebar.recent = true;
    a.settings.sidebar.recent_open = true;
    a.projects.truncate(1);
    for collapsed in [false, true] {
        a.projects[0].collapsed = collapsed;
        a.sidebar_dirty = true;
        frame(&mut a, 1280.);
        let selected = |action| {
            let node = a.surface.actions.iter().find(|(_, act, region)| *act == action && *region == Region::Sidebar).unwrap().0;
            a.surface.tree.nodes.iter().find(|n| n.id == node).unwrap().selected
        };
        assert_eq!(selected(Action::Shortcut(Section::Recent, id)), Some(collapsed));
        if !collapsed {
            assert_eq!(selected(Action::Reveal(id, None)), Some(true));
        }
    }
}

#[test]
fn project_git_counter_stays_put_as_actions_appear() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.projects[0].name = "Приложение".into();
    let project = a.projects[0].id;
    let folder = a.projects[0].workspaces[0].clone();
    let changes = Action::Open(Panel::Changes(folder.root.clone()));
    a.navigation.stats.insert(folder.root, Arc::new(GitStats { changed: 1, deletions: 157, ..Default::default() }));
    frame(&mut a, 1280.);
    let counter = button(&a, &changes);
    let row = button(&a, &Action::Expand(project));
    assert!(counter.right() > row.right() - 24.);
    a.event(Event::MouseMove { x: counter.x + 5., y: counter.y + 5., mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(counter, button(&a, &changes));
    let menu = button(&a, &Action::Open(Panel::Project(project)));
    let new = button(&a, &Action::NewIn(project, folder.id));
    assert!(new.w >= 23. && new.right() <= menu.x && menu.w >= 23. && menu.right() <= counter.x);
}

#[test]
fn pins_are_by_id_and_recency_tracks_openings_but_not_background_output() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let mut ids = a.chats.values().filter(|c| c.persisted && !c.meta.pinned).map(|c| c.meta.id).collect::<Vec<_>>();
    ids.sort_unstable();
    let (first, second) = (ids[0], ids[1]);
    let pin = a.settings.sidebar.pins[0];
    a.chats.get_mut(&first).unwrap().meta.title = a.chats[&second].meta.title.clone();
    frame(&mut a, 1280.);
    assert!(!a.sidebar_rows.contains(&Row::Heading(Section::Recent)));
    assert!(a.sidebar_rows.contains(&Row::Shortcut(Section::Pinned, pin)));
    for id in [first, second, first] {
        a.run(Action::Reveal(id, None), Rect::default(), &mut cx);
        frame(&mut a, 1280.);
    }
    assert_eq!(a.settings.sidebar.history, [first, second]);
    let rows = a.sidebar_rows.clone();
    a.chats.get_mut(&second).unwrap().meta.active_ms = i64::MAX;
    a.chats.get_mut(&second).unwrap().notice.fail();
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    assert_eq!(a.sidebar_rows, rows);
    focus(&mut a, &mut cx, Action::Reveal(second, None));
    key(&mut a, &mut cx, Key::Char('p'), Mods::CTRL);
    frame(&mut a, 1280.);
    assert_eq!(a.settings.sidebar.pins, [pin, second]);
    assert_eq!(a.current(), Some(first));
    let target = Action::Shortcut(Section::Pinned, second);
    focus(&mut a, &mut cx, target.clone());
    key(&mut a, &mut cx, Key::Up, Mods { shift: true, ..Mods::NONE });
    frame(&mut a, 1280.);
    assert_eq!(a.settings.sidebar.pins, [second, pin]);
    assert_eq!(a.focused, Some(target));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.current(), Some(second));
    assert_eq!(a.settings.sidebar.history, [second, first]);
    a.setting(Setting::Recent);
    frame(&mut a, 1280.);
    assert!(!a.sidebar_rows.contains(&Row::Heading(Section::Recent)));
    a.run(Action::Pin(second, false), Rect::default(), &mut cx);
    a.run(Action::Pin(pin, false), Rect::default(), &mut cx);
    frame(&mut a, 1280.);
    assert!(!a.sidebar_rows.contains(&Row::Heading(Section::Pinned)));
    a.setting(Setting::Recent);
    frame(&mut a, 1280.);
    assert!(a.sidebar_rows.contains(&Row::Shortcut(Section::Recent, second)));
}

#[test]
fn reordering_projects_neither_reloads_git_nor_touches_the_view_or_project_folder() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let old = a.active();
    a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    for project in &mut a.projects {
        project.collapsed = true;
    }
    frame(&mut a, 1280.);
    a.take_effects();
    let first = Action::Expand(a.projects[0].id);
    let last = Action::Expand(a.projects[2].id);
    let to = button(&a, &first);
    for cancel in [Event::CaptureLost, Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }] {
        drag(&mut a, &mut cx, last.clone(), to.x + 8., to.y + 2., Some(cancel));
        assert!(a.take_effects().is_empty());
        assert_eq!(a.projects[0].id, ProjectId(1));
    }
    drag(&mut a, &mut cx, last, to.x + 8., to.y + 2., None);
    frame(&mut a, 1280.);
    let ids = [ProjectId(3), ProjectId(1), ProjectId(2)];
    assert!(matches!(a.take_effects().as_slice(), [Effect::OrderProjects(order)] if order == &ids));
    assert!(a.projects.iter().map(|p| p.id).eq(ids));
    focus(&mut a, &mut cx, first);
    frame(&mut a, 1280.);
    assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Open(Panel::Project(ProjectId(1)))));
    a.run(Action::Reorder(Entry::Project(ProjectId(1)), true), Rect::default(), &mut cx);
    assert_eq!(a.projects[0].id, ProjectId(1));
    assert!(a.projects.iter().all(|p| p.collapsed));
    assert_eq!(a.active(), old);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
}

#[test]
fn pending_approvals_take_priority_and_background_queries_keep_their_own_ids() {
    let mut a = scene(3);
    a.settings.sidebar_open = true;
    let mut others = a.chats.values().filter(|c| c.persisted && c.status.turn.is_none()).map(|c| c.meta.id).collect::<Vec<_>>();
    others.sort_unstable();
    let permission = a.chats.values().find(|c| c.pending_label() == Some(L::NeedsPermission)).unwrap().meta.id;
    let question = others[0];
    let mut approval: PendingApproval = a.chats[&permission].status.approvals[0].clone();
    approval.request.subject = ApprovalSubject::Questions(vec![]);
    let status = SessionStatus { approvals: vec![approval], ..Default::default() };
    a.chats.get_mut(&question).unwrap().status = status;
    let failed = others[1];
    let done = others[2];
    a.chats.get_mut(&failed).unwrap().notice.fail();
    a.chats.get_mut(&done).unwrap().notice.status(&SessionStatus::default(), &SessionStatus { finished_turns: 1, last_outcome: Some(TurnOutcome::Completed), ..Default::default() }, Notifications::default());
    frame(&mut a, 1800.);
    let expected = a.navigation.working.clone();
    assert_eq!(expected[..3], [permission, question, failed]);
    assert_eq!(expected.last(), Some(&done));
    for id in &expected {
        if let Some(turn) = a.chats.get_mut(id).unwrap().status.turn.as_mut() {
            turn.started_ms = -(id.0 as i64);
        }
    }
    a.sidebar_dirty = true;
    frame(&mut a, 1800.);
    assert_eq!(a.navigation.working, expected);
    let card = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Working(permission)).unwrap().0;
    let help = a.surface.tree.nodes.iter().find(|n| n.id == card).unwrap().help.as_ref().unwrap();
    assert!(help.contains("Разрешения 1") && help.contains("Усилие") && !help.contains("cargo test"));
}

#[test]
fn operation_changes_keep_card_geometry_even_after_the_pointer_moves_away() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let mut state = SessionState::new(id, Resume { through: a.chats[&id].revision, next_block: a.chats[&id].blocks, ..Default::default() });
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    for event in [
        AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown },
        AgentEvent::OperationStarted { key: "cmd".into(), operation: Operation { invocation: None, kind: OperationKind::Command, title: "sensitive argument".into(), input: None, cwd: None, paths: vec![], background: false } },
    ] {
        state.apply(SessionEvent { session: id, connection, at_ms: now_ms(), scope: Scope::Foreground, event });
    }
    a.update(Update::Session(state.take_batch().unwrap()));
    frame(&mut a, 1280.);
    let card = button(&a, &Action::Working(id));
    let node = a.surface.tree.nodes.iter().find(|node| node.bounds == card && node.role == Role::Button).unwrap();
    assert!(node.help.as_ref().is_some_and(|s| s.contains("Выполняет команду") && !s.contains("sensitive argument")));
    a.event(Event::MouseMove { x: card.x + 10., y: card.y + 3., mods: Mods::NONE }, &mut cx);
    state.apply(SessionEvent { session: id, connection, at_ms: now_ms(), scope: Scope::Foreground, event: AgentEvent::OperationFinished { key: "cmd".into(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } } });
    a.update(Update::Session(state.take_batch().unwrap()));
    frame(&mut a, 1280.);
    assert_eq!(button(&a, &Action::Working(id)), card);
    a.event(Event::MouseLeave, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(button(&a, &Action::Working(id)), card);
}

#[test]
fn project_with_a_different_composer_opens_a_read_only_patch_and_ignores_outdated_results() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let active = a.current().unwrap();
    a.chats.get_mut(&active).unwrap().editor.insert("draft", false);
    let other = &a.projects[1];
    let root = other.workspaces[0].root.clone();
    frame(&mut a, 1280.);
    let file = GitFile { path: "src/lib.rs".into(), status: "MM".into(), additions: 2, deletions: 1, binary: false };
    let stats = GitStats { worktree: root.path.to_string(), changed: 1, additions: 2, deletions: 1, staged: 1, unstaged: 1, baseline: Some("a".repeat(40)), files: vec![file.clone()], ..Default::default() };
    a.update(Update::Git { root: root.clone(), stats: Some(Arc::new(stats)) });
    frame(&mut a, 1280.);
    a.take_effects();
    a.run(Action::InspectChange(root.clone(), file.path.clone()), Rect::default(), &mut cx);
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root: actual, query: GitQuery::Diff { worktree, path } }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((actual, path, worktree.as_str()), (&root, &file.path, root.path.as_ref()));
    let snapshot = DiffSnapshot { path: file.path, previous_path: None, worktree: root.path.to_string(), head: "a".repeat(40), stamp: Some(1), partial: false, lines: vec![DiffLine { before: None, after: Some(1), text: "pub fn example() {}".into() }] };
    for token in [request + 1, *request] {
        a.update(Update::GitData { request: token, data: Ok(GitData::Diff(Box::new(snapshot.clone()))) });
        frame(&mut a, 1280.);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert_eq!(rows.iter().any(|row| row.name.contains("example()")), token == *request);
        assert!(rows.iter().all(|row| !matches!(row.action, Action::Diff(_, Step::Line(_) | Step::Insert))));
    }
    assert_eq!(a.current(), Some(active));
    assert_eq!(a.chats[&active].editor.draft.text, "draft");
}
