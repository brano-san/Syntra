#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
mod questions;
mod queue;
mod paste;
mod prompt_navigation;
mod submit_scroll;
mod scrolling;
mod prompt_suggestions;
mod editor_feedback;
mod login;
mod startup;
mod tab_drafts;
mod preparation;
mod redesign;
mod worktrees;
mod diff;
mod working;
mod activity_cards;
mod sidebar_sections;
mod docking;
mod shared_folders;
mod palette_filters;
mod motion;
mod autoscroll;
mod interactions;
mod links;
mod usage;
mod updates;
mod provider_updates;
mod composer_controls;
mod worker_overlay;
mod child_inspector;
mod feedback;
mod quote;
mod v4;
mod utilities;
mod claude_slash;
mod claude_extra;
mod native;
mod fork;
mod codex_extra;
mod gallery;
mod notification_routes;
mod icons;
mod providers;
mod kimi;
mod qwen;
mod zcode;
mod accounts;
mod desktop;
mod accessibility;
mod focus;
mod history;
mod workload;
mod first_run;
mod input_audit;
mod port_review;
mod update_budget;
use syntra_core::session::{SessionState, Resume};
use syntra_gfx::paragraph::TextLayout;
use syntra_gfx::testing::TestText;
use syntra_gfx::text::FontStyle;
use syntra_gfx::shell::Placement;
use std::path::Path;
#[derive(Default)]
pub(super) struct Window {
    placement: Option<Placement>,
    frames: usize,
    quit: usize,
    captured: bool,
    primary: usize,
    cursor: CursorIcon,
    token: u64,
    copied: String,
    clipboard_failed: bool,
    held_after_failed_paste: bool,
    input_held: bool,
    marks: usize,
    announcement: String,
    compositions_cancelled: usize,
}
impl WindowCx for Window {
    fn text_layout(&mut self, text: &str, style: FontStyle, width: f32, line_height: f32, cut: Option<(f32, f32, f32)>) -> Option<TextLayout> {
        Some(TextLayout::plain(&mut Gfx::new(TestText, 1024), text, style, width, line_height, cut))
    }
    fn hide(&mut self) {}
    fn cancel_composition(&mut self) {
        self.compositions_cancelled += 1
    }
    fn request_frame(&mut self) {
        self.frames += 1
    }
    fn set_cursor(&mut self, cursor: CursorIcon) {
        self.cursor = cursor
    }
    fn paste_primary(&mut self, token: u64) -> bool {
        self.primary += 1;
        self.token = token;
        true
    }
    fn capture_pointer(&mut self, v: bool) {
        self.captured = v
    }
    fn set_title(&mut self, _: &str) {}
    fn minimize(&mut self) {}
    fn toggle_maximize(&mut self) {}
    fn placement(&self) -> Option<Placement> {
        self.placement
    }
    fn drag_threshold(&self) -> f32 {
        5.
    }
    fn request_clipboard(&mut self, t: u64) {
        self.token = t
    }
    fn held_after_failed_paste(&self) -> bool {
        self.held_after_failed_paste
    }
    fn mark_held_input(&mut self) -> bool {
        self.marks += usize::from(self.input_held);
        self.input_held
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool {
        if self.clipboard_failed {
            return false;
        }
        self.copied = text.into();
        true
    }
    fn set_clipboard_png(&mut self, _: &[u8]) -> bool {
        false
    }
    fn open_url(&mut self, _: &str) -> bool {
        false
    }
    fn open_path(&mut self, _: &Path) -> bool {
        false
    }
    fn reveal_path(&mut self, _: &Path) -> bool {
        false
    }
    fn pick_files(&mut self, t: u64, _: &str, _: bool) {
        self.token = t
    }
    fn pick_save(&mut self, t: u64, _: &str, _: &str) {
        self.token = t
    }
    fn announce(&mut self, text: &str, _: bool) {
        self.announcement = text.into();
    }
    fn quit(&mut self) {
        self.quit += 1
    }
}
fn info(w: f32, h: f32) -> FrameInfo {
    FrameInfo { width: w, height: h, scale: 1., now: Instant::now(), maximized: false, focused: true }
}
fn apply_all(a: &mut App) {
    while !a.queue.is_empty() {
        a.drain();
    }
}
fn frame(a: &mut App, w: f32) -> Gfx<TestText> {
    let mut g = Gfx::new(TestText, 1024);
    apply_all(a);
    a.frame(&mut g, info(w, 720.));
    g
}
fn key(a: &mut App, c: &mut Window, key: Key, mods: Mods) {
    a.event(Event::Key { key, mods, pressed: true, repeat: false }, c)
}
fn drag(a: &mut App, c: &mut Window, from: Action, x: f32, y: f32, cancel: Option<Event>) {
    let r = a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == from).unwrap().area;
    a.event(Event::MouseDown { x: r.x + r.w / 2., y: r.y + r.h / 2., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, c);
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, c);
    if let Some(e) = cancel {
        a.event(e, c)
    }
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, c)
}
fn project(i: u64, name: &str) -> Project {
    Project {
        id: ProjectId(i),
        name: name.into(),
        workspaces: vec![
            Workspace { id: WorkspaceId(i), root: TargetPath { target: Target::Local, path: format!("D:/Projects/{name}").into() } },
            Workspace { id: WorkspaceId(i + 10), root: TargetPath { target: Target::wsl("guid", "Ubuntu", "dev"), path: format!("/home/dev/{name}").into() } },
        ],
        icon_revision: 0,
        has_icon: false,
        collapsed: false,
        archived: false,
        order: i as i64,
    }
}
fn quotas() -> QuotaCache {
    let mut q = QuotaCache::default();
    let now = now_ms();
    for (i, p) in Settings::default().quota_providers().enumerate() {
        let buckets = [(300, 12. + 60. * i as f32, 130), (10080, 21. + 70. * i as f32, 2880)]
            .map(|(minutes, used, after)| QuotaBucket { id: minutes.to_string(), name: None, window_minutes: Some(minutes), used_percent: Some(used), status: BucketStatus::Normal, resets_at_ms: Some(now + after * 60000) })
            .to_vec();
        for target in [Target::Local, Target::wsl("guid", "Ubuntu", "dev")] {
            q.observe(
                QuotaScope { login: None, provider: p, target },
                now,
                QuotaObservation { account: Some("Demo".into()), plan: Some("Pro".into()), availability: QuotaAvailability::Reported, buckets: buckets.clone(), coverage: QuotaCoverage::Patch, blocked: Some(false) },
            );
        }
    }
    q
}
fn worker(id: &str, title: &str, kind: WorkerKind, parent: Option<&str>) -> Worker {
    Worker { id: id.into(), run: 1, kind, parent: parent.map(Into::into), operation: None, title: title.into(), role: None, status: WorkerStatus::Running, started_ms: None, ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: false }
}
pub(super) fn scene(index: usize) -> App {
    let mut app = App::new(index != 0);
    let mut layout = Layout::new();
    let projects = vec![project(1, "Syntra"), project(2, "Atlas"), project(3, "Studio")];
    let titles = ["Проверка релиза", "История сообщений", "Навигация по вкладкам", "План тестирования", "Доступность интерфейса", "Лимиты и уведомления", "Сборка Linux", "Сетка карточек", "Состояние фильтров", "Метрики проекта", "Синхронизация", "Шрифты и контраст"];
    let mut sessions = vec![];
    let mut batches = vec![];
    let n = [0, 1, 2, 4, 1][index];
    for (i, title) in titles.into_iter().enumerate() {
        let project = &projects[if i < 6 {
            0
        } else if i < 9 {
            1
        } else {
            2
        }];
        let w = &project.workspaces[usize::from(i == 1 || i == 3)];
        let provider = ProviderKind::ALL[(i / 2) % 2];
        let id = SessionId::fresh();
        let meta = SessionMeta {
            history: Default::default(),
            id,
            project: project.id,
            workspace: w.id,
            root: w.root.clone(),
            provider,
            facts: None,
            external_id: Some(format!("demo-{i}").into()),
            settings: ProviderSettings { model: Some(if provider == ProviderKind::Claude { "Sonnet" } else { "Codex" }.into()), effort: Some("high".into()), ..ProviderSettings::default() },
            title: title.into(),
            titled_by_user: true,
            pinned: i == 0,
            archived: false,
            created_ms: 0,
            active_ms: 100 - i as i64,
        };
        sessions.push(StoredSession { meta: meta.clone(), revision: 0, blocks: 0, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() });
        if i >= n {
            continue;
        }
        let tab = if i == 0 { layout.open_tab(layout.focused(), 0).unwrap() } else { layout.open_at(Destination::Root { side: Side::Right }).unwrap() };
        layout.set_session(tab, Some(id)).unwrap();
        let mut state = SessionState::new(id, Resume::default());
        let connection = ConnectionId::fresh();
        state.connecting(connection);
        let mut emit = |event| {
            state.apply(SessionEvent { session: id, connection, at_ms: 1000, scope: Scope::Foreground, event });
        };
        emit(AgentEvent::Ready(SessionReady {
            external_id: "test".into(),
            cwd: meta.root.path.to_string(),
            settings: meta.settings,
            executable: None,
            provider_version: None,
            capabilities: Capabilities { interrupt: true, steer: true, stop_worker: true, ..Capabilities::default() },
        }));
        emit(AgentEvent::UserMessage {
            key: "one".into(), text: ["Проверь, что осталось перед выпуском.", "Как устроено восстановление истории?", "Проверь клавиатурную навигацию.", "Подготовь тесты для режима WSL."][i].into(), steering: false
        });
        emit(AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown });
        emit(AgentEvent::TextFinished {
            key: "first".into(),
            text: [
                "Сначала проверю сборку и изменения после последнего тега. Затем сравню результаты тестов на обеих платформах.",
                "При старте загружается только индекс блоков. Текст подгружается для видимой области и ещё одного экрана по краям.",
                "Проверю переключение между панелями и восстановление закрытой вкладки.",
                "Разделю проверки по целям. Для каждого дистрибутива нужен отдельный рабочий каталог.",
            ][i]
                .into(),
        });
        emit(AgentEvent::OperationStarted { key: "op".into(), operation: Operation { invocation: None, kind: OperationKind::Command, title: "cargo test --workspace".into(), input: None, cwd: None, paths: vec![], background: false } });
        emit(AgentEvent::OperationFinished { key: "op".into(), result: OperationResult { streams: None, status: OperationStatus::Succeeded, exit_code: Some(0), duration_ms: Some(1820), output: Some("Tests passed".into()), changes: vec![], error: None } });
        emit(AgentEvent::TextFinished {
            key: "second".into(),
            text: "**Что уже проверено**\n\n- Открытие проекта и выбор среды\n- Возврат к последнему сообщению\n- Сохранение черновика после перезапуска\n\nВсе проверки прошли. Осталось проверить работу при потере соединения.".into(),
        });
        if i == 0 {
            emit(AgentEvent::WorkerUpserted(worker("builder", "Проверка сборки", WorkerKind::Agent, None)));
            emit(AgentEvent::WorkerUpserted(worker("linux", "Тесты в Ubuntu", WorkerKind::Agent, Some("builder"))));
            emit(AgentEvent::WorkerUpserted(worker("test", "cargo clippy", WorkerKind::Task, None)));
        } else if i == 2 {
            emit(AgentEvent::ApprovalRequested(ApprovalRequest {
                id: ApprovalId { connection, serial: 1 },
                operation: None,
                blocking: true,
                subject: ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] },
                reason: None,
                options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }, ApprovalOption { id: "deny".into(), kind: ApprovalChoice::Deny, detail: None }],
            }))
        }
        batches.push(state.take_batch().unwrap())
    }
    if n == 0 {
        layout.open_tab(layout.focused(), 0).unwrap();
    }
    if n > 1 {
        layout.set_weights(&[], &vec![1.; n]).unwrap()
    }
    layout.focus(layout.focus_history()[0]).unwrap();
    app.update(Update::Loaded(Box::new(Snapshot {
        failures: Default::default(),
        projects,
        sessions,
        layout: Some(layout),
        quota: quotas(),
        settings: Settings {
            provider_defaults: ProviderKind::ALL.map(|p| (p, ProviderDefaults { model: DefaultModel::Provider, effort: None })).into(),
            language: Language::System,
            sidebar_open: index != 3,
            theme: if index == 4 { ThemeChoice::Light } else { ThemeChoice::Dark },
            ..Settings::default()
        },
        targets: vec![Target::Local, Target::wsl("guid", "Ubuntu", "dev")],
    })));
    for b in batches {
        app.update(Update::Session(b))
    }
    apply_all(&mut app);
    app.take_effects();
    app
}
#[test]
fn catalog_and_precedence() {
    for key in crate::strings::ALL {
        for l in [Lang(true), Lang(false)] {
            assert!(!l.t(*key).is_empty())
        }
    }
    let l = Lang(true);
    assert_eq!(l.count(WorkerKind::Agent, 11), "11 агентов");
    assert_eq!(l.count(WorkerKind::Task, 22), "22 задачи");
    assert_eq!(l.count(WorkerKind::Task, 101), "101 задача");
    let a = scene(1);
    let workers = &a.chats[&a.current().unwrap()].workers;
    assert_eq!(workers.active().indicator(), Some(Indicator::Agents(2)));
    assert_eq!(workers.depth(&"linux".into()), 1);
}
#[test]
fn new_drag_has_no_extra_click_and_cancels() {
    let mut a = App::new(false);
    let mut c = Window::default();
    frame(&mut a, 1280.);
    let p = a.layout.focused();
    for cancel in [Event::CaptureLost, Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }] {
        drag(&mut a, &mut c, Action::New(p), 1270., 400., Some(cancel));
        assert_eq!(a.layout.focus_history().len(), 1);
        assert!(!c.captured)
    }
    drag(&mut a, &mut c, Action::New(p), 1270., 400., None);
    assert_eq!(a.layout.focus_history().len(), 2);
    assert_eq!(a.fresh.len(), 2);
    assert!(a.layout.focus_history().iter().all(|p| a.layout.pane(*p).unwrap().tabs.len() == 1))
}
#[test]
fn a_drop_in_the_middle_of_a_pane_joins_its_tabs() {
    let mut a = App::new(false);
    a.settings.reduce_motion = true;
    let mut c = Window::default();
    frame(&mut a, 1280.);
    let left = a.layout.focused();
    drag(&mut a, &mut c, Action::New(left), 1270., 400., None);
    frame(&mut a, 1280.);
    let right = a.layout.focused();
    let middle = |a: &App, pane| {
        let body = a.rails[&pane].body;
        (body.x + body.w / 2., body.y + body.h / 2.)
    };
    let tab = a.active().unwrap();
    let (x, y) = middle(&a, right);
    drag(&mut a, &mut c, Action::Tab(tab), x, y, None);
    assert_eq!(a.layout.home(tab), Some(right));
    let (x, y) = middle(&a, left);
    drag(&mut a, &mut c, Action::Tab(tab), x, y, None);
    assert_eq!(a.layout.home(tab), Some(left));
    assert_eq!(a.layout.pane(left).unwrap().tabs.len(), 2);
    assert_eq!(a.layout.focus_history().len(), 1);
    assert_eq!(a.active(), Some(tab));
}
#[test]
fn moving_live_tab_preserves_address_and_turn() {
    let mut a = scene(2);
    let mut c = Window::default();
    frame(&mut a, 1280.);
    let t = a.active().unwrap();
    let id = a.current().unwrap();
    let live = a.chats[&id].live().unwrap();
    drag(&mut a, &mut c, Action::Tab(t), 1050., 48., None);
    assert_eq!(a.layout.focus_history().len(), 1);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.chats[&id].live(), Some(live.clone()));
    key(&mut a, &mut c, Key::Escape, Mods::NONE);
    assert!(a.field().is_none());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(CommandEnvelope { command: AgentCommand::Interrupt { .. }, .. }))));
    a.run(Action::Stop(id, live.0, live.1.clone()), Rect::default(), &mut c);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::Agent(CommandEnvelope{session,connection,command:AgentCommand::Interrupt{turn}})if *session==id&&*connection==live.0&&turn==&live.1)))
}
#[test]
fn shortcuts() {
    let mut a = scene(0);
    let mut c = Window::default();
    let first = a.active().unwrap();
    let ctrl = Mods::CTRL;
    let shift = Mods::CTRL_SHIFT;
    for _ in 1..9 {
        key(&mut a, &mut c, Key::Char('t'), ctrl)
    }
    let tabs = a.layout.pane(a.layout.focused()).unwrap().tabs.clone();
    assert_eq!(tabs.len(), 9);
    for (i, t) in tabs.iter().enumerate() {
        key(&mut a, &mut c, Key::Char((b'1' + i as u8) as char), ctrl);
        assert_eq!(a.active(), Some(t.id))
    }
    key(&mut a, &mut c, Key::Tab, ctrl);
    assert_eq!(a.active(), Some(first));
    key(&mut a, &mut c, Key::Tab, shift);
    assert_eq!(a.active(), Some(tabs[8].id));
    key(&mut a, &mut c, Key::Char('w'), ctrl);
    assert_eq!(a.layout.closed().len(), 1);
    key(&mut a, &mut c, Key::Char('t'), shift);
    assert_eq!(a.active(), Some(tabs[8].id));
    for (k, kind) in [('k', Panel::Palette), ('f', Panel::Find(a.current().unwrap()))] {
        key(&mut a, &mut c, Key::Char(k), ctrl);
        assert_eq!(a.popup.as_ref().unwrap().kind, kind);
        key(&mut a, &mut c, Key::Escape, Mods::NONE)
    }
    key(&mut a, &mut c, Key::Char('b'), ctrl);
    assert!(!a.settings.sidebar_open);
    let left = a.layout.focused();
    key(&mut a, &mut c, Key::Char('\\'), ctrl);
    let right = a.layout.focused();
    key(&mut a, &mut c, Key::Char('\\'), shift);
    let bottom = a.layout.focused();
    frame(&mut a, 1280.);
    for (k, p) in [(Key::Up, right), (Key::Left, left), (Key::Right, right), (Key::Down, bottom)] {
        key(&mut a, &mut c, k, Mods { alt: true, ..ctrl });
        assert_eq!(a.layout.focused(), p)
    }
    let moving = a.active();
    key(&mut a, &mut c, Key::Up, shift);
    assert_eq!(a.active(), moving);
    assert_eq!(a.layout.focused(), right);
    frame(&mut a, 1280.);
    key(&mut a, &mut c, Key::F(6), Mods::NONE);
    assert_ne!(a.focus, Region::Composer);
    key(&mut a, &mut c, Key::Char('l'), ctrl);
    assert_eq!(a.focus, Region::Composer);
    a.event(Event::Text("draft".into()), &mut c);
    key(&mut a, &mut c, Key::Enter, Mods::SHIFT);
    let id = a.current().unwrap();
    assert_eq!(a.chats[&id].editor.draft.text, "draft\n");
    key(&mut a, &mut c, Key::Enter, Mods::NONE);
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Submit(_))).count(), 1);
    a.chats.get_mut(&id).unwrap().current_mut().unwrap().view.reveal(BlockId(0));
    key(&mut a, &mut c, Key::End, ctrl);
    assert!(!a.chats[&id].current().unwrap().view.following());
    a.focus = Region::Document;
    a.focused = Some(Action::Doc(id));
    key(&mut a, &mut c, Key::End, ctrl);
    assert!(a.chats[&id].current().unwrap().view.following())
}
#[test]
fn quotas_by_width_and_focus_colors() {
    let mut a = scene(2);
    let mut cx = Window::default();
    for width in [960., 1280., 1920.] {
        let g = frame(&mut a, width);
        assert_eq!(a.surface.actions.iter().filter(|v| v.1 == Action::Open(Panel::Quota)).count(), 1);
        let target = |a: &App| a.chats[&a.current().unwrap()].meta.root.target.clone();
        let before_target = target(&a);
        let summary = |a: &App| a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(L::Quota)).unwrap().value.clone().unwrap();
        assert!(summary(&a).contains(&a.lang().target(&before_target)));
        let colors = |g: &Gfx<TestText>| g.dl.instances.iter().filter(|i| i.kind == 1 && i.rect[1] > 36. && i.rect[1] < 580. && i.rect[0] > 285.).map(|i| (i.rect, i.color)).collect::<Vec<_>>();
        let before = colors(&g);
        assert!(!before.is_empty());
        key(&mut a, &mut cx, Key::Right, Mods { alt: true, ..Mods::CTRL });
        let after = colors(&frame(&mut a, width));
        assert_eq!(before, after);
        assert_ne!(before_target, target(&a));
        assert!(summary(&a).contains(&a.lang().target(&target(&a))));
        assert!(!summary(&a).contains(&a.lang().target(&before_target)));
        let rows = a.quotas();
        assert!(matches!(&rows[0].decor, Decor::Usage(_, title) if title.contains(&a.lang().target(&target(&a)))));
        if target(&a).is_local() {
            assert!(matches!(&rows[0].action, Action::Refresh(_, Target::Local)));
        } else {
            assert_eq!(rows[0].action, Action::Disabled);
        }
        key(&mut a, &mut cx, Key::Left, Mods { alt: true, ..Mods::CTRL });
    }
}
#[test]
fn copy_message_and_selection_follow_the_clicked_pane() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1630.);
    let other = a.solved.panes.iter().find(|(pane, _)| *pane != a.layout.focused()).unwrap();
    let session = a.session(a.layout.pane(other.0).unwrap().active.unwrap()).unwrap();
    let user = a.surface.tree.nodes.iter().find(|n| n.role == Role::Text && rect(other.1).contains(n.bounds.x, n.bounds.y) && n.name.starts_with("Как устроено")).unwrap();
    let text = user.name.clone();
    let (x, y) = (user.bounds.x + 3., user.bounds.y + 8.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Right, clicks: 1, mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1630.);
    assert_eq!(a.current(), Some(session));
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name == "Копировать сообщение"));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.copied, text);
    frame(&mut a, 1630.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 2, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    key(&mut a, &mut cx, Key::Apps, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('C'), Mods::CTRL);
    assert_eq!(cx.copied, "Как");
    assert!(a.popup.is_none());
}

