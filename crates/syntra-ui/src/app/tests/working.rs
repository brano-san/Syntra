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
fn selected_failure_is_acknowledged_only_after_the_last_live_agent_finishes() {
    use syntra_core::failure::FailureKind;
    let (mut a, [id, ..]) = panes();
    let mut children = vec![worker("a", "Review", WorkerKind::Agent, None), worker("b", "Check", WorkerKind::Agent, None)];
    let status = SessionStatus { failure: Some(FailureKind::Quota), finished_turns: 1, last_outcome: Some(TurnOutcome::Failed { message: "Usage limit reached".into() }), ..Default::default() };
    update(&mut a, id, vec![Change::Workers(Workers::restore(children.clone())), Change::Status(Box::new(status.clone()))]);
    for remaining in (0..=2).rev() {
        frame(&mut a, 1280.);
        let c = &a.chats[&id];
        assert_eq!(a.current(), Some(id));
        if remaining > 0 {
            assert_eq!(c.work_group(), WorkGroup::Failed);
        }
        assert!(c.failure_label(Lang(true)).unwrap().contains("Лимит использования"));
        assert_eq!(c.workers.active().agents, remaining);
        assert_eq!(a.navigation.working.contains(&id), remaining > 0);
        assert_eq!(a.navigation.counts.values().sum::<usize>(), usize::from(remaining > 0));
        if remaining > 0 {
            children[remaining - 1].status = WorkerStatus::Failed;
            update(&mut a, id, vec![Change::Workers(Workers::restore(children.clone()))]);
        }
    }
    assert!(a.chats[&id].work_start().is_none());
    assert_eq!(a.chats[&id].work_activity(), Activity::Quiet);
    let r = a.navigation.work_area;
    a.event(Event::MouseMove { x: r.x + 8., y: r.y + 8., mods: Mods::NONE }, &mut Window::default());
    let turn = syntra_core::session::Turn { id: "next".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false };
    update(&mut a, id, vec![Change::Status(Box::new(SessionStatus { turn: Some(turn), failure: None, ..status }))]);
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].work_group(), WorkGroup::Running);
    assert_eq!(a.navigation.work_rows.as_slice(), [navigation::WorkRow::Chat(id)]);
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
    let pending = PendingApproval { request: request.clone(), block: BlockId(1), worker: None, answered: false, failures: 0 };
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
    assert_eq!(items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Сборка Linux", "Метрики проекта", "История сообщений"]);
    assert!(items.iter().all(|i| !i.detail.contains("private error") && !i.detail.contains("cargo test")));
    assert!(items[2].detail.contains("Syntra · WSL · dev@Ubuntu · Завершено"));
    assert!(!items[2].detail.contains("мин"));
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
    assert_eq!(a.navigation.working, vec![error]);
    a.update(Update::Index { session: done, stream: Scope::Foreground, through: a.chats[&done].revision, metas: vec![meta] });
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error]);
    a.show(Panel::Working(0), Rect::default());
    a.update(Update::Blocks { session: done, stream: Scope::Foreground, requested: 0..1, blocks: vec![reply] });
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error]);
    assert!(a.chats[&done].notice.mark().is_none());
    key(&mut a, &mut cx, Key::F(8), Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(error));
    assert!(a.navigation.counts.is_empty());
    assert!(a.navigation.working.is_empty());
    assert_eq!(a.chats[&draft].editor.draft, original);
}

#[test]
fn completed_chats_are_direct_rows_and_the_popup_tracks_the_selected_session_across_changes() {
    let (mut a, [_, _, error, done]) = panes();
    let mut cx = Window::default();
    a.settings.language = Language::English;
    let mut task = worker("child", "Build", WorkerKind::Task, None);
    update(&mut a, done, vec![Change::Workers(Workers::restore(vec![task.clone()])), result(TurnOutcome::Completed)]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![done]);
    assert_eq!(a.chats[&done].work_group(), WorkGroup::Finished);
    assert_eq!(a.navigation.work_rows.as_slice(), [navigation::WorkRow::Chat(done)]);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Working  0"));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name == "Done · 1"));
    assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Working(done)));
    assert_eq!(a.chats[&done].work_state(), L::ChatFinished);
    a.show(Panel::Working(0), Rect::default());
    update(&mut a, error, vec![result(TurnOutcome::Unknown)]);
    frame(&mut a, 1280.);
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.entries[popup.selected].action, Action::Working(done));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(done));
    assert_eq!(a.navigation.working, vec![error]);
    assert!(a.chats[&done].notice.mark().is_none());
    assert_eq!(a.chats[&error].work_group(), WorkGroup::Failed);
    assert!(a.navigation.counts.is_empty());
    assert_eq!(a.chats[&done].workers.active().tasks, 1);
    assert_eq!(a.chats[&done].work_start(), None);
    assert!(a.has_working_workers());
    task.status = WorkerStatus::Completed;
    update(&mut a, done, vec![Change::Workers(Workers::restore(vec![task]))]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![error]);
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

