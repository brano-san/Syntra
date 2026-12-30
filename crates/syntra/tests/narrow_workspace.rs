#![allow(clippy::unwrap_used)]
mod stage;
use std::{sync::Arc, time::Instant};
use syntra_core::{
    command::{PermissionMode, ProviderSettings},
    event::*,
    git::GitStats,
    ids::*,
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    records::*,
    session::SessionState,
    target::{Target, TargetPath},
};
use syntra_gfx::{
    a11y::{Role, Tree},
    input::{Event, HitArea, Mods, MouseButton},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use syntra_ui::{
    App,
    effect::{Effect, Snapshot, StoredSession, Update},
};
#[cfg(windows)]
use syntra_windows::Offscreen;
#[cfg(target_os = "linux")]
use syntra_linux::Offscreen;

struct Scene(App, f32, Option<Update>);

impl Application for Scene {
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
        self.0.frame(gfx, FrameInfo { width: self.1, maximized: true, ..info })
    }
}

fn fixture(sidebar_open: bool, theme: ThemeChoice, text_scale: f32, extra: bool, restored: Option<Layout>) -> Scene {
    history_fixture(sidebar_open, theme, text_scale, extra, restored, false, 0)
}

fn history_fixture(sidebar_open: bool, theme: ThemeChoice, text_scale: f32, extra: bool, restored: Option<Layout>, progress: bool, history: usize) -> Scene {
    let children = (1..=4)
        .map(|id| {
            let tab = Tab { id: TabId(id), session: Some(SessionId(id)), pinned: false };
            Node::Pane(Pane { id: PaneId(id), active: Some(tab.id), tabs: vec![tab] })
        })
        .collect();
    let root = Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.25; 4] });
    let mut layout = Layout::try_from(LayoutState { root: Some(root), focused: Some(PaneId(if progress { 4 } else { 2 })), ..Default::default() }).unwrap();
    if extra {
        let tab = layout.open_tab(PaneId(1), 1).unwrap();
        layout.set_session(tab, Some(SessionId(5))).unwrap();
        layout.activate(TabId(1)).unwrap();
    }
    let settings = Settings { sidebar_open, sidebar_width: 248., text_scale, reduce_motion: true, language: Language::Russian, theme, ..Default::default() };
    let defer_last_session = extra && restored.is_none();
    let mut snapshot = Snapshot { settings, layout: Some(restored.unwrap_or(layout)), targets: vec![Target::Local], ..Default::default() };
    let mut updates = Vec::new();
    for (i, title) in ["Сборка и публикация приложения", "Проверка переноса между дисками", "Итоговые замеры производительности", "Сравнение времени запуска", "Сводка проверки"].into_iter().take(if extra { 5 } else { 4 }).enumerate()
    {
        let id = (i + 1) as u64;
        let name = ["Приложение", "Файловый архив", "Измерения", "Инструменты", "Результаты"][i];
        let project = ProjectId(id);
        let workspace = WorkspaceId(id);
        let root = TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() };
        snapshot.projects.push(Project { id: project, name: name.into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: id as i64 });
        let stats = GitStats { worktree: root.path.to_string(), branch: "main".into(), baseline: Some("HEAD".into()), additions: 0, deletions: 157, changed: 2, unstaged: 2, ..Default::default() };
        updates.push(Update::Git { root: root.clone(), stats: Some(Arc::new(stats)) });
        let session = SessionId(id);
        let settings = ProviderSettings { permissions: PermissionMode::Full, model: Some("GPT-5".into()), effort: Some("high".into()), ..Default::default() };
        let meta = SessionMeta {
            history: Default::default(),
            id: session,
            project,
            workspace,
            root,
            facts: None,
            provider: ProviderKind::Codex,
            external_id: Some(NativeId::unique()),
            title: title.into(),
            titled_by_user: true,
            settings,
            pinned: false,
            archived: false,
            created_ms: 0,
            active_ms: 1000,
        };
        let connection = ConnectionId::fresh();
        let mut state = SessionState::new(session, Default::default());
        state.connecting(connection);
        let at_ms = if progress { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 - 684_000 } else { 1000 };
        let mut emit = |event| assert!(state.apply(SessionEvent { session, connection, at_ms, scope: Scope::Foreground, event }));
        emit(AgentEvent::Ready(SessionReady { external_id: meta.external_id.clone().unwrap(), cwd: meta.root.path.to_string(), settings: meta.settings.clone(), executable: None, provider_version: None, capabilities: Capabilities::default() }));
        emit(AgentEvent::UserMessage { key: "request".into(), text: title.into(), steering: false });
        emit(AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });
        if progress {
            if i < 2 {
                let key = NativeId::unique();
                emit(AgentEvent::OperationStarted { key: key.clone(), operation: Operation { invocation: None, kind: OperationKind::Tool, title: syntra_core::phrase!("Wait", "Пауза").into(), input: None, cwd: None, paths: vec![], background: false } });
                if i == 1 {
                    emit(AgentEvent::OperationFinished { key, result: OperationResult { status: OperationStatus::Succeeded, duration_ms: Some(157_000), ..OperationResult::running() } });
                    let key = NativeId::unique();
                    let title = format!("{} · Утренняя проверка · Включена\n09:00 · Europe/Moscow", syntra_core::directives::AUTOMATION);
                    emit(AgentEvent::OperationStarted { key: key.clone(), operation: Operation { invocation: None, kind: OperationKind::Tool, title, input: None, cwd: None, paths: vec![], background: false } });
                    emit(AgentEvent::OperationFinished { key, result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } });
                    emit(AgentEvent::OperationStarted { key: NativeId::unique(), operation: Operation { invocation: None, kind: OperationKind::Command, title: "Проверка".into(), input: Some("cargo test".into()), cwd: None, paths: vec![], background: false } });
                }
            } else if i == 2 {
                emit(AgentEvent::TextFinished {
                    key: "answer".into(), text: "Сводка проверки\n\n\u{e200}genui\u{e202}{\"name\":\"display_automation\",\"jawbone_id\":\"fixture\"}\u{e201}\n\nПроверьте расписание у провайдера.".into()
                });
                emit(AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
            } else {
                emit(AgentEvent::TextDelta { key: "answer".into(), text: (1..=34).map(|row| format!("Проверка № {row}. Сверяю результаты.\n\n")).collect::<String>().into() });
            }
            updates.push(Update::Session(state.take_batch().unwrap()));
            snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
            continue;
        }
        for j in 0..[1, 2, 0, 3, 0][i] {
            let key: NativeId = format!("run-{j}").into();
            emit(AgentEvent::OperationStarted { key: key.clone(), operation: Operation { invocation: None, kind: OperationKind::Command, title: "Проверка проекта".into(), input: Some("cargo test".into()), cwd: None, paths: vec![], background: false } });
            emit(AgentEvent::OperationFinished { key, result: OperationResult { status: OperationStatus::Succeeded, duration_ms: Some(3750), ..OperationResult::running() } });
        }
        if i == 1 {
            for j in 0..history {
                emit(AgentEvent::TextFinished { key: format!("msg-{j}").into(), text: format!("Prior message {j}").into() });
            }
        }
        let heading = ["Проверки", "Результаты проверок", "Итоговые замеры", "Запуск приложения", "Сводка проверки"][i];
        let text = format!("## {heading}\n\nПроверил изменения в `main` и сравнил результаты с предыдущей сборкой.\n\n- Собрал приложение в режиме выпуска.\n- Повторил замеры на том же наборе файлов.\n\n| Проверка | Результат |\n|:---|---:|\n| Сборка и публикация | Успешно |\n| Windows CI | 1 383 теста пройдено |\n| Перенос между дисками | ✅ Пройдено |\n| 10 000 изменений | 43,29 → 24,66 мс |\n\nСм. [отчёт о проверке](docs/STATUS.md) и подробные результаты в журнале.\n\n{}", if i==3 { "При повторном запуске приложение сохранило расположение вкладок и позицию чтения.\n\n".repeat(12) } else { String::new() });
        emit(AgentEvent::TextFinished { key: "answer".into(), text: text.into() });
        emit(AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
        for j in 0..[0, 2, 39, 101, 0][i] {
            emit(AgentEvent::WorkerUpserted(Worker {
                id: NativeId::unique(),
                run: 1,
                kind: WorkerKind::Task,
                parent: None,
                operation: None,
                title: format!("Проверка {j}"),
                role: None,
                status: WorkerStatus::Completed,
                started_ms: None,
                ended_ms: Some(1000),
                summary: None,
                output_path: None,
                can_stop: false,
                can_message: false,
            }));
        }
        updates.push(Update::Session(state.take_batch().unwrap()));
        snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    }
    let mut app = App::new(true);
    app.update(Update::Loaded(Box::new(snapshot)));
    let deferred = if defer_last_session { updates.pop() } else { None };
    for update in updates {
        app.update(update)
    }
    Scene(app, 1920., deferred)
}