#[test]
fn draft_and_target_paste_follow_requester() {
    let mut a = scene(1);
    let mut c = Window::default();
    let id = a.current().unwrap();
    a.choose(id, Choice::Workspace(ProjectId(1), WorkspaceId(11)));
    assert_eq!(a.chats[&id].meta.root.target, Target::Local);
    key(&mut a, &mut c, Key::Char('v'), Mods::CTRL);
    let token = c.token;
    key(&mut a, &mut c, Key::Char('t'), Mods::CTRL);
    a.event(Event::Clipboard { token, content: ClipboardContent { text: Some("original".into()), ..Default::default() } }, &mut c);
    assert!(a.chats[&a.current().unwrap()].editor.draft.text.is_empty());
    assert_eq!(a.chats[&id].editor.draft.text, "original");
    a.save_due(Instant::now(), false);
    assert!(!a.effects.iter().any(|e| matches!(e, Effect::SaveDraft { .. })));
    a.save_due(Instant::now() + Duration::from_secs(1), false);
    let draft = a.take_effects().into_iter().find_map(|e| if let Effect::SaveDraft { draft, .. } = e { Some(draft) } else { None }).unwrap();
    let restored = Chat::stored(StoredSession { meta: a.chats[&id].meta.clone(), revision: 1, blocks: 0, draft, workers: Workers::default(), view: ViewState::default() });
    assert_eq!(restored.editor.draft.text, "original");
    assert_eq!(restored.editor.draft.cursor, 8)
}
#[test]
fn accessibility_reuses_unchanged_trees_and_publishes_draft_edits() {
    let mut app = scene(0);
    frame(&mut app, 1280.);
    let before = app.accessibility().unwrap();
    assert!(app.accessibility_if_changed(&before).is_none());
    app.event(Event::Text("edited draft".into()), &mut Window::default());
    frame(&mut app, 1280.);
    let after = app.accessibility_if_changed(&before).unwrap();
    assert!(after.nodes.iter().any(|node| node.value.as_deref() == Some("edited draft")));
    assert!(app.accessibility_if_changed(&after).is_none());
}