#[test]
fn foreground_completion_and_inactive_split_have_independent_acknowledgement() {
    let (mut a, [active, inactive, ..]) = panes();
    frame(&mut a, 1280.);
    for id in [active, inactive] {
        update(&mut a, id, vec![result(TurnOutcome::Completed)]);
    }
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![inactive]);
    assert!(a.chats[&active].notice.mark().is_none());
    assert_eq!(a.chats[&inactive].notice.mark(), Some(attention::Mark::Finished));
    let mut cx = Window::default();
    let bounds = button(&a, &Action::Working(inactive));
    a.event(Event::MouseMove { x: bounds.x + 10., y: bounds.y + 10., mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![inactive]);
    click(&mut a, &mut cx, Action::Working(inactive));
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
    assert_eq!(a.current(), Some(inactive));
    assert!(a.chats.contains_key(&active) && a.chats.contains_key(&inactive));
}

fn completed(turn: &str, finished_turns: u32) -> Change {
    Change::Status(Box::new(SessionStatus { last_finished_turn: Some(turn.into()), finished_turns, last_outcome: Some(TurnOutcome::Completed), ..Default::default() }))
}

#[test]
fn closing_before_a_frame_acknowledges_only_the_closed_turn_and_never_its_successor() {
    for pending in [false, true] {
        let (mut a, [active, inactive, successor, ..]) = panes();
        let mut cx = Window::default();
        let tab = a.active().unwrap();
        let project = a.chats[&inactive].meta.project;
        a.projects.iter_mut().find(|p| p.id == project).unwrap().collapsed = true;
        frame(&mut a, 1280.);
        update(&mut a, inactive, vec![completed("elsewhere", 1)]);
        a.update(Update::Session(Batch { session: successor, from: 0, through: 1, changes: Arc::new(vec![completed("unread", 1)]) }));
        let from = a.chats[&active].revision;
        let done = Batch { session: active, from, through: from + 1, changes: Arc::new(vec![completed("first", 1)]) };
        a.update(Update::Session(done.clone()));
        if !pending {
            a.drain();
        }
        click(&mut a, &mut cx, Action::Close(tab));
        a.update(Update::Session(done));
        for _ in 0..3 {
            frame(&mut a, 1280.);
        }
        assert_eq!(a.current(), Some(successor));
        for id in [inactive, successor] {
            assert!(a.navigation.working.contains(&id));
            assert_eq!(a.chats[&id].notice.mark(), Some(attention::Mark::Finished));
        }
        assert_eq!(a.navigation.working.len(), 2);
        assert!(a.navigation.counts.is_empty());
        assert_eq!(a.attention.projects[&project], attention::Mark::Finished);
        assert_eq!(a.chats[&active].notice.mark(), None);
        let saved = &a.chats[&active].saved;
        assert_eq!(saved.completed_turn, Some(("first".into(), 0)));
        assert_eq!(saved.work_result, Some(syntra_core::records::WorkResult::Dismissed));
        assert!(saved.unread_result.is_none());
        let view = serde_json::from_slice(&serde_json::to_vec(saved).unwrap()).unwrap();
        let stored = StoredSession { meta: a.chats[&active].meta.clone(), revision: from + 1, blocks: 0, workers: Default::default(), draft: Default::default(), view };
        a.chats.insert(active, Chat::stored(stored));
        update(&mut a, active, vec![completed("first", 1)]);
        let other_tab = a.layout.session_tab(inactive).unwrap();
        click(&mut a, &mut cx, Action::Close(other_tab));
        frame(&mut a, 1280.);
        assert!(!a.attention.projects.contains_key(&project));
        assert_eq!(a.chats[&inactive].notice.mark(), None);
        assert_eq!(a.chats[&active].notice.mark(), None);
        assert!(!a.navigation.working.contains(&active));
        assert_eq!(a.navigation.working, vec![successor]);
        click(&mut a, &mut cx, Action::Working(successor));
        frame(&mut a, 1280.);
        assert!(a.navigation.working.is_empty());
        update(&mut a, active, vec![completed("second", 2)]);
        frame(&mut a, 1280.);
        assert_eq!(a.chats[&active].notice.mark(), Some(attention::Mark::Finished));
        assert!(a.navigation.working.contains(&active));
    }
}

