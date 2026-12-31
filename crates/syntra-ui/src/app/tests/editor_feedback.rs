use super::*;

#[cfg(windows)]
#[test]
fn text_pattern_scrolls_without_changing_the_selection() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let chat = a.current().unwrap();
    a.event(Event::Text("Я🙂Z\n".repeat(80)), &mut cx);
    frame(&mut a, 1280.);
    let id = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Field(Field::Composer(chat))).unwrap().0;
    a.event(Event::A11ySelect { id, start: 2, end: 6 }, &mut cx);
    frame(&mut a, 1280.);
    let visible = |a: &App| a.surface.tree.nodes.iter().find(|node| node.id == id).unwrap().text_carets[0].0;
    assert_eq!(visible(&a), 0);
    a.event(Event::A11yScrollText { id, at: 400, top: true }, &mut cx);
    frame(&mut a, 1280.);
    assert!(visible(&a) > 0);
    assert_eq!(a.chats[&chat].editor.selection(), 2..6);
}

#[test]
fn expand_escape_and_editor_shortcuts_do_not_touch_another_pane_or_transcript() {
    let mut a = scene(2);
    a.settings.reduce_motion = true;
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let text = "первое второе третье\n".repeat(90);
    a.event(Event::Text(text.clone()), &mut cx);
    let action = Action::ExpandComposer(id);
    let field = Action::Field(Field::Composer(id));
    a.chats.get_mut(&id).unwrap().current_mut().unwrap().view.reveal(BlockId(0));
    frame(&mut a, 1440.);
    let normal = button(&a, &field);
    let r = button(&a, &action);
    a.run(action.clone(), r, &mut cx);
    frame(&mut a, 1440.);
    let expanded = button(&a, &field);
    assert!(expanded.h > normal.h * 2.);
    assert!(a.chats.iter().all(|(other, c)| *other == id || !c.editor.expanded));
    key(&mut a, &mut cx, Key::Home, Mods::CTRL);
    assert_eq!(a.chats[&id].editor.draft.cursor, 0);
    key(&mut a, &mut cx, Key::Right, Mods::CTRL_SHIFT);
    assert_eq!(a.chats[&id].editor.selection(), 0.."первое".len());
    key(&mut a, &mut cx, Key::End, Mods::CTRL);
    assert_eq!(a.chats[&id].editor.draft.cursor, text.len());
    assert!(!a.chats[&id].current().unwrap().view.following());
    assert_eq!(a.current(), Some(id));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1440.);
    assert!(!a.chats[&id].editor.expanded);
    assert_eq!(button(&a, &field), normal);
    key(&mut a, &mut cx, Key::Char('z'), Mods::CTRL);
    frame(&mut a, 1440.);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    assert!(!a.surface.actions.iter().any(|(_, act, _)| act == &action));
}

#[test]
fn submission_closes_expanded_editor_only_when_accepted() {
    for queue in [true, false] {
        for stored in [true, false] {
            let mut a = scene(1);
            let id = a.current().unwrap();
            let mut cx = Window::default();
            if !queue {
                a.chats.get_mut(&id).unwrap().status.turn = None;
            }
            let draft = "long line\n".repeat(50);
            a.event(Event::Text(draft.clone()), &mut cx);
            a.run(Action::ExpandComposer(id), Rect::default(), &mut cx);
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            let message = a
                .take_effects()
                .iter()
                .find_map(|e| match e {
                    Effect::Submit(s) if !queue => Some(s.message.clone()),
                    Effect::Enqueue { item, .. } if queue => Some(item.message.clone()),
                    _ => None,
                })
                .unwrap();
            a.update(Update::SubmissionResult { session: id, message, stored });
            a.drain();
            assert_eq!(a.chats[&id].editor.expanded, !stored);
            assert_eq!(a.chats[&id].editor.draft.text, if stored { "" } else { draft.as_str() });
        }
    }
}

