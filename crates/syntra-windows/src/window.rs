mod messages;
pub(crate) mod tray;
mod blur;
mod jobs;
pub(crate) use jobs::Pick;
use std::rc::Rc;
use crate::{
    context::{cursor, wide, Context},
    D3dDevice, D3dRenderer, DWriteText, WindowsError, ATLAS,
};
use syntra_gfx::{shell::*, input::*, text::Gfx};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{sync_channel, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{Ole::*, LibraryLoader::*, Threading::*},
    UI::{WindowsAndMessaging::*, HiDpi::*, Input::KeyboardAndMouse::*},
};
use windows::core::{Owned, PCWSTR, Result, BOOL};

struct Wake(Owned<HANDLE>);
// SAFETY: Event handles are process-wide and Arc keeps the handle alive during SetEvent.
unsafe impl Send for Wake {}
// SAFETY: SetEvent is thread safe and the owned handle is never mutated.
unsafe impl Sync for Wake {}
impl Wake {
    fn new() -> Result<Arc<Self>> {
        // SAFETY: Each successful creation transfers a new auto-reset event to Owned.
        unsafe { Ok(Arc::new(Self(Owned::new(CreateEventW(None, false, false, None)?)))) }
    }
}
impl Waker for Wake {
    fn wake(&self) {
        // SAFETY: The owned event remains live for this shared call.
        unsafe {
            let _ = SetEvent(*self.0);
        }
    }
}

pub struct Shared {
    jobs: jobs::Jobs,
    preferences: Cell<Option<Preferences>>,
    pub hwnd: HWND,
    pub dirty: Cell<bool>,
    pub quit: Cell<bool>,
    pub cursor: Cell<CursorIcon>,
    modal: Cell<u32>,
    queue: RefCell<VecDeque<Event>>,
    overflow: Cell<bool>,
    visible: Cell<Option<bool>>,
    pub(crate) minimum: (f32, f32),
    pub(crate) start_maximized: Cell<bool>,
    pub(crate) hide_requested: Cell<bool>,
    surrogate: Cell<Option<u16>>,
    caption_press: Cell<Option<HitArea>>,
    double_press: Cell<Option<(u32, f32, f32)>>,
    navigation: Cell<Option<(MouseButton, bool, u32)>>,
    releasing_middle: Cell<bool>,
    pub access: RefCell<Option<Rc<crate::uia::Access>>>,
    ime: Cell<Option<syntra_gfx::render::Rect>>,
}
#[derive(Clone, Copy, PartialEq)]
struct Preferences {
    dark: bool,
    contrast: bool,
    reduced_motion: bool,
    system_effects: bool,
    wheel: WheelStep,
}
impl Preferences {
    fn read() -> Self {
        use windows::Win32::System::Registry::*;
        use windows::Win32::UI::Accessibility::{HIGHCONTRASTW, HCF_HIGHCONTRASTON};
        use windows::core::w;
        let mut light = 1u32;
        let mut bytes = size_of::<u32>() as u32;
        let mut animation = BOOL(1);
        let mut contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        // SAFETY: Each settings query writes to a local buffer matching the requested type and size.
        unsafe {
            let dark = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&mut light as *mut u32).cast()), Some(&mut bytes)).is_ok() && light == 0;
            let reduced_motion = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut animation as *mut BOOL).cast()), Default::default()).is_ok() && !animation.as_bool();
            let contrast = SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, Some((&mut contrast as *mut HIGHCONTRASTW).cast()), Default::default()).is_ok() && contrast.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0;
            let mut transparency = 1u32;
            let _ = RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("EnableTransparency"), RRF_RT_REG_DWORD, None, Some((&mut transparency as *mut u32).cast()), Some(&mut bytes));
            let wheel_step = |query, default: f32, page: f32| {
                let mut amount = 0u32;
                match SystemParametersInfoW(query, 0, Some((&mut amount as *mut u32).cast()), Default::default()) {
                    Ok(()) if amount == u32::MAX => page,
                    Ok(()) => amount.min(100) as f32,
                    Err(_) => default,
                }
            };
            let WheelStep { lines, chars } = WheelStep::default();
            let wheel = WheelStep { lines: wheel_step(SPI_GETWHEELSCROLLLINES, lines, WheelStep::PAGE), chars: wheel_step(SPI_GETWHEELSCROLLCHARS, chars, chars) };
            Self { dark, contrast, reduced_motion, system_effects: transparency != 0, wheel }
        }
    }

    fn events(self) -> [Event; 4] {
        [Event::ThemeChanged { dark: self.dark }, Event::Contrast(self.contrast), Event::ReducedMotion(self.reduced_motion), Event::WheelStep(self.wheel)]
    }
}