#[test]
fn closing_a_running_tab_does_not_consume_a_later_result() {
    let (mut a, [active, inactive, ..]) = panes();
    frame(&mut a, 1280.);
    let turn = syntra_core::session::Turn { id: "running".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false };
    update(&mut a, inactive, vec![Change::Status(Box::new(SessionStatus { turn: Some(turn), ..Default::default() }))]);
    frame(&mut a, 1280.);
    let tab = a.layout.session_tab(inactive).unwrap();
    click(&mut a, &mut Window::default(), Action::Close(tab));
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(active));
    assert_eq!(a.navigation.working, vec![inactive]);
    assert_eq!(a.navigation.counts.values().sum::<usize>(), 1);
    update(&mut a, inactive, vec![completed("running", 1)]);
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&inactive].notice.mark(), Some(attention::Mark::Finished));
    assert_eq!(a.navigation.working, vec![inactive]);
    assert!(a.navigation.counts.is_empty());
}

#[test]
fn closing_a_rendered_result_does_not_acknowledge_a_newer_queued_turn() {
    let (mut a, [_, inactive, ..]) = panes();
    frame(&mut a, 1280.);
    update(&mut a, inactive, vec![completed("visible", 1)]);
    frame(&mut a, 1280.);
    let tab = a.layout.session_tab(inactive).unwrap();
    let from = a.chats[&inactive].revision;
    a.update(Update::Session(Batch { session: inactive, from, through: from + 1, changes: Arc::new(vec![completed("not seen", 2)]) }));
    click(&mut a, &mut Window::default(), Action::Close(tab));
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&inactive].notice.mark(), Some(attention::Mark::Finished));
    assert_eq!(a.navigation.working, vec![inactive]);
    assert_eq!(a.chats[&inactive].saved.completed_turn, Some(("not seen".into(), 0)));
}

#[test]
fn closing_a_failed_chat_dismisses_its_saved_result_but_not_a_later_failure() {
    use syntra_core::failure::FailureKind;
    use syntra_core::records::WorkResult;
    let (mut a, [_, inactive, ..]) = panes();
    let failure = |turn: &str, finished_turns| {
        Change::Status(Box::new(SessionStatus { last_finished_turn: Some(turn.into()), finished_turns, failure: Some(FailureKind::Provider), last_outcome: Some(TurnOutcome::Failed { message: "provider failure".into() }), ..Default::default() }))
    };
    update(&mut a, inactive, vec![failure("first", 1)]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.work_rows.as_slice(), [navigation::WorkRow::Chat(inactive)]);
    let tab = a.layout.session_tab(inactive).unwrap();
    click(&mut a, &mut Window::default(), Action::Close(tab));
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
    let chat = &a.chats[&inactive];
    assert_eq!(chat.saved.work_result, Some(WorkResult::Dismissed));
    assert!(chat.saved.unread_result.is_none());
    let stored = StoredSession { meta: chat.meta.clone(), revision: chat.revision, blocks: chat.blocks, workers: Default::default(), draft: Default::default(), view: chat.saved.clone() };
    a.chats.insert(inactive, Chat::stored(stored));
    update(&mut a, inactive, vec![failure("first", 1)]);
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
    assert_eq!(a.next_attention(), None);
    update(&mut a, inactive, vec![failure("next", 2)]);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![inactive]);
    assert_eq!(a.next_attention(), Some((inactive, None)));
}

