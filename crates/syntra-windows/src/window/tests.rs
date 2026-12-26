use super::*;
use syntra_gfx::a11y::Tree;

#[derive(Default)]
struct InputScene {
    events: Vec<Event>,
}
impl Application for InputScene {
    fn start(&mut self, _: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
        assert!(cx.drag_threshold() > 0.);
        // SAFETY: Messages are posted to this thread's own hidden test window without borrowed payloads.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            for (msg, wp, lp) in [(WM_KEYDOWN, VK_LEFT.0 as usize, 1 << 30), (WM_CHAR, 0xd83d, 0), (WM_CHAR, 0xde42, 0), (WM_MOUSEWHEEL, 30 << 16, 0), (WM_LBUTTONDOWN, 1, 5), (WM_LBUTTONUP, 0, 5), (WM_KILLFOCUS, 0, 0), (WM_CLOSE, 0, 0)] {
                PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(lp)).unwrap();
            }
        }
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if matches!(e, Event::CloseRequested) {
            cx.quit();
        }
        self.events.push(e);
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        FrameOutcome::default()
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn stop(&mut self) {
        assert!(self.events.iter().any(|e| matches!(e, Event::Key { key: Key::Left, repeat: true, .. })));
        assert!(self.events.contains(&Event::Text("🙂".into())));
        assert!(self.events.iter().any(|e| matches!(e, Event::Wheel { dy: 0.25, precise: true, .. })));
        assert!(self.events.contains(&Event::CaptureLost));
        assert!(self.events.windows(2).any(|events| events == [Event::Preedit(Preedit::default()), Event::Focus(false)]));
    }
}

#[test]
fn shell_file_drop_reports_all_phases() -> Result<()> {
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, BHID_DataObject};
    use windows::Win32::System::Com::IDataObject;
    let path = std::env::current_dir().unwrap().join("Cargo.toml");
    // SAFETY: The shell data object, target and message-only window belong to the initialized test STA.
    unsafe {
        OleInitialize(None)?;
        let _apartment = Apartment;
        let hwnd = CreateWindowExW(Default::default(), windows::core::w!("STATIC"), None, WS_CHILD, 0, 0, 100, 100, Some(HWND_MESSAGE), None, None, None)?;
        let shared = Rc::new(Shared {
            jobs: jobs::Jobs::new()?,
            preferences: Cell::default(),
            hwnd,
            dirty: Cell::default(),
            quit: Cell::default(),
            cursor: Cell::default(),
            queue: RefCell::default(),
            overflow: Cell::default(),
            minimum: (1., 1.),
            surrogate: Cell::default(),
            access: RefCell::default(),
            ime: Cell::default(),
        });
        let target = crate::dragdrop::target(&shared);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(&path.to_string_lossy()).as_ptr()), None)?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
        let mut effect = DROPEFFECT_COPY;
        let pt = POINTL { x: 2, y: 4 };
        target.DragEnter(&data, Default::default(), pt, &mut effect)?;
        target.DragOver(Default::default(), pt, &mut effect)?;
        target.DragLeave()?;
        target.DragEnter(&data, Default::default(), pt, &mut effect)?;
        target.Drop(&data, Default::default(), pt, &mut effect)?;
        assert_eq!(effect, DROPEFFECT_COPY);
        for expected in [DropPhase::Over, DropPhase::Leave, DropPhase::Over, DropPhase::Drop] {
            let Some(Event::Files { phase, paths, .. }) = shared.queue.borrow_mut().pop_front() else { panic!("missing drop event") };
            assert_eq!(phase, expected);
            assert_eq!(paths, std::slice::from_ref(&path));
        }
        DestroyWindow(hwnd)?;
    }
    Ok(())
}

