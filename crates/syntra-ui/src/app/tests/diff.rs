use super::super::diff::Step;
use super::*;
use syntra_core::git::{DiffLine, DiffSnapshot, GitData, GitFile, GitQuery, GitStats};

fn choose(a: &mut App, step: Step) {
    let p = a.popup.as_ref().unwrap();
    let action = Action::Diff(p.field, step);
    assert!(p.entries.iter().any(|i| i.action == action), "{step:?}");
    a.run(action, Rect::default(), &mut Window::default());
}

fn read(a: &mut App, root: &TargetPath, files: bool) -> u64 {
    let effects = a.take_effects();
    let [Effect::ReadGit { request, root: target, query }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(target, root);
    if files {
        assert!(matches!(query, GitQuery::Files { .. }));
    } else {
        assert!(matches!(query, GitQuery::Diff { worktree, path } if worktree == root.path.as_ref() && path == "renamed.rs"));
    }
    *request
}

fn reply(a: &mut App, request: u64, data: Option<GitData>) {
    a.update(Update::GitData { request, data: data.ok_or_else(|| "Git test error".into()) });
    a.drain();
}

fn review(a: &mut App, id: SessionId) -> DiffSnapshot {
    let chat = a.chats.get_mut(&id).unwrap();
    let root = chat.meta.root.clone();
    chat.editor.insert("original", false);
    a.take_effects();
    a.show(Panel::Changes(root.clone()), Rect::default());
    choose(a, Step::Browse(id));
    let request = read(a, &root, true);
    let worktree = root.path.to_string();
    let path = "renamed.rs".to_owned();
    let files = vec![GitFile { path: path.clone(), ..Default::default() }, GitFile { path: "binary".into(), kind: syntra_core::git::GitFileKind::Binary, ..Default::default() }];
    reply(a, request, Some(GitData::Files(Box::new(GitStats { baseline: Some("a".repeat(10)), files, worktree: worktree.clone(), ..Default::default() }))));
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::File(1)))));
    choose(a, Step::File(0));
    let request = read(a, &root, false);
    let lines = [(Some(3), None, "old"), (None, Some(3), "new"), (Some(4), Some(4), "context"), (Some(9), Some(9), "other hunk")].map(|(before, after, text)| DiffLine { before, after, text: text.into() }).into();
    let snapshot = DiffSnapshot { worktree, path, previous_path: Some("original.rs".into()), head: "a".repeat(40), stamp: Some(5), lines, partial: false };
    reply(a, request, Some(GitData::Diff(Box::new(snapshot.clone()))));
    snapshot
}

#[test]
fn uncounted_files_open_from_the_sidebar_and_diff_list() {
    use syntra_core::git::{GitCoverage, GitFileKind};
    let mut a = scene(1);
    let id = a.current().unwrap();
    let root = a.chats[&id].meta.root.clone();
    a.settings.language = Language::English;
    let file = GitFile { path: "renamed.rs".into(), status: "??".into(), kind: GitFileKind::Uncounted, ..Default::default() };
    let stats = GitStats { worktree: root.path.to_string(), baseline: Some("a".repeat(40)), files: vec![file], coverage: GitCoverage::IncompleteCounts, changed: 1, ..Default::default() };
    a.navigation.stats.insert(root.clone(), Arc::new(stats.clone()));
    a.show(Panel::Changes(root.clone()), Rect::default());
    let action = Action::InspectChange(root.clone(), "renamed.rs".into());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == action && i.value.as_ref().unwrap().contains("Lines not counted")));
    a.take_effects();
    a.run(action, Rect::default(), &mut Window::default());
    read(&mut a, &root, false);
    a.show(Panel::Changes(root.clone()), Rect::default());
    choose(&mut a, Step::Browse(id));
    let request = read(&mut a, &root, true);
    reply(&mut a, request, Some(GitData::Files(Box::new(stats))));
    choose(&mut a, Step::File(0));
    read(&mut a, &root, false);
}