#[test]
fn failure_without_terminal_result_is_acknowledged_when_viewed() {
    let (mut a, [active, ..]) = panes();
    let status = SessionStatus { failure: Some(syntra_core::failure::FailureKind::Quota), ..Default::default() };
    update(&mut a, active, vec![Change::Status(Box::new(status))]);
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
    assert!(a.chats[&active].status.failure.is_some());
    assert!(a.chats[&active].notice.mark().is_none());
}

#[test]
fn working_first_last_transition_and_retry_do_not_leave_a_clickable_ghost() {
    let (mut a, [_, inactive, ..]) = panes();
    let mut gfx = Gfx::new(TestText, 65536);
    let mut cx = Window::default();
    a.motion = true;
    a.settings.reduce_motion = false;
    let start = Instant::now();
    let mut draw = |app: &mut App, ms| {
        app.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 800.) });
        app.navigation.sidebar_view.0.h
    };
    let empty = draw(&mut a, 0);
    update(&mut a, inactive, vec![result(TurnOutcome::Completed)]);
    assert_eq!(draw(&mut a, 5), empty);
    let partial = draw(&mut a, 45);
    let filled = draw(&mut a, 200);
    assert!(empty > partial && partial > filled);
    let old = button(&a, &Action::Working(inactive));
    click(&mut a, &mut cx, Action::Working(inactive));
    assert_eq!(draw(&mut a, 210), filled);
    assert!(a.navigation.working.is_empty());
    assert!(!a.surface.actions.iter().any(|(_, action, _)| *action == Action::Working(inactive)));
    assert!(!matches!(a.surface.at(old.x + 8., old.y + 8.), Some((Action::Working(_), ..))));
    let exiting = draw(&mut a, 245);
    assert!(exiting > filled && exiting < empty);
    let turn = syntra_core::session::Turn { id: "retry".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false };
    let retry = SessionStatus { turn: Some(turn), finished_turns: 1, ..Default::default() };
    update(&mut a, inactive, vec![Change::Status(Box::new(retry))]);
    draw(&mut a, 246);
    draw(&mut a, 450);
    assert_eq!(a.navigation.working, vec![inactive]);
    assert_eq!(a.navigation.counts.values().sum::<usize>(), 1);
    assert_eq!(a.surface.actions.iter().filter(|(_, action, _)| *action == Action::Working(inactive)).count(), 1);
    let done = SessionStatus { last_finished_turn: Some("retry".into()), last_outcome: Some(TurnOutcome::Completed), finished_turns: 2, ..Default::default() };
    update(&mut a, inactive, vec![Change::Status(Box::new(done))]);
    draw(&mut a, 451);
    assert_eq!(draw(&mut a, 670), empty);
    assert!(a.navigation.cards.is_empty());
    assert!(a.navigation.working.is_empty());
    let saved = a.chats[&inactive].saved.clone();
    assert_eq!(saved.work_result, Some(syntra_core::records::WorkResult::Dismissed));
    let chat = Chat::stored(StoredSession { meta: a.chats[&inactive].meta.clone(), revision: 3, blocks: 0, workers: Default::default(), draft: Default::default(), view: saved });
    a.chats.insert(inactive, chat);
    a.rebuild_sidebar();
    assert!(a.navigation.working.is_empty());
}

