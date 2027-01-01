#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::session::{Resume, SessionState};

fn live() -> (App, SessionId, SessionState) {
    let mut app = App::new(true);
    app.settings.language = Language::Russian;
    app.attention.event(&Event::Visible(false));
    let id = app.current().unwrap();
    let mut state = SessionState::new(id, Resume::default());
    state.connecting(ConnectionId(5));
    (app, id, state)
}

fn feed(state: &mut SessionState, id: SessionId, event: AgentEvent) {
    let at_ms = if matches!(event, AgentEvent::TurnEnded { .. }) { 73_000 } else { 1_000 };
    assert!(state.apply(SessionEvent { session: id, connection: ConnectionId(5), at_ms, scope: Scope::Foreground, event }));
}

fn start(state: &mut SessionState, id: SessionId) {
    feed(state, id, AgentEvent::TurnStarted { turn: "abc".into(), origin: TurnOrigin::Unknown });
}

fn finish(state: &mut SessionState, id: SessionId, outcome: TurnOutcome) -> Batch {
    feed(state, id, AgentEvent::TextFinished { key: "answer".into(), text: "private".into() });
    feed(state, id, AgentEvent::TurnEnded { turn: "abc".into(), outcome });
    state.take_batch().unwrap()
}

fn take(app: &mut App) -> Alert {
    let Some(Request::Show(alert)) = app.next_notification() else { unreachable!() };
    assert!(app.next_notification().is_none());
    alert
}

fn worker_event(state: &mut SessionState, id: SessionId, name: &str, kind: WorkerKind, status: WorkerStatus) {
    let worker = Worker {
        id: name.into(),
        run: 1,
        kind,
        parent: None,
        operation: None,
        title: name.into(),
        role: None,
        status,
        started_ms: Some(if kind == WorkerKind::Task { 1 } else { 2_000 }),
        ended_ms: (status != WorkerStatus::Running).then_some(80_000),
        summary: None,
        output_path: None,
        can_stop: status == WorkerStatus::Running,
        can_message: false,
    };
    feed(state, id, AgentEvent::WorkerUpserted(worker));
}

fn publish(app: &mut App, state: &mut SessionState) {
    app.update(Update::Session(state.take_batch().unwrap()));
    app.drain_background();
}