#[test]
fn filtered_rows_are_disabled_and_duplicate_paths_choose_the_correct_side() {
    use syntra_core::git::{DiffNotice, GitCoverage, GitFileKind};
    let mut a = scene(1);
    let id = a.current().unwrap();
    let root = a.chats[&id].meta.root.clone();
    a.settings.language = Language::English;
    let files = vec![
        GitFile { path: "copy".into(), status: "D ".into(), deletions: 1, ..Default::default() },
        GitFile { path: "copy".into(), status: "??".into(), ..Default::default() },
        GitFile { path: "filtered".into(), status: " M".into(), kind: GitFileKind::Filtered, ..Default::default() },
    ];
    let stats = GitStats { worktree: root.path.to_string(), baseline: Some("a".repeat(40)), files, coverage: GitCoverage::IncompleteCounts, changed: 3, ..Default::default() };
    a.navigation.stats.insert(root.clone(), Arc::new(stats.clone()));
    a.show(Panel::Changes(root.clone()), Rect::default());
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(rows.iter().any(|i| i.name == "filtered" && i.action == Action::Disabled && i.value.as_ref().unwrap().contains("Git filter not applied")));
    assert!(rows.iter().any(|i| i.action == Action::InspectUntracked(root.clone(), "copy".into())));
    assert!(rows.iter().any(|i| i.action == Action::InspectChange(root.clone(), "copy".into())));
    a.take_effects();
    choose(&mut a, Step::Browse(id));
    let request = read(&mut a, &root, true);
    reply(&mut a, request, Some(GitData::Files(Box::new(stats))));
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::File(2)))));
    choose(&mut a, Step::File(1));
    let effects = a.take_effects();
    let [Effect::ReadGit { request, query: GitQuery::Untracked { path, .. }, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(path, "copy");
    reply(&mut a, *request, Some(GitData::Notice(DiffNotice::Empty)));
    frame(&mut a, 360.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == "The file is empty." && i.action == Action::Disabled));
}

#[test]
fn continue_collects_ordered_quotes_across_files_and_stops_at_eight() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let root = a.chats[&id].meta.root.clone();
    let mut snapshot = review(&mut a, id);
    for (n, line) in [0, 1, 2, 0, 1, 2, 0, 1].into_iter().enumerate() {
        if n == 2 {
            choose(&mut a, Step::Refresh);
            let request = read(&mut a, &root, true);
            snapshot.path = "second.rs".into();
            snapshot.previous_path = None;
            let files = vec![GitFile { path: snapshot.path.clone(), ..Default::default() }];
            let stats = GitStats { worktree: snapshot.worktree.clone(), baseline: Some(snapshot.head.clone()), files, ..Default::default() };
            reply(&mut a, request, Some(GitData::Files(Box::new(stats))));
            choose(&mut a, Step::File(0));
            let effects = a.take_effects();
            let [Effect::ReadGit { request, query: GitQuery::Diff { path, .. }, .. }] = effects.as_slice() else { panic!("{effects:?}") };
            assert_eq!(path, "second.rs");
            reply(&mut a, *request, Some(GitData::Diff(Box::new(snapshot.clone()))));
        }
        a.popup.as_mut().unwrap().scroll.jump(30.);
        choose(&mut a, Step::Line(line));
        choose(&mut a, Step::Continue);
        let effects = a.take_effects();
        let [Effect::ReadGit { request, query: GitQuery::Diff { path, .. }, .. }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!(path, &snapshot.path);
        reply(&mut a, *request, Some(GitData::Diff(Box::new(snapshot.clone()))));
        let p = a.popup.as_ref().unwrap();
        assert_eq!(p.scroll.offset(), 30.);
        assert_eq!(p.entries[p.selected].action, Action::Diff(p.field, Step::Line(line)));
        assert!(p.entries.iter().any(|i| i.name.contains(&format!("{}/8", n + 1))));
        if n == 2 {
            let draft = &a.chats[&id].editor.draft.text;
            assert!(draft.find("3  old").unwrap() < draft.find("3  new").unwrap());
            assert!(draft.find("3  new").unwrap() < draft.find("second.rs").unwrap());
            assert!(draft.contains("4  context"));
        }
    }
    choose(&mut a, Step::Line(2));
    for width in [360., 1280.] {
        frame(&mut a, width);
        let p = a.popup.as_ref().unwrap();
        assert!(p.entries.iter().any(|i| i.name.contains("8/8")));
        assert!(!p.entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::Insert | Step::Continue))));
    }
    assert_eq!(a.chats[&id].editor.draft.text.matches("HEAD ").count(), 8);
}

