use super::*;
use side::Op;

#[test]
fn side_question_preserves_parent_and_excludes_partial_or_foreign_content() {
    let mut a = scene(2);
    let ids: Vec<_> = a.chats.iter().filter_map(|(&k, c)| c.status.connection.map(|_| k)).collect();
    assert_eq!(ids.len(), 2);
    for (i, &id) in ids.iter().enumerate() {
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Claude;
        c.editor.insert("draft", true);
        let s = c.current_mut().unwrap();
        let blocks = [("partial", false), ("password=hidden", true), (["amber", "violet"][i], true)]
            .into_iter()
            .enumerate()
            .map(|(i, (text, complete))| Arc::new(syntra_core::transcript::Block { id: BlockId(i as u32), at_ms: 0, revision: 1, body: Body::Assistant { key: "a".into(), text: text.into(), complete, summary: None, duration_ms: None } }))
            .collect::<Vec<_>>();
        s.document = Document::new(blocks.iter().map(|b| syntra_core::document::BlockMeta::of(b)).collect());
        s.document.supply(blocks);
        assert!(a.open_side(id, "Почему?"));
        assert!(a.sides[&id].visible);
    }
    let mut calls = 0;
    for effect in a.take_effects() {
        match effect {
            Effect::SideAsk { session, request, prompt, .. } => {
                let i = usize::from(session == ids[1]);
                assert!(prompt.contains(["amber", "violet"][i]));
                for absent in ["partial", "hidden", ["violet", "amber"][i]] {
                    assert!(!prompt.contains(absent));
                }
                a.side_reply(session, request, "reply".into(), true, false);
                calls += 1;
            }
            Effect::Submit(..) | Effect::Enqueue { .. } | Effect::Agent(..) => panic!(),
            _ => {}
        }
    }
    assert_eq!(calls, 2);
    for id in ids {
        a.side_action(id, Op::Close);
        assert!(a.open_side(id, "follow-up"));
        let request = a.take_effects().iter().find_map(|e| if let Effect::SideAsk { prompt, request, .. } = e { prompt.contains("reply").then_some(*request) } else { None }).unwrap();
        a.side_action(id, Op::Stop(request));
        assert_eq!(a.sides[&id].editor.draft.text, "follow-up");
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
        assert_eq!(a.chats[&id].current().unwrap().document.len(), 3);
    }
}
#[test]
fn right_drawer_at_fractional_scale_keeps_the_main_pane_at_minimum_width() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    assert!(a.open_side(id, ""));
    a.side_action(id, Op::Place);
    let scale = 212. / 96. * 1.2;
    let area = Rect::new(0., 0., 2067., 1500.);
    let main = a.split_side(id, area, scale);
    let child = a.sides[&id].bounds;
    assert_eq!(main.w, 420. * scale);
    assert_eq!(main.right(), child.x);
    assert_eq!(child.right(), area.right());
}

