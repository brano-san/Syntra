use super::*;
use preferences::{FieldKind, Select};
use syntra_core::records::QwenDaemonMode;

const QWEN: ProviderKind = ProviderKind::Qwen;
const DAEMON: Select = Select::Provider(FieldKind::QwenDaemon);

fn settings(language: Language) -> App {
    let mut app = scene(0);
    app.settings.language = language;
    app.settings.reduce_motion = true;
    app.settings.acp.insert(AcpAgent::Qwen);
    let mut setup = model_setup("Qwen");
    if let ProviderSetup::Ready { models, version, executable, .. } = &mut setup {
        *version = Some("0.36.0".into());
        *executable = "C:/Tools/qwen.cmd".into();
        for model in models {
            model.efforts.clear();
            model.default_effort = None;
        }
    }
    app.setup.insert((QWEN, Target::Local, None), setup);
    app.manage_providers();
    app.setting(Setting::InspectHost(QWEN, 0));
    app.setting(Setting::ProviderDiagnostics);
    app
}

#[test]
fn qwen_keeps_the_legacy_id_and_explicit_defaults_without_duplicate_entries() {
    let old = r#"{"acp":["qwen","kimi"],"preferred":"qwen","provider_paths":[["qwen","local","/opt/qwen"]],"provider_defaults":{"qwen":{"model":{"id":"local"},"effort":"medium"}},"default_access":"full"}"#;
    let mut settings: Settings = serde_json::from_str(old).unwrap();
    for _ in 0..2 {
        assert_eq!(settings.preferred_provider(), Some(QWEN));
        assert_eq!(settings.provider_path(QWEN, &Target::Local), Some("/opt/qwen"));
        assert_eq!(settings.enabled_providers().filter(|p| *p == QWEN).count(), 1);
        assert_eq!(settings.qwen_daemon, QwenDaemonMode::Auto);
        let next = settings.for_new_chat(QWEN, &[]);
        assert_eq!(next.permissions, PermissionMode::Ask);
        assert_eq!(next.model.as_deref(), Some("local"));
        assert_eq!(next.effort.as_deref(), Some("medium"));
        assert!(next.awaiting_catalog);
        settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    }
    assert_eq!(serde_json::to_string(&QWEN).unwrap(), r#""qwen""#);
    assert!(QWEN.managed_cli() && !QWEN.uses_acp());
    assert_eq!(ProviderKind::all_providers().filter(|p| *p == QWEN).count(), 1);
    let mut app = scene(0);
    app.manage_providers();
    let action = Action::Setting(Setting::Inspect(QWEN));
    let items = &app.popup.as_ref().unwrap().entries;
    let matches: Vec<_> = items.iter().filter(|item| item.action == action).collect();
    assert_eq!(matches.len(), 1);
    assert!(matches[0].detail.contains("HTTP + SSE"));
    assert_eq!(matches[0].detail.contains("Preview"), !cfg!(windows));
    app.setting(Setting::Catalog);
    assert!(!app.popup.as_ref().unwrap().entries.iter().any(|item| item.action == action));
}

#[test]
fn qwen_setup_uses_a_scoped_terminal_and_persists_safe_daemon_modes_from_the_keyboard() {
    for (language, scale, width) in [(Language::English, 1., 1120.), (Language::Russian, 1.25, 840.), (Language::Russian, 1.5, 400.)] {
        let mut app = settings(language);
        let mut gfx = Gfx::new(TestText, 1024);
        let draw = |app: &mut App, gfx: &mut Gfx<TestText>| {
            apply_all(app);
            app.frame(gfx, FrameInfo { scale, ..info(width * scale, 930. * scale) });
        };
        draw(&mut app, &mut gfx);
        let rows = &app.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|row| row.detail.contains("qwen serve 0.36.0")));
        assert!(rows.iter().any(|row| matches!(&row.action, Action::Authenticate(scope, AuthMethod::Terminal) if scope.provider == QWEN && scope.target == Target::Local) && row.detail.contains("/auth")));
        assert!(!rows.iter().any(|row| row.action == Action::Setting(Setting::Menu(Select::Provider(FieldKind::Effort(QWEN))))));
        assert!(rows.iter().any(|row| row.action == Action::Setting(Setting::Menu(DAEMON))));
        app.take_effects();
        let mut cx = Window::default();
        app.setting(Setting::Menu(DAEMON));
        draw(&mut app, &mut gfx);
        key(&mut app, &mut cx, Key::Down, Mods::NONE);
        key(&mut app, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(app.settings.qwen_daemon, QwenDaemonMode::Managed);
        assert!(app.take_effects().iter().any(|effect| matches!(effect, Effect::RecheckProvider { provider: QWEN, target: Target::Local })));
        app.update(Update::Setup { provider: QWEN, target: Target::Local, login: None, setup: model_setup("Qwen") });
        apply_all(&mut app);
        app.setting(Setting::Menu(DAEMON));
        draw(&mut app, &mut gfx);
        key(&mut app, &mut cx, Key::Down, Mods::NONE);
        key(&mut app, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(app.settings.qwen_daemon, QwenDaemonMode::Existing);
        assert!(app.take_effects().iter().any(|effect| matches!(effect, Effect::RecheckProvider { provider: QWEN, target: Target::Local })));
    }
}

#[test]
fn qwen_scoped_browser_access_and_inventory_require_current_probe() {
    let mut app = settings(Language::English);
    let scope = QuotaScope { provider: QWEN, target: Target::Local, login: None };
    let browser = |app: &App| app.sign_in_rows(&scope).iter().any(|row| matches!(row.action, Action::Authenticate(_, AuthMethod::Browser)));
    assert!(!browser(&app));
    app.update(Update::QwenInventory { scope: scope.clone(), inventory: syntra_core::records::QwenInventory { browser: true, tools: Some(vec!["read_file".into()]), ..Default::default() } });
    apply_all(&mut app);
    assert!(browser(&app));
    assert!(app.qwen_inventory_rows(&scope).iter().any(|row| row.detail.contains("read_file")));
    assert!(app.qwen_inventory_rows(&QuotaScope { target: Target::wsl("guid", "Ubuntu", "dev"), ..scope.clone() }).is_empty());
    app.settings.qwen_daemon = QwenDaemonMode::Existing;
    assert!(!browser(&app));
    app.update(Update::Setup { provider: QWEN, target: Target::Local, login: None, setup: ProviderSetup::Checking });
    apply_all(&mut app);
    assert!(app.qwen_inventory_rows(&scope).is_empty());
}

#[test]
fn qwen_only_offers_advertised_plan_and_never_grants_full_access() {
    let mut app = scene(1);
    let id = app.current().unwrap();
    app.settings.acp.insert(AcpAgent::Qwen);
    app.chats.get_mut(&id).unwrap().meta.provider = QWEN;
    for plan in [false, true] {
        if plan {
            app.chats.get_mut(&id).unwrap().status.acp_modes.push(PermissionMode::Plan);
        }
        app.show(Panel::Select(id, Selector::Permission), Rect::default());
        frame(&mut app, 360.);
        let entries = &app.popup.as_ref().unwrap().entries;
        assert_eq!(entries.iter().any(|row| row.action == Action::Pick(id, Choice::Permission(PermissionMode::Plan))), plan);
        assert!(!entries.iter().any(|row| row.action == Action::Open(Panel::FullAccess(id))));
        assert!(entries.iter().any(|row| row.name == app.lang().provider_permission(ProviderKind::Qwen, PermissionMode::Ask)));
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Windows Qwen Code settings gallery"]
fn qwen_settings_gallery() {
    use syntra_gfx::shell::{Application, Waker};
    struct Gallery(App);
    impl Application for Gallery {
        fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
        fn stop(&mut self) {}
        fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
            self.0.event(event, cx)
        }
        fn hit_area(&self, x: f32, y: f32) -> HitArea {
            self.0.hit_area(x, y)
        }
        fn accessibility(&mut self) -> Option<Tree> {
            self.0.accessibility()
        }
        fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
            self.0.frame(gfx, info)
        }
    }
    let dir = std::env::var_os("SYNTRA_SHOTS").map(std::path::PathBuf::from);
    for (file, language, scale, width) in [("qwen-en-100", Language::English, 1., 1140.), ("qwen-ru-125", Language::Russian, 1.25, 900.), ("qwen-ru-150", Language::Russian, 1.5, 410.)] {
        let mut app = settings(language);
        app.update(Update::QwenInventory {
            scope: QuotaScope { provider: QWEN, target: Target::Local, login: None },
            inventory: syntra_core::records::QwenInventory { browser: true, tools: Some(vec!["read_file".into(), "write_file".into()]), skills: Some(vec!["review".into()]), ..Default::default() },
        });
        apply_all(&mut app);
        let mut gallery = Gallery(app);
        let w = (width * scale) as u32;
        let h = (920. * scale) as u32;
        let frame = syntra_windows::render_offscreen(&mut gallery, w, h, scale, false).unwrap();
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir).unwrap();
            let mut png = png::Encoder::new(std::fs::File::create(dir.join(format!("{file}.png"))).unwrap(), w, h);
            png.set_color(png::ColorType::Rgba);
            png.set_depth(png::BitDepth::Eight);
            png.write_header().unwrap().write_image_data(&frame.rgba).unwrap();
        }
        let tree = gallery.accessibility().unwrap();
        assert!(tree.nodes.iter().any(|node| node.name.contains("Qwen Code") && node.bounds.right() <= w as f32 + 1.));
    }
}
