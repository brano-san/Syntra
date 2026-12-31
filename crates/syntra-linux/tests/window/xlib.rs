use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};

pub type Event = [c_long; 24];
pub const ROOT_MANAGER: c_long = 1 << 19 | 1 << 20;
pub const PROPERTY_CHANGES: c_long = 1 << 22;
pub const MAP_REQUEST: c_int = 20;
pub const CONFIGURE_REQUEST: c_int = 23;
pub const PROPERTY_NOTIFY: c_int = 28;
pub const SELECTION_REQUEST: c_int = 30;
pub const SELECTION_NOTIFY: c_int = 31;
pub const CLIENT_MESSAGE: c_int = 33;

macro_rules! functions {
    ($($name:ident = $symbol:literal: fn($($arg:ty),*) -> $ret:ty;)*) => {
        pub struct Xlib { _library: libloading::Library, $(pub $name: unsafe extern "C" fn($($arg),*) -> $ret,)* }
        impl Xlib {
            pub fn load() -> Self {
                // SAFETY: The fixed soname exports these C signatures and the value owns the library.
                unsafe {
                    let library = libloading::Library::new("libX11.so.6").unwrap();
                    Self { $($name: *library.get($symbol.to_bytes_with_nul()).unwrap(),)* _library: library }
                }
            }
        }
    };
}

functions! {
    open = c"XOpenDisplay": fn(*const c_char) -> *mut c_void;
    intern = c"XInternAtom": fn(*mut c_void, *const c_char, c_int) -> c_ulong;
    root = c"XDefaultRootWindow": fn(*mut c_void) -> c_ulong;
    select = c"XSelectInput": fn(*mut c_void, c_ulong, c_long) -> c_int;
    next = c"XNextEvent": fn(*mut c_void, *mut Event) -> c_int;
    flush = c"XFlush": fn(*mut c_void) -> c_int;
    map = c"XMapWindow": fn(*mut c_void, c_ulong) -> c_int;
    unmap = c"XUnmapWindow": fn(*mut c_void, c_ulong) -> c_int;
    resize = c"XMoveResizeWindow": fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint) -> c_int;
    window = c"XCreateSimpleWindow": fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong) -> c_ulong;
    owner = c"XGetSelectionOwner": fn(*mut c_void, c_ulong) -> c_ulong;
    destroy = c"XDestroyWindow": fn(*mut c_void, c_ulong) -> c_int;
    own = c"XSetSelectionOwner": fn(*mut c_void, c_ulong, c_ulong, c_ulong) -> c_int;
    convert = c"XConvertSelection": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_ulong, c_ulong) -> c_int;
    change = c"XChangeProperty": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_int, c_int, *const u8, c_int) -> c_int;
    delete = c"XDeleteProperty": fn(*mut c_void, c_ulong, c_ulong) -> c_int;
    read = c"XGetWindowProperty": fn(*mut c_void, c_ulong, c_ulong, c_long, c_long, c_int, c_ulong, *mut c_ulong, *mut c_int, *mut c_ulong, *mut c_ulong, *mut *mut u8) -> c_int;
    send = c"XSendEvent": fn(*mut c_void, c_ulong, c_int, c_long, *mut Event) -> c_int;
}

pub struct Client {
    pub x: Xlib,
    pub display: *mut c_void,
}

impl Client {
    pub fn connect() -> Self {
        let x = Xlib::load();
        // SAFETY: A null name selects the server from the environment.
        let display = unsafe { (x.open)(std::ptr::null()) };
        assert!(!display.is_null());
        Self { x, display }
    }

    pub fn atom(&self, name: &CStr) -> c_ulong {
        // SAFETY: The display is open and the name is terminated.
        unsafe { (self.x.intern)(self.display, name.as_ptr(), 0) }
    }

    pub fn next(&self) -> (c_int, Event) {
        let mut event = [0; 24];
        // SAFETY: The buffer has the size of an XEvent.
        unsafe { (self.x.next)(self.display, &mut event) };
        (event[0] as c_int, event)
    }

    pub fn window(&self) -> c_ulong {
        // SAFETY: The display is open and creates a window owned by this client.
        unsafe {
            let window = (self.x.window)(self.display, (self.x.root)(self.display), 0, 0, 1, 1, 0, 0, 0);
            (self.x.select)(self.display, window, PROPERTY_CHANGES);
            (self.x.flush)(self.display);
            window
        }
    }

    pub fn time(&self, window: c_ulong) -> c_ulong {
        let clock = self.atom(c"PROBE_CLOCK");
        // SAFETY: The display is open and a zero-length value needs no data.
        unsafe { (self.x.change)(self.display, window, clock, 4, 32, 0, std::ptr::null(), 0) };
        loop {
            let (kind, event) = self.next();
            if kind == PROPERTY_NOTIFY && event[5] as c_ulong == clock {
                return event[6] as c_ulong;
            }
        }
    }

    pub fn claim(&self, window: c_ulong, time: c_ulong) -> bool {
        let clipboard = self.atom(c"CLIPBOARD");
        // SAFETY: The display is open and the window belongs to this client.
        unsafe {
            (self.x.own)(self.display, clipboard, window, time);
            (self.x.owner)(self.display, clipboard) == window
        }
    }
}
