use super::*;
use navigation::WorkGroup;
use syntra_core::document::BlockMeta;
use syntra_core::session::PendingApproval;
use syntra_core::transcript::Block;

fn update(a: &mut App, session: SessionId, changes: Vec<Change>) {
    let from = a.chats[&session].revision;
    a.update(Update::Session(Batch { session, from, through: from + 1, changes: Arc::new(changes) }));
    while !a.queue.is_empty() {
        a.drain();
    }
}

fn result(outcome: TurnOutcome) -> Change {
    Change::Status(Box::new(SessionStatus { finished_turns: 1, last_outcome: Some(outcome), ..Default::default() }))
}

#[test]
fn selected_failure_remains_red_until_restarted_and_only_live_workers_count() {
    use syntra_core::failure::FailureKind;
    let (mut a, [id, ..]) = panes();
    let mut children = vec![worker("a", "Review", WorkerKind::Agent, None), worker("b", "Check", WorkerKind::Agent, None)];
    let status = SessionStatus { failure: Some(FailureKind::Quota), finished_turns: 1, last_outcome: Some(TurnOutcome::Failed { message: "Usage limit reached".into() }), ..Default::default() };
    update(&mut a, id, vec![Change::Workers(Workers::restore(children.clone())), Change::Status(Box::new(status.clone()))]);
    for remaining in (0..=2).rev() {
        frame(&mut a, 1280.);
        let c = &a.chats[&id];
        assert_eq!(a.current(), Some(id));
        assert_eq!(c.work_group(), WorkGroup::Failed);
        assert!(c.failure_label(Lang(true)).unwrap().contains("Лимит использования"));
        assert_eq!(c.workers.active().agents, remaining);
        assert!(a.navigation.working.contains(&id));
        assert_eq!(a.navigation.counts.values().sum::<usize>(), usize::from(remaining > 0));
        if remaining > 0 {
            children[remaining - 1].status = WorkerStatus::Failed;
            update(&mut a, id, vec![Change::Workers(Workers::restore(children.clone()))]);
        }
    }
    assert!(a.chats[&id].work_start().is_none());
    assert_eq!(a.chats[&id].work_activity(), Activity::Quiet);
    let turn = syntra_core::session::Turn { id: "next".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false };
    update(&mut a, id, vec![Change::Status(Box::new(SessionStatus { turn: Some(turn), failure: None, ..status }))]);
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].work_group(), WorkGroup::Running);
    assert_eq!(a.navigation.working, vec![id]);
}

fn click(a: &mut App, cx: &mut Window, action: Action) {
    let r = button(a, &action);
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
}

fn panes() -> (App, [SessionId; 4]) {
    let mut a = scene(0);
    a.settings.language = Language::Russian;
    a.settings.reduce_motion = true;
    let ids = ["Проверка релиза", "Сборка Linux", "Метрики проекта", "История сообщений"].map(|title| a.chats.values().find(|c| c.meta.title == title).unwrap().meta.id);
    a.chats.retain(|id, _| ids.contains(id));
    let [draft, waiting, error, done] = ids;
    let mut layout = Layout::new();
    let left = layout.focused();
    let tab = layout.open_tab(left, 0).unwrap();
    layout.set_session(tab, Some(error)).unwrap();
    let edit = layout.open_tab(left, 1).unwrap();
    layout.set_session(edit, Some(draft)).unwrap();
    let hidden = layout.open_at(Destination::Root { side: Side::Right }).unwrap();
    layout.set_session(hidden, Some(done)).unwrap();
    let right = layout.open_tab(layout.focused(), 1).unwrap();
    layout.set_session(right, Some(waiting)).unwrap();
    layout.activate(edit).unwrap();
    a.layout = layout;
    a.ensure_tabs();
    a.focus_field(Field::Composer(draft));
    (a, ids)
}

