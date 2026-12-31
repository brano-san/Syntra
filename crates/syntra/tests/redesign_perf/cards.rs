use super::*;
use syntra_core::{
    event::*,
    ids::*,
    layout::{Layout, LayoutState, Node, Pane, Tab},
    records::*,
    session::SessionState,
    target::{Target, TargetPath},
};
use syntra_gfx::input::MouseButton;
use syntra_ui::{
    effect::{Snapshot, StoredSession},
    model::ProviderSetup,
};

fn dashboard(language: Language, theme: ThemeChoice, all_states: bool) -> Scene {
    workspace_scene(language, theme, all_states, false).0
}

fn workspace_scene(language: Language, theme: ThemeChoice, all_states: bool, stream: bool) -> (Scene, Vec<(SessionId, ConnectionId, SessionState)>) {
    let count = if all_states { 6 } else { 4 };
    let tabs = (1..=count).map(|i| Tab { id: TabId(i), session: Some(SessionId(i)), pinned: false }).collect();
    let node = Node::Pane(Pane { id: PaneId(1), active: Some(TabId(1)), tabs });
    let layout = Layout::try_from(LayoutState { root: Some(node), focused: Some(PaneId(1)), ..Default::default() }).unwrap();
    let mut streams = vec![];
    let mut layout = layout;
    if stream {
        for i in 2..=count {
            layout.place_session(SessionId(i), false, syntra_core::layout::Destination::Root { side: syntra_core::layout::Side::Right }).unwrap();
        }
    }
    let settings = Settings { language, theme, ..Default::default() };
    let mut snapshot = Snapshot { settings, layout: Some(layout), targets: vec![Target::Local], ..Default::default() };
    let mut batches = vec![];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let names = ["Atlas", "Relay", "Harbor", "Beacon", "Orchard", "Kyoto"];
    let titles = if language == Language::Russian {
        ["Проверка сборки", "Документация", "Аудит изменений", "Установка пакетов", "Импорт данных", "Отчёт"]
    } else {
        ["Build check", "Documentation", "Code review", "Install packages", "Import data", "Report"]
    };
    for n in 1..=count {
        let session = SessionId(n);
        let project = ProjectId(n);
        let workspace = WorkspaceId(n);
        let name = names[n as usize - 1];
        let root = TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() };
        snapshot.projects.push(Project { id: project, name: name.into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: n as i64 });
        let mut meta = SessionMeta {
            history: Default::default(),
            id: session,
            project,
            workspace,
            root,
            facts: None,
            provider: ProviderKind::Codex,
            external_id: Some(NativeId::unique()),
            title: titles[n as usize - 1].into(),
            titled_by_user: true,
            settings: Default::default(),
            pinned: false,
            archived: false,
            created_ms: now - 900_000,
            active_ms: now - 684_000 / n as i64,
        };
        meta.settings.fast = true;
        let connection = ConnectionId::fresh();
        let mut state = SessionState::new(session, Default::default());
        state.connecting(connection);
        let mut emit = |event| assert!(state.apply(SessionEvent { session, connection, at_ms: meta.active_ms, scope: Scope::Foreground, event }));
        emit(AgentEvent::Ready(SessionReady {
            external_id: meta.external_id.clone().unwrap(),
            cwd: meta.root.path.to_string(),
            settings: meta.settings.clone(),
            executable: None,
            provider_version: None,
            capabilities: Capabilities { interrupt: true, ..Default::default() },
        }));
        emit(AgentEvent::UserMessage { key: "request".into(), text: meta.title.clone().into(), steering: false });
        emit(AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });
        if stream {
            emit(AgentEvent::TextDelta { key: "response".into(), text: "Начинаю проверку.\n\n".into() });
        } else if n <= 3 {
            let op = Operation {
                kind: [OperationKind::Command, OperationKind::Read, OperationKind::SpawnAgent][n as usize - 1],
                title: "op".into(),
                invocation: (n == 1).then_some(Invocation::CommandLine),
                input: (n == 1).then(|| r#""C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "cargo test""#.into()),
                cwd: None,
                paths: if n == 2 { vec![format!("C:/work/{name}/README.md")] } else { vec![] },
                background: false,
            };
            emit(AgentEvent::OperationStarted { key: "op".into(), operation: op });
        } else if n == 4 {
            emit(AgentEvent::ApprovalRequested(ApprovalRequest {
                id: ApprovalId { connection, serial: 1 },
                operation: None,
                blocking: true,
                subject: ApprovalSubject::Command { command: "npm install".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] },
                reason: None,
                options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }],
            }));
        } else {
            if n == 6 {
                emit(AgentEvent::TextFinished { key: "answer".into(), text: "Done".into() });
            }
            emit(AgentEvent::TurnEnded { turn: "turn".into(), outcome: if n == 5 { TurnOutcome::Failed { message: "test".into() } } else { TurnOutcome::Completed } });
        }
        batches.push(state.take_batch().unwrap());
        if stream {
            streams.push((session, connection, state));
        }
        snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    }
    let mut scene = Scene(App::new(false), None, None);
    scene.0.update(Update::Loaded(Box::new(snapshot)));
    let model = ModelInfo {
        aliases: vec![],
        unavailable: false,
        id: "astra".into(),
        label: "GPT-6.3 Astra".into(),
        description: String::new(),
        efforts: ["low", "medium", "high", "xhigh", "max"].map(String::from).to_vec(),
        default_effort: Some("high".into()),
        supports_fast: true,
        is_default: true,
    };
    scene.0.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: ProviderSetup::Ready { executable: "demo".into(), version: None, models: vec![model], capabilities: Capabilities::default() } });
    for b in batches {
        scene.0.update(Update::Session(b));
    }
    (scene, streams)
}

