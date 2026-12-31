use super::{Payload, PNG};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

const LIMIT: Duration = Duration::from_secs(1);
const XA_ATOM: c_ulong = 4;
const ANY_TYPE: c_ulong = 0;
const REPLACE: c_int = 0;
const PROPERTY_NOTIFY: c_int = 28;
const PROPERTY_DELETED: c_int = 1;
const PROPERTY_CHANGES: c_long = 1 << 22;
const SELECTION_REQUEST: c_int = 30;
const SELECTION_NOTIFY: c_int = 31;
const CHUNK: usize = 64 << 10;
const MAX_TRANSFERS: usize = 32;

library_api!(Xlib, "libX11.so.6", {
    open = c"XOpenDisplay": fn(*const c_char) -> *mut c_void;
    close = c"XCloseDisplay": fn(*mut c_void) -> c_int;
    intern = c"XInternAtom": fn(*mut c_void, *const c_char, c_int) -> c_ulong;
    owner = c"XGetSelectionOwner": fn(*mut c_void, c_ulong) -> c_ulong;
    root = c"XDefaultRootWindow": fn(*mut c_void) -> c_ulong;
    window = c"XCreateSimpleWindow": fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong) -> c_ulong;
    change = c"XChangeProperty": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_int, c_int, *const u8, c_int) -> c_int;
    read = c"XGetWindowProperty": fn(*mut c_void, c_ulong, c_ulong, c_long, c_long, c_int, c_ulong, *mut c_ulong, *mut c_int, *mut c_ulong, *mut c_ulong, *mut *mut u8) -> c_int;
    free = c"XFree": fn(*mut c_void) -> c_int;
    select = c"XSelectInput": fn(*mut c_void, c_ulong, c_long) -> c_int;
    own = c"XSetSelectionOwner": fn(*mut c_void, c_ulong, c_ulong, c_ulong) -> c_int;
    sync = c"XSync": fn(*mut c_void, c_int) -> c_int;
    grab = c"XGrabServer": fn(*mut c_void) -> c_int;
    ungrab = c"XUngrabServer": fn(*mut c_void) -> c_int;
    send = c"XSendEvent": fn(*mut c_void, c_ulong, c_int, c_long, *mut XEvent) -> c_int;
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

static PRIVATE_DISPLAY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

struct Display<'a>(&'a Xlib, *mut c_void);

impl Drop for Display<'_> {
    fn drop(&mut self) {
        // SAFETY: The display was opened by this library and is closed once.
        unsafe { (self.0.close)(self.1) };
    }
}

pub(super) struct Copied {
    pub payload: Arc<Payload>,
    pub at: Instant,
    pub window: c_ulong,
}

pub(crate) struct Handoff {
    done: Arc<AtomicBool>,
    until: Instant,
}

