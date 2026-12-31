use crate::{
    activation::Activation,
    atspi,
    clipboard::{Clipboard, Handoff},
    gl::{Renderer, ATLAS},
    input, LinuxError, LinuxText,
};
use syntra_gfx::input::{CursorIcon, Event, MouseButton, Mods, DropPhase, HitArea, Preedit};
use syntra_gfx::shell::{Application, FrameInfo, Placement, Waker, WindowCx, WindowOptions};
use syntra_gfx::paragraph::TextLayout;
use syntra_gfx::text::{FontStyle, Gfx};
use raw_window_handle::{HasWindowHandle, RawWindowHandle, HasDisplayHandle, RawDisplayHandle, DisplayHandle};
use std::ffi::{c_void, c_ulong, c_uint, c_int, c_char, CString};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::data_transfer::TypeHint;
use winit::dpi::{LogicalSize, PhysicalSize, PhysicalPosition};
use winit::event::{WindowEvent, ElementState, Ime, MouseScrollDelta};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::icon::RgbaIcon;
use winit::platform::wayland::{ActiveEventLoopExtWayland, WindowAttributesWayland};
use winit::platform::x11::{EventLoopBuilderExtX11, WindowAttributesX11};
use winit::window::{Window, WindowAttributes, WindowId, ImeEnableRequest, ImeRequest, ImeCapabilities, ImeRequestData, Theme, ResizeDirection};

const APP_ID: &str = "syntra";
const PROBE_STEP: Duration = Duration::from_millis(150);
const PROBE_STEPS: u8 = 6;
const PROBE_MISSES: u8 = 3;
const BLUR_REGION: &std::ffi::CStr = c"_KDE_NET_WM_BLUR_BEHIND_REGION";