#[test]
fn choosing_projectless_never_inherits_a_directory_or_full_access() {
    let mut a = App::new(false);
    let id = a.current().unwrap();
    a.projects.push(project(1, "Project"));
    a.choose(id, Choice::Workspace(ProjectId(1), WorkspaceId(1)));
    a.chats.get_mut(&id).unwrap().meta.settings.permissions = PermissionMode::Full;
    a.choose(id, Choice::Projectless);
    let workspace = a.chats[&id].pending_workspace.unwrap();
    let root = Some(TargetPath { target: Target::Local, path: format!("/data/chats/{}", workspace.0).into() });
    assert_eq!(a.folder_status(id), Some(L::OpeningFolder));
    a.update(Update::ChatRoot { session: id, workspace, root: root.clone() });
    a.drain();
    let c = &a.chats[&id];
    assert!(c.meta.projectless());
    assert_eq!(c.meta.settings.permissions, PermissionMode::Ask);
    assert_eq!(a.projects.len(), 1);
    assert_eq!(a.folder_status(id), None);
    a.choose(id, Choice::Workspace(ProjectId(1), WorkspaceId(1)));
    a.update(Update::ChatRoot { session: id, workspace, root });
    a.drain();
    assert_eq!(a.chats[&id].meta.project, ProjectId(1));
}

#[test]
fn project_menu_tracks_footer_after_resize() {
    let mut a = App::new(false);
    let id = a.current().unwrap();
    let menu = Panel::Select(id, Selector::Project);
    frame(&mut a, 1500.);
    a.show(menu.clone(), Rect::new(900., 440., 120., 22.));
    for w in [1500., 910., 1220.] {
        frame(&mut a, w);
        assert_eq!(a.popup.as_ref().unwrap().anchor, button(&a, &Action::Open(menu.clone())));
    }
}

#[test]
fn normal_bounds_survive_maximize_tray_shutdown_dpi_and_display_removal() {
    let mut a = scene(0);
    let bounds = Placement { x: -1450, y: 170, width: 1200, height: 810, maximized: true, monitor: [-1920, 0], dpi: 144 };
    let mut cx = Window { placement: Some(bounds), ..Window::default() };
    a.event(Event::Visible(false), &mut cx);
    let saved = a.settings.window.unwrap();
    assert!(saved.maximized);
    assert_eq!((saved.x, saved.width), (-1450, 1200));
    cx.placement = Some(Placement { width: 0, height: 0, maximized: false, ..bounds });
    a.event(Event::SessionEnding, &mut cx);
    let persisted = a.take_effects().into_iter().find_map(|e| if let Effect::SaveSettings(s) = e { Some(s) } else { None }).unwrap();
    let settings: Settings = serde_json::from_slice(&serde_json::to_vec(&persisted).unwrap()).unwrap();
    assert_eq!(settings.window, Some(saved));
    let normal = Placement { maximized: false, ..bounds };
    let restored = normal.fit([0, 0], [0, 32, 1024, 740], 96, (640., 480.)).unwrap();
    assert_eq!((restored.width, restored.height), (800, 540));
    assert!(!restored.maximized);
    assert_eq!(restored.x, 224);
    assert!(restored.y >= 32 && restored.y + restored.height as i32 <= 740);
    assert!(Placement { width: 0, ..bounds }.fit([0, 0], [0, 32, 1024, 740], 96, (640., 480.)).is_none());
}

