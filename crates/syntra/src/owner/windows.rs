use std::io;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HLOCAL, LocalFree, ERROR_ALREADY_EXISTS, WAIT_OBJECT_0};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};

pub(super) struct Channel(usize);

impl Channel {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as _)
    }
    pub(super) fn open(key: &str) -> io::Result<Option<Self>> {
        let name: Vec<u16> = format!("Local\\{key}").encode_utf16().chain([0]).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: Both strings are terminated, and the event copies the owner-only descriptor before it is freed.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:P(A;;GA;;;OW)"), SDDL_REVISION_1, &mut descriptor, None).map_err(io::Error::other)?;
            let attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor.0, bInheritHandle: false.into() };
            let handle = CreateEventW(Some(&attributes), false, false, PCWSTR(name.as_ptr()));
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let _ = LocalFree(Some(HLOCAL(descriptor.0)));
            let channel = Self(handle.map_err(io::Error::other)?.0 as usize);
            if existed {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                channel.signal()?;
                Ok(None)
            } else {
                Ok(Some(channel))
            }
        }
    }
    pub(super) fn wait(&self) -> io::Result<Option<String>> {
        // SAFETY: The worker holds an Arc to this event throughout the wait.
        if unsafe { WaitForSingleObject(self.handle(), INFINITE) } == WAIT_OBJECT_0 {
            Ok(Some(String::new()))
        } else {
            Err(io::Error::last_os_error())
        }
    }
    pub(super) fn signal(&self) -> io::Result<()> {
        // SAFETY: The event is live for this borrow.
        unsafe { SetEvent(self.handle()) }.map_err(io::Error::other)
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        // SAFETY: This is the last reference to the owned event handle.
        unsafe {
            let _ = CloseHandle(self.handle());
        }
    }
}
