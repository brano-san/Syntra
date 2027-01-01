use crate::{clipboard, window::Pick};
use std::sync::atomic::{AtomicBool, Ordering};
use crate::window::Shared;
use syntra_gfx::shell::{WindowCx, Placement};
use syntra_gfx::input::CursorIcon;
use syntra_gfx::paragraph::TextLayout;
use syntra_gfx::text::{FontStyle, Gfx};
use crate::dwrite::DWriteText;
use std::path::{Path, PathBuf};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO, MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
    System::Com::*,
    UI::{WindowsAndMessaging::*, Shell::*, Input::KeyboardAndMouse::*},
};
use windows::core::{w, PCWSTR, Result};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::Ime::{ImmGetContext, ImmNotifyIME, ImmReleaseContext, CPS_CANCEL, NI_COMPOSITIONSTR};

pub(crate) fn stop_attention(hwnd: HWND) {
    let flash = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd, dwFlags: FLASHW_STOP, ..Default::default() };
    // SAFETY: The activating window and the descriptor remain valid throughout the call.
    unsafe {
        let _ = FlashWindowEx(&flash);
    }
}

pub struct Context<'a>(pub &'a Shared, pub Option<&'a mut Gfx<DWriteText>>);

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn cursor(c: CursorIcon) -> HCURSOR {
    let id = match c {
        CursorIcon::Default => IDC_ARROW,
        CursorIcon::Text => IDC_IBEAM,
        CursorIcon::Hand | CursorIcon::Grabbing => IDC_HAND,
        CursorIcon::ResizeHorizontal => IDC_SIZEWE,
        CursorIcon::ResizeVertical => IDC_SIZENS,
        CursorIcon::NotAllowed => IDC_NO,
    };
    // SAFETY: The cursor identifier is a predefined system resource.
    unsafe { LoadCursorW(None, id).unwrap_or_default() }
}

fn path_of(item: IShellItem) -> Result<PathBuf> {
    // SAFETY: The shell string is copied before freeing its COM allocation.
    unsafe {
        let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let result = std::ffi::OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(result.into())
    }
}

pub(crate) fn open(hwnd: HWND, title: &str, folders: bool, extensions: &[&str], closing: &AtomicBool) -> Result<Vec<PathBuf>> {
    // SAFETY: The dialog runs in the dedicated STA and copies the NUL terminated title.
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetTitle(PCWSTR(wide(title).as_ptr()))?;
        let mut flags = d.GetOptions()? | FOS_FORCEFILESYSTEM;
        let label = wide(title);
        let patterns = wide(&extensions.iter().map(|ext| format!("*.{ext}")).collect::<Vec<_>>().join(";"));
        if extensions.is_empty() {
            flags |= FOS_ALLOWMULTISELECT;
        } else {
            d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(patterns.as_ptr()) }])?;
        }
        if folders {
            flags |= FOS_PICKFOLDERS;
        }
        d.SetOptions(flags)?;
        if closing.load(Ordering::Acquire) {
            return Err(E_ABORT.into());
        }
        d.Show(Some(hwnd))?;
        let items = d.GetResults()?;
        (0..items.GetCount()?).map(|i| path_of(items.GetItemAt(i)?)).collect()
    }
}
pub(crate) fn save(hwnd: HWND, title: &str, name: &str, closing: &AtomicBool) -> Result<PathBuf> {
    // SAFETY: The STA dialog copies both UTF-16 inputs before returning.
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetTitle(PCWSTR(wide(title).as_ptr()))?;
        d.SetFileName(PCWSTR(wide(name).as_ptr()))?;
        d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
        if closing.load(Ordering::Acquire) {
            return Err(E_ABORT.into());
        }
        d.Show(Some(hwnd))?;
        path_of(d.GetResult()?)
    }
}

fn execute(hwnd: HWND, target: &[u16]) -> bool {
    // SAFETY: Callers supply a NUL terminated target and a live owner window.
    unsafe { ShellExecuteW(Some(hwnd), w!("open"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL).0 as isize > 32 }
}

fn absolute(path: &Path) -> Option<Vec<u16>> {
    let mut units: Vec<_> = std::path::absolute(path).ok()?.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return None;
    }
    units.push(0);
    Some(units)
}

fn open_file(hwnd: HWND, path: &Path) -> bool {
    absolute(path).is_some_and(|units| execute(hwnd, &units))
}

fn reveal_file(path: &Path) -> bool {
    let Some(units) = absolute(path) else { return false };
    // SAFETY: The path stays live and the PIDL is freed after the shell call.
    unsafe {
        let item = ILCreateFromPathW(PCWSTR(units.as_ptr()));
        if item.is_null() {
            return false;
        }
        let result = SHOpenFolderAndSelectItems(item, None, 0).is_ok();
        CoTaskMemFree(Some(item.cast()));
        result
    }
}

