use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::records::Scroll;
use syntra_core::transcript::Block;

fn append(a: &mut App, id: SessionId, body: Body) -> Arc<Block> {
    let c = &a.chats[&id];
    let block = Arc::new(Block { id: BlockId(c.blocks), revision: 1, at_ms: now_ms(), body });
    publish(a, id, block.clone());
    block
}

fn delivery(a: &mut App, id: SessionId, mut block: Arc<Block>, next: Delivery) {
    let prompt = Arc::make_mut(&mut block);
    let Body::User { delivery, .. } = &mut prompt.body else { panic!() };
    *delivery = next;
    prompt.revision += 1;
    publish(a, id, block);
}

fn publish(a: &mut App, id: SessionId, block: Arc<Block>) {
    let c = &a.chats[&id];
    let patch = Patch::Put { meta: BlockMeta::of(&block), block };
    a.update(Update::Session(Batch { session: id, from: c.revision, through: c.revision + 1, changes: Arc::new(vec![Change::Block { stream: Scope::Foreground, patch }]) }));
    a.drain();
}

fn reply(text: String) -> Body {
    Body::Assistant { key: NativeId::unique(), text, complete: false, summary: None, duration_ms: None }
}

fn setup(panes: usize) -> (App, Window, SessionId) {
    let mut a = scene(panes);
    a.settings.reduce_motion = true;
    a.settings.appearance.collapse_prompts = false;
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    a.focus_field(Field::Composer(id));
    append(&mut a, id, reply("line\n".repeat(80)));
    frame(&mut a, 1400.);
    (a, Window::default(), id)
}

fn wheel(a: &mut App, cx: &mut Window, id: SessionId, dy: f32, precise: bool) {
    let area = button(a, &Action::Doc(id));
    a.event(Event::Wheel { x: area.x + area.w / 2., y: area.y + area.h / 2., dx: 0., dy, precise, mods: Mods::NONE }, cx);
}

fn submit(a: &mut App, cx: &mut Window, id: SessionId, by_key: bool) -> Submission {
    if by_key {
        key(a, cx, Key::Enter, Mods::NONE);
    } else {
        let r = button(a, &Action::Submit(id, None));
        let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
        a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
        a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
    }
    a.take_effects().into_iter().find_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).unwrap()
}

fn accepted(a: &mut App, p: Submission) -> Arc<Block> {
    let id = p.session;
    a.update(Update::SubmissionResult { session: id, message: p.message.clone(), stored: true });
    a.drain();
    append(a, id, Body::User { answers: None, key: p.message, text: p.text, attachments: p.attachments, delivery: Delivery::Accepted, steering: false })
}

fn assert_bottom(a: &App, id: SessionId) {
    let s = a.chats[&id].current().unwrap();
    assert_eq!(s.view.state().scroll, Scroll::Follow);
    assert!(s.view.remaining().abs() <= 0.5);
    assert!(!a.surface.actions.iter().any(|(_, action, _)| *action == Action::Latest(id)));
    assert!(s.visible.contains(&(s.document.len() as u32 - 1)));
}

#[test]
fn third_review_stop_is_available_while_claude_waits_for_a_turn() {
    let (mut a, mut cx, id) = setup(1);
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    let connection = a.chats[&id].status.connection.unwrap();
    let expected = Effect::StopDeliveryWait { session: id, connection, message: "question".into() };
    let prompt = append(&mut a, id, Body::User { answers: None, key: "question".into(), text: "Question".into(), attachments: vec![], delivery: Delivery::Sent, steering: false });
    for (width, language) in [(500., Language::Russian), (1280., Language::English)] {
        a.settings.language = language;
        frame(&mut a, width);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name == a.lang().t(L::Stop)));
        let node = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::StopDeliveryWait(..))).unwrap().0;
        a.take_effects();
        a.event(Event::A11yInvoke(node), &mut cx);
        assert!(a.take_effects().contains(&expected));
    }
    a.focus_field(Field::Composer(id));
    a.take_effects();
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(!a.take_effects().contains(&expected));
    a.run_fork_command(id, "stop", "");
    assert!(a.take_effects().contains(&expected));
    delivery(&mut a, id, prompt, Delivery::Unconfirmed);
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|(_, act, _)| matches!(act, Action::StopDeliveryWait(..))));
    a.run(Action::StopDeliveryWait(id, connection, "question".into()), Rect::default(), &mut cx);
    assert!(!a.take_effects().contains(&expected));
}

