#![cfg(windows)]
#![allow(clippy::unwrap_used)]

mod stage;
use syntra_core::git::{GitFile, GitStats};
use syntra_core::{
    command::{PermissionMode, ProviderSettings},
    event::*,
    ids::*,
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    quota::QuotaScope,
    records::*,
    session::{Batch, SessionState},
    target::{Target, TargetPath},
    transcript::Body,
};
use syntra_gfx::{
    a11y::{Role, Tree},
    input::{Event, HitArea, Key, Mods},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use syntra_ui::{
    App,
    effect::{DecodedImage, IconState, Snapshot, StoredSession, Update},
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Demo(App, Instant);

const QUESTIONS: [&str; 3] = ["Почему поиск улиц тормозит на первых двух буквах?", "Убери двойную отправку заказа.", "Проверь установку пакета в Ubuntu."];

impl Application for Demo {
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
        gfx.supports_transparency = true;
        self.0.frame(gfx, FrameInfo { now: self.1, ..info })
    }
}

fn chat(index: usize, meta: &SessionMeta, now: i64, with_question: bool) -> (Batch, ViewState) {
    use AgentEvent::*;
    use OperationKind::*;
    let mut state = SessionState::new(meta.id, Default::default());
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    let mut emit = |event| {
        assert!(state.apply(SessionEvent { session: meta.id, connection, scope: Scope::Foreground, at_ms: now - 24000, event }));
    };
    emit(Ready(SessionReady {
        external_id: meta.external_id.clone().unwrap(),
        cwd: meta.root.path.to_string(),
        settings: meta.settings.clone(),
        executable: None,
        provider_version: None,
        capabilities: Capabilities { interrupt: true, approvals: true, steer: meta.provider == ProviderKind::Codex, ..Default::default() },
    }));
    if std::env::var_os("SYNTRA_RAIL").is_some() {
        for _ in 0..15 {
            let key = NativeId::unique();
            let turn = NativeId::unique();
            emit(UserMessage { key: key.clone(), text: "Как ускорить поиск в каталоге и не потерять совпадения?".into(), steering: false });
            emit(TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: key } });
            emit(TextFinished { key: NativeId::unique(), text: "Добавлю **индекс** по названию и проверю на реальных запросах, как изменится время ответа.".into() });
            emit(TurnEnded { turn, outcome: TurnOutcome::Completed });
        }
    }
    emit(UserMessage { key: "request".into(), text: QUESTIONS[index].into(), steering: false });
    emit(TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });
    let prose = |text: &str| TextFinished { key: NativeId::unique(), text: text.into() };
    let action = |emit: &mut dyn FnMut(AgentEvent), kind, title: &str, changes: Vec<FileChange>| {
        let key = NativeId::unique();
        emit(OperationStarted { key: key.clone(), operation: Operation { invocation: None, kind, title: title.into(), input: None, cwd: None, paths: vec![], background: false } });
        emit(OperationFinished { key, result: OperationResult { status: OperationStatus::Succeeded, changes, ..OperationResult::running() } });
    };
    match index {
        0 => {
            for path in ["src/search.rs", "src/index.rs", "db/schema.sql"] {
                action(&mut emit, Read, path, vec![]);
            }
            action(&mut emit, Command, "cargo bench --bench search", vec![]);
            emit(prose("## Поиск по префиксу\n\nНа запрос «ле» база читает все **240 тысяч адресов**. В начале шаблона стоит `%`, поэтому индекс не помогает.\n\nВ таблице — медиана 50 запусков.\n\n| Запрос | Было | Стало |\n|---|---:|---:|\n| ле | 184 мс | 12 мс |\n| лен | 126 мс | 7 мс |\n| лесная | 48 мс | 3 мс |\n\nДля подсказок достаточно начала названия.\n\n```sql\nSELECT name FROM streets\nWHERE name LIKE 'ле%'\nORDER BY name LIMIT 10;\n```\n\nПоиск по подстроке оставим для Enter."));
        }
        1 => {
            emit(prose("Каждый клик запускает отдельный запрос."));
            let diff = "@@ -31,3 +31,7 @@\n+let pending = false;\n async function submit() {\n-  await saveOrder();\n+  if (pending) return;\n+  pending = true;\n+  try { await saveOrder(); }\n+  finally { pending = false; }\n }";
            let path = "src/checkout.ts";
            action(&mut emit, Edit, path, vec![FileChange { kind: ChangeKind::Modify, path: path.into(), moved_to: None, added: 5, removed: 1, diff: Some(diff.into()) }]);
            emit(prose("Повторные клики игнорируются до ответа сервера или ошибки сети."));
            action(&mut emit, Command, "npm test -- checkout", vec![]);
            if with_question {
                emit(ApprovalRequested(ApprovalRequest {
                    id: ApprovalId { connection, serial: 1 },
                    operation: None,
                    subject: ApprovalSubject::Questions(vec![Question {
                        id: "label".into(),
                        header: "Кнопка заказа".into(),
                        text: "Что показывать на кнопке, пока заказ отправляется?".into(),
                        choices: ["Отправляем…", "Оставить текущую надпись"].map(|label| QuestionChoice { label: label.into(), description: String::new() }).to_vec(),
                        multiple: false,
                        free_text: true,
                        secret: false,
                        optional: false,
                    }]),
                    reason: None,
                    blocking: true,
                    options: vec![ApprovalOption { id: "answer".into(), kind: ApprovalChoice::Answer, detail: None }],
                }));
            } else {
                emit(prose("### Проверил оба сценария\n\n- [x] Два клика отправляют один заказ.\n- [x] После ошибки можно повторить попытку."));
            }
        }
        _ => {
            emit(prose("Проверю пакет в контейнере. Системные файлы на машине не изменятся."));
            emit(Plan {
                key: "package".into(),
                steps: [("Собрать пакет для amd64", PlanStatus::Done), ("Проверить файлы и зависимости", PlanStatus::Done), ("Установить пакет в Ubuntu 24.04", PlanStatus::Active)].into_iter().map(|(text, status)| PlanStep { text: text.into(), status }).collect(),
            });
            for cmd in ["cargo deb", "dpkg-deb --contents", "dpkg-deb --info"] {
                action(&mut emit, Command, cmd, vec![]);
            }
            emit(prose("Пакет **Harbor 1.8.0** собран. В архиве есть бинарный файл, значок и ярлык для меню приложений.\n\nОсталось проверить запуск и удаление."));
            emit(ApprovalRequested(ApprovalRequest {
                id: ApprovalId { connection, serial: 1 },
                operation: None,
                subject: ApprovalSubject::Command { command: "./ci/smoke-linux.sh".into(), kind: CommandRequest::Run, cwd: Some(meta.root.path.to_string()), extra: vec![] },
                reason: Some("Скрипт запустит временный контейнер и удалит его после проверки.".into()),
                blocking: true,
                options: [ApprovalChoice::AllowOnce, ApprovalChoice::AllowSession, ApprovalChoice::Deny].into_iter().enumerate().map(|(n, kind)| ApprovalOption { id: n.to_string(), kind, detail: None }).collect(),
            }));
        }
    }
    if index == 0 {
        for (kind, title) in [(WorkerKind::Agent, "План запроса PostgreSQL"), (WorkerKind::Task, "cargo bench --bench search")] {
            emit(WorkerUpserted(Worker {
                id: NativeId::unique(),
                run: 1,
                kind,
                parent: None,
                operation: None,
                title: title.into(),
                role: None,
                status: WorkerStatus::Running,
                started_ms: Some(now - 24000),
                ended_ms: None,
                summary: None,
                output_path: None,
                can_stop: false,
                can_message: false,
            }));
        }
    }
    let mut view = ViewState::default();
    if index == 1 {
        let block = state.transcript().live().find(|block| matches!(block.body, Body::Work(_))).unwrap().id;
        view.expanded = [None, Some(0)].map(|operation| Expanded::new(block, operation)).to_vec();
    }
    (state.take_batch().unwrap(), view)
}