#[test]
fn panes_reveal_the_request_and_unread_result_without_consuming_a_draft() {
    let (mut a, [draft, waiting, error, done]) = panes();
    let mut cx = Window::default();
    a.event(Event::Text("Неотправленный ответ\nс пробелами  ".into()), &mut cx);
    let original = a.chats[&draft].editor.draft.clone();
    assert_eq!(original.text, "Неотправленный ответ\nс пробелами  ");
    let hidden = a.layout.session_tab(done).unwrap();
    let request = ApprovalRequest {
        id: ApprovalId { connection: ConnectionId(12), serial: 1 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] },
        reason: None,
        options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }],
    };
    let pending = PendingApproval { request: request.clone(), block: BlockId(1), worker: None, answered: false };
    let status = SessionStatus { connection: Some(request.id.connection), approvals: vec![pending], ..Default::default() };
    let reply = Arc::new(Block { id: BlockId(0), at_ms: 20, revision: 1, body: Body::Assistant { key: "answer".into(), text: "Готово".into(), complete: true, summary: None, duration_ms: None } });
    let meta = BlockMeta::of(&reply);
    let chat = a.chats.get_mut(&done).unwrap();
    chat.saved.scroll = Scroll::Reading { at: TextPosition { block: BlockId(0), leaf: Leaf::Text, byte: 0, after: false }, offset: 0. };
    a.event(Event::Focus(false), &mut cx);
    update(&mut a, done, vec![Change::Block { stream: Scope::Foreground, patch: Patch::Put { block: reply.clone(), meta } }, result(TurnOutcome::Completed)]);
    update(&mut a, done, vec![result(TurnOutcome::Completed)]);
    update(&mut a, error, vec![result(TurnOutcome::Failed { message: "private error".into() })]);
    update(&mut a, waiting, vec![Change::Status(Box::new(status))]);
    a.event(Event::Focus(true), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![waiting, error, done]);
    assert_eq!(a.next_attention(), Some((waiting, Some(BlockId(1)))));
    let items = a.working_items(0);
    assert_eq!(items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Нужно разрешение · 1", "Сборка Linux", "Ошибки · 1", "Метрики проекта", "Готово · 1", "История сообщений"]);
    assert!(items.iter().all(|i| !i.detail.contains("private error") && !i.detail.contains("cargo test")));
    assert!(items[5].detail.contains("Syntra · WSL · dev@Ubuntu · Завершено"));
    assert!(!items[5].detail.contains("мин"));
    let right = a.layout.session_tab(waiting).unwrap();
    click(&mut a, &mut cx, Action::Working(waiting));
    assert_eq!(a.active(), Some(right));
    assert!(matches!(a.chats[&waiting].current().unwrap().view.state().scroll, Scroll::Reading { at, .. } if at.block == BlockId(1)));
    frame(&mut a, 1280.);
    assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Agent(_) | Effect::Submit(_))));
    let review = Action::Open(Panel::Approval(waiting, request.id));
    if a.surface.actions.iter().any(|(_, action, _)| *action == review) {
        click(&mut a, &mut cx, review);
        frame(&mut a, 1280.);
    }
    click(&mut a, &mut cx, Action::Answer(waiting, request.id, "allow".into()));
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ResolveApproval { id, .. } }) if *session == waiting && *id == request.id && *connection == request.id.connection)).count(), 1);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error, done]);
    click(&mut a, &mut cx, Action::Working(done));
    assert_eq!(a.active(), Some(hidden));
    assert_eq!(a.layout.focus_history().len(), 2);
    assert!(a.chats[&done].current().unwrap().view.following());
    frame(&mut a, 1280.);
    assert!(a.navigation.working.contains(&done));
    a.update(Update::Index { session: done, stream: Scope::Foreground, through: a.chats[&done].revision, metas: vec![meta] });
    frame(&mut a, 1280.);
    assert!(a.navigation.working.contains(&done));
    a.show(Panel::Working(0), Rect::default());
    a.update(Update::Blocks { session: done, stream: Scope::Foreground, requested: 0..1, blocks: vec![reply] });
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error, done]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error, done]);
    assert!(a.chats[&done].notice.mark().is_none());
    key(&mut a, &mut cx, Key::F(8), Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(error));
    assert!(a.navigation.counts.is_empty());
    assert_eq!(a.navigation.working, vec![error, done]);
    assert_eq!(a.chats[&draft].editor.draft, original);
}