fn composition(gfx: &mut Gfx<DWriteText>, prefs: Option<Preferences>, alpha: bool, blur: bool, regional: bool) {
    gfx.contrast_mode = prefs.is_some_and(|p| p.contrast);
    gfx.system_effects_disabled = prefs.is_some_and(|p| !p.system_effects);
    gfx.supports_transparency = alpha && !gfx.contrast_mode;
    let effects = gfx.supports_transparency && !gfx.system_effects_disabled;
    gfx.supports_blur = effects && blur;
    gfx.supports_regional_blur = effects && regional;
}

impl Shared {
    pub(crate) fn native_pointer_active(&self) -> bool {
        self.modal.get() != 0 || self.caption_press.get().is_some()
    }

    fn settings(&self) -> [Event; 4] {
        let p = Preferences::read();
        let old = self.preferences.replace(Some(p));
        if old.is_none_or(|o| o.dark != p.dark) {
            let dark = BOOL::from(p.dark);
            // SAFETY: DWM reads exactly one BOOL for the live window.
            unsafe {
                let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, size_of::<BOOL>() as u32);
            }
        }
        if let Some(old) = old {
            if old.system_effects != p.system_effects {
                self.dirty.set(true);
            }
            for (event, prev) in p.events().into_iter().zip(old.events()) {
                if event != prev {
                    self.send(event);
                }
            }
        }
        p.events()
    }

    pub(crate) fn send(&self, event: Event) {
        if let Event::Visible(visible) = event {
            if self.visible.replace(Some(visible)) == Some(visible) {
                return;
            }
        }
        let mut q = self.queue.borrow_mut();
        if matches!((&event, q.back()), (Event::MouseMove { .. }, Some(Event::MouseMove { .. })) | (Event::Resized { .. }, Some(Event::Resized { .. })) | (Event::Files { phase: DropPhase::Over, .. }, Some(Event::Files { phase: DropPhase::Over, .. }))) {
            q.pop_back();
        }
        if q.len() >= 4096 {
            self.overflow.set(true);
        } else {
            q.push_back(event);
        }
    }
}
struct Host<A> {
    state: Rc<Shared>,
    app: RefCell<A>,
    waker: Arc<Wake>,
    frames: RefCell<Option<Frames<A>>>,
    failure: Cell<Option<WindowsError>>,
    ending: Cell<bool>,
}

fn frame_thickness(dpi: u32) -> i32 {
    // SAFETY: The DPI comes from the window and both indices are system metrics.
    unsafe { GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) }
}

fn lparam_point(lp: LPARAM) -> POINT {
    POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 }
}

