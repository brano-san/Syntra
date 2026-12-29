use super::*;
use crate::app::notifications::{Destination, Request};

#[test]
fn task_and_agent_completion_in_one_batch_have_independent_signals() {
    let mut app = App::new(true);
    app.settings.language = Language::Russian;
    app.settings.notifications.tasks = true;
    app.settings.notifications.agents = true;
    app.attention.event(&Event::Visible(false));
    let session = app.current().unwrap();
    let mut items = vec![worker("a", "One", WorkerKind::Agent, None), worker("b", "Two", WorkerKind::Agent, None), worker("t", "Task", WorkerKind::Task, None)];
    app.chats.get_mut(&session).unwrap().workers = Workers::restore(items.clone());
    for w in &mut items {
        w.status = WorkerStatus::Completed;
    }
    let changes = Arc::new(vec![Change::Workers(Workers::restore(items))]);
    let batch = Batch { session, from: 0, through: 1, changes };
    app.desktop_events(&batch);
    app.desktop_events(&batch);
    let mut labels = Vec::new();
    while let Some(Request::Show(alert)) = app.next_notification() {
        labels.push(alert.body);
    }
    assert_eq!(labels, ["Фоновая задача завершена", "Подагенты завершили работу"]);
}

#[test]
fn notification_activation_dismisses_gallery_without_losing_draft() {
    let mut app = scene(1);
    let mut window = Window::default();
    let session = app.current().unwrap();
    let project = app.chats[&session].meta.project;
    app.chats.get_mut(&session).unwrap().editor.draft.text = "a local draft".into();
    app.open_gallery(gallery::entry(0), None);
    assert!(app.gallery.visible());
    app.refresh_docs = false;
    app.activate_notification(Destination { session, project, block: None }, &mut window);
    assert!(!app.gallery.visible());
    assert!(app.refresh_docs);
    assert_eq!(app.chats[&session].editor.draft.text, "a local draft");
}

#[test]
fn desktop_alert_uses_the_background_chat_and_follows_it_after_a_move() {
    let mut app = scene(1);
    app.settings.language = Language::English;
    app.settings.notifications.previews = true;
    let active = app.current().unwrap();
    let session = app.chats.iter().find(|(_, chat)| chat.meta.project == ProjectId(2)).map(|(id, _)| *id).unwrap();
    assert_ne!(session, active);
    app.projects.iter_mut().find(|p| p.id == ProjectId(2)).unwrap().name = "Aster".into();
    app.chats.get_mut(&session).unwrap().meta.title = "Review startup logs".into();
    app.delivery_failure(session, "failed".into());
    let Some(Request::Show(alert)) = app.next_notification() else { unreachable!() };
    assert_eq!(alert.title, "Review startup logs");
    assert_eq!(alert.body.lines().next(), Some("Aster · Work stopped"));
    assert_eq!(app.current(), Some(active));
    app.chats.get_mut(&session).unwrap().meta.project = ProjectId(1);
    app.activate_notification(alert.destination.unwrap(), &mut Window::default());
    assert_eq!(app.current(), Some(session));
}

#[test]
fn desktop_alert_preserves_legitimate_names_and_omits_virtual_groups_and_empty_separators() {
    let mut app = scene(1);
    app.settings.language = Language::English;
    app.settings.notifications.previews = true;
    app.attention.event(&Event::Visible(false));
    let session = app.current().unwrap();
    let meta = &mut app.chats.get_mut(&session).unwrap().meta;
    meta.title = "Syntra".into();
    meta.project = ProjectId(1);
    for (name, expected) in [("Syntra", "Syntra · Work stopped"), ("   ", "Work stopped"), ("1", "Work stopped")] {
        app.projects.iter_mut().find(|p| p.id == ProjectId(1)).unwrap().name = name.into();
        app.delivery_failure(session, name.into());
        let Some(Request::Show(alert)) = app.next_notification() else { unreachable!() };
        assert_eq!(alert.title, "Syntra");
        assert_eq!(alert.body.lines().next(), Some(expected));
    }
    let meta = &mut app.chats.get_mut(&session).unwrap().meta;
    meta.project = ProjectId(0);
    meta.title = session.0.to_string();
    app.delivery_failure(session, "projectless".into());
    let Some(Request::Show(alert)) = app.next_notification() else { unreachable!() };
    assert_eq!(alert.title, "Chat");
    assert_eq!(alert.body.lines().next(), Some("Work stopped"));
}

#[test]
fn completed_turn_uses_the_chat_title_and_one_localized_event_line() {
    for project in [Some("Aster"), None] {
        let mut app = App::new(false);
        app.attention.event(&Event::Visible(false));
        let id = app.current().unwrap();
        let meta = &mut app.chats.get_mut(&id).unwrap().meta;
        meta.title = "Review startup logs".into();
        if let Some(name) = project {
            meta.project = ProjectId(3);
            app.projects.push(super::project(3, name));
        }
        let mut state = SessionState::new(id, Resume::default());
        state.connecting(ConnectionId(1));
        for event in [AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown }, AgentEvent::TextFinished { key: "answer".into(), text: "private".into() }, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed }] {
            assert!(state.apply(SessionEvent { session: id, connection: ConnectionId(1), at_ms: 1000, scope: Scope::Foreground, event }));
        }
        app.desktop_events(&state.take_batch().unwrap());
        let Some(Request::Show(alert)) = app.next_notification() else { unreachable!() };
        assert_eq!(alert.title, "Review startup logs");
        assert_eq!(alert.body, if project.is_some() { "Aster · Work completed" } else { "Work completed" });
    }
}

#[test]
fn toast_click_waits_for_delete_or_clear_confirmation_and_does_not_change_its_target() {
    let mut app = scene(1);
    let active = app.current().unwrap();
    let chat = app.chats.get_mut(&active).unwrap();
    chat.status = SessionStatus::default();
    chat.workers = Default::default();
    assert!(app.can_clear(active));
    let dest = app.chats.values().find(|c| c.meta.id != active).map(|c| Destination { session: c.meta.id, project: c.meta.project, block: None }).unwrap();
    for panel in [Panel::Delete(active), Panel::Clear(active)] {
        app.show(panel.clone(), Rect::default());
        app.activate_notification(dest, &mut Window::default());
        app.resume_notification();
        assert_eq!(app.popup.as_ref().unwrap().kind, panel);
        assert_eq!(app.current(), Some(active));
        app.popup = None;
    }
    app.resume_notification();
    assert_eq!(app.current(), Some(dest.session));
    assert!(app.chats.contains_key(&active));
}