#[test]
fn visible_end_is_captured_before_draft_clear_and_not_recomputed_from_the_new_prompt() {
    for by_key in [true, false] {
        let (mut a, mut cx, id) = setup(1);
        for text in ["short prompt".to_owned(), "multiline prompt with some wrapping ".repeat(1200) + "\nfinal line"] {
            a.event(Event::Text(text), &mut cx);
            frame(&mut a, 1400.);
            wheel(&mut a, &mut cx, id, 0.07, true);
            frame(&mut a, 1400.);
            let s = a.chats[&id].current().unwrap();
            assert!(s.view.following());
            assert!(matches!(s.view.state().scroll, Scroll::Reading { .. }));
            let p = submit(&mut a, &mut cx, id, by_key);
            let prompt = accepted(&mut a, p);
            for width in [1400., 820., 1160.] {
                frame(&mut a, width);
                assert_bottom(&a, id);
            }
            append(&mut a, id, reply("new streamed lines\n".repeat(36)));
            frame(&mut a, 1400.);
            assert_bottom(&a, id);
            delivery(&mut a, id, prompt, Delivery::Accepted);
        }
    }
}

#[test]
fn reading_before_during_and_after_submission_cancels_follow_until_the_user_returns() {
    for timing in 0..3 {
        let (mut a, mut cx, id) = setup(2);
        let other = a.visible_session_ids().find(|&s| s != id).unwrap();
        append(&mut a, other, reply("other pane\n".repeat(80)));
        a.chats.get_mut(&other).unwrap().current_mut().unwrap().view.reveal(BlockId(1));
        a.event(Event::Text("new prompt\n".repeat(25)), &mut cx);
        frame(&mut a, 1400.);
        let other_scroll = a.chats[&other].current().unwrap().view.state().scroll;
        if timing == 0 {
            wheel(&mut a, &mut cx, id, 12., true);
            frame(&mut a, 1400.);
        }
        let p = submit(&mut a, &mut cx, id, true);
        if timing == 1 {
            wheel(&mut a, &mut cx, id, 12., true);
            frame(&mut a, 1400.);
        }
        let before = a.chats[&id].current().unwrap().view.state().scroll;
        accepted(&mut a, p);
        frame(&mut a, 1400.);
        if timing == 2 {
            assert_bottom(&a, id);
            wheel(&mut a, &mut cx, id, 12., true);
            frame(&mut a, 1400.);
        }
        let s = a.chats[&id].current().unwrap();
        let reading = s.view.state().scroll;
        assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Latest(id)) && matches!(reading, Scroll::Reading { .. }));
        if timing != 2 {
            assert_eq!(reading, before);
        }
        append(&mut a, id, reply("more text\n".repeat(200)));
        frame(&mut a, 1400.);
        assert_eq!(a.chats[&id].current().unwrap().view.state().scroll, reading);
        wheel(&mut a, &mut cx, id, -10000., true);
        frame(&mut a, 1400.);
        append(&mut a, id, reply("another stream\n".repeat(40)));
        frame(&mut a, 1400.);
        assert_bottom(&a, id);
        assert_eq!(a.chats[&other].current().unwrap().view.state().scroll, other_scroll);
    }
}

#[test]
fn returning_to_the_visible_end_resumes_streaming_but_a_small_scroll_up_cancels_it() {
    let (mut a, mut cx, id) = setup(1);
    a.event(Event::Text("new prompt".into()), &mut cx);
    let p = submit(&mut a, &mut cx, id, true);
    accepted(&mut a, p);
    append(&mut a, id, reply("streaming\n".repeat(80)));
    frame(&mut a, 1400.);
    wheel(&mut a, &mut cx, id, 12., true);
    frame(&mut a, 1400.);
    assert!(!a.chats[&id].current().unwrap().view.following());
    wheel(&mut a, &mut cx, id, -11.93, true);
    frame(&mut a, 1400.);
    assert!(a.chats[&id].current().unwrap().view.following());
    append(&mut a, id, reply("more lines\n".repeat(20)));
    frame(&mut a, 1400.);
    assert_bottom(&a, id);
    wheel(&mut a, &mut cx, id, 0.07, true);
    frame(&mut a, 1400.);
    let reading = a.chats[&id].current().unwrap().view.state().scroll;
    assert!(matches!(reading, Scroll::Reading { .. }));
    append(&mut a, id, reply("still streaming\n".repeat(20)));
    frame(&mut a, 1400.);
    assert_eq!(a.chats[&id].current().unwrap().view.state().scroll, reading);
}

