use super::*;

#[test]
fn visible_files_are_checked_after_focus_and_failures_remove_old_and_pending_textures() {
    let mut app = scene(1);
    let id = app.current().unwrap();
    let stream = app.chats.get_mut(&id).unwrap().current_mut().unwrap();
    let block = Arc::new(syntra_core::transcript::Block { id: BlockId(0), revision: 1, at_ms: 0, body: Body::Assistant { key: "photo".into(), text: "![Photo](photo.png)".into(), complete: true, summary: None, duration_ms: None } });
    stream.document = Document::new(vec![syntra_core::document::BlockMeta::of(&block)]);
    stream.document.supply([block]);
    stream.view = TranscriptView::new(id, ViewState::default());
    let mut gfx = frame(&mut app, 1280.);
    let key = app.take_effects().into_iter().find_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(key) } else { None }).unwrap();
    let file = Arc::new(ImageFile { target: Target::Local, base: "/project".into(), path: "photo.png".into(), identity: [1, 2], bytes: 42, modified_ns: 1, max_side: 640 });
    let success = || Update::FileImage { key, file: file.clone(), image: original(8, 8) };
    let failure = || Update::Image { key, image: Err("PermissionDenied".into()) };
    app.update(success());
    let first = info(1280., 720.);
    for frame in 0..50 {
        app.frame(&mut gfx, FrameInfo { now: first.now + Duration::from_millis(frame * 50), ..first });
        assert!(gfx.textures.visible_keys().any(|k| k == key));
        assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { .. } | Effect::CheckImage { .. })));
    }
    let resident = gfx.textures.get(key).unwrap();
    for other in 1..1100 {
        app.update(Update::Image { key: key ^ other, image: Err("NotFound".into()) });
    }
    apply_all(&mut app);
    app.frame(&mut gfx, info(1280., 720.));
    assert_eq!(app.image_info.len(), 1024);
    assert_eq!(gfx.textures.get(key), Some(resident));
    app.event(Event::Focus(true), &mut Window::default());
    app.frame(&mut gfx, info(1280., 720.));
    assert!(app.take_effects().iter().any(|e| matches!(e, Effect::CheckImage { key: k, .. } if *k == key)));
    app.update(success());
    app.update(failure());
    apply_all(&mut app);
    app.frame(&mut gfx, info(1280., 720.));
    assert!(gfx.textures.get(key).is_none());
    assert!(!app.image_files.tracks(key));
    assert!(!app.surface.tree.nodes.iter().any(|n| n.role == Role::Image && n.name == "Photo"));
    app.update(failure());
    app.update(success());
    apply_all(&mut app);
    app.frame(&mut gfx, info(1280., 720.));
    assert!(gfx.textures.visible_keys().any(|k| k == key));
    assert!(app.image_files.tracks(key));
}

#[test]
fn stored_image_arriving_after_preview_failure_reloads_only_its_session() {
    let mut app = scene(1);
    let session = app.current().unwrap();
    let key = NativeId::from("storage-key");
    let mut picture = entry(0);
    picture.source = ImageSource::Stored { session, key: key.clone(), path: None };
    let texture = crate::transcript::pictures::stored_key(session, &key);
    app.open_gallery(picture, None);
    let viewer = take_original(&mut app);
    for id in [viewer, texture] {
        app.update(Update::Image { key: id, image: Err("missing".into()) });
    }
    app.update(Update::ImageStored { session: SessionId(session.0 + 1), key: key.clone(), error: None });
    apply_all(&mut app);
    assert!(app.image_info.iter().any(|i| i.key == texture && i.error.is_some()));
    assert!(app.take_effects().is_empty());
    app.update(Update::ImageStored { session, key, error: None });
    app.drain();
    assert!(!app.image_info.iter().any(|i| i.key == texture));
    assert_eq!(take_original(&mut app), viewer);
}

fn show_pictures(app: &mut App, id: SessionId, count: u32) {
    let blocks = (0..count)
        .map(|n| Arc::new(syntra_core::transcript::Block { id: BlockId(n), revision: 1, at_ms: 0, body: Body::Assistant { key: "photo".into(), text: format!("![Photo {n}](photo-{n}.png)"), complete: true, summary: None, duration_ms: None } }))
        .collect::<Vec<_>>();
    let stream = app.chats.get_mut(&id).unwrap().current_mut().unwrap();
    stream.document = Document::new(blocks.iter().map(|block| syntra_core::document::BlockMeta::of(block)).collect());
    stream.document.supply(blocks);
    stream.view = TranscriptView::new(id, ViewState::default());
}

