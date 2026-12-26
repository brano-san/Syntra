use super::*;
use syntra_gfx::render::Rect;
use std::cell::RefCell;

fn node(id: u64, parent: Option<u64>, role: Role) -> Node {
    Node::new(id, parent, role, "Item", Rect::new(1., 2., 32., 16.))
}

#[test]
fn rejects_cycles_and_duplicate_ids() {
    let root = node(4, None, Role::Window);
    for nodes in [vec![root.clone(), node(4, Some(4), Role::Pane)], vec![root, node(1, Some(2), Role::Pane), node(2, Some(1), Role::Pane)]] {
        assert!(Win::build(Tree { nodes, focus: None }, (0, 0)).is_none());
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
    let window = Win::build(tree, (10, 20)).ok_or("valid accessibility tree was rejected")?;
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
fn settings_recognize_portal_variants() {
    let event = |ns: &str, name: &str, v| portal::change(&[Arg::S(ns.into()), Arg::S(name.into()), Arg::L(vec![Arg::I(v)])]);
    assert_eq!(event(APPEARANCE, "color-scheme", 1), Some(Event::ThemeChanged { dark: true }));
    assert_eq!(event(APPEARANCE, "color-scheme", 2), Some(Event::ThemeChanged { dark: false }));
    assert_eq!(event(GNOME_INTERFACE, "enable-animations", 0), Some(Event::ReducedMotion(true)));
    assert_eq!(event(APPEARANCE, "reduced-motion", 1), Some(Event::ReducedMotion(true)));
    assert_eq!(event("other", "color-scheme", 2), None);
}
