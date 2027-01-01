use super::*;

use super::super::diff::Step;
use sidebar::{Entry, Row, Section};
use syntra_core::git::{DiffLine, DiffSnapshot, GitData, GitFile, GitQuery, GitStats};
use syntra_core::session::PendingApproval;

#[test]
fn no_project_turns_right_to_down_and_reverses_without_jumping() {
    let mut app = scene(1);
    let id = app.current().unwrap();
    app.chats.get_mut(&id).unwrap().meta.project = ProjectId(0);
    app.projects.truncate(1);
    app.settings.sidebar.unassigned_open = false;
    app.sidebar_dirty = true;
    app.motion = true;
    app.settings.reduce_motion = false;
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let mut draw = |app: &mut App, ms| {
        app.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 800.) });
        app.navigation.unassigned.as_ref().unwrap().value()
    };
    assert_eq!(draw(&mut app, 0), 0.);
    app.run(Action::Unassigned, Rect::default(), &mut cx);
    assert_eq!(draw(&mut app, 10), 0.);
    let mid = draw(&mut app, 55);
    assert!(mid > 0. && mid < 90.);
    app.run(Action::Unassigned, Rect::default(), &mut cx);
    assert_eq!(draw(&mut app, 55), mid);
    assert!(draw(&mut app, 90) < mid);
    assert_eq!(draw(&mut app, 210), 0.);
    app.settings.reduce_motion = true;
    app.run(Action::Unassigned, Rect::default(), &mut cx);
    assert_eq!(draw(&mut app, 211), 90.);
}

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
    let file = GitFile { path: "src/lib.rs".into(), status: "MM".into(), additions: 2, deletions: 1, kind: Default::default() };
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

#[test]
fn confirmation_survives_deactivation_with_cancel_selected_and_stale_press_cancelled() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.title = "Проанализируй что занимает память на диске C ".repeat(5);
    chat.meta.project = ProjectId(0);
    chat.editor.insert("draft", false);
    for kind in [Panel::Delete(id), Panel::FullAccess(id), Panel::DeleteProject(ProjectId(2)), Panel::Rename(id)] {
        a.show(kind.clone(), Rect::default());
        frame(&mut a, 1100.);
        let pop = a.popup.as_ref().unwrap();
        let before = (pop.field, pop.selected, pop.editor.draft.text.clone());
        if kind == Panel::Delete(id) {
            assert!(pop.entries[1].name.contains("Без проекта"));
            assert_eq!(pop.entries[pop.selected].action, Action::Dismiss);
            let area = button(&a, &Action::Delete(id));
            a.event(Event::MouseDown { x: area.x + 4., y: area.y + 4., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
        }
        for event in [Event::Focus(false), Event::Visible(false), Event::Resized { width: 0, height: 0 }, Event::Visible(true), Event::Focus(true)] {
            a.event(event, &mut cx);
        }
        frame(&mut a, 1100.);
        let pop = a.popup.as_ref().unwrap();
        assert_eq!(pop.kind, kind);
        assert_eq!((pop.field, pop.selected, pop.editor.draft.text.clone()), before);
        if kind == Panel::Delete(id) {
            let area = button(&a, &Action::Delete(id));
            a.event(Event::MouseUp { x: area.x + 4., y: area.y + 4., button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
            a.event(Event::MouseDown { x: area.x + 4., y: area.y + 4., button: MouseButton::Left, clicks: 2, mods: Mods::NONE }, &mut cx);
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        } else {
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        }
        assert!(a.popup.is_none());
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
    }
    a.show(Panel::Chat(id), Rect::default());
    a.event(Event::Focus(false), &mut cx);
    assert!(a.popup.is_none());
    a.show(Panel::Settings, Rect::default());
    a.show(Panel::FullDefault, Rect::default());
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Focus(true), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DeleteSession { .. })));
}

