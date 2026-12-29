use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

const LIMIT: Duration = Duration::from_secs(1);
const XA_ATOM: c_ulong = 4;
const REPLACE: c_int = 0;
const SELECTION_NOTIFY: c_int = 31;

library_api!(Xlib, "libX11.so.6", {
    open = c"XOpenDisplay": fn(*const c_char) -> *mut c_void;
    close = c"XCloseDisplay": fn(*mut c_void) -> c_int;
    intern = c"XInternAtom": fn(*mut c_void, *const c_char, c_int) -> c_ulong;
    owner = c"XGetSelectionOwner": fn(*mut c_void, c_ulong) -> c_ulong;
    root = c"XDefaultRootWindow": fn(*mut c_void) -> c_ulong;
    window = c"XCreateSimpleWindow": fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong) -> c_ulong;
    change = c"XChangeProperty": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_int, c_int, *const u8, c_int) -> c_int;
    convert = c"XConvertSelection": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_ulong, c_ulong) -> c_int;
    pending = c"XPending": fn(*mut c_void) -> c_int;
    next = c"XNextEvent": fn(*mut c_void, *mut XEvent) -> c_int;
    descriptor = c"XConnectionNumber": fn(*mut c_void) -> c_int;
});

#[repr(C)]
pub(crate) union XEvent {
    kind: c_int,
    space: [c_long; 24],
}

struct Display<'a>(&'a Xlib, *mut c_void);

impl Drop for Display<'_> {
    fn drop(&mut self) {
        // SAFETY: The display was opened by this library and is closed once.
        unsafe { (self.0.close)(self.1) };
    }
}

pub(crate) struct Handoff {
    done: Arc<AtomicBool>,
    until: Instant,
}

impl Handoff {
    pub(super) fn start(proxy: EventLoopProxy, targets: &'static [&'static CStr]) -> Option<Self> {
        let done = Arc::new(AtomicBool::new(false));
        let until = Instant::now() + LIMIT;
        let finished = done.clone();
        std::thread::Builder::new()
            .name("syntra-clipboard-save".into())
            .spawn(move || {
                save(targets, until);
                finished.store(true, Ordering::Release);
                proxy.wake_up();
            })
            .ok()?;
        Some(Self { done, until })
    }

    pub(crate) fn wait(&self) -> Option<Instant> {
        (!self.done.load(Ordering::Acquire) && Instant::now() < self.until).then_some(self.until)
    }
}

fn save(targets: &[&CStr], until: Instant) -> bool {
    let Some(x) = Xlib::load() else { return false };
    // SAFETY: The connection is private to this thread, every pointer outlives its call and XNextEvent runs only when an event is queued.
    unsafe {
        let raw = (x.open)(std::ptr::null());
        if raw.is_null() {
            return false;
        }
        let display = Display(&x, raw);
        let d = display.1;
        let atom = |name: &CStr| (x.intern)(d, name.as_ptr(), 0);
        let manager = atom(c"CLIPBOARD_MANAGER");
        if (x.owner)(d, manager) == 0 {
            return false;
        }
        let window = (x.window)(d, (x.root)(d), 0, 0, 1, 1, 0, 0, 0);
        let property = atom(c"SYNTRA_SAVE_TARGETS");
        let list: Vec<c_ulong> = targets.iter().map(|name| atom(name)).collect();
        (x.change)(d, window, property, XA_ATOM, 32, REPLACE, list.as_ptr().cast(), list.len() as c_int);
        (x.convert)(d, manager, atom(c"SAVE_TARGETS"), property, window, 0);
        loop {
            while (x.pending)(d) > 0 {
                let mut event = XEvent { space: [0; 24] };
                (x.next)(d, &mut event);
                if event.kind == SELECTION_NOTIFY {
                    return true;
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let mut fd = libc::pollfd { fd: (x.descriptor)(d), events: libc::POLLIN, revents: 0 };
            libc::poll(&mut fd, 1, left.as_millis() as c_int + 1);
        }
    }
}
