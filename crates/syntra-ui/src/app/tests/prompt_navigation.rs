use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

#[test]
fn keyboard_navigation_returns_to_draft_and_saves_bookmarks() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.insert("Unsent draft", false);
    let s = c.current_mut().unwrap();
    let block = Arc::new(Block { id: BlockId(s.document.len() as u32), at_ms: 0, revision: 1, body: Body::User { key: NativeId::unique(), text: "Another prompt".into(), attachments: vec![], delivery: Delivery::Accepted, steering: false } });
    let applied = s.document.apply(Patch::Put { meta: BlockMeta::of(&block), block });
    s.view.sync(applied, &s.document);
    a.focus_field(Field::Composer(id));
    frame(&mut a, 1100.);
    a.take_effects();
    let alt = Mods { alt: true, ..Mods::NONE };
    key(&mut a, &mut cx, Key::Up, alt);
    frame(&mut a, 1100.);
    assert!(a.chats[&id].current().unwrap().view.keyboard_preview());
    assert_eq!(a.surface.tree.focus, a.chats[&id].current().unwrap().view.focused_prompt());
    key(&mut a, &mut cx, Key::Space, Mods::NONE);
    a.event(Event::Text(" ".into()), &mut cx);
    frame(&mut a, 1100.);
    a.save_due(Instant::now(), true);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::SaveView{session,view,..} if *session==id && view.bookmarks.contains(&(None,BlockId(0))))));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1100.);
    assert_eq!(a.chats[&id].editor.draft.text, "Unsent draft");
    assert_eq!(a.field(), Some(Field::Composer(id)));
    assert!(a.chats[&id].current().unwrap().view.history_available().0);
    key(&mut a, &mut cx, Key::Left, alt);
    frame(&mut a, 1100.);
    assert!(a.chats[&id].current().unwrap().view.history_available().1);
    key(&mut a, &mut cx, Key::Up, alt);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1100.);
    assert!(!a.chats[&id].current().unwrap().view.keyboard_preview());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. })));
}
