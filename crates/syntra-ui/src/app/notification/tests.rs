#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;
use crate::app::tests::{scene, Window};
use syntra_gfx::testing::TestText;
use update_notice::{Op, State, Subject, Template};

fn samples(ru: bool) -> Vec<Card> {
    let l = Lang(ru);
    let say = |en: &'static str, text: &'static str| if ru { text } else { en };
    let until = Instant::now() + Duration::from_secs(60);
    let wsl = Target::wsl("guid", "Ubuntu-24.04", "dev");
    let provider = |n, provider: ProviderKind, target: Target, current: &str, latest: &str, state| {
        Template {
            subject: Subject::Provider(n),
            source: Source::Provider(provider, target.clone()),
            name: provider.update_name().into(),
            icon: Some(Icon::Provider(provider)),
            current: Some(current.into()),
            latest: Some(latest.into()),
            environment: Some(if target.is_local() { l.target(&target) } else { "WSL · Ubuntu-24.04".into() }),
            release: None,
            state,
        }
        .card(l)
    };
    let syntra = |state| {
        Template {
            subject: Subject::Syntra("0.8.0".into()),
            source: Source::Syntra,
            name: "Syntra".into(),
            icon: Some(Icon::Syntra),
            current: Some("0.7.0".into()),
            latest: Some("0.8.0".into()),
            environment: None,
            release: Some("https://github.com/brano-san/syntra/releases/tag/v0.8.0".into()),
            state,
        }
        .card(l)
    };
    let future = Template {
        subject: Subject::Provider(4),
        source: Source::Sample("future".into()),
        name: say("Distributed Development Environment Assistant", "Ассистент разработки для распределённых рабочих окружений").into(),
        icon: None,
        current: Some("1.2.3".into()),
        latest: Some("1.3.0".into()),
        environment: Some(l.target(&Target::Local)),
        release: None,
        state: State::Available { install: None, required: None },
    }
    .card(l);
    let mut reminder = Card::message(Source::Quota, Level::Info, say("Codex usage", "Лимиты Codex").into(), until);
    reminder.category = Category::Reminder;
    reminder.body = Some(say("Estimated reset time reached", "Расчётное время сброса прошло").into());
    reminder.actions.push(Button::new(say("Check usage", "Проверить лимит"), Action::Open(Panel::Quota), Tone::Primary));
    let mut operation = Card::message(Source::Workspace, Level::Info, say("Creating working copy", "Создание рабочей копии").into(), until);
    operation.category = Category::Operation;
    operation.progress = Some(Progress::Indeterminate);
    vec![
        provider(1, ProviderKind::Codex, Target::Local, "0.177.4", "0.180.0", State::Available { install: None, required: None }),
        syntra(State::Available { install: Some(Op::Run(syntra_core::update::Request::Install)), required: None }),
        provider(2, ProviderKind::Claude, wsl.clone(), "2.1.347", "2.1.350", State::Running { detail: say("Downloading", "Загрузка").into(), progress: Progress::Fraction(0.43), cancel: Some(Op::Cancel(3)) }),
        provider(3, ProviderKind::ZCode, Target::Local, "0.18.4", "0.18.6", State::Failed { detail: say("Check your connection.", "Проверьте подключение к сети.").into(), retry: Op::Retry }),
        provider(5, ProviderKind::Antigravity, wsl, "1.6.7", "1.6.8", State::Success),
        future,
        syntra(State::Ready { detail: say("Syntra will reopen your tabs.", "Syntra восстановит вкладки.").into(), restart: Op::Run(syntra_core::update::Request::Restart) }),
        syntra(State::Running { detail: say("Verifying signature…", "Проверка подписи…").into(), progress: Progress::Indeterminate, cancel: None }),
        Card::message(Source::System, Level::Success, say("Messages saved", "Сообщения сохранены").into(), until),
        Card::message(Source::System, Level::Warning, say("The chat has unsaved changes", "В чате есть несохранённые изменения").into(), until),
        Card::message(Source::Chat(SessionId(1)), Level::Error, say("Could not save the file", "Не удалось сохранить файл").into(), until),
        Card::message(Source::System, Level::Info, say("Export cancelled", "Экспорт отменён").into(), until),
        reminder,
        operation,
    ]
}

fn info(now: Instant) -> FrameInfo {
    FrameInfo { width: 1120., height: 960., scale: 1., now, focused: true, maximized: false }
}

#[test]
fn one_theme_token_reaches_every_notification_variant() {
    let mut app = scene(0);
    app.settings.reduce_motion = true;
    let mut gfx = Gfx::new(TestText, 1024);
    for ru in [false, true] {
        for sample in samples(ru) {
            app.notification_host.samples = vec![sample.clone()];
            for width in [420., 381.] {
                app.notification_host.theme.width = width;
                app.frame(&mut gfx, info(Instant::now()));
                let alert = app.surface.tree.nodes.iter().find(|n| n.role == Role::Alert && n.name == sample.title).unwrap();
                assert_eq!(alert.bounds.w, width);
            }
        }
    }
}

#[test]
fn identical_events_coalesce_while_distinct_installations_stack() {
    let mut app = scene(0);
    app.settings.reduce_motion = true;
    let mut gfx = Gfx::new(TestText, 1024);
    let mut events = samples(false);
    let mut another = events[0].clone();
    another.source = Source::Provider(ProviderKind::Codex, Target::wsl("id", "Ubuntu", "dev"));
    another.id = Id::Update(another.source.clone(), "0.180.0".into());
    let first = events.remove(0);
    app.notification_host.samples = vec![first.clone(), first, another];
    app.frame(&mut gfx, info(Instant::now()));
    let nodes = app.surface.tree.nodes.iter().filter(|n| n.role == Role::Alert).collect::<Vec<_>>();
    assert_eq!(nodes.len(), 2);
    assert_ne!(nodes[0].id, nodes[1].id);
    assert!(nodes[1].bounds.bottom() < nodes[0].bounds.y);
}

