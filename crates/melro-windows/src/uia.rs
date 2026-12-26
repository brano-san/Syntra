use melro_gfx::input::Event;

use melro_gfx::a11y::{Node, Role, Tree};
use std::collections::{VecDeque, HashMap};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM, LRESULT, E_FAIL, E_POINTER, E_OUTOFMEMORY};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{implement, Error, IUnknown, IUnknownImpl, Interface, Result, BOOL, BSTR, HRESULT, PCWSTR};

pub(crate) const ACTION: u32 = WM_APP + 4;
trait TreeQuery {
    fn find(&self, id: u64) -> Option<usize>;
    fn sibling(&self, k: usize, step: isize) -> Option<u64>;
}
impl TreeQuery for Tree {
    fn find(&self, id: u64) -> Option<usize> {
        self.nodes.iter().position(|n| n.id == id)
    }
    fn sibling(&self, k: usize, step: isize) -> Option<u64> {
        let parent = self.nodes[k].parent;
        if step > 0 { self.nodes[k + 1..].iter().find(|n| n.parent == parent) } else { self.nodes[..k].iter().rev().find(|n| n.parent == parent) }.map(|n| n.id)
    }
}
fn selectable(role: Role) -> bool {
    matches!(role, Role::Tab | Role::TreeItem | Role::ListItem)
}
fn container(role: Role) -> bool {
    matches!(role, Role::TabList | Role::Tree | Role::List)
}
pub(crate) struct Hub {
    hwnd: isize,
    root: u64,
    actions: Mutex<VecDeque<Event>>,
    tree: Mutex<Tree>,
}

pub(crate) struct Access {
    pub hub: Arc<Hub>,
    pub root: IRawElementProviderSimple,
}