#[test]
#[ignore = "renders identical narrow workspaces and measures resize preparation"]
fn narrow_workspace() {
    for (sidebar, width, scale, text, theme) in [(true, 1920, 1., 1., ThemeChoice::Dark), (false, 1920, 1., 1., ThemeChoice::Dark), (false, 1600, 1.25, 1.2, ThemeChoice::Light), (false, 2160, 1.5, 1., ThemeChoice::Dark), (false, 2560, 1., 1., ThemeChoice::Light)] {
        let height = (1032. * scale) as u32;
        #[cfg(windows)]
        let mut screen = Offscreen::new(width, height, scale, false).unwrap();
        #[cfg(target_os = "linux")]
        let mut screen = Offscreen::new(width, height, scale).unwrap();
        let mut scene = fixture(sidebar, theme, text, false, None);
        scene.1 = width as f32;
        for _ in 0..5 {
            screen.prepare(&mut scene);
        }
        scene.event(Event::Wheel { x: scene.1 - 160. * scale, y: 420. * scale, dx: 0., dy: 4., precise: false, mods: Mods::NONE }, &mut stage::Desk::default());
        screen.prepare(&mut scene);
        let tree = scene.accessibility().unwrap();
        let fields = stage::nodes(&tree, Role::Edit);
        let panes = stage::nodes(&tree, Role::TabList);
        assert_eq!((panes.len(), fields.len()), (4, 4));
        let p = panes[0].bounds;
        let f = fields[0].bounds;
        let name = format!("narrow-{}-{}", width, if sidebar { "sidebar" } else { "hidden" });
        eprintln!("{name} pane={} edit={} left={} right={}", p.w / scale, f.w / scale, (f.x - p.x) / scale, (p.right() - f.right()) / scale);
        if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
            std::fs::create_dir_all(&dir).unwrap();
            let shot = screen.shot(&mut scene).unwrap();
            #[cfg(windows)]
            let pixels = shot.rgba;
            #[cfg(target_os = "linux")]
            let pixels = shot.pixels;
            stage::png(std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap(), width, height, &pixels);
        }
        let mut times = Vec::new();
        for i in 0..64 {
            scene.1 = width as f32 - (i % 32) as f32 * 2.;
            let now = Instant::now();
            screen.prepare(&mut scene);
            times.push(now.elapsed().as_micros());
        }
        times.sort();
        eprintln!("{name} resize_prepare_us median={} p95={}", times[32], times[60]);
    }
}

