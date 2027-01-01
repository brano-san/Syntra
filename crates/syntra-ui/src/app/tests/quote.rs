use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

const CODE: &str = "    let s = \"👩‍💻\";\n\n\tprintln!(\"{s}\");";
const QUOTED: &str = ">     let s = \"👩‍💻\";\n> \n> \tprintln!(\"{s}\");\n\n";

fn conversation() -> (App, SessionId, Window) {
    let mut a = scene(2);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.insert("Мой вопрос", true);
    c.editor.select(0, true);
    c.editor.draft.attachments.push(Attachment { source: TargetPath { target: Target::Local, path: "D:/a.png".into() }, media_type: "image/png".into(), image: true });
    let s = c.current_mut().unwrap();
    let src = format!("До\n\n```rust\n{CODE}\n```\n\nПосле");
    let start = src.find(CODE).unwrap();
    let at = |i: usize| TextPosition { block: BlockId(0), leaf: Leaf::Text, byte: i as u64, after: false };
    let selection = Some((at(start + CODE.len()), at(start)));
    s.view = TranscriptView::new(id, ViewState { selection, ..Default::default() });
    let block = Arc::new(Block { id: BlockId(0), revision: 1, at_ms: 0, body: Body::Assistant { key: "code".into(), text: src, complete: true, summary: None, duration_ms: None } });
    s.document = Document::new(vec![BlockMeta::of(&block)]);
    s.document.supply([block]);
    a.focused = Some(Action::Doc(id));
    a.focus = Region::Document;
    (a, id, Window { copied: "sentinel".into(), ..Window::default() })
}

fn action(a: &App) -> Action {
    a.popup.as_ref().unwrap().entries.iter().find(|i| i.name == a.lang().t(L::Quote)).unwrap().action.clone()
}

#[test]
fn quote_from_menu_appends_one_markdown_block_and_undo_restores_selection() {
    for (provider, language, width, mouse) in [(ProviderKind::Claude, Language::Russian, 1280., true), (ProviderKind::Codex, Language::English, 760., false)] {
        let (mut a, id, mut cx) = conversation();
        a.settings.language = language;
        a.chats.get_mut(&id).unwrap().meta.provider = provider;
        let before = a.chats[&id].editor.draft.clone();
        let other = *a.chats.iter().find(|(k, c)| **k != id && c.status.connection.is_some()).unwrap().0;
        a.chats.get_mut(&other).unwrap().editor.insert("other draft", true);
        let original = a.chats[&other].editor.draft.clone();
        frame(&mut a, width);
        if mouse {
            let r = a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == Action::Doc(id)).unwrap().area;
            let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            assert_eq!(a.surface.at(x, y).unwrap().0, Action::Doc(id));
            a.event(Event::MouseDown { x, y, button: MouseButton::Right, clicks: 1, mods: Mods::NONE }, &mut cx);
        } else {
            key(&mut a, &mut cx, Key::Apps, Mods::NONE);
        }
        assert!(a.popup.is_some(), "{provider:?}");
        frame(&mut a, width);
        let quote = action(&a);
        let hit = a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == quote).unwrap().area;
        assert!(hit.w > 0. && hit.h > 0. && hit.x >= 0. && hit.right() <= width);
        a.take_effects();
        if mouse {
            a.event(Event::MouseDown { x: hit.x + 8., y: hit.y + 8., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
        } else {
            key(&mut a, &mut cx, Key::Down, Mods::NONE);
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        }
        assert!(a.popup.is_none());
        assert_eq!(a.field(), Some(Field::Composer(id)));
        a.run(quote, Rect::default(), &mut cx);
        let after = a.chats[&id].editor.draft.clone();
        assert_eq!(after.text, format!("{}\n\n{QUOTED}", before.text));
        assert_eq!(after.cursor, after.text.len());
        assert_eq!(after.revision, before.revision + 1);
        assert_eq!(after.attachments, before.attachments);
        assert_eq!(cx.copied, "sentinel");
        assert!(a.copy.is_none() && a.clipboard.is_none());
        assert!(a.take_effects().is_empty());
        key(&mut a, &mut cx, Key::Char('z'), Mods::CTRL);
        let editor = &a.chats[&id].editor;
        assert_eq!(editor.draft.text, before.text);
        assert_eq!(editor.draft.cursor, before.cursor);
        assert_eq!(editor.selection(), 0..before.text.len());
        assert_eq!(editor.draft.attachments, before.attachments);
        key(&mut a, &mut cx, Key::Char('y'), Mods::CTRL);
        assert_eq!(a.chats[&id].editor.draft.text, after.text);
        assert_eq!(a.chats[&other].editor.draft, original);
    }
}

