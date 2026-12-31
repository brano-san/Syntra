use syntra_gfx::input::Event;
mod ranges;

use syntra_gfx::a11y::{Mark, Node, Role, Tree};
use std::collections::{VecDeque, HashMap};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM, LRESULT, E_FAIL, E_POINTER, E_OUTOFMEMORY};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{InitVariantFromDoubleArray, VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{implement, Error, IUnknown, IUnknownImpl, Interface, Result, BOOL, BSTR, HRESULT, PCWSTR};

pub(crate) const ACTION: u32 = WM_APP + 4;
#[derive(Default)]
struct View {
    tree: Tree,
    by_id: HashMap<u64, usize>,
    children: HashMap<u64, Vec<u64>>,
}

impl View {
    fn new(tree: Tree) -> Self {
        let mut by_id = HashMap::with_capacity(tree.nodes.len());
        let mut children = HashMap::<u64, Vec<u64>>::new();
        for (i, n) in tree.nodes.iter().enumerate() {
            by_id.insert(n.id, i);
            if let Some(parent) = n.parent {
                children.entry(parent).or_default().push(n.id);
            }
        }
        Self { tree, by_id, children }
    }

    fn node(&self, id: u64) -> Option<&Node> {
        self.by_id.get(&id).map(|&i| &self.tree.nodes[i])
    }

    fn children(&self, id: u64) -> &[u64] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }
}

fn selectable(role: Role) -> bool {
    matches!(role, Role::Tab | Role::TreeItem | Role::ListItem)
}
fn toggled(n: &Node) -> Option<bool> {
    match (n.role, n.mark) {
        (Role::ToggleButton, _) => Some(n.selected.unwrap_or(false)),
        (Role::MenuItem, Some(Mark::Toggle(on))) => Some(on),
        _ => None,
    }
}
fn chosen(n: &Node) -> Option<bool> {
    match (n.role, n.mark) {
        (Role::MenuItem, Some(Mark::Choice(on))) => Some(on),
        (role, _) if selectable(role) => Some(n.selected.unwrap_or(false)),
        _ => None,
    }
}
fn valued(n: &Node) -> bool {
    n.role == Role::Edit || n.role == Role::MenuItem && n.value.is_some() && toggled(n).is_none()
}
fn writable(n: &Node) -> bool {
    n.role == Role::Edit && n.enabled && !n.read_only
}
fn container(role: Role) -> bool {
    matches!(role, Role::TabList | Role::Tree | Role::List)
}
pub(crate) struct Hub {
    hwnd: isize,
    root: u64,
    actions: Mutex<VecDeque<Event>>,
    tree: Mutex<Arc<View>>,
}

pub(crate) struct Access {
    pub hub: Arc<Hub>,
    pub root: IRawElementProviderSimple,
}

impl Access {
    pub fn new(hwnd: HWND, tree: Tree) -> Option<Self> {
        let id = tree.nodes.iter().find(|n| n.parent.is_none())?.id;
        let hub = Arc::new(Hub { hwnd: hwnd.0 as isize, root: id, actions: Mutex::default(), tree: Mutex::new(Arc::new(View::new(tree))) });
        let root = Element { hub: hub.clone(), id }.into();
        Some(Self { hub, root })
    }