#[test]
fn regional_blur_previews_three_surfaces_and_preserves_legacy_settings() {
    use preferences::{RangeKind, BlurSurface, Setting};
    let mut a = scene(0);
    let mut gfx = Gfx::new(TestText, 1024);
    gfx.supports_blur = true;
    gfx.supports_regional_blur = true;
    a.settings.appearance = serde_json::from_str(r#"{"transparent":true,"blur":true}"#).unwrap();
    a.settings.sidebar_open = true;
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Appearance);
    let info = info(1450., 960.);
    a.frame(&mut gfx, info);
    assert!(gfx.request_blur && gfx.blur_regions.is_empty());
    for (surface, level) in [(BlurSurface::Window, 20.), (BlurSurface::Sidebar, 60.), (BlurSurface::Chat, 80.)] {
        let k = RangeKind::Blur(surface);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|e| e.action == Action::Setting(Setting::Slider(k))));
        a.adjust_slider(k, Rect::new(0., 0., 100., 32.), level);
        a.frame(&mut gfx, info);
        assert!(!gfx.request_blur && gfx.blur_regions.iter().any(|(_, v)| f32::from(*v) == level));
    }
    let saved: Settings = serde_json::from_slice(&serde_json::to_vec(&a.settings).unwrap()).unwrap();
    assert_eq!(saved.appearance.blur_strengths, Some([20, 60, 80]));
    a.setting(Setting::Step(RangeKind::Blur(BlurSurface::Sidebar), -60));
    a.frame(&mut gfx, info);
    assert_eq!(a.settings.appearance.blur_strengths, Some([20, 0, 80]));
    assert!(gfx.blur_regions.iter().all(|(_, v)| *v == 20 || *v == 80));
    gfx.supports_transparency = false;
    a.frame(&mut gfx, info);
    assert!(gfx.blur_regions.is_empty());
    gfx.supports_transparency = true;
    a.frame(&mut gfx, info);
    assert!(!gfx.blur_regions.is_empty());
    a.setting(Setting::ResetBlur);
    a.frame(&mut gfx, info);
    assert!(gfx.blur_regions.is_empty() && !gfx.request_blur);
}

#[test]
fn blur_is_opt_in_and_only_requested_with_transparent_native_support() {
    let mut a = scene(0);
    let mut gfx = Gfx::new(TestText, 1024);
    a.settings.appearance.transparent = true;
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Appearance);
    a.frame(&mut gfx, info(1140., 960.));
    assert!(!gfx.request_blur);
    a.setting(preferences::Setting::Blur);
    assert!(!a.settings.appearance.blur);
    gfx.supports_blur = true;
    a.frame(&mut gfx, info(1140., 960.));
    a.setting(preferences::Setting::Blur);
    a.frame(&mut gfx, info(1140., 960.));
    assert!(gfx.request_blur);
    gfx.supports_transparency = false;
    a.frame(&mut gfx, info(1140., 960.));
    assert!(!gfx.request_blur);
    assert!(a.settings.appearance.blur);
    gfx.supports_transparency = true;
    a.settings.appearance.transparent = false;
    a.frame(&mut gfx, info(1140., 960.));
    assert!(!gfx.request_blur);
}

#[test]
fn toolbar_is_separate_for_wrap_newline_and_paste_then_collapses() {
    for scale in [1., 1.25, 1.5] {
        let mut a = scene(1);
        a.settings.reduce_motion = true;
        let id = a.current().unwrap();
        let mut cx = Window::default();
        let mut g = Gfx::new(TestText, 1024);
        a.frame(&mut g, FrameInfo { scale, ..info(990. * scale, 264. * scale) });
        let short = button(&a, &Action::Field(Field::Composer(id))).h;
        a.event(Event::Text("a".into()), &mut cx);
        a.frame(&mut g, FrameInfo { scale, ..info(990. * scale, 264. * scale) });
        assert_eq!(button(&a, &Action::Field(Field::Composer(id))).h, short);
        for (text, width) in [("абв\n".to_owned(), 1260.), ("long word ".repeat(20), 860.), ("слово\n".repeat(90), 1050.)] {
            a.event(Event::Text(text), &mut cx);
            a.frame(&mut g, FrameInfo { scale, ..info(width * scale, 840. * scale) });
            let outer = button(&a, &Action::Field(Field::Composer(id)));
            let edit = a.chats[&id].editor.viewport;
            assert_eq!(edit.x, outer.x + 12. * scale);
            assert_eq!(edit.y, outer.y + 10. * scale);
            assert!((edit.bottom() - outer.bottom() + 48. * scale).abs() < 0.01);
            key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
            key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
            a.frame(&mut g, FrameInfo { scale, ..info(width * scale, 840. * scale) });
            assert!(button(&a, &Action::Field(Field::Composer(id))).h < outer.h);
        }
    }
}