#[test]
#[ignore = "Windows D3D11 streaming workload"]
fn six_streams() {
    let (mut scene, mut streams) = workspace_scene(Language::Russian, ThemeChoice::Dark, true, true);
    let mut screen = Offscreen::new(1920, 1080, 1., false).unwrap();
    frame(&mut scene, &mut screen);
    assert_eq!(scene.accessibility().unwrap().nodes.iter().filter(|n| n.role == Role::TabList).count(), 6);
    let start = Instant::now();
    let mut times = vec![];
    for i in 1..=120 {
        let at = Instant::now();
        for (session, connection, state) in &mut streams {
            let text = ["Тест ", "выполнен", " успешно", ". ", "Перехожу ", "к следующей ", "проверке.\n\n"][i % 7];
            assert!(state.apply(SessionEvent { session: *session, connection: *connection, at_ms: 1_900_000_000_000 + i as i64, scope: Scope::Foreground, event: AgentEvent::TextDelta { key: "response".into(), text: text.into() } }));
            scene.0.update(Update::Session(state.take_batch().unwrap()));
        }
        scene.1 = Some(start + Duration::from_millis(i as u64 * 16));
        frame(&mut scene, &mut screen);
        times.push(at.elapsed().as_secs_f64() * 1000.);
    }
    times.sort_by(f64::total_cmp);
    println!("six_streams frames=120 p50_ms={:.3} p95_ms={:.3} max_ms={:.3}", times[59], times[113], times[119]);
    shot(&mut screen, "six-streams", 1920, 1080);
}

fn shot(screen: &mut Offscreen, name: &str, width: u32, height: u32) {
    if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        stage::png(std::fs::File::create(path).unwrap(), width, height, &screen.capture().unwrap().rgba);
    }
}

fn sample(screen: &mut Offscreen, name: &str, (x, y, w, h): (u32, u32, u32, u32), stride: u32) {
    let Some(dir) = env::var_os("SYNTRA_SHOTS") else { return };
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    let image = screen.capture().unwrap();
    let left = x as usize * 4;
    let right = left + w as usize * 4;
    let strip = image.rgba.chunks_exact(stride as usize * 4).skip(y as usize).take(h as usize).flat_map(|row| row[left..right].iter().copied()).collect::<Vec<_>>();
    stage::png(std::fs::File::create(path).unwrap(), w, h, &strip);
}