#[test]
fn experimental_turn_diff_uses_saved_head_is_read_only_and_marks_dirty_start() {
    use syntra_core::git::TurnGit;
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let root = a.chats[&id].meta.root.clone();
        let block = BlockId(0);
        a.settings.language = language;
        let menu = Panel::Transcript(id, Scope::Foreground, Some(block), None);
        assert!(!a.settings.git_turns);
        a.show(menu.clone(), Rect::default());
        assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::SinceTurn(..)))));
        a.settings.git_turns = true;
        a.show(menu, Rect::default());
        a.take_effects();
        choose(&mut a, Step::SinceTurn(id, block));
        let effects = a.take_effects();
        let [Effect::LoadTurnGit { request, session, block: selected }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!((*session, *selected), (id, block));
        let head = "b".repeat(40);
        let worktree = root.path.to_string();
        let git = TurnGit { head: head.clone(), worktree: worktree.clone(), dirty: true };
        a.update(Update::TurnGit { request: request + 1, git: None });
        a.update(Update::TurnGit { request: *request, git: Some(git) });
        a.drain();
        let effects = a.take_effects();
        let [Effect::ReadGit { request, query: GitQuery::Since { head: base, path: None, .. }, .. }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!(base, &head);
        let path = "old.rs".to_owned();
        let files = vec![GitFile { path: path.clone(), ..Default::default() }];
        let stats = GitStats { worktree: worktree.clone(), baseline: Some(head.clone()), files, ..Default::default() };
        reply(&mut a, *request, Some(GitData::Files(Box::new(stats))));
        choose(&mut a, Step::File(0));
        let effects = a.take_effects();
        let [Effect::ReadGit { request, query: GitQuery::Since { head: base, path: Some(file), .. }, .. }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!((base, file), (&head, &path));
        let lines = vec![DiffLine { before: None, after: Some(1), text: "change".into() }];
        let diff = DiffSnapshot { worktree, path, head, lines, previous_path: None, stamp: Some(1), partial: false };
        reply(&mut a, *request, Some(GitData::Diff(Box::new(diff))));
        frame(&mut a, 410.);
        let p = a.popup.as_ref().unwrap();
        assert!(p.entries.iter().any(|i| i.name.contains(if language == Language::Russian { "В начале были правки" } else { "was dirty" })));
        assert!(p.entries.iter().any(|i| i.name.contains("change") && i.action == Action::Disabled));
        assert!(!p.entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::Line(_) | Step::Insert | Step::Reject | Step::Accept | Step::Continue))));
    }
}

#[test]
fn diff_selection_stays_on_one_side_and_appends_to_the_original_draft_without_sending() {
    for old in [true, false] {
        let mut a = scene(2);
        let id = a.chats.values().find(|c| !c.meta.root.target.is_local() && a.layout.session_tab(c.meta.id).is_some()).unwrap().meta.id;
        a.layout.activate(a.layout.session_tab(id).unwrap()).unwrap();
        a.settings.language = if old { Language::Russian } else { Language::English };
        let root = a.chats[&id].meta.root.clone();
        let snapshot = review(&mut a, id);
        choose(&mut a, Step::Line(usize::from(!old)));
        choose(&mut a, Step::Extend);
        assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| matches!(i.action, Action::Diff(_, Step::Line(0 | 1 | 3)))));
        choose(&mut a, Step::Line(2));
        choose(&mut a, Step::Insert);
        let request = read(&mut a, &root, false);
        assert_eq!(a.chats[&id].editor.draft.text, "original");
        reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot))));
        assert!(a.popup.is_none());
        let draft = &a.chats[&id].editor.draft.text;
        assert!(draft.starts_with("original\n\n> WSL · dev@Ubuntu"));
        assert!(draft.contains("original.rs → renamed.rs"));
        assert!(draft.contains(if old { "До · 3–4" } else { "After · 3–4" }));
        assert!(draft.contains(&format!("HEAD {}", "a".repeat(40))));
        assert!(draft.contains(if old { "3  old\n> 4  context" } else { "3  new\n> 4  context" }));
        assert!(!draft.contains("other hunk"));
        assert!(a.take_effects().is_empty());
        key(&mut a, &mut Window::default(), Key::Char('z'), Mods::CTRL);
        assert_eq!(a.chats[&id].editor.draft.text, "original");
    }
}

