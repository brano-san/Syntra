use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE};
use windows::Win32::System::Threading::WaitForSingleObject;

pub(super) struct Watch(usize);

impl Watch {
    pub fn new(path: &Path) -> Option<Self> {
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mask = FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        // SAFETY: The UTF-16 path is terminated and remains alive until the call returns.
        let handle = unsafe { FindFirstChangeNotificationW(PCWSTR(name.as_ptr()), true, mask) }.ok()?;
        Some(Self(handle.0.addr()))
    }

    fn handle(&self) -> HANDLE {
        HANDLE(std::ptr::without_provenance_mut(self.0))
    }

    pub fn changed(&mut self) -> Option<bool> {
        // SAFETY: The notification handle is exclusively owned until Drop.
        unsafe {
            match WaitForSingleObject(self.handle(), 0) {
                WAIT_TIMEOUT => Some(false),
                WAIT_OBJECT_0 => FindNextChangeNotification(self.handle()).ok().map(|()| true),
                _ => None,
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: Only a successful FindFirstChangeNotificationW constructs a Watch.
        unsafe {
            let _ = FindCloseChangeNotification(self.handle());
        }
    }
}