#[test]
fn two_background_tasks_allow_one_immediate_reply_and_independent_task_alerts() {
    let (mut app, id, mut state) = live();
    app.settings.notifications.tasks = true;
    start(&mut state, id);
    for name in ["server", "build"] {
        worker_event(&mut state, id, name, WorkerKind::Task, WorkerStatus::Running);
    }
    publish(&mut app, &mut state);
    assert_eq!(app.chats[&id].work_start(), Some(1_000));
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    assert_eq!(take(&mut app).body, "Работа завершена");
    assert_eq!(app.chats[&id].workers.active().tasks, 2);
    assert_eq!(app.chats[&id].work_activity(), Activity::Quiet);
    assert_eq!(app.chats[&id].work_start(), None);
    assert_eq!(app.chats[&id].work_duration(9_000_000), Some(72_000));
    assert_eq!(app.next_attention(), Some((id, None)));
    worker_event(&mut state, id, "build", WorkerKind::Task, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert_eq!(take(&mut app).body, "Фоновая задача завершена");
    worker_event(&mut state, id, "server", WorkerKind::Task, WorkerStatus::Failed);
    publish(&mut app, &mut state);
    assert!(app.next_notification().is_none());
    let c = &app.chats[&id];
    assert_eq!(c.work_group(), navigation::WorkGroup::Finished);
    assert_eq!(c.work_duration(99_000_000), Some(72_000));
    assert_eq!(c.notice.mark(), Some(attention::Mark::Finished));
    assert_eq!(c.status.failure, None);
}

#[test]
fn only_the_last_subagent_releases_the_unread_reply_and_notification() {
    let (mut app, id, mut state) = live();
    start(&mut state, id);
    worker_event(&mut state, id, "server", WorkerKind::Task, WorkerStatus::Running);
    for name in ["one", "two"] {
        worker_event(&mut state, id, name, WorkerKind::Agent, WorkerStatus::Running);
    }
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    for name in ["one", "two"] {
        let c = &app.chats[&id];
        assert_eq!(c.work_activity(), Activity::Running);
        assert_eq!(c.work_group(), navigation::WorkGroup::Running);
        assert_eq!(c.work_start(), Some(2_000));
        assert!(app.next_attention().is_none());
        assert!(!app.attention_pending());
        assert!(app.next_notification().is_none());
        worker_event(&mut state, id, name, WorkerKind::Agent, WorkerStatus::Completed);
        publish(&mut app, &mut state);
    }
    assert_eq!(app.chats[&id].workers.active().tasks, 1);
    assert_eq!(app.chats[&id].work_activity(), Activity::Quiet);
    assert_eq!(app.next_attention(), Some((id, None)));
    assert!(app.attention_pending());
    let alert = take(&mut app);
    assert_eq!(alert.body, "Работа завершена");
    assert!(alert.destination.unwrap().block.is_some());
    worker_event(&mut state, id, "server", WorkerKind::Task, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert!(app.next_notification().is_none());
}

#[test]
fn starting_a_new_turn_discards_a_deferred_completion() {
    let (mut app, id, mut state) = live();
    start(&mut state, id);
    worker_event(&mut state, id, "one", WorkerKind::Agent, WorkerStatus::Running);
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    feed(&mut state, id, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown });
    worker_event(&mut state, id, "one", WorkerKind::Agent, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert_eq!(app.chats[&id].work_activity(), Activity::Running);
    assert!(app.next_attention().is_none());
    assert!(app.next_notification().is_none());
    feed(&mut state, id, AgentEvent::TurnEnded { turn: "new".into(), outcome: TurnOutcome::Interrupted });
    publish(&mut app, &mut state);
    assert!(app.next_attention().is_none());
    assert!(app.next_notification().is_none());
}

#[test]
fn queued_worker_and_reply_notifications_survive_hiding_or_loading_the_index_once() {
    for hide in [true, false] {
        let (mut app, id, mut state) = live();
        app.settings.notifications.tasks = true;
        app.settings.notifications.agents = true;
        let c = app.chats.get_mut(&id).unwrap();
        c.show(&mut app.effects);
        c.current_mut().unwrap().loading = true;
        start(&mut state, id);
        worker_event(&mut state, id, "agent", WorkerKind::Agent, WorkerStatus::Running);
        worker_event(&mut state, id, "task", WorkerKind::Task, WorkerStatus::Running);
        let first = finish(&mut state, id, TurnOutcome::Completed);
        app.update(Update::Session(first.clone()));
        app.drain_background();
        assert!(app.next_notification().is_none());
        worker_event(&mut state, id, "agent", WorkerKind::Agent, WorkerStatus::Completed);
        publish(&mut app, &mut state);
        let Some(Request::Show(agent)) = app.next_notification() else { unreachable!() };
        assert_eq!(agent.body, "Подагенты завершили работу");
        let reply = take(&mut app);
        assert_eq!(reply.body, "Работа завершена");
        assert!(reply.destination.unwrap().block.is_some());
        app.update(Update::Session(first));
        app.drain_background();
        worker_event(&mut state, id, "task", WorkerKind::Task, WorkerStatus::Completed);
        publish(&mut app, &mut state);
        assert_eq!(take(&mut app).body, "Фоновая задача завершена");
        assert_eq!(app.chats[&id].waiting.len(), 3);
        assert_eq!(app.chats[&id].status.finished_turns, 0);
        app.desktop.seen.clear();
        if hide {
            app.chats.get_mut(&id).unwrap().hide(&mut app.effects);
        } else {
            app.update(Update::Index { session: id, stream: Scope::Foreground, through: state.revision(), metas: vec![] });
            while app.drain_background() {}
        }
        assert!(app.chats[&id].waiting.is_empty());
        assert_eq!(app.chats[&id].status.finished_turns, 1);
        assert_eq!(app.next_attention(), Some((id, None)));
        assert!(app.next_notification().is_none());
    }
}

#[test]
fn a_new_queued_turn_cancels_the_previous_reply_before_the_agent_finishes() {
    let (mut app, id, mut state) = live();
    let c = app.chats.get_mut(&id).unwrap();
    c.show(&mut app.effects);
    c.current_mut().unwrap().loading = true;
    start(&mut state, id);
    worker_event(&mut state, id, "agent", WorkerKind::Agent, WorkerStatus::Running);
    publish(&mut app, &mut state);
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    feed(&mut state, id, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown });
    publish(&mut app, &mut state);
    worker_event(&mut state, id, "agent", WorkerKind::Agent, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert!(app.next_notification().is_none());
    app.chats.get_mut(&id).unwrap().hide(&mut app.effects);
    assert!(app.next_attention().is_none());
    assert_eq!(app.chats[&id].work_activity(), Activity::Running);
}

#[test]
fn live_final_reply_has_duration_and_routes_once_without_copying_message_text() {
    let (mut app, id, mut state) = live();
    app.settings.notifications.previews = true;
    start(&mut state, id);
    feed(&mut state, id, AgentEvent::TextFinished { key: "progress".into(), text: "private".into() });
    app.update(Update::Session(state.take_batch().unwrap()));
    app.drain_background();
    assert!(app.next_notification().is_none());
    let batch = finish(&mut state, id, TurnOutcome::Completed);
    app.update(Update::Session(batch.clone()));
    app.update(Update::Session(batch));
    app.drain_background();
    let alert = take(&mut app);
    assert_eq!(alert.body, "Работа завершена · 1 мин 12 с");
    assert_eq!(alert.destination.unwrap().block, Some(BlockId(1)));
    assert_eq!(alert.destination.unwrap().session, id);
}

#[test]
fn claude_quota_alert_is_scoped_once_and_does_not_repeat_after_child_updates_or_replay() {
    let (mut app, id, mut state) = live();
    app.settings.notifications.previews = true;
    app.settings.notifications.agents = true;
    let c = app.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.meta.title = "Review".into();
    let project = c.meta.project;
    let scope = QuotaScope { provider: ProviderKind::Claude, target: c.meta.root.target.clone(), login: c.meta.history.login };
    let now = now_ms();
    app.quota.observe(
        scope,
        now,
        QuotaObservation {
            account: None,
            plan: None,
            coverage: QuotaCoverage::Patch,
            availability: QuotaAvailability::Reported,
            blocked: Some(true),
            buckets: vec![QuotaBucket { id: "five_hour".into(), name: None, window_minutes: Some(300), used_percent: Some(100.), status: BucketStatus::Exhausted, resets_at_ms: Some(now + 3_600_000) }],
        },
    );
    start(&mut state, id);
    worker_event(&mut state, id, "one", WorkerKind::Agent, WorkerStatus::Running);
    publish(&mut app, &mut state);
    worker_event(&mut state, id, "one", WorkerKind::Agent, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert!(app.next_notification().is_none());
    worker_event(&mut state, id, "two", WorkerKind::Agent, WorkerStatus::Running);
    let failed = finish(&mut state, id, TurnOutcome::Failed { message: "Usage limit reached".into() });
    app.update(Update::Session(failed.clone()));
    app.drain_background();
    let alert = take(&mut app);
    assert!(alert.title.contains("Review"));
    assert!(alert.body.contains("Claude") && alert.body.contains("Лимит использования") && alert.body.contains(app.lang().t(L::Resets)));
    let dest = alert.destination.unwrap();
    assert_eq!((dest.project, dest.session), (project, id));
    app.desktop.seen.clear();
    app.desktop_events(&failed);
    worker_event(&mut state, id, "two", WorkerKind::Agent, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert!(app.next_notification().is_none());
    assert_eq!(app.chats[&id].status.failure, Some(FailureKind::Quota));
    for (turn, outcome) in [("late", TurnOutcome::Completed), ("late2", TurnOutcome::Failed { message: "Usage limit reached".into() })] {
        feed(&mut state, id, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::Worker { id: "two".into() } });
        feed(&mut state, id, AgentEvent::TextFinished { key: turn.into(), text: "late child report".into() });
        feed(&mut state, id, AgentEvent::TurnEnded { turn: turn.into(), outcome });
        publish(&mut app, &mut state);
        assert!(app.next_notification().is_none());
        assert_eq!(app.chats[&id].status.failure, Some(FailureKind::Quota));
        assert_eq!(app.chats[&id].status.finished_turns, 1);
    }
    feed(&mut state, id, AgentEvent::TurnStarted { turn: "retry".into(), origin: TurnOrigin::Unknown });
    feed(&mut state, id, AgentEvent::TurnEnded { turn: "retry".into(), outcome: TurnOutcome::Completed });
    publish(&mut app, &mut state);
    assert_eq!(app.chats[&id].status.failure, None);
}

#[test]
fn interruptions_are_silent_and_failures_are_generic() {
    let (mut app, id, mut state) = live();
    start(&mut state, id);
    app.desktop_events(&finish(&mut state, id, TurnOutcome::Interrupted));
    assert!(app.next_notification().is_none());
    let (mut app, id, mut state) = live();
    start(&mut state, id);
    app.desktop_events(&finish(&mut state, id, TurnOutcome::Failed { message: "private arguments".into() }));
    assert_eq!(take(&mut app).body, "Работа остановлена");
}

#[test]
fn questions_and_permissions_use_separate_switches_and_do_not_leak_commands() {
    for question in [false, true] {
        let (mut app, id, mut state) = live();
        app.settings.notifications.questions = question;
        app.settings.notifications.approvals = !question;
        let subject = if question { ApprovalSubject::Questions(vec![]) } else { ApprovalSubject::Command { command: "private".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] } };
        start(&mut state, id);
        feed(&mut state, id, AgentEvent::ApprovalRequested(ApprovalRequest { id: ApprovalId { connection: ConnectionId(5), serial: 1 }, subject, blocking: true, reason: None, options: vec![], operation: None }));
        let batch = state.take_batch().unwrap();
        app.desktop_events(&batch);
        app.desktop_events(&batch);
        let alert = take(&mut app);
        assert_eq!(alert.body, if question { "Требуется ответ" } else { "Требуется разрешение" });
        assert_eq!(alert.destination.unwrap().block, Some(BlockId(0)));
    }
}

#[test]
fn muted_chats_keep_unread_results_and_survive_settings_round_trip() {
    let (mut app, id, mut state) = live();
    app.mute(ScopeId::Chat(id), Period::Always);
    let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&app.settings).unwrap()).unwrap();
    assert_eq!(restored.muted_chats.get(&id), Some(&i64::MAX));
    start(&mut state, id);
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    assert!(app.next_notification().is_none());
    assert_eq!(app.next_attention(), Some((id, None)));
    app.mute(ScopeId::Chat(id), Period::Off);
    assert!(!app.muted(ScopeId::Chat(id), now_ms()));
    assert_eq!(Period::Tomorrow.deadline(3_600_000, 3 * 3_600_000), 21 * 3_600_000);
    assert_eq!(Period::Eight.deadline(10, -3_600_000), 10 + 8 * 3_600_000);
}

