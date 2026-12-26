use super::*;

fn entry(block: u32) -> GalleryImage {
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
    let from = crate::app::gallery::Conversation { session: id, stream: Scope::Foreground, root: entry(11).root, blocks: 5000 };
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
    a.update(Update::Image { key: second, image: Ok(original(600, 400)) });
    a.update(Update::Image { key: first, image: Ok(original(100, 50)) });
    a.update(Update::Image { key: third, image: Ok(original(320, 180)) });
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
