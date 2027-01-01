use super::*;

fn resolve(a: &mut App, request: u64, target: Target, link: &str) {
    a.route(Effect::ResolveLink { request, target, base: "/workspace".into(), link: link.into() });
}

fn copy_row(a: &App) -> Rect {
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.entries[p.selected].action, Action::CopyLink);
    a.surface.hits.iter().find(|h| a.surface.actions[h.action].1 == Action::CopyLink).unwrap().area
}

#[test]
fn delayed_check_keeps_the_first_frame_interactive_and_the_copy_row_stationary() {
    let mut a = scene(0);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    a.take_effects();
    let raw = "file:///C:/outside/img.png#L3";
    for pointer in [Some((1260., 700.)), Some((20., 20.)), None] {
        a.pointer = pointer;
        resolve(&mut a, 11, Target::Local, raw);
        frame(&mut a, 1280.);
        let first = copy_row(&a);
        assert!(matches!(a.take_effects().as_slice(), [Effect::ResolveLink { request: 11, .. }]));
        a.event(Event::Wheel { x: first.x + 5., y: first.y + 5., dx: 0., dy: -1., precise: false, mods: Mods::NONE }, &mut cx);
        let mut g = Gfx::new(TestText, 1024);
        a.frame(&mut g, FrameInfo { now: Instant::now() + Duration::from_secs(5), ..info(1280., 720.) });
        assert_eq!(first, copy_row(&a));
        a.update(Update::Link { request: 11, link: ResolvedLink::File { path: "C:/outside/img.png".into(), line: Some(3), column: None, directory: false, outside: true } });
        frame(&mut a, 1280.);
        assert_eq!(first, copy_row(&a));
        assert!(a.take_effects().is_empty());
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(cx.copied, raw);
        assert!(a.popup.is_none());
        cx.copied.clear();
    }
}

#[test]
fn late_answers_cannot_retarget_a_different_link_or_reopen_a_dismissed_menu() {
    let mut a = scene(0);
    let mut cx = Window::default();
    frame(&mut a, 1280.);
    a.take_effects();
    resolve(&mut a, 21, Target::Local, r"\\offline\share\readme.md");
    frame(&mut a, 1280.);
    copy_row(&a);
    let wsl = Target::wsl("guid", "Debian", "dev");
    let raw = "/home/dev/src.rs:4:2";
    resolve(&mut a, 22, wsl.clone(), raw);
    a.update(Update::Link { request: 21, link: ResolvedLink::Blocked { reason: "stale failure".into() } });
    frame(&mut a, 1280.);
    copy_row(&a);
    assert!(matches!(a.take_effects().as_slice(), [Effect::ResolveLink{request:21,..},Effect::ResolveLink{request:22,target,..}] if target==&wsl));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.copied, raw);
    a.update(Update::Link { request: 22, link: ResolvedLink::Missing { path: raw.into() } });
    frame(&mut a, 1280.);
    assert!(a.popup.is_none());
    let url = "https://example.invalid/page?q=1#title";
    resolve(&mut a, 23, wsl, url);
    frame(&mut a, 1280.);
    assert!(a.take_effects().is_empty());
    a.run(Action::Visit, Rect::default(), &mut cx);
    assert_eq!(a.take_effects(), vec![Effect::OpenUrl { url: url.into() }]);
}

#[test]
fn failed_validation_leaves_only_copy_enabled() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let raw = r"\\offline\share\file.txt";
    resolve(&mut a, 31, Target::Local, raw);
    a.update(Update::Link { request: 31, link: ResolvedLink::Blocked { reason: "unavailable".into() } });
    frame(&mut a, 1280.);
    copy_row(&a);
    assert!(a.popup.as_ref().unwrap().entries.iter().all(|i| matches!(i.action, Action::Disabled | Action::CopyLink)));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.copied, raw);
}

