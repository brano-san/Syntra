use crate::{window::Shared, threading::ThreadBound};
use syntra_gfx::input::{Event, DropPhase};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    path::PathBuf,
    os::windows::ffi::OsStringExt,
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::ScreenToClient,
    System::{Com::*, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
    UI::Shell::{HDROP, DragQueryFileW},
};
use windows_core::{implement, Ref, Result};

fn paths(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC { cfFormat: CF_HDROP.0, dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
    // SAFETY: The CF_HDROP handle is borrowed from a checked storage medium until ReleaseStgMedium.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let mut budget = 1 << 20;
            if count <= 4096 {
                for i in 0..count {
                    let len = DragQueryFileW(drop, i, None);
                    if len == 0 || len > budget {
                        out.clear();
                        break;
                    }
                    budget -= len;
                    let mut buf = vec![0; len as usize + 1];
                    if DragQueryFileW(drop, i, Some(&mut buf)) != len {
                        out.clear();
                        break;
                    }
                    out.push(std::ffi::OsString::from_wide(&buf[..len as usize]).into());
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        out
    }
}
struct Target {
    host: Weak<Shared>,
    files: RefCell<Vec<PathBuf>>,
}

#[implement(IDropTarget, Agile = false)]
struct DropTarget(ThreadBound<Target>);

impl Target {
    fn deliver(&self, phase: DropPhase, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let mut p = POINT { x: pt.x, y: pt.y };
        let Some(s) = self.host.upgrade() else {
            return Err(E_FAIL.into());
        };
        // SAFETY: OLE supplies a writable effect for this callback and the upgraded host owns the window.
        unsafe {
            let effect = effect.as_mut().ok_or(E_POINTER)?;
            let _ = ScreenToClient(s.hwnd, &mut p);
            *effect = if self.files.borrow().is_empty() { DROPEFFECT_NONE } else { *effect & DROPEFFECT_COPY };
            if *effect != DROPEFFECT_NONE {
                let paths = if phase == DropPhase::Drop { self.files.take() } else { self.files.borrow().clone() };
                s.send(Event::Files { x: p.x as f32, y: p.y as f32, phase, paths });
            }
        }
        Ok(())
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let this = self.0.get()?;
        this.files.replace(data.as_ref().map(paths).unwrap_or_default());
        this.deliver(DropPhase::Over, pt, effect)
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.0.get()?.deliver(DropPhase::Over, pt, effect)
    }
    fn DragLeave(&self) -> Result<()> {
        let this = self.0.get()?;
        if let Some(s) = this.host.upgrade() {
            s.send(Event::Files { x: 0., y: 0., phase: DropPhase::Leave, paths: this.files.take() });
        }
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let this = self.0.get()?;
        this.files.replace(data.as_ref().map(paths).unwrap_or_default());
        this.deliver(DropPhase::Drop, pt, effect)
    }
}
pub struct Registration(HWND);
pub(crate) fn target(host: &Rc<Shared>) -> IDropTarget {
    DropTarget(ThreadBound::new(Target { host: Rc::downgrade(host), files: RefCell::default() })).into()
}
impl Registration {
    pub fn new(host: &Rc<Shared>) -> Result<Self> {
        let target = target(host);
        // SAFETY: The STA owns the window and OLE retains the target until revocation.
        unsafe {
            RegisterDragDrop(host.hwnd, &target)?;
        }
        Ok(Self(host.hwnd))
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: The registration is dropped before its HWND and STA.
        unsafe {
            let _ = RevokeDragDrop(self.0);
        }
    }
}