#[test]
fn published_changes_recheck_the_active_quote_without_editing_or_sending_it() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let root = a.chats[&id].meta.root.clone();
    let mut snapshot = review(&mut a, id);
    choose(&mut a, Step::Line(1));
    choose(&mut a, Step::Insert);
    let request = read(&mut a, &root, false);
    reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot.clone()))));
    let changes = |a: &mut App, root| {
        a.update(Update::Git { root, stats: Some(Arc::new(GitStats::default())) });
        a.drain();
    };
    a.chats.get_mut(&id).unwrap().editor.insert("Explain", false);
    let draft = a.chats[&id].editor.draft.text.clone();
    changes(&mut a, TargetPath { target: root.target.clone(), path: "/other".into() });
    assert!(a.take_effects().is_empty());
    changes(&mut a, root.clone());
    let request = read(&mut a, &root, false);
    for _ in 0..10 {
        changes(&mut a, root.clone());
    }
    assert!(a.take_effects().is_empty());
    reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot.clone()))));
    assert!(a.notification_host.toast.is_none());
    let request = read(&mut a, &root, false);
    snapshot.stamp = Some(8);
    reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot))));
    assert!(a.notification_host.toast.as_ref().is_some_and(|(message, _)| message.contains("/diff")));
    changes(&mut a, root);
    assert_eq!(a.chats[&id].editor.draft.text, draft);
    assert!(a.take_effects().is_empty());
}

#[test]
fn changed_file_rename_head_and_missing_reply_require_manual_reselection() {
    for reason in 0..5 {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let root = a.chats[&id].meta.root.clone();
        let mut snapshot = review(&mut a, id);
        choose(&mut a, Step::Line(1));
        let p = a.popup.as_ref().unwrap();
        let stale = Action::Diff(p.field, Step::Insert);
        choose(&mut a, if reason == 3 { Step::Continue } else { Step::Insert });
        let request = read(&mut a, &root, false);
        match reason {
            0 => snapshot.head = "b".repeat(40),
            1 => snapshot.previous_path = None,
            2 => snapshot.lines[1].after = Some(4),
            3 => snapshot.stamp = Some(7),
            _ => {}
        }
        reply(&mut a, request, (reason != 4).then_some(GitData::Diff(Box::new(snapshot))));
        a.run(stale, Rect::default(), &mut Window::default());
        assert_eq!(a.chats[&id].editor.draft.text, "original");
        assert!(a.take_effects().is_empty());
        let diagnosis = if reason == 4 { L::GitCheckFailed } else { L::DiffStale };
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == a.lang().t(diagnosis)));
        choose(&mut a, Step::Refresh);
        read(&mut a, &root, true);
    }
}

#[test]
fn closed_diff_or_changed_draft_cannot_receive_a_late_quote() {
    for cancel in [true, false] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let root = a.chats[&id].meta.root.clone();
        let snapshot = review(&mut a, id);
        choose(&mut a, Step::Line(0));
        choose(&mut a, Step::Insert);
        let request = read(&mut a, &root, false);
        if cancel {
            a.run(Action::Dismiss, Rect::default(), &mut Window::default());
        } else {
            a.chats.get_mut(&id).unwrap().editor.insert(" changed", false);
        }
        reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot))));
        assert_eq!(a.chats[&id].editor.draft.text, if cancel { "original" } else { "original changed" });
        assert!(a.take_effects().is_empty());
    }
}

#[test]
fn file_review_is_hidden_after_interruption_or_failure() {
    for outcome in [TurnOutcome::Interrupted, TurnOutcome::Failed { message: "failed".into() }] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let chat = &a.chats[&id];
        let root = chat.meta.root.clone();
        let connection = ConnectionId::fresh();
        let mut state = SessionState::new(id, Resume { through: chat.revision, next_block: chat.blocks, ..Default::default() });
        state.connecting(connection);
        let event = |event| SessionEvent { session: id, scope: Scope::Foreground, connection, event, at_ms: 0 };
        state.apply(event(AgentEvent::TurnStarted { turn: "unfinished".into(), origin: TurnOrigin::Unknown }));
        state.capture_git(Arc::new(GitStats { baseline: Some("a".repeat(40)), worktree: root.path.to_string(), ..Default::default() }));
        let operation = Operation { invocation: None, kind: OperationKind::Edit, title: "edit".into(), input: None, cwd: None, paths: vec!["a".into()], background: false };
        state.apply(event(AgentEvent::OperationStarted { key: "edit".into(), operation }));
        let change = FileChange { path: "a".into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) };
        let result = OperationResult { status: OperationStatus::Succeeded, changes: vec![change], ..OperationResult::running() };
        state.apply(event(AgentEvent::OperationFinished { key: "edit".into(), result }));
        state.apply(event(AgentEvent::TurnEnded { turn: "unfinished".into(), outcome }));
        a.update(Update::Session(state.take_batch().unwrap()));
        a.drain();
        assert!(a.chats[&id].status.turn_files.as_ref().unwrap().review.contains_key("a"));
        assert!(a.edit_review_item(id, 1).is_none());
    }
}