unsafe extern "system" fn procedure<A: Application>(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host<A>;
    let Some(host) = ptr.as_ref() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    let s = &host.state;
    match msg {
        WM_SHOWWINDOW => syntra_gfx::diagnostics::event(if wp.0 == 0 { "window.hide" } else { "window.show" }, hwnd.0 as u64),
        WM_WINDOWPOSCHANGED if lp.0 != 0 => {
            let change = &*(lp.0 as *const WINDOWPOS);
            if !change.flags.contains(SWP_NOZORDER) {
                syntra_gfx::diagnostics::event(if GetWindow(hwnd, GW_HWNDPREV).is_ok() { "window.z_changed" } else { "window.z_top" }, hwnd.0 as u64);
            }
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            let p = lp.0 as *mut NCCALCSIZE_PARAMS;
            let top = (*p).rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            (*p).rgrc[0].top = top + if IsZoomed(hwnd).as_bool() { frame_thickness(GetDpiForWindow(hwnd)) } else { 0 };
            return r;
        }
        WM_NCHITTEST => {
            let def = DefWindowProcW(hwnd, msg, wp, lp);
            if def.0 as u32 != HTCLIENT {
                return def;
            }
            let mut p = lparam_point(lp);
            let _ = ScreenToClient(hwnd, &mut p);
            if !IsZoomed(hwnd).as_bool() && p.y < frame_thickness(GetDpiForWindow(hwnd)) / 2 {
                return LRESULT(HTTOP as isize);
            }
            let area = host.app.try_borrow().map_or(HitArea::Client, |app| app.hit_area(p.x as f32, p.y as f32));
            return LRESULT(match area {
                HitArea::Client => HTCLIENT,
                HitArea::Caption => HTCAPTION,
                HitArea::Close => HTCLOSE,
                HitArea::Maximize => HTMAXBUTTON,
                HitArea::Minimize => HTMINBUTTON,
            } as isize);
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if matches!(wp.0 as u32, HTCLOSE | HTMINBUTTON | HTMAXBUTTON) => {
            let button = match wp.0 as u32 {
                HTCLOSE => HitArea::Close,
                HTMINBUTTON => HitArea::Minimize,
                _ => HitArea::Maximize,
            };
            let mut p = lparam_point(lp);
            if ScreenToClient(hwnd, &mut p).as_bool() && host.app.try_borrow().is_ok_and(|app| app.hit_area(p.x as f32, p.y as f32) == button) {
                if GetCapture() != hwnd {
                    SetCapture(hwnd);
                }
                s.caption_press.set(Some(button));
                return LRESULT(0);
            }
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP if s.caption_press.get().is_some() => {
            let pressed = s.caption_press.take();
            let mut p = lparam_point(lp);
            let valid = msg == WM_LBUTTONUP || ScreenToClient(hwnd, &mut p).as_bool();
            let held = GetCapture() == hwnd;
            if held {
                let _ = ReleaseCapture();
            }
            if held && valid && host.app.try_borrow().is_ok_and(|app| Some(app.hit_area(p.x as f32, p.y as f32)) == pressed) {
                let command = match pressed {
                    Some(HitArea::Minimize) => SC_MINIMIZE,
                    Some(HitArea::Maximize) if IsZoomed(hwnd).as_bool() => SC_RESTORE,
                    Some(HitArea::Maximize) => SC_MAXIMIZE,
                    Some(HitArea::Close) => SC_CLOSE,
                    _ => return LRESULT(0),
                };
                let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
            }
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            s.caption_press.set(None);
            if !s.releasing_middle.get() || lp.0 != 0 {
                s.send(Event::CaptureLost);
            }
            return LRESULT(0);
        }
        WM_CANCELMODE => s.caption_press.set(None),
        WM_GETMINMAXINFO => {
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            let k = GetDpiForWindow(hwnd) as f32 / 96.;
            info.ptMinTrackSize = POINT { x: (s.minimum.0 * k).ceil() as i32, y: (s.minimum.1 * k).ceil() as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            s.send(Event::ScaleChanged((wp.0 & 65535) as f32 / 96.));
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return LRESULT(0);
        }
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            s.dirty.set(true);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => {
            if s.modal.get() == 0 && SetTimer(Some(hwnd), FRAME_TIMER, 16, None) == 0 {
                syntra_gfx::diagnostics::warn("window_timer_failed");
            }
            s.modal.set(s.modal.get().saturating_add(1));
        }
        WM_EXITSIZEMOVE | WM_EXITMENULOOP => {
            s.modal.set(s.modal.get().saturating_sub(1));
            if s.modal.get() == 0 {
                let _ = KillTimer(Some(hwnd), FRAME_TIMER);
                s.dirty.set(true);
            }
        }
        WM_TIMER if wp.0 == FRAME_TIMER => {
            host.modal_frame();
            return LRESULT(0);
        }
        WM_SIZE => {
            s.send(Event::Visible(wp.0 as u32 != SIZE_MINIMIZED));
            s.send(Event::Resized { width: lp.0 as u32 & 65535, height: lp.0 as u32 >> 16 });
            host.modal_frame();
        }
        WM_SETCURSOR if lp.0 as u32 & 65535 == HTCLIENT => {
            SetCursor(Some(cursor(s.cursor.get())));
            return LRESULT(1);
        }
        WM_ACTIVATEAPP if wp.0 != 0 => crate::context::stop_attention(hwnd),
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_SETFOCUS {
                crate::context::stop_attention(hwnd);
            }
            syntra_gfx::diagnostics::event(if msg == WM_SETFOCUS { "window.focus" } else { "window.blur_focus" }, hwnd.0 as u64);
            s.surrogate.set(None);
            if msg == WM_KILLFOCUS {
                s.double_press.set(None);
                s.send(Event::Preedit(Preedit::default()));
            }
            s.send(Event::Focus(msg == WM_SETFOCUS));
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE if s.preferences.get().is_some() => {
            s.settings();
        }
        tray::MESSAGE if matches!(lp.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU) => {
            syntra_gfx::diagnostics::event("window.tray_open", hwnd.0 as u64);
            s.send(Event::TrayOpen);
            return LRESULT(0);
        }
        WM_CLOSE => {
            syntra_gfx::diagnostics::event("window.close_intent", hwnd.0 as u64);
            s.send(Event::CloseRequested);
            return LRESULT(0);
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION if wp.0 != 0 => {
            host.end_session();
            return LRESULT(0);
        }
        WM_GETOBJECT if lp.0 as i32 == windows::Win32::UI::Accessibility::UiaRootObjectId => {
            if s.access.borrow().is_none() {
                if let Ok(mut app) = host.app.try_borrow_mut() {
                    let access = app.accessibility().and_then(|tree| crate::uia::Access::new(hwnd, tree)).map(Rc::new);
                    s.access.replace(access);
                }
            }
            let access = s.access.borrow().clone();
            if let Some(access) = access {
                return access.object(wp, lp);
            }
        }
        crate::uia::ACTION => {
            if let Some(access) = s.access.borrow().as_ref() {
                if let Some(event) = access.next_event() {
                    s.send(event);
                }
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            tray::set(hwnd, None);
            syntra_gfx::diagnostics::event("window.destroy", hwnd.0 as u64);
            s.quit.set(true);
        }
        _ => {
            if let Some(r) = messages::handle(s, hwnd, msg, wp, lp) {
                return r;
            }
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: OleInitialize succeeded on the current thread.
        unsafe {
            OleUninitialize();
        }
    }
}

struct Window {
    hwnd: HWND,
    instance: HINSTANCE,
    class: Vec<u16>,
}
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: The window is destroyed before its borrowed Host and class name leave scope.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            if DestroyWindow(self.hwnd).is_ok() {
                syntra_gfx::diagnostics::event("window.destroy", self.hwnd.0 as u64);
            }
            let _ = UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(self.instance));
        }
    }
}

const INITIAL_ATLAS: u32 = 512;
const IDLE_BUFFER_DELAY: Duration = Duration::from_millis(200);

fn renderer(hwnd: HWND, size: (u32, u32), device: Result<D3dDevice>, atlas: u32) -> Result<D3dRenderer> {
    device.and_then(|dev| D3dRenderer::new(&dev, hwnd, size, atlas)).or_else(|_| D3dRenderer::new(&D3dDevice::new(true)?, hwnd, size, atlas))
}

enum Acceleration {
    Idle,
    Starting(Receiver<Result<D3dDevice>>),
    Done,
}

impl Acceleration {
    fn start(&mut self, waker: Arc<Wake>) {
        let (sender, receiver) = sync_channel(1);
        let worker = std::thread::Builder::new().name("d3d-hardware".into()).spawn(move || {
            if sender.send(D3dDevice::new(false)).is_ok() {
                waker.wake();
            }
        });
        *self = match worker {
            Ok(_) => Self::Starting(receiver),
            Err(error) => {
                eprintln!("Syntra: could not start hardware rendering: {error}");
                Self::Done
            }
        };
    }

    fn take_device(&mut self) -> Option<Result<D3dDevice>> {
        let Self::Starting(receiver) = self else { return None };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(E_FAIL.into()),
            Err(TryRecvError::Empty) => return None,
        };
        *self = Self::Done;
        Some(result)
    }
}

fn interactive(event: &Event) -> bool {
    matches!(event, Event::MouseDown { .. } | Event::Wheel { .. } | Event::Key { pressed: true, .. } | Event::Text(_) | Event::Commit(_) | Event::Files { .. } | Event::A11yInvoke(_) | Event::A11ySetValue { .. })
}

pub fn run<A: Application>(app: A, options: WindowOptions) -> Result<()> {
    run_when_ready(app, options, |_| true)
}

pub fn run_when_ready<A: Application>(app: A, options: WindowOptions, ready_to_show: fn(&A) -> bool) -> Result<()> {
    let device = std::thread::Builder::new().name("d3d-init".into()).spawn(|| D3dDevice::new(true));
    let fonts = std::thread::Builder::new().name("dwrite-init".into()).spawn(DWriteText::fonts);
    // SAFETY: All window operations run on the owning STA and the Host address stays fixed until Window drops.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let _apartment = Apartment;
        let jobs = jobs::Jobs::new()?;
        let waker = Wake::new()?;
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = wide(&format!("Syntra-{}", GetCurrentThreadId()));
        let icon = |width, height| LoadImageW(Some(instance), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(width), GetSystemMetrics(height), LR_SHARED).map(|handle| HICON(handle.0)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure::<A>),
            style: CS_DBLCLKS,
            hInstance: instance,
            hIcon: icon(SM_CXICON, SM_CYICON),
            hIconSm: icon(SM_CXSMICON, SM_CYSMICON),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(WindowsError::from_thread());
        }
        let scale = GetDpiForSystem() as f32 / 96.;
        let p = options.placement;
        let created = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            PCWSTR(class.as_ptr()),
            PCWSTR(wide(&options.title).as_ptr()),
            WS_OVERLAPPEDWINDOW,
            p.map_or(CW_USEDEFAULT, |p| p.x),
            p.map_or(CW_USEDEFAULT, |p| p.y),
            p.map_or((options.width * scale) as i32, |p| p.width as i32),
            p.map_or((options.height * scale) as i32, |p| p.height as i32),
            None,
            None,
            Some(instance),
            None,
        );
        let hwnd = match created {
            Ok(h) => h,
            Err(e) => {
                let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(instance));
                return Err(e);
            }
        };
        let host = Host {
            app: RefCell::new(app),
            waker: waker.clone(),
            frames: RefCell::default(),
            failure: Cell::default(),
            ending: Cell::default(),
            state: Rc::new(Shared {
                jobs,
                preferences: Cell::default(),
                surrogate: Cell::default(),
                caption_press: Cell::default(),
                double_press: Cell::default(),
                navigation: Cell::default(),
                releasing_middle: Cell::default(),
                access: RefCell::default(),
                ime: Cell::default(),
                hwnd,
                dirty: Cell::new(true),
                quit: Cell::new(false),
                cursor: Cell::default(),
                modal: Cell::default(),
                queue: RefCell::default(),
                overflow: Cell::new(false),
                visible: Cell::default(),
                minimum: (options.min_width, options.min_height),
                hide_requested: Cell::default(),
                start_maximized: Cell::new(p.is_some_and(|p| p.maximized)),
            }),
        };
        syntra_gfx::diagnostics::event("window.created", hwnd.0 as u64);
        let _window = Window { hwnd, instance, class };
        let _drop = crate::dragdrop::Registration::new(&host.state)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&host as *const Host<A>) as isize);
        SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED)?;
        host.app.borrow_mut().start(waker, &mut Context(&host.state, None));
        for event in host.state.settings() {
            host.app.borrow_mut().event(event, &mut Context(&host.state, None));
        }
        let text = match fonts {
            Ok(worker) => worker.join().map_err(|_| WindowsError::from_hresult(E_FAIL)).and_then(|result| result).map(DWriteText::with_fonts),
            Err(_) => DWriteText::new(),
        };
        let result = text.and_then(|text| {
            host.frames.replace(Some(Frames::new(hwnd, text, device.ok(), options.visible, ready_to_show)));
            let result = host.message_loop();
            host.frames.take();
            result
        });
        host.state.jobs.close();
        host.state.access.take();
        host.app.borrow_mut().stop();
        result
    }
}

