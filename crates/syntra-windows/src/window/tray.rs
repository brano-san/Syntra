use windows::Win32::Foundation::HWND;
use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};

pub(super) const MESSAGE: u32 = WM_APP + 7;

pub(crate) fn set(hwnd: HWND, tooltip: Option<&str>) -> bool {
    let mut icon = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
    // SAFETY: The class icon is shared by this live window and the notification data is copied synchronously.
    unsafe {
        if let Some(text) = tooltip {
            icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            icon.uCallbackMessage = MESSAGE;
            icon.hIcon = HICON(GetClassLongPtrW(hwnd, GCLP_HICONSM) as _);
            for (dst, src) in icon.szTip.iter_mut().take(127).zip(text.encode_utf16()) {
                *dst = src;
            }
            let registered = !icon.hIcon.is_invalid() && (Shell_NotifyIconW(NIM_ADD, &icon).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &icon).as_bool());
            syntra_gfx::diagnostics::event(if registered { "window.tray_ready" } else { "window.tray_failed" }, hwnd.0 as u64);
            registered
        } else {
            Shell_NotifyIconW(NIM_DELETE, &icon).as_bool()
        }
    }
}
