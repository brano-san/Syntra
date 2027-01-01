use syntra_gfx::render::Color;
use super::*;
use syntra_gfx::a11y::Tree;

#[test]
fn regional_blur_reuses_composition_under_the_render_surface() {
    use syntra_gfx::render::Rect;
    with_hidden_window(|hwnd| {
        if !blur::supported(hwnd) {
            return Ok(());
        }
        let mut gfx = Gfx::with_mask_atlas(DWriteText::new()?, INITIAL_ATLAS);
        let mut gpu = D3dRenderer::new(&D3dDevice::new(true)?, hwnd, (320, 200), INITIAL_ATLAS)?;
        gfx.begin(Color::rgba(0x10203080));
        gpu.draw(&mut gfx)?;
        let mut layer = None;
        let mut regions = [(Rect::new(0., 0., 320., 36.), 25), (Rect::new(0., 36., 100., 164.), 50), (Rect::new(100., 36., 220., 164.), 100)];
        blur::BackgroundBlur::update(&mut layer, hwnd, &regions)?;
        assert!(layer.is_some());
        let start = Instant::now();
        for value in 1..=100 {
            regions[1].1 = value;
            blur::BackgroundBlur::update(&mut layer, hwnd, &regions)?;
        }
        eprintln!("100 composition blur changes: {:?}", start.elapsed());
        blur::BackgroundBlur::update(&mut layer, hwnd, &regions[..1])?;
        gpu.draw(&mut gfx)?;
        blur::BackgroundBlur::update(&mut layer, hwnd, &[])?;
        assert!(layer.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn third_press_uses_native_message_time_and_double_click_rectangle() {
    let press = |at, x, y| messages::third_press((u32::MAX - 20, 15., 40.), (at, x, y), 220, (6, 4));
    assert!(press(199, 18., 38.));
    assert!(!press(200, 15., 40.));
    assert!(!press(10, 11., 40.));
    assert!(!press(10, 15., 43.));
}

#[test]
fn hardware_activation_ignores_passive_events_and_accepts_input() {
    let key = |pressed| Event::Key { key: Key::Enter, mods: Mods::NONE, pressed, repeat: false };
    for event in [Event::Wake, Event::Timer, Event::Visible(true), Event::Focus(true), Event::MouseMove { x: 1., y: 1., mods: Mods::NONE }, Event::A11yFocus(1), key(false)] {
        assert!(!interactive(&event), "{event:?}");
    }
    for event in [
        Event::MouseDown { x: 1., y: 1., button: MouseButton::Left, clicks: 1, mods: Mods::NONE },
        Event::Wheel { x: 1., y: 1., dx: 0., dy: -1., precise: false, mods: Mods::NONE },
        Event::Text("Я".into()),
        Event::Files { x: 1., y: 1., phase: DropPhase::Drop, paths: vec![] },
        Event::A11yInvoke(1),
        Event::A11ySetValue { id: 1, value: "A".into() },
        key(true),
    ] {
        assert!(interactive(&event), "{event:?}");
    }
}

#[test]
fn acceleration_waits_without_blocking_and_consumes_failure_once() {
    for disconnected in [true, false] {
        let (sender, receiver) = sync_channel(1);
        let mut acceleration = Acceleration::Starting(receiver);
        assert!(acceleration.take_device().is_none());
        assert!(matches!(acceleration, Acceleration::Starting(_)));
        if !disconnected {
            assert!(sender.send(Err(E_INVALIDARG.into())).is_ok());
        }
        drop(sender);
        let error = acceleration.take_device().unwrap().err().unwrap();
        assert_eq!(error.code(), if disconnected { E_FAIL } else { E_INVALIDARG });
        assert!(matches!(acceleration, Acceleration::Done));
        assert!(acceleration.take_device().is_none());
    }
}

fn transfer_scene(gfx: &mut Gfx<DWriteText>) {
    use syntra_gfx::{
        render::Rect,
        text::{FontFamily, FontStyle},
    };
    gfx.begin(Color::rgba(0x10203080));
    gfx.dl.rect(Rect::new(220., 0., 20., 80.), Color::rgba(0xff000080));
    gfx.text(4., 32., "Текст 🙂", FontStyle::new(FontFamily::Ui, 24., false), Color::rgb(0xffffff), 210.);
    assert!(gfx.image(1, Rect::new(8., 48., 3., 2.)));
    assert!(gfx.image(2, Rect::new(20., 48., 30., 25.)));
    assert!(!gfx.atlas_full());
}

fn assert_frame_preserved(before: &crate::Rgba, after: crate::Rgba, size: (u32, u32)) {
    assert_eq!((after.width, after.height), size);
    assert!(after.width >= before.width && after.height >= before.height);
    for (y, (row, expected)) in after.rgba.chunks_exact(after.width as usize * 4).zip(before.rgba.chunks_exact(before.width as usize * 4)).enumerate() {
        let max_delta = row.iter().zip(expected).map(|(&a, &b)| a.abs_diff(b)).max().unwrap();
        assert!(max_delta <= 2, "row {y}: {max_delta}");
    }
}

fn exercise_transfer(hwnd: HWND, next: D3dDevice) -> Result<()> {
    let mut gfx = Gfx::with_mask_atlas(DWriteText::new()?, INITIAL_ATLAS);
    let mut gpu = D3dRenderer::new(&D3dDevice::new(true)?, hwnd, (320, 200), INITIAL_ATLAS)?;
    assert!(gpu.supports_transparency());
    let image = [0xff0000ff_u32, 0x00ff00ff, 0x0000ffff, 0x102030ff, 0xffff00ff, 0x00ffffff].into_iter().flat_map(u32::to_be_bytes).collect();
    gfx.textures.insert(1, 3, 2, image).unwrap();
    gfx.textures.insert(2, 1, 1, vec![48, 224, 112, 255]).unwrap();
    transfer_scene(&mut gfx);
    gpu.draw(&mut gfx)?;
    transfer_scene(&mut gfx);
    assert!(gpu.unchanged((320, 200), &gfx));
    assert!(!gpu.unchanged((256, 96), &gfx));
    gfx.dl.clear = Color::rgb(0x040506);
    assert!(!gpu.unchanged((320, 200), &gfx));
    transfer_scene(&mut gfx);
    gfx.dl.instances[0].rect[0] += 1.;
    assert!(!gpu.unchanged((320, 200), &gfx));
    transfer_scene(&mut gfx);
    gfx.textures.insert(3, 1, 1, vec![96, 112, 80, 255]).unwrap();
    assert!(!gpu.unchanged((320, 200), &gfx));
    gfx.textures.release(3);
    assert!(gpu.unchanged((320, 200), &gfx));
    gpu.resize(256, 96)?;
    gfx.resize_atlas(INITIAL_ATLAS * 2);
    transfer_scene(&mut gfx);
    assert!(!gfx.uploads.rects.is_empty());
    assert!(!gfx.uploads.masks.is_empty());
    gpu.draw(&mut gfx)?;
    let before = gpu.replay_presented_frame(&mut gfx)?;
    assert_eq!((before.width, before.height), (256, 96));
    let pixels = before.rgba.as_chunks::<4>().0;
    assert_eq!(pixels[0], [16, 32, 48, 128]);
    assert_eq!(pixels[225], [175, 11, 16, 192]);
    assert!(pixels[..256 * 40].contains(&[255; 4]));
    assert!(pixels[..256 * 40].iter().filter(|p| p[0] > 160 && p[2] > 160).count() > 80);
    assert!(pixels[..256 * 40].iter().any(|p| p[0] > 180 && p[2] < 100));
    assert_eq!(pixels[48 * 256 + 8], [255, 0, 0, 255]);
    assert_eq!(pixels[49 * 256 + 10], [0, 255, 255, 255]);
    assert_eq!(pixels[55 * 256 + 35], [48, 224, 112, 255]);

    let old_wait = gpu.waitable().unwrap();
    let missing_image = gfx.dl.instances.last_mut().unwrap();
    assert_eq!(missing_image.kind, syntra_gfx::render::kind::TEXTURE);
    missing_image.border = f32::from_bits(u32::MAX);
    assert_eq!(gpu.accelerate(D3dDevice::new(true)?, &mut gfx).unwrap_err().code(), E_INVALIDARG);
    assert_eq!(gpu.waitable(), Some(old_wait));
    transfer_scene(&mut gfx);
    assert!(gfx.uploads.rects.is_empty());
    assert!(gfx.uploads.masks.is_empty());
    gpu.draw(&mut gfx)?;
    assert!(gpu.replay_presented_frame(&mut gfx)?.rgba == before.rgba);

    gpu.accelerate(next, &mut gfx)?;
    assert!(gpu.supports_transparency());
    assert_ne!(gpu.waitable().unwrap(), old_wait);
    assert_frame_preserved(&before, gpu.replay_presented_frame(&mut gfx)?, (256, 96));
    for (width, height) in [(357, 151), (256, 96)] {
        gpu.resize(width, height)?;
        transfer_scene(&mut gfx);
        assert!(gfx.uploads.rects.is_empty());
        assert!(gfx.uploads.masks.is_empty());
        gpu.draw(&mut gfx)?;
        assert_frame_preserved(&before, gpu.replay_presented_frame(&mut gfx)?, (width, height));
    }
    Ok(())
}

fn with_hidden_window(test: impl FnOnce(HWND) -> Result<()>) -> Result<()> {
    // SAFETY: This test STA owns the hidden window until both swap chains have been released.
    unsafe {
        OleInitialize(None)?;
        let _apartment = Apartment;
        let hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, windows::core::w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 320, 200, None, None, None, None)?;
        let result = test(hwnd);
        DestroyWindow(hwnd)?;
        result
    }
}

#[test]
fn idle_warp_retains_text_and_images_for_resize_redraw_and_handoff() -> Result<()> {
    with_hidden_window(exercise_idle_warp)
}

fn exercise_idle_warp(hwnd: HWND) -> Result<()> {
    let mut gfx = Gfx::with_mask_atlas(DWriteText::new()?, INITIAL_ATLAS);
    let mut gpu = D3dRenderer::new(&D3dDevice::new(true)?, hwnd, (320, 200), INITIAL_ATLAS)?;
    gpu.release_idle_buffers();
    assert!(gpu.waitable().is_some());
    gfx.textures.insert(1, 3, 2, vec![192; 24]).unwrap();
    gfx.textures.insert(2, 1, 1, vec![48, 224, 112, 255]).unwrap();
    transfer_scene(&mut gfx);
    gpu.draw(&mut gfx)?;
    let before = gpu.replay_presented_frame(&mut gfx)?;
    for size in [(320, 200), (401, 213), (320, 200)] {
        gpu.release_idle_buffers();
        assert!(gpu.waitable().is_none());
        assert!(gpu.supports_transparency());
        gpu.resize(size.0, size.1)?;
        transfer_scene(&mut gfx);
        assert!(gfx.uploads.data.is_empty());
        gpu.draw(&mut gfx)?;
        assert!(gpu.waitable().is_some());
        assert_frame_preserved(&before, gpu.replay_presented_frame(&mut gfx)?, size);
    }
    gpu.release_idle_buffers();
    transfer_scene(&mut gfx);
    assert!(gpu.unchanged((320, 200), &gfx));
    assert!(!gpu.unchanged((401, 213), &gfx));
    gpu.accelerate(D3dDevice::new(true)?, &mut gfx)?;
    assert!(gpu.waitable().is_some());
    assert_frame_preserved(&before, gpu.replay_presented_frame(&mut gfx)?, (320, 200));
    Ok(())
}

#[test]
fn warp_handoff_preserves_atlas_images_and_resize_after_failed_switch() -> Result<()> {
    with_hidden_window(|hwnd| exercise_transfer(hwnd, D3dDevice::new(true)?))
}

#[test]
#[ignore = "requires a Direct3D 11 hardware adapter"]
fn hardware_handoff_after_worker_wakeup() -> Result<()> {
    let mut acceleration = Acceleration::Idle;
    let waker = Wake::new()?;
    acceleration.start(waker.clone());
    // SAFETY: The wake event remains owned by this thread for the entire bounded wait.
    assert_eq!(unsafe { WaitForSingleObject(*waker.0, 10_000) }, WAIT_OBJECT_0);
    let device = acceleration.take_device().unwrap()?;
    assert!(matches!(acceleration, Acceleration::Done));
    assert!(acceleration.take_device().is_none());
    with_hidden_window(|hwnd| exercise_transfer(hwnd, device))
}

#[derive(Default)]
struct InputScene {
    events: Vec<Event>,
}
impl Application for InputScene {
    fn start(&mut self, _: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
        assert!(cx.drag_threshold() > 0.);
        // SAFETY: The hidden window belongs to this thread. The suggested rectangle lives through the synchronous call.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            let host = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host<InputScene>);
            host.state.queue.borrow_mut().clear();
            for width in 1..=5000 {
                SendMessageW(hwnd, WM_SIZE, Some(WPARAM(0)), Some(LPARAM(width | (100 << 16))));
            }
            assert!(!host.state.overflow.get());
            assert_eq!(host.state.queue.borrow().back(), Some(&Event::Resized { width: 5000, height: 100 }));
            assert_eq!(host.state.queue.borrow().iter().filter(|e| matches!(e, Event::Resized { .. })).count(), 1);
            host.state.send(Event::ScaleChanged(1.));
            SendMessageW(hwnd, WM_SIZE, Some(WPARAM(0)), Some(LPARAM(321)));
            assert!(host.state.queue.borrow().iter().rev().take(3).eq([&Event::Resized { width: 321, height: 0 }, &Event::ScaleChanged(1.), &Event::Resized { width: 5000, height: 100 }]));
            for dpi in [144usize, 192, 96] {
                let area = RECT { left: 20, top: 30, right: 20 + 300 * dpi as i32 / 96, bottom: 30 + 100 * dpi as i32 / 96 };
                SendMessageW(hwnd, WM_DPICHANGED, Some(WPARAM(dpi | (dpi << 16))), Some(LPARAM(std::ptr::from_ref(&area) as isize)));
                let mut actual = RECT::default();
                GetWindowRect(hwnd, &mut actual).unwrap();
                assert_eq!(actual, area);
            }
            SendMessageW(hwnd, WM_MBUTTONDOWN, Some(WPARAM(16)), Some(LPARAM(5)));
            assert_eq!(GetCapture(), hwnd);
            SendMessageW(hwnd, WM_MBUTTONUP, Some(WPARAM(0)), Some(LPARAM(5)));
            assert!(GetCapture().is_invalid());
            SendMessageW(hwnd, WM_MBUTTONDOWN, Some(WPARAM(16)), Some(LPARAM(5)));
            ReleaseCapture().unwrap();
            for (msg, wp, lp) in [(WM_KEYDOWN, VK_LEFT.0 as usize, 1 << 30), (WM_CHAR, 0xd83d, 0), (WM_CHAR, 0xde42, 0), (WM_MOUSEWHEEL, 30 << 16, 0), (WM_IME_STARTCOMPOSITION, 0, 0), (WM_LBUTTONDOWN, 1, 5)] {
                PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(lp)).unwrap();
            }
        }
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if matches!(e, Event::MouseDown { button: MouseButton::Left, .. }) {
            let layout = cx.text_layout("ab\ncd", syntra_gfx::text::FontStyle::new(syntra_gfx::text::FontFamily::Ui, 15., false), 300., 20., None).unwrap();
            assert_eq!(layout.lines().len(), 2);
            cx.capture_pointer(true);
            cx.capture_pointer(true);
            // SAFETY: The test thread owns this window and its mouse capture.
            unsafe {
                let hwnd = GetCapture();
                assert!(!hwnd.is_invalid());
                SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(LPARAM(5)));
                assert!(GetCapture().is_invalid());
                PostMessageW(Some(hwnd), WM_KILLFOCUS, WPARAM(0), LPARAM(0)).unwrap();
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            }
        }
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
        let scales: Vec<_> = self.events.iter().filter_map(|e| if let Event::ScaleChanged(scale) = e { Some(*scale) } else { None }).collect();
        assert!(scales.windows(3).any(|s| s == [1.5, 2., 1.]), "{scales:?}");
        assert!(self.events.iter().any(|e| matches!(e, Event::Key { key: Key::Left, repeat: true, .. })));
        assert!(self.events.contains(&Event::Text("🙂".into())));
        assert!(self.events.contains(&Event::CompositionStart));
        assert!(self.events.iter().any(|e| matches!(e, Event::Wheel { dy: 0.25, precise: false, .. })));
        let at = |predicate: fn(&Event) -> bool| self.events.iter().position(predicate).unwrap();
        assert!(at(|e| matches!(e, Event::MouseDown { button: MouseButton::Left, .. })) < at(|e| matches!(e, Event::MouseUp { button: MouseButton::Left, .. })));
        assert!(self.events.windows(3).any(|events| matches!(events, [Event::MouseUp { button: MouseButton::Middle, .. }, Event::MouseDown { button: MouseButton::Middle, .. }, Event::CaptureLost])), "{:?}", self.events);
        assert!(self.events.windows(2).any(|events| matches!(events, [Event::MouseUp { .. }, Event::CaptureLost])), "{:?}", self.events);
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
            hide_requested: Cell::default(),
            start_maximized: Cell::default(),
            jobs: jobs::Jobs::new()?,
            preferences: Cell::default(),
            hwnd,
            dirty: Cell::default(),
            quit: Cell::default(),
            cursor: Cell::default(),
            modal: Cell::default(),
            queue: RefCell::default(),
            overflow: Cell::default(),
            visible: Cell::default(),
            minimum: (1., 1.),
            surrogate: Cell::default(),
            caption_press: Cell::default(),
            double_press: Cell::default(),
            navigation: Cell::default(),
            releasing_middle: Cell::default(),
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

#[derive(Default)]
struct ModalScene {
    session_end: bool,
    stalled: bool,
    elapsed: Duration,
    armed: bool,
    modal_size: Option<(u32, u32)>,
    observed: bool,
    capture_preserved: bool,
    draft: String,
    saved: Option<Receiver<String>>,
    waker: Option<Arc<dyn Waker>>,
    confirmed: bool,
    before_return: bool,
}

unsafe extern "system" fn simulate_modal_loop(hwnd: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(Some(hwnd), id);
    let host = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host<ModalScene>);
    SetCapture(hwnd);
    let _ = ReleaseCapture();
    SetCapture(hwnd);
    SendMessageW(hwnd, WM_ENTERSIZEMOVE, None, None);
    SendMessageW(hwnd, WM_ENTERMENULOOP, None, None);
    SendMessageW(hwnd, WM_EXITMENULOOP, None, None);
    for width in [340, 380, 420] {
        let _ = SetWindowPos(hwnd, None, 0, 0, width, 240, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
    }
    let size = client_size(hwnd).ok();
    let until = Instant::now() + Duration::from_secs(2);
    while host.app.borrow().modal_size != size && Instant::now() < until {
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(FRAME_TIMER)), None);
        std::thread::sleep(Duration::from_millis(5));
    }
    let observed = size.is_some() && host.app.borrow().modal_size == size;
    host.app.borrow_mut().observed = observed;
    host.app.borrow_mut().capture_preserved = GetCapture() == hwnd;
    SendMessageW(hwnd, WM_EXITSIZEMOVE, None, None);
    let _ = ReleaseCapture();
    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
}