#[test]
fn completed_group_folds_and_the_popup_tracks_the_selected_session_across_changes() {
    let (mut a, [_, _, error, done]) = panes();
    let mut cx = Window::default();
    a.settings.language = Language::English;
    let mut task = worker("child", "Build", WorkerKind::Task, None);
    update(&mut a, done, vec![Change::Workers(Workers::restore(vec![task.clone()])), result(TurnOutcome::Completed)]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![done]);
    assert_eq!(a.navigation.work_groups().next().unwrap().0, WorkGroup::Finished);
    let group = Action::FoldWorkGroup(WorkGroup::Finished);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Done · 1" && n.expanded == Some(true)));
    click(&mut a, &mut cx, group.clone());
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|(_, action, _)| *action == Action::Working(done)));
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Done · 1" && n.expanded == Some(false)));
    click(&mut a, &mut cx, Action::Open(Panel::Working(0)));
    update(&mut a, error, vec![result(TurnOutcome::Unknown)]);
    frame(&mut a, 1280.);
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.entries[popup.selected].action, Action::Working(done));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(done));
    assert_eq!(a.navigation.working, vec![error, done]);
    assert!(a.chats[&done].notice.mark().is_none());
    assert_eq!(a.navigation.work_groups().next().unwrap().0, WorkGroup::Failed);
    assert!(a.navigation.counts.is_empty());
    assert_eq!(a.chats[&done].workers.active().tasks, 1);
    assert_eq!(a.chats[&done].work_start(), None);
    assert!(a.has_working_workers());
    task.status = WorkerStatus::Completed;
    update(&mut a, done, vec![Change::Workers(Workers::restore(vec![task]))]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error, done]);
    assert!(a.chats[&done].notice.mark().is_none());
    assert_eq!(a.chats[&done].notice.mark(), None);
}

#[test]
fn project_workers_route_duplicate_ids_to_the_right_owner_and_reject_stale_runs() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let owner = a.current().unwrap();
    let other = a.chats.values().find(|c| c.meta.id != owner && c.live().is_some()).unwrap().meta.id;
    let task = worker("test", "cargo clippy", WorkerKind::Task, None);
    let chat = a.chats.get_mut(&other).unwrap();
    chat.meta.project = ProjectId(2);
    chat.workers = Workers::restore(vec![task.clone()]);
    let conn = chat.status.connection.unwrap();
    let panel = Panel::AllWorkers { finished: false, page: 0 };
    a.show(panel.clone(), Rect::default());
    frame(&mut a, 1280.);
    let entries = &a.popup.as_ref().unwrap().entries;
    assert_eq!(entries.iter().filter(|r| matches!(r.decor, Decor::Heading)).map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Syntra", "Atlas"]);
    assert_eq!(entries.iter().filter(|r| r.name == "Задача · cargo clippy").count(), 2);
    let run = WorkerRun { id: task.id.clone(), run: task.run };
    let stop = Action::StopGroup(other, conn, WorkerKind::Task, vec![run.clone()]);
    a.take_effects();
    click(&mut a, &mut cx, stop.clone());
    assert_eq!(a.current(), Some(owner));
    assert!(matches!(&a.take_effects()[..], [Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed } })] if *session == other && *connection == conn && confirmed == &[run]));
    a.show(panel, Rect::default());
    frame(&mut a, 1280.);
    let stale = a.surface.actions.iter().find(|(_, action, _)| *action == stop).unwrap().0;
    let pop = a.popup.as_mut().unwrap();
    pop.selected = pop.entries.iter().position(|row| row.action == stop).unwrap();
    let mut next = task;
    next.run += 1;
    update(&mut a, other, vec![Change::Workers(Workers::restore(vec![next]))]);
    frame(&mut a, 1280.);
    let pop = a.popup.as_ref().unwrap();
    assert!(!matches!(pop.entries[pop.selected].action, Action::StopGroup(..)));
    a.event(Event::A11yInvoke(stale), &mut cx);
    a.run(stop, Rect::default(), &mut cx);
    assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Agent(_))));
}

