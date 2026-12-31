use super::*;
use syntra_gfx::render::Rect;
use std::cell::RefCell;
use syntra_gfx::a11y::TextSelection;

fn node(id: u64, parent: Option<u64>, role: Role) -> Node {
    Node::new(id, parent, role, "Item", Rect::new(1., 2., 32., 16.))
}

#[test]
fn only_a_cancelled_portal_dialog_is_silent() {
    let answer = |code, uris: &[&str]| {
        let uris = Arg::L(uris.iter().map(|uri| Arg::S((*uri).into())).collect());
        portal::chosen(&[Arg::I(code), Arg::L(vec![Arg::L(vec![Arg::S("uris".into()), Arg::L(vec![uris])])])])
    };
    assert_eq!(answer(0, &["file:///tmp/a%20b"]), Some(vec!["/tmp/a b".into()]));
    assert_eq!(answer(1, &[]), Some(Vec::new()));
    assert_eq!(answer(2, &[]), None);
    assert_eq!(answer(0, &["sftp://host/file"]), None);
    assert_eq!(portal::chosen(&[]), None);
}

#[test]
fn rejects_cycles_and_duplicate_ids() {
    let root = node(4, None, Role::Window);
    for nodes in [vec![root.clone(), node(4, Some(4), Role::Pane)], vec![root, node(1, Some(2), Role::Pane), node(2, Some(1), Role::Pane)]] {
        assert!(Win::build(Tree { nodes, focus: None }, (0, 0), true).is_none());
    }
}

#[test]
fn maps_ids_to_paths_and_dispatches_actions() -> Result<(), &'static str> {
    let mut edit = node(100, Some(77), Role::Edit);
    edit.focusable = true;
    edit.value = Some("A漢🙂B".into());
    let mut disabled = node(13, Some(77), Role::Button);
    disabled.enabled = false;
    let tree = Tree { nodes: vec![edit, node(11, Some(77), Role::Button), node(77, None, Role::Window), disabled], focus: Some(100) };
    let window = Win::build(tree, (10, 20), true).ok_or("valid accessibility tree was rejected")?;
    let hub = Hub { windows: vec![window], events: Vec::new() };
    let events = RefCell::new(Vec::new());
    let mut app_id = 0;
    let mut answer = Answer { hub: &hub, parent: &Ref::Null, app_id: &mut app_id, act: &|_, e| events.borrow_mut().push(e) };
    let path = |id| Ref::Node(1, id).path();
    assert_eq!(answer.call(&path(77), ACCESSIBLE, "GetChildAtIndex", &[Arg::I(0)]), Ok(vec![V::Ref(Ref::Node(1, 100))]));
    assert_eq!(answer.call(&path(100), COMPONENT, "GetPosition", &[Arg::I(0)]), Ok(vec![V::I(11), V::I(22)]));
    assert_eq!(answer.call(&path(100), TEXT, "GetText", &[Arg::I(1), Arg::I(3)]), Ok(vec![V::S("漢🙂".into())]));
    for (id, ok) in [(11, true), (13, false)] {
        assert_eq!(answer.call(&path(id), ACTION, "DoAction", &[Arg::I(0)]), Ok(vec![V::B(ok)]));
    }
    assert_eq!(answer.call(&path(100), COMPONENT, "GrabFocus", &[]), Ok(vec![V::B(true)]));
    assert_eq!(answer.call(&path(100), EDITABLE, "SetTextContents", &[Arg::S("Привет".into())]), Ok(vec![V::B(true)]));
    assert_eq!(events.into_inner(), vec![Event::A11yInvoke(11), Event::A11yFocus(100), Event::A11ySetValue { id: 100, value: "Привет".into() }]);
    Ok(())
}