unsafe extern "system" fn simulate_session_end(hwnd: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(Some(hwnd), id);
    let host = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host<ModalScene>);
    SendMessageW(hwnd, WM_QUERYENDSESSION, None, None);
    SendMessageW(hwnd, WM_ENDSESSION, Some(WPARAM(0)), None);
    SendMessageW(hwnd, WM_CHAR, Some(WPARAM('Я' as usize)), None);
    let start = Instant::now();
    SendMessageW(hwnd, WM_ENDSESSION, Some(WPARAM(1)), None);
    host.app.borrow_mut().elapsed = start.elapsed();
    host.app.borrow_mut().before_return = host.state.quit.get();
    syntra_gfx::diagnostics::event("window.after", 0);
    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
}

impl Application for ModalScene {
    fn start(&mut self, waker: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        self.waker = Some(waker);
    }
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        match event {
            Event::Text(text) => self.draft.push_str(&text),
            Event::CaptureLost => cx.capture_pointer(false),
            Event::SessionEnding if self.stalled => {}
            Event::SessionEnding => {
                let draft = self.draft.clone();
                let (tx, rx) = sync_channel(1);
                self.saved = Some(rx);
                let waker = self.waker.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(40));
                    let _ = tx.send(draft);
                    if let Some(waker) = waker {
                        waker.wake();
                    }
                });
            }
            Event::Wake => {
                if let Some(saved) = self.saved.as_ref().and_then(|rx| rx.try_recv().ok()) {
                    self.confirmed = saved == "Я";
                    cx.quit();
                }
            }
            Event::CloseRequested => cx.quit(),
            _ => {}
        }
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        if !self.armed {
            self.armed = true;
            // SAFETY: The one-shot callback runs on the thread that owns the test Host.
            unsafe {
                let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
                assert_ne!(SetTimer(Some(hwnd), 97, 60, Some(if self.session_end { simulate_session_end } else { simulate_modal_loop })), 0);
            }
        } else {
            self.modal_size = Some((info.width as u32, info.height as u32));
        }
        FrameOutcome::default()
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn stop(&mut self) {
        if self.stalled {
            assert!(!self.before_return);
            assert!((Duration::from_secs(2)..Duration::from_secs(3)).contains(&self.elapsed), "{:?}", self.elapsed);
        } else if self.session_end {
            assert!(self.confirmed && self.before_return);
        } else {
            assert!(self.observed);
            assert!(self.capture_preserved);
        }
    }
}