unsafe fn client_size(hwnd: HWND) -> Result<(u32, u32)> {
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r)?;
    Ok((r.right.max(1) as u32, r.bottom.max(1) as u32))
}

fn needs_frame(event: &Event) -> bool {
    matches!(
        event,
        Event::Resized { .. }
            | Event::ScaleChanged(_)
            | Event::ThemeChanged { .. }
            | Event::Contrast(_)
            | Event::DeviceLost
            | Event::Visible(true)
            | Event::Focus(_)
            | Event::A11yFocus(_)
            | Event::A11yReveal(_)
            | Event::A11yInvoke(_)
            | Event::A11ySetValue { .. }
            | Event::A11ySelect { .. }
            | Event::A11yScrollText { .. }
    )
}

const FRAME_TIMER: usize = 0x5359;

struct Frames<A> {
    gfx: Gfx<DWriteText>,
    device: Option<std::thread::JoinHandle<Result<D3dDevice>>>,
    visible: bool,
    ready_to_show: fn(&A) -> bool,
    deadline: Option<Instant>,
    shown: bool,
    blurred: bool,
    native_blur: bool,
    regional_blur: bool,
    backdrop: Option<blur::BackgroundBlur>,
    gpu: Option<D3dRenderer>,
    acceleration: Acceleration,
    interacted: bool,
    prepared: Option<(u32, u32)>,
    ready: bool,
    recoveries: u8,
    retry_atlas: bool,
    display: Option<(HMONITOR, Instant, f64)>,
    release_at: Option<Instant>,
}