#[test]
fn background_completion_survives_visibility_and_foreground_popup() {
    let (mut a, [active, ..]) = panes();
    let mut cx = Window::default();
    a.event(Event::Focus(false), &mut cx);
    a.event(Event::Visible(false), &mut cx);
    update(&mut a, active, vec![result(TurnOutcome::Completed)]);
    a.event(Event::Visible(true), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![active]);
    a.show(Panel::WorkOptions, Rect::default());
    a.event(Event::Focus(true), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![active]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
}

#[test]
fn completed_pills_in_split_have_no_idle_tint_and_independent_hover() {
    let (mut a, [left, right, ..]) = panes();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 65536);
    a.settings.theme = ThemeChoice::Dark;
    for (id, count) in [(left, 48), (right, 52)] {
        let agents = (0..count).map(|i| Worker { status: WorkerStatus::Completed, ..worker(&i.to_string(), "Fixture", WorkerKind::Agent, None) });
        update(&mut a, id, vec![Change::Workers(Workers::restore(agents.collect()))]);
    }
    let f = info(2200., 830.);
    a.frame(&mut gfx, f);
    let [one, two] = [left, right].map(|id| button(&a, &Action::Open(Panel::Workers(id, None))));
    let fills = |g: &Gfx<TestText>, r: Rect| {
        let area = r.inset(0., 2.).snap();
        g.dl.instances.iter().find(|i| i.rect == [area.x, area.y, area.w, area.h]).map(|i| i.color)
    };
    assert_eq!((fills(&gfx, one), fills(&gfx, two)), (None, None));
    let (x, y) = (one.x + 8., one.y + 8.);
    a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
    a.frame(&mut gfx, f);
    assert_eq!((fills(&gfx, one), fills(&gfx, two)), (Some(DARK.hover.0), None));
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.frame(&mut gfx, f);
    assert_eq!(fills(&gfx, one), Some(DARK.pressed.0));
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    a.frame(&mut gfx, f);
    assert_eq!(fills(&gfx, one), Some(DARK.selected.0));
    assert_eq!(fills(&gfx, two), None);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.frame(&mut gfx, f);
    assert_eq!(fills(&gfx, one), Some(DARK.hover.0));
    a.event(Event::MouseLeave, &mut cx);
    for _ in 0..3 {
        a.frame(&mut gfx, f);
        assert_eq!((fills(&gfx, one), fills(&gfx, two)), (None, None));
    }
    a.event(Event::MouseMove { x: two.x + 6., y: two.y + 9., mods: Mods::NONE }, &mut cx);
    update(&mut a, left, vec![Change::Workers(Workers::restore(vec![worker("new", "New", WorkerKind::Agent, None)]))]);
    a.frame(&mut gfx, f);
    assert_eq!(fills(&gfx, two), Some(DARK.hover.0));
    a.event(Event::Focus(false), &mut cx);
    a.frame(&mut gfx, f);
    assert_eq!(fills(&gfx, two), None);
}

#[test]
fn child_header_reserves_space_and_return_keeps_parent_position() {
    let mut a = scene(1);
    a.settings.sidebar_open = false;
    a.settings.language = Language::English;
    a.settings.reduce_motion = true;
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 65536);
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.settings.permissions = PermissionMode::Full;
    c.current_mut().unwrap().view.reveal(BlockId(0));
    let saved = c.current().unwrap().view.state().scroll;
    for state in [WorkerStatus::Running, WorkerStatus::Completed, WorkerStatus::Failed] {
        let agent = Worker { status: state, ..worker("worker", &"Long agent title ".repeat(24), WorkerKind::Agent, None) };
        a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![agent]);
        a.run(Action::Stream(id, Some("worker".into())), Rect::default(), &mut cx);
        for scale in [1., 1.25, 1.5, 2.] {
            for width in [340., 1350.] {
                a.frame(&mut gfx, FrameInfo { scale, ..info(width * scale, 580. * scale) });
                let back = button(&a, &Action::Stream(id, None));
                let doc = button(&a, &Action::Doc(id));
                let nodes = &a.surface.tree.nodes;
                let title = nodes.iter().find(|n| n.role == Role::Heading && n.name.contains("Long agent")).unwrap();
                let status = nodes.iter().find(|n| n.role == Role::Status && n.bounds.y >= title.bounds.bottom() && n.bounds.bottom() < doc.y).unwrap();
                let readonly = nodes.iter().find(|n| n.role == Role::Text && n.name.starts_with("Read only")).unwrap();
                assert!(title.bounds.x > back.right());
                assert!(status.bounds.bottom() < doc.y && doc.h > 0. && doc.bottom() < readonly.bounds.y);
                assert!(!nodes.iter().any(|n| n.role == Role::Button && n.name.contains("Full access")));
            }
        }
        click(&mut a, &mut cx, Action::Stream(id, None));
        assert_eq!(a.chats[&id].current().unwrap().view.state().scroll, saved);
    }
}