#[test]
#[ignore = "Windows D3D11 inspection at five scales"]
fn cards_and_selector() {
    for dpi in [100, 125, 150, 175, 200] {
        let k = dpi as f32 / 100.;
        let (w, h) = (1280 * dpi / 100, 920 * dpi / 100);
        let mut screen = Offscreen::new(w, h, k, false).unwrap();
        let ru = dpi != 125;
        let mut scene = dashboard(if ru { Language::Russian } else { Language::English }, if ru { ThemeChoice::Dark } else { ThemeChoice::Light }, dpi == 150);
        let mut desk = stage::Desk::default();
        let start = Instant::now();
        for ms in [0, 32, 200, 360, 480, 630, 750, 900] {
            scene.1 = Some(start + Duration::from_millis(ms));
            frame(&mut scene, &mut screen);
            if dpi == 100 && ms >= 200 {
                let tree = scene.accessibility().unwrap();
                if let Some(card) = tree.nodes.iter().find(|n| n.role == Role::Button && n.name.starts_with("Проверка сборки")) {
                    let r = card.bounds;
                    sample(&mut screen, &format!("card-{ms}"), (r.x as u32, r.y as u32, r.w as u32, r.h as u32), w);
                }
            }
        }
        shot(&mut screen, &format!("working-{dpi}"), w, h);
        let tree = scene.accessibility().unwrap();
        let anchor = tree.nodes.iter().find(|n| n.role == Role::Button && n.name.starts_with(if ru { "Модель ·" } else { "Model ·" })).unwrap().id;
        scene.event(Event::A11yInvoke(anchor), &mut desk);
        for ms in [910, 980, 1210] {
            scene.1 = Some(start + Duration::from_millis(ms));
            frame(&mut scene, &mut screen);
        }
        shot(&mut screen, &format!("selector-{dpi}"), w, h);
        let tree = scene.accessibility().unwrap();
        let fast = tree.nodes.iter().find(|n| n.role == Role::ToggleButton && n.name.contains("Fast")).unwrap();
        assert!(fast.enabled);
        let (x, y) = (fast.bounds.x + 16. * k, fast.bounds.y + 16. * k);
        sample(&mut screen, &format!("picker-{dpi}"), ((x - 30. * k) as u32, (y - 28. * k) as u32, (300. * k) as u32, (146. * k) as u32), w);
        for (ms, dx, tag) in [(1300, 0., "hover"), (1540, 43., "exit")] {
            scene.event(Event::MouseMove { x: x + dx * k, y, mods: Mods::NONE }, &mut desk);
            scene.1 = Some(start + Duration::from_millis(ms));
            frame(&mut scene, &mut screen);
            for delay in [15, 35, 75, 165] {
                scene.1 = Some(start + Duration::from_millis(ms + delay));
                frame(&mut scene, &mut screen);
                if dpi == 100 {
                    sample(&mut screen, &format!("fast-{tag}-{delay}"), (x as u32 - 20, y as u32 - 20, 40, 40), w);
                }
            }
            if dpi == 100 {
                shot(&mut screen, &format!("selector-{tag}"), w, h);
            }
        }
        scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
        frame(&mut scene, &mut screen);
        scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
        for ms in [1800, 2040] {
            scene.1 = Some(start + Duration::from_millis(ms));
            frame(&mut scene, &mut screen);
        }
        if dpi == 100 {
            shot(&mut screen, "selector-off", w, h);
        }
    }
}

fn invoke(scene: &mut Scene, desk: &mut stage::Desk, role: Role, name: &str) {
    let tree = scene.accessibility().unwrap();
    let node = tree.nodes.iter().find(|n| n.role == role && n.name == name).unwrap_or_else(|| panic!("{name} {:?}", tree.nodes.iter().filter(|n| n.role == role).map(|n| &n.name).collect::<Vec<_>>()));
    let (x, y) = (node.bounds.x + node.bounds.w / 2., node.bounds.y + node.bounds.h / 2.);
    scene.event(Event::MouseMove { x, y, mods: Mods::NONE }, desk);
    scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, desk);
    scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, desk);
}