impl<A: Application> Host<A> {
    unsafe fn message_loop(&self) -> Result<()> {
        while !self.state.quit.get() {
            let mut msg = MSG::default();
            for _ in 0..256 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if self.state.quit.get() {
                    break;
                }
            }
            if !self.state.quit.get() {
                self.frames.borrow_mut().as_mut().ok_or(E_POINTER)?.step(self, false)?;
            }
        }
        self.failure.take().map_or(Ok(()), Err)
    }

    unsafe fn modal_frame(&self) {
        if self.state.modal.get() == 0 || self.state.quit.get() || self.ending.get() {
            return;
        }
        let Ok(mut slot) = self.frames.try_borrow_mut() else { return };
        let Some(frames) = slot.as_mut().filter(|f| f.gpu.is_some()) else { return };
        if WaitForSingleObject(*self.waker.0, 0) == WAIT_OBJECT_0 {
            self.state.send(Event::Wake);
        }
        self.state.jobs.receive(&self.state);
        if let Err(error) = frames.step(self, true) {
            self.failure.set(Some(error));
            self.state.quit.set(true);
        }
        if self.state.quit.get() {
            let _ = PostMessageW(Some(self.state.hwnd), WM_CANCELMODE, WPARAM(0), LPARAM(0));
        }
    }

    unsafe fn end_session(&self) {
        if self.ending.replace(true) {
            return;
        }
        let save_until = Instant::now() + SHUTDOWN_GRACE + Duration::from_millis(100);
        if !self.state.quit.get() {
            self.save_session(save_until);
        }
        syntra_gfx::diagnostics::session_ending(save_until + Duration::from_millis(200));
    }

    unsafe fn save_session(&self, until: Instant) {
        self.state.send(Event::SessionEnding);
        let Ok(mut app) = self.app.try_borrow_mut() else {
            syntra_gfx::diagnostics::warn("session_ending_reentrant");
            return;
        };
        loop {
            let event = self.state.jobs.next_event(&mut self.state.queue.borrow_mut());
            let Some(event) = event else { break };
            let ending = event == Event::SessionEnding;
            app.event(event, &mut Context(&self.state, None));
            if ending || self.state.quit.get() {
                break;
            }
        }
        while !self.state.quit.get() && Instant::now() < until {
            let remaining = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            let answer = MsgWaitForMultipleObjectsEx(Some(&[*self.waker.0]), remaining, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
            if answer == WAIT_OBJECT_0 {
                app.event(Event::Wake, &mut Context(&self.state, None));
            } else if answer.0 == WAIT_OBJECT_0.0 + 1 {
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            } else {
                break;
            }
        }
        if !self.state.quit.get() {
            syntra_gfx::diagnostics::warn("session_ending_timeout");
        }
    }
}

