use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

#[test]
fn prompts_search_and_settings_leave_the_composer_untouched() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.settings.reduce_motion = true;
    a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    let s = a.chats.get_mut(&id).unwrap().current_mut().unwrap();
    let target = BlockId(s.document.len() as u32);
    let text = format!("{}marker\n{}marker", "пример\n".repeat(34), "строка\n".repeat(50));
    let block = Arc::new(Block { id: target, at_ms: 0, revision: 1, body: Body::User { answers: None, key: NativeId::unique(), text: text.into(), attachments: vec![], delivery: Delivery::Accepted, steering: false } });
    let applied = s.document.apply(Patch::Put { meta: BlockMeta::of(&block), block });
    s.view.sync(applied, &s.document);
    frame(&mut a, 1280.);
    let has_toggle = |a: &App| a.chats[&id].current().unwrap().view.nodes().iter().any(|n| n.name == "Показать полностью");
    assert!(has_toggle(&a));
    a.setting(Setting::CollapsePrompts);
    frame(&mut a, 1280.);
    assert!(!has_toggle(&a));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SaveSettings(settings) if !settings.appearance.collapse_prompts)));
    a.setting(Setting::CollapsePrompts);
    frame(&mut a, 1280.);
    assert!(has_toggle(&a));
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    a.event(Event::Text("marker".into()), &mut cx);
    a.update(Update::SessionHits { session: id, query: "marker".into(), blocks: vec![target], complete: true });
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    let state = |a: &App| a.chats[&id].current().unwrap().view.state();
    assert!(state(&a).expanded.iter().any(|e| e.block == target));
    let first = state(&a).scroll;
    key(&mut a, &mut cx, Key::F(3), Mods::NONE);
    frame(&mut a, 1280.);
    assert_ne!(first, state(&a).scroll);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. })));
}

fn append_prompt(a: &mut App, id: SessionId) {
    let s = a.chats.get_mut(&id).unwrap().current_mut().unwrap();
    let block = Arc::new(Block { id: BlockId(s.document.len() as u32), at_ms: 0, revision: 1, body: Body::User { answers: None, key: NativeId::unique(), text: "Another prompt".into(), attachments: vec![], delivery: Delivery::Accepted, steering: false } });
    let applied = s.document.apply(Patch::Put { meta: BlockMeta::of(&block), block });
    s.view.sync(applied, &s.document);
}

#[test]
fn keyboard_navigation_returns_to_draft_and_saves_bookmarks() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().editor.insert("Unsent draft", false);
    append_prompt(&mut a, id);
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

#[test]
fn rail_and_reading_column_follow_each_pane_at_every_scale() {
    for (count, side, width, height) in [(1, Side::Right, 1420., 810.), (2, Side::Right, 1200., 810.), (3, Side::Right, 1200., 810.), (4, Side::Right, 1200., 810.), (2, Side::Bottom, 1200., 1060.)] {
        let mut a = scene(3);
        a.settings.reduce_motion = true;
        let mut layout = Layout::new();
        let mut sessions = Vec::new();
        for &pane in a.layout.focus_history().iter().take(count) {
            let id = a.layout.pane(pane).unwrap().tabs[0].session.unwrap();
            let tab = if sessions.is_empty() { layout.open_tab(layout.focused(), 0).unwrap() } else { layout.open_at(Destination::Root { side }).unwrap() };
            layout.set_session(tab, Some(id)).unwrap();
            sessions.push(id);
        }
        if count > 1 {
            layout.set_weights(&[], &vec![1.; count]).unwrap();
        }
        a.layout = layout;
        for &id in &sessions {
            append_prompt(&mut a, id);
        }
        let mut gfx = Gfx::new(TestText, 1024);
        let mut cx = Window::default();
        for scale in [1., 1.25, 1.5, 2.] {
            let screen = FrameInfo { scale, ..info(width * scale, height * scale) };
            a.event(Event::MouseLeave, &mut cx);
            a.frame(&mut gfx, screen);
            assert_eq!(a.solved.panes.len(), count);
            for &id in &sessions {
                let stream = a.chats[&id].current().unwrap();
                let pane = stream.bounds;
                let tick = stream.view.nodes().iter().find(|n| stream.view.prompt_button(n.id)).unwrap().bounds;
                let input = button(&a, &Action::Field(Field::Composer(id)));
                if pane.w > 900. * scale {
                    assert_eq!(input.w, 760. * scale);
                    assert!((input.x - pane.x - (pane.w - input.w + (38. - 6.) * scale) * 0.5).abs() <= 0.5);
                }
                let anchors: Vec<_> = sessions.iter().map(|s| a.chats[s].current().unwrap().view.state().scroll).collect();
                let y = tick.y + tick.h / 2.;
                a.event(Event::MouseMove { x: pane.x + 14. * scale, y, mods: Mods::NONE }, &mut cx);
                a.frame(&mut gfx, screen);
                for (&other, anchor) in sessions.iter().zip(anchors) {
                    let view = &a.chats[&other].current().unwrap().view;
                    assert_eq!(view.has_preview(), other == id);
                    assert_eq!(view.state().scroll, anchor);
                }
                assert_eq!(button(&a, &Action::Field(Field::Composer(id))), input);
                let stroke = gfx
                    .dl
                    .instances
                    .iter()
                    .find(|i| {
                        let [x, top, w, h] = i.rect;
                        let at = if pane.w <= 480. * scale {
                            (7., 7., 13., 15.)
                        } else if pane.w >= 600. * scale {
                            (14., 14., 24., 24.)
                        } else {
                            (7., 14., 15., 24.)
                        };
                        (at.0 * scale - 0.5..=at.1 * scale + 0.5).contains(&(x - pane.x)) && top <= y && y <= top + h && (at.2 * scale - 0.5..=at.3 * scale + 0.5).contains(&w)
                    })
                    .unwrap();
                let gap = if pane.w >= 600. * scale { 16. } else { 6. };
                assert!(input.x >= stroke.rect[0] + stroke.rect[2] + gap * scale - 1.);
                assert!(tick.right() >= stroke.rect[0] + stroke.rect[2] && tick.right() < input.x);
                let view = &a.chats[&id].current().unwrap().view;
                for node in view.nodes().iter().filter(|n| n.role == Role::ListItem) {
                    assert_eq!(node.bounds.x, input.x);
                    assert!((node.bounds.w - input.w).abs() < 0.01);
                }
                let mut footer = a.surface.hits.iter().filter(|h| a.surface.actions[h.action].2 == Region::Composer && pane.contains(h.area.x, pane.y) && h.area.y >= input.bottom() && h.area.y < input.bottom() + 70. * scale).peekable();
                assert!(footer.peek().is_some());
                for h in footer {
                    assert!(h.area.x >= input.x - 0.5 && h.area.right() <= input.right() + 0.5);
                }
            }
        }
    }
}