fn requested(app: &mut App) -> Vec<u64> {
    app.take_effects().into_iter().filter_map(|e| if let Effect::DecodeImage { key, max_side: 640, .. } = e { Some(key) } else { None }).collect()
}

#[test]
fn a_picture_finished_behind_a_worker_view_is_requested_again_after_its_texture_is_gone() {
    for lost in [false, true] {
        let mut app = scene(1);
        let id = app.current().unwrap();
        show_pictures(&mut app, id, 1);
        let mut gfx = frame(&mut app, 1280.);
        let keys = requested(&mut app);
        assert_eq!(keys.len(), 1);
        app.run(Action::Stream(id, Some("builder".into())), Rect::default(), &mut Window::default());
        assert!(matches!(app.chats[&id].scope, Scope::Worker(_)));
        if lost {
            gfx.device_lost();
            app.event(Event::DeviceLost, &mut Window::default());
        } else {
            app.update(Update::Image { key: keys[0], image: Ok(original(8, 8)) });
            app.frame(&mut gfx, info(1280., 720.));
            gfx.textures.set_budget(0);
            gfx.textures.begin_frame();
            assert!(gfx.textures.get(keys[0]).is_none());
            gfx.textures.set_budget(96 << 20);
        }
        app.take_effects();
        app.run(Action::Stream(id, None), Rect::default(), &mut Window::default());
        let mut again = vec![];
        for _ in 0..3 {
            app.frame(&mut gfx, info(1280., 720.));
            again.extend(requested(&mut app));
        }
        assert_eq!(again, keys, "device lost: {lost}");
    }
}

#[test]
fn thumbnails_return_after_a_large_picture_viewer_is_closed() {
    let mut app = scene(3);
    let mut gfx = Gfx::new(TestText, 1024);
    let mut monitor = info(3840., 2160.);
    app.frame(&mut gfx, monitor);
    for id in app.visible_session_ids().collect::<Vec<_>>() {
        show_pictures(&mut app, id, 30);
    }
    let settle = |app: &mut App, gfx: &mut Gfx<TestText>, monitor: &mut FrameInfo| {
        app.take_effects();
        for _ in 0..12 {
            monitor.now += Duration::from_millis(50);
            app.frame(gfx, *monitor);
            for key in requested(app) {
                app.update(Update::Image { key, image: Ok(original(640, 640)) });
            }
            app.drain();
        }
    };
    settle(&mut app, &mut gfx, &mut monitor);
    let shown = gfx.textures.visible_keys().count();
    assert!(shown > 20, "{shown}");
    assert!(app.image_info.iter().all(|info| info.error.is_none()));
    app.open_gallery(entry(0), None);
    let viewer = take_original(&mut app);
    app.update(Update::Image { key: viewer, image: Ok(original(4096, 4096)) });
    settle(&mut app, &mut gfx, &mut monitor);
    assert!(gfx.textures.get(viewer).is_some());
    assert!(app.image_info.iter().any(|info| info.error.as_deref() == Some(crate::app::gallery::IMAGE_MEMORY)));
    key(&mut app, &mut Window::default(), Key::Escape, Mods::NONE);
    settle(&mut app, &mut gfx, &mut monitor);
    assert!(app.image_info.iter().all(|info| info.error.is_none()));
    assert_eq!(gfx.textures.visible_keys().count(), shown);
}

pub(super) fn entry(block: u32) -> GalleryImage {
    let path = format!("/work/{block}.png");
    GalleryImage { location: ImageLocation { block: BlockId(block), index: 0 }, root: TargetPath { target: Target::wsl("fixture", "Linux", "dev"), path: "/work".into() }, source: ImageSource::Path(path), prefetched: None }
}

fn original(w: u32, h: u32) -> DecodedImage {
    DecodedImage { width: w, height: h, original: (w, h), rgba: vec![255; 4 * (w * h) as usize] }
}