#[test]
fn stale_activation_preserves_draft_and_never_issues_a_provider_command() {
    let (mut app, id, _) = live();
    let chat = app.chats.get_mut(&id).unwrap();
    chat.editor.draft.text = "draft".into();
    let project = chat.meta.project;
    app.take_effects();
    app.open_notification(Destination { session: SessionId::fresh(), project, block: None });
    assert!(app.notification_host.toast.is_some());
    assert_eq!(app.current(), Some(id));
    assert_eq!(app.chats[&id].editor.draft.text, "draft");
    assert!(app.take_effects().is_empty());
}

#[test]
fn feedback_29_notification_title_is_scoped_and_respects_privacy() {
    for (previews, title, allowed) in [(false, "Обновление драйвера", false), (true, "Обновление драйвера", true), (true, "Доступ token=UNITTEST", false)] {
        let (mut app, id, mut state) = live();
        app.settings = serde_json::from_value(serde_json::json!({"language": "russian", "notifications": {"previews": previews}})).unwrap();
        app.chats.get_mut(&id).unwrap().meta.title = title.into();
        start(&mut state, id);
        publish(&mut app, &mut state);
        app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
        app.drain_background();
        let notice = take(&mut app);
        assert_eq!(notice.title.contains(title), allowed);
        assert_eq!(notice.destination.unwrap().session, id);
    }
}

