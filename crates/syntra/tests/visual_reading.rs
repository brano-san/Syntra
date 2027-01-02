#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_core::{
    document::BlockMeta,
    event::*,
    ids::*,
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    records::*,
    session::{Batch, Change, PendingApproval, SessionStatus},
    target::{Target, TargetPath},
    transcript::*,
};
use syntra_gfx::{
    a11y::{Role, Tree},
    input::{Event, HitArea, Key, Mods, MouseButton},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use syntra_ui::{
    App,
    effect::{DecodedImage, Effect, Snapshot, StoredSession, Update},
};
use stage::{Stage, Workshop, nodes};
use std::{fs, path::PathBuf, sync::Arc};

struct Reading(App);

impl Application for Reading {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        self.0.event(e, cx)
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

fn prose(text: impl Into<String>) -> Body {
    Body::Assistant { key: NativeId::unique(), text: text.into(), complete: true, summary: None, duration_ms: None }
}

fn user(text: &str, delivery: Delivery) -> Body {
    Body::User { answers: None, key: NativeId::unique(), text: text.into(), attachments: vec![], steering: false, delivery }
}

fn article() -> Vec<Body> {
    vec![
        user("Как меняется время запуска при повторном открытии проекта?", Delivery::Accepted),
        prose(
            "# Открытие проекта\n\nПри первом запуске **индекс** ещё пуст. Читаем дерево каталогов, сохраняем список и только потом открываем редактор. При повторном запуске достаточно сверить время изменения.\n\n## Что проверить\n\n1. Закрыть все окна.\n   - Сохранить черновик.\n   - Оставить выбранной вторую вкладку.\n2. Открыть [отчёт](docs/report.md) и проверить `src/main.rs:22:4`.\n\n> The first frame should be ready before the background scan finishes.\n> Keep the cursor in the last active file.\n\n- [x] Снять профиль запуска\n- [ ] Повторить замер на холодном диске",
        ),
        prose("### Методика\n\n#### Cold start\n\n##### Sample size\n\n###### Notes\n\nCost ≈ O(n log n), $x_i = \\sqrt{n}$, <span>draft</span> and [^1].\n\n---\n\n[^1] Median of seven runs."),
    ]
}

fn table() -> Body {
    prose(format!(
        "## Startup times\n\n| Project | Cache | Files | Median | p95 | Memory | Result | Profile | Notes |\n|---|---|---:|---:|---:|---:|---|---|---|\n| Orchard | warm | 12 300 | 28 | 39 | 43 | **passed** | `release-optimized-sampling` | no reindex required |\n| Сад | | 4 | 51 | 74 | 28 | check | `debug` | first launch after migration |\n\nTry `workspace.{}.last_opened` next.\n\n{}\n\nhttps://example.org/reports/{}?view=compare",
        "latest_project_".repeat(9),
        "НепрерывнаяСтрока".repeat(10),
        "startup-traces/".repeat(10)
    ))
}

fn samples() -> Vec<Body> {
    [("rust", "let title ="), ("python", "title ="), ("typescript", "const title: string ="), ("javascript", "const title ="), ("go", "title :="), ("java", "String title ="), ("cpp", "std::string title ="), ("sql", "SELECT"), ("bash", "echo"), ("json", "{\"title\":")]
        .into_iter()
        .map(|(lang, prefix)| prose(format!("```{lang}\n{prefix} \"{}\"{}\n```", "archive/2026/".repeat(350), if lang == "json" { "}" } else { "" })))
        .collect()
}

fn changes() -> Vec<FileChange> {
    use ChangeKind::*;
    let big = (1..=2000).map(|i| format!("+case_{i},enabled\n")).collect::<String>();
    [
        (Add, "src/cache.rs", None, "--- /dev/null\n+++ b/src/cache.rs\n@@ -0,0 +1 @@\n+pub mod index;\n"),
        (Modify, "src/old.rs", Some("src/storage/index.rs"), "@@ -9 +9 @@\n-let ttl = 15;\n+let ttl = 60;\n\\ No newline at end of file"),
        (Delete, "src/legacy.rs", None, "@@ -1 +0,0 @@\n-mod legacy;"),
        (Modify, "docs/preview.png", None, "Binary files differ"),
        (Add, "tests/fixtures/запуск проекта/cache-records.csv", None, &big),
    ]
    .into_iter()
    .map(|(kind, path, dest, diff)| FileChange {
        kind,
        path: path.into(),
        moved_to: dest.map(String::from),
        added: diff.lines().filter(|l| l.starts_with('+') && !l.starts_with("+++ ")).count() as u32,
        removed: u32::from(kind != Add && !path.ends_with(".png")),
        diff: Some(diff.into()),
    })
    .collect()
}

fn operation(kind: OperationKind, status: OperationStatus) -> Arc<OperationRecord> {
    use OperationKind::*;
    use OperationStatus::*;
    let title = match kind {
        Command => "cargo test --offline --test startup",
        Read => "src/main.rs",
        Search => "startup_time",
        List => "src/storage",
        Edit => "src/index.rs",
        Create => "tests/startup.rs",
        Delete => "tests/old.rs",
        WebSearch => "SQLite WAL checkpoints",
        WebFetch => "https://example.org/cache",
        SpawnAgent => "Review migration",
        AgentMessage => "Check indexes",
        TaskControl => "Benchmark cold start",
        Browser | Tool => "Inspect trace",
    };
    let mut result = OperationResult { status, ..OperationResult::running() };
    if status != Running {
        result.duration_ms = Some(1240)
    }
    let mut output = OutputTail::default();
    if kind == Command {
        output.push("running 2 tests\ntest warm ... ok\ntest cold ... FAILED\n");
        if status == Failed {
            result.exit_code = Some(101);
            result.error = Some("Expected 1 cache hit, got 0 in tests/startup.rs:24".into())
        }
    }
    Arc::new(OperationRecord {
        key: NativeId::unique(),
        started_ms: 0,
        operation: Operation { invocation: None, kind, title: title.into(), input: (kind == Command).then(|| title.into()), cwd: (kind == Command).then(|| "/work/orchard".into()), paths: vec![], background: false },
        result,
        output,
    })
}

fn work(status: OperationStatus) -> Body {
    use OperationKind::*;
    let operations = [Command, Read, Search, List, Edit, Create, Delete, WebSearch, WebFetch, SpawnAgent, AgentMessage, TaskControl, Tool].into_iter().map(|k| operation(k, status)).collect();
    Body::Work(WorkGroup { operations, ..Default::default() })
}

fn details() -> Body {
    let mut edit = operation(OperationKind::Edit, OperationStatus::Succeeded);
    Arc::make_mut(&mut edit).result.changes = changes();
    Body::Work(WorkGroup { operations: vec![operation(OperationKind::Command, OperationStatus::Failed), edit], reasoning: vec!["The warm run skipped the migration. Checking the cold path.".into()], ..Default::default() })
}

fn approval(subject: ApprovalSubject, kinds: Vec<ApprovalChoice>, resolution: Option<ApprovalResolution>) -> Body {
    let options = kinds.into_iter().enumerate().map(|(i, kind)| ApprovalOption { id: i.to_string(), kind, detail: None }).collect();
    Body::Approval { answers: None, worker: None, resolution, request: ApprovalRequest { id: ApprovalId { connection: ConnectionId(2), serial: 1 }, operation: None, subject, reason: None, blocking: true, options } }
}

fn questions(answered: bool) -> Body {
    let choices = [("Windows", "Run with the native file watcher."), ("Linux", "Check file permissions on ext4."), ("WSL", "Keep the project in its original distribution.")]
        .into_iter()
        .map(|(label, description)| QuestionChoice { label: label.into(), description: description.into() })
        .collect();
    let item = Question { id: "platform".into(), header: "Test matrix".into(), text: "Which environments should we include?".into(), multiple: true, choices, free_text: true, secret: false, optional: false };
    approval(ApprovalSubject::Questions(vec![item]), vec![ApprovalChoice::Answer, ApprovalChoice::Deny], answered.then_some(ApprovalResolution::Answered))
}

fn command(kind: CommandRequest) -> Body {
    use ApprovalChoice::*;
    approval(
        ApprovalSubject::Command { command: "cargo test --offline --test startup -- --test-threads=2".into(), cwd: Some("/work/orchard".into()), extra: vec![], kind },
        vec![AllowOnce, AllowSession, AllowRule { rule: "cargo test --offline --test startup".into() }, AllowMode { mode: "workspace-write".into(), destination: "session".into() }, Deny, DenyAndStop],
        None,
    )
}

fn plan() -> Body {
    Body::Plan {
        key: "startup".into(),
        steps: [("Read the trace", PlanStatus::Done), ("Compare startup times with an empty index and a warm cache", PlanStatus::Active), ("Report regressions", PlanStatus::Pending)].into_iter().map(|(s, status)| PlanStep { text: s.into(), status }).collect(),
        proposal: None,
    }
}

fn images() -> Vec<Body> {
    ["panorama.png", "column.png", "missing.png"].into_iter().map(|name| Body::Image { key: name.into(), image: ImageSource::Path(name.into()), alt: name.into() }).collect()
}

fn stream(s: &str) -> Body {
    Body::Assistant { key: NativeId::unique(), text: s.into(), complete: false, summary: None, duration_ms: None }
}

fn analysis(ru: bool) -> Body {
    let rows = (1..=8)
        .map(|i| {
            let files = 1240 * i;
            let ms = 14 + i * 4;
            if ru {
                format!("**Проект {i}.** Проверили {files} файлов за {ms} мс. Редактор восстановил вкладки до окончания проверки. Изменения в открытом файле сохранились, позиция курсора осталась прежней.")
            } else {
                format!("**Project {i}.** The scan covered {files} files in {ms} ms. The editor restored the tabs before the scan finished. The last file still had its unsaved changes and the cursor was on the same line.")
            }
        })
        .collect::<Vec<_>>();
    prose(rows.join("\n\n"))
}

#[derive(Default)]
struct Page {
    blocks: Vec<Body>,
    expanded: Vec<Expanded>,
    selection: Option<(TextPosition, TextPosition)>,
    detail: ActivityDetail,
}

fn page(blocks: Vec<Body>) -> Page {
    Page { blocks, ..Page::default() }
}
fn open(body: Body, operations: &[u32]) -> Page {
    let mut expanded: Vec<_> = std::iter::once(None).chain(operations.iter().copied().map(Some)).map(|operation| Expanded::new(BlockId(0), operation)).collect();
    if let Body::Work(group) = &body {
        expanded.extend(operations.iter().map(|&index| index + group.reasoning.len() as u32).filter(|&i| i > 0).map(|i| Expanded { block: BlockId(0), operation: None, section: Some(i) }));
    }
    Page { expanded, ..page(vec![body]) }
}

fn gallery() -> Vec<(&'static str, Page)> {
    use ApprovalChoice::*;
    use OperationStatus::*;
    let tool = approval(ApprovalSubject::Tool { name: "Read trace".into(), input: r#"{"path":"results/startup.json"}"#.into() }, vec![Grant { access: "results/".into(), whole_session: false }, Grant { access: "results/".into(), whole_session: true }, Deny], None);
    let edit = approval(ApprovalSubject::Edit { changes: changes().into_iter().take(4).collect() }, vec![AllowOnce, AllowSession, Deny], None);
    let mut delivery = vec![Body::Boundary { compacted: false, automatic: false }, user("Проверь старую версию.", Delivery::Rejected), user("Сравни с текущей.", Delivery::Unconfirmed), Body::Boundary { compacted: true, automatic: true }];
    for (severity, s) in [(Severity::Info, "Cache restored"), (Severity::Warning, "Index is stale"), (Severity::Error, "Could not open the report")] {
        delivery.push(Body::Notice { severity, text: s.into(), detail: Some("results/startup.json".into()) });
    }
    let at = |b| TextPosition { block: BlockId(b), leaf: Leaf::Text, byte: 0, after: false };
    let mut selected = page(vec![prose("## Compare\n\nOpen `src/main.rs` or [the report](docs/report.md).\n\n> A second run uses the cache.\n\n```rust\nlet name = \"Orchard\";\nlet count = 24;\n```"), prose("End of selection.")]);
    selected.selection = Some((at(0), at(1)));
    let mut gallery = vec![
        ("reading", page(article())),
        ("table", page(vec![table()])),
        ("selected", selected),
        ("code", page(samples())),
        ("details", open(details(), &[0, 1])),
        ("diff", open(details(), &[1])),
        ("delivery", page(delivery)),
        ("images", page(images())),
        ("questions", page(vec![questions(false)])),
        ("answered", open(questions(true), &[])),
        ("command", page(vec![command(CommandRequest::Run)])),
        ("stdin", page(vec![command(CommandRequest::WriteStdin)])),
        ("human", page(vec![command(CommandRequest::HumanOnly)])),
        ("edit", page(vec![edit])),
        ("tool", page(vec![tool])),
        ("plan", page(vec![plan(), analysis(false)])),
        ("report", page(vec![analysis(true)])),
        ("diff-tail", open(details(), &[1])),
        ("links", page(vec![prose(r"See `C:\work\Мой файл.rs:2:5`, /work/orchard/src/main.rs, file:///work/report.txt and (https://example.org/a_(b)).")])),
        ("stream", page(vec![stream("| File | Time |\n|---|---|\n| main.rs | 4"), stream("See [the full trace](reports/sta"), stream("```rust\nfn load() {\n    let index =")])),
    ];
    for (label, status) in [("running", Running), ("finished", Succeeded), ("failed", Failed), ("denied", Denied), ("cancelled", Cancelled)] {
        gallery.push((label, open(work(status), &[])))
    }
    gallery
}

fn render(stage: &mut Stage, pages: Vec<Page>, ru: bool, dark: bool, name: &str, size: (u32, u32)) {
    let mut reading = Reading(App::new(ru));
    let root = TargetPath { target: Target::Local, path: "/work/orchard".into() };
    let project = Project { id: ProjectId(1), name: "Orchard".into(), workspaces: vec![Workspace { id: WorkspaceId(1), root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: 0 };
    let mut snap = Snapshot { projects: vec![project], settings: Settings { language: Language::System, sidebar_open: false, reduce_motion: true, theme: if dark { ThemeChoice::Dark } else { ThemeChoice::Light }, ..Settings::default() }, ..Snapshot::default() };
    snap.settings.activity_detail = pages[0].detail;
    snap.settings.sidebar_open = name.starts_with("quota-error");
    let mut children = vec![];
    let mut batches = vec![];
    let count = pages.len();
    for (i, page) in pages.into_iter().enumerate() {
        let id = i as u64 + 1;
        let session = SessionId::fresh();
        children.push(Node::Pane(Pane { id: PaneId(id), active: Some(TabId(id)), tabs: vec![Tab { id: TabId(id), session: Some(session), pinned: false }] }));
        let meta = SessionMeta {
            history: Default::default(),
            id: session,
            project: ProjectId(1),
            workspace: WorkspaceId(1),
            root: root.clone(),
            provider: if name.starts_with("quota-error") { ProviderKind::Codex } else { ProviderKind::ALL[i % 2] },
            title: ["Startup", "Cache", "Trace", "Review"][i].into(),
            facts: None,
            external_id: Some("orchard".into()),
            titled_by_user: true,
            settings: Default::default(),
            pinned: false,
            archived: false,
            created_ms: 0,
            active_ms: 0,
        };
        let view = ViewState { expanded: page.expanded, selection: page.selection, ..ViewState::default() };
        snap.sessions.push(StoredSession { meta, view, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default() });
        if name.starts_with("quota-error") {
            let connection = ConnectionId(2);
            let mut state = syntra_core::session::SessionState::new(session, Default::default());
            state.connecting(connection);
            let mut emit = |event| state.apply(SessionEvent { session, connection, scope: Scope::Foreground, at_ms: 100, event });
            let quota = syntra_core::phrase!("Usage limit reached. Check usage to see when it resets.", "Лимит использования исчерпан. Проверьте время обновления в разделе лимитов.");
            emit(AgentEvent::TurnStarted { turn: "a".into(), origin: TurnOrigin::Unknown });
            emit(AgentEvent::UserMessage { key: "prompt".into(), text: syntra_core::phrase::pick(syntra_core::phrase!("Check the startup time.", "Проверь время запуска."), ru).into_owned().into(), steering: false });
            emit(AgentEvent::Notice { severity: Severity::Error, text: "Codex could not finish the turn".into(), detail: None });
            emit(AgentEvent::Notice { severity: Severity::Error, text: quota.into(), detail: None });
            emit(AgentEvent::TurnEnded { turn: "a".into(), outcome: TurnOutcome::Failed { message: quota.into() } });
            batches.push(state.take_batch().unwrap());
            continue;
        }
        let mut status = SessionStatus { connection: Some(ConnectionId(2)), ..SessionStatus::default() };
        let mut changes = vec![];
        for (n, body) in page.blocks.into_iter().enumerate() {
            let id = BlockId(n as u32);
            if let Body::Approval { request, resolution: None, .. } = &body {
                status.approvals.push(PendingApproval { block: id, request: request.clone(), worker: None, answered: false, failures: 0 })
            }
            let block = Arc::new(Block { id, body, revision: 1, at_ms: 0 });
            changes.push(Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } });
        }
        changes.push(Change::Status(Box::new(status)));
        batches.push(Batch { session, from: 0, through: changes.len() as u64, changes: Arc::new(changes) });
    }
    let root = if count == 1 { children.remove(0) } else { Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.25; 4] }) };
    snap.layout = Some(Layout::try_from(LayoutState { root: Some(root), focused: Some(PaneId(1)), ..Default::default() }).unwrap());
    reading.0.update(Update::Loaded(Box::new(snap)));
    stage.screen.prepare(&mut reading);
    if name.starts_with("quota-error") {
        reading.event(Event::Focus(false), &mut stage.desk);
    }
    let mut streaming = Vec::new();
    for b in batches {
        if name.ends_with("-stream") {
            for item in b.changes.iter() {
                if let Change::Block { patch: Patch::Put { block, .. }, .. } = item {
                    if let Body::Assistant { text, .. } = &block.body {
                        let suffix = ["2", "rt", " Cache::open("][block.id.0 as usize];
                        let patch = Patch::AppendText { block: block.id, revision: 2, at: text.len() as u64, text: suffix.into(), lines: 0 };
                        streaming.push(Change::Block { stream: Scope::Foreground, patch });
                    }
                }
            }
            reading.0.update(Update::Session(b.clone()));
            stage.screen.prepare(&mut reading);
            let before = reading.accessibility().unwrap();
            let next = Batch { session: b.session, from: b.through, through: b.through + streaming.len() as u64, changes: Arc::new(std::mem::take(&mut streaming)) };
            reading.0.update(Update::Session(next));
            stage.screen.prepare(&mut reading);
            let after = reading.accessibility().unwrap();
            assert!(stage::has(&after, Role::Text, "Cache::open("));
            let tops = |t: &Tree| nodes(t, Role::ListItem).iter().map(|n| n.bounds.y).collect::<Vec<_>>();
            assert_eq!(tops(&before), tops(&after));
            continue;
        }
        reading.0.update(Update::Session(b))
    }
    for _ in 0..5 {
        let frame = stage.screen.prepare(&mut reading);
        let mut images = false;
        for e in reading.0.take_effects() {
            if let Effect::DecodeImage { key, source: ImageSource::Path(path), .. } = e {
                let image = match path.as_str() {
                    "column.png" => Some((4, 1600)),
                    "panorama.png" => Some((1600, 4)),
                    _ => None,
                }
                .map(|(width, height)| DecodedImage { width, height, original: (width, height), rgba: [80, 160, 120, 255].repeat((width * height) as usize) })
                .ok_or_else(|| "Missing".to_string());
                reading.0.update(Update::Image { key, image });
                images = true;
            }
        }
        if !images && frame.next.is_none_or(|d| !d.is_zero()) {
            break;
        }
    }
    let tree = reading.accessibility().unwrap();
    assert_eq!(nodes(&tree, Role::List).len(), count);
    assert!(nodes(&tree, Role::ListItem).len() >= count, "{name}");
    if name.starts_with("prompt-") {
        let more = if ru { "Показать полностью" } else { "Show more" };
        let less = if ru { "Свернуть" } else { "Show less" };
        let toggle = nodes(&tree, Role::ToggleButton).into_iter().find(|n| n.name == more).unwrap();
        assert_eq!(toggle.expanded, Some(false));
        assert!(toggle.bounds.w > 72.);
        assert!(!stage::has(&tree, Role::Text, "timings.csv"));
        if name.starts_with("prompt-expanded") {
            let (x, y) = stage::center(toggle.bounds);
            for event in [Event::MouseMove { x, y, mods: Mods::NONE }, Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }] {
                reading.event(event, &mut stage.desk);
                stage.screen.prepare(&mut reading);
            }
            let opened = reading.accessibility().unwrap();
            assert!(nodes(&opened, Role::ToggleButton).iter().any(|n| n.name == less && n.expanded == Some(true)));
            assert!(stage::has(&opened, Role::Text, "timings.csv"));
            assert!((nodes(&tree, Role::ListItem)[0].bounds.y - nodes(&opened, Role::ListItem)[0].bounds.y).abs() < 0.01);
        }
    }
    if name.starts_with("timeline-") {
        let headings = nodes(&tree, Role::ToggleButton);
        let title = |label: &str| headings.iter().find(|node| node.name.contains(label)).unwrap_or_else(|| panic!("{name} / {label}")).bounds;
        if name.ends_with("detailed") {
            assert!(title("git status").y < title("до.png").y);
            assert!(title("до.png").y < title("git diff").y);
            assert!(title("git diff").y < title("после.png").y);
        } else {
            let commands = title("Выполнил 4 команды");
            let images = title("Просмотрел 2 изображения");
            let changes = title("Изменил 2 файла");
            assert!(!stage::has(&tree, Role::Text, "1 ошибка"));
            if name.ends_with("compact") {
                assert_eq!(commands, images);
                assert_eq!(commands, changes);
            } else {
                assert!(commands.y < images.y && images.y < changes.y);
            }
        }
    }
    if name.ends_with("-images") {
        assert!(nodes(&tree, Role::Image).iter().any(|n| n.bounds.w == 24.));
        assert!(nodes(&tree, Role::Image).iter().any(|n| n.bounds.h == 24.));
    }
    if name.ends_with("-diff-tail") {
        let button = nodes(&tree, Role::Button).into_iter().find(|n| n.name == if ru { "Показать ещё" } else { "Show more" }).unwrap();
        reading.event(Event::A11yInvoke(button.id), &mut stage.desk);
        stage.screen.prepare(&mut reading);
        let updated = reading.accessibility().unwrap();
        let row = nodes(&updated, Role::Text).into_iter().find(|n| n.name.starts_with("+case_")).unwrap();
        let (x, y) = stage::center(row.bounds);
        reading.event(Event::Wheel { x, y, dx: 0., dy: -50000., precise: true, mods: Mods::NONE }, &mut stage.desk);
        stage.screen.prepare(&mut reading);
        assert!(stage::has(&reading.accessibility().unwrap(), Role::Text, "+case_2000,enabled"));
    }
    if name.ends_with("-links") {
        let (x, y) = stage::center(nodes(&tree, Role::Link).last().unwrap().bounds);
        reading.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut stage.desk);
        stage.screen.prepare(&mut reading);
    }
    if name.ends_with("-delivery") {
        assert_eq!(stage::count(&tree, Role::Button, if ru { "Отправить снова" } else { "Send again" }), 1);
    }
    if name.contains("questions") {
        let linux = nodes(&tree, Role::ToggleButton).into_iter().find(|n| n.name.contains("Linux")).unwrap();
        reading.event(Event::A11yInvoke(linux.id), &mut stage.desk);
        stage.screen.prepare(&mut reading);
        let choice = nodes(&tree, Role::ToggleButton).into_iter().find(|n| n.name.contains("Windows")).unwrap().bounds;
        let (x, y) = stage::center(choice);
        for event in [
            Event::MouseMove { x, y, mods: Mods::NONE },
            Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE },
            Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE },
            Event::Key { key: Key::Tab, mods: Mods::NONE, pressed: true, repeat: false },
        ] {
            reading.event(event, &mut stage.desk);
            stage.screen.prepare(&mut reading);
        }
    }
    if let Some(dir) = std::env::var_os("SYNTRA_SHOTS").map(PathBuf::from) {
        fs::create_dir_all(&dir).unwrap();
        let image = stage.screen.shot(&mut reading).unwrap();
        #[cfg(windows)]
        let pixels = image.rgba;
        #[cfg(target_os = "linux")]
        let pixels = image.pixels;
        stage::png(fs::File::create(dir.join(format!("{name}.png"))).unwrap(), size.0, size.1, &pixels);
    }
    if name.starts_with("quota-error") {
        let working = if ru { "В работе  0" } else { "Working  0" };
        assert!(stage::has(&tree, Role::Button, working));
        reading.event(Event::Focus(true), &mut stage.desk);
        stage.screen.prepare(&mut reading);
        let tree = reading.accessibility().unwrap();
        assert!(!stage::has(&tree, Role::Button, working));
        let label = if ru { "Показать лимиты" } else { "View usage limits" };
        assert_eq!(stage::count(&tree, Role::Button, label), 1);
        assert!(!stage::has(&tree, Role::Text, "Codex could not finish the turn"));
        stage.screen.prepare(&mut reading);
        let viewed = reading.accessibility().unwrap();
        assert!(!nodes(&viewed, Role::Button).iter().any(|n| n.name.starts_with(if ru { "В работе  " } else { "Working  " })));
        let tab = nodes(&viewed, Role::Tab).into_iter().find(|n| n.selected == Some(true)).unwrap();
        let row = nodes(&viewed, Role::TreeItem).into_iter().find(|n| n.name.starts_with("Startup")).unwrap();
        for node in [tab, row] {
            assert!(node.name.ends_with(if ru { "· Ошибка" } else { "· Failed" }), "{}", node.name);
            assert!(node.help.as_ref().is_some_and(|s| s.contains(if ru { "Лимит использования исчерпан" } else { "Usage limit reached" })));
        }
        let button = nodes(&tree, Role::Button).into_iter().find(|n| n.name == label).unwrap();
        reading.event(Event::A11yInvoke(button.id), &mut stage.desk);
        stage.screen.prepare(&mut reading);
        assert!(!nodes(&reading.accessibility().unwrap(), Role::Menu).is_empty());
    }
    if name.ends_with("-questions") {
        let current = reading.accessibility().unwrap();
        let reply = nodes(&current, Role::Button).into_iter().find(|n| n.name == if ru { "Ответить" } else { "Answer" }).unwrap();
        reading.event(Event::A11yInvoke(reply.id), &mut stage.desk);
        let replies: Vec<_> = reading
            .0
            .take_effects()
            .into_iter()
            .filter_map(|effect| {
                let Effect::Agent(envelope) = effect else { return None };
                let syntra_core::command::AgentCommand::ResolveApproval { answers, .. } = envelope.command else { return None };
                Some(answers)
            })
            .collect();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0["platform"], ["Linux", "Windows"]);
    }
}