fn pair_shot(screen: &mut Offscreen, scene: &mut Scene, name: &str) -> Tree {
    for _ in 0..3 {
        screen.prepare(scene);
    }
    if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        let shot = screen.shot(scene).unwrap();
        #[cfg(windows)]
        let pixels = shot.rgba;
        #[cfg(target_os = "linux")]
        let pixels = shot.pixels;
        stage::png(std::fs::File::create(std::path::Path::new(&dir).join(format!("pair-{name}.png"))).unwrap(), 1920, 1032, &pixels);
    }
    scene.accessibility().unwrap()
}

fn saved_layout(scene: &mut Scene) -> Layout {
    scene.0.take_effects().into_iter().find_map(|e| if let Effect::SaveLayout(l) = e { Some(l) } else { None }).unwrap()
}

#[test]
#[ignore = "renders account pins and environment-specific import previews on the native renderer"]
fn feedback31_35() {
    use syntra_core::history::{Listing, Preview};
    use syntra_core::quota::{QuotaCache, QuotaScope, verified_scope};
    use syntra_core::target::TargetFacts;
    use syntra_ui::model::HostStatus;
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let mut scene = fixture(true, ThemeChoice::Dark, 1., false, None);
    let mut desk = stage::Desk::default();
    let linux = Target::wsl("guid", "Ubuntu", "dev");
    let provider = ProviderKind::Codex;
    let mut quota = QuotaCache::default();
    let mut aliases = vec![];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    for (target, user, percent) in [(Target::Local, "demo-A", 18.), (linux.clone(), "demo-B", 63.)] {
        let scope = QuotaScope { login: None, provider, target };
        quota.observe(
            scope.clone(),
            now,
            QuotaObservation {
                account: verified_scope(user, "team", "plus"),
                plan: Some("Plus".into()),
                availability: QuotaAvailability::Reported,
                blocked: Some(false),
                coverage: QuotaCoverage::Patch,
                buckets: [("short", 300, percent, 120), ("week", 10080, percent + 16., 3680)]
                    .map(|(id, minutes, used, after)| QuotaBucket { id: id.into(), name: None, window_minutes: Some(minutes), used_percent: Some(used), status: BucketStatus::Normal, resets_at_ms: Some(now + after * 60000) })
                    .into(),
            },
        );
        aliases.push(quota.entry(&scope).unwrap().pin().unwrap().alias());
    }
    scene.0.update(Update::Targets(vec![Target::Local, linux.clone()]));
    scene.0.update(Update::Quota(quota));
    scene.0.update(Update::Host {
        target: linux.clone(),
        status: HostStatus::Ready(TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() }),
    });
    let mut click = |scene: &mut Scene, screen: &mut Offscreen, role, name: &str, button| {
        for _ in 0..3 {
            screen.prepare(scene);
        }
        let tree = scene.accessibility().unwrap();
        let nodes = stage::nodes(&tree, role);
        assert!(nodes.iter().any(|n| n.name == name), "{name}: {:?}", nodes.iter().map(|n| &n.name).collect::<Vec<_>>());
        let node = nodes.into_iter().find(|n| n.name == name).unwrap();
        let (x, y) = stage::center(node.bounds);
        scene.event(Event::MouseDown { x, y, button, clicks: 1, mods: Mods::NONE }, &mut desk);
        scene.event(Event::MouseUp { x, y, button, mods: Mods::NONE }, &mut desk);
    };
    click(&mut scene, &mut screen, Role::Button, "Лимиты", MouseButton::Left);
    for alias in &aliases {
        click(&mut scene, &mut screen, Role::MenuItem, &format!("Закрепить {alias}"), MouseButton::Left);
    }
    let tree = pair_shot(&mut screen, &mut scene, "feedback31-dual");
    assert!(tree.nodes.iter().any(|n| n.name == "Лимиты" && n.value.as_ref().is_some_and(|v| aliases.iter().all(|a| v.contains(a)))));
    scene.event(Event::Key { key: syntra_gfx::input::Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }, &mut stage::Desk::default());
    click(&mut scene, &mut screen, Role::TreeItem, "Приложение", MouseButton::Right);
    click(&mut scene, &mut screen, Role::MenuItem, "Импортировать чаты", MouseButton::Left);
    click(&mut scene, &mut screen, Role::Button, "Локально · Подключено", MouseButton::Left);
    click(&mut scene, &mut screen, Role::MenuItem, "WSL · dev@Ubuntu", MouseButton::Left);
    click(&mut scene, &mut screen, Role::Button, "Claude Code", MouseButton::Left);
    click(&mut scene, &mut screen, Role::MenuItem, "Codex", MouseButton::Left);
    let request = scene
        .0
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::BrowseImport { request, target, provider: ProviderKind::Codex } if target == linux => Some(request),
            _ => None,
        })
        .unwrap();
    let mut listing = Listing::default();
    for (i, title) in ["Проверить сборку для Linux", "Разобрать журнал ошибок"].into_iter().enumerate() {
        listing.rows.push(Arc::new(Preview {
            lineage: Default::default(),
            provider,
            file: TargetPath { target: linux.clone(), path: format!("/home/dev/.codex/sessions/{i}.jsonl").into() },
            source: HistorySource { session: format!("{i}").into(), profile: 0, directory: "/home/dev/Сборка Linux".into(), agent: None },
            size: 2048,
            title: title.into(),
            model: None,
            date: Some("2026-12-28".into()),
            at_ms: now,
            last_activity_ms: now,
            count: Some(12),
            damaged: false,
        }));
    }
    scene.0.update(Update::ImportListing { request, listing });
    click(&mut scene, &mut screen, Role::ToggleButton, "Проверить сборку для Linux", MouseButton::Left);
    let tree = pair_shot(&mut screen, &mut scene, "feedback35-wsl");
    assert!(tree.nodes.iter().any(|n| n.name == "Импортировать выбранные (1)"));
    assert!(!scene.0.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
}