#[test]
fn feedback29_long_and_unnamed_chat_notifications_keep_their_destinations() {
    for name in [String::new(), "Чат на проверке ".repeat(20)] {
        let (mut app, id, mut state) = live();
        app.settings.notifications.previews = true;
        app.chats.get_mut(&id).unwrap().meta.title = name.clone();
        let project = app.chats[&id].meta.project;
        start(&mut state, id);
        publish(&mut app, &mut state);
        app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
        app.drain_background();
        let notice = take(&mut app);
        let destination = notice.destination.unwrap();
        assert_eq!((destination.session, destination.project), (id, project));
        assert_eq!(notice.title == "Новый чат", name.is_empty());
        assert!(notice.title.chars().count() <= 81);
    }
}

#[test]
fn notification_details_toggle_keeps_the_status_visible() {
    for (lang, label, heading) in [(Language::English, "Details and duration", "Work stopped"), (Language::Russian, "Подробности и время работы", "Работа остановлена")] {
        let (mut app, _, _) = live();
        app.settings.language = lang;
        app.show(Panel::Settings, Rect::default());
        app.category(preferences::Page::Alerts);
        let rows = &app.popup.as_ref().unwrap().entries;
        let setting = rows.iter().find(|i| i.action == Action::Setting(Setting::NotifyPreviews)).unwrap();
        let russian = app.lang().0;
        assert_eq!(Kind::Failure.text(russian, false), heading);
        assert!(Kind::Failure.text(russian, true).starts_with(&format!("{heading}\n")));
        let reply = Kind::Reply(72_000);
        assert_eq!(reply.text(russian, true), format!("{} · {}", reply.text(russian, false), crate::duration::elapsed(72_000, russian)));
        assert_eq!(setting.name, label);
    }
}