fn timeline_modes(stage: &mut Stage) {
    stage.resize(1280, 900, 1.);
    let mut group = WorkGroup::default();
    for (i, cmd) in ["git status", "git diff --stat", "cargo test --test startup", "cargo fmt --check"].into_iter().enumerate() {
        let mut op = operation(OperationKind::Command, if i == 2 { OperationStatus::Failed } else { OperationStatus::Succeeded });
        let command = &mut Arc::make_mut(&mut op).operation;
        command.title = cmd.to_owned();
        command.input = Some(format!("bash -lc '{cmd}'").into());
        command.invocation = Some(Invocation::CommandLine);
        group.operations.push(op);
        group.order.push(WorkItem::Operation);
        if let Some(&name) = ["до.png", "после.png"].get(i) {
            group.images.push(ViewedImage { at_ms: 0, key: name.into(), operation: None, image: ImageSource::Path(name.into()), alt: name.into() });
            group.order.push(WorkItem::Image);
        }
    }
    for path in ["src/cache.rs", "tests/startup.rs"] {
        let mut op = operation(OperationKind::Edit, OperationStatus::Succeeded);
        Arc::make_mut(&mut op).result.changes.push(FileChange {
            kind: ChangeKind::Modify,
            path: path.into(),
            moved_to: None,
            added: 4,
            removed: 1,
            diff: Some("@@ -1 +1,4 @@\n-let ttl = 15;\n+let ttl = 60;\n+let now = Instant::now();\n+let cache = Cache::new(ttl);\n+cache.warm(now);".into()),
        });
        group.operations.push(op);
        group.order.push(WorkItem::Operation);
    }
    let mut verify = operation(OperationKind::Command, OperationStatus::Succeeded);
    Arc::make_mut(&mut verify).output.text = "test cold ... ok".into();
    let history = vec![
        user("Проверь время запуска после прогрева кэша и исправь тест холодного старта.", Delivery::Accepted),
        prose("Сравню два профиля запуска и проверю, когда тест создаёт новый индекс."),
        Body::Work(group),
        prose("Тест повторно использовал прогретый индекс. Теперь перед замером создаётся пустой кэш. Запускаю проверку ещё раз."),
        Body::Work(WorkGroup { operations: vec![verify], ..Default::default() }),
        prose("Тест прошёл. Холодный запуск занимает **82 мс**, повторный — **28 мс**."),
    ];
    for (name, detail) in [("compact", ActivityDetail::Compact), ("standard", ActivityDetail::Standard), ("detailed", ActivityDetail::Detailed)] {
        let page = Page { detail, ..page(history.clone()) };
        render(stage, vec![page], true, true, &format!("timeline-{name}"), (1280, 900));
    }
}