impl<A: Application> Frames<A> {
    unsafe fn new(hwnd: HWND, text: DWriteText, device: Option<std::thread::JoinHandle<Result<D3dDevice>>>, visible: bool, ready_to_show: fn(&A) -> bool) -> Self {
        Self {
            gfx: Gfx::with_mask_atlas(text, INITIAL_ATLAS),
            device,
            visible,
            ready_to_show,
            deadline: None,
            shown: false,
            blurred: false,
            native_blur: DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE as *const _ as _, size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32).is_ok(),
            regional_blur: blur::supported(hwnd),
            backdrop: None,
            gpu: None,
            acceleration: Acceleration::Idle,
            interacted: false,
            prepared: None,
            ready: false,
            recoveries: 0,
            retry_atlas: false,
            display: None,
            release_at: None,
        }
    }

    unsafe fn step(&mut self, host: &Host<A>, modal: bool) -> Result<()> {
        let state = &host.state;
        let hwnd = state.hwnd;
        let gfx = &mut self.gfx;
        let waker = &host.waker;
        if state.overflow.get() {
            return Err(E_OUTOFMEMORY.into());
        }
        let active = !IsIconic(hwnd).as_bool() && (!self.shown || IsWindowVisible(hwnd).as_bool());
        if active && self.deadline.is_some_and(|t| t <= Instant::now()) {
            self.deadline = None;
            state.dirty.set(true);
            state.send(Event::Timer);
        }

        loop {
            let event = state.jobs.next_event(&mut state.queue.borrow_mut());
            let Some(event) = event else {
                break;
            };
            if needs_frame(&event) {
                state.dirty.set(true);
            }
            self.interacted |= interactive(&event);
            syntra_gfx::diagnostics::input(&event, state.queue.borrow().len());
            host.app.borrow_mut().event(event, &mut Context(state, Some(&mut *gfx)));
            if state.quit.get() {
                return Ok(());
            }
        }
        if state.quit.get() {
            return Ok(());
        }
        if modal && !self.ready {
            if let Some(handle) = self.gpu.as_ref().and_then(D3dRenderer::waitable) {
                self.ready = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
            }
        }
        let active = !IsIconic(hwnd).as_bool() && (!self.shown || IsWindowVisible(hwnd).as_bool());
        if !modal && active && self.shown && !self.retry_atlas && self.prepared.is_none() {
            if matches!(self.acceleration, Acceleration::Idle) && (self.interacted || host.app.borrow().prefers_hardware()) {
                self.release_at = None;
                syntra_gfx::diagnostics::event("window.accelerating", hwnd.0 as u64);
                self.acceleration.start(waker.clone());
            }
            if let Some(result) = self.acceleration.take_device() {
                let renderer = self.gpu.as_mut().ok_or(E_POINTER)?;
                match result.and_then(|device| renderer.accelerate(device, gfx)) {
                    Ok(()) => {
                        syntra_gfx::diagnostics::event("window.accelerated", hwnd.0 as u64);
                        self.ready = false;
                    }
                    Err(error) => {
                        state.dirty.set(true);
                        eprintln!("Syntra: hardware rendering unavailable: {error}");
                        syntra_gfx::diagnostics::warn("hardware_unavailable");
                    }
                }
            }
        }
        if (self.gpu.is_none() || self.ready) && active && state.dirty.replace(false) {
            self.prepared = None;
            let (width, height) = client_size(hwnd)?;
            let info = FrameInfo { width: width as f32, height: height as f32, scale: GetDpiForWindow(hwnd) as f32 / 96., now: Instant::now(), maximized: IsZoomed(hwnd).as_bool(), focused: GetFocus() == hwnd };
            if syntra_gfx::diagnostics::active() {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if self.display.is_none_or(|(last, updated, _): (HMONITOR, Instant, f64)| last != monitor || info.now.saturating_duration_since(updated).as_secs() >= 2) {
                    let mut details = MONITORINFOEXW::default();
                    details.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
                    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
                    let hz = if GetMonitorInfoW(monitor, &mut details.monitorInfo).as_bool() && EnumDisplaySettingsW(PCWSTR(details.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() { mode.dmDisplayFrequency as f64 } else { 0. };
                    self.display = Some((monitor, info.now, hz));
                }
                syntra_gfx::diagnostics::frame(info.scale, self.display.map_or(0., |(_, _, hz)| hz), self.gpu.as_ref().map_or("d3d11", D3dRenderer::renderer_name));
            }
            gfx.renderer = self.gpu.as_ref().map_or("Direct3D 11", D3dRenderer::renderer_name);
            composition(gfx, state.preferences.get(), self.gpu.as_ref().is_none_or(D3dRenderer::supports_transparency), self.native_blur, self.regional_blur);
            gfx.request_blur = false;
            let prep = syntra_gfx::diagnostics::span("prepare");
            let outcome = host.app.borrow_mut().render_frame(gfx, info);
            drop(prep);
            self.deadline = outcome.next.and_then(|d| info.now.checked_add(d));
            if gfx.atlas_full() && (!self.retry_atlas || gfx.atlas_size() < ATLAS) {
                if gfx.atlas_size() < ATLAS {
                    let size = (gfx.atlas_size() * 2).min(ATLAS);
                    gfx.resize_atlas(size);
                }
                self.retry_atlas = true;
                state.dirty.set(true);
                return Ok(());
            }
            self.retry_atlas = false;
            if self.gpu.is_none() {
                if !(self.ready_to_show)(&host.app.borrow()) {
                    return Ok(());
                }
                let initial = match self.device.take() {
                    Some(worker) => worker.join().map_err(|_| WindowsError::from_hresult(E_FAIL))?,
                    None => D3dDevice::new(true),
                };
                let create = |dev: D3dDevice| D3dRenderer::new(&dev, hwnd, (width, height), gfx.atlas_size());
                let initial = initial.and_then(create).or_else(|_| {
                    self.acceleration = Acceleration::Done;
                    D3dDevice::new(false).and_then(create)
                })?;
                let composite = initial.supports_transparency();
                syntra_gfx::diagnostics::event(if composite { "window.composite" } else { "window.opaque" }, hwnd.0 as u64);
                self.gpu = Some(initial);
                if !composite {
                    self.acceleration = Acceleration::Done;
                    state.dirty.set(true);
                    return Ok(());
                }
            }
            let blur = gfx.supports_blur && gfx.request_blur && gfx.blur_regions.is_empty();
            if self.blurred != blur {
                let mode = if blur { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
                if DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &mode as *const _ as _, size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32).is_ok() {
                    self.blurred = blur;
                    syntra_gfx::diagnostics::event(if blur { "window.blur_on" } else { "window.blur_off" }, hwnd.0 as u64);
                } else {
                    self.native_blur = false;
                    self.blurred = false;
                    state.dirty.set(true);
                }
            }
            if self.regional_blur {
                let active = self.backdrop.is_some();
                if let Err(error) = blur::BackgroundBlur::update(&mut self.backdrop, hwnd, &gfx.blur_regions) {
                    self.backdrop = None;
                    self.regional_blur = false;
                    state.dirty.set(true);
                    syntra_gfx::diagnostics::warn("regional_blur_unavailable");
                    eprintln!("Syntra: regional blur unavailable: {error}");
                } else if active != self.backdrop.is_some() {
                    syntra_gfx::diagnostics::event(if active { "window.regions_off" } else { "window.regions_on" }, hwnd.0 as u64);
                }
            }
            let access = state.access.borrow().clone();
            if let Some(access) = access {
                access.update(|previous| host.app.borrow_mut().accessibility_if_changed(previous));
            }
            if state.ime.replace(outcome.ime) != outcome.ime {
                if let Some(a) = outcome.ime {
                    messages::position(hwnd, a);
                }
            }
            self.prepared = Some((width, height));
        }
        if let Some((width, height)) = self.prepared.filter(|_| self.ready && active) {
            self.prepared = None;
            let gpu = self.gpu.as_mut().ok_or(E_POINTER)?;
            if self.deadline.is_none_or(|d| d > Instant::now()) && gpu.unchanged((width, height), gfx) {
                return Ok(());
            }
            self.ready = false;
            match gpu.resize(width, height).and_then(|_| gpu.draw(gfx)) {
                Ok(()) => self.recoveries = 0,
                Err(e) if gpu.lost(&e) && self.recoveries < 3 => {
                    syntra_gfx::diagnostics::warn("device_lost");
                    self.recoveries += 1;
                    self.acceleration = Acceleration::Done;
                    gpu.detach();
                    *gpu = renderer(hwnd, (width, height), D3dDevice::new(false), gfx.atlas_size())?;
                    gfx.device_lost();
                    state.send(Event::DeviceLost);
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
            self.release_at = (matches!(self.acceleration, Acceleration::Idle) && !self.interacted).then(|| Instant::now() + IDLE_BUFFER_DELAY);
            if !self.shown && self.visible {
                syntra_gfx::diagnostics::event("window.presented", hwnd.0 as u64);
                self.shown = true;
                if !state.hide_requested.get() {
                    let _ = ShowWindow(hwnd, if state.start_maximized.get() { SW_MAXIMIZE } else { SW_SHOW });
                }
                syntra_gfx::diagnostics::event(if IsWindowVisible(hwnd).as_bool() { "window.visible" } else { "window.hidden" }, hwnd.0 as u64);
            }
            return Ok(());
        }
        let release_due = self.release_at.is_some_and(|d| d <= Instant::now());
        if release_due && self.ready {
            self.release_at = None;
            if let Some(gpu) = &mut self.gpu {
                gpu.release_idle_buffers();
            }
        }
        if modal {
            return Ok(());
        }
        let mut handles = [*waker.0, state.jobs.handle(), HANDLE::default()];
        let mut count = 2;
        if let Some(gpu) = self.gpu.as_ref().filter(|_| (release_due || active && (state.dirty.get() || self.prepared.is_some())) && !self.ready) {
            handles[2] = gpu.waitable().ok_or(E_POINTER)?;
            count = 3;
        }
        let next = self.deadline.filter(|_| active).into_iter().chain(self.release_at.filter(|_| !release_due)).chain(state.jobs.deadline()).min();
        let timeout = next.map_or(INFINITE, |d| d.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000).min((INFINITE - 1) as u128) as u32);
        let r = MsgWaitForMultipleObjectsEx(Some(&handles[..count]), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        if r == WAIT_FAILED {
            return Err(WindowsError::from_thread());
        }
        if r == WAIT_OBJECT_0 {
            state.send(Event::Wake);
        }
        if r.0 == WAIT_OBJECT_0.0 + 1 {
            state.jobs.receive(state);
        }
        if count == 3 && r.0 == WAIT_OBJECT_0.0 + 2 {
            self.ready = true;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