#[test]
#[ignore = "renders tab drag, pair preview, drop, resize, and layout restoration on the native renderer"]
fn pair_drop() {
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let down = |x, y| Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE };
    let movement = |x, y| Event::MouseMove { x, y, mods: Mods::NONE };
    let up = |x, y| Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE };
    let mut desk = stage::Desk::default();
    for (name, above, theme) in [("bottom", false, ThemeChoice::Dark), ("top", true, ThemeChoice::Light)] {
        let mut scene = fixture(false, theme, 1., true, None);
        let tree = pair_shot(&mut screen, &mut scene, &format!("{name}-01-before"));
        let rails = stage::nodes(&tree, Role::TabList);
        assert_eq!(rails.len(), 4);
        let source = stage::nodes(&tree, Role::Tab).into_iter().find(|t| t.name.contains("Сводка проверки")).unwrap();
        let (sx, sy) = stage::center(source.bounds);
        let x = 0.5 * (rails[1].bounds.right() + rails[2].bounds.x);
        let y = if above { rails[1].bounds.y + 12. } else { 1018. };
        scene.event(movement(sx, sy), &mut desk);
        scene.event(down(sx, sy), &mut desk);
        scene.event(movement(x, 456.), &mut desk);
        pair_shot(&mut screen, &mut scene, &format!("{name}-02-drag"));
        scene.event(movement(x, y), &mut desk);
        let preview = pair_shot(&mut screen, &mut scene, &format!("{name}-03-preview"));
        assert_eq!(stage::nodes(&preview, Role::TabList).len(), 4);
        scene.0.take_effects();
        scene.event(up(x, y), &mut desk);
        scene.0.update(scene.2.take().unwrap());
        let dropped = pair_shot(&mut screen, &mut scene, &format!("{name}-04-drop"));
        let after = stage::nodes(&dropped, Role::TabList);
        assert_eq!(after.len(), 5);
        assert_eq!(stage::nodes(&dropped, Role::Edit).len(), 5);
        assert_eq!((rails[0].bounds, rails[3].bounds), (after[0].bounds, after[4].bounds));
        let wide = after.iter().max_by(|a, b| a.bounds.w.total_cmp(&b.bounds.w)).unwrap().bounds;
        assert_eq!((wide.x, wide.right()), (rails[1].bounds.x, rails[2].bounds.right()));
        assert_eq!(wide.y == rails[1].bounds.y, above);
        let first = saved_layout(&mut scene);
        let split = stage::nodes(&dropped, Role::Splitter).into_iter().find(|s| s.bounds.w > s.bounds.h && s.bounds.w == wide.w).unwrap();
        let (dx, dy) = stage::center(split.bounds);
        let offset = if above { 64. } else { -64. };
        scene.event(movement(dx, dy), &mut desk);
        scene.event(down(dx, dy), &mut desk);
        scene.event(movement(dx, dy + offset), &mut desk);
        scene.event(up(dx, dy + offset), &mut desk);
        let resized = pair_shot(&mut screen, &mut scene, &format!("{name}-05-resize"));
        let saved = saved_layout(&mut scene);
        assert_ne!(saved.root(), first.root());
        let positions = |tree: &Tree| stage::nodes(tree, Role::TabList).iter().map(|n| n.bounds).collect::<Vec<_>>();
        let shifted = positions(&resized);
        assert_eq!((shifted[0], shifted[4]), (rails[0].bounds, rails[3].bounds));
        let restored: Layout = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut reopened = fixture(false, theme, 1., true, Some(restored));
        let loaded = pair_shot(&mut screen, &mut reopened, &format!("{name}-06-restored"));
        assert_eq!(positions(&loaded), shifted);
        eprintln!("pair-{name} overlay width={} horizontal divider y={dy} delta={offset}", wide.w);
        let original = stage::nodes(&loaded, Role::Splitter).into_iter().find(|s| s.bounds.h > 200. && (s.bounds.x + s.bounds.w * 0.5 - x).abs() < 2.).unwrap();
        let (x, y) = stage::center(original.bounds);
        reopened.event(movement(x, y), &mut desk);
        reopened.event(down(x, y), &mut desk);
        reopened.event(movement(x + 32., y), &mut desk);
        reopened.event(up(x + 32., y), &mut desk);
        let check = pair_shot(&mut screen, &mut reopened, &format!("{name}-07-divider"));
        let normal = positions(&check);
        assert_ne!(normal, shifted);
        assert_eq!((normal[0], normal[4]), (shifted[0], shifted[4]));
        assert!(normal.iter().any(|r| r.w == wide.w && r.x == wide.x));
    }
}
#[test]
#[ignore = "compares four native streams and idle frame scheduling"]
fn four_streams() {
    let sidebar_open = true;
    let theme = ThemeChoice::Dark;
    let text_scale = 1.;

    let children = (1..=4)
        .map(|id| {
            let tab = Tab { id: TabId(id), session: Some(SessionId(id)), pinned: false };
            Node::Pane(Pane { id: PaneId(id), active: Some(tab.id), tabs: vec![tab] })
        })
        .collect();
    let root = Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.25; 4] });
    let layout = Layout::try_from(LayoutState { root: Some(root), focused: Some(PaneId(2)), ..Default::default() }).unwrap();
    let settings = Settings { sidebar_open, sidebar_width: 248., text_scale, reduce_motion: false, language: Language::Russian, theme, ..Default::default() };
    let mut snapshot = Snapshot { settings, layout: Some(layout), targets: vec![Target::Local], ..Default::default() };
    let mut streams = Vec::new();
    for (i, title) in ["Сборка и публикация приложения", "Проверка переноса между дисками", "Итоговые замеры производительности", "Сравнение времени запуска", "Сводка проверки"].into_iter().take(4).enumerate()
    {
        let id = (i + 1) as u64;
        let name = ["Приложение", "Файловый архив", "Измерения", "Инструменты", "Результаты"][i];
        let project = ProjectId(id);
        let workspace = WorkspaceId(id);
        let root = TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() };
        snapshot.projects.push(Project { id: project, name: name.into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: id as i64 });
        let session = SessionId(id);
        let settings = ProviderSettings { permissions: PermissionMode::Full, model: Some("GPT-5".into()), effort: Some("high".into()), ..Default::default() };
        let meta = SessionMeta {
            history: Default::default(),
            id: session,
            project,
            workspace,
            root,
            facts: None,
            provider: ProviderKind::Codex,
            external_id: Some(NativeId::unique()),
            title: title.into(),
            titled_by_user: true,
            settings,
            pinned: false,
            archived: false,
            created_ms: 0,
            active_ms: 1000,
        };
        let connection = ConnectionId::fresh();
        let mut state = SessionState::new(session, Default::default());
        state.connecting(connection);
        let mut emit = |event| assert!(state.apply(SessionEvent { session, connection, at_ms: 1000, scope: Scope::Foreground, event }));
        emit(AgentEvent::Ready(SessionReady { external_id: meta.external_id.clone().unwrap(), cwd: meta.root.path.to_string(), settings: meta.settings.clone(), executable: None, provider_version: None, capabilities: Capabilities::default() }));
        emit(AgentEvent::UserMessage { key: "request".into(), text: title.into(), steering: false });
        emit(AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });

        streams.push((session, connection, state));
        snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    }
    let mut app = App::new(true);
    app.update(Update::Loaded(Box::new(snapshot)));
    let mut scene = Scene(app, 1920., None);
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let mut times = vec![];
    for frame in 0..=160 {
        let start = Instant::now();
        for (session, connection, state) in &mut streams {
            let event = if frame == 160 { AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed } } else { AgentEvent::TextDelta { key: "chunk".into(), text: "проверка потока ".into() } };
            assert!(state.apply(SessionEvent { session: *session, connection: *connection, at_ms: 1000 + frame * 16, scope: Scope::Foreground, event }));
            scene.0.update(Update::Session(state.take_batch().unwrap()));
        }
        screen.prepare(&mut scene);
        if (32..160).contains(&frame) {
            times.push(start.elapsed().as_micros());
        }
    }
    times.sort();
    std::thread::sleep(std::time::Duration::from_millis(650));
    let _ = screen.prepare(&mut scene);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let outcome = screen.prepare(&mut scene);
    eprintln!("four streaming panes us median={} p95={} idle_next={:?}", times[64], times[121], outcome.next);
}