fn take_original(a: &mut App) -> u64 {
    a.take_effects()
        .iter()
        .find_map(|e| match e {
            Effect::DecodeImage { key, target: Target::Wsl(_), max_side: u32::MAX, .. } => Some(*key),
            _ => None,
        })
        .unwrap()
}

fn visible(a: &App) -> Rect {
    a.surface.tree.nodes.iter().find(|n| n.role == Role::Image).unwrap().bounds
}

#[test]
fn gallery_modal_preserves_chat_focus_and_native_pixel_size() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let mut monitor = info(1300., 800.);
    monitor.scale = 1.5;
    let id = a.current().unwrap();
    a.focus_field(Field::Composer(id));
    a.event(Event::Text("Draft".into()), &mut cx);
    a.frame(&mut g, monitor);
    let focus = a.focused.clone();
    let before = a.chats[&id].current().unwrap().view.state().scroll;
    a.open_gallery(entry(0), None);
    let image = take_original(&mut a);
    a.update(Update::Image { key: image, image: Ok(original(200, 111)) });
    a.frame(&mut g, monitor);
    let r = visible(&a);
    assert_eq!((r.w, r.h), (200., 111.));
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Dialog && n.bounds == a.size));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.role == Role::Edit || n.name.contains("Следующее изображение")));
    assert_eq!(a.hit_area(1290., 20.), HitArea::Close);
    let percent = a.surface.tree.nodes.iter().find(|n| n.name == "100%").unwrap().bounds;
    let (x, y) = (percent.x + 3., percent.y + 3.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(a.gallery.visible());
    let draft = a.chats[&id].editor.draft.clone();
    a.event(Event::Text("leak".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    key(&mut a, &mut cx, Key::Char('n'), Mods::CTRL);
    a.event(Event::Wheel { x: 30., y: 100., dx: 0., dy: 2., precise: true, mods: Mods::NONE }, &mut cx);
    a.frame(&mut g, monitor);
    assert!(visible(&a).w > r.w);
    key(&mut a, &mut cx, Key::Char('1'), Mods::NONE);
    a.frame(&mut g, monitor);
    assert_eq!(visible(&a), r);
    key(&mut a, &mut cx, Key::Char('s'), Mods::CTRL);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::OpenResource { action: OpenAction::Save,target:Target::Wsl(_), path,.. } if path=="/work/0.png")));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.frame(&mut g, monitor);
    assert!(!a.gallery.visible());
    assert_eq!(g.textures.get(image), None);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.focused, focus);
    assert_eq!(a.chats[&id].editor.draft, draft);
    assert_eq!(a.chats[&id].current().unwrap().view.state().scroll, before);
}

#[test]
fn gallery_neighbors_cross_unloaded_history_and_late_results_are_discarded() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let from = crate::app::gallery::Conversation { session: id, stream: Scope::Foreground, root: entry(11).root, blocks: 5000, codex: false };
    a.open_gallery(entry(11), Some(from));
    let out = a.take_effects();
    let request = out.iter().find_map(|e| if let Effect::GalleryIndex { request, blocks: 5000, .. } = e { Some(*request) } else { None }).unwrap();
    let first = out.iter().find_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(*key) } else { None }).unwrap();
    a.update(Update::GalleryIndex { request, entries: Some(vec![entry(0).location, entry(11).location, entry(4096).location]) });
    a.drain();
    let page = a
        .take_effects()
        .iter()
        .find_map(|e| {
            if let Effect::GalleryPage { request, locations, prefetch: true, .. } = e {
                assert_eq!(locations, &[entry(0).location, entry(4096).location]);
                Some(*request)
            } else {
                None
            }
        })
        .unwrap();
    let mut next = entry(4096);
    next.prefetched = Some(Arc::from([1u8, 2, 3]));
    a.update(Update::GalleryPage { request: page, pictures: vec![entry(0), next] });
    a.drain();
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    let second = a
        .take_effects()
        .iter()
        .find_map(|e| match e {
            Effect::DecodeImage { key, source: ImageSource::Encoded { bytes, .. }, target: Target::Wsl(_), max_side: u32::MAX, .. } if bytes.as_ref() == [1, 2, 3] => Some(*key),
            _ => None,
        })
        .unwrap();
    key(&mut a, &mut cx, Key::Left, Mods::NONE);
    let third = take_original(&mut a);
    a.update(Update::Image { key: first, image: Err("Missing".into()) });
    a.drain();
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { .. })));
    a.update(Update::Image { key: second, image: Ok(original(600, 400)) });
    a.update(Update::Image { key: first, image: Ok(original(100, 50)) });
    a.update(Update::Image { key: third, image: Ok(original(320, 180)) });
    while !a.queue.is_empty() {
        a.drain();
    }
    let mut g = frame(&mut a, 1100.);
    assert_eq!(g.textures.get(first), None);
    assert_eq!(g.textures.get(second), None);
    assert_eq!(visible(&a).w, 320.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name == "2 / 3"));
    let ids = a.surface.tree.nodes.iter().map(|n| n.id).collect::<HashSet<_>>();
    assert_eq!(ids.len(), a.surface.tree.nodes.len());
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    let last = take_original(&mut a);
    a.update(Update::Image { key: last, image: Err("Missing".into()) });
    a.frame(&mut g, info(1100., 720.));
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "3 / 3"));
    assert!(a.surface.tree.nodes.iter().any(|n| !n.enabled && n.name.contains("Следующее изображение")));
    key(&mut a, &mut cx, Key::Right, Mods::NONE);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { .. })));
}

