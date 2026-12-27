use super::*;

fn reopen(layout: Option<Layout>, restore_workspace: bool) -> App {
    let mut app = App::new(false);
    let snap = Snapshot { settings: Settings { restore_workspace, ..Default::default() }, layout, ..Default::default() };
    app.update(Update::Loaded(Box::new(snap)));
    app.drain();
    app.take_effects();
    app
}

fn saved(app: &mut App) -> Layout {
    app.save_due(Instant::now() + Duration::from_secs(2), false);
    let effects = app.take_effects();
    assert!(!effects.iter().any(|e| matches!(e, Effect::SaveDraft { .. } | Effect::OpenSession { .. } | Effect::Submit(_))));
    effects.into_iter().find_map(|e| if let Effect::SaveLayout(l) = e { Some(l) } else { None }).unwrap()
}

#[test]
fn autosaves_without_project_and_forgets_cleared_text() {
    let mut app = reopen(None, true);
    let id = app.current().unwrap();
    app.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    assert!(!app.update_busy());
    let layout = saved(&mut app);
    let mut restored = reopen(Some(layout), true);
    let id = restored.current().unwrap();
    let chat = restored.chats.get_mut(&id).unwrap();
    assert_eq!(chat.editor.draft.text, "draft");
    assert!(!chat.persisted);
    chat.editor.draft.text.clear();
    chat.editor.changed();
    let mut layout = saved(&mut restored);
    assert!(layout.take_drafts().is_empty());
}

#[test]
fn preserves_separate_drafts_and_closed_tabs_without_reviving_old_sessions() {
    let mut a = reopen(None, true);
    let one = a.active().unwrap();
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.insert("first", false);
    c.meta.provider = ProviderKind::Codex;
    c.meta.settings.model = Some("custom".to_string());
    let two = a.layout.open_tab(a.layout.focused(), 1).unwrap();
    a.ensure_tabs();
    let other = a.current().unwrap();
    a.chats.get_mut(&other).unwrap().editor.insert("second", false);
    a.layout.close_tab(one).unwrap();
    a.ensure_tabs();
    let layout = saved(&mut a);
    for restore in [true, false] {
        let mut b = reopen(Some(layout.clone()), restore);
        assert_eq!(b.active(), Some(two));
        assert_eq!(b.chats[&b.current().unwrap()].editor.draft.text, "second");
        assert_eq!(b.layout.reopen_closed().unwrap(), one);
        b.ensure_tabs();
        let first = &b.chats[&b.current().unwrap()];
        assert_eq!(first.editor.draft.text, "first");
        assert!(first.meta.root.path.is_empty());
        assert_eq!(first.meta.provider, ProviderKind::Codex);
        assert_eq!(first.meta.settings.model.as_deref(), Some("custom"));
    }
}