#[test]
fn replacing_a_large_draft_releases_spare_space_and_preserves_undo() {
    let mut editor = Editor::default();
    let large = "п".repeat(64 * 1024);
    editor.insert(&large, false);
    editor.select_all();
    editor.insert("ok", false);
    assert!(editor.draft.text.capacity() < 1024);
    editor.key(Key::Char('z'), Mods::CTRL);
    assert_eq!(editor.draft.text, large);
    editor.key(Key::Char('y'), Mods::CTRL);
    assert_eq!(editor.draft.text, "ok");
    assert!(editor.draft.text.capacity() < 1024);
}
#[test]
fn editor_graphemes_undo_and_ime() {
    let mut e = Editor::default();
    e.insert("a", true);
    e.insert("👩‍💻", true);
    e.insert("е\u{301}", true);
    e.key(Key::Backspace, Mods::NONE);
    assert_eq!(e.draft.text, "a👩‍💻");
    e.key(Key::Backspace, Mods::NONE);
    assert_eq!(e.draft.text, "a");
    e.key(Key::Char('z'), Mods::CTRL);
    assert_eq!(e.draft.text, "a👩‍💻е\u{301}");
    e.key(Key::Char('z'), Mods::CTRL);
    assert!(e.draft.text.is_empty());
    e.key(Key::Char('y'), Mods::CTRL);
    assert_eq!(e.draft.revision, 8);
    let mut a = scene(0);
    let mut c = Window::default();
    a.event(Event::Preedit(Preedit { text: "かな".into(), cursor: Some(3) }), &mut c);
    let mut g = Gfx::new(TestText, 512);
    assert!(a.frame(&mut g, info(1280., 720.)).ime.is_some());
    a.event(Event::Text("仮名".into()), &mut c);
    assert_eq!(a.chats[&a.current().unwrap()].editor.draft.text, "仮名")
}
#[test]
fn no_auto_replay_and_shutdown_once() {
    let mut a = scene(1);
    let mut c = Window::default();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    chat.meta.settings.model = Some("Codex".into());
    chat.status.ready.as_mut().unwrap().capabilities.steer = true;
    a.event(Event::Text("fix".into()), &mut c);
    key(&mut a, &mut c, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let [Effect::Enqueue { item, .. }] = effects.as_slice() else { panic!() };
    assert_eq!(a.chats[&id].editor.draft.text, "fix");
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: true });
    a.drain();
    assert!(a.chats[&id].editor.draft.text.is_empty());
    a.event(Event::Text("steer".into()), &mut c);
    key(&mut a, &mut c, Key::Enter, Mods::CTRL);
    assert!(matches!(&a.take_effects()[..],[Effect::Submit(Submission{session,steer:Some(_),..})] if *session==id));
    for _ in 0..2 {
        a.event(Event::CloseRequested, &mut c)
    }
    assert_eq!(a.take_effects().iter().filter(|e| **e == Effect::Shutdown).count(), 1);
    assert!(a.should_hide());
    a.update(Update::ShutdownComplete { left_running: None });
    a.event(Event::Wake, &mut c);
    assert_eq!(c.quit, 1)
}
#[test]
fn five_compositions() {
    for i in 0..5 {
        for (w, h) in [(1280., 720.), (1920., 1080.)] {
            let mut a = scene(i);
            let mut g = Gfx::new(TestText, 1024);
            a.frame(&mut g, info(w, h));
            if i == 4 {
                a.show(Panel::Workers(a.current().unwrap(), None), Rect::new(420., h - 140., 100., 26.));
                a.frame(&mut g, info(w, h));
            }
            let tree = a.accessibility().unwrap();
            assert!(tree.nodes.iter().filter(|n| n.role == Role::Button).all(|n| !n.name.trim().is_empty()));
            assert!(tree.focus.is_some());
            assert!(g.dl.instances.iter().all(|i| i.rect.iter().all(|n| n.is_finite())));
        }
    }
}