#[test]
fn gallery_reads_the_clicked_transcript_image_and_releases_drag_on_capture_loss() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 1024);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    let s = c.current_mut().unwrap();
    let block = Arc::new(syntra_core::transcript::Block { id: BlockId(s.document.len() as u32), at_ms: 0, revision: 1, body: Body::Image { key: "key".into(), image: ImageSource::Path("photo.png".into()), alt: "Photo".into() } });
    let applied = s.document.apply(Patch::Put { meta: syntra_core::document::BlockMeta::of(&block), block });
    s.view.sync(applied, &s.document);
    s.view.jump_to_latest();
    a.focus_field(Field::Composer(id));
    a.frame(&mut g, info(1280., 720.));
    let pic = a.surface.tree.nodes.iter().find(|n| n.role == Role::Image && n.name == "Photo").unwrap().bounds;
    let (x, y) = (pic.x + pic.w * 0.5, pic.y + pic.h * 0.5);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(a.gallery.visible());
    let key_id = a.take_effects().iter().find_map(|e| if let Effect::DecodeImage { key, max_side: u32::MAX, .. } = e { Some(*key) } else { None }).unwrap();
    a.update(Update::Image { key: key_id, image: Ok(original(2048, 1024)) });
    a.frame(&mut g, info(1280., 720.));
    let r = visible(&a);
    assert!(r.w < 1280. && r.h < 720. && (r.w / r.h - 2.).abs() < 0.01);
    let (x, y) = (640., 360.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 2, mods: Mods::NONE }, &mut cx);
    a.frame(&mut g, info(1280., 720.));
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "100%"));
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    assert!(cx.captured);
    a.event(Event::MouseMove { x: -100., y: -300., mods: Mods::NONE }, &mut cx);
    a.event(Event::CaptureLost, &mut cx);
    assert!(!cx.captured);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.focus, Region::Composer);
}

#[test]
fn gallery_keeps_the_localized_failure_on_narrow_windows_and_hides_unknown_raw_errors() {
    let detail = syntra_core::phrase!("The file is missing. Check its location.", "Файл не найден. Проверьте его расположение.");
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        a.open_gallery(entry(0), None);
        let key = take_original(&mut a);
        for error in [detail, "internal-error/private-info"] {
            a.update(Update::Image { key, image: Err(error.into()) });
            frame(&mut a, 340.);
            let status = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status).unwrap();
            assert!(status.name.starts_with(if a.lang().0 { "Не удалось показать" } else { "Cannot display" }));
            assert!(status.name.contains(&*a.lang().image_reason(error)));
            assert!(!status.name.contains("private-info"));
            assert!(!status.name.contains(['\u{1e}', '\u{1f}']));
            assert!(!a.surface.tree.nodes.iter().any(|n| n.role == Role::Image));
        }
    }
}