#[test]
fn restored_projectless_chat_has_the_same_bubble_in_tabs_recent_and_working() {
    let (mut a, [project, projectless, ..]) = panes();
    let mut gfx = Gfx::new(TestText, 65536);
    let mut meta = a.chats[&projectless].meta.clone();
    meta.project = ProjectId(502);
    meta.workspace = WorkspaceId(502);
    meta.root = TargetPath { target: Target::Local, path: "C:/Fixture/chats/502".into() };
    let restored = Chat::stored(StoredSession { meta, revision: 1, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    a.chats.insert(projectless, restored);
    a.ensure_tabs();
    a.settings.sidebar.recent = true;
    a.settings.sidebar.history = vec![projectless];
    a.settings.sidebar.recent_open = true;
    let start = syntra_core::session::Turn { id: "run".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false };
    for id in [projectless, project] {
        update(&mut a, id, vec![Change::Status(Box::new(SessionStatus { turn: Some(start.clone()), ..Default::default() }))]);
    }
    for done in [false, true] {
        if done {
            update(&mut a, projectless, vec![result(TurnOutcome::Completed)]);
        }
        for k in [1., 1.25, 1.5, 2.] {
            a.frame(&mut gfx, FrameInfo { scale: k, ..info(1800. * k, 1200. * k) });
            let has_stroke = |x: f32, y: f32| {
                gfx.dl.instances.iter().any(|i| {
                    let [left, top, width, height] = i.rect;
                    (width - 1.2 * k).abs() < 0.01 && (height - width).abs() < 0.01 && (left + width / 2. - x).abs() < 0.01 && (top + height / 2. - y).abs() < 0.01
                })
            };
            for id in [projectless, project] {
                let tab = button(&a, &Action::Tab(a.layout.session_tab(id).unwrap()));
                let card = button(&a, &Action::Working(id));
                for (x, y) in [(tab.x + 10. * k, tab.y + 9. * k), (card.x + 9. * k, card.y + (20. * k).round() / 2. - 4. * k)] {
                    assert_eq!(has_stroke(x + 4. * k, y + 14. * k), id == projectless);
                    assert_eq!(has_stroke(x + 8. * k, y + 4.5 * k), id == project);
                }
            }
            let recent = button(&a, &Action::Shortcut(sidebar::Section::Recent, projectless));
            assert!(has_stroke(recent.x + 12. * k, recent.y + recent.h * 0.5 + 6. * k));
            assert_eq!(a.work_project(&a.chats[&projectless]), a.lang().t(L::NoProject));
        }
    }
}

#[test]
fn chats_interrupted_by_a_shutdown_are_listed_directly_until_viewed() {
    let (mut a, [draft, first, second, done]) = panes();
    let mut cx = Window::default();
    a.settings.language = Language::English;
    let restore = |a: &mut App, id: SessionId, view: ViewState| {
        let chat = Chat::stored(StoredSession { meta: a.chats[&id].meta.clone(), revision: 3, blocks: 0, workers: Default::default(), draft: Default::default(), view });
        a.chats.insert(id, chat);
    };
    for id in [first, second] {
        restore(&mut a, id, ViewState { interrupted: true, work_result: Some(syntra_core::records::WorkResult::Dismissed), ..Default::default() });
    }
    restore(&mut a, done, ViewState { work_result: Some(syntra_core::records::WorkResult::Done), ..Default::default() });
    a.rebuild_sidebar();
    let mut expected = vec![first, second];
    expected.sort();
    expected.push(done);
    assert_eq!(a.navigation.working, expected);
    let rows = a.navigation.work_preview(620., 26., 65., None);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| matches!(row, navigation::WorkRow::Chat(_))));
    assert_eq!(a.working_items(0)[0].action, Action::Working(expected[0]));
    a.take_effects();
    a.event(Event::Focus(false), &mut cx);
    frame(&mut a, 1280.);
    assert!(a.chats[&first].interrupted && a.chats[&second].interrupted);
    a.event(Event::Focus(true), &mut cx);
    a.run(Action::Working(second), Rect::default(), &mut cx);
    frame(&mut a, 1280.);
    frame(&mut a, 1280.);
    assert_eq!(a.current(), Some(second));
    assert!(!a.chats[&second].interrupted && a.chats[&first].interrupted);
    let effects = a.take_effects();
    assert!(effects.iter().any(|e| matches!(e, Effect::SaveView { session, view, .. } if *session == second && !view.interrupted)));
    assert!(effects.iter().all(|e| !matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::OpenSession { .. })));
    let saved = a.chats[&second].saved.clone();
    restore(&mut a, second, saved);
    a.rebuild_sidebar();
    assert_eq!(a.navigation.working, vec![first, done]);
    let started = SessionStatus { turn: Some(syntra_core::session::Turn { id: "next".into(), started_ms: 1, origin: TurnOrigin::Unknown, interrupting: false }), ..Default::default() };
    update(&mut a, first, vec![Change::Status(Box::new(started))]);
    assert!(!a.chats[&first].interrupted);
    let _ = draft;
}

