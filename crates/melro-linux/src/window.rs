use crate::{
    atspi,
    clipboard::Clipboard,
    gl::{Renderer, ATLAS},
    input, LinuxError, LinuxText,
};
use melro_gfx::input::{CursorIcon, Event, MouseButton, Mods, DropPhase, HitArea, Preedit};
use melro_gfx::shell::{Application, FrameInfo, Placement, Waker, WindowCx, WindowOptions};
use melro_gfx::text::Gfx;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::Path;
#[cfg(not(melro_async_shell))]
use std::path::PathBuf;
#[cfg(not(melro_async_shell))]
use melro_gfx::shell::ClipboardImage;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::data_transfer::TypeHint;
use winit::dpi::{LogicalSize, PhysicalSize, PhysicalPosition};
use winit::event::{WindowEvent, ElementState, Ime, MouseScrollDelta};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId, ImeEnableRequest, ImeRequest, ImeCapabilities, ImeRequestData, Theme, ResizeDirection};

struct Proxy(EventLoopProxy, AtomicBool);
impl Waker for Proxy {
    fn wake(&self) {
        if !self.1.swap(true, Ordering::AcqRel) {
            self.0.wake_up();
        }
    }
}

struct State {
    renderer: Option<Renderer>,
    window: Box<dyn Window>,
    gfx: Gfx<LinuxText>,
    clipboard: Clipboard,
    parent: String,
    #[cfg(not(melro_async_shell))]
    wayland: bool,
    #[cfg(melro_async_shell)]
    requests: crate::clipboard::Requests,
    next: Option<Instant>,
    visible: bool,
    occluded: bool,
    minimized: bool,
    focused: bool,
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
    ime: Option<melro_gfx::render::Rect>,
    recovering: bool,
    appearance: [Option<bool>; 3],
    meta: bool,
}
impl State {
    fn new(el: &dyn ActiveEventLoop, opts: &WindowOptions, #[cfg(melro_async_shell)] sender: crossbeam_channel::Sender<Event>) -> Result<Self, LinuxError> {
        let mut attrs = WindowAttributes::default().with_title(&opts.title).with_visible(opts.visible).with_decorations(false).with_min_surface_size(LogicalSize::new(opts.min_width.max(1.), opts.min_height.max(1.)));
        attrs = match opts.placement {
            Some(p) => attrs.with_surface_size(PhysicalSize::new(p.width.max(1), p.height.max(1))).with_position(PhysicalPosition::new(p.x, p.y)).with_maximized(p.maximized),
            None => attrs.with_surface_size(LogicalSize::new(opts.width.max(1.), opts.height.max(1.))),
        };
        let window = el.create_window(attrs).map_err(window_error)?;
        let (parent, _wayland) = match window.window_handle().map_err(window_error)?.as_raw() {
            RawWindowHandle::Xlib(h) => (format!("x11:{:x}", h.window), false),
            RawWindowHandle::Xcb(h) => (format!("x11:{:x}", h.window.get()), false),
            _ => (String::new(), true),
        };
        let renderer = Some(Renderer::window(&*window)?);
        let gfx = Gfx::new(LinuxText::new()?, ATLAS);
        let focused = window.has_focus();
        let size = window.surface_size();
        let placement = opts.placement.unwrap_or(Placement { x: 0, y: 0, width: size.width, height: size.height, maximized: false });
        Ok(Self {
            renderer,
            window,
            gfx,
            clipboard: Clipboard::default(),
            parent,
            #[cfg(not(melro_async_shell))]
            wayland: _wayland,
            #[cfg(melro_async_shell)]
            requests: crate::clipboard::Requests::new(el, sender),
            next: None,
            visible: opts.visible,
            occluded: false,
            minimized: false,
            focused,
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
            ime: None,
            recovering: false,
            appearance: [None; 3],
            meta: false,
        })
    }

    fn drawable(&self) -> bool {
        let size = self.window.surface_size();
        !self.occluded && !self.minimized && size.width != 0 && size.height != 0
    }