#[test]
fn preview_distinguishes_empty_binary_and_failed_reads_and_drops_stale_errors() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let key = token();
        a.show(Panel::Preview(key, TargetPath { target: Target::Local, path: "note.txt".into() }, None), Rect::default());
        let message = syntra_core::phrase!("Read access denied.", "Нет прав на чтение.");
        for (preview, expected) in [(FilePreview::Empty, a.lang().t(L::PreviewEmpty)), (FilePreview::Binary, a.lang().t(L::PreviewBinary)), (FilePreview::Failed(message.into()), a.lang().t(L::PreviewError))] {
            a.update(Update::Preview { key, preview });
            a.update(Update::Preview { key: key + 1, preview: FilePreview::Failed("stale".into()) });
            frame(&mut a, 390.);
            let status = a.surface.tree.nodes.iter().find(|n| n.role == Role::Status && n.name.contains(expected)).unwrap();
            assert!(!status.name.contains("stale"));
            if expected == a.lang().t(L::PreviewError) {
                assert!(status.name.contains(&*a.lang().pick(message)));
                assert!(!status.name.contains(['\u{1e}', '\u{1f}']));
            }
        }
        a.update(Update::Preview { key, preview: FilePreview::Text { text: "hello".into(), truncated: true } });
        frame(&mut a, 390.);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name == "hello"));
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name == a.lang().t(L::Truncated)));
    }
}

#[test]
fn attachment_size_in_preview_uses_the_selected_decimal_separator() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let source = TargetPath { target: Target::Local, path: "preview.png".into() };
    a.chats.get_mut(&id).unwrap().editor.draft.attachments.push(Attachment { source: source.clone(), image: true, media_type: "image/png".into() });
    let mut gfx = frame(&mut a, 1280.);
    let key = a.thumbnails[&source];
    a.update(Update::AttachmentPreview { key, bytes: 1536, image: Ok(original(32, 32)) });
    a.focused = Some(Action::Inspect(id, 0, a.chats[&id].editor.draft.revision));
    for (language, expected) in [(Language::Russian, "1,5 КиБ"), (Language::English, "1.5 KiB")] {
        a.settings.language = language;
        a.frame(&mut gfx, info(1280., 720.));
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.ends_with(expected)), "{expected}");
    }
}

#[test]
fn failed_thumbnails_keep_the_attachment_and_show_the_localized_reason_on_inspect() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let source = TargetPath { target: Target::Local, path: "preview.png".into() };
    a.chats.get_mut(&id).unwrap().editor.draft.attachments.push(Attachment { source: source.clone(), image: true, media_type: "image/png".into() });
    frame(&mut a, 1280.);
    let key = a.thumbnails[&source];
    let detail = syntra_core::phrase!("The PNG is incomplete.", "Данные PNG неполные.");
    a.update(Update::Image { key, image: Err(detail.into()) });
    frame(&mut a, 1280.);
    let button = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Просмотр · preview.png").unwrap();
    assert_eq!(button.help.as_deref(), Some("Данные PNG неполные."));
    assert_eq!(a.chats[&id].editor.draft.attachments.len(), 1);
}