#[test]
#[ignore = "native table toolbar and compact content viewer"]
fn feedback07_14_19_tables() {
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let mut scene = fixture(false, ThemeChoice::Dark, 1., false, None);
    let mut desk = stage::Desk::default();
    let tree = pair_shot(&mut screen, &mut scene, "feedback07-inline");
    for name in ["Копировать Markdown", "Копировать для таблиц"] {
        assert!(tree.nodes.iter().any(|n| n.name == name));
    }
    let table = tree.nodes.iter().find(|n| n.name == "Развернуть таблицу").unwrap();
    let (x, y) = stage::center(table.bounds);
    scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
    scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
    let tree = pair_shot(&mut screen, &mut scene, "feedback14-expanded");
    assert!(tree.nodes.iter().any(|n| n.name == "Найти в таблице"));
}

#[test]
#[ignore = "native in-place clear warning"]
fn feedback25_clear_confirmation() {
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let mut scene = fixture(false, ThemeChoice::Light, 1., false, None);
    let mut desk = stage::Desk::default();
    let tree = pair_shot(&mut screen, &mut scene, "feedback25-start");
    assert!(stage::has(&tree, Role::Text, "Проверил изменения"));
    let (x, y) = stage::center(stage::nodes(&tree, Role::Edit)[1].bounds);
    scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
    scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
    scene.event(Event::Text("/clear".to_owned()), &mut desk);
    screen.prepare(&mut scene);
    scene.event(Event::Key { key: syntra_gfx::input::Key::Enter, pressed: true, mods: Mods::NONE, repeat: false }, &mut desk);
    let tree = pair_shot(&mut screen, &mut scene, "feedback25-confirm");
    assert!(tree.nodes.iter().any(|n| n.name == "Очистить чат"));
    scene.event(Event::Key { key: syntra_gfx::input::Key::Escape, pressed: true, mods: Mods::NONE, repeat: false }, &mut desk);
    let tree = pair_shot(&mut screen, &mut scene, "feedback25-cancel");
    assert_eq!(stage::nodes(&tree, Role::TabList).len(), 4);
    assert!(!scene.0.take_effects().iter().any(|e| matches!(e, Effect::ClearSession { .. })));
    scene.event(Event::Text("/clear".to_owned()), &mut desk);
    screen.prepare(&mut scene);
    scene.event(Event::Key { key: syntra_gfx::input::Key::Enter, pressed: true, mods: Mods::NONE, repeat: false }, &mut desk);
    screen.prepare(&mut scene);
    let confirm = scene.accessibility().unwrap().nodes.into_iter().find(|n| n.name == "Очистить чат" && n.role == Role::Button).unwrap();
    scene.event(Event::A11yInvoke(confirm.id), &mut desk);
    screen.prepare(&mut scene);
    scene.event(Event::Text("Новый вопрос".into()), &mut desk);
    scene.0.update(Update::ClearResult { session: SessionId(2), revision: None, released: true });
    let failed = pair_shot(&mut screen, &mut scene, "clear-failed");
    assert!(stage::has(&failed, Role::Button, "Повторить") && stage::has(&failed, Role::Button, "Оставить историю"));
    assert_eq!(stage::nodes(&failed, Role::Edit)[1].value.as_deref(), Some("Новый вопрос"));
}

