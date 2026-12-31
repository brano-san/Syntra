use super::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::Ole::{SafeArrayDestroy, OleInitialize, OleUninitialize};
use syntra_gfx::render::Rect;
use windows_core::w;

#[test]
fn review_empty_final_line_has_no_preceding_text() -> Result<()> {
    let mut edit = Node::new(15, None, Role::Edit, "Message", Rect::default());
    edit.value = Some("abc\n".into());
    // SAFETY: The test STA owns its message-only window and all text ranges.
    unsafe {
        OleInitialize(None)?;
        let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 20, 20, Some(HWND_MESSAGE), None, None, None)?;
        let access = Access::new(hwnd, Tree { nodes: vec![edit], focus: Some(15) }).unwrap();
        let provider: ITextProvider = access.root.GetPatternProvider(UIA_TextPatternId)?.cast()?;
        for unit in [TextUnit_Line, TextUnit_Paragraph, TextUnit_Character] {
            let caret = provider.DocumentRange()?;
            caret.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &caret, TextPatternRangeEndpoint_End)?;
            caret.ExpandToEnclosingUnit(unit)?;
            assert!(caret.GetText(-1)?.is_empty());
            assert_eq!(caret.MoveEndpointByUnit(TextPatternRangeEndpoint_End, unit, 1)?, 0);
        }
        for unit in [TextUnit_Line, TextUnit_Paragraph] {
            let line = provider.DocumentRange()?;
            assert_eq!(line.Move(unit, 1)?, 1);
            assert!(line.GetText(-1)?.is_empty());
            assert_eq!(line.Move(unit, 1)?, 0);
            assert_eq!(line.Move(unit, -1)?, -1);
            line.ExpandToEnclosingUnit(unit)?;
            assert_eq!(String::from_utf16_lossy(&line.GetText(-1)?), "abc\n");
        }
        drop((provider, access));
        DestroyWindow(hwnd)?;
        OleUninitialize();
    }
    Ok(())
}

#[test]
fn text_pattern_tracks_reversed_selection_caret_and_graphemes() -> Result<()> {
    use syntra_gfx::a11y::TextSelection;
    use windows::Win32::System::Ole::SafeArrayGetElement;
    let mut edit = Node::new(15, None, Role::Edit, "Message", Rect::default());
    edit.value = Some("Я🙂Z e\u{301}\nlast".into());
    edit.text_selection = Some(TextSelection { anchor_byte: 6, caret_byte: 2 });
    let mut tree = Tree { nodes: vec![edit], focus: Some(15) };
    // SAFETY: This test STA owns the message-only window, arrays and all COM references.
    unsafe {
        OleInitialize(None)?;
        let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 20, 20, Some(HWND_MESSAGE), None, None, None)?;
        let access = Access::new(hwnd, tree.clone()).unwrap();
        let provider: ITextProvider = access.root.GetPatternProvider(UIA_TextPatternId)?.cast()?;
        let selection = || -> Result<ITextRangeProvider> {
            let array = provider.GetSelection()?;
            assert_eq!((*array).rgsabound[0].cElements, 1);
            let mut item: Option<ITextRangeProvider> = None;
            SafeArrayGetElement(array, &0, std::ptr::from_mut(&mut item).cast())?;
            SafeArrayDestroy(array)?;
            Ok(item.unwrap())
        };
        let span = selection()?;
        assert_eq!(String::from_utf16_lossy(&span.GetText(-1)?), "🙂");
        assert!(span.GetText(1)?.is_empty());
        assert_eq!(String::from_utf16_lossy(&span.GetText(2)?), "🙂");
        let copy = span.Clone()?;
        assert!(span.Compare(&copy)?.as_bool());
        assert_eq!(span.Move(TextUnit_Character, 1)?, 1);
        assert_eq!(String::from_utf16_lossy(&span.GetText(-1)?), "Z");
        assert_eq!(span.Move(TextUnit_Character, 2)?, 2);
        assert_eq!(String::from_utf16_lossy(&span.GetText(-1)?), "e\u{301}");
        copy.Select()?;
        assert_eq!(access.next_event(), Some(Event::A11ySelect { id: 15, start: 2, end: 6 }));
        let prev = View::new(tree.clone());
        tree.nodes[0].text_selection = Some(TextSelection { anchor_byte: 2, caret_byte: 2 });
        let mut events = vec![];
        changes(&prev, &View::new(tree.clone()), |_, e| {
            if let Change::Event(id) = e {
                events.push(id)
            }
        });
        assert_eq!(events, [UIA_Text_TextSelectionChangedEventId]);
        access.update(|_| Some(tree));
        let caret = selection()?;
        assert!(caret.GetText(-1)?.is_empty());
        caret.ExpandToEnclosingUnit(TextUnit_Line)?;
        assert_eq!(String::from_utf16_lossy(&caret.GetText(-1)?), "Я🙂Z e\u{301}\n");
        let last = provider.DocumentRange()?.FindText(&BSTR::from("LAST"), true, true)?;
        assert_eq!(String::from_utf16_lossy(&last.GetText(-1)?), "last");
        drop((provider, access));
        assert!(span.GetText(-1).is_err());
        drop((caret, copy, span, last));
        DestroyWindow(hwnd)?;
        OleUninitialize();
    }
    Ok(())
}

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