#[test]
fn project_workers_paging_keeps_every_child_and_hides_unsupported_stops() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut workers = Vec::new();
    for i in 0..133 {
        let mut w = worker(&format!("w{i}"), "Check", WorkerKind::Agent, Some("parent"));
        w.can_stop = false;
        workers.push(w);
    }
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(workers);
    let mut seen = HashSet::new();
    for page in 0..3 {
        let rows = a.all_workers(false, page);
        assert!(rows.len() <= 52);
        for r in rows {
            assert!(!matches!(r.action, Action::StopGroup(..)));
            if let Action::InspectWorker(owner, run) = r.action {
                assert_eq!(owner, id);
                assert!(seen.insert(run));
            }
        }
    }
    assert_eq!(seen.len(), 133);
}

#[test]
fn work_preferences_and_sidebar_share_checked_value_keyboard_and_dismissal() {
    use preferences::{Page, Select};
    let (mut a, [draft, _, _, done]) = panes();
    let mut cx = Window::default();
    let original = a.chats[&draft].editor.draft.clone();
    update(&mut a, done, vec![result(TurnOutcome::Completed)]);
    frame(&mut a, 1280.);
    a.take_effects();
    let settings = Action::Open(Panel::WorkOptions);
    click(&mut a, &mut cx, settings.clone());
    frame(&mut a, 1280.);
    assert!(a.settings.working_open);
    let menu = a.popup.as_ref().unwrap();
    assert_eq!(menu.entries.len(), 3);
    assert_eq!(menu.entries[2].action, Action::ClearFinished);
    assert_eq!(menu.entries[1].value.as_deref(), Some("6"));
    let origin = button(&a, &settings);
    let submenu = Action::Open(Panel::WorkLimit);
    let row = button(&a, &submenu);
    assert!(row.bottom() <= origin.y && row.w <= 260.);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(button(&a, &submenu), row);
    assert_eq!(a.popup.as_ref().unwrap().selected, 5);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::WorkOptions);
    click(&mut a, &mut cx, submenu.clone());
    frame(&mut a, 1280.);
    for _ in 0..4 {
        key(&mut a, &mut cx, Key::Down, Mods::NONE);
    }
    a.event(Event::Key { key: Key::Space, pressed: true, repeat: false, mods: Mods::NONE }, &mut cx);
    a.event(Event::Text(" ".into()), &mut cx);
    a.event(Event::Key { key: Key::Space, pressed: false, repeat: false, mods: Mods::NONE }, &mut cx);
    assert_eq!(a.chats[&draft].editor.draft, original);
    frame(&mut a, 1280.);
    assert!(a.popup.is_none());
    assert_eq!(a.settings.working_limit, WorkingLimit::All);
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::Page(Page::Workspace));
    frame(&mut a, 1280.);
    let action = Action::Setting(Setting::Menu(Select::WorkLimit));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == action && i.value.as_deref() == Some("Все")));
    click(&mut a, &mut cx, action);
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.working_limit.maximum(), Some(1));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    click(&mut a, &mut cx, settings);
    frame(&mut a, 1280.);
    assert_eq!(a.popup.as_ref().unwrap().entries[1].value.as_deref(), Some("1"));
    let (x, y) = (800., 200.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(a.popup.is_none());
    assert_eq!(a.chats[&draft].editor.draft, original);
    let effects = a.take_effects();
    assert!(effects.iter().any(|e| matches!(e, Effect::SaveSettings(s) if s.working_limit.maximum() == Some(1))));
    assert!(effects.iter().all(|e| !matches!(e, Effect::Agent(_) | Effect::Submit(_))));
}
