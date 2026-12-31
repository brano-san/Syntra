use std::ffi::c_int;
use std::io::Read;
use std::os::fd::IntoRawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);
static NOTICE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn terminated(_: c_int) {
    // SAFETY: Only async-signal-safe calls run here, the descriptor is never closed and errno is restored.
    unsafe {
        let errno = libc::__errno_location();
        let saved = *errno;
        libc::write(NOTICE.load(Ordering::Acquire), [1u8].as_ptr().cast(), 1);
        *errno = saved;
    }
}

pub(crate) fn on_terminate(post: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    let (mut notice, sender) = std::io::pipe()?;
    std::thread::Builder::new().name("syntra-signals".into()).spawn(move || {
        if !matches!(notice.read(&mut [0u8]), Ok(1)) {
            return;
        }
        post();
        std::thread::sleep(SHUTDOWN_LIMIT);
        // SAFETY: The one-shot handler has been reset, so this ends a process that did not stop in time.
        unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    })?;
    NOTICE.store(sender.into_raw_fd(), Ordering::Release);
    // SAFETY: The zeroed action is valid, the handler stays loaded and the kernel copies the structure.
    let installed = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = terminated as extern "C" fn(c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART | libc::SA_RESETHAND;
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut())
    };
    if installed == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
