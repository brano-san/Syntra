use super::*;
use melro_gfx::a11y::Tree;

#[derive(Default)]
struct InputScene {
    events: Vec<Event>,
}
impl Application for InputScene {
    fn start(&mut self, _: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
        assert!(cx.drag_threshold() > 0.);
        // SAFETY: Messages are posted to this thread's own hidden test window without borrowed payloads.
        unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Melro-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            for (msg, wp, lp) in [(WM_KEYDOWN, VK_LEFT.0 as usize, 1 << 30), (WM_CHAR, 0xd83d, 0), (WM_CHAR, 0xde42, 0), (WM_MOUSEWHEEL, 30 << 16, 0), (WM_LBUTTONDOWN, 1, 5), (WM_LBUTTONUP, 0, 5), (WM_CLOSE, 0, 0)] {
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
    fn frame<B: melro_gfx::text::TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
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
        let shared = Rc::new(Shared { hwnd, dirty: Cell::default(), quit: Cell::default(), cursor: Cell::default(), queue: RefCell::default(), overflow: Cell::default(), minimum: (1., 1.), surrogate: Cell::default(), access: RefCell::default(), ime: Cell::default() });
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
        let mut gpu = renderer(hwnd, (300, 200))?;
        for i in 0..2 {
            if i == 1 {
                gpu.detach();
                gpu = renderer(hwnd, (300, 200))?;
                assert_eq!(gfx.device_lost(), &[27]);
                assert!(gfx.textures.get(27).is_none());
            }
            gfx.begin(Color::rgb(0x336699));
            gfx.textures.insert(27, 1, 1, vec![255; 4]).unwrap();
            gfx.image(27, melro_gfx::render::Rect::new(0., 0., 40., 40.));
            gpu.resize(280, 160)?;
            gpu.draw(&mut gfx)?;
        }
        drop(gpu);
        DestroyWindow(hwnd)?;
    }
    Ok(())
}