impl Access {
    pub fn new(hwnd: HWND, tree: Tree) -> Option<Self> {
        let id = tree.nodes.iter().find(|n| n.parent.is_none())?.id;
        let hub = Arc::new(Hub { hwnd: hwnd.0 as isize, root: id, actions: Mutex::default(), tree: Mutex::new(tree) });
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
    pub fn update(&self, tree: Tree) {
        let mut cur = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::mem::replace(&mut *cur, tree);
        let focused = cur.focus;
        let reshaped = old.nodes.len() != cur.nodes.len() || old.nodes.iter().zip(&cur.nodes).any(|(a, b)| a.id != b.id || a.parent != b.parent);
        let picked = cur.nodes.iter().find(|n| n.selected == Some(true) && selectable(n.role) && !old.find(n.id).is_some_and(|k| old.nodes[k].selected == Some(true))).map(|n| n.id);
        let announcement = cur.nodes.iter().find(|n| matches!(n.role, Role::Status | Role::Alert) && old.find(n.id).is_none_or(|k| old.nodes[k].name != n.name || old.nodes[k].value != n.value)).map(|n| n.id);
        let changes = changed_properties(&old, &cur);
        drop(cur);
        if reshaped {
            // SAFETY: The provider is live and a null runtime ID has zero length.
            unsafe {
                let _ = UiaRaiseStructureChangedEvent(&self.root, StructureChangeType_ChildrenInvalidated, std::ptr::null_mut(), 0);
            }
        }
        if focused.is_some() && focused != old.focus {
            self.raise(focused, UIA_AutomationFocusChangedEventId);
        }
        self.raise(picked, UIA_SelectionItem_ElementSelectedEventId);
        self.raise(announcement, UIA_LiveRegionChangedEventId);
        for (id, property, before, after) in changes {
            let el: IRawElementProviderSimple = Element { hub: self.hub.clone(), id }.into();
            // SAFETY: Both variants and the element remain live for the notification.
            unsafe {
                let _ = UiaRaiseAutomationPropertyChangedEvent(&el, property, &before, &after);
            }
        }
    }

    fn raise(&self, id: Option<u64>, event: UIA_EVENT_ID) {
        let Some(id) = id else { return };
        let el: IRawElementProviderSimple = Element { hub: self.hub.clone(), id }.into();
        // SAFETY: The element owns its hub for the duration of the event.
        unsafe {
            let _ = UiaRaiseAutomationEvent(&el, event);
        }
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        self.hub.tree.lock().unwrap_or_else(|e| e.into_inner()).nodes.clear();
        // SAFETY: The provider is disconnected before destroying its HWND.
        unsafe {
            let _ = UiaDisconnectProvider(&self.root);
        }
    }
}

fn changed_properties(old: &Tree, new: &Tree) -> Vec<(u64, UIA_PROPERTY_ID, VARIANT, VARIANT)> {
    let before: HashMap<_, _> = old.nodes.iter().map(|n| (n.id, n)).collect();
    let change = |n: &Node| {
        let o = before.get(&n.id).filter(|o| o.role == n.role)?;
        let (property, was, is) = match n.role {
            Role::ToggleButton if o.selected != n.selected => (UIA_ToggleToggleStatePropertyId, int(toggle_state(o.selected.unwrap_or(false)).0), int(toggle_state(n.selected.unwrap_or(false)).0)),
            Role::Edit if o.value != n.value => (UIA_ValueValuePropertyId, text(o.value.as_deref().unwrap_or_default()), text(n.value.as_deref().unwrap_or_default())),
            _ if o.expanded != n.expanded => (UIA_ExpandCollapseExpandCollapseStatePropertyId, int(expansion_state(o.expanded).0), int(expansion_state(n.expanded).0)),
            _ => return None,
        };
        Some((n.id, property, was, is))
    };
    new.nodes.iter().filter_map(change).collect()
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider, ISelectionProvider, ISelectionItemProvider, IToggleProvider, IExpandCollapseProvider, IValueProvider)]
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
        let k = tree.find(self.id).ok_or_else(gone)?;
        Ok(f(&tree, k))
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
        let (role, level) = self.with(|t, k| (t.nodes[k].role, t.nodes[k].expanded))?;
        let me = self.to_object();
        match pattern {
            id if id == UIA_InvokePatternId && Element::invokable(role) => me.to_interface::<IInvokeProvider>().cast(),
            id if id == UIA_SelectionPatternId && container(role) => me.to_interface::<ISelectionProvider>().cast(),
            id if id == UIA_ValuePatternId && role == Role::Edit => me.to_interface::<IValueProvider>().cast(),
            id if id == UIA_SelectionItemPatternId && selectable(role) => me.to_interface::<ISelectionItemProvider>().cast(),
            id if id == UIA_TogglePatternId && role == Role::ToggleButton => me.to_interface::<IToggleProvider>().cast(),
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
                id if id == UIA_SelectionItemIsSelectedPropertyId => flag(n.selected.unwrap_or(false)),
                id if id == UIA_ExpandCollapseExpandCollapseStatePropertyId && n.expanded.is_some() => int(expansion_state(n.expanded).0),
                id if id == UIA_ToggleToggleStatePropertyId => int(toggle_state(n.selected.unwrap_or(false)).0),
                id if id == UIA_AutomationIdPropertyId && n.id != self.hub.root => text(&format!("{:x}", n.id)),
                id if id == UIA_FrameworkIdPropertyId => text("Melro"),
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
        let to = self.with(|t, k| {
            let n = &t.nodes[k];
            match dir {
                id if id == NavigateDirection_Parent => n.parent,
                id if id == NavigateDirection_NextSibling => t.sibling(k, 1),
                id if id == NavigateDirection_PreviousSibling => t.sibling(k, -1),
                id if id == NavigateDirection_FirstChild => t.nodes.iter().find(|c| c.parent == Some(n.id)).map(|c| c.id),
                id if id == NavigateDirection_LastChild => t.nodes.iter().rev().find(|c| c.parent == Some(n.id)).map(|c| c.id),
                _ => None,
            }
        })?;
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
        let id = tree.nodes.iter().rev().find(|n| n.bounds.contains(p.x as f32, p.y as f32)).map_or(self.hub.root, |n| n.id);
        drop(tree);
        self.other(Some(id))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let tree = self.hub.tree.lock().unwrap_or_else(|e| e.into_inner());
        let id = tree.focus;
        drop(tree);
        self.other(id)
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
        // SAFETY: UIA supplies a NUL terminated UTF-16 value during this call.
        let value = unsafe { value.to_string() }.map_err(|_| Error::from_hresult(E_FAIL))?;
        self.post(Event::A11ySetValue { id: self.id, value })
    }

    fn Value(&self) -> Result<BSTR> {
        self.with(|t, k| BSTR::from(t.nodes[k].value.as_deref().unwrap_or_default()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(self.with(|t, k| !t.nodes[k].enabled)?.into())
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
        Ok(self.with(|t, k| t.nodes[k].selected.unwrap_or(false))?.into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let parent = self.with(|t, k| t.nodes[k].parent)?.ok_or_else(gone)?;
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
        Ok(toggle_state(self.with(|t, k| t.nodes[k].selected.unwrap_or(false))?))
    }
}
#[cfg(test)]
mod tests;