#[test]
fn orca_tracks_window_focus_unicode_edits_and_reversed_selection() {
    let mut hub = Hub { windows: Vec::new(), events: Vec::new() };
    let frame = |value: &str, anchor_byte, caret_byte, active| {
        let mut edit = node(9, Some(1), Role::Edit);
        edit.value = Some(value.into());
        edit.text_selection = Some(TextSelection { anchor_byte, caret_byte });
        edit.focusable = true;
        Win::build(Tree { nodes: vec![node(1, None, Role::Window), edit], focus: Some(9) }, (0, 0), active)
    };
    update(&mut hub, frame("Я🙂Z", 6, 6, false));
    assert!(hub.windows[0].tree.focus.is_none());
    hub.events.clear();
    update(&mut hub, frame("Я🙂Z", 6, 6, true));
    assert!(hub.events.iter().any(|e| e.iface == WINDOW_EVENTS && e.member == "Activate"));
    assert!(hub.events.iter().any(|e| e.iface == FOCUS_EVENTS && e.at == Ref::Node(1, 9)));
    let root = node_info(locate(&hub, &Ref::Node(1, 1)).unwrap());
    assert_ne!(root.states[0] & (1 << 1), 0);
    hub.events.clear();
    update(&mut hub, frame("Я中文Z", 8, 2, true));
    let events: Vec<_> = hub.events.iter().map(|e| (e.member, e.detail, e.d1, e.d2, e.any.clone())).collect();
    assert_eq!(events, [("TextChanged", "delete", 1, 1, V::S("🙂".into())), ("TextChanged", "insert", 1, 2, V::S("中文".into())), ("TextSelectionChanged", "", 0, 0, V::I(0)), ("TextCaretMoved", "", 1, 0, V::I(0)),]);
    let path = Ref::Node(1, 9).path();
    let mut answer = Answer { hub: &hub, parent: &Ref::Null, app_id: &mut 0, act: &|_, _| {} };
    assert_eq!(answer.call(&path, PROPERTIES, "Get", &[Arg::S(TEXT.into()), Arg::S("CaretOffset".into())]), Ok(vec![V::Var(Box::new(V::I(1)))]));
    assert_eq!(answer.call(&path, TEXT, "GetNSelections", &[]), Ok(vec![V::I(1)]));
    assert_eq!(answer.call(&path, TEXT, "GetSelection", &[Arg::I(0)]), Ok(vec![V::I(1), V::I(3)]));
    assert_eq!(answer.call(&path, TEXT, "GetTextAtOffset", &[Arg::I(2), Arg::I(0)]), Ok(vec![V::S("文".into()), V::I(2), V::I(3)]));
    assert_eq!(answer.call(&path, TEXT, "GetAttributeRun", &[Arg::I(1), Arg::I(1)]), Ok(vec![V::Dict(Vec::new()), V::I(0), V::I(4)]));
    hub.events.clear();
    update(&mut hub, frame("Я中文Z", 8, 2, true));
    assert!(hub.events.is_empty());
    update(&mut hub, frame("Я中文Z", 8, 2, false));
    assert!(hub.events.iter().any(|e| e.iface == WINDOW_EVENTS && e.member == "Deactivate"));
    assert_eq!(hub.windows[0].tree.focus, None);
}

#[test]
fn menu_changes_only_report_the_attached_subtree_at_its_real_index() {
    let mut hub = Hub { windows: Vec::new(), events: Vec::new() };
    let plain = vec![node(1, None, Role::Window), node(2, Some(1), Role::Edit)];
    let frame = |nodes| Win::build(Tree { nodes, focus: Some(2) }, (0, 0), true);
    update(&mut hub, frame(plain.clone()));
    hub.events.clear();
    let mut open = plain.clone();
    open.extend([node(3, Some(1), Role::Dialog), node(4, Some(3), Role::MenuItem)]);
    update(&mut hub, frame(open));
    update(&mut hub, frame(plain));
    assert_eq!(hub.events, ["add", "remove"].map(|detail| Ev::object(Ref::Node(1, 1), "ChildrenChanged", detail, 1, V::Ref(Ref::Node(1, 3)))));
}

#[test]
fn settings_recognize_portal_variants() {
    let event = |ns: &str, name: &str, v| portal::change(&mut portal::Motion::default(), &[Arg::S(ns.into()), Arg::S(name.into()), Arg::L(vec![Arg::I(v)])]);
    assert_eq!(event(APPEARANCE, "color-scheme", 1), Some(Event::ThemeChanged { dark: true }));
    assert_eq!(event(APPEARANCE, "color-scheme", 2), Some(Event::ThemeChanged { dark: false }));
    assert_eq!(event(GNOME_INTERFACE, "enable-animations", 0), Some(Event::ReducedMotion(true)));
    assert_eq!(event(APPEARANCE, "reduced-motion", 1), Some(Event::ReducedMotion(true)));
    assert_eq!(event("other", "color-scheme", 2), None);
}