#[test]
fn copying_an_unresolved_viewer_href_preserves_the_original_encoding_fragment_and_base() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let preview = Panel::Preview(71, TargetPath { target: Target::Local, path: "D:/Projects/Syntra/readme.md".into() }, None);
    a.show(preview.clone(), Rect::default());
    a.popup.as_mut().unwrap().viewer.as_mut().unwrap().loaded(71, FilePreview::Text { text: "# Intro".into(), truncated: false });
    let href = "./chapter%20one.md#L5";
    a.follow_viewer_link(71, href.into(), None);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::ResolveLink{link,..} if link=="D:/Projects/Syntra/./chapter one.md:5")));
    a.run(Action::CopyLink, Rect::default(), &mut cx);
    assert_eq!(cx.copied, href);
    assert_eq!(a.popup.as_ref().unwrap().kind, preview);
}

#[test]
fn hiding_a_viewer_link_menu_restores_the_original_preview_and_discards_late_results() {
    for cancel in [Event::Focus(false), Event::Visible(false), Event::MouseDown { x: 5., y: 5., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let preview = Panel::Preview(71, TargetPath { target: Target::Local, path: "D:/Projects/Syntra/readme.md".into() }, None);
        a.show(preview.clone(), Rect::default());
        let field = a.popup.as_ref().unwrap().field;
        a.popup.as_mut().unwrap().viewer.as_mut().unwrap().resolving = Some(54);
        a.begin_link(54, Target::Local, "D:/Projects/Syntra".into(), "src/lib.rs".into(), Some("src/lib.rs".into()));
        frame(&mut a, 1280.);
        a.event(cancel, &mut cx);
        a.update(Update::Link { request: 54, link: ResolvedLink::File { path: "D:/Projects/Syntra/src/lib.rs".into(), line: None, column: None, directory: false, outside: false } });
        a.drain();
        let p = a.popup.as_ref().unwrap();
        assert_eq!(p.kind, preview);
        assert_eq!(p.field, field);
        assert_eq!(p.viewer.as_ref().unwrap().resolving, None);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::OpenResource { .. })));
    }
}

#[test]
fn resolved_actions_use_only_the_latest_checked_target_and_coordinates() {
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let mut cx = Window::default();
    for action in [OpenAction::Open, OpenAction::Reveal, OpenAction::Save, OpenAction::CopyImage, OpenAction::Preview(0)] {
        let path = if action == OpenAction::CopyImage { "/work/image.png" } else { "/work/lib.rs" };
        let mut a = scene(0);
        resolve(&mut a, 34, Target::Local, "old.txt");
        resolve(&mut a, 35, target.clone(), path);
        a.take_effects();
        for (request, source) in [(35, path), (34, "/stale/old.txt")] {
            a.update(Update::Link { request, link: ResolvedLink::File { path: source.into(), line: Some(12), column: Some(3), directory: false, outside: false } });
        }
        apply_all(&mut a);
        assert!(a.take_effects().is_empty());
        a.run(Action::Resource(action), Rect::default(), &mut cx);
        let effects = a.take_effects();
        if action == OpenAction::Preview(0) {
            assert!(matches!(effects.as_slice(), [Effect::OpenResource { target: t, path: p, action: OpenAction::Preview(_), .. }] if t == &target && p == path));
            assert!(matches!(&a.popup.as_ref().unwrap().kind, Panel::Preview(_, source, Some(12)) if source.target == target && source.path.as_ref() == path));
        } else {
            assert_eq!(effects, vec![Effect::OpenResource { target: target.clone(), path: path.into(), line: Some(12), action }]);
        }
    }
}