#[test]
fn quote_requires_selection_and_expires_when_the_menu_closes() {
    let (mut a, id, mut cx) = conversation();
    a.chats.get_mut(&id).unwrap().editor = Editor::default();
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Apps, Mods::NONE);
    let stale = action(&a);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Apps, Mods::NONE);
    let current = action(&a);
    a.run(stale, Rect::default(), &mut cx);
    assert_eq!(action(&a), current);
    assert_eq!(a.chats[&id].editor.draft, Draft::default());
    a.run(current, Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].editor.draft.text, QUOTED);
    key(&mut a, &mut cx, Key::Char('z'), Mods::CTRL);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    a.focused = Some(Action::Doc(id));
    a.focus = Region::Document;
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Apps, Mods::NONE);
    assert_eq!(action(&a), Action::Disabled);
}

#[test]
fn quote_rejects_stale_or_incomplete_selections_and_preserves_input() {
    for expected in [L::QuoteIme, L::QuoteDraft, L::QuoteMissing, L::QuoteChanged] {
        let (mut a, id, mut cx) = conversation();
        frame(&mut a, 1280.);
        key(&mut a, &mut cx, Key::Apps, Mods::NONE);
        let quote = action(&a);
        let c = a.chats.get_mut(&id).unwrap();
        match expected {
            L::QuoteIme => c.editor.preedit = Preedit { text: "你".into(), cursor: None },
            L::QuoteDraft => c.editor.insert("changed", false),
            L::QuoteMissing => c.current_mut().unwrap().document.shed(0, 0..0),
            L::QuoteChanged => {
                let doc = &mut c.current_mut().unwrap().document;
                let mut block = doc.block(BlockId(0)).unwrap().clone();
                Arc::make_mut(&mut block).revision += 1;
                doc.supply([block]);
            }
            _ => unreachable!(),
        }
        let before = c.editor.draft.clone();
        let preedit = c.editor.preedit.clone();
        a.take_effects();
        a.run(quote, Rect::default(), &mut cx);
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(expected));
        assert_eq!(a.chats[&id].editor.draft, before);
        assert_eq!(a.chats[&id].editor.preedit, preedit);
        assert_eq!(cx.copied, "sentinel");
        assert!(a.take_effects().is_empty());
    }
}

#[test]
fn quote_only_targets_the_original_active_foreground_chat() {
    for switch in [true, false] {
        let (mut a, id, mut cx) = conversation();
        frame(&mut a, 1280.);
        key(&mut a, &mut cx, Key::Apps, Mods::NONE);
        let quote = action(&a);
        let before = a.chats[&id].editor.draft.clone();
        if switch {
            let other = *a.chats.iter().find(|(k, c)| **k != id && c.status.connection.is_some()).unwrap().0;
            a.layout.activate(a.layout.session_tab(other).unwrap()).unwrap();
            assert_eq!(a.current(), Some(other));
        } else {
            a.chats.get_mut(&id).unwrap().scope = Scope::Worker("worker".into());
        }
        a.take_effects();
        a.run(quote, Rect::default(), &mut cx);
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::QuoteChanged));
        assert_eq!(a.chats[&id].editor.draft, before);
        assert!(a.chats.iter().all(|(k, c)| *k == id || c.editor.draft == Draft::default()));
        assert!(a.take_effects().is_empty());
    }
}