library_api!(X11, "libX11.so.6", {
    intern = c"XInternAtom": fn(*mut c_void, *const c_char, c_int) -> c_ulong;
    owner = c"XGetSelectionOwner": fn(*mut c_void, c_ulong) -> c_ulong;
    root = c"XRootWindow": fn(*mut c_void, c_int) -> c_ulong;
    properties = c"XListProperties": fn(*mut c_void, c_ulong, *mut c_int) -> *mut c_ulong;
    free = c"XFree": fn(*mut c_void) -> c_int;
    change = c"XChangeProperty": fn(*mut c_void, c_ulong, c_ulong, c_ulong, c_int, c_int, *const u8, c_int) -> c_int;
    delete = c"XDeleteProperty": fn(*mut c_void, c_ulong, c_ulong) -> c_int;
    flush = c"XFlush": fn(*mut c_void) -> c_int;
    sync = c"XSync": fn(*mut c_void, c_int) -> c_int;
    geometry = c"XGetGeometry": fn(*mut c_void, c_ulong, *mut c_ulong, *mut c_int, *mut c_int, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_int;
});

#[derive(Default, Clone, Copy)]
struct Effects {
    alpha: bool,
    blur: bool,
}

impl Effects {
    fn detect(handle: DisplayHandle<'_>) -> Self {
        let x = match handle.as_raw() {
            RawDisplayHandle::Wayland(_) => return Self { alpha: true, blur: true },
            RawDisplayHandle::Xlib(x) => x,
            _ => return Self::default(),
        };
        let (Some(display), Some(api), Ok(name)) = (x.display, X11::load(), CString::new(format!("_NET_WM_CM_S{}", x.screen))) else { return Self::default() };
        let d = display.as_ptr();
        // SAFETY: Winit owns the display and screen, XListProperties returns count atoms kept alive until XFree.
        unsafe {
            let selection = (api.intern)(d, name.as_ptr(), 1);
            if selection == 0 || (api.owner)(d, selection) == 0 {
                return Self::default();
            }
            let atom = (api.intern)(d, BLUR_REGION.as_ptr(), 1);
            let mut count = 0;
            let mut blur = false;
            if atom != 0 {
                let props = (api.properties)(d, (api.root)(d, x.screen), &mut count);
                if !props.is_null() {
                    blur = count > 0 && std::slice::from_raw_parts(props, count as usize).contains(&atom);
                    (api.free)(props.cast());
                }
            }
            Self { alpha: true, blur }
        }
    }

    fn allowed(self, high_contrast: bool) -> Self {
        if high_contrast {
            Self::default()
        } else {
            self
        }
    }
}

fn set_blur(window: &dyn Window, enabled: bool) {
    let (Ok(display), Ok(handle)) = (window.display_handle(), window.window_handle()) else { return };
    match (display.as_raw(), handle.as_raw()) {
        (RawDisplayHandle::Wayland(_), RawWindowHandle::Wayland(_)) => window.set_blur(enabled),
        (RawDisplayHandle::Xlib(_), RawWindowHandle::Xlib(w)) => set_x11_blur(display, w.window, enabled),
        _ => {}
    }
}

fn set_x11_blur(display: DisplayHandle<'_>, window: c_ulong, enabled: bool) {
    let RawDisplayHandle::Xlib(x) = display.as_raw() else { return };
    let (Some(display), Some(api)) = (x.display, X11::load()) else { return };
    const XA_CARDINAL: c_ulong = 6;
    const PROP_MODE_REPLACE: c_int = 0;
    let d = display.as_ptr();
    // SAFETY: The display borrow covers each call. KWin's whole-window property has zero elements and no data.
    unsafe {
        let atom = (api.intern)(d, BLUR_REGION.as_ptr(), 1);
        if atom == 0 {
            return;
        }
        if enabled {
            (api.change)(d, window, atom, XA_CARDINAL, 32, PROP_MODE_REPLACE, std::ptr::null(), 0);
        } else {
            (api.delete)(d, window, atom);
        }
        (api.flush)(d);
    }
}

fn settled_x11_window(window: &dyn Window) -> Option<c_ulong> {
    let (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(handle)) = (window.display_handle().ok()?.as_raw(), window.window_handle().ok()?.as_raw()) else { return None };
    // SAFETY: The borrowed window keeps the display open during the call.
    unsafe { (X11::load()?.sync)(display.display?.as_ptr(), 0) };
    Some(handle.window)
}

fn alpha_visual(window: &dyn Window) -> bool {
    let (Ok(display), Ok(handle)) = (window.display_handle(), window.window_handle()) else { return false };
    match (display.as_raw(), handle.as_raw()) {
        (RawDisplayHandle::Wayland(_), RawWindowHandle::Wayland(_)) => true,
        (RawDisplayHandle::Xlib(d), RawWindowHandle::Xlib(w)) => {
            let (Some(display), Some(api)) = (d.display, X11::load()) else { return false };
            let (mut root, mut x, mut y, mut width, mut height, mut border, mut depth) = (0, 0, 0, 0, 0, 0, 0);
            // SAFETY: The borrowed window owns both handles and the geometry fields are valid Xlib output slots.
            unsafe { (api.geometry)(display.as_ptr(), w.window, &mut root, &mut x, &mut y, &mut width, &mut height, &mut border, &mut depth) != 0 && depth == 32 }
        }
        _ => false,
    }
}

fn window_icon() -> Result<RgbaIcon, LinuxError> {
    let bytes = include_bytes!("../../../assets/icon/hicolor/128x128/apps/syntra.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(window_error)?;
    let mut rgba = vec![0; reader.output_buffer_size().ok_or(LinuxError::InvalidSize)?];
    let frame = reader.next_frame(&mut rgba).map_err(window_error)?;
    RgbaIcon::new(rgba, frame.width, frame.height).map_err(window_error)
}

struct Proxy(EventLoopProxy, AtomicBool, AtomicBool);
impl Waker for Proxy {
    fn wake(&self) {
        if !self.1.swap(true, Ordering::AcqRel) {
            self.0.wake_up();
        }
    }
}

struct Probe {
    due: Instant,
    left: u8,
    missed: u8,
}

struct State {
    activation: Option<Activation>,
    wayland: bool,
    renderer: Option<Renderer>,
    alpha: bool,
    transparent: bool,
    effects: Effects,
    blurred: bool,
    window: Box<dyn Window>,
    gfx: Gfx<LinuxText>,
    clipboard: Clipboard,
    parent: String,
    requests: crate::clipboard::Requests,
    next: Option<Instant>,
    visible: bool,
    occluded: bool,
    minimized: bool,
    shown: bool,
    withdrawn: bool,
    probe: Option<Probe>,
    awaiting_frame: bool,
    leaving: Option<Handoff>,
    focused: bool,
    attention: bool,
    capture: bool,
    pressed: u8,
    outside: bool,
    pointer: (f32, f32),
    drag: (f32, f32),
    mods: Mods,
    clicks: input::Clicks,
    button: Option<HitArea>,
    cursor: CursorIcon,
    edge: Option<ResizeDirection>,
    placement: Placement,
    minimum: (f32, f32),
    ime: Option<syntra_gfx::render::Rect>,
    composition: input::Composition,
    recovering: bool,
    appearance: [Option<bool>; 3],
    meta: bool,
}
impl State {
    fn open(el: &dyn ActiveEventLoop, opts: &WindowOptions, alpha: bool) -> Result<(Box<dyn Window>, Renderer), LinuxError> {
        let mut attrs = WindowAttributes::default().with_title(&opts.title).with_visible(opts.visible).with_decorations(false).with_transparent(alpha).with_min_surface_size(LogicalSize::new(opts.min_width.max(1.), opts.min_height.max(1.)));
        attrs = attrs.with_window_icon(Some(window_icon()?.into()));
        if el.is_wayland() {
            attrs = attrs.with_platform_attributes(Box::new(WindowAttributesWayland::default().with_name(APP_ID, APP_ID)));
        } else {
            attrs = attrs.with_platform_attributes(Box::new(WindowAttributesX11::default().with_name(APP_ID, APP_ID)));
        }
        attrs = match opts.placement {
            Some(p) => attrs.with_surface_size(PhysicalSize::new(p.width.max(1), p.height.max(1))).with_position(PhysicalPosition::new(p.x, p.y)).with_maximized(p.maximized),
            None => attrs.with_surface_size(LogicalSize::new(opts.width.max(1.), opts.height.max(1.))),
        };
        let window = el.create_window(attrs).map_err(window_error)?;
        if alpha && !alpha_visual(&*window) {
            return Err(window_error("no ARGB visual"));
        }
        let renderer = Renderer::window(&*window, alpha)?;
        Ok((window, renderer))
    }

    fn new(el: &dyn ActiveEventLoop, opts: &WindowOptions, sender: crossbeam_channel::Sender<Event>) -> Result<Self, LinuxError> {
        let mut effects = el.display_handle().map(Effects::detect).unwrap_or_default();
        let mut alpha = effects.alpha;
        let (window, renderer) = match Self::open(el, opts, alpha) {
            Err(error) if alpha => {
                eprintln!("Syntra: transparent EGL surface unavailable, using opaque presentation: {error}");
                alpha = false;
                effects = Effects::default();
                Self::open(el, opts, false)?
            }
            result => result?,
        };
        let parent = match window.window_handle().map_err(window_error)?.as_raw() {
            RawWindowHandle::Xlib(h) => format!("x11:{:x}", h.window),
            RawWindowHandle::Xcb(h) => format!("x11:{:x}", h.window.get()),
            _ => String::new(),
        };
        let mut gfx = Gfx::new(LinuxText::new()?, ATLAS);
        gfx.supports_transparency = alpha;
        let focused = window.has_focus();
        let size = window.surface_size();
        let placement = opts.placement.unwrap_or(Placement { x: 0, y: 0, width: size.width, height: size.height, maximized: false, monitor: [0; 2], dpi: (window.scale_factor() * 96.).round() as u32 });
        Ok(Self {
            activation: Activation::new(&*window),
            wayland: el.is_wayland(),
            renderer: Some(renderer),
            transparent: alpha,
            effects,
            blurred: false,
            alpha,
            window,
            gfx,
            clipboard: Clipboard::default(),
            parent,
            requests: crate::clipboard::Requests::new(el, sender),
            next: None,
            visible: opts.visible,
            occluded: false,
            minimized: false,
            shown: opts.visible,
            withdrawn: false,
            probe: None,
            awaiting_frame: false,
            leaving: None,
            focused,
            attention: false,
            capture: false,
            pressed: 0,
            outside: false,
            pointer: (0., 0.),
            drag: (0., 0.),
            mods: Mods::NONE,
            clicks: input::Clicks::default(),
            button: None,
            cursor: CursorIcon::Default,
            edge: None,
            placement,
            minimum: (opts.min_width, opts.min_height),
            ime: None,
            composition: input::Composition::new(!el.is_wayland()),
            recovering: false,
            appearance: [None; 3],
            meta: false,
        })
    }

    fn drawable(&self) -> bool {
        let size = self.window.surface_size();
        !self.withdrawn && !self.occluded && !self.minimized && size.width != 0 && size.height != 0
    }

    fn redraw(&mut self) {
        if self.drawable() {
            self.window.request_redraw();
            if self.wayland && self.visible {
                self.awaiting_frame = true;
                self.probe.get_or_insert_with(|| Probe { due: Instant::now() + PROBE_STEP, left: 1, missed: 0 });
            }
        }
    }
    fn frame_arrived(&mut self) -> bool {
        if let Some(probe) = &mut self.probe {
            probe.missed = 0;
        }
        std::mem::take(&mut self.awaiting_frame) && self.wayland
    }
    fn watch_visibility(&mut self) {
        if self.visible && !self.minimized {
            self.probe = Some(Probe { due: Instant::now() + PROBE_STEP, left: PROBE_STEPS, missed: 0 });
        }
    }
    fn check_visibility(&mut self) {
        let Some(mut probe) = self.probe.take_if(|probe| probe.due <= Instant::now()) else { return };
        let reported = self.window.is_minimized();
        probe.missed = if reported.is_none() && self.awaiting_frame { probe.missed + 1 } else { 0 };
        if reported == Some(true) || probe.missed >= PROBE_MISSES {
            self.minimized = true;
            return;
        }
        probe.left = probe.left.saturating_sub(1);
        if self.minimized || probe.left == 0 && probe.missed == 0 {
            return;
        }
        probe.due = Instant::now() + PROBE_STEP;
        self.probe = Some(probe);
        if self.wayland && !self.awaiting_frame {
            self.redraw();
        }
    }
    fn frame_placement(&mut self) {
        if self.minimized || !self.visible || self.window.is_minimized() == Some(true) {
            return;
        }
        let display = self.window.current_monitor();
        let monitor = display.as_ref().and_then(|m| m.position()).map_or([0; 2], |p| [p.x, p.y]);
        let dpi = (self.window.scale_factor() * 96.).round() as u32;
        self.placement.maximized = self.window.is_maximized();
        if self.placement.maximized {
            if self.placement.monitor != monitor || self.placement.dpi != dpi {
                let [left, top] = monitor;
                let size = display.and_then(|m| m.current_video_mode()).map_or_else(|| self.window.surface_size(), |mode| mode.size());
                let work = [left, top, left.saturating_add_unsigned(size.width), top.saturating_add_unsigned(size.height)];
                if let Some(new) = self.placement.fit(monitor, work, dpi, self.minimum) {
                    self.placement = new;
                }
            }
            return;
        }
        let size = self.window.surface_size();
        if size.width != 0 && size.height != 0 {
            self.placement.monitor = monitor;
            self.placement.dpi = dpi;
            self.placement.width = size.width;
            self.placement.height = size.height;
        }
        if let Ok(p) = self.window.outer_position() {
            self.placement.x = p.x;
            self.placement.y = p.y;
        }
    }
    fn update_ime(&mut self, rect: Option<syntra_gfx::render::Rect>) {
        if self.ime == rect {
            return;
        }
        let request = if let Some(r) = rect {
            let data = ImeRequestData::default().with_cursor_area(PhysicalPosition::new(r.x as i32, r.y as i32).into(), PhysicalSize::new(r.w.max(1.) as u32, r.h.max(1.) as u32).into());
            if self.ime.is_some() {
                ImeRequest::Update(data)
            } else if let Some(enable) = ImeEnableRequest::new(ImeCapabilities::new().with_cursor_area(), data) {
                ImeRequest::Enable(enable)
            } else {
                return;
            }
        } else {
            ImeRequest::Disable
        };
        if self.ime.is_none() || rect.is_none() {
            self.composition.disabled();
        }
        if self.window.request_ime_update(request).is_ok() {
            self.ime = rect;
        }
    }

    fn resize_edge(&self, x: f32, y: f32) -> Option<ResizeDirection> {
        if self.window.is_maximized() || self.window.is_decorated() || self.capture {
            return None;
        }
        let size = self.window.surface_size();
        input::resize_edge(x, y, (size.width as f32, size.height as f32), 5. * self.window.scale_factor() as f32)
    }
    fn reveal(&mut self) {
        if !self.visible && !self.withdrawn {
            self.visible = true;
            self.minimized = false;
            self.occluded = false;
            self.window.set_visible(true);
        }
    }
    fn apply_cursor(&self) {
        let icon = self.edge.map_or_else(|| input::cursor(self.cursor), Into::into);
        self.window.set_cursor(icon.into());
    }
}

struct Cx<'a> {
    state: &'a mut State,
    el: &'a dyn ActiveEventLoop,
}
impl WindowCx for Cx<'_> {
    fn text_layout(&mut self, text: &str, style: FontStyle, width: f32, line_height: f32, cut: Option<(f32, f32, f32)>) -> Option<TextLayout> {
        Some(TextLayout::plain(&mut self.state.gfx, text, style, width, line_height, cut))
    }

    fn double_click_time(&self) -> std::time::Duration {
        input::double_click_time()
    }

    fn activate(&mut self) {
        self.state.reveal();
        if self.el.is_wayland() {
            self.attention();
            return;
        }
        self.state.minimized = false;
        self.state.occluded = false;
        self.state.window.set_minimized(false);
        self.state.window.focus_window();
    }

    fn activate_with(&mut self, token: &str) {
        self.state.reveal();
        if !self.state.activation.as_ref().is_some_and(|activation| activation.activate(token)) {
            self.activate();
        }
    }

    fn attention(&mut self) {
        if !self.state.focused && !self.state.attention {
            self.state.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            self.state.attention = true;
        }
    }
    fn request_frame(&mut self) {
        self.state.redraw();
    }
    fn set_cursor(&mut self, cursor: CursorIcon) {
        if self.state.cursor != cursor {
            self.state.cursor = cursor;
            self.state.apply_cursor();
        }
    }
    fn capture_pointer(&mut self, on: bool) {
        self.state.capture = on;
        if on && self.state.edge.take().is_some() {
            self.state.apply_cursor();
        }
    }
    fn set_title(&mut self, title: &str) {
        self.state.window.set_title(title);
    }
    fn hide(&mut self) {
        self.state.window.set_visible(false);
        self.state.visible = false;
        if self.state.wayland && !self.state.withdrawn {
            self.state.withdrawn = crate::activation::withdraw(&*self.state.window);
        }
    }
    fn can_reopen(&self) -> bool {
        !self.state.wayland
    }
    fn minimize(&mut self) {
        self.state.window.set_minimized(true);
        self.state.watch_visibility();
    }
    fn toggle_maximize(&mut self) {
        let w = &self.state.window;
        w.set_maximized(!w.is_maximized());
    }
    fn placement(&self) -> Option<Placement> {
        self.state.placement.valid().then_some(self.state.placement)
    }
    fn restore_placement(&mut self, placement: Placement) {
        let w = &self.state.window;
        let display = w.available_monitors().find(|m| m.position().is_some_and(|p| [p.x, p.y] == placement.monitor)).or_else(|| w.current_monitor()).or_else(|| w.primary_monitor());
        let Some(display) = display else { return };
        let origin = display.position().map_or([0; 2], |p| [p.x, p.y]);
        let dpi = (display.scale_factor() * 96.).round() as u32;
        let size = display.current_video_mode().map_or_else(|| w.surface_size(), |mode| mode.size());
        let work = [origin[0], origin[1], origin[0].saturating_add_unsigned(size.width), origin[1].saturating_add_unsigned(size.height)];
        let Some(next) = placement.fit(origin, work, dpi, self.state.minimum) else { return };
        if !self.el.is_wayland() {
            w.set_outer_position(PhysicalPosition::new(next.x, next.y).into());
        }
        let _ = w.request_surface_size(PhysicalSize::new(next.width, next.height).into());
        w.set_maximized(next.maximized);
        self.state.placement = next;
    }
    fn drag_threshold(&self) -> f32 {
        4. * self.state.window.scale_factor() as f32
    }
    fn request_clipboard(&mut self, token: u64) {
        self.state.requests.request(token, self.el, &self.state.clipboard);
    }
    fn cancel_composition(&mut self) {
        self.state.composition.disabled();
        self.state.update_ime(None);
    }
    fn paste_primary(&mut self, token: u64) -> bool {
        self.state.clipboard.primary(self.el, token)
    }
    fn pick_files(&mut self, token: u64, title: &str, folders: bool) {
        self.state.requests.pick(token, &self.state.parent, title, folders, None, &[]);
    }
    fn pick_file(&mut self, token: u64, title: &str, extensions: &'static [&'static str]) {
        self.state.requests.pick(token, &self.state.parent, title, false, None, extensions);
    }
    fn pick_save(&mut self, token: u64, title: &str, name: &str) {
        self.state.requests.pick(token, &self.state.parent, title, false, Some(name), &[]);
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool {
        self.state.clipboard.write(self.el, TypeHint::Plaintext, text.as_bytes())
    }
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool {
        self.state.clipboard.write(self.el, TypeHint::Image { extension_hint: Some("png") }, png)
    }
    fn os_version(&self) -> String {
        let mut info = std::mem::MaybeUninit::<libc::utsname>::uninit();
        // SAFETY: uname initializes the complete structure on success.
        if unsafe { libc::uname(info.as_mut_ptr()) } != 0 {
            return String::new();
        }
        // SAFETY: uname succeeded and release is a terminated kernel release string.
        let release = unsafe { std::ffi::CStr::from_ptr((*info.as_ptr()).release.as_ptr()) };
        release.to_string_lossy().split('-').next().unwrap_or_default().to_owned()
    }

    fn open_url(&mut self, url: &str) -> bool {
        atspi::open_url(&self.state.parent, url, Duration::ZERO, opener_failed)
    }
    fn open_path(&mut self, path: &Path) -> bool {
        atspi::open_path(&self.state.parent, path, Duration::ZERO, opener_failed)
    }
    fn reveal_path(&mut self, path: &Path) -> bool {
        atspi::reveal(path, Duration::ZERO, opener_failed)
    }
    fn announce(&mut self, text: &str, urgent: bool) {
        atspi::announce(text, urgent);
    }
    fn quit(&mut self) {
        if self.state.leaving.is_none() {
            self.state.leaving = settled_x11_window(&*self.state.window).and_then(|window| self.state.clipboard.hand_over(self.el, window));
            if self.state.leaving.is_none() {
                self.el.exit();
            }
        }
    }
}