#[test]
#[ignore = "D3D11 active chats menu, settings and overflow"]
fn active_menu() {
    for dpi in [100, 125, 150, 175, 200] {
        let scale = dpi as f32 / 100.;
        let (w, h) = (1280 * dpi / 100, if dpi == 175 { 560 } else { 920 } * dpi / 100);
        let mut screen = Offscreen::new(w, h, scale, false).unwrap();
        let ru = dpi != 125;
        let mut desk = stage::Desk::default();
        let mut scene = dashboard(if ru { Language::Russian } else { Language::English }, if ru { ThemeChoice::Dark } else { ThemeChoice::Light }, false);
        scene.event(Event::ReducedMotion(true), &mut desk);
        for _ in 0..4 {
            frame(&mut scene, &mut screen);
        }
        let menu = if ru { "Настроить раздел «В работе»" } else { "Working section options" };
        shot(&mut screen, &format!("active-{dpi}"), w, h);
        invoke(&mut scene, &mut desk, Role::Button, menu);
        frame(&mut scene, &mut screen);
        shot(&mut screen, &format!("options-{dpi}"), w, h);
        invoke(&mut scene, &mut desk, Role::MenuItem, if ru { "Показывать чатов" } else { "Visible chats" });
        frame(&mut scene, &mut screen);
        let tree = scene.accessibility().unwrap();
        assert!(tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name == "6" && n.mark == Some(syntra_gfx::a11y::Mark::Choice(true))));
        shot(&mut screen, &format!("count-{dpi}"), w, h);
        invoke(&mut scene, &mut desk, Role::MenuItem, "2");
        frame(&mut scene, &mut screen);
        shot(&mut screen, &format!("limited-{dpi}"), w, h);
        if dpi != 175 {
            invoke(&mut scene, &mut desk, Role::Button, if ru { "Ещё 2 чата" } else { "2 more chats" });
            frame(&mut scene, &mut screen);
            shot(&mut screen, &format!("all-active-{dpi}"), w, h);
            assert!(stage::has(&scene.accessibility().unwrap(), Role::MenuItem, if ru { "Установка пакетов" } else { "Install packages" }));
        }
    }
}

#[test]
#[ignore = "D3D11 middle-button autoscroll over a million words"]
fn active_scroll() {
    let (mut scene, updates) = fixture::workspace(Case::Scroll(1_000_000));
    let mut screen = Offscreen::new(1920, 1080, 1., false).unwrap();
    let mut desk = stage::Desk::default();
    frame(&mut scene, &mut screen);
    for update in updates {
        scene.0.update(update);
    }
    for _ in 0..8 {
        frame(&mut scene, &mut screen);
    }
    let (x, y) = (720., 480.);
    let mods = Mods::NONE;
    let button = MouseButton::Middle;
    scene.event(Event::Wheel { x, y, dx: 0., dy: 40., precise: true, mods }, &mut desk);
    frame(&mut scene, &mut screen);
    scene.event(Event::MouseDown { x, y, button, clicks: 1, mods }, &mut desk);
    scene.event(Event::MouseUp { x, y, button, mods }, &mut desk);
    let start = Instant::now();
    let mut samples = Vec::new();
    let mut previous = Vec::new();
    let mut changes = 0;
    let mut blanks = 0;
    for i in 0..180 {
        scene.1 = Some(start + Duration::from_secs_f64(f64::from(i) / 144.));
        let offset = match i {
            0 => Some(-345.),
            96 => Some(270.),
            160 => Some(1.),
            _ => None,
        };
        if let Some(d) = offset {
            scene.event(Event::MouseMove { x: x + 120., y: y + d, mods }, &mut desk);
        }
        let (_, t) = frame(&mut scene, &mut screen);
        samples.push(t[2]);
        let capture = screen.capture().unwrap();
        let mut gap = 0;
        let mut max_gap = 0;
        let mut data = Vec::new();
        for row in capture.rgba.as_chunks::<{ 1920 * 4 }>().0.iter().skip(128).take(670) {
            let text = &row[452 * 4..680 * 4];
            data.extend_from_slice(text);
            if row[920 * 4] != 43 || row[452 * 4..940 * 4].as_chunks::<4>().0.iter().any(|p| p[1] > 126) {
                gap = 0;
            } else {
                gap += 1;
                max_gap = max_gap.max(gap);
            }
        }
        if i > 0 && data != previous {
            changes += 1;
        }
        if i >= 162 {
            assert!(data == previous, "dead zone drift");
        }
        previous = data;
        blanks += usize::from(max_gap > 100);
        if matches!(i, 0 | 29 | 62 | 117 | 171) {
            shot(&mut screen, &format!("autoscroll-{i}"), 1920, 1080);
        }
    }
    samples.sort_by(f64::total_cmp);
    println!("autoscroll frames=180 changes={changes} blanks={blanks} p50_ms={:.3} p95_ms={:.3} max_ms={:.3} over_16ms={}", samples[89], samples[170], samples[179], samples.iter().filter(|&&ms| ms > 16.67).count());
    assert_eq!(blanks, 0);
    assert!(changes > 130);
    scene.event(Event::MouseDown { x, y, button, clicks: 1, mods }, &mut desk);
    scene.event(Event::MouseUp { x, y, button, mods }, &mut desk);
    frame(&mut scene, &mut screen);
    shot(&mut screen, "autoscroll-stop", 1920, 1080);
}