pub(crate) struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Only created after a successful initialization on this thread.
        unsafe { CoUninitialize() }
    }
}

fn apartment() -> Option<Apartment> {
    // SAFETY: The guard balances a successful initialization on the same thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok().then_some(Apartment) }
}

pub fn open_path(path: &Path) -> bool {
    let _apartment = apartment();
    open_file(HWND::default(), path)
}

pub fn reveal_path(path: &Path) -> bool {
    let _apartment = apartment();
    reveal_file(path)
}

pub fn open_url(url: &str) -> bool {
    let _apartment = apartment();
    valid_url(url) && execute(HWND::default(), &wide(url))
}

pub fn valid_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) && !rest.is_empty() && !rest.starts_with(['/', '?', '#']) && !url.contains(|c: char| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\'))
}

impl WindowCx for Context<'_> {
    fn text_layout(&mut self, text: &str, style: FontStyle, width: f32, line_height: f32, cut: Option<(f32, f32, f32)>) -> Option<TextLayout> {
        self.1.as_deref_mut().map(|gfx| TextLayout::plain(gfx, text, style, width, line_height, cut))
    }

    fn double_click_time(&self) -> std::time::Duration {
        // SAFETY: GetDoubleClickTime takes no arguments and returns a system interval in milliseconds.
        std::time::Duration::from_millis(unsafe { GetDoubleClickTime() }.into())
    }

    fn activate(&mut self) {
        self.0.hide_requested.set(false);
        // SAFETY: the live top-level HWND belongs to this UI thread.
        unsafe {
            if IsIconic(self.0.hwnd).as_bool() {
                let _ = ShowWindow(self.0.hwnd, SW_RESTORE);
            }
            if !IsWindowVisible(self.0.hwnd).as_bool() {
                let _ = ShowWindow(self.0.hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(self.0.hwnd);
        }
    }

    fn background_indicator(&mut self, tooltip: Option<&str>) -> bool {
        crate::window::tray::set(self.0.hwnd, tooltip)
    }

    fn request_close(&mut self) -> bool {
        self.0.send(syntra_gfx::input::Event::CloseRequested);
        true
    }

    fn attention(&mut self) {
        let flash = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: self.0.hwnd, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: u32::MAX, dwTimeout: 0 };
        // SAFETY: The owner thread holds the live window and the flash descriptor for this call.
        unsafe {
            let foreground = GetForegroundWindow();
            let mut process = 0;
            let _ = GetWindowThreadProcessId(foreground, Some(&mut process));
            if process == std::process::id() || foreground == flash.hwnd {
                stop_attention(flash.hwnd);
            } else {
                let _ = FlashWindowEx(&flash);
            }
        }
    }
    fn request_frame(&mut self) {
        self.0.dirty.set(true);
    }
    fn set_cursor(&mut self, c: CursorIcon) {
        self.0.cursor.set(c);
        // SAFETY: The system owns this shared cursor.
        unsafe {
            SetCursor(Some(cursor(c)));
        }
    }
    fn capture_pointer(&mut self, on: bool) {
        if self.0.native_pointer_active() {
            return;
        }
        // SAFETY: Only the window thread manipulates its own pointer capture.
        unsafe {
            let captured = GetCapture() == self.0.hwnd;
            if on && !captured {
                SetCapture(self.0.hwnd);
            } else if !on && captured {
                let _ = ReleaseCapture();
            }
        }
    }
    fn set_title(&mut self, title: &str) {
        // SAFETY: The UTF-16 title lives through SetWindowTextW.
        unsafe {
            let _ = SetWindowTextW(self.0.hwnd, PCWSTR(wide(title).as_ptr()));
        }
    }
    fn hide(&mut self) {
        self.0.hide_requested.set(true);
        // SAFETY: The window belongs to this thread and stays alive through the call.
        unsafe {
            let _ = ShowWindow(self.0.hwnd, SW_HIDE);
        }
    }
    fn minimize(&mut self) {
        // SAFETY: The context borrows a live HWND on its owner thread.
        unsafe {
            let _ = ShowWindow(self.0.hwnd, SW_MINIMIZE);
        }
    }
    fn toggle_maximize(&mut self) {
        // SAFETY: The context borrows a live HWND on its owner thread.
        unsafe {
            let _ = ShowWindow(self.0.hwnd, if IsZoomed(self.0.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
        }
    }
    fn placement(&self) -> Option<Placement> {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        // SAFETY: The initialized placement buffer includes the required size.
        unsafe {
            let hwnd = self.0.hwnd;
            if !IsWindowVisible(hwnd).as_bool() {
                return None;
            }
            GetWindowPlacement(hwnd, &mut p).ok()?;
            let mut display = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut display).as_bool() {
                return None;
            }
            let r = p.rcNormalPosition;
            let monitor = display.rcMonitor;
            let work = display.rcWork;
            let placement = Placement {
                x: r.left.saturating_add(work.left - monitor.left),
                y: r.top.saturating_add(work.top - monitor.top),
                width: r.right.checked_sub(r.left)?.try_into().ok()?,
                height: r.bottom.checked_sub(r.top)?.try_into().ok()?,
                maximized: p.showCmd == SW_MAXIMIZE.0 as u32 || p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0,
                monitor: [monitor.left, monitor.top],
                dpi: GetDpiForWindow(hwnd),
            };
            placement.valid().then_some(placement)
        }
    }

    fn restore_placement(&mut self, placement: Placement) {
        let hwnd = self.0.hwnd;
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: The live window belongs to this UI thread, and monitor queries use properly sized stack buffers.
        unsafe {
            let point = POINT { x: placement.monitor[0], y: placement.monitor[1] };
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return;
            }
            let (mut dpi, mut y_dpi) = (GetDpiForWindow(hwnd), 0);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y_dpi);
            let origin = [info.rcMonitor.left, info.rcMonitor.top];
            let work = info.rcWork;
            if let Some(p) = placement.fit(origin, [work.left, work.top, work.right, work.bottom], dpi, self.0.minimum) {
                if SetWindowPos(hwnd, None, p.x, p.y, p.width as i32, p.height as i32, SWP_NOZORDER | SWP_NOACTIVATE).is_ok() {
                    syntra_gfx::diagnostics::event("window.placement", hwnd.0 as u64);
                    self.0.start_maximized.set(p.maximized);
                    if p.maximized && IsWindowVisible(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                }
            }
        }
    }
    fn drag_threshold(&self) -> f32 {
        // SAFETY: Both metric indices are defined by the platform.
        unsafe { GetSystemMetrics(SM_CXDRAG).max(GetSystemMetrics(SM_CYDRAG)) as f32 }
    }
    fn start_dictation(&mut self, token: u64) -> bool {
        self.0.start_dictation(token)
    }
    fn stop_dictation(&mut self) {
        self.0.stop_dictation()
    }
    fn cancel_composition(&mut self) {
        // SAFETY: The window thread releases the input context it obtained for its own live window.
        unsafe {
            let himc = ImmGetContext(self.0.hwnd);
            if !himc.is_invalid() {
                let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                let _ = ImmReleaseContext(self.0.hwnd, himc);
            }
        }
    }
    fn request_clipboard(&mut self, token: u64) {
        self.0.clipboard(token);
    }
    fn held_after_failed_paste(&self) -> bool {
        self.0.held_after_failed_paste()
    }
    fn mark_held_input(&mut self) -> bool {
        self.0.mark_held_input()
    }
    fn set_clipboard_text(&mut self, s: &str) -> bool {
        clipboard::set_text(self.0.hwnd, s)
    }
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool {
        clipboard::set_png(self.0.hwnd, png)
    }
    fn os_version(&self) -> String {
        use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
        let mut info = OSVERSIONINFOW { dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        // SAFETY: The writable version structure has the size required by RtlGetVersion.
        if unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut info) }.is_ok() {
            format!("{}.{}.{}", info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber)
        } else {
            String::new()
        }
    }

    fn open_url(&mut self, url: &str) -> bool {
        valid_url(url) && execute(self.0.hwnd, &wide(url))
    }
    fn open_path(&mut self, path: &Path) -> bool {
        open_file(self.0.hwnd, path)
    }
    fn reveal_path(&mut self, path: &Path) -> bool {
        reveal_file(path)
    }
    fn pick_files(&mut self, token: u64, title: &str, folders: bool) {
        self.0.pick(token, title, Pick::Open { folders, extensions: &[] });
    }
    fn pick_file(&mut self, token: u64, title: &str, extensions: &'static [&'static str]) {
        self.0.pick(token, title, Pick::Open { folders: false, extensions });
    }
    fn pick_save(&mut self, token: u64, title: &str, name: &str) {
        self.0.pick(token, title, Pick::Save { name: name.into() });
    }
    fn announce(&mut self, text: &str, urgent: bool) {
        // SAFETY: The provider and notification strings remain live through the synchronous call.
        unsafe {
            let root = self.0.access.borrow().as_ref().map(|a| a.root.clone());
            if let Ok(provider) = root.map_or_else(|| UiaHostProviderFromHwnd(self.0.hwnd), Ok) {
                let processing = if urgent { NotificationProcessing_ImportantMostRecent } else { NotificationProcessing_MostRecent };
                let _ = UiaRaiseNotificationEvent(&provider, NotificationKind_Other, processing, &text.into(), &"Syntra".into());
            }
        }
    }
    fn quit(&mut self) {
        self.0.quit.set(true);
    }
}
#[cfg(test)]
mod tests;
