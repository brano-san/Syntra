#![allow(clippy::unwrap_used)]
use super::*;

fn index(id: &str) -> usize {
    SHORTCUTS.iter().position(|s| s.id == id).unwrap()
}

fn open(ru: bool) -> App {
    let mut app = App::new(ru);
    app.settings.language = Language::System;
    app.show(Panel::Settings, Rect::default());
    app.setting(Setting::Page(Page::Shortcuts));
    app
}

fn record(app: &mut App, id: &str, key: Key, mods: Mods) {
    app.setting(Setting::Bind(index(id)));
    assert!(app.ignore_settings_text());
    assert!(app.settings_key(key, mods, false));
    assert!(!app.ignore_settings_text());
}

#[test]
fn palette_shows_current_bindings_for_attention_and_workspace_commands() {
    let mut app = open(false);
    app.settings.shortcuts.insert("attention".into(), "F9".into());
    app.show(Panel::Palette, Rect::default());
    for (label, shortcut) in [(L::NextAttention, "F9"), (L::New, "Ctrl+T"), (L::Sidebar, "Ctrl+B"), (L::SplitRight, "Ctrl+D")] {
        let row = app.popup.as_ref().unwrap().entries.iter().find(|row| row.name == app.lang().t(label)).unwrap();
        assert_eq!(row.value.as_deref(), Some(shortcut));
    }
}

#[test]
fn all_shortcuts_can_be_recorded_and_reset_individually() {
    let mut app = open(false);
    let mut ids = HashSet::new();
    let mut texts = HashSet::new();
    for (i, s) in SHORTCUTS.iter().enumerate() {
        assert!(ids.insert(s.id));
        assert!(texts.insert(s.default.text()));
        assert_eq!(Chord::parse(&s.default.text()), Some(s.default));
        record(&mut app, s.id, F(4), Mods::NONE);
        assert_eq!(app.shortcut_keys(F(4), Mods::NONE), Some((s.default.0, s.default.1)));
        assert_eq!(app.shortcut_keys(s.default.0, s.default.1), None);
        assert_eq!(app.shortcut_help()[i + 1].value.as_deref(), Some("F4"));
        app.setting(Setting::Reset(i));
        assert!(app.settings.shortcuts.is_empty());
        assert_eq!(app.shortcut_keys(s.default.0, s.default.1), Some((s.default.0, s.default.1)));
    }
}

#[test]
fn search_binds_by_stable_action_and_saves_the_result() {
    let mut app = open(true);
    let popup = app.popup.as_mut().unwrap();
    popup.editor.insert("Ctrl+W", true);
    app.refresh_choices();
    let entries = &app.popup.as_ref().unwrap().entries;
    let close = index("close");
    assert!(entries.iter().any(|e| e.name == "Закрыть вкладку" && e.action == A::Setting(Setting::Bind(close))));
    record(&mut app, "close", Char('J'), CTRL);
    assert!(matches!(app.take_effects().as_slice(),[Effect::SaveSettings(saved)] if saved.shortcuts["close"]=="Ctrl+J"));
    assert_eq!(app.shortcut_keys(Char('w'), CTRL), None);
    assert_eq!(app.shortcut_keys(Char('w'), CTRL_SHIFT), None);
    assert_eq!(app.shortcut_keys(Char('j'), CTRL), Some((Char('w'), CTRL)));
    app.refresh_choices();
    assert!(app.popup.as_ref().unwrap().entries.iter().any(|e| e.action == A::Setting(Setting::Bind(close)) && e.value.as_deref() == Some("Ctrl+J")));
}

#[test]
fn conflicts_do_not_steal_keys_and_cancel_never_changes_settings() {
    for ru in [true, false] {
        let mut app = open(ru);
        let target = index("close");
        app.setting(Setting::Bind(target));
        for (k, m, repeat) in [(Other, CTRL, false), (Char('n'), CTRL, true), (Char('t'), CTRL, false)] {
            assert!(app.settings_key(k, m, repeat));
            assert!(app.ignore_settings_text());
        }
        assert!(app.shortcut_items()[target].detail.contains(app.lang().t(L::New)));
        assert!(app.settings_key(Escape, Mods::NONE, false));
        assert!(!app.ignore_settings_text());
        assert!(app.settings.shortcuts.is_empty());
        assert!(app.take_effects().is_empty());
        record(&mut app, "new", Char('n'), CTRL);
        record(&mut app, "close", Char('t'), CTRL);
        app.setting(Setting::Reset(index("new")));
        assert!(app.shortcut_items()[index("new")].detail.contains(app.lang().t(L::CloseTab)));
        assert_eq!(app.shortcut_keys(Char('t'), CTRL), Some((Char('w'), CTRL)));
        app.setting(Setting::Defaults);
        assert!(app.settings.shortcuts.is_empty());
    }
}