    pub fn object(&self, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: The root is retained for the duration of this WM_GETOBJECT call.
        unsafe { UiaReturnRawElementProvider(HWND(self.hub.hwnd as _), wp, lp, &self.root) }
    }
    pub fn next_event(&self) -> Option<Event> {
        self.hub.actions.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }
    pub fn update(&self, read: impl FnOnce(&Tree) -> Option<Tree>) {
        let snapshot = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tree) = read(&snapshot.tree) else { return };
        let current = Arc::new(View::new(tree));
        let old = std::mem::replace(&mut *self.hub.tree.lock().unwrap_or_else(|e| e.into_inner()), current.clone());
        changes(&old, &current, |id, change| {
            let provider: IRawElementProviderSimple = if id == self.hub.root { self.root.clone() } else { Element { hub: self.hub.clone(), id }.into() };
            // SAFETY: Notifications hold the provider and variants alive and run outside the tree lock.
            unsafe {
                match change {
                    Change::Structure => {
                        let _ = UiaRaiseStructureChangedEvent(&provider, StructureChangeType_ChildrenInvalidated, std::ptr::null_mut(), 0);
                    }
                    Change::Event(event) => {
                        let _ = UiaRaiseAutomationEvent(&provider, event);
                    }
                    Change::Property(property, before, after) => {
                        let _ = UiaRaiseAutomationPropertyChangedEvent(&provider, property, &before, &after);
                    }
                    Change::Bounds(before, after) => {
                        let mut origin = POINT::default();
                        if ClientToScreen(HWND(self.hub.hwnd as _), &mut origin).as_bool() {
                            let rect = |r: syntra_gfx::render::Rect| InitVariantFromDoubleArray(&[origin.x as f64 + r.x.trunc() as f64, origin.y as f64 + r.y.trunc() as f64, r.w as f64, r.h as f64]);
                            if let (Ok(a), Ok(b)) = (rect(before), rect(after)) {
                                let _ = UiaRaiseAutomationPropertyChangedEvent(&provider, UIA_BoundingRectanglePropertyId, &a, &b);
                            }
                        }
                    }
                }
            }
        });
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        *self.hub.tree.lock().unwrap_or_else(|e| e.into_inner()) = Arc::default();
        // SAFETY: The provider is disconnected before destroying its HWND.
        unsafe {
            let _ = UiaDisconnectProvider(&self.root);
        }
    }
}

enum Change {
    Structure,
    Event(UIA_EVENT_ID),
    Property(UIA_PROPERTY_ID, VARIANT, VARIANT),
    Bounds(syntra_gfx::render::Rect, syntra_gfx::render::Rect),
}

fn changes(old: &View, new: &View, mut notify: impl FnMut(u64, Change)) {
    for n in &new.tree.nodes {
        let prev = old.node(n.id);
        if prev.is_some() && old.children(n.id) != new.children(n.id) {
            notify(n.id, Change::Structure);
        }
        let focused = new.tree.focus == Some(n.id);
        let was_focused = old.tree.focus == Some(n.id);
        if focused && !was_focused {
            notify(n.id, Change::Event(UIA_AutomationFocusChangedEventId));
        }
        if chosen(n) == Some(true) && prev.and_then(chosen) != Some(true) {
            notify(n.id, Change::Event(UIA_SelectionItem_ElementSelectedEventId));
        }
        if matches!(n.role, Role::Status | Role::Alert) && prev.is_none_or(|o| o.name != n.name || o.value != n.value) {
            notify(n.id, Change::Event(UIA_LiveRegionChangedEventId));
        }
        let Some(o) = prev else { continue };
        if n.role == Role::Edit {
            if o.value != n.value {
                notify(n.id, Change::Event(UIA_Text_TextChangedEventId));
            }
            if o.text_selection != n.text_selection {
                notify(n.id, Change::Event(UIA_Text_TextSelectionChangedEventId));
            }
        }
        if o.bounds != n.bounds && n.parent.is_some() {
            notify(n.id, Change::Bounds(o.bounds, n.bounds));
        }
        let mut property = |id, a, b| notify(n.id, Change::Property(id, a, b));
        if was_focused != focused {
            property(UIA_HasKeyboardFocusPropertyId, flag(was_focused), flag(focused));
        }
        if control_type(o.role) != control_type(n.role) {
            property(UIA_ControlTypePropertyId, int(control_type(o.role).0), int(control_type(n.role).0));
        }
        if o.name != n.name {
            property(UIA_NamePropertyId, text(&o.name), text(&n.name));
        }
        for (id, a, b) in [(UIA_HelpTextPropertyId, &o.help, &n.help), (UIA_ValueValuePropertyId, &o.value, &n.value)] {
            let (a, b) = (a.as_deref().unwrap_or_default(), b.as_deref().unwrap_or_default());
            if a != b {
                property(id, text(a), text(b));
            }
        }
        if o.enabled != n.enabled {
            property(UIA_IsEnabledPropertyId, flag(o.enabled), flag(n.enabled));
        }
        if o.read_only != n.read_only {
            property(UIA_ValueIsReadOnlyPropertyId, flag(o.read_only), flag(n.read_only));
        }
        if o.focusable != n.focusable {
            property(UIA_IsKeyboardFocusablePropertyId, flag(o.focusable), flag(n.focusable));
        }
        if o.expanded != n.expanded {
            property(UIA_ExpandCollapseExpandCollapseStatePropertyId, int(expansion_state(o.expanded).0), int(expansion_state(n.expanded).0));
        }
        if let Some(on) = toggled(n) {
            let before = toggled(o).unwrap_or(false);
            if before != on {
                property(UIA_ToggleToggleStatePropertyId, int(toggle_state(before).0), int(toggle_state(on).0));
            }
        }
        if let Some(on) = chosen(n) {
            let before = chosen(o).unwrap_or(false);
            if before != on {
                property(UIA_SelectionItemIsSelectedPropertyId, flag(before), flag(on));
            }
        }
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider, IScrollItemProvider, ISelectionProvider, ISelectionItemProvider, IToggleProvider, IExpandCollapseProvider, IValueProvider, ITextProvider)]
struct Element {
    hub: Arc<Hub>,
    id: u64,
}