#[test]
fn index_waits_for_matching_revision_and_drops_hidden_layout() {
    use syntra_core::document::BlockMeta;
    use syntra_core::transcript::BlockKind;
    let mut app = scene(1);
    let id = app.current().unwrap();
    let c = app.chats.get_mut(&id).unwrap();
    let from = c.revision;
    c.hide(&mut app.effects);
    assert!(c.streams.is_empty());
    c.show(&mut app.effects);
    assert!(c.current().unwrap().loading);
    let mut before = c.status.clone();
    before.turn = None;
    let mut after = before.clone();
    after.finished_turns = 3;
    let batch = |from, changes| Update::Session(Batch { session: id, from, through: from + 1, changes: Arc::new(changes) });
    app.update(batch(from, vec![Change::Status(Box::new(before)), Change::Block { stream: Scope::Foreground, patch: Patch::AppendText { block: BlockId(0), revision: 2, at: 1, text: "x".into(), lines: 0 } }]));
    app.update(batch(from + 1, vec![Change::Status(Box::new(after.clone())), Change::Workers(Workers::default()), Change::Block { stream: Scope::Foreground, patch: Patch::AppendText { block: BlockId(0), revision: 3, at: 12, text: "z".into(), lines: 0 } }]));
    apply_all(&mut app);
    assert!(app.chats[&id].status.turn.is_some());
    app.update(Update::Index { session: id, stream: Scope::Foreground, through: from + 1, metas: vec![BlockMeta { kind: BlockKind::Assistant, bytes: 12, lines: 1 }] });
    apply_all(&mut app);
    let c = &app.chats[&id];
    assert_eq!(c.status, after);
    assert!(c.workers.all().is_empty());
    assert_eq!(c.current().unwrap().document.metas()[0].bytes, 13);
    assert_eq!(c.revision, from + 2);
}
#[test]
fn approval_once_and_worker_snapshot() {
    let mut a = scene(3);
    let mut cx = Window::default();
    let id = a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0.to_owned();
    let approval = a.chats[&id].status.approvals[0].request.id;
    for _ in 0..2 {
        a.run(Action::Answer(id, approval, "allow".into()), Rect::default(), &mut cx)
    }
    assert!(a.chats[&id].status.approvals[0].answered);
    assert!(matches!(&a.take_effects()[..],[Effect::Agent(CommandEnvelope{session,connection,command:AgentCommand::ResolveApproval{..}})] if *session==id&&*connection==approval.connection));
    let main = a.current().unwrap();
    a.show(Panel::Workers(main, None), Rect::default());
    let action = a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::Open(Panel::Confirm(_, _, WorkerKind::Agent, _)))).unwrap().action.clone();
    a.run(action, Rect::default(), &mut cx);
    let confirm = a.popup.as_ref().unwrap().entries[1].action.clone();
    assert!(a.effects.is_empty());
    a.chats.get_mut(&main).unwrap().workers.upsert(worker("late", "Late", WorkerKind::Agent, None));
    a.run(confirm.clone(), Rect::default(), &mut cx);
    assert!(matches!(&a.take_effects()[..],[Effect::Agent(CommandEnvelope{command:AgentCommand::StopWorkers{kind:WorkerKind::Agent,confirmed},..})] if confirmed.len()==2&&confirmed.iter().all(|w|w.id.as_str()!="late")));
    let mut restarted = worker("builder", "Restarted", WorkerKind::Agent, None);
    restarted.run = 2;
    a.chats.get_mut(&main).unwrap().workers.upsert(restarted);
    a.run(confirm, Rect::default(), &mut cx);
    assert!(a.effects.is_empty());
}
#[test]
fn hover_idle_overlay_and_dialog_ownership() {
    let mut a = scene(0);
    let mut c = Window::default();
    let mut g = Gfx::new(TestText, 512);
    assert!(a.frame(&mut g, info(1280., 720.)).next.is_none_or(|wait| !wait.is_zero()));
    for x in [9., 11., 14.] {
        a.event(Event::MouseMove { x, y: 15., mods: Mods::NONE }, &mut c)
    }
    assert_eq!(c.frames, 1);
    let old = a.current().unwrap();
    a.run(Action::Add(None), Rect::default(), &mut c);
    let t = c.token;
    key(&mut a, &mut c, Key::Char('t'), Mods::CTRL);
    a.event(Event::Picked { token: t, paths: vec!["D:/Projects/Atlas".into()] }, &mut c);
    a.update(Update::WorkspaceAdded { project: ProjectId(2), workspace: WorkspaceId(2) });
    a.drain();
    assert_eq!(a.chats[&old].meta.project, ProjectId(2));
    assert_eq!(a.chats[&a.current().unwrap()].meta.project, ProjectId(1));
    let mut a = scene(3);
    a.settings.sidebar_open = true;
    frame(&mut a, 1120.);
    assert!(a.crowded && !a.overlay);
    a.run(Action::Sidebar, Rect::default(), &mut c);
    frame(&mut a, 1120.);
    assert!(a.overlay && a.settings.sidebar_open);
    assert!(a.solved.panes.iter().all(|(_, p)| p.w >= 279. && p.w <= 280.));
    a.event(Event::MouseDown { x: 900., y: 400., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut c);
    frame(&mut a, 1120.);
    assert!(!a.overlay && a.settings.sidebar_open);
    frame(&mut a, 1280.);
    assert!(!a.overlay && !a.crowded);
}
#[test]
fn delayed_command_and_changed_enter_setting() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut c = Window::default();
    let (conn, turn) = a.chats[&id].live().unwrap();
    a.chats.get_mut(&id).unwrap().status.turn.as_mut().unwrap().id = "other".into();
    a.run(Action::Stop(id, conn, turn.clone()), Rect::default(), &mut c);
    a.event(Event::Text("keep".into()), &mut c);
    a.run(Action::Submit(id, Some((conn, turn))), Rect::default(), &mut c);
    assert!(a.take_effects().is_empty());
    assert_eq!(a.chats[&id].editor.draft.text, "keep");
    a.chats.get_mut(&id).unwrap().status.turn = None;
    a.settings.enter_sends = false;
    key(&mut a, &mut c, Key::Enter, Mods::NONE);
    assert_eq!(a.chats[&id].editor.draft.text, "keep\n");
    key(&mut a, &mut c, Key::Enter, Mods::SHIFT);
    assert!(matches!(&a.take_effects()[..], [Effect::Submit(Submission { steer: None, .. })]))
}