#[test]
fn old_profiles_keep_their_choice_and_title_and_detail_toggles_are_independent() {
    let (mut app, _, _) = live();
    assert!(app.settings.notifications.show_titles());
    assert!(!app.settings.notifications.previews);
    for legacy in [serde_json::json!({}), serde_json::json!({"notifications": {}}), serde_json::json!({"notifications": {"previews": false}})] {
        app.settings = serde_json::from_value(legacy).unwrap();
        assert!(!app.settings.notifications.show_titles());
        app.setting(Setting::NotifyPreviews);
        assert!(app.settings.notifications.previews);
        assert!(!app.settings.notifications.show_titles());
        app.setting(Setting::NotifyTitles);
        app.setting(Setting::NotifyPreviews);
        let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&app.settings).unwrap()).unwrap();
        assert!(restored.notifications.show_titles());
        assert!(!restored.notifications.previews);
    }
    app.settings = serde_json::from_value(serde_json::json!({"notifications":{"previews":true}})).unwrap();
    app.setting(Setting::NotifyTitles);
    assert!(!app.settings.notifications.show_titles());
    assert!(app.settings.notifications.previews);
}

#[test]
fn final_choice_prompt_and_nonblocking_questions_are_notified_once() {
    for structured in [false, true] {
        let (mut app, id, mut s) = live();
        app.settings.notifications.questions = true;
        start(&mut s, id);
        feed(&mut s, id, AgentEvent::TextDelta { key: "a".into(), text: "Which would you prefer?".into() });
        publish(&mut app, &mut s);
        assert!(app.next_notification().is_none());
        let text = if structured { "Select an option" } else { "Which would you prefer?\n- First\n- Second" };
        feed(&mut s, id, AgentEvent::TextFinished { key: "a".into(), text: text.into() });
        if structured {
            let item = Question { id: "item".into(), header: String::new(), text: text.into(), choices: vec![], multiple: false, free_text: true, secret: false, optional: false };
            feed(&mut s, id, AgentEvent::AsyncQuestions { key: "a".into(), turn: "abc".into(), questions: vec![item].into() });
        } else {
            publish(&mut app, &mut s);
            assert!(app.next_notification().is_none());
        }
        feed(&mut s, id, AgentEvent::TurnEnded { turn: "abc".into(), outcome: TurnOutcome::Completed });
        let batch = s.take_batch().unwrap();
        app.update(Update::Session(batch.clone()));
        app.update(Update::Session(batch));
        app.drain_background();
        let alert = take(&mut app);
        assert_eq!(alert.body, "Требуется ответ");
        let dest = alert.destination.unwrap();
        assert_eq!((dest.session, dest.block), (id, Some(BlockId(0))));
        assert_eq!(app.next_attention(), Some((id, Some(BlockId(0)))));
    }
}