#[test]
fn pressing_an_action_freezes_the_stack_and_new_events_do_not_steal_typing_focus() {
    let mut app = scene(0);
    let mut gfx = Gfx::new(TestText, 1024);
    let mut cx = Window::default();
    app.settings.reduce_motion = true;
    let now = Instant::now();
    app.focus_field(Field::Composer(app.current().unwrap()));
    let focus = app.focused.clone();
    app.success("Saved");
    app.frame(&mut gfx, info(now));
    assert_eq!(app.focused, focus);
    let button = |a: &App| a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Close notification").unwrap().bounds;
    let rect = button(&app);
    let (x, y) = (rect.x + 4., rect.y + 4.);
    app.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    app.notification_host.samples = samples(false);
    app.frame(&mut gfx, info(now + Duration::from_millis(240)));
    assert_eq!(button(&app), rect);
    app.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(app.notification_host.toast.is_none());
    assert_eq!(app.focused, focus);
}

#[test]
fn application_overlays_use_only_the_shared_notification_renderer() {
    fn check(root: &std::path::Path) {
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !matches!(path.file_name().unwrap().to_str(), Some("notification" | "tests")) {
                    check(&path);
                }
                continue;
            }
            if path.extension().is_none_or(|s| s != "rs") || path.ends_with("tests.rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            let inline = if path.ends_with("app/composer.rs") || path.ends_with("app/shared_folder.rs") || path.ends_with("app/paint.rs") { 1 } else { 0 };
            assert_eq!(src.matches("Role::Alert").count(), inline, "unexpected notification surface in {}", path.display());
            for old in ["draw_update_notice(", "fn copy_notice<", "fn reset_notice<", "fn draw_toast", "fn draw_notification_card"] {
                assert!(!src.contains(old), "independent notification renderer in {}", path.display());
            }
            if path.ends_with("update_notice.rs") || path.ends_with("applications/updates.rs") || path.ends_with("quota/reminders.rs") {
                assert!(!src.contains("ui.gfx") && !src.contains(".surface.put("));
            }
        }
    }
    check(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app"));
}

#[cfg(windows)]
mod gallery;

#[test]
fn only_visible_actions_are_clickable_during_entry_and_exit() {
    let mut app = scene(0);
    app.settings.reduce_motion = false;
    let mut gfx = Gfx::new(TestText, 1024);
    let now = Instant::now();
    app.frame(&mut gfx, info(now));
    app.success("Saved");
    app.frame(&mut gfx, info(now));
    let area = app.notification_host.bounds().unwrap();
    let button = app.surface.tree.nodes.iter().find(|n| n.name == "Close notification").unwrap().bounds;
    let (x, y) = (button.x + 4., button.y + 4.);
    assert!(app.notice_hit(x, y).is_none());
    app.frame(&mut gfx, info(now + Duration::from_millis(180)));
    let settled = app.notification_host.bounds().unwrap();
    assert_eq!(area.y - settled.y, 8.);
    let y = y - 8.;
    assert!(app.notice_hit(x, y).is_some());
    app.notification_host.toast = None;
    app.frame(&mut gfx, info(now + Duration::from_millis(181)));
    assert!(app.notice_contains(x, y));
    assert!(app.notice_hit(x, y).is_none());
    app.frame(&mut gfx, info(now + Duration::from_millis(321)));
    assert!(!app.notice_contains(x, y));
}

#[test]
fn accessible_actions_stay_available_over_settings() {
    let mut app = scene(0);
    app.settings.reduce_motion = true;
    let mut gfx = Gfx::new(TestText, 1024);
    let mut cx = Window::default();
    app.show(Panel::Settings, Rect::default());
    app.warn("Warning");
    app.frame(&mut gfx, info(Instant::now()));
    let id = app.surface.tree.nodes.iter().find(|n| n.name == "Close notification").unwrap().id;
    app.event(Event::A11yFocus(id), &mut cx);
    assert!(matches!(app.focused, Some(Action::CloseNotification(_))));
    app.event(Event::A11yInvoke(id), &mut cx);
    assert!(app.notification_host.toast.is_none());
    assert!(app.popup.is_some());
}

#[test]
fn finishing_a_job_only_clears_its_own_progress() {
    let mut app = scene(0);
    app.operation(42, "Working");
    app.notification_host.finish_operation(41);
    assert_eq!(app.notification_host.transient()[0].progress, Some(Progress::Indeterminate));
    app.warn("Unrelated");
    app.notification_host.finish_operation(42);
    assert_eq!(app.notification_host.transient()[0].severity, Level::Warning);
}

#[test]
fn tab_and_enter_can_dismiss_a_notification_without_a_mouse() {
    let mut app = scene(0);
    app.settings.reduce_motion = true;
    let mut gfx = Gfx::new(TestText, 1024);
    let mut cx = Window::default();
    app.success("Saved");
    app.frame(&mut gfx, info(Instant::now()));
    for _ in 0..app.surface.actions.len() {
        app.event(Event::Key { key: Key::Tab, mods: Mods::NONE, pressed: true, repeat: false }, &mut cx);
        if matches!(app.focused, Some(Action::CloseNotification(_))) {
            break;
        }
    }
    assert!(matches!(app.focused, Some(Action::CloseNotification(_))));
    app.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed: true, repeat: false }, &mut cx);
    assert!(app.notification_host.toast.is_none());
}