#[test]
fn nested_modal_loop_draws_final_size_and_preserves_native_capture() {
    run(ModalScene::default(), WindowOptions { title: "Modal test".into(), width: 300., height: 100., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
}

#[test]
fn review_session_end_saves_draft_and_marks_clean_before_recorder_finish() {
    use std::fs;
    use syntra_gfx::diagnostics::Recorder;
    const MODE: &str = "SYNTRA_TEST_END_SESSION";
    let Ok(mode) = std::env::var(MODE) else {
        for scenario in ["saved", "timeout"] {
            let result = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", std::thread::current().name().unwrap()]).env(MODE, scenario).output().unwrap();
            assert!(result.status.success(), "{scenario}: {result:?}");
        }
        return;
    };
    let folder = std::env::temp_dir().join(format!("syntra-end-session-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let recorder = Recorder::start(folder.clone()).unwrap();
    run(ModalScene { session_end: true, stalled: mode == "timeout", ..Default::default() }, WindowOptions { title: "Session test".into(), width: 300., height: 100., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
    let path = fs::read_dir(&folder).unwrap().flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|s| s == "log")).unwrap();
    let before = fs::read_to_string(&path).unwrap();
    recorder.finish();
    let after = fs::read_to_string(path).unwrap();
    fs::remove_dir_all(folder).unwrap();
    assert!(before.lines().last().unwrap().contains(" app.shutdown "), "{before}");
    assert!(!before.contains("window.after"));
    assert_eq!(before.contains("session_ending_timeout"), mode == "timeout");
    assert_eq!(before, after);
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
            assert!(gpu.supports_transparency());
            gfx.begin(Color::rgba(0x336699cc));
            gfx.textures.insert(27, 1, 1, vec![255; 4]).unwrap();
            gfx.image(27, syntra_gfx::render::Rect::new(0., 0., 40., 40.));
            gpu.resize(280, 160)?;
            gpu.draw(&mut gfx)?;
            let frame = gpu.replay_presented_frame(&mut gfx)?;
            assert_eq!(frame.rgba[279 * 4 + 3], 204);
            assert_eq!(&frame.rgba[..4], &[255; 4]);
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
    started: bool,
    measuring: bool,
    frames: usize,
    wakes: usize,
    moves: usize,
    settings: Vec<Event>,
}

unsafe extern "system" fn finish_idle(hwnd: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(Some(hwnd), id);
    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
}

pub(super) fn finish_after(milliseconds: u32, id: usize) {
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
        if self.settings.len() < 4 {
            self.settings.push(e.clone());
        }
        match e {
            Event::Wake if self.measuring => {
                self.wakes += 1;
                if self.wakes == 1 {
                    finish_after(120, 31);
                }
            }
            Event::MouseMove { .. } if self.measuring => self.moves += 1,
            Event::CloseRequested => cx.quit(),
            Event::Timer if !self.measuring => self.measuring = true,
            Event::Timer => panic!("unscheduled timer"),
            _ => {}
        }
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        if !self.started {
            self.started = true;
            assert!(matches!(self.settings.as_slice(), [Event::ThemeChanged { .. }, Event::Contrast(_), Event::ReducedMotion(_), Event::WheelStep(_)]));
            finish_after(5000, 32);
        }
        if !self.measuring {
            return FrameOutcome { next: Some(std::time::Duration::from_millis(250)), ime: None };
        }
        self.frames += 1;
        if self.frames == 1 {
            // SAFETY: The one-shot timeout and input are sent only to this test's hidden HWND.
            unsafe {
                let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
                PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(0), LPARAM(1)).unwrap();
            }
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

#[derive(Default)]
struct RestoreScene {
    active: bool,
    blur: bool,
}

impl Application for RestoreScene {
    fn start(&mut self, _: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
        cx.restore_placement(Placement { x: 50, y: 80, width: 720, height: 480, maximized: true, monitor: [0; 2], dpi: 96 });
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if e == Event::CloseRequested {
            let placement = cx.placement().unwrap();
            assert!(placement.maximized);
            assert!(placement.width >= 160 && placement.height >= 100);
            cx.quit();
        }
    }
    fn frame<B: syntra_gfx::text::TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        gfx.begin(Color::rgb(0x303030).alpha(200));
        gfx.request_blur = gfx.supports_blur;
        // SAFETY: The class is registered for the test thread, and the DWM output buffer is a single native enum.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            if IsWindowVisible(hwnd).as_bool() {
                assert!(info.maximized);
                self.active = true;
                if self.blur && gfx.supports_blur {
                    let mut mode = DWMSBT_NONE;
                    DwmGetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &mut mode as *mut _ as _, size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32).unwrap();
                    assert_eq!(mode, DWMSBT_TRANSIENTWINDOW);
                }
                eprintln!("Restored maximized, compositor blur available: {}", gfx.supports_blur);
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            }
            self.blur = gfx.supports_blur;
        }
        FrameOutcome::default()
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn stop(&mut self) {
        assert!(self.active);
    }
}

#[test]
fn editor_feedback_native_maximized_first_show_preserves_normal_bounds() {
    let options = WindowOptions { title: "Restore test".into(), width: 780., height: 520., min_width: 100., min_height: 100., placement: None, visible: true };
    run(RestoreScene::default(), options).unwrap();
}

#[test]
fn explicit_alpha_survives_disabled_system_effects_and_honors_contrast() {
    with_hidden_window(|hwnd| {
        let mut gfx = Gfx::with_mask_atlas(DWriteText::new()?, INITIAL_ATLAS);
        let prefs = Preferences::read();
        for warp in [true, false] {
            let device = match D3dDevice::new(warp) {
                Ok(device) => device,
                Err(_) if !warp => continue,
                Err(error) => return Err(error),
            };
            let mut gpu = D3dRenderer::new(&device, hwnd, (320, 200), INITIAL_ATLAS)?;
            eprintln!("{} · composition={} · system_effects={} · contrast={}", gpu.renderer_name(), gpu.supports_transparency(), prefs.system_effects, prefs.contrast);
            let custom = Preferences { contrast: false, system_effects: false, ..prefs };
            composition(&mut gfx, Some(custom), gpu.supports_transparency(), true, true);
            assert!(gfx.supports_transparency && !gfx.supports_blur && !gfx.supports_regional_blur);
            for alpha in [255, 173, 255] {
                gfx.begin(Color::rgba(0));
                gfx.dl.rect(syntra_gfx::render::Rect::new(0., 0., 320., 200.), Color::rgb(0x282828).alpha(alpha));
                gfx.dl.rect(syntra_gfx::render::Rect::new(0., 0., 40., 40.), Color::rgb(0xffffff));
                gpu.draw(&mut gfx)?;
                let frame = gpu.replay_presented_frame(&mut gfx)?;
                assert_eq!(frame.rgba[3], 255);
                assert_eq!(frame.rgba[4 * 100 + 3], alpha);
            }
            composition(&mut gfx, Some(Preferences { contrast: true, system_effects: true, ..prefs }), true, true, true);
            assert!(!gfx.supports_transparency && !gfx.supports_blur && !gfx.supports_regional_blur);
            composition(&mut gfx, Some(custom), false, true, true);
            assert!(!gfx.supports_transparency);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "samples two test-owned windows on an interactive desktop"]
fn verify_live_composition_over_known_background() -> Result<()> {
    use syntra_gfx::render::Rect;
    // SAFETY: Both windows and the STA are owned by this test thread. Pixel reads are restricted to its own client area.
    unsafe {
        OleInitialize(None)?;
        let _apartment = Apartment;
        let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let open = |owner| CreateWindowExW(style, windows::core::w!("BUTTON"), None, WS_POPUP, 40, 40, 128, 64, owner, None, None, None);
        let back = open(None)?;
        let front = open(Some(back))?;
        let device = D3dDevice::new(true)?;
        let mut gfx = Gfx::with_mask_atlas(DWriteText::new()?, INITIAL_ATLAS);
        let mut base = D3dRenderer::new(&device, back, (128, 64), INITIAL_ATLAS)?;
        let mut layer = D3dRenderer::new(&device, front, (128, 64), INITIAL_ATLAS)?;
        assert!(layer.supports_transparency());
        composition(&mut gfx, Some(Preferences::read()), layer.supports_transparency(), true, true);
        assert!(gfx.supports_transparency);
        gfx.begin(Color::rgb(0xFFFFFF));
        base.draw(&mut gfx)?;
        let mut samples = Vec::new();
        for opacity in [255, 170, 255] {
            gfx.begin(Color::rgba(0));
            gfx.dl.rect(Rect::new(0., 0., 128., 64.), Color::rgb(0x000000).alpha(opacity));
            gfx.dl.rect(Rect::new(0., 0., 64., 64.), Color::rgb(0xdddddd));
            layer.draw(&mut gfx)?;
            if samples.is_empty() {
                let _ = ShowWindow(back, SW_SHOWNOACTIVATE);
                let _ = ShowWindow(front, SW_SHOWNOACTIVATE);
            }
            DwmFlush()?;
            DwmFlush()?;
            let mut read = |x| {
                let mut point = POINT { x, y: 32 };
                assert!(ClientToScreen(front, &mut point).as_bool());
                assert_eq!(WindowFromPoint(point), front);
                let dc = GetDC(None);
                let value = GetPixel(dc, point.x, point.y).0;
                ReleaseDC(None, dc);
                assert_ne!(value, u32::MAX);
                samples.push(value as u8);
            };
            read(32);
            read(96);
        }
        drop(layer);
        drop(base);
        DestroyWindow(front)?;
        DestroyWindow(back)?;
        eprintln!("foreground and backdrop samples {samples:?}");
        assert!(samples[0].abs_diff(samples[2]) < 4 && samples[0].abs_diff(samples[4]) < 4);
        assert!(samples[3] > samples[1] + 35 && samples[3] > samples[5] + 35);
        Ok(())
    }
}