#[test]
fn rapid_queued_sends_capture_the_end_and_respect_an_unpainted_wheel_event() {
    let (mut a, mut cx, id) = setup(1);
    a.chats.get_mut(&id).unwrap().status.turn = Some(syntra_core::session::Turn { id: "running".into(), origin: TurnOrigin::Unknown, started_ms: now_ms(), interrupting: false });
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        a.event(Event::Text(text.into()), &mut cx);
        wheel(&mut a, &mut cx, id, 0.07, true);
        frame(&mut a, 1400.);
        if n == 2 {
            wheel(&mut a, &mut cx, id, 8., false);
        }
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let item = a.take_effects().into_iter().find_map(|e| if let Effect::Enqueue { item, .. } = e { Some(item) } else { None }).unwrap();
        assert_eq!(item.draft.text, text);
        a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: true });
        a.drain();
        append(&mut a, id, reply("streaming update\n".repeat(12)));
        frame(&mut a, 1400.);
        if n == 2 {
            assert!(matches!(a.chats[&id].current().unwrap().view.state().scroll, Scroll::Reading { .. }));
            assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Latest(id)));
        } else {
            assert_bottom(&a, id);
        }
    }
}

#[test]
fn first_overflow_keeps_the_last_line_or_fold_control_visible_after_preview_load() {
    for collapsed in [false, true] {
        let (mut a, mut cx, id) = setup(1);
        a.settings.appearance.collapse_prompts = collapsed;
        let c = a.chats.get_mut(&id).unwrap();
        c.blocks = 0;
        let s = c.current_mut().unwrap();
        s.document = Document::new(vec![]);
        s.view = TranscriptView::new(id, ViewState::default());
        append(&mut a, id, reply("first reply".into()));
        let source = TargetPath { target: Target::Local, path: "D:/Projects/preview.png".into() };
        a.chats.get_mut(&id).unwrap().editor.draft.attachments.push(Attachment { source, image: true, media_type: "image/png".into() });
        a.event(Event::Text("another line\n".repeat(75) + "final line"), &mut cx);
        frame(&mut a, 1400.);
        assert!(a.chats[&id].current().unwrap().view.autoscroll_area().is_none());
        let p = submit(&mut a, &mut cx, id, true);
        accepted(&mut a, p);
        frame(&mut a, 1400.);
        assert_bottom(&a, id);
        let key = a.take_effects().into_iter().find_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(key) } else { None }).unwrap();
        a.update(Update::Image { key, image: Ok(DecodedImage { width: 96, height: 256, original: (96, 256), rgba: vec![255; 4 * 96 * 256] }) });
        let gfx = frame(&mut a, 1400.);
        assert!(gfx.textures.visible_keys().any(|k| k == key));
        assert_bottom(&a, id);
        let view = &a.chats[&id].current().unwrap().view;
        if !collapsed {
            assert!(view.autoscroll_area().is_some());
        }
        let end = if collapsed { "Показать полностью" } else { "final line" };
        let node = view.nodes().iter().find(|n| n.name.contains(end)).unwrap();
        assert!(node.bounds.bottom() <= button(&a, &Action::Doc(id)).bottom() + 0.5);
    }
}

#[test]
fn delayed_insertion_and_virtualized_history_restore_the_originating_tab() {
    let (mut a, mut cx, id) = setup(1);
    let tail = Arc::new(Block { id: BlockId(4095), revision: 1, at_ms: now_ms(), body: reply("history\n".repeat(80)) });
    let mut metas = vec![BlockMeta::of(&tail); 4096];
    let c = a.chats.get_mut(&id).unwrap();
    c.blocks = metas.len() as u32;
    let s = c.current_mut().unwrap();
    s.document = Document::new(metas.clone());
    s.document.supply([tail.clone()]);
    s.view = TranscriptView::new(id, ViewState::default());
    let tab = a.active().unwrap();
    a.event(Event::Text("delayed user message".into()), &mut cx);
    frame(&mut a, 1400.);
    wheel(&mut a, &mut cx, id, 0.07, true);
    frame(&mut a, 1400.);
    let p = submit(&mut a, &mut cx, id, true);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    frame(&mut a, 1400.);
    let other = a.current().unwrap();
    assert_ne!(other, id);
    let other_scroll = a.chats[&other].current().unwrap().view.state().scroll;
    let latest = accepted(&mut a, p);
    frame(&mut a, 1400.);
    assert_eq!(a.current(), Some(other));
    assert_eq!(a.chats[&other].current().unwrap().view.state().scroll, other_scroll);
    assert_eq!(a.chats[&id].saved.scroll, Scroll::Follow);
    let r = button(&a, &Action::Tab(tab));
    a.run(Action::Tab(tab), r, &mut cx);
    frame(&mut a, 1400.);
    metas.push(BlockMeta::of(&latest));
    a.update(Update::Index { session: id, stream: Scope::Foreground, through: a.chats[&id].revision, metas });
    frame(&mut a, 1400.);
    a.update(Update::Blocks { session: id, stream: Scope::Foreground, requested: 4095..4097, blocks: vec![tail, latest] });
    frame(&mut a, 1400.);
    assert_bottom(&a, id);
    assert!(a.chats[&id].current().unwrap().view.nodes().iter().any(|n| n.name.contains("delayed user message")));
}
