use super::*;
use preferences::{Page, RangeKind, Select};
use syntra_core::git::{GitFile, GitStats};
use syntra_gfx::render::kind;

#[test]
fn remap_and_reset_new_chat_from_keyboard() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let old = a.active();
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::Page(Page::Shortcuts));
    frame(&mut a, 1100.);
    let command = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Setting(Setting::Bind(0))).unwrap().0;
    a.event(Event::A11yInvoke(command), &mut cx);
    key(&mut a, &mut cx, Key::Char('n'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    assert_eq!(a.active(), old);
    key(&mut a, &mut cx, Key::Char('n'), Mods::CTRL);
    assert_ne!(a.active(), old);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::SaveSettings(s) if s.shortcuts.get("new").is_some_and(|s|s=="Ctrl+N"))));
    a.setting(Setting::Reset(0));
    let current = a.active();
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    assert_ne!(a.active(), current);
}

#[test]
fn opacity_drag_previews_and_saves_once_even_if_capture_is_lost() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    gfx.supports_transparency = true;
    a.show(Panel::Settings, Rect::default());
    a.setting(Setting::Page(Page::Appearance));
    a.frame(&mut gfx, info(1366., 960.));
    a.setting(Setting::Transparent);
    a.frame(&mut gfx, info(1366., 960.));
    a.take_effects();
    let r = button(&a, &Action::Setting(Setting::Slider(RangeKind::Sidebar)));
    let y = r.y + r.h / 2.;
    a.event(Event::MouseDown { x: r.x + 1., y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    assert_eq!(a.settings.appearance.sidebar, 65);
    a.event(Event::MouseMove { x: r.right() + 45., y, mods: Mods::NONE }, &mut cx);
    assert_eq!(a.settings.appearance.sidebar, 100);
    assert!(a.take_effects().is_empty());
    a.event(Event::CaptureLost, &mut cx);
    assert!(matches!(a.take_effects().as_slice(),[Effect::SaveSettings(s)] if s.appearance.sidebar==100&&s.appearance.transparent));
    assert!(!cx.captured);
    a.setting(Setting::Menu(Select::Theme));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.theme, ThemeChoice::Light);
    a.event(Event::Text("chat font".into()), &mut cx);
    a.frame(&mut gfx, info(1366., 960.));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::Menu(Select::Font))));
}

#[test]
fn shimmer_changes_glyphs_only_and_sleeps_when_hidden_or_reduced() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    a.settings.working = false;
    a.quota = QuotaCache::default();
    let start = Instant::now();
    let draw = |a: &mut App, g: &mut Gfx<TestText>, ms| a.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1366., 768.) });
    let id = a.current().unwrap();
    draw(&mut a, &mut gfx, 0);
    assert!(a.navigation.waves.contains_key(&id));
    let area = button(&a, &Action::Reveal(id, None));
    let title = |g: &Gfx<TestText>| g.dl.instances.iter().filter(|i| area.contains(i.rect[0], i.rect[1])).map(|i| (i.kind, i.rect, i.uv, i.color)).collect::<Vec<_>>();
    let first = title(&gfx);
    let mut colors = false;
    for ms in [250, 500, 750, 1000, 1250, 1500, 1750, 2000] {
        assert!(draw(&mut a, &mut gfx, ms).next.is_some());
        let next = title(&gfx);
        assert_eq!(first.len(), next.len());
        for (old, new) in first.iter().zip(next) {
            assert_eq!((old.0, old.1, old.2), (new.0, new.1, new.2));
            if old.3 != new.3 {
                assert!(matches!(old.0, kind::GLYPH | kind::LCD_GLYPH));
                colors = true
            }
        }
    }
    assert!(colors);
    a.event(Event::ReducedMotion(true), &mut cx);
    assert!(draw(&mut a, &mut gfx, 2200).next.is_none());
    assert!(a.navigation.waves.is_empty());
    a.event(Event::ReducedMotion(false), &mut cx);
    a.event(Event::Visible(false), &mut cx);
    assert!(draw(&mut a, &mut gfx, 2300).next.is_none());
    assert!(a.navigation.waves.is_empty());
    a.event(Event::Visible(true), &mut cx);
    a.settings.sidebar_open = false;
    assert!(draw(&mut a, &mut gfx, 2400).next.is_none());
    a.settings.sidebar_open = true;
    a.run(Action::Expand(a.chats[&id].meta.project), Rect::default(), &mut cx);
    assert!(draw(&mut a, &mut gfx, 2500).next.is_none());
    assert!(a.navigation.waves.is_empty());
}

#[test]
fn notify_only_for_a_confirmed_completion_of_the_same_run() {
    let task = worker("bench", "cargo bench", WorkerKind::Task, None);
    let before = Workers::restore(vec![task.clone()]);
    let mut done = task;
    done.status = WorkerStatus::Completed;
    let after = Workers::restore(vec![done.clone()]);
    let prefs = Notifications { tasks: true, ..Default::default() };
    assert!(!attention::worker_completed(&before, &after, Notifications::default()));
    assert!(attention::worker_completed(&before, &after, prefs));
    assert!(!attention::worker_completed(&after, &after, prefs));
    done.run += 1;
    assert!(!attention::worker_completed(&before, &Workers::restore(vec![done]), prefs));
}

#[test]
fn background_work_keeps_a_chat_active_and_approval_takes_priority() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working, vec![id]);
    assert!(a.navigation.waves.contains_key(&id));
    a.chats.get_mut(&id).unwrap().workers = Workers::default();
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    assert!(a.navigation.working.is_empty());

    let mut a = scene(3);
    a.settings.sidebar_open = true;
    frame(&mut a, 1680.);
    let waiting = a.navigation.working[0];
    assert_eq!(a.chats[&waiting].work_activity(), Activity::NeedsAnswer);
    assert!(!a.navigation.waves.contains_key(&waiting));
}

#[test]
fn git_updates_do_not_move_on_hover_and_unsubscribe_with_the_sidebar() {
    let mut a = scene(0);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    let root = a.projects[0].workspaces[0].root.clone();
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::WatchGit{roots,..} if roots.contains(&root))));
    let file = GitFile { path: "src/lib.rs".into(), status: "M".into(), additions: 21, deletions: 6, binary: false };
    let stats = GitStats { worktree: root.path.to_string(), changed: 1, additions: 21, deletions: 6, files: vec![file], ..Default::default() };
    a.update(Update::Git { root: root.clone(), stats: Some(Arc::new(stats)) });
    frame(&mut a, 1280.);
    let action = Action::Open(Panel::Changes(root.clone()));
    let before = button(&a, &action);
    a.event(Event::MouseMove { x: before.right() - 2., y: before.y + 8., mods: Mods::NONE }, &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(button(&a, &action), before);
    assert!(a.take_effects().is_empty());
    a.run(action, before, &mut cx);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|item| item.name == "src/lib.rs" && item.value.as_deref() == Some("+21   −6")));
    a.run(Action::InspectChange(root.clone(), "src/lib.rs".into()), Rect::default(), &mut cx);
    assert!(matches!(a.take_effects().as_slice(),[Effect::ResolveLink{target,base,link,..}] if target==&root.target&&base==root.path.as_ref()&&link=="src/lib.rs"));
    a.settings.sidebar_open = false;
    frame(&mut a, 1280.);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::WatchGit{roots,..} if roots.is_empty())));
    assert!(a.navigation.stats.is_empty());
}