fn prompt_folding_surface(stage: &mut Stage) {
    let ru = "Проверь время запуска приложения.\n\n1. Сравни два профиля\n   • Новый проект с пустой базой\n   • Рабочий проект с историей\n\n2. Замерь время до первого кадра\n   • Холодный запуск\n   • Повторный запуск\n\n3. Сравни расход памяти после загрузки.\n4. Сохрани результаты в timings.csv.";
    let en = "Measure application startup time.\n\n1. Compare two profiles\n   • New project with an empty database\n   • Existing project with chat history\n\n2. Measure time to first frame\n   • Cold start\n   • Warm start\n\n3. Compare memory usage after opening the project.\n4. Save the results to timings.csv.";
    for (russian, scale, lang, prompt, answer) in [
        (true, 1., "ru", ru, "Замерил оба профиля. При повторном запуске окно открывается за **28 мс**. Подробные результаты сохранил в таблице."),
        (false, 1.25, "en", en, "I measured both profiles. A warm start took **28 ms**. I saved the results in the spreadsheet."),
    ] {
        stage.resize(1280, 900, scale);
        for state in ["folded", "expanded"] {
            render(stage, vec![page(vec![user(prompt, Delivery::Accepted), prose(answer)])], russian, russian, &format!("prompt-{state}-{lang}"), (1280, 900));
        }
    }
}