#[test]
fn adaptive_drawer_reflows_and_returns_without_touching_input() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.focus_field(Field::Composer(id));
    a.event(Event::Text("draft".into()), &mut cx);
    a.open_side(id, "");
    a.event(Event::Text("Вопрос مرحبا".into()), &mut cx);
    for (w, h) in [(1100., 700.), (600., 700.), (320., 360.), (850., 720.)] {
        let r = Rect::new(0., 0., w, h);
        let main = a.split_side(id, r, 1.);
        let child = a.sides[&id].bounds;
        if w >= 850. {
            assert!(main.w >= 420. && child.w >= 360.);
            assert_eq!(main.right(), child.x);
        } else {
            assert_eq!(main.bottom(), child.y);
        }
        assert_eq!(a.sides[&id].editor.draft.text, "Вопрос مرحبا");
    }
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(!a.sides[&id].visible);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
}
#[test]
fn copy_crossfade_holds_then_reverses() {
    let opacity = |ms| paint::copy_alpha(Duration::from_millis(ms), true);
    assert!(opacity(0) < opacity(60) && opacity(60) < opacity(120));
    assert_eq!(opacity(120), opacity(1220));
    assert!(opacity(1220) > opacity(1300) && opacity(1300) > opacity(1419));
    assert_eq!(opacity(1420), 0.);
    assert_eq!(paint::copy_alpha(Duration::ZERO, false), 1.);
}
#[test]
fn rail_drag_persists_last_width_and_cancel_is_lossless() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.event(Event::ReducedMotion(true), &mut cx);
    let width = a.settings.sidebar_width;
    let down = |x| Event::MouseDown { x, y: 200., button: MouseButton::Left, clicks: 1, mods: Mods::NONE };
    let movement = |x| Event::MouseMove { x, y: 200., mods: Mods::NONE };
    let up = |x| Event::MouseUp { x, y: 200., button: MouseButton::Left, mods: Mods::NONE };
    for cancel in [true, false] {
        frame(&mut a, 1280.);
        a.event(down(width), &mut cx);
        a.event(movement(60.), &mut cx);
        frame(&mut a, 1280.);
        assert_eq!(a.space.x, 60.);
        if cancel {
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        } else {
            a.event(up(60.), &mut cx);
        }
        assert_eq!(a.settings.sidebar_open, cancel);
        assert_eq!(a.settings.sidebar_width, width);
    }
    frame(&mut a, 1280.);
    a.event(down(9.), &mut cx);
    a.event(movement(180.), &mut cx);
    a.event(up(180.), &mut cx);
    assert!(a.settings.sidebar_open);
    assert_eq!(a.settings.sidebar_width, width);
}
#[test]
fn divider_double_click_equalizes_immediate_pair_only() {
    let mut a = scene(2);
    a.settings.reduce_motion = true;
    let mut cx = Window::default();
    a.layout.set_weights(&[], &[0.35, 0.65]).unwrap();
    let focused = a.layout.focused();
    frame(&mut a, 1600.);
    let r = rect(a.solved.dividers[0].area);
    a.event(Event::MouseDown { x: r.x, y: r.y + 100., button: MouseButton::Left, clicks: 2, mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1600.);
    assert!((a.solved.panes[0].1.w - a.solved.panes[1].1.w).abs() <= 1.);
    assert_eq!(a.layout.focused(), focused);
}
#[test]
fn unsupported_commands_keep_the_draft_without_a_turn_or_interrupt() {
    for provider in ProviderKind::ALL {
        let mut a = scene(1);
        a.settings.zcode = provider == ProviderKind::ZCode;
        let id = a.current().unwrap();
        let mut cx = Window::default();
        a.chats.get_mut(&id).unwrap().workers = Workers::default();
        for name in ["/stop", "/clean", "/modle", "/unknown.ext", "/review --publish", "/compact", "/logout", "/heapdump", "/debug-m-drop", "/side.invalid"] {
            if name == "/stop" && provider == ProviderKind::Claude {
                continue;
            }
            let c = a.chats.get_mut(&id).unwrap();
            c.meta.provider = provider;
            c.editor.select_all();
            c.editor.insert(name, false);
            a.run(Action::Submit(id, None), Rect::default(), &mut cx);
            assert_eq!(a.chats[&id].editor.draft.text, name);
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(..) | Effect::Enqueue { .. } | Effect::Agent(..))));
        }
    }
}
#[test]
fn side_draft_survives_reconnect_and_source_switch() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.open_side(id, "");
    a.event(Event::Text("primary".into()), &mut cx);
    a.chats.get_mut(&id).unwrap().status.connection = None;
    a.sync_sides();
    a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId::fresh());
    a.sync_sides();
    a.chats.get_mut(&id).unwrap().scope = Scope::Worker("builder".into());
    assert!(a.open_side(id, ""));
    assert_eq!(a.sides[&id].editor.draft.text, "");
    a.event(Event::Text("secondary".into()), &mut cx);
    a.chats.get_mut(&id).unwrap().scope = Scope::Foreground;
    assert!(a.open_side(id, ""));
    assert_eq!(a.sides[&id].editor.draft.text, "primary");
}

#[test]
fn side_validation_explains_local_rejections_without_contacting_the_provider() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        a.take_effects();
        assert!(!a.open_side(id, &"й".repeat(4097)));
        assert_eq!(a.toast.take().unwrap().0, a.lang().t(L::SideTooLong));
        let question = "token=private-value";
        assert!(a.open_side(id, question));
        assert_eq!(a.sides[&id].editor.draft.text, question);
        frame(&mut a, 1280.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name == a.lang().t(L::SideSensitive)));
        assert!(!a.open_side(id, "new question"));
        assert_eq!(a.sides[&id].editor.draft.text, question);
        assert!(!a.toast.as_ref().unwrap().0.contains("private-value"));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SideAsk { .. } | Effect::Submit(..) | Effect::Enqueue { .. } | Effect::Agent(..))));
    }
}