#[test]
#[ignore = "native wait operation, automation card and end-of-history status"]
fn feedback01_02_34_progress() {
    #[cfg(windows)]
    let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
    #[cfg(target_os = "linux")]
    let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
    let mut scene = history_fixture(false, ThemeChoice::Dark, 1., false, None, true, 0);
    let mut desk = stage::Desk::default();
    let tree = pair_shot(&mut screen, &mut scene, "feedback01-live");
    assert!(!tree.nodes.iter().any(|n| n.name.contains("jawbone_id")));
    assert!(tree.nodes.iter().any(|n| n.name.contains("Автоматизация")));
    assert!(tree.nodes.iter().any(|n| n.name.contains("Утренняя проверка")));
    let doc = stage::nodes(&tree, Role::List).into_iter().find(|n| n.bounds.x > 1400.).unwrap();
    let statuses = |t: &Tree| t.nodes.iter().filter(|n| n.role == Role::Status && n.bounds.x > 1400.).count();
    scene.event(Event::A11yFocus(doc.id), &mut desk);
    let press = |scene: &mut Scene, desk: &mut stage::Desk, key| scene.event(Event::Key { key, pressed: true, mods: Mods::CTRL, repeat: false }, desk);
    press(&mut scene, &mut desk, syntra_gfx::input::Key::Home);
    let reading = pair_shot(&mut screen, &mut scene, "feedback34-reading");
    assert!(statuses(&reading) < statuses(&tree));
    press(&mut scene, &mut desk, syntra_gfx::input::Key::End);
    let latest = pair_shot(&mut screen, &mut scene, "feedback34-latest");
    assert_eq!(statuses(&latest), statuses(&tree));
}