fn terminal_quota_error_surface(stage: &mut Stage) {
    for (ru, w, name) in [(true, 1280, "quota-error-ru"), (false, 820, "quota-error-en")] {
        stage.resize(w, 720, 1.);
        render(stage, vec![page(Vec::new())], ru, ru, name, (w, 720));
    }
}

#[test]
#[ignore = "native signed counters across four device scales"]
fn signed_geometry() {
    let _shop = Workshop::new();
    let mut stage = Stage::open(false, 1280, 720, 1.);
    let mut group = WorkGroup::default();
    for (name, added, removed) in [("index.rs", 0, 0), ("memo.rs", 7, 1), ("driver.rs", 1247, 324)] {
        let mut op = operation(OperationKind::Edit, OperationStatus::Succeeded);
        Arc::make_mut(&mut op).result.changes.push(FileChange { kind: ChangeKind::Modify, path: name.into(), moved_to: None, added, removed, diff: None });
        group.operations.push(op);
        group.order.push(WorkItem::Operation);
    }
    for dpi in [100, 125, 150, 200] {
        let size = (1120 * dpi / 100, 700 * dpi / 100);
        stage.resize(size.0, size.1, dpi as f32 / 100.);
        let mut content = open(Body::Work(group.clone()), &[0, 1, 2]);
        content.detail = ActivityDetail::Detailed;
        content.blocks.push(Body::Assistant { key: NativeId::unique(), text: "Changes complete.".into(), complete: true, summary: Some(Arc::new(TurnSummary { files: Some(3), added: 1254, removed: 325, ..Default::default() })), duration_ms: Some(1600) });
        render(&mut stage, vec![content], false, true, &format!("counts-{dpi}"), size);
    }
    stage.close();
}

