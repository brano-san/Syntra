use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;

#[cfg(test)]
mod tests;

fn marker(path: &Path) -> Vec<u16> {
    let mut hash = DefaultHasher::new();
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned()).hash(&mut hash);
    format!("Syntra.Database.{:016x}", hash.finish()).encode_utf16().chain([0]).collect()
}

pub(super) fn current_thread() -> u32 {
    // SAFETY: This returns the identifier of the calling thread.
    unsafe { GetCurrentThreadId() }
}

pub(super) fn register(thread: u32) -> Option<()> {
    let path = super::data_folder()?.join("syntra.db");
    let name = marker(&path);
    let canonical = path.canonicalize().ok().map(|path| marker(&path));
    // SAFETY: The platform creates the top-level window on this thread before Application::start. Both strings are terminated.
    unsafe {
        let class: Vec<_> = format!("Syntra-{thread}").encode_utf16().chain([0]).collect();
        let hwnd = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()).ok()?;
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != thread || pid != std::process::id() {
            return None;
        }
        SetPropW(hwnd, PCWSTR(name.as_ptr()), Some(HANDLE(hwnd.0))).ok()?;
        if let Some(key) = canonical.filter(|key| *key != name) {
            SetPropW(hwnd, PCWSTR(key.as_ptr()), Some(HANDLE(hwnd.0))).ok()?;
        }
        Some(())
    }
}

struct Search {
    name: Vec<u16>,
    found: bool,
}

unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: EnumWindows runs synchronously on the caller's desktop and data points to the caller's live Search.
    unsafe {
        let search = &mut *(data.0 as *mut Search);
        if GetPropW(hwnd, PCWSTR(search.name.as_ptr())).0 != hwnd.0 || !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut class = [0; 64];
        let count = GetClassNameW(hwnd, &mut class);
        if pid == std::process::id() || tid == 0 || !class[..count as usize].iter().copied().eq(format!("Syntra-{tid}").encode_utf16()) {
            return true.into();
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            let _ = FlashWindow(hwnd, true);
        }
        search.found = true;
        false.into()
    }
}

pub(super) fn activate(path: &Path) -> bool {
    let mut search = Search { name: marker(path), found: false };
    // SAFETY: The callback cannot outlive this mutable search state.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(std::ptr::from_mut(&mut search) as isize));
    }
    search.found
}