    fn redraw(&self) {
        if self.drawable() {
            self.window.request_redraw();
        }
    }
    fn frame_placement(&mut self) {
        self.placement.maximized = self.window.is_maximized();
        if self.placement.maximized || self.minimized {
            return;
        }
        let size = self.window.surface_size();
        if size.width != 0 && size.height != 0 {
            self.placement.width = size.width;
            self.placement.height = size.height;
        }
        if let Ok(p) = self.window.outer_position() {
            self.placement.x = p.x;
            self.placement.y = p.y;
        }
    }
    fn update_ime(&mut self, rect: Option<melro_gfx::render::Rect>) {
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
    fn minimize(&mut self) {
        self.state.window.set_minimized(true);
        self.state.minimized = true;
    }
    fn toggle_maximize(&mut self) {
        let w = &self.state.window;
        w.set_maximized(!w.is_maximized());
    }
    fn placement(&self) -> Option<Placement> {
        Some(self.state.placement)
    }
    fn drag_threshold(&self) -> f32 {
        4. * self.state.window.scale_factor() as f32
    }
    #[cfg(not(melro_async_shell))]
    fn clipboard_text(&mut self) -> Option<String> {
        String::from_utf8(self.state.clipboard.read(self.state.wayland, TypeHint::Plaintext)?).ok()
    }
    #[cfg(not(melro_async_shell))]
    fn clipboard_image(&mut self) -> Option<ClipboardImage> {
        let png = self.state.clipboard.read(self.state.wayland, TypeHint::Image { extension_hint: Some("png") })?;
        Some(ClipboardImage { png })
    }
    #[cfg(melro_async_shell)]
    fn request_clipboard(&mut self, token: u64) {
        self.state.requests.request(token, self.el, &self.state.clipboard);
    }
    #[cfg(melro_async_shell)]
    fn pick_files(&mut self, token: u64, title: &str, folders: bool) {
        self.state.requests.pick(token, &self.state.parent, title, folders, None);
    }
    #[cfg(melro_async_shell)]
    fn pick_save(&mut self, token: u64, title: &str, name: &str) {
        self.state.requests.pick(token, &self.state.parent, title, false, Some(name));
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool {
        self.state.clipboard.write(self.el, TypeHint::Plaintext, text.as_bytes())
    }
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool {
        self.state.clipboard.write(self.el, TypeHint::Image { extension_hint: Some("png") }, png)
    }
    fn open_url(&mut self, url: &str) -> bool {
        atspi::open_url(&self.state.parent, url)
    }
    fn open_path(&mut self, path: &Path) -> bool {
        atspi::open_path(&self.state.parent, path)
    }
    fn reveal_path(&mut self, path: &Path) -> bool {
        atspi::reveal(path)
    }
    #[cfg(not(melro_async_shell))]
    fn pick_files(&mut self, title: &str, folders: bool) -> Vec<PathBuf> {
        atspi::pick(&self.state.parent, title, folders, None).unwrap_or_default()
    }
    #[cfg(not(melro_async_shell))]
    fn pick_save(&mut self, title: &str, name: &str) -> Option<PathBuf> {
        atspi::pick(&self.state.parent, title, false, Some(name))?.into_iter().next()
    }
    fn announce(&mut self, text: &str, urgent: bool) {
        atspi::announce(text, urgent);
    }
    fn quit(&mut self) {
        self.el.exit();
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
        #[cfg(melro_async_shell)]
        let redraw = redraw || matches!(event, Event::A11yReveal(_));
        app.event(event, self);
        if redraw {
            self.request_frame();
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
            return Ok(());
        }
        let w = &*state.window;
        let size = w.surface_size();
        let info = FrameInfo { width: size.width as f32, height: size.height as f32, scale: w.scale_factor() as f32, now: Instant::now(), maximized: w.is_maximized(), focused: state.focused };
        let outcome = crate::prepare_frame(app, &mut state.gfx, info);
        let renderer = state.renderer.as_mut().ok_or(LinuxError::DeviceLost)?;
        let result = renderer.draw(&mut state.gfx, size.width, size.height).and_then(|_| {
            if state.visible {
                w.pre_present_notify();
                renderer.present()
            } else {
                Ok(())
            }
        });
        if matches!(result, Err(LinuxError::DeviceLost)) && !state.recovering {
            state.recovering = true;
            state.renderer = None;
            state.gfx.device_lost();
            state.renderer = Some(Renderer::window(w)?);
            self.emit(app, Event::DeviceLost);
            return Ok(());
        }
        result?;
        state.recovering = false;
        if atspi::listening() {
            let origin = w.outer_position().map_or((0, 0), |p| (p.x + w.surface_position().x, p.y + w.surface_position().y));
            atspi::publish(app.accessibility(), origin);
        }
        state.update_ime(outcome.ime);
        state.next = outcome.next.and_then(|delay| Instant::now().checked_add(delay));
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
            if button == MouseButton::Middle {
                self.state.clipboard.primary(self.el);
            }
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
                self.lose_capture(app);
                if self.state.outside {
                    self.emit(app, Event::MouseLeave);
                }
            }
        }
    }

