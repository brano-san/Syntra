use super::{stage, Case, Scene};
use std::fmt::Write;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use syntra_core::{
    event::*,
    git::GitStats,
    ids::*,
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    records::*,
    session::{Batch, SessionState},
    target::{Target, TargetPath},
    transcript::Body,
};
use syntra_ui::effect::{Snapshot, StoredSession, Update};

fn layout(case: Case) -> Layout {
    let pane = |i| {
        let tab = Tab { id: TabId(i), session: Some(SessionId(i)), pinned: false };
        Node::Pane(Pane { id: PaneId(i), active: Some(tab.id), tabs: vec![tab] })
    };
    let pair = |axis, a, b| Node::Split(Split { axis, children: vec![a, b], weights: vec![0.5; 2] });
    let root = if matches!(case, Case::Scroll(_)) {
        pair(Axis::Horizontal, pane(1), pane(2))
    } else if case == Case::Four {
        pair(Axis::Vertical, pair(Axis::Horizontal, pane(1), pane(2)), pair(Axis::Horizontal, pane(3), pane(4)))
    } else {
        pane(1)
    };
    Layout::try_from(LayoutState { root: Some(root), focused: Some(PaneId(1)), ..Default::default() }).unwrap()
}

fn image() -> ImageSource {
    let mut rgba = Vec::with_capacity(1280 * 720 * 4);
    for y in 0..720 {
        for x in 0..1280 {
            rgba.extend_from_slice(&[(x / 5) as u8, (y / 3) as u8, ((x + y) / 8) as u8, 255]);
        }
    }
    let mut bytes = vec![];
    stage::png(&mut bytes, 1280, 720, &rgba);
    ImageSource::Encoded { media_type: "image/png".into(), bytes: bytes.into() }
}

fn diff() -> FileChange {
    let mut text = String::from("@@ -1,10000 +1,10000 @@\n");
    for i in 0..10_000 {
        writeln!(text, "-let old = {i};\n+let new = {i};").unwrap();
    }
    FileChange { path: "src/index.rs".into(), moved_to: None, kind: ChangeKind::Modify, added: 10_000, removed: 10_000, diff: Some(text.into()) }
}

fn batch(meta: &SessionMeta, case: Case, running: bool, view: &mut ViewState) -> Batch {
    use AgentEvent::*;
    let session = meta.id;
    let connection = ConnectionId::fresh();
    let mut state = SessionState::new(session, Default::default());
    state.connecting(connection);
    let mut emit = |event| assert!(state.apply(SessionEvent { session, connection, at_ms: meta.active_ms, scope: Scope::Foreground, event }));
    emit(Ready(SessionReady { external_id: meta.external_id.clone().unwrap(), cwd: meta.root.path.to_string(), settings: meta.settings.clone(), executable: None, provider_version: None, capabilities: Capabilities { interrupt: true, ..Default::default() } }));
    emit(UserMessage {
        key: "request".into(),
        text: match case {
            Case::Scroll(0 | 1) if session == SessionId(1) => "Проверь изменения и собери таблицу.".into(),
            Case::Scroll(words) if session == SessionId(1) => "Inspect each frame before drawing.\nCheck the next line too.\n".repeat(words / 10),
            _ => format!("Check the latest changes for {}.", meta.title),
        }
        .into(),
        steering: false,
    });
    emit(TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });
    if case == Case::Scroll(1) && session == SessionId(1) {
        let header = "| Column ".repeat(20) + "|\n" + &"|---".repeat(20) + "|\n";
        let row = "| 1234".repeat(20) + "|\n";
        emit(TextFinished { key: "answer".into(), text: (header + &row.repeat(1000)).into() });
    } else if case == Case::Scroll(0) && session == SessionId(1) {
        let header = "Изменения отправлены в `master`, коммит `33bda89`. Рабочее дерево чистое.\n\nЗапусти `cargo test` и затем `cargo clippy`. Открой файл `src/main.rs`.\n\n**Важно:** используй `--release` при сборке. Значение `true` отличается от `false`.\n\n";
        let table = "| Приоритет | Задача | Почему | Результат | Статус | Исполнитель | Комментарий | Запуск |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n".to_string()
            + &"| 1 | Проверить `cargo test` | Новая версия | Сборка | В работе | Команда | [Документы](https://example.org) | Windows |\n".repeat(4);
        emit(TextFinished { key: "answer".into(), text: format!("{header}{table}").into() });
    } else {
        emit(TextFinished { key: "answer".into(), text: "### Review\n\nThe lookup now uses a **prefix index**.\n\n| Metric | Before | After |\n|---|---:|---:|\n| Search | 82 ms | 7 ms |\n\n```rust\nlet rows = index.search(prefix);\n```".into() });
    }
    if session == SessionId(1) && case == Case::Diff {
        emit(OperationStarted { key: "edit".into(), operation: Operation { invocation: None, kind: OperationKind::Edit, title: "src/index.rs".into(), input: None, cwd: None, paths: vec![], background: false } });
        emit(OperationFinished { key: "edit".into(), result: OperationResult { status: OperationStatus::Succeeded, changes: vec![diff()], ..OperationResult::running() } });
    }
    if session == SessionId(1) && case == Case::Image {
        emit(Image { key: "chart".into(), image: image(), alt: "Search latency".into() });
    }
    if !running {
        emit(TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
    }
    if let Some(block) = state.transcript().live().find(|block| matches!(block.body, Body::Work(_))) {
        view.expanded = [None, Some(0)].map(|operation| Expanded::new(block.id, operation)).to_vec();
    }
    state.take_batch().unwrap()
}