#[test]
fn chat_move_waits_for_commit_keeps_live_context_and_scrolling_and_rolls_back_project_failure() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let old = a.chats[&id].meta.clone();
    let active = a.active();
    let connection = a.chats[&id].status.connection;
    let history = a.settings.sidebar.history.clone();
    a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    a.projects[1].collapsed = true;
    a.settings.working = false;
    a.settings.reduce_motion = true;
    frame(&mut a, 1400.);
    a.take_effects();
    let dest = button(&a, &Action::Expand(ProjectId(2)));
    let drag_to = |a: &mut App, cx: &mut Window| drag(a, cx, Action::Reveal(id, None), dest.x + 60., dest.y + 5., None);
    drag_to(&mut a, &mut cx);
    let moves = a.take_effects();
    assert!(matches!(moves.as_slice(),[Effect::PlaceChat(m)] if m.session==id && m.project==ProjectId(2) && m.anchor.is_none()));
    a.update(Update::Failure { session: None, message: "save failed".into() });
    a.drain();
    assert_eq!(a.chats[&id].meta, old);
    frame(&mut a, 1400.);
    drag_to(&mut a, &mut cx);
    let Effect::PlaceChat(m) = a.take_effects()[0] else { unreachable!() };
    a.update(Update::ChatPlaced(m));
    a.drain();
    frame(&mut a, 1400.);
    assert_eq!(a.active(), active);
    assert_eq!(a.chats[&id].meta, SessionMeta { project: ProjectId(2), ..old });
    assert_eq!(a.chats[&id].status.connection, connection);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
    assert_eq!(a.settings.sidebar.history, history);
    assert!(!a.sidebar_rows.contains(&Row::Chat(id)));
    assert!(a.projects[1].collapsed);
    a.shift_entry(Entry::Project(ProjectId(1)), false);
    let failed = a.projects.iter().map(|p| p.id).collect();
    a.update(Update::ProjectOrderSaved { order: failed, success: false });
    a.drain();
    frame(&mut a, 1400.);
    assert_eq!(a.projects[0].id, ProjectId(1));
    a.projects[1].collapsed = false;
    a.sidebar_dirty = true;
    let mut g = Gfx::new(TestText, 1024);
    a.frame(&mut g, info(1200., 420.));
    let (view, _) = a.navigation.sidebar_view;
    let from = button(&a, &Action::Expand(ProjectId(1)));
    a.event(Event::MouseDown { x: from.x + 60., y: from.y + 5., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseMove { x: view.x + 100., y: view.bottom() - 1., mods: Mods::NONE }, &mut cx);
    a.frame(&mut g, info(1200., 420.));
    assert!(a.side_scroll.offset() > 0.);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.capture.is_none());
}

#[test]
fn moving_codex_review_keeps_the_source_link_but_never_retargets_to_another_workspace() {
    let mut a = scene(0);
    let mut ids = a.chats.values().filter(|chat| chat.meta.external_id.is_some()).map(|chat| chat.meta.id);
    let parent = ids.next().unwrap();
    let child = ids.next().unwrap();
    let p = &mut a.chats.get_mut(&parent).unwrap().meta;
    p.provider = ProviderKind::Codex;
    let base = p.clone();
    let c = &mut a.chats.get_mut(&child).unwrap().meta;
    c.provider = ProviderKind::Codex;
    c.workspace = base.workspace;
    c.root = base.root.clone();
    c.project = base.project;
    Arc::make_mut(&mut c.history).review = Some(syntra_core::records::ReviewOrigin { parent, thread: base.external_id.unwrap() });
    a.chat_placed(syntra_core::records::ChatPlacement { session: child, project: ProjectId(0), anchor: None });
    assert_eq!(a.review_parent(&a.chats[&child]).unwrap().meta.id, parent);
    assert!(a.review_links(&a.chats[&parent]).iter().any(|row| row.action == Action::Reveal(child, None)));
    a.chats.get_mut(&child).unwrap().meta.workspace = WorkspaceId(1000);
    assert!(a.review_parent(&a.chats[&child]).is_none());
}

#[test]
fn finishing_turn_during_deactivation_cannot_change_cancel_to_clear() {
    let mut app = scene(1);
    let mut cx = Window::default();
    let id = app.current().unwrap();
    let chat = app.chats.get_mut(&id).unwrap();
    chat.workers = Default::default();
    assert!(chat.live().is_some());
    app.show(Panel::Clear(id), Rect::default());
    frame(&mut app, 1100.);
    let popup = app.popup.as_ref().unwrap();
    assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
    key(&mut app, &mut cx, Key::Tab, Mods { alt: true, ..Mods::NONE });
    assert_eq!(app.popup.as_ref().unwrap().entries[app.popup.as_ref().unwrap().selected].action, Action::Dismiss);
    app.event(Event::Focus(false), &mut cx);
    app.chats.get_mut(&id).unwrap().status.turn = None;
    app.event(Event::Focus(true), &mut cx);
    frame(&mut app, 1100.);
    let popup = app.popup.as_ref().unwrap();
    assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
    key(&mut app, &mut cx, Key::Enter, Mods::NONE);
    assert!(app.popup.is_none());
    assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::ClearSession { .. })));
}

#[test]
fn long_delete_scrolls_with_keyboard_and_disappearing_target_cannot_receive_input() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.title = "Очень длинное название для проверки прокрутки ".repeat(9);
    a.show(Panel::Delete(id), Rect::default());
    let mut gfx = Gfx::new(TestText, 1024);
    for (k, scrolled) in [(Key::PageDown, true), (Key::End, true), (Key::Home, false)] {
        a.frame(&mut gfx, info(1100., 320.));
        key(&mut a, &mut cx, k, Mods::NONE);
        a.frame(&mut gfx, info(1100., 320.));
        let p = a.popup.as_ref().unwrap();
        assert_eq!(p.scroll.offset() > 0., scrolled);
        assert_eq!(p.entries[p.selected].action, Action::Dismiss);
    }
    a.chats.remove(&id);
    frame(&mut a, 1100.);
    assert!(a.popup.is_none());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DeleteSession { .. })));
}