#[test]
fn dispatches_input() {
    run(InputScene::default(), WindowOptions { title: "Input test".into(), width: 300., height: 100., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
}

#[test]
fn replaces_composition_and_reuploads_after_loss() -> Result<()> {
    // SAFETY: The test STA owns its hidden window, swap chains and device contexts until teardown.
    unsafe {
        OleInitialize(None)?;
        let _apartment = Apartment;
        let hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, windows::core::w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, None, None, None, None)?;
        let mut gfx = Gfx::new(DWriteText::new()?, ATLAS);
        let mut gpu = renderer(hwnd, (300, 200), D3dDevice::new(false), ATLAS)?;
        for i in 0..2 {
            if i == 1 {
                let removed = windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
                assert!(gpu.lost(&WindowsError::from_hresult(removed)));
                gpu.detach();
                gpu = renderer(hwnd, (300, 200), Err(removed.into()), ATLAS)?;
                assert_eq!(gfx.device_lost(), &[27]);
                assert!(gfx.textures.get(27).is_none());
            }
            gfx.begin(Color::rgb(0x336699));
            gfx.textures.insert(27, 1, 1, vec![255; 4]).unwrap();
            gfx.image(27, syntra_gfx::render::Rect::new(0., 0., 40., 40.));
            gpu.resize(280, 160)?;
            gpu.draw(&mut gfx)?;
        }
        drop(gpu);
        DestroyWindow(hwnd)?;
    }
    Ok(())
}

#[test]
fn growing_atlas_reuploads_glyphs_on_warp() -> Result<()> {
    use syntra_gfx::text::{FontFamily, FontStyle};
    let mut gfx = Gfx::new(DWriteText::new()?, 32);
    let mut gpu = D3dRenderer::offscreen(&D3dDevice::new(true)?, (320, 128), 32)?;
    let style = FontStyle::new(FontFamily::Ui, 80., false);
    for size in [32, INITIAL_ATLAS] {
        if size != gfx.atlas_size() {
            gfx.resize_atlas(size);
        }
        gfx.begin(Color::rgb(0));
        gfx.text(4., 96., "MW", style, Color::rgb(0xFFFFFF), 300.);
        assert_eq!(gfx.atlas_full(), size == 32);
        if size == INITIAL_ATLAS {
            assert_eq!(gfx.uploads.rects.len(), 2);
            gpu.draw(&mut gfx)?;
            assert!(gpu.capture()?.rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[0] > 128));
        }
    }
    Ok(())
}

#[derive(Default)]
struct StartupScene {
    scale_changed: bool,
    sizes: Vec<u32>,
    ready: bool,
    presented: bool,
}

impl Application for StartupScene {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        // SAFETY: The suggested rectangle remains live until the synchronous DPI message returns.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            let rect = RECT { left: 30, top: 40, right: 670, bottom: 520 };
            SendMessageW(hwnd, WM_DPICHANGED, Some(WPARAM(144 | (144 << 16))), Some(LPARAM(std::ptr::from_ref(&rect) as isize)));
        }
    }

    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        match e {
            Event::ScaleChanged(scale) => self.scale_changed = scale == 1.5,
            Event::CloseRequested => cx.quit(),
            _ => {}
        }
    }

    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        use syntra_gfx::text::{FontFamily, FontStyle};
        // SAFETY: The calling thread owns the test window and the posted message has no borrowed data.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            let visible = IsWindowVisible(hwnd).as_bool();
            if visible {
                assert!(self.ready);
                self.presented = true;
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
                return FrameOutcome::default();
            }
            assert!(self.scale_changed);
            assert_eq!(client_size(hwnd).unwrap(), (info.width as u32, info.height as u32));
            assert!(self.sizes.len() < 8);
            self.sizes.push(gfx.atlas_size());
            if self.sizes.len() == 1 {
                return FrameOutcome { next: Some(std::time::Duration::ZERO), ime: None };
            }
            gfx.begin(Color::rgb(0x112233));
            gfx.text(0., 180., "W", FontStyle::new(FontFamily::Ui, 720., false), Color::rgb(0xFFFFFF), 1500.);
            self.ready = !gfx.atlas_full();
            FrameOutcome { next: Some(std::time::Duration::from_millis(50)), ime: None }
        }
    }

    fn accessibility(&mut self) -> Option<Tree> {
        None
    }

    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }

    fn stop(&mut self) {
        assert!(self.presented);
        assert!(self.sizes.starts_with(&[INITIAL_ATLAS, INITIAL_ATLAS, INITIAL_ATLAS * 2]));
    }
}

#[test]
fn first_show_waits_for_content_after_dpi_resize_and_atlas_growth() {
    let options = WindowOptions { title: "Startup test".into(), width: 320., height: 200., min_width: 10., min_height: 10., placement: None, visible: true };
    run_when_ready(StartupScene::default(), options, |scene| scene.ready).unwrap();
}

#[derive(Default)]
struct Idle {
    waker: Option<Arc<dyn Waker>>,
    frames: usize,
    wakes: usize,
    moves: usize,
    settings: Vec<Event>,
}

unsafe extern "system" fn finish_idle(hwnd: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(Some(hwnd), id);
    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
}