pub(super) fn workspace(case: Case) -> (Scene, Vec<Update>) {
    workspace_at(case, Language::English, 10_000)
}

pub(super) fn workspace_at(case: Case, language: Language, elapsed_ms: i64) -> (Scene, Vec<Update>) {
    workspace_fixture(case, language, elapsed_ms, false)
}
pub(super) fn workspace_fixture(case: Case, language: Language, elapsed_ms: i64, offers: bool) -> (Scene, Vec<Update>) {
    let settings = Settings { language, theme: ThemeChoice::Dark, appearance: Appearance { collapse_prompts: false, transparent: case == Case::Transparent, shimmer: case != Case::StaticTen, ..Default::default() }, ..Default::default() };
    let mut snapshot = Snapshot { settings, layout: Some(layout(case)), targets: vec![Target::Local], ..Default::default() };
    let mut updates = vec![];
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    for (i, name) in ["Atlas", "Relay", "Harbor"].into_iter().enumerate() {
        let project = ProjectId(i as u64 + 1);
        let workspace = WorkspaceId(project.0);
        let root = TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() };
        snapshot.projects.push(Project { id: project, name: name.into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: i as i64 });
        if case == Case::Git {
            let stats = GitStats { worktree: root.path.to_string(), branch: "perf/search".into(), baseline: Some("HEAD".into()), additions: 125, deletions: 73, changed: 8, unstaged: 8, ..Default::default() };
            updates.push(Update::Git { root: root.clone(), stats: Some(Arc::new(stats)) });
        }
        for task in ["Address search", "Tile cache", "Prefix index", "Checkout flow", "Windows build", "Release notes", "Queue retries"] {
            let n = snapshot.sessions.len() + 1;
            let meta = SessionMeta {
                history: Default::default(),
                id: SessionId(n as u64),
                project,
                workspace,
                root: root.clone(),
                facts: None,
                provider: ProviderKind::ALL[n % 2],
                external_id: Some(NativeId::unique()),
                title: format!("{task} · {name}"),
                titled_by_user: true,
                settings: Default::default(),
                pinned: false,
                archived: false,
                created_ms: now - elapsed_ms - 50_000,
                active_ms: now - elapsed_ms,
            };
            let mut view = ViewState::default();
            let running = if matches!(case, Case::Scroll(_)) {
                n == 2
            } else if matches!(case, Case::One | Case::Four) {
                n <= case.running()
            } else {
                n > 1 && n <= case.running() + 1
            };
            if running || n == 1 {
                let batch = batch(&meta, case, running && !offers, &mut view);
                let connection = batch.changes.iter().find_map(|c| if let syntra_core::session::Change::Status(status) = c { status.connection } else { None });
                updates.push(Update::Session(batch));
                if offers {
                    let text = ["Проверь поиск в адресах", "Сравни размеры кеша", "Пересобери индекс", "Запусти тест оформления"][n - 1].to_owned();
                    updates.push(Update::PromptSuggestion { session: meta.id, connection: connection.unwrap(), turn: "turn".into(), text });
                }
            }
            snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view });
        }
    }
    let mut scene = Scene(syntra_ui::App::new(false), None, None);
    scene.0.update(Update::Loaded(Box::new(snapshot)));
    (scene, updates)
}