#[test]
fn palette_and_settings_use_current_query_and_target() {
    let mut a = scene(1);
    let mut c = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut c, Key::Char('k'), Mods::CTRL);
    a.event(Event::Text("Настройки".into()), &mut c);
    key(&mut a, &mut c, Key::Enter, Mods::NONE);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
    frame(&mut a, 1280.);
    let chat = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Setting(Setting::Page(preferences::Page::Chat))).unwrap().0;
    a.event(Event::A11yInvoke(chat), &mut c);
    frame(&mut a, 1280.);
    let toggle = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Setting(Setting::Menu(preferences::Select::Send))).unwrap().0;
    a.event(Event::A11yInvoke(toggle), &mut c);
    assert!(a.settings.enter_sends);
    key(&mut a, &mut c, Key::Down, Mods::NONE);
    key(&mut a, &mut c, Key::Enter, Mods::NONE);
    assert!(!a.settings.enter_sends);
    key(&mut a, &mut c, Key::Escape, Mods::NONE);
    a.choose(id, Choice::Permission(PermissionMode::Plan));
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.help.as_ref().is_some_and(|s| s.contains(a.lang().t(L::Pending)))));
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::EditSession{session,edit:SessionEdit::Settings(s)}if *session==id&&s.permissions==PermissionMode::Plan)));
}
#[test]
fn large_paste_keeps_grapheme_and_revision() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let s = "Же\u{301}👩‍💻".repeat(4096);
    let size = s.len();
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some(s), ..Default::default() } }, &mut cx);
    let mut g = Gfx::new(TestText, 1024);
    let r = a.frame(&mut g, info(1280., 720.));
    assert!(r.ime.is_some_and(|caret| caret.y > 0. && caret.bottom() < 720.));
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    let d = &a.chats[&id].editor.draft;
    assert_eq!(d.text.len(), size - "👩‍💻".len());
    assert_eq!(d.revision, 2);
}
#[test]
fn quota_only_frame_reuses_visible_glyphs() {
    let mut a = scene(1);
    a.settings.working = false;
    a.settings.appearance.shimmer = false;
    let mut g = Gfx::new(TestText, 1024);
    let id = a.current().unwrap();
    a.frame(&mut g, info(1280., 720.));
    let before = a.chats[&id].current().unwrap().draw.clone();
    assert!(!before.is_empty());
    a.update(Update::Quota(QuotaCache::default()));
    let outcome = a.frame(&mut g, info(1280., 720.));
    assert!(outcome.next.is_none());
    assert!(g.dl.instances.windows(before.len()).any(|items| items.iter().zip(&before).all(|(a, b)| a.rect == b.rect && a.color == b.color && a.uv == b.uv)))
}

fn finish_edit(a: &App, id: SessionId, save: bool) -> Action {
    Action::QueueFinish(id, a.chats[&id].outbox.generation(), save)
}

fn button(a: &App, action: &Action) -> Rect {
    a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == *action).unwrap().area
}

#[test]
fn send_and_enter_request_project_without_spending_draft() {
    for enter in [true, false] {
        let mut a = App::new(false);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.choose(id, Choice::Model(ProviderKind::Claude, None));
        a.event(Event::Text("keep this".into()), &mut cx);
        a.save_due(Instant::now(), true);
        assert!(a.notification_host.toast.is_none());
        frame(&mut a, 900.);
        let project_menu = Panel::Select(id, Selector::Project);
        let anchor = button(&a, &Action::Open(project_menu.clone()));
        if enter {
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        } else {
            let r = button(&a, &Action::Submit(id, None));
            a.event(Event::MouseDown { x: r.x + 8., y: r.y + 10., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx)
        }
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.kind, project_menu);
        assert_eq!(popup.anchor, anchor);
        assert_eq!(popup.entries[0].name, Lang(false).t(L::Choose));
        assert_eq!(a.chats[&id].editor.draft.text, "keep this");
        a.projects.push(project(1, "Test"));
        frame(&mut a, 900.);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(a.chats[&id].meta.project, ProjectId(1));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(a.take_effects().iter().filter(|e| matches!(e,Effect::Submit(s) if &*s.text=="keep this")).count(), 1);
    }
}

fn model_setup(name: &str) -> ProviderSetup {
    let model = ModelInfo {
        aliases: vec![],
        unavailable: false,
        id: "default".into(),
        label: format!("Default ({name})"),
        description: syntra_core::phrase!("Fast", "Быстро").into(),
        efforts: vec!["low".into(), "high".into(), "default".into()],
        default_effort: Some("high".into()),
        supports_fast: false,
        is_default: true,
    };
    let mut models = vec![model.clone()];
    for i in 0..14 {
        models.push(ModelInfo { id: format!("id{i}"), label: format!("{name} v{i}"), is_default: false, ..model.clone() })
    }
    ProviderSetup::Ready { executable: "demo".into(), version: None, models, capabilities: Capabilities::default() }
}