fn finish_after(milliseconds: u32, id: usize) {
    // SAFETY: The one-shot timer belongs to the hidden window that this test thread owns.
    unsafe {
        let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
        assert_ne!(SetTimer(Some(hwnd), id, milliseconds, Some(finish_idle)), 0);
    }
}

impl Application for Idle {
    fn start(&mut self, waker: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        self.waker = Some(waker);
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if self.settings.len() < 3 {
            self.settings.push(e.clone());
        }
        match e {
            Event::Wake => {
                self.wakes += 1;
                if self.wakes == 1 {
                    finish_after(120, 31);
                }
            }
            Event::MouseMove { .. } => self.moves += 1,
            Event::CloseRequested => cx.quit(),
            Event::Timer => panic!("unscheduled timer"),
            _ => {}
        }
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        self.frames += 1;
        if self.frames == 1 {
            assert!(matches!(self.settings.as_slice(), [Event::ThemeChanged { .. }, Event::Contrast(_), Event::ReducedMotion(_)]));
            // SAFETY: The one-shot timeout and input are sent only to this test's hidden HWND.
            unsafe {
                let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
                PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(0), LPARAM(1)).unwrap();
            }
            finish_after(5000, 32);
            self.waker.as_ref().unwrap().wake();
        }
        FrameOutcome::default()
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn stop(&mut self) {
        assert_eq!((self.frames, self.wakes, self.moves), (1, 1, 1));
    }
}

#[test]
fn idle_after_one_wake_and_motion_neither_redraws_nor_wakes_again() {
    assert!(!needs_frame(&Event::Timer));
    assert!(!needs_frame(&Event::Visible(false)));
    assert!(needs_frame(&Event::A11yReveal(9)));
    run(Idle::default(), WindowOptions { title: "Idle".into(), width: 300., height: 120., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
}

struct PickScene {
    title: String,
    next: u64,
    busy_answer: bool,
    visible_frames: usize,
    worker: Option<u32>,
    deadline: Instant,
}

impl Application for PickScene {
    fn start(&mut self, _: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
        cx.pick_files(1, &self.title, false);
        cx.pick_save(9, &self.title, "sample.txt");
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if let Event::Picked { token, paths } = e {
            assert!(paths.is_empty());
            if token == 9 {
                assert_eq!(self.next, 1);
                self.busy_answer = true;
                return;
            }
            assert_eq!(token, self.next);
            assert!(self.busy_answer && self.visible_frames >= 2);
            self.visible_frames = 0;
            self.next += 1;
            if token == 1 {
                cx.pick_save(2, &self.title, "sample.txt");
                cx.request_frame();
            } else {
                cx.quit();
            }
        }
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        assert!(Instant::now() < self.deadline, "no cancellable dialog");
        // SAFETY: Only a visible dialog in this test process with the unique test title is closed.
        unsafe {
            if let Ok(dialog) = FindWindowW(windows_core::w!("#32770"), PCWSTR(wide(&self.title).as_ptr())) {
                let mut pid = 0;
                let tid = GetWindowThreadProcessId(dialog, Some(&mut pid));
                if pid == std::process::id() && IsWindowVisible(dialog).as_bool() {
                    assert_ne!(tid, GetCurrentThreadId());
                    assert_eq!(*self.worker.get_or_insert(tid), tid);
                    self.visible_frames += 1;
                    if self.visible_frames == 2 {
                        PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
                    }
                }
            }
        }
        FrameOutcome { next: Some(std::time::Duration::from_millis(32)), ime: None }
    }
    fn stop(&mut self) {
        assert_eq!(self.next, 3);
    }
}

#[test]
#[ignore = "Opens and automatically cancels two native shell dialogs on an interactive desktop"]
fn native_dialogs_on_one_sta_keep_painting_and_reject_second_request() {
    let scene = PickScene { title: format!("Syntra dialog test {}", std::process::id()), next: 1, busy_answer: false, visible_frames: 0, worker: None, deadline: Instant::now() + std::time::Duration::from_secs(10) };
    run(scene, WindowOptions { title: "Dialog owner".into(), width: 300., height: 120., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
}

#[test]
fn punctuation_used_by_shortcuts_has_a_key() {
    let typed = [VK_OEM_5, VK_OEM_102, VK_OEM_2, VK_OEM_COMMA].map(|vk| messages::map_key(vk.0));
    assert_eq!(typed, ['\\', '\\', '/', ','].map(Key::Char));
}