#[test]
#[ignore = "renders the README screenshot with the native Windows renderer"]
fn main_window() {
    render(false);
    if std::env::var_os("SYNTRA_REVIEW").is_some() {
        render(true);
    }
}

fn render(with_question: bool) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let ubuntu = Target::wsl("demo", "Ubuntu", "dev");
    let mut snapshot = Snapshot { targets: vec![Target::Local, ubuntu.clone()], settings: Settings { language: Language::Russian, theme: ThemeChoice::Dark, sidebar_width: 272., reduce_motion: false, ..Default::default() }, ..Default::default() };
    for (i, target) in snapshot.targets.iter().enumerate() {
        for (provider, used) in [(ProviderKind::Claude, 32.), (ProviderKind::Codex, 57.)] {
            let scope = QuotaScope { login: None, provider, target: target.clone() };
            let bucket = QuotaBucket { id: "5h".into(), name: None, window_minutes: Some(300), used_percent: Some(used - 11. * i as f32), status: BucketStatus::Normal, resets_at_ms: Some(now + 7200000) };
            snapshot.quota.observe(scope, now, QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Reported, buckets: vec![bucket], coverage: QuotaCoverage::Patch, blocked: Some(false) });
        }
    }
    let mut children = Vec::new();
    let mut updates = Vec::new();
    let projects =
        [("Atlas", ["Поиск по адресам", "Кэш тайлов", "Импорт треков", "Ночная карта"]), ("Relay", ["Отправка заказа", "Доставка писем", "История покупок", "Скидки и купоны"]), ("Harbor", ["Пакет для Linux", "Сборка Windows", "Значок приложения", "Заметки к выпуску"])];
    for (i, (name, titles)) in projects.into_iter().enumerate() {
        let id = (i + 1) as u64;
        let project = ProjectId(id);
        let ws = WorkspaceId(id);
        let root = if i == 2 { TargetPath { target: ubuntu.clone(), path: "/work/harbor".into() } } else { TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() } };
        let (additions, deletions, file) = [(28, 9, "src/index.rs"), (5, 1, "src/checkout.ts"), (12, 3, "ci/smoke-linux.sh")][i];
        let files = vec![GitFile { path: file.into(), status: "M".into(), additions, deletions, kind: Default::default() }];
        let stats = GitStats { additions, deletions, changed: 1, unstaged: 1, worktree: root.path.to_string(), branch: ["perf/index", "fix/submit", "linux"][i].into(), baseline: Some("HEAD".into()), files, ..GitStats::default() };
        updates.push(Update::Git { root: root.clone(), stats: Some(Arc::new(stats)) });
        let mut rgba = Vec::new();
        for y in 0..32i32 {
            for x in 0..32i32 {
                let (u, v) = (x - 16, y - 16);
                let mark = match i {
                    0 => (u.abs() + v.abs() <= 10 && u.abs() + v.abs() >= 7) || u.abs() + v.abs() < 3,
                    1 => (u - 4).abs() + v.abs() < 6 || (u + 5).abs() + v.abs() < 6,
                    _ => v.abs() < 2 && u.abs() < 11 || u.abs() < 2 && v.abs() < 11 || v > 3 && v < 9 && u.abs() < 10,
                };
                let pixel = if u * u + v * v > 225 {
                    [0, 0, 0, 0]
                } else if mark {
                    [29, 32, 36, 255]
                } else {
                    [[134, 206, 171, 255], [234, 164, 119, 255], [155, 179, 241, 255]][i]
                };
                rgba.extend_from_slice(&pixel);
            }
        }
        updates.push(Update::ProjectIcon { project, icon: IconState::Ready(DecodedImage { width: 32, height: 32, original: (32, 32), rgba }) });
        snapshot.projects.push(Project { id: project, name: name.into(), workspaces: vec![Workspace { id: ws, root: root.clone() }], icon_revision: 0, has_icon: true, collapsed: false, archived: false, order: id as i64 });
        for (j, title) in titles.into_iter().enumerate() {
            let session = SessionId(1 + (i * 4 + j) as u64);
            let provider = if i == 1 { ProviderKind::Claude } else { ProviderKind::Codex };
            let model = if provider == ProviderKind::Claude { "Sonnet" } else { "GPT-5" };
            let meta = SessionMeta {
                history: Default::default(),
                id: session,
                project,
                workspace: ws,
                root: root.clone(),
                provider,
                facts: None,
                external_id: Some(NativeId::unique()),
                title: title.into(),
                titled_by_user: true,
                settings: ProviderSettings { opencode_agent: None, resume_window: None, awaiting_catalog: false, model: Some(model.into()), effort: Some("high".into()), permissions: if i == 1 { PermissionMode::AcceptEdits } else { PermissionMode::Ask }, fast: false },
                pinned: i == 0 && j == 0,
                archived: false,
                created_ms: 0,
                active_ms: now - j as i64 * 3600000,
            };
            let mut view = ViewState::default();
            if j == 0 {
                let tab = Tab { id: TabId(id), session: Some(session), pinned: false };
                children.push(Node::Pane(Pane { id: PaneId(id), active: Some(tab.id), tabs: vec![tab] }));
                let (batch, initial) = chat(i, &meta, now, with_question);
                updates.push(Update::Session(batch));
                view = initial;
            }
            snapshot.sessions.push(StoredSession { meta, view, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default() });
        }
    }
    let single = std::env::var_os("SYNTRA_RAIL_SINGLE").is_some();
    let english = std::env::var_os("SYNTRA_RAIL_EN").is_some();
    if english {
        snapshot.settings.language = Language::English;
    }
    let root = if single { children.remove(0) } else { Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![1. / 3.; 3] }) };
    snapshot.layout = Some(Layout::try_from(LayoutState { root: Some(root), focused: Some(PaneId(1)), ..Default::default() }).unwrap());
    let start = Instant::now();
    let mut app = Demo(App::new(true), start);
    app.0.update(Update::Loaded(Box::new(snapshot)));
    let scale = std::env::var("SYNTRA_RAIL_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.25);
    let width = std::env::var("SYNTRA_RAIL_WIDTH").ok().and_then(|v| v.parse::<u16>().ok()).unwrap_or(1536);
    let (width, height) = ((f32::from(width) * scale) as u32, (864. * scale) as u32);
    let mut screen = syntra_windows::Offscreen::new(width, height, scale, false).unwrap();
    screen.prepare(&mut app);
    for update in updates {
        app.0.update(update);
    }
    screen.prepare(&mut app);
    app.1 = start + Duration::from_millis(450);
    if let Some(directory) = std::env::var_os("SYNTRA_RAIL") {
        let pane = app.accessibility().unwrap().nodes.iter().find(|n| n.role == Role::List).unwrap().bounds;
        let mut desk = stage::Desk::default();
        app.event(Event::MouseMove { x: pane.x + 14. * scale, y: pane.y + pane.h / 2. + 4. * scale, mods: Mods::NONE }, &mut desk);
        screen.prepare(&mut app);
        app.1 += Duration::from_millis(200);
        let frame = screen.shot(&mut app).unwrap();
        let language = if english { "en" } else { "ru" };
        let arrangement = if single { "single" } else { "split" };
        let tree = app.accessibility().unwrap();
        assert_eq!(tree.nodes.iter().filter(|n| n.name == if english { "Bookmark prompt" } else { "Добавить закладку" }).count(), 1);
        stage::png(fs::File::create(Path::new(&directory).join(format!("preview-{scale}-{language}-{arrangement}.png"))).unwrap(), width, height, &frame.rgba);
        if std::env::var_os("SYNTRA_RAIL_TIME").is_some() {
            let mut timings = Vec::new();
            for frame in 0..180 {
                app.1 += Duration::from_micros(16667);
                let before = Instant::now();
                app.event(Event::MouseMove { x: pane.x + 16. * scale, y: pane.y + pane.h / 2. + ((frame % 150) as f32 - 75.) * scale, mods: Mods::NONE }, &mut desk);
                screen.prepare(&mut app);
                screen.draw_and_wait().unwrap();
                timings.push(before.elapsed());
            }
            timings.sort();
            println!("180 Windows offscreen frames p50 {:?} p95 {:?} p99 {:?} maximum {:?} over budget {}", timings[90], timings[171], timings[178], timings[179], timings.iter().filter(|t| t.as_micros() > 16667).count());
        }
        return;
    }
    let frame = screen.shot(&mut app).unwrap();
    let output = std::env::var_os("SYNTRA_REVIEW");
    if let Some(dir) = output.as_ref().map(Path::new) {
        fs::create_dir_all(dir).unwrap();
        if with_question {
            let tree = app.accessibility().unwrap();
            for name in ["Отправка заказа · Нужен ответ", "Пакет для Linux · Нужно разрешение"] {
                for role in [Role::Tab, Role::TreeItem, Role::Button] {
                    assert!(tree.nodes.iter().any(|n| n.role == role && n.name == name), "{name} {role:?}");
                }
            }
            stage::png(fs::File::create(dir.join("question-tabs.png")).unwrap(), width, height, &frame.rgba);
            return;
        }
        stage::png(fs::File::create(dir.join("workspace.png")).unwrap(), width, height, &frame.rgba);
        for ms in [0, 275, 550, 825, 1100, 1375, 1650, 1925, 2100] {
            app.1 = start + Duration::from_millis(ms);
            let shot = screen.shot(&mut app).unwrap();
            stage::png(fs::File::create(dir.join(format!("title-{ms:04}.png"))).unwrap(), width, height, &shot.rgba);
        }
    }
    let tree = app.accessibility().unwrap();
    let panes: Vec<_> = tree.nodes.iter().filter(|n| n.role == Role::List).collect();
    assert_eq!(panes.len(), QUESTIONS.len());
    for question in QUESTIONS {
        let text = tree.nodes.iter().find(|n| n.name.contains(question)).unwrap().bounds;
        assert!(panes.iter().any(|pane| pane.bounds.y <= text.y && pane.bounds.bottom() >= text.bottom() && pane.bounds.x <= text.x && pane.bounds.right() >= text.right()), "{question}");
    }
    for needle in ["Поиск по префиксу", "await saveOrder", "Разрешить"] {
        assert!(tree.nodes.iter().any(|n| n.name.contains(needle)), "{needle}");
    }
    if let Some(dir) = output.as_ref().map(Path::new) {
        let mut desk = stage::Desk::default();
        let invoke = |app: &mut Demo, desk: &mut stage::Desk, role: Role, name: &str| {
            let tree = app.accessibility().unwrap();
            let node = tree.nodes.iter().find(|n| n.role == role && n.name.contains(name));
            assert!(node.is_some(), "{name}");
            app.event(Event::A11yInvoke(node.unwrap().id), desk);
        };
        for (button, file, expected) in [("+28 ", "git-details", "src/index.rs"), ("1 агент ·", "worker-details", "План запроса PostgreSQL"), ("Настройки", "settings-ru", "Внешний вид")] {
            screen.prepare(&mut app);
            invoke(&mut app, &mut desk, Role::Button, button);
            screen.prepare(&mut app);
            app.1 += Duration::from_millis(200);
            let shot = screen.shot(&mut app).unwrap();
            let tree = app.accessibility().unwrap();
            assert!(tree.nodes.iter().any(|n| n.name.contains(expected)), "{file}");
            stage::png(fs::File::create(dir.join(format!("{file}.png"))).unwrap(), width, height, &shot.rgba);
            if file == "settings-ru" {
                invoke(&mut app, &mut desk, Role::Tab, "Внешний вид");
                screen.prepare(&mut app);
                let scroll = Event::Wheel { x: 900., y: 640., dx: 0., dy: -14., precise: false, mods: Mods::NONE };
                app.event(scroll.clone(), &mut desk);
                screen.prepare(&mut app);
                invoke(&mut app, &mut desk, Role::MenuItem, "Прозрачный фон");
                screen.prepare(&mut app);
                app.event(scroll, &mut desk);
                let shot = screen.shot(&mut app).unwrap();
                let tree = app.accessibility().unwrap();
                assert_eq!(tree.nodes.iter().filter(|n| n.name.contains("Непрозрачность")).count(), 3);
                stage::png(fs::File::create(dir.join("settings-alpha.png")).unwrap(), width, height, &shot.rgba);
            }
            app.event(Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
        }
        return;
    }
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/screenshots");
    fs::create_dir_all(&directory).unwrap();
    let file = fs::File::create(directory.join("syntra_main.png")).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&frame.rgba).unwrap();
}