fn wake_turn(app: &mut App, state: &mut SessionState, id: SessionId, turn: &str) {
    feed(state, id, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::Worker { id: "build".into() } });
    publish(app, state);
}

fn end_turn(app: &mut App, state: &mut SessionState, id: SessionId, turn: &str, outcome: TurnOutcome) {
    feed(state, id, AgentEvent::TextFinished { key: turn.into(), text: "private".into() });
    feed(state, id, AgentEvent::TurnEnded { turn: turn.into(), outcome });
    publish(app, state);
}

#[test]
fn an_automatic_turn_after_a_background_task_notifies_once() {
    for (outcome, body) in [(TurnOutcome::Completed, "Работа завершена"), (TurnOutcome::Failed { message: "private".into() }, "Работа остановлена")] {
        let (mut app, id, mut state) = live();
        app.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
        start(&mut state, id);
        worker_event(&mut state, id, "build", WorkerKind::Task, WorkerStatus::Running);
        publish(&mut app, &mut state);
        app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
        app.drain_background();
        assert_eq!(take(&mut app).body, "Работа завершена");
        worker_event(&mut state, id, "build", WorkerKind::Task, WorkerStatus::Completed);
        wake_turn(&mut app, &mut state, id, "wake");
        assert!(app.next_notification().is_none());
        end_turn(&mut app, &mut state, id, "wake", outcome);
        assert_eq!(take(&mut app).body, body);
    }
}

#[test]
fn automatic_turns_are_merged_until_the_last_subagent_finishes() {
    let (mut app, id, mut state) = live();
    start(&mut state, id);
    for name in ["build", "two"] {
        worker_event(&mut state, id, name, WorkerKind::Agent, WorkerStatus::Running);
    }
    app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
    app.drain_background();
    worker_event(&mut state, id, "build", WorkerKind::Agent, WorkerStatus::Completed);
    wake_turn(&mut app, &mut state, id, "wake");
    end_turn(&mut app, &mut state, id, "wake", TurnOutcome::Completed);
    assert!(app.next_notification().is_none());
    worker_event(&mut state, id, "two", WorkerKind::Agent, WorkerStatus::Completed);
    publish(&mut app, &mut state);
    assert_eq!(take(&mut app).body, "Работа завершена");
}

#[test]
fn an_interrupted_automatic_turn_stays_silent() {
    let (mut app, id, mut state) = live();
    wake_turn(&mut app, &mut state, id, "wake");
    assert!(state.interrupting(&"wake".into()));
    publish(&mut app, &mut state);
    end_turn(&mut app, &mut state, id, "wake", TurnOutcome::Failed { message: "aborted".into() });
    assert!(app.next_notification().is_none());
}

#[test]
fn a_lost_connection_notifies_while_a_subagent_runs_and_not_when_idle() {
    for (kind, expected) in [(Some(WorkerKind::Agent), 1), (Some(WorkerKind::Task), 0), (None, 0)] {
        let (mut app, id, mut state) = live();
        start(&mut state, id);
        if let Some(kind) = kind {
            worker_event(&mut state, id, "one", kind, WorkerStatus::Running);
        }
        app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
        app.drain_background();
        while app.next_notification().is_some() {}
        feed(&mut state, id, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: "private".into(), resumable: true });
        publish(&mut app, &mut state);
        let alerts: Vec<_> = std::iter::from_fn(|| app.next_notification()).collect();
        assert_eq!(alerts.len(), expected, "{alerts:?}");
        assert!(alerts.iter().all(|alert| matches!(alert, Request::Show(alert) if alert.body == "Работа остановлена")));
    }
}

#[test]
fn hidden_titles_keep_a_prompt_derived_name_out_of_the_alert() {
    for shown in [false, true] {
        let (mut app, id, mut state) = live();
        app.settings.notifications.previews = true;
        app.settings.notifications.titles = Some(shown);
        let title = titles::local("Fire Ivan Petrov on Friday").unwrap();
        app.chats.get_mut(&id).unwrap().meta.title = title.clone();
        start(&mut state, id);
        app.update(Update::Session(finish(&mut state, id, TurnOutcome::Completed)));
        app.drain_background();
        let alert = take(&mut app);
        assert_eq!(alert.title.contains(&title), shown);
        assert!(!alert.body.contains(&title));
    }
}
