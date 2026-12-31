use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::NonNull;

mod writer;
#[repr(C)]
pub(crate) struct Error {
    name: *const c_char,
    message: *const c_char,
    flags: u32,
    padding: *mut c_void,
}

impl Error {
    pub(crate) fn new() -> Self {
        Error { name: std::ptr::null(), message: std::ptr::null(), flags: 0, padding: std::ptr::null_mut() }
    }

    pub(crate) unsafe fn service_missing(&self) -> bool {
        // SAFETY: Libdbus keeps the terminated error name alive until the error is released.
        let name = unsafe { text(self.name) };
        name.strip_prefix("org.freedesktop.DBus.Error.").is_some_and(|kind| kind.starts_with("Spawn.") || matches!(kind, "ServiceUnknown" | "NameHasNoOwner" | "UnknownMethod" | "UnknownInterface" | "UnknownObject"))
    }
}
#[repr(C, align(8))]
pub(crate) struct Iter([u8; 128]);

impl Iter {
    pub(crate) fn new() -> Self {
        Iter([0; 128])
    }
}

library_api! {Api,"libdbus-1.so.3", {
    set_exit = c"dbus_connection_set_exit_on_disconnect":fn(*mut c_void,u32);
        threads_init = c"dbus_threads_init_default": fn() -> u32;
        error_init = c"dbus_error_init": fn(*mut Error);
        error_free = c"dbus_error_free": fn(*mut Error);
        open_private = c"dbus_connection_open_private": fn(*const c_char, *mut Error) -> *mut c_void;
        register = c"dbus_bus_register": fn(*mut c_void, *mut Error) -> u32;
        read_write = c"dbus_connection_read_write": fn(*mut c_void, c_int) -> u32;
        pop = c"dbus_connection_pop_message": fn(*mut c_void) -> *mut c_void;
        msg_type = c"dbus_message_get_type": fn(*mut c_void) -> c_int;
        member = c"dbus_message_get_member": fn(*mut c_void) -> *const c_char;
        interface = c"dbus_message_get_interface": fn(*mut c_void) -> *const c_char;
        iter_init = c"dbus_message_iter_init": fn(*mut c_void, *mut Iter) -> u32;
        iter_type = c"dbus_message_iter_get_arg_type": fn(*mut Iter) -> c_int;
        iter_recurse = c"dbus_message_iter_recurse": fn(*mut Iter, *mut Iter);
        iter_basic = c"dbus_message_iter_get_basic": fn(*mut Iter, *mut c_void);
        iter_next = c"dbus_message_iter_next": fn(*mut Iter) -> u32;
        iter_init_append = c"dbus_message_iter_init_append": fn(*mut c_void, *mut Iter);
        iter_append_basic = c"dbus_message_iter_append_basic": fn(*mut Iter, c_int, *const c_void) -> u32;
        new_return = c"dbus_message_new_method_return": fn(*mut c_void) -> *mut c_void;
        send = c"dbus_connection_send": fn(*mut c_void, *mut c_void, *mut u32) -> u32;
        flush = c"dbus_connection_flush": fn(*mut c_void);
        unref = c"dbus_message_unref": fn(*mut c_void);
        new_method_call = c"dbus_message_new_method_call": fn(*const c_char, *const c_char, *const c_char, *const c_char) -> *mut c_void;
        new_signal = c"dbus_message_new_signal": fn(*const c_char, *const c_char, *const c_char) -> *mut c_void;
        new_error = c"dbus_message_new_error": fn(*mut c_void, *const c_char, *const c_char) -> *mut c_void;
        call = c"dbus_connection_send_with_reply_and_block": fn(*mut c_void, *mut c_void, c_int, *mut Error) -> *mut c_void;
        open_container = c"dbus_message_iter_open_container": fn(*mut Iter, c_int, *const c_char, *mut Iter) -> u32;
        abandon_container = c"dbus_message_iter_abandon_container_if_open": fn(*mut Iter, *mut Iter);
        close_container = c"dbus_message_iter_close_container": fn(*mut Iter, *mut Iter) -> u32;
        add_match = c"dbus_bus_add_match": fn(*mut c_void, *const c_char, *mut Error);
        path = c"dbus_message_get_path": fn(*mut c_void) -> *const c_char;
        unique_name = c"dbus_bus_get_unique_name": fn(*mut c_void) -> *const c_char;
        unix_fd = c"dbus_connection_get_unix_fd": fn(*mut c_void, *mut c_int) -> u32;
        dispatch_status = c"dbus_connection_get_dispatch_status": fn(*mut c_void) -> c_int;
        close = c"dbus_connection_close": fn(*mut c_void);
        release = c"dbus_connection_unref": fn(*mut c_void);
    }
}

pub(crate) fn load() -> Option<&'static Api> {
    static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
    API.get_or_init(|| {
        let api = Api::load()?;
        // SAFETY: The loaded library exposes the argument-free D-Bus initializer.
        (unsafe { (api.threads_init)() } != 0).then_some(api)
    })
    .as_ref()
}
pub(crate) unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: The non-null D-Bus string is terminated and copied before releasing its owner.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
pub(crate) struct Message<'a> {
    api: &'a Api,
    raw: NonNull<c_void>,
}

impl Drop for Message<'_> {
    fn drop(&mut self) {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe { (self.api.unref)(self.raw.as_ptr()) };
    }
}
pub fn session_address() -> Option<String> {
    ["DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS"].iter().find_map(|k| std::env::var(k).ok().filter(|a| !a.is_empty())).or_else(|| Some(format!("unix:path={}/bus", std::env::var("XDG_RUNTIME_DIR").ok()?)))
}