#[test]
#[ignore = "D3D11 external screenshot and completed chat"]
fn screenshot_and_completed_chat() {
    use syntra_core::document::BlockMeta;
    use syntra_core::session::{Batch, Change, SessionStatus};
    use syntra_core::transcript::{Block, BlockId, Body, Patch};
    let (w, h) = (1280, 800);
    let mut screen = Offscreen::new(w, h, 1., false).unwrap();
    let (mut scene, _) = fixture::workspace(Case::Opaque);
    let mut desk = stage::Desk::default();
    scene.event(Event::ReducedMotion(true), &mut desk);
    let path = "D:/screenshots/notice-1400-offer.png";
    let file = TargetPath { target: Target::Local, path: path.into() };
    let text = format!("![Update notification]({path})\n\n[Release notes](D:/screenshots/notice-1400-notes.png)");
    let block = Arc::new(Block { id: BlockId(0), revision: 1, at_ms: 0, body: Body::Assistant { key: "image".into(), text, complete: true, summary: None, duration_ms: None } });
    let changes = [
        Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } },
        Change::Status(Box::new(SessionStatus { finished_turns: 1, last_outcome: Some(TurnOutcome::Completed), last_finished_turn: Some("review".into()), ..Default::default() })),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        scene.0.update(Update::Session(Batch { session: SessionId(1 + i as u64), from: 0, through: 1, changes: Arc::new(vec![change]) }));
    }
    for _ in 0..3 {
        frame(&mut scene, &mut screen);
    }
    let image_key = |scene: &mut Scene, expected: &str| {
        scene
            .0
            .take_effects()
            .into_iter()
            .find_map(|e| match e {
                Effect::DecodeImage { key, base, source: ImageSource::Path(p), .. } if p == path && base == expected => Some(key),
                _ => None,
            })
            .unwrap()
    };
    let key = image_key(&mut scene, "C:/work/Atlas");
    scene.0.update(Update::ExternalImage { key, file: file.clone() });
    frame(&mut scene, &mut screen);
    let tree = scene.accessibility().unwrap();
    assert!(stage::has(&tree, Role::Button, "Working  0"));
    assert!(!tree.nodes.iter().any(|n| n.name.starts_with("Done ·")));
    shot(&mut screen, "chat-screenshot", w, h);
    invoke(&mut scene, &mut desk, Role::Button, "View image");
    let key = image_key(&mut scene, "C:/work/Atlas");
    scene.0.update(Update::ExternalImage { key, file });
    frame(&mut scene, &mut screen);
    assert_eq!(image_key(&mut scene, path), key);
    if let Some(source) = env::var_os("SYNTRA_TEST_SCREENSHOT") {
        let bytes = std::fs::read(source).unwrap();
        let image = syntra::runtime::decode_image(&bytes, u32::MAX).unwrap();
        scene.0.update(Update::Image { key, image: Ok(image) });
        frame(&mut scene, &mut screen);
        assert!(scene.accessibility().unwrap().nodes.iter().any(|n| n.role == Role::Image));
        shot(&mut screen, "chat-gallery", w, h);
    }
}