fn permission(serial: u32, questions: bool) -> PendingApproval {
    let subject = if questions { ApprovalSubject::Questions(vec![]) } else { ApprovalSubject::Command { command: "cargo test".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] } };
    let request = ApprovalRequest { id: ApprovalId { connection: ConnectionId(12), serial }, operation: None, blocking: true, subject, reason: None, options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }] };
    PendingApproval { request, block: BlockId(1), worker: None, answered: false, failures: 0 }
}

fn ask(a: &mut App, session: SessionId, questions: bool) {
    update(a, session, vec![Change::Status(Box::new(SessionStatus { connection: Some(ConnectionId(12)), approvals: vec![permission(1, questions)], ..Default::default() }))]);
}

#[test]
fn chats_waiting_for_the_user_come_first_among_kept_results() {
    use navigation::WorkRow::{Chat as Row, More};
    use syntra_core::records::WorkResult;
    for interrupted in [true, false] {
        let (mut a, [_, first, second, waiting]) = panes();
        for id in [first, second] {
            let view = ViewState { interrupted, work_result: Some(if interrupted { WorkResult::Dismissed } else { WorkResult::Done }), ..Default::default() };
            let chat = Chat::stored(StoredSession { meta: a.chats[&id].meta.clone(), revision: 3, blocks: 0, workers: Default::default(), draft: Default::default(), view });
            a.chats.insert(id, chat);
        }
        a.rebuild_sidebar();
        let kept = a.navigation.work_preview(620., 26., 65., None);
        assert_eq!(kept.len(), 2);
        ask(&mut a, waiting, false);
        a.rebuild_sidebar();
        let nav = &a.navigation;
        assert_eq!(nav.work_preview(620., 26., 65., None).as_slice(), [Row(waiting), kept[0], kept[1]]);
        assert_eq!(nav.work_preview(620., 26., 65., Some(2)).as_slice(), [Row(waiting), kept[0], More(1)]);
        assert_eq!(nav.work_preview(91., 26., 65., None).as_slice(), [Row(waiting), More(2)]);
        update(&mut a, waiting, vec![Change::Status(Box::default())]);
        a.rebuild_sidebar();
        assert_eq!(a.navigation.work_preview(620., 26., 65., Some(2)), kept);
    }
}

#[test]
fn the_remainder_names_requests_that_do_not_fit() {
    for (language, approval, both) in [(Language::English, "2 more · 1 needs approval", "3 more · 2 waiting for you"), (Language::Russian, "Ещё 2 · 1 ждёт разрешения", "Ещё 3 · 2 ждут вас")] {
        let (mut a, [_, first, second, third]) = panes();
        a.settings.language = language;
        a.settings.working_limit = WorkingLimit::Count(1);
        for id in [first, second] {
            ask(&mut a, id, false);
        }
        update(&mut a, third, vec![result(TurnOutcome::Completed)]);
        frame(&mut a, 1280.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == approval), "{:?}", a.navigation.work_rows);
        let shown = a.navigation.work_lines[0];
        let card = button(&a, &Action::Working(shown));
        a.pointer = Some((card.x + 10., card.y + 10.));
        ask(&mut a, third, true);
        let fourth = a.current().unwrap();
        update(&mut a, fourth, vec![Change::Workers(Workers::restore(vec![worker("agent", "Build", WorkerKind::Agent, None)]))]);
        a.pointer = None;
        frame(&mut a, 1280.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == both), "{:?}", a.navigation.working);
    }
    let text = |russian, n, requests| navigation::more_work(Lang(russian), n, requests);
    assert_eq!(text(false, 3, [0, 0]), "3 more chats");
    assert_eq!(text(true, 3, [0, 0]), "Ещё 3 чата");
    assert_eq!(text(false, 9, [2, 0]), "9 more · 2 need approval");
    assert_eq!(text(false, 9, [0, 1]), "9 more · 1 needs input");
    assert_eq!(text(true, 9, [5, 0]), "Ещё 9 · 5 ждут разрешения");
    assert_eq!(text(true, 30, [21, 0]), "Ещё 30 · 21 ждёт разрешения");
    assert_eq!(text(true, 9, [0, 3]), "Ещё 9 · 3 ждут ответа");
}

