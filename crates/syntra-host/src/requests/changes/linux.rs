use std::ffi::CString;
use std::fs;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(super) struct Watch(OwnedFd);

impl Watch {
    pub fn new(path: &Path) -> Option<Self> {
        // SAFETY: The flags allocate a new nonblocking descriptor on success.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        // SAFETY: The fresh descriptor is valid and ownership transfers exactly once.
        let watch = Self(unsafe { OwnedFd::from_raw_fd(fd) });
        let mut stack = vec![path.to_owned()];
        let mut budget = 32_768usize;
        let mut dirs = 0;
        while let Some(dir) = stack.pop() {
            let name = CString::new(dir.as_os_str().as_bytes()).ok()?;
            let mask = libc::IN_CLOSE_WRITE | libc::IN_MODIFY | libc::IN_ATTRIB | libc::IN_MOVE | libc::IN_DELETE | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_CREATE | libc::IN_ONLYDIR | libc::IN_DONT_FOLLOW;
            // SAFETY: The watch owns the descriptor and name is a live NUL-terminated path.
            if unsafe { libc::inotify_add_watch(fd, name.as_ptr(), mask) } < 0 {
                return None;
            }
            dirs += 1;
            if dirs >= 1024 {
                return None;
            }
            for item in fs::read_dir(dir).ok()? {
                budget = budget.checked_sub(1)?;
                let item = item.ok()?;
                if !item.file_type().ok()?.is_dir() || matches!(item.file_name().to_str(), Some("node_modules" | "target" | ".venv")) {
                    continue;
                }
                let child = item.path();
                if child.ends_with(".git/objects") || child.ends_with(".git/logs") {
                    continue;
                }
                stack.push(child);
            }
        }
        Some(watch)
    }

    pub fn changed(&mut self) -> Option<bool> {
        let mut buffer = [0u8; 8192];
        let mut dirty = false;
        for _ in 0..16 {
            // SAFETY: The byte buffer is writable for its entire length, and the descriptor is live.
            let n = unsafe { libc::read(self.0.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            if n < 0 {
                return (std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock).then_some(dirty);
            }
            let mut entries = &buffer[..n as usize];
            while entries.len() >= size_of::<libc::inotify_event>() {
                // SAFETY: A complete inotify header is present. The byte slice may be unaligned.
                let event = unsafe { entries.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
                if event.mask & (libc::IN_IGNORED | libc::IN_Q_OVERFLOW | libc::IN_MOVE_SELF | libc::IN_DELETE_SELF) != 0 || event.mask & libc::IN_ISDIR != 0 {
                    return None;
                }
                dirty = true;
                entries = entries.get(size_of::<libc::inotify_event>() + event.len as usize..)?;
            }
        }
        Some(true)
    }
}