#[test]
fn marked_menu_items_report_checked_state_and_value_with_help() {
    let mut hub = Hub { windows: Vec::new(), events: Vec::new() };
    let frame = |on, value: &str| {
        let mut switch = node(2, Some(1), Role::MenuItem);
        switch.mark = Some(Mark::Toggle(on));
        switch.value = Some(value.into());
        switch.help = Some("Reduces spacing".into());
        let mut choice = node(3, Some(1), Role::MenuItem);
        choice.mark = Some(Mark::Choice(on));
        Win::build(Tree { nodes: vec![node(1, None, Role::Window), switch, choice], focus: None }, (0, 0), true)
    };
    update(&mut hub, frame(false, "Off"));
    hub.events.clear();
    update(&mut hub, frame(true, "On"));
    let info = |id| node_info(locate(&hub, &Ref::Node(1, id)).unwrap());
    assert_eq!(info(2).description, "On · Reduces spacing");
    assert_eq!((info(2).role.0, info(3).role.0), (8, 45));
    for id in [2, 3] {
        let states = info(id).states;
        assert_ne!(states[0] & (1 << 4), 0);
        assert_ne!(states[1] & (1 << (41 - 32)), 0);
        assert_eq!(states[0] & (1 << 22 | 1 << 23), 0);
        assert!(hub.events.contains(&state_event(Ref::Node(1, id), "checked", true)));
    }
    assert!(hub.events.contains(&Ev::object(Ref::Node(1, 2), "PropertyChange", "accessible-description", 0, V::S("On · Reduces spacing".into()))));
}

#[test]
fn a_read_only_field_refuses_a_new_value_at_once() {
    let frame = |read_only| {
        let mut edit = node(2, Some(1), Role::Edit);
        edit.read_only = read_only;
        Win::build(Tree { nodes: vec![node(1, None, Role::Window), edit], focus: None }, (0, 0), true)
    };
    for read_only in [true, false] {
        let mut hub = Hub { windows: Vec::new(), events: Vec::new() };
        update(&mut hub, frame(read_only));
        let events = RefCell::new(Vec::new());
        let mut app_id = 0;
        let mut answer = Answer { hub: &hub, parent: &Ref::Null, app_id: &mut app_id, act: &|_, e| events.borrow_mut().push(e) };
        assert_eq!(answer.call(&Ref::Node(1, 2).path(), EDITABLE, "SetTextContents", &[Arg::S("text".into())]), Ok(vec![V::B(!read_only)]));
        assert_eq!(events.into_inner().len(), usize::from(!read_only));
        assert_eq!(node_info(locate(&hub, &Ref::Node(1, 2)).unwrap()).states[0] & (1 << 7) == 0, read_only);
    }
}

#[test]
fn either_portal_key_keeps_motion_reduced() {
    let change = |motion: &mut portal::Motion, ns: &str, name: &str, v| portal::change(motion, &[Arg::S(ns.into()), Arg::S(name.into()), Arg::L(vec![Arg::I(v)])]);
    for (animations, reduced, expected) in [(0, 0, true), (0, 1, true), (1, 1, true), (1, 0, false)] {
        let keys = [(GNOME_INTERFACE, "enable-animations", animations), (APPEARANCE, "reduced-motion", reduced)];
        for order in [[0, 1], [1, 0]] {
            let mut motion = portal::Motion::default();
            let last = order.map(|k| change(&mut motion, keys[k].0, keys[k].1, keys[k].2))[1].clone();
            assert_eq!(last, Some(Event::ReducedMotion(expected)), "{animations} {reduced} {order:?}");
        }
    }
    let mut motion = portal::Motion::default();
    change(&mut motion, APPEARANCE, "reduced-motion", 1);
    assert_eq!(change(&mut motion, GNOME_INTERFACE, "enable-animations", 1), Some(Event::ReducedMotion(true)));
    assert_eq!(change(&mut motion, APPEARANCE, "reduced-motion", 0), Some(Event::ReducedMotion(false)));
}

#[test]
fn toggle_buttons_report_the_state_they_expose() {
    let mut hub = Hub { windows: Vec::new(), events: Vec::new() };
    let frame = |role, selected| {
        let mut item = node(2, Some(1), role);
        item.selected = Some(selected);
        Win::build(Tree { nodes: vec![node(1, None, Role::Window), item], focus: None }, (0, 0), true)
    };
    for (role, detail) in [(Role::ToggleButton, "checked"), (Role::Tab, "selected"), (Role::ListItem, "selected")] {
        update(&mut hub, None);
        update(&mut hub, frame(role, false));
        hub.events.clear();
        update(&mut hub, frame(role, true));
        assert_eq!(hub.events, [state_event(Ref::Node(1, 2), detail, true)]);
    }
}