#[test]
fn model_header_survives_scroll_switches_only_enabled_and_locks_at_submit() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("Opus 5.5"));
    a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("GPT"));
    frame(&mut a, 1200.);
    a.show(Panel::Select(id, Selector::Model), Rect::default());
    let rows = &a.popup.as_ref().unwrap().entries;
    assert_eq!(rows[0].name, "Provider default · Opus 5.5");
    assert_eq!(rows[0].checked, Some(true));
    assert_eq!(rows.iter().filter(|i| i.name.contains("Provider default")).count(), 1);
    assert!(rows.iter().all(|i| !i.name.contains("Claude") && !i.name.contains("GPT")));
    a.popup.as_mut().unwrap().scroll.jump(200.);
    a.popup.as_mut().unwrap().reveal = false;
    frame(&mut a, 1200.);
    let codex = Action::Provider(id, ProviderKind::Codex);
    assert!(button(&a, &codex).h > 0.);
    a.settings.codex = false;
    frame(&mut a, 1200.);
    assert!(!a.surface.tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name == "Codex"));
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Claude);
    a.settings.codex = true;
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Codex);
    assert!(a.popup.as_ref().unwrap().entries.iter().all(|i| i.name.contains("GPT") || matches!(i.action,Action::Open(Panel::Accounts(Some(chat))) if chat==id)));
    a.show(Panel::Select(id, Selector::Effort), Rect::default());
    let rows = &a.popup.as_ref().unwrap().entries;
    let levels: Vec<_> = rows.iter().filter(|i| matches!(i.action, Action::Pick(_, Choice::Effort(_)))).map(|i| i.name.as_str()).collect();
    assert_eq!(levels, ["Low", "High"]);
    let chat = a.chats.get_mut(&id).unwrap();
    chat.status.applied = Some(ProviderSettings { effort: Some("xhigh".into()), ..ProviderSettings::default() });
    a.refresh_choices();
    let applied = a.popup.as_ref().unwrap().entries.iter().find(|i| i.checked == Some(true)).unwrap();
    assert_eq!(applied.detail, "Recommended · High");
    assert_eq!(applied.action, Action::Pick(id, Choice::Effort(None)));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.event(Event::Text("send".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.show(Panel::Select(id, Selector::Model), Rect::default());
    key(&mut a, &mut cx, Key::Left, Mods::NONE);
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Codex);
    a.chats.get_mut(&id).unwrap().status.applied = Some(ProviderSettings::default());
    a.choose(id, Choice::Model(ProviderKind::Codex, Some("id3".into())));
    frame(&mut a, 1200.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Model · Codex · GPT v3 · High"));
}

#[test]
fn localized_display_search_approval_diagnostics_and_copy() {
    let mut a = scene(3);
    let text = syntra_core::phrase!("Fast", "Быстро");
    let id = *a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0;
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.title = text.into();
    let request = &mut c.status.approvals[0].request;
    let approval = request.id;
    request.reason = Some(text.into());
    request.options[0].detail = Some(text.into());
    a.hosts.insert(Target::Local, HostStatus::Lost { reason: text.into() });
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::SignedOut { version: None, executable: text.into(), command: "claude auth login".into() });
    a.error(text);
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::Page(preferences::Page::Hosts));
    a.setting(Setting::Details(0));
    frame(&mut a, 1280.);
    let mut cx = Window::default();
    let copy = a.surface.tree.nodes.iter().find(|n| n.name == "claude auth login").unwrap().id;
    a.event(Event::A11yInvoke(copy), &mut cx);
    assert_eq!(cx.copied, "claude auth login");
    for panel in [Panel::Settings, Panel::Approval(id, approval)] {
        a.show(panel, Rect::default());
        if a.popup.as_ref().unwrap().kind == Panel::Settings {
            a.setting(Setting::Page(preferences::Page::Hosts));
            a.setting(Setting::Details(0));
        }
        frame(&mut a, 1280.);
        let tree = a.accessibility().unwrap();
        let exposed = format!("{tree:?}");
        assert!(!exposed.contains("Fast"));
        assert!(!exposed.contains("\\u{1e}"));
        assert!(exposed.contains("Быстро"));
    }
    a.show(Panel::Palette, Rect::default());
    for (query, found) in [("fast", false), ("быстро", true)] {
        a.popup.as_mut().unwrap().editor.draft.text = query.into();
        a.refresh_choices();
        assert_eq!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Reveal(id, None)), found)
    }
}

#[test]
fn quota_groups_shrink_without_losing_provider_or_percentage() {
    assert_eq!(quota::duration(Lang(false), 145 * 60 + 33), "6d 1h");
    assert_eq!(quota::duration(Lang(true), 1440), "1д");
    let mut a = scene(3);
    a.settings.theme = ThemeChoice::Light;
    for (w, h) in [(640., 480.), (1366., 768.), (1920., 1080.)] {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let mut gfx = Gfx::new(TestText, 1024);
            a.frame(&mut gfx, FrameInfo { scale, ..info(w, h) });
            let groups: Vec<_> = a.surface.tree.nodes.iter().filter(|n| n.role == Role::Button && n.name.contains("Лимиты")).collect();
            assert_eq!(groups.len(), 1);
            let n = groups[0];
            assert_eq!(n.parent, Some(1));
            let value = n.value.as_ref().unwrap();
            assert!(value.contains("Claude") && value.contains("Codex"));
            assert_eq!(value.matches('%').count(), 8);
            let r = n.bounds;
            let navigation = if w < 386. * scale { 38. } else { 102. } * scale;
            assert!(r.x > navigation && r.right() < button(&a, &Action::Window(HitArea::Minimize)).x && r.bottom() <= 36. * scale);
            let mid = r.y + r.h / 2.;
            assert_eq!(a.hit_area(r.x - scale, mid), HitArea::Caption);
            assert_eq!(a.hit_area(r.x + scale, mid), HitArea::Client);
            assert_eq!(a.hit_area(r.right() - scale, mid), HitArea::Client);
            let close = button(&a, &Action::Window(HitArea::Close));
            assert_eq!(a.hit_area(close.x + 23. * scale, mid), HitArea::Close);
        }
    }
    a.settings.claude = false;
    frame(&mut a, 1280.);
    let n = a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(L::Quota)).unwrap();
    assert!(!n.value.as_ref().unwrap().contains("Claude"));
    let items = a.quotas();
    assert!(items.iter().all(|i| !matches!(i.action, Action::Refresh(ProviderKind::Claude, _))));
    assert_eq!(items.iter().filter(|i| matches!(i.decor, Decor::Meter { .. })).count(), 4);
    assert_eq!(items.iter().filter(|i| matches!(i.decor, Decor::Footnote)).count(), 2);
    a.settings.codex = false;
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|v| v.1 == Action::Open(Panel::Quota)));
}

#[test]
fn workers_have_distinct_detail_stop_and_scoped_confirmation() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    frame(&mut a, 1366.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "2 агента · 1 задача"));
    a.show(Panel::Workers(id, None), Rect::default());
    frame(&mut a, 1366.);
    let popup = a.popup.as_ref().unwrap();
    let child = popup.entries.iter().find(|i| i.action == Action::Stream(id, Some("linux".into()))).unwrap();
    assert_eq!(child.indent, 1);
    let stop = popup.entries.iter().find(|i| matches!(&i.action,Action::StopGroup(_,_,WorkerKind::Agent,v) if v.len()==1 && v[0].id.as_str()=="linux")).unwrap().action.clone();
    assert_eq!(button(&a, &child.action).right(), button(&a, &stop).x);
    a.take_effects();
    a.run(stop, Rect::default(), &mut cx);
    assert!(matches!(&a.take_effects()[..],[Effect::Agent(CommandEnvelope{session,command:AgentCommand::StopWorkers{kind:WorkerKind::Agent,confirmed},..})] if *session==id && confirmed.len()==1 && confirmed[0].id.as_str()=="linux"));
    a.show(Panel::Workers(id, None), Rect::default());
    let tasks = a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::Open(Panel::Confirm(_, _, WorkerKind::Task, _)))).unwrap().action.clone();
    a.run(tasks, Rect::default(), &mut cx);
    assert!(a.take_effects().is_empty());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.take_effects().is_empty());
}