#[test]
fn reading_surface() {
    let _shop = Workshop::new();
    let mut stage = Stage::open(false, 1280, 720, 1.);
    terminal_quota_error_surface(&mut stage);
    if std::env::var_os("SYNTRA_QUOTA_SHOTS_ONLY").is_some() {
        stage.close();
        return;
    }
    prompt_folding_surface(&mut stage);
    if std::env::var_os("SYNTRA_PROMPT_SHOTS_ONLY").is_some() {
        stage.close();
        return;
    }
    timeline_modes(&mut stage);
    for (w, h) in [(1280, 720), (1366, 768), (1920, 1080)] {
        for scale in [1., 1.5] {
            stage.resize(w, h, scale);
            for (ru, lang) in [(false, "en"), (true, "ru")] {
                for (dark, theme) in [(true, "dark"), (false, "light")] {
                    let tag = format!("{lang}-{theme}-{w}x{h}-{scale}");
                    let pages = match w {
                        1366 => vec![page(vec![plan(), table()]), open(details(), &[1]), page(vec![command(CommandRequest::Run)]), page(vec![user("Проверь миграцию.", Delivery::Unconfirmed), work(OperationStatus::Failed), questions(false)])],
                        1280 => vec![page(vec![article().remove(1), details(), stream("```rust\nlet cache = Cache::open(path)?;")])],
                        _ => vec![page(article())],
                    };
                    render(&mut stage, pages, ru, dark, &tag, (w, h));
                    if w == 1920 && scale == 1. && ru == dark {
                        for (name, page) in gallery() {
                            render(&mut stage, vec![page], ru, dark, &format!("{tag}-{name}"), (w, h))
                        }
                    }
                }
            }
        }
    }
    stage.close();
}
