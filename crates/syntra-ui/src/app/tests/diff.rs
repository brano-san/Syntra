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
    let files = vec![GitFile { path: path.clone(), ..Default::default() }, GitFile { path: "binary".into(), binary: true, ..Default::default() }];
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
    assert!(a.toast.is_none());
    let request = read(&mut a, &root, false);
    snapshot.stamp = Some(8);
    reply(&mut a, request, Some(GitData::Diff(Box::new(snapshot))));
    assert!(a.toast.as_ref().is_some_and(|(message, _)| message.contains("/diff")));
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
        choose(&mut a, Step::Insert);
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