#[test]
fn a_viewed_stop_leaves_working_unless_messages_are_still_queued() {
    use crate::effect::{QueuePause, QueueView};
    use syntra_core::records::{QueueItem, WorkResult};
    for queued in [false, true] {
        let (mut a, [active, inactive, ..]) = panes();
        frame(&mut a, 1280.);
        let stopped = || Change::Status(Box::new(SessionStatus { finished_turns: 1, last_finished_turn: Some("turn".into()), last_outcome: Some(TurnOutcome::Interrupted), ..Default::default() }));
        let queue = |items| QueueView { items, pause: Some(QueuePause::Stop), ..Default::default() };
        let item = Arc::new(QueueItem { message: "next".into(), draft: Draft { text: "Continue".into(), ..Default::default() }, answers: None });
        for id in [active, inactive] {
            if queued {
                a.update(Update::Queue { session: id, state: queue(vec![item.clone()]) });
            }
            update(&mut a, id, vec![stopped()]);
        }
        frame(&mut a, 1280.);
        assert_eq!(a.chats[&inactive].work_result, Some(WorkResult::Stopped));
        assert!(a.navigation.working.contains(&inactive));
        assert_eq!(a.navigation.working.contains(&active), queued);
        let tab = a.layout.session_tab(inactive).unwrap();
        click(&mut a, &mut Window::default(), Action::Close(tab));
        frame(&mut a, 1280.);
        assert_eq!(a.navigation.working.contains(&inactive), queued);
        for id in [active, inactive] {
            a.update(Update::Queue { session: id, state: queue(vec![]) });
        }
        a.drain();
        a.run(Action::Working(inactive), Rect::default(), &mut Window::default());
        frame(&mut a, 1280.);
        frame(&mut a, 1280.);
        assert!(!a.navigation.working.contains(&inactive));
        assert_eq!(a.chats[&inactive].saved.work_result, Some(WorkResult::Dismissed));
    }
}

#[test]
fn a_failure_below_the_visible_text_stays_in_working_until_it_is_reached() {
    use syntra_core::failure::FailureKind;
    let (mut a, [active, ..]) = panes();
    let blocks = (0..40).map(|i| {
        let body = Body::Assistant { key: format!("answer-{i}").as_str().into(), text: "A line of the answer.\n\nAnother line.".into(), complete: true, summary: None, duration_ms: None };
        let block = Arc::new(Block { id: BlockId(i), at_ms: 20, revision: 1, body });
        Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } }
    });
    update(&mut a, active, blocks.collect());
    frame(&mut a, 1280.);
    a.chats.get_mut(&active).unwrap().current_mut().unwrap().view.reveal(BlockId(0));
    frame(&mut a, 1280.);
    assert!(!a.chats[&active].current().unwrap().view.following());
    let failed = SessionStatus { finished_turns: 1, failure: Some(FailureKind::Provider), last_outcome: Some(TurnOutcome::Failed { message: "private".into() }), ..Default::default() };
    update(&mut a, active, vec![Change::Status(Box::new(failed))]);
    for _ in 0..3 {
        frame(&mut a, 1280.);
    }
    assert_eq!(a.current(), Some(active));
    assert_eq!(a.navigation.working, vec![active]);
    assert_eq!(a.chats[&active].notice.mark(), Some(attention::Mark::Failed));
    a.run(Action::Latest(active), Rect::default(), &mut Window::default());
    frame(&mut a, 1280.);
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());
    assert!(a.chats[&active].notice.mark().is_none());
}