#[test]
fn marked_menu_items_expose_toggle_selection_and_value_patterns() -> Result<()> {
    let r = Rect::new(1., 2., 120., 20.);
    let mut switch = Node::new(2, Some(1), Role::MenuItem, "Compact sidebar", r);
    switch.selected = Some(true);
    switch.mark = Some(Mark::Toggle(false));
    switch.value = Some("Off".into());
    let mut choice = Node::new(3, Some(1), Role::MenuItem, "Dark", r);
    choice.mark = Some(Mark::Choice(true));
    let mut list = Node::new(4, Some(1), Role::MenuItem, "Theme", r);
    list.value = Some("Dark".into());
    let mut tree = Tree { nodes: vec![Node::new(1, None, Role::Window, "Window", r), switch, choice, list], focus: None };
    let old = View::new(tree.clone());
    tree.nodes[1].mark = Some(Mark::Toggle(true));
    tree.nodes[2].mark = Some(Mark::Choice(false));
    let mut events = Vec::new();
    changes(&old, &View::new(tree.clone()), |id, change| {
        if let Change::Property(key, before, after) = change {
            events.push((id, key, before, after));
        }
    });
    assert!(events == [(2, UIA_ToggleToggleStatePropertyId, int(0), int(1)), (3, UIA_SelectionItemIsSelectedPropertyId, flag(true), flag(false))]);
    // SAFETY: The STA owns the message-only window and all providers are released before teardown.
    unsafe {
        OleInitialize(None)?;
        let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 20, 20, Some(HWND_MESSAGE), None, None, None)?;
        let a = Access::new(hwnd, old.tree).unwrap();
        let element = |id| -> IRawElementProviderSimple { Element { hub: a.hub.clone(), id }.into() };
        let toggle: IToggleProvider = element(2).GetPatternProvider(UIA_TogglePatternId)?.cast()?;
        assert_eq!(toggle.ToggleState()?, ToggleState_Off);
        assert!(element(2).GetPatternProvider(UIA_SelectionItemPatternId).is_err());
        assert!(element(2).GetPatternProvider(UIA_ValuePatternId).is_err());
        let item: ISelectionItemProvider = element(3).GetPatternProvider(UIA_SelectionItemPatternId)?.cast()?;
        assert!(item.IsSelected()?.as_bool());
        assert!(item.SelectionContainer().is_err());
        assert!(element(3).GetPatternProvider(UIA_TogglePatternId).is_err());
        let value: IValueProvider = element(4).GetPatternProvider(UIA_ValuePatternId)?.cast()?;
        assert_eq!(String::from_utf16_lossy(&value.Value()?), "Dark");
        assert!(value.IsReadOnly()?.as_bool());
        assert!(value.SetValue(w!("Light")).is_err());
        a.update(|_| Some(tree));
        assert_eq!(toggle.ToggleState()?, ToggleState_On);
        toggle.Toggle()?;
        assert_eq!(a.next_event(), Some(Event::A11yInvoke(2)));
        drop((toggle, item, value, a));
        DestroyWindow(hwnd)?;
        OleUninitialize();
    }
    Ok(())
}

#[test]
fn a_ticking_clock_next_to_the_status_is_not_a_live_region_change() {
    let r = Rect::default();
    let frame = |stage: &str, time: &str| View::new(Tree { nodes: vec![Node::new(1, None, Role::Window, "Window", r), Node::new(2, Some(1), Role::Status, stage, r), Node::new(3, Some(1), Role::Text, time, r)], focus: None });
    let live = |old: &View, new: &View| {
        let mut count = 0;
        changes(old, new, |_, change| count += usize::from(matches!(change, Change::Event(id) if id == UIA_LiveRegionChangedEventId)));
        count
    };
    let start = frame("Working", "1s");
    let next = frame("Working", "2s");
    assert_eq!(live(&start, &next), 0);
    assert_eq!(live(&next, &frame("Stopping", "3s")), 1);
}

#[test]
fn a_read_only_field_refuses_a_new_value_at_once() -> Result<()> {
    let r = Rect::new(1., 2., 120., 20.);
    let mut tree = Tree { nodes: vec![Node::new(1, None, Role::Window, "Window", r), Node::new(2, Some(1), Role::Edit, "Prompt", r)], focus: None };
    // SAFETY: The STA owns the message-only window and all providers are released before teardown.
    unsafe {
        OleInitialize(None)?;
        let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 20, 20, Some(HWND_MESSAGE), None, None, None)?;
        let a = Access::new(hwnd, tree.clone()).unwrap();
        let element: IRawElementProviderSimple = Element { hub: a.hub.clone(), id: 2 }.into();
        let value: IValueProvider = element.GetPatternProvider(UIA_ValuePatternId)?.cast()?;
        assert!(!value.IsReadOnly()?.as_bool());
        for (enabled, read_only) in [(true, true), (false, false)] {
            (tree.nodes[1].enabled, tree.nodes[1].read_only) = (enabled, read_only);
            a.update(|_| Some(tree.clone()));
            assert!(value.IsReadOnly()?.as_bool());
            assert!(value.SetValue(w!("text")).is_err());
            assert_eq!(a.next_event(), None);
        }
        (tree.nodes[1].enabled, tree.nodes[1].read_only) = (true, false);
        a.update(|_| Some(tree));
        value.SetValue(w!("text"))?;
        assert_eq!(a.next_event(), Some(Event::A11ySetValue { id: 2, value: "text".into() }));
        drop((value, element, a));
        DestroyWindow(hwnd)?;
        OleUninitialize();
    }
    Ok(())
}