impl Handoff {
    pub(super) fn start(proxy: EventLoopProxy, copied: Copied) -> Option<Self> {
        let done = Arc::new(AtomicBool::new(false));
        let until = Instant::now() + LIMIT;
        let finished = done.clone();
        std::thread::Builder::new()
            .name("syntra-clipboard-save".into())
            .spawn(move || {
                save(&copied, until);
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

struct Atoms {
    clipboard: c_ulong,
    targets: c_ulong,
    multiple: c_ulong,
    pair: c_ulong,
    incremental: c_ulong,
}

struct Transfer {
    window: c_ulong,
    property: c_ulong,
    target: c_ulong,
    sent: usize,
}

struct Owner<'a> {
    x: &'a Xlib,
    display: *mut c_void,
    window: c_ulong,
    atoms: Atoms,
    formats: Vec<c_ulong>,
    bytes: &'a [u8],
    transfers: Vec<Transfer>,
}

impl Owner<'_> {
    unsafe fn write(&self, window: c_ulong, property: c_ulong, kind: c_ulong, values: &[c_ulong]) {
        // SAFETY: The caller keeps the display open and format 32 takes native longs.
        unsafe { (self.x.change)(self.display, window, property, kind, 32, REPLACE, values.as_ptr().cast(), values.len() as c_int) };
    }

    unsafe fn write_part(&self, transfer: &Transfer) -> usize {
        let part = &self.bytes[transfer.sent..self.bytes.len().min(transfer.sent + CHUNK)];
        // SAFETY: The caller keeps the display open and the part outlives the call.
        unsafe { (self.x.change)(self.display, transfer.window, transfer.property, transfer.target, 8, REPLACE, part.as_ptr(), part.len() as c_int) };
        part.len()
    }

    unsafe fn convert(&mut self, window: c_ulong, target: c_ulong, property: c_ulong) -> bool {
        // SAFETY: The caller keeps the display open.
        unsafe {
            if target == self.atoms.targets {
                let mut offered = vec![self.atoms.targets, self.atoms.multiple];
                offered.extend(&self.formats);
                self.write(window, property, XA_ATOM, &offered);
                return true;
            }
            if !self.formats.contains(&target) || self.transfers.len() >= MAX_TRANSFERS {
                return false;
            }
            let transfer = Transfer { window, property, target, sent: 0 };
            if self.bytes.len() <= CHUNK {
                self.write_part(&transfer);
            } else {
                (self.x.select)(self.display, window, PROPERTY_CHANGES);
                self.write(window, property, self.atoms.incremental, &[self.bytes.len() as c_ulong]);
                self.transfers.push(transfer);
            }
            true
        }
    }

    unsafe fn convert_pairs(&mut self, window: c_ulong, property: c_ulong) -> bool {
        let (mut kind, mut format, mut count, mut left, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
        // SAFETY: The caller keeps the display open, the output slots are valid and format 32 returns native longs.
        unsafe {
            (self.x.read)(self.display, window, property, 0, 2 * MAX_TRANSFERS as c_long, 0, ANY_TYPE, &mut kind, &mut format, &mut count, &mut left, &mut data);
            if data.is_null() {
                return false;
            }
            let mut pairs = if format == 32 { std::slice::from_raw_parts(data.cast::<c_ulong>(), count as usize).to_vec() } else { Vec::new() };
            (self.x.free)(data.cast());
            for pair in pairs.as_chunks_mut::<2>().0 {
                if pair[1] == 0 || !self.convert(window, pair[0], pair[1]) {
                    pair[1] = 0;
                }
            }
            self.write(window, property, self.atoms.pair, &pairs);
            !pairs.is_empty()
        }
    }

    unsafe fn answer(&mut self, request: &[c_long; 24]) {
        let [window, selection, target, property, time] = [5, 6, 7, 8, 9].map(|index| request[index] as c_ulong);
        let property = if property == 0 { target } else { property };
        // SAFETY: The caller keeps the display open and the reply has the XEvent layout.
        unsafe {
            let done = selection == self.atoms.clipboard && if target == self.atoms.multiple { self.convert_pairs(window, property) } else { self.convert(window, target, property) };
            let mut reply = XEvent { space: [0; 24] };
            reply.kind = SELECTION_NOTIFY;
            for (index, value) in [(4, window), (5, selection), (6, target), (7, if done { property } else { 0 }), (8, time)] {
                reply.space[index] = value as c_long;
            }
            (self.x.send)(self.display, window, 0, 0, &mut reply);
        }
    }

    unsafe fn advance(&mut self, window: c_ulong, property: c_ulong) {
        let Some(index) = self.transfers.iter().position(|transfer| transfer.window == window && transfer.property == property) else { return };
        // SAFETY: The caller keeps the display open.
        match unsafe { self.write_part(&self.transfers[index]) } {
            0 => drop(self.transfers.swap_remove(index)),
            sent => self.transfers[index].sent += sent,
        }
    }
}

impl Owner<'_> {
    unsafe fn server_time(&self) -> Option<c_ulong> {
        // SAFETY: The caller keeps the display open, the empty value needs no data and only queued events are read.
        unsafe {
            (self.x.select)(self.display, self.window, PROPERTY_CHANGES);
            self.write(self.window, self.atoms.clipboard, XA_ATOM, &[]);
            (self.x.sync)(self.display, 0);
            let mut time = None;
            while (self.x.pending)(self.display) > 0 {
                let mut event = XEvent { space: [0; 24] };
                (self.x.next)(self.display, &mut event);
                if event.kind == PROPERTY_NOTIFY {
                    time = Some(event.space[6] as c_ulong);
                }
            }
            time
        }
    }

    unsafe fn take_over(&self, previous: c_ulong, copied: Instant) -> bool {
        // SAFETY: The caller keeps the display open and the server grab ends before returning.
        unsafe {
            (self.x.grab)(self.display);
            let taken = (self.x.owner)(self.display, self.atoms.clipboard) == previous && self.server_time().is_some_and(|now| self.claim(now, copied.elapsed()));
            (self.x.ungrab)(self.display);
            (self.x.sync)(self.display, 0);
            taken
        }
    }

    unsafe fn claim(&self, now: c_ulong, age: Duration) -> bool {
        let age = u32::try_from(age.as_millis()).unwrap_or(u32::MAX).min(u32::MAX / 4);
        let mut delay = 0;
        loop {
            let time = (now as u32).wrapping_sub(age - delay).max(1);
            // SAFETY: The caller keeps the display open and the window belongs to it.
            unsafe {
                (self.x.own)(self.display, self.atoms.clipboard, self.window, time.into());
                if (self.x.owner)(self.display, self.atoms.clipboard) == self.window {
                    return true;
                }
            }
            if delay == age {
                return false;
            }
            delay = (delay * 2 + 1).min(age);
        }
    }
}

fn save(copied: &Copied, until: Instant) -> bool {
    let payload = &*copied.payload;
    let Some(x) = Xlib::load() else { return false };
    let formats: &[&CStr] = if payload.kind == PNG { &[c"image/png"] } else { &[c"UTF8_STRING", c"text/plain;charset=utf-8", c"text/plain"] };
    // SAFETY: The connection is private to this thread, every pointer outlives its call and XNextEvent runs only when an event is queued.
    unsafe {
        let raw = (x.open)(std::ptr::null());
        if raw.is_null() {
            return false;
        }
        let display = Display(&x, raw);
        PRIVATE_DISPLAY.store(raw, Ordering::Release);
        winit::platform::x11::register_xlib_error_hook(Box::new(|display, _| display == PRIVATE_DISPLAY.load(Ordering::Acquire)));
        let d = display.1;
        let atom = |name: &CStr| (x.intern)(d, name.as_ptr(), 0);
        let manager = atom(c"CLIPBOARD_MANAGER");
        if (x.owner)(d, manager) == 0 {
            return false;
        }
        let window = (x.window)(d, (x.root)(d), 0, 0, 1, 1, 0, 0, 0);
        let atoms = Atoms { clipboard: atom(c"CLIPBOARD"), targets: atom(c"TARGETS"), multiple: atom(c"MULTIPLE"), pair: atom(c"ATOM_PAIR"), incremental: atom(c"INCR") };
        let mut owner = Owner { x: &x, display: d, window, atoms, formats: formats.iter().map(|name| atom(name)).collect(), bytes: &payload.bytes, transfers: Vec::new() };
        if !owner.take_over(copied.window, copied.at) {
            return false;
        }
        let property = atom(c"SYNTRA_SAVE_TARGETS");
        owner.write(window, property, XA_ATOM, &owner.formats);
        (x.convert)(d, manager, atom(c"SAVE_TARGETS"), property, window, 0);
        let mut confirmed = false;
        loop {
            while (x.pending)(d) > 0 {
                let mut event = XEvent { space: [0; 24] };
                (x.next)(d, &mut event);
                match event.kind {
                    SELECTION_REQUEST => owner.answer(&event.space),
                    PROPERTY_NOTIFY if event.space[7] as c_int == PROPERTY_DELETED => owner.advance(event.space[4] as c_ulong, event.space[5] as c_ulong),
                    SELECTION_NOTIFY if event.space[4] as c_ulong == owner.window => confirmed = true,
                    _ => {}
                }
            }
            if confirmed && owner.transfers.is_empty() {
                return true;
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
