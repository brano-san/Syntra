#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra::shell::NotificationResponse;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_ui::app::notifications::{Access, Request};

#[test]
fn live_notifications_route_to_each_chat_without_sending_or_changing_another_draft() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    let (tx, alerts) = crossbeam_channel::bounded(16);
    let (clicks, rx) = crossbeam_channel::bounded(16);
    s.shell.connect_notifications(tx, rx);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Claude");
    let mut routes = vec![];
    for (prompt, label, title) in [("text Ready", "Finished", "Work completed"), ("approve", "Needs approval", "Permission required"), ("question", "Needs an answer", "Answer required"), ("fail", "Failed", "Work stopped")] {
        s.text(prompt);
        s.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed: true, repeat: false });
        s.event(Event::Focus(false));
        s.event(Event::Visible(false));
        s.wait("background event", |t| has(t, Role::TreeItem, &format!("{prompt} · {label}")));
        let Request::Show(alert) = alerts.try_recv().unwrap() else { panic!("missing alert") };
        assert_eq!(alert.title, prompt);
        assert_eq!(alert.body, format!("Orchard · {title}"));
        assert!(alerts.is_empty());
        routes.push(alert.destination.unwrap());
        s.event(Event::Visible(true));
        s.ctrl('t');
        s.event(Event::Focus(true));
        s.settle();
    }
    s.text("Keep this draft");
    for (dest, expected) in routes.into_iter().zip(["Ready", "Allow once", "question", "request failed"]) {
        clicks.send(NotificationResponse::Activate(Some(dest))).unwrap();
        s.event(Event::Wake);
        s.wait_text(expected);
        s.settle();
        assert!(alerts.is_empty());
    }
    s.key(Key::Char('k'), Mods { shift: true, ..Mods::CTRL });
    s.click(Role::MenuItem, "Notifications");
    s.shot("notifications-mute");
    s.click(Role::MenuItem, "Mute for 1 hour");
    s.click(Role::Tab, "New chat");
    assert!(shows(&s.in_pane(0, Role::Edit, ""), "Keep this draft"));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Notifications");
    assert!(matches!(alerts.try_recv(), Ok(Request::Probe)));
    clicks.send(NotificationResponse::Access(Access::Available)).unwrap();
    s.event(Event::Wake);
    s.settle();
    s.shot("notifications-en");
    s.click(Role::MenuItem, "Send test notification");
    assert!(matches!(alerts.try_recv(), Ok(Request::Show(alert)) if alert.destination.is_none()));
    s.key(Key::Escape, Mods::NONE);
    let mut s = s.restart(true, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("settings", |t| has(t, Role::Button, "Настройки"));
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Уведомления");
    s.shot("notifications-ru");
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