#[test]
fn split_during_streaming_keeps_resident_images_and_following() {
    let mut app = scene(1);
    app.settings.reduce_motion = false;
    app.settings.appearance.transparent = true;
    let id = app.current().unwrap();
    let stream = app.chats.get_mut(&id).unwrap().current_mut().unwrap();
    let table = format!("| Header | Header | Header |\n|---|---|---|\n{}", "| A | B | C |\n".repeat(1500));
    let blocks = [table, "![one](one.png)".into(), "![two](two.png)".into(), "Output".into()]
        .into_iter()
        .enumerate()
        .map(|(i, text)| Arc::new(syntra_core::transcript::Block { id: BlockId(i as u32), revision: 1, at_ms: 0, body: Body::Assistant { key: format!("test{i}").into(), text, complete: i < 3, summary: None, duration_ms: None } }))
        .collect::<Vec<_>>();
    stream.document = Document::new(blocks.iter().map(|b| syntra_core::document::BlockMeta::of(b)).collect());
    stream.document.supply(blocks);
    stream.view = TranscriptView::new(id, ViewState::default());
    stream.view.jump_to_latest();
    let mut gfx = Gfx::new(TestText, 2048);
    gfx.supports_transparency = true;
    let base = info(1520., 1100.);
    app.frame(&mut gfx, base);
    let keys = app.take_effects().into_iter().filter_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(key) } else { None }).collect::<Vec<_>>();
    assert_eq!(keys.len(), 2);
    for &key in &keys {
        app.update(Update::Image { key, image: Ok(original(128, 64)) });
    }
    apply_all(&mut app);
    app.frame(&mut gfx, base);
    let resident = keys.iter().map(|&k| gfx.textures.get(k).unwrap()).collect::<Vec<_>>();
    let mut cx = Window::default();
    app.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    let tab = app.layout.pane(app.layout.focused()).unwrap().active.unwrap();
    for frame in 1..=64 {
        if frame == 24 {
            app.run(Action::Close(tab), Rect::default(), &mut cx);
        }
        if frame == 8 {
            app.run(Action::Sidebar, Rect::default(), &mut cx);
        }
        if frame % 5 == 1 {
            let stream = app.chats.get_mut(&id).unwrap().current_mut().unwrap();
            let block = Arc::new(syntra_core::transcript::Block { id: BlockId(3), revision: frame + 1, at_ms: 0, body: Body::Assistant { key: "test3".into(), text: format!("Output {}", ".".repeat(frame as usize)), complete: false, duration_ms: None, summary: None } });
            let patch = stream.document.apply(Patch::Put { meta: syntra_core::document::BlockMeta::of(&block), block });
            stream.view.sync(patch, &stream.document);
        }
        app.frame(&mut gfx, FrameInfo { now: base.now + Duration::from_millis(frame as u64 * 8), ..base });
        assert!(app.chats[&id].current().unwrap().view.following());
        assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { .. })));
        for &texture in &resident {
            assert!(gfx.dl.instances.iter().any(|i| i.texture_id() == Some(texture)), "frame {frame}");
        }
    }
}

#[test]
fn a_picture_finished_behind_an_expanded_pane_is_requested_again() {
    let mut app = scene(2);
    frame(&mut app, 1280.);
    let hidden = app.visible_session_ids().find(|id| Some(*id) != app.current()).unwrap();
    show_pictures(&mut app, hidden, 1);
    let mut gfx = frame(&mut app, 1280.);
    let keys = requested(&mut app);
    assert_eq!(keys.len(), 1);
    key(&mut app, &mut Window::default(), Key::Char('m'), Mods::CTRL_SHIFT);
    app.frame(&mut gfx, info(1280., 720.));
    assert!(!app.visible_session_ids().any(|id| id == hidden));
    app.update(Update::Image { key: keys[0], image: Ok(original(8, 8)) });
    app.frame(&mut gfx, info(1280., 720.));
    gfx.textures.set_budget(0);
    gfx.textures.begin_frame();
    assert!(gfx.textures.get(keys[0]).is_none());
    gfx.textures.set_budget(96 << 20);
    app.take_effects();
    key(&mut app, &mut Window::default(), Key::Char('m'), Mods::CTRL_SHIFT);
    let mut again = vec![];
    for _ in 0..3 {
        app.frame(&mut gfx, info(1280., 720.));
        again.extend(requested(&mut app));
    }
    assert!(app.visible_session_ids().any(|id| id == hidden));
    assert_eq!(again, keys);
}

#[test]
fn enter_does_not_press_a_button_of_the_closed_gallery_menu() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.open_gallery(entry(0), None);
    let image = take_original(&mut a);
    a.update(Update::Image { key: image, image: Ok(original(200, 111)) });
    frame(&mut a, 1300.);
    let button = |a: &App, name: &str| a.surface.tree.nodes.iter().find(|n| n.name == name).map(|n| n.id);
    let copy = |a: &App| button(a, "Копировать изображение");
    let more = button(&a, "Другие действия").unwrap();
    a.event(Event::A11yInvoke(more), &mut cx);
    frame(&mut a, 1300.);
    let id = copy(&a).unwrap();
    a.event(Event::A11yFocus(id), &mut cx);
    frame(&mut a, 1300.);
    assert_eq!(a.surface.tree.focus, Some(id));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1300.);
    assert!(a.gallery.visible() && copy(&a).is_none());
    assert_ne!(a.surface.tree.focus, Some(id));
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.take_effects().is_empty());
}