#[test]
fn file_review_is_bound_to_the_turn_popup_and_displayed_version() {
    use syntra_core::git::{EditAction, EditDecision, EditResult, EditVersion};
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        let chat = &a.chats[&id];
        let root = chat.meta.root.clone();
        let connection = ConnectionId::fresh();
        let mut state = SessionState::new(id, Resume { through: chat.revision, next_block: chat.blocks, ..Default::default() });
        state.connecting(connection);
        let event = |event| SessionEvent { session: id, scope: Scope::Foreground, connection, event, at_ms: 0 };
        state.apply(event(AgentEvent::TurnStarted { turn: "previous".into(), origin: TurnOrigin::Unknown }));
        let head = "a".repeat(40);
        state.capture_git(Arc::new(GitStats { baseline: Some(head.clone()), worktree: root.path.to_string(), ..Default::default() }));
        let path = "a.rs".to_owned();
        let operation = Operation { invocation: None, kind: OperationKind::Edit, title: "edit".into(), input: None, cwd: None, paths: vec![path.clone()], background: false };
        state.apply(event(AgentEvent::OperationStarted { key: "operation".into(), operation }));
        let change = FileChange { path: path.clone(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) };
        let result = OperationResult { status: OperationStatus::Succeeded, changes: vec![change], ..OperationResult::running() };
        state.apply(event(AgentEvent::OperationFinished { key: "operation".into(), result }));
        state.apply(event(AgentEvent::TurnEnded { turn: "previous".into(), outcome: TurnOutcome::Completed }));
        a.update(Update::Session(state.take_batch().unwrap()));
        frame(&mut a, 400.);
        a.show(Panel::Changes(root.clone()), Rect::default());
        a.take_effects();
        choose(&mut a, Step::Edits(id));
        choose(&mut a, Step::Edit(0));
        let request = match a.take_effects().as_slice() {
            [Effect::ReviewEdit { session, connection: owner, request, path: file, action: EditAction::Preview, .. }] if *session == id && *owner == connection && file == &path => *request,
            other => panic!("{other:?}"),
        };
        let version = EditVersion { path, head, blob: "b".repeat(40), identity: [1, 2], modified_ns: 7 };
        let long = format!("+{}   конец", "файл ".repeat(120));
        let lines = vec!["-a".into(), long.clone()];
        reply(&mut a, request, Some(GitData::Edit(Box::new(EditResult::Preview { version: version.clone(), lines }))));
        frame(&mut a, 360.);
        let popup = a.popup.as_ref().unwrap();
        let wrapped: String = popup.entries.iter().filter(|row| matches!(row.decor, Decor::DiffLine) && row.name.starts_with('+')).map(|row| row.name.strip_prefix("+↳ ").unwrap_or(&row.name)).collect();
        assert_eq!(wrapped, long);
        let accept = Action::Diff(popup.field, Step::Accept);
        choose(&mut a, Step::Reject);
        a.run(accept, Rect::default(), &mut Window::default());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ReviewEdit { .. })));
        let p = a.popup.as_ref().unwrap();
        let confirm = Action::Diff(p.field, Step::ConfirmReject);
        assert_eq!(p.entries[p.selected].action, Action::Diff(p.field, Step::Back));
        assert!(p.entries.iter().any(|i| i.action == confirm && i.name == if language == Language::Russian { "Подтвердить отклонение" } else { "Confirm rejection" }));
        if language == Language::Russian {
            state.apply(event(AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown }));
            a.update(Update::Session(state.take_batch().unwrap()));
            a.drain();
            a.run(confirm, Rect::default(), &mut Window::default());
            assert!(a.take_effects().is_empty());
        } else {
            choose(&mut a, Step::ConfirmReject);
            a.run(confirm, Rect::default(), &mut Window::default());
            assert!(matches!(a.take_effects().as_slice(), [Effect::ReviewEdit { action: EditAction::Decide(EditDecision::Reject, expected), .. }] if **expected == version));
        }
    }
}