    fn event(&mut self, app: &mut impl Application, event: WindowEvent) -> Result<(), LinuxError> {
        let mods = self.state.mods;
        match event {
            WindowEvent::RedrawRequested => self.frame(app)?,
            WindowEvent::SurfaceResized(size) => {
                self.state.minimized = size.width == 0 || size.height == 0;
                self.state.frame_placement();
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
                self.emit(app, Event::Visible(self.state.visible && self.state.drawable()));
            }
            WindowEvent::Focused(focus) => {
                self.state.focused = focus;
                self.state.mods = Mods::NONE;
                self.state.meta = false;
                self.state.clicks.reset();
                if focus {
                    self.state.minimized = false;
                } else {
                    self.lose_capture(app);
                    self.state.clipboard.cancel();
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
                #[cfg(not(melro_async_shell))]
                if self.state.clipboard.key(self.el, key, mods, pressed) {
                    return Ok(());
                }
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
                self.emit(app, Event::Preedit(Preedit { text, cursor }));
            }
            WindowEvent::Ime(Ime::Disabled) => self.emit(app, Event::Preedit(Preedit::default())),
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.emit(app, Event::Preedit(Preedit::default()));
                self.emit(app, Event::Text(text));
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
                #[cfg(melro_async_shell)]
                if self.state.requests.receive(serial, &value) {
                    return Ok(());
                }
                for e in self.state.clipboard.received(serial, &*value).into_iter().flatten() {
                    self.emit(app, e);
                }
                #[cfg(not(melro_async_shell))]
                self.state.clipboard.finish_read();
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
    #[cfg(melro_async_shell)]
    sender: crossbeam_channel::Sender<Event>,
    waker: Arc<Proxy>,
}
fn window_error(e: impl std::fmt::Display) -> LinuxError {
    LinuxError::Window(e.to_string())
}
impl<A: Application> ApplicationHandler for Runner<A> {
    fn can_create_surfaces(&mut self, el: &dyn ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match State::new(
            el,
            &self.opts,
            #[cfg(melro_async_shell)]
            self.sender.clone(),
        ) {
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
                if !self.events.is_empty() || self.waker.1.load(Ordering::Acquire) {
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
        let mut cx = Cx { state, el };
        for event in self.events.try_iter().take(128) {
            if matches!(event, Event::Wake) {
                cx.request_frame();
            } else {
                cx.emit(&mut self.app, event);
            }
        }
        if self.waker.1.swap(false, Ordering::AcqRel) {
            cx.emit(&mut self.app, Event::Wake);
        }
    }
    fn window_event(&mut self, el: &dyn ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(state) = &mut self.state {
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
        let now = Instant::now();
        #[cfg(melro_async_shell)]
        if state.requests.deadline().is_some_and(|t| t <= now) {
            state.requests.finish();
        }
        #[cfg(not(melro_async_shell))]
        if state.clipboard.deadline().is_some_and(|t| t <= now) {
            state.clipboard.cancel();
        }
        if state.drawable() && state.next.is_some_and(|t| t <= now) {
            state.next = None;
            Cx { state, el }.emit(&mut self.app, Event::Timer);
            state.redraw();
        }
        #[cfg(melro_async_shell)]
        let deadline = state.requests.deadline();
        #[cfg(not(melro_async_shell))]
        let deadline = state.clipboard.deadline();
        let next = state.next.filter(|_| state.drawable()).into_iter().chain(deadline).min();
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn run<A: Application>(app: A, options: WindowOptions) -> Result<(), LinuxError> {
    let mut event_loop = EventLoop::new().map_err(window_error)?;
    let waker = Arc::new(Proxy(event_loop.create_proxy(), AtomicBool::new(false)));
    let (send, events) = crossbeam_channel::bounded(128);
    #[cfg(melro_async_shell)]
    let sender = send.clone();
    let proxy = waker.clone();
    let _desktop = atspi::start(move |event| {
        if send.try_send(event).is_ok() {
            proxy.0.wake_up();
        }
    });
    let mut runner = Runner {
        app,
        opts: options,
        state: None,
        error: None,
        events,
        #[cfg(melro_async_shell)]
        sender,
        waker,
    };
    let result = event_loop.run_on_demand_ext().ok_or_else(|| window_error("Linux event loop unavailable"))?.run_app_on_demand(&mut runner);
    if runner.state.is_some() {
        runner.app.stop();
    }
    if let Some(e) = runner.error {
        return Err(e);
    }
    result.map_err(window_error)
}