#[test]
fn reconnect_notice_wraps_above_composer_and_invokes_once() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.status.link = Link::Lost { reason: DisconnectReason::ProcessExited, detail: syntra_core::phrase!("stopped", "Программа неожиданно завершилась с кодом 42").into(), resumable: true };
    c.status.turn = None;
    a.settings.sidebar_open = false;
    let mut g = Gfx::new(TestText, 1024);
    a.frame(&mut g, FrameInfo { scale: 2., ..info(640., 480.) });
    let notice = a.surface.tree.nodes.iter().find(|n| n.role == Role::Alert).unwrap();
    assert!(notice.name.contains("кодом 42") && !notice.name.contains("stopped"));
    assert_eq!(notice.bounds.h, 4. * 36.);
    assert!(notice.bounds.y >= 0.);
    let reconnect = button(&a, &Action::Reconnect(id));
    let field = button(&a, &Action::Field(Field::Composer(id)));
    assert!(notice.bounds.bottom() <= field.y && reconnect.bottom() <= field.y && notice.bounds.right() <= reconnect.x);
    a.take_effects();
    let mut cx = Window::default();
    a.event(Event::MouseDown { x: reconnect.x + 2., y: reconnect.y + 2., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    assert!(matches!(&a.take_effects()[..],[Effect::Reconnect{session}] if *session==id));
}

#[test]
fn workspace_waits_for_discovery_once_and_keeps_original_tab() {
    for server in ["wsl.localhost", "WSL$"] {
        let mut a = App::new(false);
        a.discovery = Some(Instant::now() + Duration::from_secs(30));
        let id = a.current().unwrap();
        let mut cx = Window::default();
        a.run(Action::Add(None), Rect::default(), &mut cx);
        let path = format!(r"\\{server}\debian\home\dev\Мой проект");
        a.event(Event::Picked { token: cx.token, paths: vec![path.clone().into()] }, &mut cx);
        frame(&mut a, 1280.);
        assert!(a.take_effects().is_empty());
        key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
        let other = a.current().unwrap();
        a.take_effects();
        let target = Target::wsl("guid", "Debian", "dev");
        for _ in 0..2 {
            a.update(Update::Targets(vec![Target::Local, target.clone()]));
            frame(&mut a, 1280.);
        }
        assert_eq!(a.take_effects(), vec![Effect::AddWorkspace { project: None, target: target.clone(), path: "/home/dev/Мой проект".into() }]);
        let wrong = project(42, "Мой проект");
        a.update(Update::Project(wrong));
        a.update(Update::WorkspaceAdded { project: ProjectId(42), workspace: WorkspaceId(42) });
        apply_all(&mut a);
        assert!(a.chats[&id].meta.root.path.is_empty());
        a.run(Action::Submit(id, None), Rect::default(), &mut cx);
        assert!(a.take_effects().is_empty());
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::OpeningFolder));
        let mut pr = project(41, "Мой проект");
        pr.workspaces.remove(0);
        pr.workspaces[0].root.target = target.clone();
        let workspace = pr.workspaces[0].id;
        a.update(Update::Project(pr));
        a.update(Update::WorkspaceAdded { project: ProjectId(41), workspace });
        frame(&mut a, 1280.);
        assert_eq!(a.chats[&id].meta.root.target, target);
        assert!(a.chats[&other].meta.root.path.is_empty());
    }
}

#[test]
fn history_backups_are_listed_and_revealed_from_diagnostics() {
    for (language, date, size) in [(Language::English, "2024-01-01", "2 MiB"), (Language::Russian, "01.01.2024", "2 МиБ")] {
        let mut a = scene(1);
        a.settings.language = language;
        a.set_zone(crate::zone::Zone::fixed(0));
        let mut copies: Vec<_> = (0..3).map(|number| syntra_core::records::HistoryBackup { path: format!("/data/syntra.db.backup.{number}"), number, damaged: false, size: 2 << 20, modified_ms: 1704110400000 }).collect();
        copies.push(syntra_core::records::HistoryBackup { path: "/data/syntra.db.damaged.2".into(), damaged: true, ..copies[2].clone() });
        a.update(Update::HistoryBackups(copies));
        a.drain();
        a.show(Panel::Settings, Rect::default());
        a.category(preferences::Page::Diagnostics);
        for width in [1280., 640.] {
            frame(&mut a, width);
            let rows = &a.popup.as_ref().unwrap().entries;
            let backups: Vec<_> = rows.iter().filter(|row| matches!(row.action, Action::Setting(Setting::RevealBackup(_)))).collect();
            assert_eq!(backups.len(), 4);
            assert!(backups[3].detail.contains(if language == Language::English { "Damaged database" } else { "Повреждённая база" }));
            assert!(backups.iter().all(|row| row.detail.contains(date) && row.detail.contains(size)));
        }
        a.setting(Setting::RevealBackup(2));
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::OpenResource { target: Target::Local, action: OpenAction::Reveal, path, .. } if path == "/data/syntra.db.backup.2")));
        a.setting(Setting::RevealBackup(3));
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::OpenResource { target: Target::Local, action: OpenAction::Reveal, path, .. } if path == "/data/syntra.db.damaged.2")));
    }
}

#[test]
fn icon_ack_preserves_pending_project_edits_and_ignores_older_versions() {
    let mut a = scene(1);
    let p = &mut a.projects[0];
    let id = p.id;
    p.name = "Renamed".into();
    p.collapsed = true;
    let expected = Project { icon_revision: 3, has_icon: true, ..p.clone() };
    a.update(Update::IconSaved { project: id, revision: 3, has_icon: true });
    a.update(Update::IconSaved { project: id, revision: 2, has_icon: false });
    a.drain();
    assert_eq!(a.projects[0], expected);
}

#[test]
fn repeated_session_query_does_not_duplicate_late_hits() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let session = a.current().unwrap();
    let response = || Update::SessionHits { session, query: "abc".into(), blocks: vec![BlockId(1), BlockId(2)], complete: true };
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    a.event(Event::Text("abc".into()), &mut cx);
    let later = Instant::now() + Duration::from_secs(1);
    a.save_due(later, false);
    a.event(Event::Text("d".into()), &mut cx);
    key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
    a.update(response());
    a.drain();
    a.save_due(later, false);
    a.update(response());
    a.drain();
    assert_eq!(a.found, [BlockId(1), BlockId(2)]);
}

#[test]
fn session_search_waits_for_a_pause_and_cancels_when_closed() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    for letter in ["a", "b", "c"] {
        a.event(Event::Text(letter.into()), &mut cx);
        a.save_due(Instant::now(), false);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::FindInSession { .. })));
    }
    let later = Instant::now() + Duration::from_secs(1);
    a.save_due(later, false);
    a.save_due(later, false);
    let searches = a
        .take_effects()
        .into_iter()
        .filter_map(|e| match e {
            Effect::FindInSession { session, query } => Some((session, query)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(searches, [(id, "abc".into())]);
    a.event(Event::Text("d".into()), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.save_due(later, false);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::FindInSession { .. })));
}

#[test]
fn stale_folder_ack_cannot_replace_the_current_project() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Picked { token: cx.token, paths: vec!["D:/Projects/Atlas".into()] }, &mut cx);
    a.folders.front_mut().unwrap().deadline = Instant::now();
    frame(&mut a, 1280.);
    assert!(a.folder_status(id).is_none());
    a.update(Update::WorkspaceAdded { project: ProjectId(2), workspace: WorkspaceId(2) });
    a.drain();
    assert_eq!(a.chats[&id].meta.project, ProjectId(1));
}