fn gone() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn control_type(role: Role) -> UIA_CONTROLTYPE_ID {
    match role {
        Role::Window | Role::Dialog => UIA_WindowControlTypeId,
        Role::TabList => UIA_TabControlTypeId,
        Role::Tab => UIA_TabItemControlTypeId,

        Role::Button => UIA_ButtonControlTypeId,
        Role::ToggleButton => UIA_CheckBoxControlTypeId,

        Role::Link => UIA_HyperlinkControlTypeId,
        Role::Edit => UIA_EditControlTypeId,
        Role::Tree => UIA_TreeControlTypeId,
        Role::TreeItem => UIA_TreeItemControlTypeId,
        Role::List => UIA_ListControlTypeId,
        Role::ListItem => UIA_ListItemControlTypeId,

        Role::Pane => UIA_PaneControlTypeId,
        Role::Image => UIA_ImageControlTypeId,
        Role::Menu => UIA_MenuControlTypeId,
        Role::MenuItem => UIA_MenuItemControlTypeId,
        Role::ProgressBar => UIA_ProgressBarControlTypeId,
        Role::Splitter => UIA_ThumbControlTypeId,
        Role::Heading | Role::Text => UIA_TextControlTypeId,
        Role::Status | Role::Alert => UIA_StatusBarControlTypeId,
    }
}

fn text(s: &str) -> VARIANT {
    VARIANT::from(s)
}

fn flag(b: bool) -> VARIANT {
    VARIANT::from(b)
}

fn int(i: i32) -> VARIANT {
    VARIANT::from(i)
}

impl Element {
    fn hwnd(&self) -> HWND {
        HWND(self.hub.hwnd as _)
    }

    fn with<T>(&self, f: impl FnOnce(&Tree, usize) -> T) -> Result<T> {
        let tree = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let k = *tree.by_id.get(&self.id).ok_or_else(gone)?;
        Ok(f(&tree.tree, k))
    }

    fn other(&self, id: Option<u64>) -> Result<IRawElementProviderFragment> {
        id.map(|id| Element { hub: self.hub.clone(), id }.into()).ok_or_else(Error::empty)
    }

