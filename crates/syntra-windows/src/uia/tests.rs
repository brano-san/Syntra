use super::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::Ole::{SafeArrayDestroy, OleInitialize, OleUninitialize};
use syntra_gfx::render::Rect;
use windows_core::w;

#[test]
fn providers_navigate_and_post_actions() -> Result<()> {
    let r = Rect::new(1., 2., 120., 20.);
    let root = Node::new(90, None, Role::Window, "Window", r);
    let list = Node::new(7, Some(90), Role::Tree, "Files", r);
    let mut item = Node::new(8, Some(7), Role::TreeItem, "Test", r);
    item.selected = Some(true);
    item.expanded = Some(false);
    item.focusable = true;
    let mut edit = Node::new(15, Some(90), Role::Edit, "Message", r);
    edit.value = Some("abc".into());
    edit.focusable = true;
    let mut tree = Tree { nodes: vec![root, list, item, edit], focus: Some(15) };
    // SAFETY: The STA owns the message-only window and all providers are released before teardown.
    unsafe {
        OleInitialize(None)?;
        let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 20, 20, Some(HWND_MESSAGE), None, None, None)?;
        let a = Access::new(hwnd, tree.clone()).unwrap();
        let fragment: IRawElementProviderFragment = a.root.cast()?;
        let list = fragment.Navigate(NavigateDirection_FirstChild)?;
        let selection: ISelectionProvider = list.cast::<IRawElementProviderSimple>()?.GetPatternProvider(UIA_SelectionPatternId)?.cast()?;
        let selected = selection.GetSelection()?;
        assert_eq!((*selected).rgsabound[0].cElements, 1);
        SafeArrayDestroy(selected)?;
        let item = list.Navigate(NavigateDirection_FirstChild)?;
        let simple: IRawElementProviderSimple = item.cast()?;
        simple.GetPatternProvider(UIA_ScrollItemPatternId)?.cast::<IScrollItemProvider>()?.ScrollIntoView()?;
        assert_eq!(a.next_event(), Some(Event::A11yReveal(8)));
        simple.GetPatternProvider(UIA_SelectionItemPatternId)?.cast::<ISelectionItemProvider>()?.Select()?;
        assert_eq!(a.next_event(), Some(Event::A11yInvoke(8)));
        simple.GetPatternProvider(UIA_ExpandCollapsePatternId)?.cast::<IExpandCollapseProvider>()?.Expand()?;
        assert_eq!(a.next_event(), Some(Event::A11yInvoke(8)));
        simple.GetPatternProvider(UIA_InvokePatternId)?.cast::<IInvokeProvider>()?.Invoke()?;
        assert_eq!(a.next_event(), Some(Event::A11yInvoke(8)));
        let edit = a.root.cast::<IRawElementProviderFragmentRoot>()?.GetFocus()?;
        edit.SetFocus()?;
        assert_eq!(a.next_event(), Some(Event::A11yFocus(15)));
        let value: IValueProvider = edit.cast::<IRawElementProviderSimple>()?.GetPatternProvider(UIA_ValuePatternId)?.cast()?;
        assert_eq!(String::from_utf16_lossy(&value.Value()?), "abc");
        value.SetValue(w!("новое"))?;
        assert_eq!(a.next_event(), Some(Event::A11ySetValue { id: 15, value: "новое".into() }));
        assert!(edit.cast::<IRawElementProviderSimple>()?.GetPatternProvider(UIA_ScrollItemPatternId).is_err());
        a.update(|current| {
            assert_eq!(current, &tree);
            None
        });
        tree.nodes[2].role = Role::ListItem;
        a.update(|_| Some(tree.clone()));
        simple.GetPatternProvider(UIA_ScrollItemPatternId)?.cast::<IScrollItemProvider>()?.ScrollIntoView()?;
        assert_eq!(a.next_event(), Some(Event::A11yReveal(8)));
        tree.nodes.pop();
        tree.focus = None;
        a.update(|_| Some(tree));
        assert!(value.Value().is_err());
        drop((value, selection, edit, simple, item, list, fragment, a));
        DestroyWindow(hwnd)?;
        OleUninitialize();
    }
    Ok(())
}

#[test]
fn diff_notifies_only_affected_parents_and_all_changed_properties() {
    let r = Rect::default();
    let mut tree = Tree { nodes: vec![Node::new(1, None, Role::Window, "Window", r), Node::new(2, Some(1), Role::List, "Chats", r)], focus: None };
    for id in 3..1003 {
        let mut item = Node::new(id, Some(2), Role::ListItem, "chat", r);
        item.selected = Some(true);
        tree.nodes.push(item);
    }
    let old = View::new(tree.clone());
    changes(&old, &View::new(tree.clone()), |_, _| panic!("unchanged"));
    tree.nodes.swap(70, 80);
    let n = &mut tree.nodes[2];
    n.name = "updated".into();
    n.selected = Some(false);
    n.enabled = false;
    n.bounds.w = 20.;
    let mut properties = Vec::new();
    let mut parents = Vec::new();
    changes(&old, &View::new(tree), |id, change| match change {
        Change::Structure => parents.push(id),
        Change::Property(key, _, _) => properties.push((id, key)),
        Change::Bounds(..) => properties.push((id, UIA_BoundingRectanglePropertyId)),
        Change::Event(_) => panic!("unexpected automation event"),
    });
    assert_eq!(parents, [2]);
    assert_eq!(properties.len(), 4);
    for key in [UIA_NamePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_IsEnabledPropertyId, UIA_BoundingRectanglePropertyId] {
        assert!(properties.contains(&(3, key)));
    }
}