#[test]
fn no_local_fallback_when_discovery_expires() {
    let mut a = App::new(false);
    let mut cx = Window::default();
    a.discovery = Some(Instant::now());
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Picked { token: cx.token, paths: vec![r"\\wsl.localhost\Absent\home".into()] }, &mut cx);
    frame(&mut a, 1280.);
    assert!(a.waiting_folders.is_empty() && a.take_effects().is_empty());
    assert!(a.notification_host.toast.as_ref().unwrap().0.contains("Absent"));
}

#[test]
fn signed_out_explains_login_and_keeps_the_unconfirmed_message() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.event(Event::Text("keep my draft".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let sub = a.take_effects().into_iter().find_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).unwrap();
    let mut state = SessionState::new(id, Resume::default());
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    state.queue_message(0, sub.message, sub.text, vec![], false);
    state.apply(SessionEvent { session: id, connection, at_ms: 1, scope: Scope::Foreground, event: AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, detail: "auth".into(), resumable: true } });
    a.update(Update::Setup { login: None, provider: ProviderKind::Claude, target: Target::Local, setup: ProviderSetup::SignedOut { version: None, executable: "claude".into(), command: "claude auth login".into() } });
    a.update(Update::Session(state.take_batch().unwrap()));
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert && n.name.contains("claude auth login")));
    assert_eq!(a.chats[&id].editor.draft.text, "keep my draft");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Setup(id));
    assert_eq!(a.chats[&id].editor.draft.text, "keep my draft");
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
}

#[test]
fn outside_file_only_opens_after_a_deliberate_choice() {
    let mut a = scene(0);
    frame(&mut a, 1280.);
    assert!(a.take_effects().iter().all(|effect| matches!(effect, Effect::WatchGit { .. })));
    let mut cx = Window::default();
    for action in [OpenAction::Open, OpenAction::Reveal, OpenAction::CopyImage, OpenAction::Save] {
        let target = Target::wsl("guid", "Debian", "dev");
        let path = "/outside/a.png".to_owned();
        a.route(Effect::ResolveLink { request: 7, target: target.clone(), base: "/workspace".into(), link: path.clone() });
        a.take_effects();
        a.update(Update::Link { request: 7, link: ResolvedLink::File { path: path.clone(), line: Some(4), column: Some(3), directory: false, outside: true } });
        frame(&mut a, 1280.);
        assert!(a.take_effects().is_empty());
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == a.lang().t(L::Outside)));
        a.run(Action::Resource(action), Rect::default(), &mut cx);
        a.run(Action::Resource(action), Rect::default(), &mut cx);
        assert_eq!(a.take_effects(), vec![Effect::OpenResource { target, path, line: Some(4), action }]);
    }
}

#[test]
fn enter_journals_unsaved_text_before_validation() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.choose(id, Choice::Workspace(ProjectId(1), WorkspaceId(11)));
    a.event(Event::Text("last edit".into()), &mut cx);
    a.run(Action::Submit(id, None), Rect::default(), &mut cx);
    let effects = a.take_effects();
    let submit = effects.iter().position(|e| matches!(e, Effect::Submit(_))).unwrap();
    assert!(effects[..submit].iter().any(|e| matches!(e, Effect::SaveDraft { draft, .. } if draft.text == "last edit")));
}

#[test]
fn paste_and_enter_in_one_frame_submit_the_complete_text_once() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.event(Event::Text("prefix ".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    let content = ClipboardContent { text: Some("Привет 🙂".into()), ..Default::default() };
    a.event(Event::Clipboard { token: cx.token, content }, &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let mut sent = effects.iter().filter_map(|e| match e {
        Effect::Submit(s) => Some(s.text.as_ref()),
        _ => None,
    });
    assert_eq!(sent.next(), Some("prefix Привет 🙂"));
    assert_eq!(sent.next(), None);
}

#[test]
fn paste_precedes_send() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.event(Event::Text("prefix".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert!(a.requests.contains_key(&cx.token));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
}

#[test]
fn newer_explicit_workspace_wins() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Picked { token: cx.token, paths: vec!["D:/Projects/Atlas".into()] }, &mut cx);
    a.run(Action::Pick(id, Choice::Workspace(ProjectId(3), WorkspaceId(13))), Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].meta.workspace, WorkspaceId(13));
    a.update(Update::WorkspaceAdded { project: ProjectId(2), workspace: WorkspaceId(2) });
    a.drain();
    assert_eq!(a.chats[&id].meta.workspace, WorkspaceId(13));
}

#[test]
fn stale_stop_node_cannot_interrupt_the_next_turn() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    frame(&mut a, 1280.);
    let node = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Stop(..))).unwrap().0;
    a.chats.get_mut(&id).unwrap().status.turn.as_mut().unwrap().id = "turn-2".into();
    frame(&mut a, 1280.);
    a.take_effects();
    a.event(Event::A11yInvoke(node), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
}

#[test]
fn late_link_does_not_replace_another_dialog() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.route(Effect::ResolveLink { request: 91, target: Target::Local, base: "D:/Projects".into(), link: "notes.txt".into() });
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Focus(true), &mut cx);
    a.show(Panel::Palette, Rect::default());
    a.event(Event::Text("search".into()), &mut cx);
    a.update(Update::Link { request: 91, link: ResolvedLink::Missing { path: "notes.txt".into() } });
    a.drain();
    assert!(a.popup.is_some_and(|p| p.kind == Panel::Palette && p.editor.draft.text == "search"));
}

#[test]
fn preview_is_requested_again_after_loss() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let source = TargetPath { target: Target::Local, path: "D:/Projects/flower.png".into() };
    a.chats.get_mut(&id).unwrap().editor.draft.attachments.push(Attachment { source, image: true, media_type: "image/png".into() });
    a.inspect_attachment(id, 0);
    let key = a.take_effects().iter().find_map(|e| if let Effect::DecodeImage { key, max_side: u32::MAX, .. } = e { Some(*key) } else { None }).unwrap();
    a.update(Update::Image { key, image: Ok(DecodedImage { width: 1, height: 1, original: (1, 1), rgba: vec![0; 4] }) });
    let mut g = frame(&mut a, 1280.);
    a.take_effects();
    g.device_lost();
    a.event(Event::DeviceLost, &mut cx);
    a.frame(&mut g, info(1280., 720.));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { key: k, .. } if *k == key)));
}

#[test]
fn fast_repeat_must_not_remove_the_next_file() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    for path in ["one.txt", "two.txt"] {
        let source = TargetPath { target: Target::Local, path: path.into() };
        a.chats.get_mut(&id).unwrap().editor.draft.attachments.push(Attachment { source, image: false, media_type: "text/plain".into() });
    }
    frame(&mut a, 1280.);
    let node = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Remove(..))).unwrap().0;
    for _ in 0..2 {
        a.event(Event::A11yInvoke(node), &mut cx);
    }
    assert_eq!(a.chats[&id].editor.draft.attachments.len(), 1);
}

#[test]
fn edit_requires_review_before_grant() {
    let mut a = scene(3);
    let id = *a.chats.iter().find(|(_, c)| !c.status.approvals.is_empty()).unwrap().0;
    let req = &mut a.chats.get_mut(&id).unwrap().status.approvals[0].request;
    let approval = req.id;
    req.subject = ApprovalSubject::Edit { changes: vec![FileChange { path: "old.txt".into(), moved_to: Some("new.txt".into()), kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("-old\n+new".into()) }] };
    a.show(Panel::Approval(id, approval), Rect::default());
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(!rows.iter().any(|r| matches!(&r.action, Action::Answer(_, _, o) if o == "allow")));
    assert!(rows.iter().any(|r| matches!(r.action, Action::Reveal(..))));
}