impl Cx<'_> {
    fn emit(&mut self, app: &mut impl Application, event: Event) {
        let setting = match event {
            Event::ThemeChanged { dark } => Some((0, dark)),
            Event::Contrast(v) => Some((1, v)),
            Event::ReducedMotion(v) => Some((2, v)),
            _ => None,
        };
        if let Some((index, value)) = setting {
            if self.state.appearance[index].replace(value) == Some(value) {
                return;
            }
        }
        let redraw = matches!(event, Event::Resized { .. } | Event::ScaleChanged(_) | Event::Focus(_) | Event::ThemeChanged { .. } | Event::Contrast(_) | Event::DeviceLost | Event::Visible(true) | Event::A11yFocus(_) | Event::A11yInvoke(_) | Event::A11ySetValue { .. });
        let redraw = redraw || matches!(event, Event::A11yReveal(_));
        syntra_gfx::diagnostics::input(&event, 0);
        app.event(event, self);
        if redraw {
            self.request_frame();
        }
    }
    fn sync_visible(&mut self, app: &mut impl Application) {
        let shown = self.state.visible && self.state.drawable();
        if std::mem::replace(&mut self.state.shown, shown) != shown {
            self.emit(app, Event::Visible(shown));
        }
    }
    fn lose_capture(&mut self, app: &mut impl Application) {
        self.state.button = None;
        self.state.pressed = 0;
        if std::mem::take(&mut self.state.capture) {
            self.emit(app, Event::CaptureLost);
        }
    }
    fn frame(&mut self, app: &mut impl Application) -> Result<(), LinuxError> {
        let state = &mut *self.state;
        if !state.drawable() {
            return Ok(());
        }
        if state.visible && state.window.is_minimized() == Some(true) {
            state.minimized = true;
            self.sync_visible(app);
            return Ok(());
        }
        let w = &*state.window;
        let size = w.surface_size();
        let info = FrameInfo { width: size.width as f32, height: size.height as f32, scale: w.scale_factor() as f32, now: Instant::now(), maximized: w.is_maximized(), focused: state.focused };
        if syntra_gfx::diagnostics::active() {
            let hz = w.current_monitor().and_then(|m| m.current_video_mode()).and_then(|v| v.refresh_rate_millihertz()).map_or(0., |r| f64::from(r.get()) / 1000.);
            syntra_gfx::diagnostics::frame(info.scale, hz, "opengl");
        }
        let effects = state.effects.allowed(state.appearance[1] == Some(true));
        state.gfx.supports_transparency = effects.alpha;
        state.gfx.supports_blur = effects.blur;
        state.gfx.request_blur = false;
        let prep = syntra_gfx::diagnostics::span("prepare");
        let outcome = crate::prepare_frame(app, &mut state.gfx, info);
        drop(prep);
        let transparent = state.gfx.supports_transparency && state.gfx.dl.clear.0 >> 24 != 255;
        if transparent != state.transparent {
            w.set_transparent(transparent);
            state.transparent = transparent;
        }
        let blur = transparent && effects.blur && state.gfx.request_blur;
        if blur != state.blurred {
            set_blur(w, blur);
            state.blurred = blur;
        }
        let renderer = state.renderer.as_mut().ok_or(LinuxError::DeviceLost)?;
        let result = renderer.draw(&mut state.gfx, size.width, size.height).and_then(|_| {
            if state.visible {
                w.pre_present_notify();
                renderer.present().map(|()| syntra_gfx::diagnostics::submit())
            } else {
                Ok(())
            }
        });
        if matches!(result, Err(LinuxError::DeviceLost)) && !state.recovering {
            syntra_gfx::diagnostics::warn("device_lost");
            state.recovering = true;
            state.renderer = None;
            state.gfx.device_lost();
            state.renderer = Some(Renderer::window(w, state.alpha)?);
            self.emit(app, Event::DeviceLost);
            return Ok(());
        }
        result?;
        state.recovering = false;
        if atspi::listening() {
            let origin = w.outer_position().map_or((0, 0), |p| (p.x + w.surface_position().x, p.y + w.surface_position().y));
            atspi::publish(app.accessibility(), origin, state.focused);
        }
        state.update_ime(outcome.ime);
        state.next = outcome.next.and_then(|delay| info.now.checked_add(delay));
        Ok(())
    }
    fn button(&mut self, app: &mut impl Application, button: MouseButton, pressed: bool) {
        let (x, y) = self.state.pointer;
        let mods = self.state.mods;
        if pressed {
            let scale = self.state.window.scale_factor() as f32;
            let clicks = self.state.clicks.press(button, Instant::now(), x, y, scale);
            if button == MouseButton::Right && !self.state.capture && app.hit_area(x, y) == HitArea::Caption {
                self.state.window.show_window_menu(PhysicalPosition::new(x as i32, y as i32).into());
                return;
            }
            if button == MouseButton::Left && !self.state.capture {
                if let Some(edge) = self.state.resize_edge(x, y) {
                    if self.state.window.drag_resize_window(edge).is_ok() {
                        return;
                    }
                }
                let area = app.hit_area(x, y);
                match area {
                    HitArea::Caption => {
                        if clicks == 2 {
                            self.toggle_maximize();
                        } else {
                            let _ = self.state.window.drag_window();
                        }
                        return;
                    }
                    HitArea::Client => {}
                    _ => {
                        self.state.button = Some(area);
                        return;
                    }
                }
            }
            self.state.pressed |= 1 << (button as u8);
            self.capture_pointer(true);
            self.emit(app, Event::MouseDown { x, y, button, clicks, mods });
        } else {
            if button == MouseButton::Left {
                if let Some(area) = self.state.button.take() {
                    if area == app.hit_area(x, y) {
                        match area {
                            HitArea::Minimize => self.minimize(),
                            HitArea::Maximize => self.toggle_maximize(),
                            HitArea::Close => self.emit(app, Event::CloseRequested),
                            _ => {}
                        }
                    }
                    return;
                }
            }
            let mask = 1 << (button as u8);
            if self.state.pressed & mask == 0 {
                return;
            }
            self.state.pressed &= !mask;
            self.emit(app, Event::MouseUp { x, y, button, mods });
            if self.state.pressed == 0 {
                if button == MouseButton::Middle {
                    self.capture_pointer(false);
                } else {
                    self.lose_capture(app);
                }
                if self.state.outside {
                    self.emit(app, Event::MouseLeave);
                }
            }
        }
    }

    fn event(&mut self, app: &mut impl Application, event: WindowEvent) -> Result<(), LinuxError> {
        let mods = self.state.mods;
        let returned = match event {
            WindowEvent::RedrawRequested => self.state.frame_arrived(),
            WindowEvent::KeyboardInput { is_synthetic: false, .. } | WindowEvent::PointerMoved { .. } | WindowEvent::PointerButton { .. } => true,
            _ => false,
        };
        if returned && std::mem::take(&mut self.state.minimized) {
            self.sync_visible(app);
        }
        match event {
            WindowEvent::RedrawRequested => self.frame(app)?,
            WindowEvent::SurfaceResized(size) => {
                self.state.minimized = size.width == 0 || size.height == 0;
                self.state.frame_placement();
                self.sync_visible(app);
                self.emit(app, Event::Resized { width: size.width, height: size.height });
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.emit(app, Event::ScaleChanged(scale_factor as f32)),
            WindowEvent::Moved(_) => self.state.frame_placement(),
            WindowEvent::CloseRequested => self.emit(app, Event::CloseRequested),
            WindowEvent::Destroyed => self.quit(),
            WindowEvent::Occluded(hidden) => {
                self.state.occluded = hidden;
                if hidden {
                    self.lose_capture(app);
                } else {
                    self.state.minimized = false;
                }
                self.sync_visible(app);
                self.request_frame();
            }
            WindowEvent::Focused(focus) => {
                if self.state.alpha {
                    self.state.effects = self.el.display_handle().map(Effects::detect).unwrap_or_default();
                }
                self.state.focused = focus;
                self.state.mods = Mods::NONE;
                self.state.meta = false;
                self.state.clicks.reset();
                if focus {
                    self.state.minimized = false;
                    self.sync_visible(app);
                    if std::mem::take(&mut self.state.attention) {
                        self.state.window.request_user_attention(None);
                    }
                } else {
                    self.lose_capture(app);
                    self.state.watch_visibility();
                    self.emit(app, Event::Preedit(Preedit::default()));
                }
                self.emit(app, Event::Focus(focus));
            }
            WindowEvent::ThemeChanged(theme) => self.emit(app, Event::ThemeChanged { dark: theme == Theme::Dark }),
            WindowEvent::ModifiersChanged(m) => {
                self.state.mods = input::mods(m.state());
                self.state.meta = m.state().meta_key();
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let key = input::key(event.physical_key, input::layout_key(event.location, &event.logical_key, &event.key_without_modifiers));
                {
                    self.emit(app, Event::Key { key, mods, pressed, repeat: event.repeat });
                    if pressed && !self.state.meta && mods.ctrl == mods.alt {
                        if let Some(t) = event.text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                            self.emit(app, Event::Text(t.to_string()));
                        }
                    }
                }
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                let cursor = cursor.map(|(i, _)| i).filter(|&i| text.is_char_boundary(i));
                if self.state.composition.preedit(text.is_empty(), Instant::now()) {
                    self.emit(app, Event::CompositionStart);
                }
                self.emit(app, Event::Preedit(Preedit { text, cursor }));
            }
            WindowEvent::Ime(Ime::Enabled) if self.state.ime.is_some() => self.state.composition.enabled(Instant::now()),
            WindowEvent::Ime(Ime::Disabled) => {
                self.state.composition.disabled();
                self.emit(app, Event::Preedit(Preedit::default()));
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                let origin = self.state.composition.commit(Instant::now());
                if origin == input::Origin::New {
                    self.emit(app, Event::CompositionStart);
                }
                self.emit(app, Event::Preedit(Preedit::default()));
                if origin != input::Origin::Unknown {
                    self.emit(app, Event::Commit(text));
                }
            }
            WindowEvent::PointerMoved { position, primary: true, .. } | WindowEvent::PointerEntered { position, .. } => {
                let (x, y) = (position.x as f32, position.y as f32);
                self.state.outside = false;
                self.state.pointer = (x, y);
                let edge = self.state.resize_edge(x, y);
                if self.state.edge != edge {
                    self.state.edge = edge;
                    self.state.apply_cursor();
                }
                self.emit(app, Event::MouseMove { x, y, mods });
            }
            WindowEvent::PointerLeft { .. } => {
                self.state.outside = true;
                if !self.state.capture {
                    self.emit(app, Event::MouseLeave);
                }
            }
            WindowEvent::PointerButton { position, state, button, .. } => {
                if let Some(button) = button.mouse_button().and_then(input::mouse_button) {
                    self.state.pointer = (position.x as f32, position.y as f32);
                    self.button(app, button, state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = self.state.pointer;
                let (dx, dy, precise) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => (-dx, dy, dx.fract() != 0. || dy.fract() != 0.),
                    MouseScrollDelta::PixelDelta(p) => {
                        let notch = 40. * self.state.window.scale_factor() as f32;
                        (-p.x as f32 / notch, p.y as f32 / notch, true)
                    }
                    _ => return Ok(()),
                };
                self.emit(app, Event::Wheel { x, y, dx, dy, precise, mods });
            }
            WindowEvent::DragEntered { id, position, .. } => {
                self.state.drag = position.map_or(self.state.pointer, |p| (p.x as f32, p.y as f32));
                if Clipboard::accepts(self.el, id) {
                    self.drag(app, DropPhase::Over);
                }
            }
            WindowEvent::DragPosition { id, position, .. } => {
                self.state.drag = (position.x as f32, position.y as f32);
                if Clipboard::accepts(self.el, id) {
                    self.drag(app, DropPhase::Over);
                }
            }
            WindowEvent::DragLeft { .. } => self.drag(app, DropPhase::Leave),
            WindowEvent::DragDropped { id, .. } => {
                if !self.state.clipboard.dropped(self.el, id, self.state.drag) {
                    self.drag(app, DropPhase::Leave);
                }
            }
            WindowEvent::DataTransferReceived { serial, value, .. } => {
                if self.state.requests.receive(serial, &value) {
                    return Ok(());
                }
                for e in self.state.clipboard.received(serial, &*value).into_iter().flatten() {
                    self.emit(app, e);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn drag(&mut self, app: &mut impl Application, phase: DropPhase) {
        let (x, y) = self.state.drag;
        self.emit(app, Event::Files { x, y, phase, paths: Vec::new() });
    }
}

struct Runner<A> {
    app: A,
    opts: WindowOptions,
    state: Option<State>,
    error: Option<LinuxError>,
    events: crossbeam_channel::Receiver<Event>,
    sender: crossbeam_channel::Sender<Event>,
    waker: Arc<Proxy>,
}
fn opener_failed() {
    syntra_gfx::diagnostics::warn("desktop.open_failed");
}
fn window_error(e: impl std::fmt::Display) -> LinuxError {
    LinuxError::Window(e.to_string())
}
impl<A: Application> ApplicationHandler for Runner<A> {
    fn can_create_surfaces(&mut self, el: &dyn ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match State::new(el, &self.opts, self.sender.clone()) {
            Ok(mut state) => {
                state.frame_placement();
                let mut cx = Cx { state: &mut state, el };
                self.app.start(self.waker.clone(), &mut cx);
                let dark = el.system_theme() == Some(Theme::Dark);
                cx.emit(&mut self.app, Event::ThemeChanged { dark });
                cx.emit(&mut self.app, Event::Contrast(false));
                cx.emit(&mut self.app, Event::ReducedMotion(false));
                cx.emit(&mut self.app, Event::Visible(self.opts.visible));
                if !self.opts.visible && !el.exiting() {
                    if let Err(e) = cx.frame(&mut self.app) {
                        self.error = Some(e);
                        el.exit();
                    }
                }
                self.state = Some(state);
                if !self.events.is_empty() || self.waker.1.load(Ordering::Acquire) || self.waker.2.load(Ordering::Acquire) {
                    self.proxy_wake_up(el);
                }
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }
    fn proxy_wake_up(&mut self, el: &dyn ActiveEventLoop) {
        let Some(state) = &mut self.state else {
            return;
        };
        if state.leaving.is_some() {
            return;
        }
        let mut cx = Cx { state, el };
        for event in cx.state.requests.answers() {
            cx.emit(&mut self.app, event);
        }
        for event in self.events.try_iter().take(128) {
            if matches!(event, Event::Wake) {
                cx.request_frame();
            } else {
                cx.emit(&mut self.app, event);
            }
        }
        if self.waker.2.swap(false, Ordering::AcqRel) {
            cx.emit(&mut self.app, Event::SessionEnding);
        }
        if self.waker.1.swap(false, Ordering::AcqRel) {
            cx.emit(&mut self.app, Event::Wake);
        }
    }
    fn window_event(&mut self, el: &dyn ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(state) = self.state.as_mut().filter(|s| s.window.id() == id && s.leaving.is_none()) {
            let mut cx = Cx { state, el };
            if let Err(e) = cx.event(&mut self.app, event) {
                self.error = Some(e);
                el.exit();
            }
        }
    }
    fn about_to_wait(&mut self, el: &dyn ActiveEventLoop) {
        let Some(state) = &mut self.state else {
            return;
        };
        if let Some(handoff) = &state.leaving {
            match handoff.wait() {
                Some(until) => el.set_control_flow(ControlFlow::WaitUntil(until)),
                None => el.exit(),
            }
            return;
        }
        if let Some(activation) = &mut state.activation {
            activation.dispatch();
        }
        state.check_visibility();
        Cx { state: &mut *state, el }.sync_visible(&mut self.app);
        let now = Instant::now();
        if state.requests.deadline().is_some_and(|t| t <= now) {
            state.requests.finish();
        }
        for event in state.clipboard.expired(now) {
            Cx { state, el }.emit(&mut self.app, event);
        }
        if state.drawable() && state.next.is_some_and(|t| t <= now) {
            state.next = None;
            Cx { state, el }.emit(&mut self.app, Event::Timer);
            state.redraw();
        }
        let waits = [state.requests.deadline(), state.clipboard.deadline(), state.probe.as_ref().map(|probe| probe.due)];
        let next = state.next.filter(|_| state.drawable()).into_iter().chain(waits.into_iter().flatten()).min();
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

fn event_loop() -> Result<EventLoop, LinuxError> {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let replaceable = (set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")) && set("DISPLAY");
    let mut builder = EventLoop::builder();
    builder.build().or_else(|error| {
        if !replaceable {
            return Err(window_error(error));
        }
        eprintln!("Syntra: Wayland is unavailable, using X11: {error}");
        syntra_gfx::diagnostics::warn("window.wayland_unavailable");
        builder.with_x11().build().map_err(window_error)
    })
}

pub fn run<A: Application>(app: A, options: WindowOptions) -> Result<(), LinuxError> {
    let mut event_loop = event_loop()?;
    let waker = Arc::new(Proxy(event_loop.create_proxy(), AtomicBool::new(false), AtomicBool::new(false)));
    let (send, events) = crossbeam_channel::bounded(128);
    let sender = send.clone();
    let proxy = waker.clone();
    let ending = waker.clone();
    let watched = crate::signals::on_terminate(move || {
        ending.2.store(true, Ordering::Release);
        ending.0.wake_up();
    });
    if let Err(error) = watched {
        eprintln!("Syntra: cannot watch for the end of the session: {error}");
    }
    let _desktop = atspi::start(move |event| {
        if send.try_send(event).is_ok() {
            proxy.0.wake_up();
        }
    });
    let mut runner = Runner { app, opts: options, state: None, error: None, events, sender, waker };
    let result = event_loop.run_on_demand_ext().ok_or_else(|| window_error("Linux event loop unavailable"))?.run_app_on_demand(&mut runner);
    if runner.state.is_some() {
        runner.app.stop();
    }
    if let Some(e) = runner.error {
        return Err(e);
    }
    result.map_err(window_error)
}

#[cfg(test)]
mod tests;