#[cfg(windows)]
#[test]
fn wsl_chat_routes_drive_links_outside_the_project_without_redirecting_linux_paths() {
    let mut a = scene(0);
    let wsl = Target::wsl("guid", "Ubuntu", "dev");
    for (raw, local) in [
        (r"D:\Работа\guide 1.md:31:5", true),
        ("file:///C:/Work/notes%20file.md#L4", true),
        ("/D:/Docs/a.txt", true),
        ("/mnt/d/path with spaces", false),
        ("/home/dev/a", false),
        (r"\\wsl.localhost\Ubuntu\home\dev\src.rs", false),
        ("file://wsl.localhost/Ubuntu/tmp/a%20b", false),
    ] {
        a.take_effects();
        resolve(&mut a, 34, wsl.clone(), raw);
        let effects = a.take_effects();
        assert!(matches!(effects.as_slice(), [Effect::ResolveLink {target,base,..}] if target.is_local()==local && base.is_empty()==local), "{raw}");
        assert!(matches!(a.popup.as_ref().map(|p|&p.kind),Some(Panel::Link(target,_)) if target.is_local()==local));
    }
}

#[cfg(windows)]
#[test]
fn drive_link_decodes_markdown_escapes_once_with_line_and_column() {
    let mut a = scene(0);
    a.take_effects();
    let markdown = crate::markdown::Markdown::parse("[guide](D:/Работа/a%20b%2520.md:31:5)");
    let url = markdown.parts[0].rich.runs[0].style.link.as_deref().unwrap();
    let target = Target::wsl("guid", "Ubuntu", "dev");
    resolve(&mut a, 40, target.clone(), url);
    assert!(matches!(a.take_effects().as_slice(), [Effect::ResolveLink {target:Target::Local,link,..}] if link=="file:///D:/Работа/a%20b%2520.md:31:5"));
    resolve(&mut a, 41, target, "/home/dev/a%20b");
    assert!(matches!(a.take_effects().as_slice(), [Effect::ResolveLink {link,..}] if link=="/home/dev/a%20b"));
}

#[test]
fn open_is_offered_only_for_items_that_open_directly() {
    let a = scene(0);
    let offers = |path: &str, directory| {
        let link = ResolvedLink::File { path: path.into(), line: None, column: None, directory, outside: false };
        let rows = a.resource_entries(&Target::Local, &link, None);
        assert!(rows.iter().any(|row| row.action == Action::Resource(OpenAction::Reveal)));
        rows.iter().any(|row| row.action == Action::Resource(OpenAction::Open))
    };
    for path in ["D:/work/setup.py", "/work/app.ts", "/work/app.hta", "/work/logo.svg", "/work/Makefile", "/work.d/run", "/work/.md", "/work/report.docm", "D:/work/video.mp4.exe", "/work/.mp4"] {
        assert!(!offers(path, false), "{path}");
    }
    for path in ["/work/lib.rs", "D:\\work\\README.MD", "/work/image.png", r"E:\Projects\Syntra\target\scroll\before-after.mp4", "/work/voice.MP3", "/work/report.docx", "/work/build.zip", "/work/main.go", "/work/index.html", "D:/work/REPORT.HTM"] {
        assert!(offers(path, false), "{path}");
    }
    assert!(offers("/work/setup.py", true));
}

#[test]
fn the_viewer_offers_the_system_application_only_when_it_would_open() {
    for (path, offered) in [("/work/app.ts", false), ("/work/readme.md", true), ("/work/clip.mp4", true)] {
        let mut a = scene(0);
        a.show(Panel::Preview(71, TargetPath { target: Target::Local, path: path.into() }, None), Rect::default());
        a.popup.as_mut().unwrap().viewer.as_mut().unwrap().loaded(71, FilePreview::Text { text: "text".into(), truncated: false });
        a.run(Action::Viewer(71, viewer::Step::More), Rect::default(), &mut Window::default());
        frame(&mut a, 1280.);
        let l = a.lang();
        let shown = |name: &str| a.surface.tree.nodes.iter().any(|node| node.name == name);
        assert!(shown(l.t(L::Reveal)));
        assert_eq!(shown(if l.0 { "Открыть в системе" } else { "Open externally" }), offered, "{path}");
    }
}
