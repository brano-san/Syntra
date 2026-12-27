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
    a.update(Update::GitData { request, data });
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
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == a.lang().t(L::DiffStale)));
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