#[test]
fn capture_and_menu_consume_text_only_in_settings() {
    let mut app = open(false);
    app.setting(Setting::Bind(index("new")));
    for (k, m) in [(Char('u'), Mods::NONE), (Char('i'), Mods::SHIFT), (Char('a'), ALT), (Char('v'), PANE), (Char('c'), CTRL), (Enter, CTRL), (F(1), Mods::NONE), (F(6), Mods::NONE), (F(10), Mods::SHIFT), (Delete, CTRL)] {
        assert!(app.settings_key(k, m, false));
        assert!(app.ignore_settings_text());
        assert!(app.settings.shortcuts.is_empty());
    }
    app.setting(Setting::Menu(Select::Category));
    assert!(app.ignore_settings_text());
    app.settings_key(Escape, Mods::NONE, false);
    assert!(!app.ignore_settings_text());
    app.setting(Setting::Bind(index("new")));
    app.show(Panel::Palette, Rect::default());
    assert!(!app.ignore_settings_text());
    app.popup = None;
    assert!(!app.ignore_settings_text());
}

#[test]
fn unsafe_or_stale_settings_never_override_text_or_approval_keys() {
    let mut app = open(false);
    for value in ["W", "Ctrl+V", "Ctrl+Alt+J", "Ctrl+Shift+Z", "Ctrl+Enter", "Alt+D", "F1", "F6", "Ctrl+W", "Ctrl+Ctrl+T", "F99"] {
        app.settings.shortcuts.insert("new".into(), value.into());
        assert_eq!(bindings(&app.settings)[index("new")], Chord(Char('t'), CTRL));
    }
    for (k, m) in [(Char('j'), Mods::NONE), (Char('d'), ALT), (Char('z'), CTRL_SHIFT), (Enter, CTRL), (Escape, Mods::NONE), (Backspace, CTRL)] {
        assert_eq!(app.shortcut_keys(k, m), Some((k, m)));
    }
    assert_eq!(app.shortcut_keys(Char('t'), PANE), None);
    record(&mut app, "split_right_alt", Char('n'), CTRL);
    assert_eq!(app.shortcut_keys(Char('|'), CTRL), None);
    assert_eq!(app.shortcut_keys(Char('n'), CTRL), Some((Char('\\'), CTRL)));
}

#[test]
fn narrow_and_wide_shortcut_rows_have_distinct_hits_and_accessible_feedback() {
    use syntra_gfx::testing::TestText;
    for (width, scale, ru) in [(380., 1.5, true), (1280., 1., false)] {
        let mut app = open(ru);
        app.settings.text_scale = scale;
        let mut gfx = Gfx::new(TestText, 1024);
        let id = index("move_right");
        app.setting(Setting::Bind(id));
        app.settings_key(Char('t'), CTRL, false);
        app.frame(&mut gfx, FrameInfo { width, height: 720., scale: 1., now: Instant::now(), maximized: false, focused: true });
        for action in [Setting::Bind(id), Setting::Reset(id)] {
            let a = A::Setting(action);
            let (node, _, _) = app.surface.actions.iter().find(|(_, cmd, _)| *cmd == a).unwrap();
            let node = app.surface.tree.nodes.iter().find(|n| n.id == *node).unwrap();
            let r = node.bounds;
            assert!(r.x >= 0. && r.right() <= width && r.y >= 0. && r.bottom() <= 720.);
            assert_eq!(app.surface.at(r.x + r.w * 0.5, r.y + r.h * 0.5).unwrap().0, a);
            if action == Setting::Bind(id) {
                assert!(node.help.as_ref().unwrap().contains(app.lang().t(L::New)));
                assert_eq!(node.value.as_deref(), Some("Ctrl+Shift+→"));
            }
        }
    }
}
