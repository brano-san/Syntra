use super::*;
use crate::app::notifications::{Destination, Request};

#[test]
fn task_and_agent_completion_in_one_batch_have_independent_signals() {
    let mut app = App::new(true);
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
fn notification_activation_temporarily_hides_dot_without_closing_its_connection() {
    let mut app = scene(1);
    let mut window = Window::default();
    let session = codex_extra::invoke(&mut app, "/dot");
    let project = app.chats[&session].meta.project;
    frame(&mut app, 1080.);
    let connection = app.dot.as_ref().unwrap().connection;
    app.take_effects();
    app.activate_notification(Destination { session, project, block: None }, &mut window);
    assert!(!app.dot_visible());
    assert!(app.take_effects().iter().all(|effect| !matches!(effect, Effect::DotInput { .. } | Effect::CloseDot { .. })));
    let other = app.chats.iter().find_map(|(&id, chat)| (chat.meta.project != app.chats[&session].meta.project).then_some(id)).unwrap();
    assert!(!app.open_dot(other, &mut window));
    assert!(app.toast.is_some());
    assert!(!app.dot_visible());
    codex_extra::invoke(&mut app, "/dot");
    assert!(app.dot_visible());
    assert_eq!(app.dot.as_ref().unwrap().connection, connection);
}