    fn post(&self, event: Event) -> Result<()> {
        if !self.with(|t, k| t.nodes[k].enabled)? {
            return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)));
        }
        let mut q = self.hub.actions.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
        if q.len() >= 256 {
            return Err(E_OUTOFMEMORY.into());
        }
        q.push_back(event);
        // SAFETY: Only an action notification is posted, the owned event stays in the queue.
        unsafe {
            if let Err(e) = PostMessageW(Some(self.hwnd()), ACTION, WPARAM(0), LPARAM(0)) {
                q.pop_back();
                return Err(e);
            }
        }
        Ok(())
    }

    fn invokable(role: Role) -> bool {
        matches!(role, Role::Button | Role::MenuItem | Role::Tab | Role::TreeItem | Role::ListItem | Role::ToggleButton | Role::Link)
    }

    fn set_expanded(&self, desired: bool) -> Result<()> {
        match self.with(|t, k| t.nodes[k].expanded)? {
            Some(current) if current == desired => Ok(()),
            Some(_) => self.post(Event::A11yInvoke(self.id)),
            None => Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))),
        }
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let (role, level, value, choice, toggle) = self.with(|t, k| {
            let n = &t.nodes[k];
            (n.role, n.expanded, valued(n), chosen(n).is_some(), toggled(n).is_some())
        })?;
        let me = self.to_object();
        match pattern {
            id if id == UIA_ScrollItemPatternId && matches!(role, Role::ListItem | Role::TreeItem) => me.to_interface::<IScrollItemProvider>().cast(),
            id if id == UIA_InvokePatternId && Element::invokable(role) => me.to_interface::<IInvokeProvider>().cast(),
            id if id == UIA_SelectionPatternId && container(role) => me.to_interface::<ISelectionProvider>().cast(),
            id if id == UIA_ValuePatternId && value => me.to_interface::<IValueProvider>().cast(),
            id if id == UIA_TextPatternId && role == Role::Edit => me.to_interface::<ITextProvider>().cast(),
            id if id == UIA_SelectionItemPatternId && choice => me.to_interface::<ISelectionItemProvider>().cast(),
            id if id == UIA_TogglePatternId && toggle => me.to_interface::<IToggleProvider>().cast(),
            id if id == UIA_ExpandCollapsePatternId && level.is_some() => me.to_interface::<IExpandCollapseProvider>().cast(),
            _ => Err(Error::empty()),
        }
    }

    fn GetPropertyValue(&self, prop: UIA_PROPERTY_ID) -> Result<VARIANT> {
        self.with(|t, k| {
            let n = &t.nodes[k];
            match prop {
                id if id == UIA_NamePropertyId => text(&n.name),
                id if id == UIA_ControlTypePropertyId => int(control_type(n.role).0),
                id if id == UIA_HelpTextPropertyId => text(n.help.as_deref().unwrap_or_default()),
                id if id == UIA_ValueValuePropertyId => text(n.value.as_deref().unwrap_or_default()),
                id if id == UIA_IsEnabledPropertyId => flag(n.enabled),
                id if id == UIA_HasKeyboardFocusPropertyId => flag(t.focus == Some(n.id)),
                id if id == UIA_IsKeyboardFocusablePropertyId => flag(n.focusable),
                id if id == UIA_LiveSettingPropertyId && n.role == Role::Status => int(Polite.0),
                id if id == UIA_LiveSettingPropertyId && n.role == Role::Alert => int(Assertive.0),
                id if id == UIA_SelectionItemIsSelectedPropertyId => flag(chosen(n).unwrap_or(false)),
                id if id == UIA_ExpandCollapseExpandCollapseStatePropertyId && n.expanded.is_some() => int(expansion_state(n.expanded).0),
                id if id == UIA_ToggleToggleStatePropertyId => int(toggle_state(toggled(n).unwrap_or(false)).0),
                id if id == UIA_PositionInSetPropertyId && n.position.is_some() => int(n.position.map_or(0, |p| p.index as i32 + 1)),
                id if id == UIA_SizeOfSetPropertyId && n.position.is_some() => int(n.position.map_or(0, |p| p.size as i32)),
                id if id == UIA_AutomationIdPropertyId && n.id != self.hub.root => text(&format!("{:x}", n.id)),
                id if id == UIA_FrameworkIdPropertyId => text("Syntra"),
                _ => VARIANT::default(),
            }
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        if self.id == self.hub.root {
            // SAFETY: The root owns a reference to its window hub.
            unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
        } else {
            Err(Error::empty())
        }
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, dir: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let view = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let n = view.node(self.id).ok_or_else(gone)?;
        let sibling = |step: isize| {
            let siblings = view.children(n.parent?);
            let i = siblings.iter().position(|&id| id == self.id)?;
            siblings.get(i.checked_add_signed(step)?).copied()
        };
        let to = match dir {
            id if id == NavigateDirection_Parent => n.parent,
            id if id == NavigateDirection_NextSibling => sibling(1),
            id if id == NavigateDirection_PreviousSibling => sibling(-1),
            id if id == NavigateDirection_FirstChild => view.children(self.id).first().copied(),
            id if id == NavigateDirection_LastChild => view.children(self.id).last().copied(),
            _ => None,
        };
        drop(view);
        self.other(to)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        if self.id == self.hub.root {
            return Ok(std::ptr::null_mut());
        }
        let parts = [UiaAppendRuntimeId as i32, (self.id >> 32) as i32, self.id as i32];
        // SAFETY: The array owns three signed integers copied from the stack.
        unsafe {
            let sa = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
            if sa.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, v) in parts.iter().enumerate() {
                SafeArrayPutElement(sa, &(i as i32), v as *const i32 as *const _)?;
            }
            Ok(sa)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        if self.id == self.hub.root {
            return Ok(UiaRect::default());
        }
        let r = self.with(|t, k| t.nodes[k].bounds)?;
        let mut p = POINT { x: r.x as i32, y: r.y as i32 };
        // SAFETY: The client point is a writable local value.
        unsafe {
            let _ = ClientToScreen(self.hwnd(), &mut p);
        }
        Ok(UiaRect { left: p.x as f64, top: p.y as f64, width: r.w as f64, height: r.h as f64 })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.post(Event::A11yFocus(self.id))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Element { hub: self.hub.clone(), id: self.hub.root }.into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut p = POINT { x: x as i32, y: y as i32 };
        // SAFETY: The screen point is a writable local value.
        unsafe {
            let _ = ScreenToClient(self.hwnd(), &mut p);
        }
        let tree = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let id = tree.tree.nodes.iter().rev().find(|n| n.bounds.contains(p.x as f32, p.y as f32)).map_or(self.hub.root, |n| n.id);
        drop(tree);
        self.other(Some(id))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let tree = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let id = tree.tree.focus;
        drop(tree);
        self.other(id)
    }
}

impl IScrollItemProvider_Impl for Element_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        self.post(Event::A11yReveal(self.id))
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.post(Event::A11yInvoke(self.id))
    }
}

