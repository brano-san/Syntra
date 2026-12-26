#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
#[test]
fn mention_uses_chat_target_and_rejects_stale_results() {
    let mut app = App::new(false);
    let session = app.current().unwrap();
    let root = TargetPath { target: Target::wsl("guid", "Ubuntu", "dev"), path: "/home/dev/Проект".into() };
    app.chats.get_mut(&session).unwrap().meta.root = root.clone();
    app.chats.get_mut(&session).unwrap().editor.insert("@", true);
    app.suggest(session, 1);
    let Some(Effect::FileSuggestions { request, root: found, refresh: true, .. }) = app.take_effects().pop() else { panic!() };
    assert_eq!(found, root);
    app.chats.get_mut(&session).unwrap().editor.insert("ma", true);
    app.suggest(session, 2);
    assert!(app.take_effects().is_empty());
    app.file_results(request, Some(vec!["old".into()]), false);
    let Some(Effect::FileSuggestions { request: next, root: found, refresh: false, query }) = app.take_effects().pop() else { panic!() };
    assert_eq!(found, root);
    assert_eq!(query, "ma");
    app.file_results(request, Some(vec!["late".into()]), false);
    assert!(app.suggestions.as_ref().unwrap().rows.is_empty());
    app.chats.get_mut(&session).unwrap().meta.root.target = Target::wsl("different", "Ubuntu", "dev");
    app.file_results(next, Some(vec!["wrong".into()]), false);
    assert!(app.suggestions.is_none());
    assert_eq!(app.chats[&session].editor.draft.text, "@ma");
}