#[test]
#[ignore = "offscreen frame timing with four seconds of injected reset latency"]
fn clear_latency() {
    for count in [0, 10000] {
        #[cfg(windows)]
        let mut screen = Offscreen::new(1920, 1032, 1., false).unwrap();
        #[cfg(target_os = "linux")]
        let mut screen = Offscreen::new(1920, 1032, 1.).unwrap();
        let mut scene = history_fixture(false, ThemeChoice::Light, 1., false, None, false, count);
        let mut desk = stage::Desk::default();
        let tree = pair_shot(&mut screen, &mut scene, "feedback25-start");
        assert!(stage::has(&tree, Role::Text, "Проверил изменения"));
        let (x, y) = stage::center(stage::nodes(&tree, Role::Edit)[1].bounds);
        scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
        scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
        scene.event(Event::Text("/clear".to_owned()), &mut desk);
        screen.prepare(&mut scene);
        scene.event(Event::Key { key: syntra_gfx::input::Key::Enter, pressed: true, mods: Mods::NONE, repeat: false }, &mut desk);
        let tree = pair_shot(&mut screen, &mut scene, "feedback25-confirm");
        assert!(tree.nodes.iter().any(|n| n.name == "Очистить чат"));

        let clear = tree.nodes.iter().find(|n| n.name == "Очистить чат" && n.role == Role::Button).unwrap();
        screen.shot(&mut scene).unwrap();
        let render = |screen: &mut Offscreen, scene: &mut Scene| {
            screen.prepare(scene);
            #[cfg(windows)]
            screen.draw_and_wait().unwrap();
            #[cfg(target_os = "linux")]
            screen.draw().unwrap();
        };
        let start = Instant::now();
        scene.event(Event::A11yInvoke(clear.id), &mut desk);
        let revision = scene.0.take_effects().into_iter().find_map(|e| if let Effect::ClearSession { session: SessionId(2), revision, .. } = e { Some(revision + 1) } else { None }).unwrap();
        render(&mut screen, &mut scene);
        let visible = start.elapsed();
        let first = scene.accessibility().unwrap();
        let cleared = |t: &Tree| !t.nodes.iter().any(|n| n.role == Role::Text && n.bounds.x > 460. && n.bounds.x < 910. && n.name.contains("Проверил изменения"));
        assert!(cleared(&first));
        assert!(visible < std::time::Duration::from_millis(100));
        assert_eq!(stage::nodes(&first, Role::TabList).len(), 4);
        scene.event(Event::Text("Новый вопрос".into()), &mut desk);
        scene.event(Event::Key { key: syntra_gfx::input::Key::Enter, pressed: true, mods: Mods::NONE, repeat: false }, &mut desk);
        let waiting = pair_shot(&mut screen, &mut scene, "clear-queued");
        assert!(stage::has(&waiting, Role::Status, "В очереди для нового диалога"));
        assert!(!scene.0.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::OpenSession { .. })));
        std::thread::sleep(std::time::Duration::from_secs(4).saturating_sub(start.elapsed()));
        scene.0.update(Update::ClearResult { session: SessionId(2), revision: Some(revision), released: true });
        let ack = start.elapsed();
        render(&mut screen, &mut scene);
        eprintln!("additional={count} visible={visible:?} ack={ack:?}");
        let after = scene.accessibility().unwrap();
        assert!(cleared(&after));
        let effects = scene.0.take_effects();
        assert_eq!(effects.iter().filter(|e| matches!(e,Effect::Submit(p) if p.text.as_ref()=="Новый вопрос")).count(), 1);
        assert!(effects.iter().any(|e| matches!(e,Effect::OpenSession{meta,open:syntra_core::command::Open::New{..}} if meta.external_id.is_none())));
    }
}