fn expansion_state(expanded: Option<bool>) -> ExpandCollapseState {
    match expanded {
        None => ExpandCollapseState_LeafNode,
        Some(false) => ExpandCollapseState_Collapsed,
        Some(true) => ExpandCollapseState_Expanded,
    }
}

impl IExpandCollapseProvider_Impl for Element_Impl {
    fn Expand(&self) -> Result<()> {
        self.set_expanded(true)
    }

    fn Collapse(&self) -> Result<()> {
        self.set_expanded(false)
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        self.with(|t, k| expansion_state(t.nodes[k].expanded))
    }
}

impl ISelectionProvider_Impl for Element_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let selected: Vec<u64> = self.with(|t, _| t.nodes.iter().filter(|n| n.parent == Some(self.id) && n.selected == Some(true) && selectable(n.role)).map(|n| n.id).collect())?;
        // SAFETY: The VT_UNKNOWN array takes its own reference to each COM item.
        unsafe {
            let sa = SafeArrayCreateVector(VT_UNKNOWN, 0, selected.len() as u32);
            if sa.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, id) in selected.into_iter().enumerate() {
                let item: IRawElementProviderSimple = Element { hub: self.hub.clone(), id }.into();
                SafeArrayPutElement(sa, &(i as i32), item.as_raw())?;
            }
            Ok(sa)
        }
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        if value.is_null() {
            return Err(E_POINTER.into());
        }
        if !self.with(|t, k| writable(&t.nodes[k]))? {
            return Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)));
        }
        // SAFETY: UIA supplies a NUL terminated UTF-16 value during this call.
        let value = unsafe { value.to_string() }.map_err(|_| Error::from_hresult(E_FAIL))?;
        self.post(Event::A11ySetValue { id: self.id, value })
    }

    fn Value(&self) -> Result<BSTR> {
        self.with(|t, k| BSTR::from(t.nodes[k].value.as_deref().unwrap_or_default()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok((!self.with(|t, k| writable(&t.nodes[k]))?).into())
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.post(Event::A11yInvoke(self.id))
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.with(|t, k| chosen(&t.nodes[k]).unwrap_or(false))?.into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let (role, parent) = self.with(|t, k| (t.nodes[k].role, t.nodes[k].parent))?;
        if role == Role::MenuItem {
            return Err(Error::empty());
        }
        let parent = parent.ok_or_else(gone)?;
        Ok(Element { hub: self.hub.clone(), id: parent }.into())
    }
}

fn toggle_state(on: bool) -> ToggleState {
    if on {
        ToggleState_On
    } else {
        ToggleState_Off
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.post(Event::A11yInvoke(self.id))
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(toggle_state(self.with(|t, k| toggled(&t.nodes[k]).unwrap_or(false))?))
    }
}
#[cfg(test)]
mod tests;