#[test]
fn markdown_screenshots_preview_inline_and_links_keep_their_file_actions() {
    let path = "D:/screenshots/notice-1400-offer.png";
    for (inline, button) in [(true, MouseButton::Left), (false, MouseButton::Left), (false, MouseButton::Right)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        a.settings.language = Language::English;
        let id = a.current().unwrap();
        let chat = a.chats.get_mut(&id).unwrap();
        chat.meta.provider = ProviderKind::Codex;
        chat.meta.root = TargetPath { target: Target::Local, path: "E:/project".into() };
        let s = chat.current_mut().unwrap();
        let text = format!("{}[Screenshot]({path})", if inline { "!" } else { "" });
        let block = Arc::new(syntra_core::transcript::Block { id: BlockId(0), revision: 1, at_ms: 0, body: Body::Assistant { key: "answer".into(), text, complete: true, summary: None, duration_ms: None } });
        s.document = Document::new(vec![syntra_core::document::BlockMeta::of(&block)]);
        s.document.supply([block]);
        s.view = TranscriptView::new(id, ViewState::default());
        let mut gfx = frame(&mut a, 1280.);
        let effects = a.take_effects();
        let (role, label) = if inline {
            let key = effects
                .iter()
                .find_map(|e| match e {
                    Effect::DecodeImage { key, source: ImageSource::Path(p), base, .. } if p == path && base == "E:/project" => Some(*key),
                    _ => None,
                })
                .unwrap();
            let file = Arc::new(ImageFile { target: Target::Local, base: "E:/project".into(), path: path.into(), identity: [1, 2], bytes: 42, modified_ns: 1, max_side: 640 });
            a.update(Update::FileImage { key, file, image: original(320, 180) });
            a.frame(&mut gfx, info(1280., 720.));
            assert!(!a.gallery.visible());
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DecodeImage { .. })));
            assert!(gfx.textures.visible_keys().any(|k| k == key));
            (Role::Image, "Screenshot")
        } else {
            (Role::Link, "Screenshot")
        };
        let rect = a.surface.tree.nodes.iter().find(|n| n.role == role && n.name == label).unwrap().bounds;
        let (x, y) = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
        a.event(Event::MouseDown { x, y, button, clicks: 1, mods: Mods::NONE }, &mut cx);
        a.event(Event::MouseUp { x, y, button, mods: Mods::NONE }, &mut cx);
        let effects = a.take_effects();
        let (effects, expected) = if inline {
            (effects, "E:/project")
        } else {
            let request = effects.iter().find_map(|e| if let Effect::ResolveLink { request, .. } = e { Some(*request) } else { None }).unwrap();
            a.update(Update::Link { request, link: ResolvedLink::File { path: path.into(), directory: false, outside: true, line: None, column: None } });
            a.drain();
            (a.take_effects(), path)
        };
        if button == MouseButton::Right {
            assert!(matches!(a.popup.as_ref().map(|p| &p.kind), Some(Panel::Link(..))));
            assert!(!a.gallery.visible());
            continue;
        }
        assert!(a.gallery.visible());
        let key = effects
            .iter()
            .find_map(|e| match e {
                Effect::DecodeImage { key, max_side: u32::MAX, source: ImageSource::Path(p), base, target: Target::Local } if p == path && base == expected => Some(*key),
                _ => None,
            })
            .unwrap();
        a.update(Update::Image { key, image: Ok(original(320, 180)) });
        a.frame(&mut gfx, info(1280., 720.));
        assert_eq!(visible(&a).w, 320.);
    }
}

#[test]
fn shared_notification_handles_pointer_and_keyboard_above_the_image_gallery() {
    let mut a = scene(1);
    a.settings.reduce_motion = true;
    let mut cx = Window::default();
    a.open_gallery(entry(0), None);
    a.success("Saved");
    frame(&mut a, 960.);
    let close = a.surface.hits.iter().find(|hit| matches!(a.surface.actions[hit.action].1, Action::CloseNotification(_))).unwrap().area;
    let (x, y) = (close.x + 5., close.y + 5.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    assert!(a.notification_host.toast.is_none());
    assert!(a.gallery.visible());
    a.warn("Warning");
    frame(&mut a, 960.);
    key(&mut a, &mut cx, Key::F(6), Mods::NONE);
    assert!(matches!(a.focused, Some(Action::CloseNotification(_))));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.notification_host.toast.is_none());
    assert!(a.gallery.visible());
}
