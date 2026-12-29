use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::ffi::c_void;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use winit::window::Window;

const MAX_TOKEN: usize = 1024;

struct Ignored;

impl Dispatch<WlRegistry, GlobalListContents> for Ignored {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Ignored: ignore XdgActivationV1);

pub(crate) struct Activation {
    manager: XdgActivationV1,
    surface: WlSurface,
    connection: Connection,
    _globals: GlobalList,
    queue: EventQueue<Ignored>,
}

impl Activation {
    pub(crate) fn new(window: &dyn Window) -> Option<Self> {
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) = (window.display_handle().ok()?.as_raw(), window.window_handle().ok()?.as_raw()) else { return None };
        // SAFETY: The caller keeps the window, its surface and its display alive longer than this value.
        unsafe { Self::attach(display.display.as_ptr(), surface.surface.as_ptr()) }
    }

    unsafe fn attach(display: *mut c_void, surface: *mut c_void) -> Option<Self> {
        // SAFETY: The caller provides a live display.
        let connection = Connection::from_backend(unsafe { Backend::from_foreign_display(display.cast()) });
        // SAFETY: The caller provides a live surface of that display.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
        let surface = WlSurface::from_id(&connection, id).ok()?;
        let (globals, queue) = registry_queue_init::<Ignored>(&connection).ok()?;
        let manager = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
        Some(Self { manager, surface, connection, _globals: globals, queue })
    }

    pub(crate) fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut Ignored);
    }

    pub(crate) fn activate(&self, token: &str) -> bool {
        if token.len() > MAX_TOKEN || token.contains('\0') {
            return false;
        }
        self.manager.activate(token.to_owned(), &self.surface);
        self.connection.flush().is_ok()
    }
}

#[cfg(test)]
mod tests;
