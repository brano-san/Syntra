use super::*;
use super::super::import::Choice as Pick;
use syntra_core::history::{Listing, Preview};
use syntra_core::records::HistorySource;

#[test]
fn import_paging_selected_filter_cancel_and_late_results() {
    let mut a = scene(1);
    a.settings.claude = false;
    a.open_import(None);
    a.take_effects();
    let choose = |app: &mut App, pick| {
        app.choose_import(pick);
        frame(app, 800.);
    };
    choose(&mut a, Pick::Provider(ProviderKind::Claude));
    assert!(a.take_effects().iter().all(|e| !matches!(e, Effect::BrowseImport { .. })));
    choose(&mut a, Pick::Provider(ProviderKind::Codex));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::BrowseImport { request, .. } = e { Some(request) } else { None }).unwrap();
    let mut listing = Listing::default();
    for i in 0..10 {
        listing.rows.push(Arc::new(Preview {
            provider: ProviderKind::Codex,
            file: TargetPath { target: Target::Local, path: format!("file{i}").into() },
            source: HistorySource { session: format!("{i}").into(), profile: 0, directory: "work".into(), agent: None },
            size: 1,
            title: if i == 9 { "unrelated".into() } else { "item".into() },
            model: None,
            date: None,
            at_ms: 0,
            count: Some(1),
            damaged: false,
        }));
    }
    a.update(Update::ImportListing { request, listing });
    frame(&mut a, 800.);
    let mut cx = Window::default();
    a.event(Event::Text("item".into()), &mut cx);
    frame(&mut a, 800.);
    choose(&mut a, Pick::SelectAll);
    choose(&mut a, Pick::Page(1));
    let entries = &a.popup.as_ref().unwrap().entries;
    assert_eq!(entries.iter().filter(|i| matches!(i.action, Action::Import(Pick::Select(_)))).count(), 1);
    assert!(entries.iter().any(|i| i.action == Action::Import(Pick::Select(8)) && i.checked == Some(true)));
    assert!(entries.iter().any(|i| i.action == Action::Import(Pick::Import) && i.value.as_deref() == Some("9")));
    choose(&mut a, Pick::Import);
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::ImportOne { request, .. } = e { Some(request) } else { None }).unwrap();
    choose(&mut a, Pick::Cancel);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::CancelImport{request:id} if *id == request)));
    a.update(Update::ImportFailed { request, message: "stale".into() });
    frame(&mut a, 800.);
    assert!(a.popup.as_ref().unwrap().entries.iter().all(|entry| entry.name != "stale"));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
}

#[test]
fn reviewed_context_preserves_draft_and_never_sends_on_double_click() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.status = SessionStatus::default();
    Arc::make_mut(&mut chat.meta.history).issue = Some(DisconnectReason::MissingHistory);
    chat.editor.insert("draft", false);
    a.show(Panel::Context(id), Rect::default());
    let mut cx = Window::default();
    a.event(Event::Text("reviewed".into()), &mut cx);
    frame(&mut a, 800.);
    a.take_effects();
    for _ in 0..2 {
        a.run(Action::Recover(id, true), Rect::default(), &mut cx);
    }
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Recover { restart: true, .. })).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
    assert_eq!(a.chats[&id].editor.draft.text, "reviewed\n\ndraft");
}
